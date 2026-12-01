//! Integration tests for cursor, alternate screen, Kitty keyboard flag stack,
//! `modifyOtherKeys`, mouse reporting modes, bracketed paste, and sideband parsing.

use ourio_renderframe::frame::{FrameEncoder, decode_frame};
use ourio_renderframe::records::{CursorShape, CursorState};
use ourio_renderframe_input::{
    CursorAltScreenTracker, KittyKeyboardFlags, MAX_KITTY_STACK_DEPTH,
    ModifyOtherKeysMode, MouseEncoding, MouseTrackingMode,
};

fn build_frame(seq: u64, cursor: CursorState, sideband: &[u8]) -> Vec<u8> {
    let mut enc = FrameEncoder::new(80, 24, seq);
    enc.set_cursor(cursor);
    enc.set_sideband(sideband);
    enc.finish()
}

#[test]
fn cursor_position_shape_visibility_and_blink_sync_from_header_and_decscusr() {
    let mut tracker = CursorAltScreenTracker::new();

    let raw1 = build_frame(
        1,
        CursorState {
            x: 12,
            y: 5,
            shape: CursorShape::Underline,
            blinking: true,
            visible: true,
        },
        b"",
    );
    let f1 = decode_frame(&raw1).expect("decode frame 1");
    let st1 = tracker.sync_frame(&f1);
    assert!(!st1.alternate_screen);
    assert_eq!(st1.cursor.x, 12);
    assert_eq!(st1.cursor.y, 5);
    assert_eq!(st1.cursor.shape, CursorShape::Underline);
    assert!(st1.cursor.blinking);
    assert!(st1.cursor.visible);

    // Sideband DECSCUSR (6 = steady bar/beam) + DECTCEM hide cursor
    let raw2 = build_frame(
        2,
        CursorState {
            x: 15,
            y: 6,
            shape: CursorShape::Default,
            blinking: true,
            visible: true,
        },
        b"\x1b[6 q\x1b[?25l",
    );
    let f2 = decode_frame(&raw2).expect("decode frame 2");
    let st2 = tracker.sync_frame(&f2);
    assert_eq!(st2.cursor.x, 15);
    assert_eq!(st2.cursor.y, 6);
    assert_eq!(st2.cursor.shape, CursorShape::Beam);
    assert!(!st2.cursor.blinking);
    assert!(!st2.cursor.visible);
}

#[test]
fn alt_screen_1049_saves_and_restores_primary_cursor_and_kitty_stack() {
    let mut tracker = CursorAltScreenTracker::new();

    // Primary screen: cursor at (20, 10), push Kitty DISAMBIGUATE
    let raw1 = build_frame(
        1,
        CursorState {
            x: 20,
            y: 10,
            shape: CursorShape::Block,
            blinking: false,
            visible: true,
        },
        b"\x1b[>1u",
    );
    let f1 = decode_frame(&raw1).expect("decode f1");
    let st1 = tracker.sync_frame(&f1);
    assert!(!st1.alternate_screen);
    assert_eq!(st1.kitty_flags, KittyKeyboardFlags::DISAMBIGUATE);
    assert_eq!(tracker.kitty_stack_depth(), 1);

    // Enter alt-screen via 1049h, push Kitty REPORT_ALL_KEYS | REPORT_EVENTS
    let raw2 = build_frame(
        2,
        CursorState {
            x: 0,
            y: 0,
            shape: CursorShape::Beam,
            blinking: true,
            visible: false,
        },
        b"\x1b[?1049h\x1b[>10u",
    );
    let f2 = decode_frame(&raw2).expect("decode f2");
    let st2 = tracker.sync_frame(&f2);
    assert!(st2.alternate_screen);
    assert_eq!(st2.cursor.x, 0);
    assert_eq!(st2.cursor.y, 0);
    assert_eq!(st2.cursor.shape, CursorShape::Beam);
    assert_eq!(
        st2.kitty_flags,
        KittyKeyboardFlags::REPORT_EVENTS.union(KittyKeyboardFlags::REPORT_ALL_KEYS)
    );
    assert_eq!(tracker.primary_cursor().x, 20);
    assert_eq!(tracker.primary_cursor().y, 10);

    // Leave alt-screen via 1049l: primary cursor and primary Kitty flags restored
    tracker.apply_sideband(b"\x1b[?1049l");
    let st3 = tracker.state();
    assert!(!st3.alternate_screen);
    assert_eq!(st3.cursor.x, 20);
    assert_eq!(st3.cursor.y, 10);
    assert_eq!(st3.cursor.shape, CursorShape::Block);
    assert!(st3.cursor.visible);
    assert_eq!(st3.kitty_flags, KittyKeyboardFlags::DISAMBIGUATE);
}

#[test]
fn alt_screen_1047_47_and_mirror_frame_sync() {
    let mut tracker = CursorAltScreenTracker::new();

    tracker.apply_sideband(b"\x1b[?1047h");
    assert!(tracker.state().alternate_screen);
    tracker.apply_sideband(b"\x1b[?1047l");
    assert!(!tracker.state().alternate_screen);

    tracker.apply_sideband(b"\x1b[?47h");
    assert!(tracker.state().alternate_screen);
    tracker.apply_sideband(b"\x1b[?47l");
    assert!(!tracker.state().alternate_screen);

    // Sync via MirrorFrameMsg.alternate_screen = true
    let raw = build_frame(
        10,
        CursorState {
            x: 4,
            y: 3,
            shape: CursorShape::Block,
            blinking: false,
            visible: true,
        },
        b"",
    );
    let frame = decode_frame(&raw).expect("decode mirror frame");
    let st = tracker.sync_mirror_frame(&frame, true);
    assert!(st.alternate_screen);
    assert_eq!(st.cursor.x, 4);
    assert_eq!(st.cursor.y, 3);

    let st_back = tracker.sync_mirror_frame(&frame, false);
    assert!(!st_back.alternate_screen);
}

#[test]
fn kitty_stack_push_pop_set_and_bounded_depth() {
    let mut tracker = CursorAltScreenTracker::new();

    // Push more than MAX_KITTY_STACK_DEPTH entries to verify bounded cap
    for i in 0..(MAX_KITTY_STACK_DEPTH + 6) {
        let flags = (i as u8) & 0x1f;
        let seq = format!("\x1b[>{flags}u");
        tracker.apply_sideband(seq.as_bytes());
    }
    assert_eq!(tracker.kitty_stack_depth(), MAX_KITTY_STACK_DEPTH);
    let expected_top = KittyKeyboardFlags::from_bits_truncate(
        ((MAX_KITTY_STACK_DEPTH + 5) as u8) & 0x1f,
    );
    assert_eq!(tracker.state().kitty_flags, expected_top);

    // Set mode 1 (replace), mode 2 (OR), mode 3 (AND NOT)
    tracker.apply_sideband(b"\x1b[=1;1u");
    assert_eq!(
        tracker.state().kitty_flags,
        KittyKeyboardFlags::DISAMBIGUATE
    );

    tracker.apply_sideband(b"\x1b[=2;2u");
    assert_eq!(
        tracker.state().kitty_flags,
        KittyKeyboardFlags::DISAMBIGUATE.union(KittyKeyboardFlags::REPORT_EVENTS)
    );

    tracker.apply_sideband(b"\x1b[=1;3u");
    assert_eq!(
        tracker.state().kitty_flags,
        KittyKeyboardFlags::REPORT_EVENTS
    );

    // Pop 2 entries, then pop more than remaining (saturates cleanly at empty)
    tracker.apply_sideband(b"\x1b[<2u");
    assert_eq!(tracker.kitty_stack_depth(), MAX_KITTY_STACK_DEPTH - 2);
    tracker.apply_sideband(b"\x1b[<99u");
    assert_eq!(tracker.kitty_stack_depth(), 0);
    assert_eq!(tracker.state().kitty_flags, KittyKeyboardFlags::NONE);
}

#[test]
fn modify_other_keys_mouse_modes_and_bracketed_paste_sideband() {
    let mut tracker = CursorAltScreenTracker::new();

    tracker.apply_sideband(b"\x1b[>4;2m\x1b[?1002;1006;2004h");
    let st = tracker.state();
    assert_eq!(st.modify_other_keys, ModifyOtherKeysMode::Mode2);
    assert_eq!(st.mouse_tracking, MouseTrackingMode::ButtonEvent);
    assert_eq!(st.mouse_encoding, MouseEncoding::Sgr);
    assert!(st.bracketed_paste);

    tracker.apply_sideband(b"\x1b[?1003h");
    assert_eq!(tracker.state().mouse_tracking, MouseTrackingMode::AnyEvent);

    tracker.apply_sideband(b"\x1b[>4;1m\x1b[?1003;1006;2004l");
    let st2 = tracker.state();
    assert_eq!(st2.modify_other_keys, ModifyOtherKeysMode::Mode1);
    assert_eq!(st2.mouse_tracking, MouseTrackingMode::Off);
    assert_eq!(st2.mouse_encoding, MouseEncoding::X10);
    assert!(!st2.bracketed_paste);

    tracker.apply_sideband(b"\x1b[>4;0m");
    assert_eq!(tracker.state().modify_other_keys, ModifyOtherKeysMode::Off);
}

#[test]
fn sideband_parser_handles_malformed_truncated_and_unknown_sequences_safely() {
    let mut tracker = CursorAltScreenTracker::new();
    // Truncated ESC, unknown CSI, huge parameter digits, OSC noise, mixed valid sequence
    tracker.apply_sideband(
        b"\x1b\x1b[\x1b[?9999999999999999h\x1b]0;title\x07\x1b[?2004h\x1b[>4;99m\x1b[?",
    );
    assert!(tracker.state().bracketed_paste);
    assert_eq!(tracker.state().modify_other_keys, ModifyOtherKeysMode::Off);
}

#[test]
fn f4_streaming_sideband_parser_reassembly_osc_ignore_and_csi_abort() {
    let mut tracker = CursorAltScreenTracker::new();

    // Split CSI across multiple apply_sideband calls
    tracker.apply_sideband(b"\x1b");
    tracker.apply_sideband(b"[?10");
    tracker.apply_sideband(b"49h");
    assert!(tracker.state().alternate_screen);

    // Double ESC re-processes second 0x1b
    tracker.apply_sideband(b"\x1b\x1b[?2004h");
    assert!(tracker.state().bracketed_paste);

    // OSC with embedded CSI (?1049l) terminated by BEL must ignore inner CSI
    tracker.apply_sideband(b"\x1b]0;title\x1b[?1049lmore\x07");
    assert!(tracker.state().alternate_screen);

    // DCS/APC/PM/SOS with embedded CSI (?2004l) terminated by split ST must ignore inner CSI
    for intro in *b"P_^X" {
        tracker.apply_sideband(&[0x1b, intro]);
        tracker.apply_sideband(b"payload\x1b[?2004l\x1b");
        tracker.apply_sideband(b"\\");
        assert!(
            tracker.state().bracketed_paste,
            "string intro {} leaked inner CSI",
            intro as char
        );
    }

    // CSI aborted by CAN (0x18), SUB (0x1a), or invalid control byte (0x01)
    tracker.apply_sideband(b"\x1b[?2004\x18l");
    assert!(tracker.state().bracketed_paste);
    tracker.apply_sideband(b"\x1b[?2004\x1al");
    assert!(tracker.state().bracketed_paste);
    tracker.apply_sideband(b"\x1b[?2004\x01l");
    assert!(tracker.state().bracketed_paste);

    // DEL (0x7f) inside CSI is ignored and sequence still completes
    tracker.apply_sideband(b"\x1b[?20\x7f04l");
    assert!(!tracker.state().bracketed_paste);
}

#[test]
fn f5_dectcem_global_across_alt_screen_and_persistent_decscusr_override() {
    // DECTCEM hidden on alt screen stays hidden after ?1049l restore
    let mut tracker = CursorAltScreenTracker::new();
    tracker.apply_sideband(b"\x1b[?1049h\x1b[?25l\x1b[?1049l");
    assert!(!tracker.state().alternate_screen);
    assert!(!tracker.state().cursor.visible);

    // DECTCEM shown on alt screen stays shown after ?1049l restore
    tracker.apply_sideband(b"\x1b[?1049h\x1b[?25h\x1b[?1049l");
    assert!(!tracker.state().alternate_screen);
    assert!(tracker.state().cursor.visible);

    // Persistent DECSCUSR override across subsequent Default-shape frames
    let raw1 = build_frame(
        1,
        CursorState {
            x: 1,
            y: 1,
            shape: CursorShape::Default,
            blinking: false,
            visible: true,
        },
        b"\x1b[6 q",
    );
    let f1 = decode_frame(&raw1).expect("decode f1");
    let st1 = tracker.sync_frame(&f1);
    assert_eq!(st1.cursor.shape, CursorShape::Beam);
    assert!(!st1.cursor.blinking);

    // Next frame has Default shape and empty sideband: override persists
    let raw2 = build_frame(
        2,
        CursorState {
            x: 2,
            y: 1,
            shape: CursorShape::Default,
            blinking: true,
            visible: true,
        },
        b"",
    );
    let f2 = decode_frame(&raw2).expect("decode f2");
    let st2 = tracker.sync_frame(&f2);
    assert_eq!(st2.cursor.shape, CursorShape::Beam);
    assert!(!st2.cursor.blinking);

    // DECSCUSR Ps=0 clears override
    let raw3 = build_frame(
        3,
        CursorState {
            x: 3,
            y: 1,
            shape: CursorShape::Default,
            blinking: false,
            visible: true,
        },
        b"\x1b[0 q",
    );
    let f3 = decode_frame(&raw3).expect("decode f3");
    let st3 = tracker.sync_frame(&f3);
    assert_eq!(st3.cursor.shape, CursorShape::Default);
}

#[test]
fn f6_strict_csi_param_parsing_and_no_bare_csi_q() {
    let mut tracker = CursorAltScreenTracker::new();

    // Set known state: Beam steady, Mode2, Kitty stack depth 1
    tracker.apply_sideband(b"\x1b[6 q\x1b[>4;2m\x1b[>1u");
    assert_eq!(tracker.state().cursor.shape, CursorShape::Beam);
    assert_eq!(
        tracker.state().modify_other_keys,
        ModifyOtherKeysMode::Mode2
    );
    assert_eq!(tracker.kitty_stack_depth(), 1);

    // Bare CSI q (DECLL), private ?2 q, and overflow 999999 q are ignored
    tracker.apply_sideband(b"\x1b[q\x1b[?2 q\x1b[999999 q");
    assert_eq!(tracker.state().cursor.shape, CursorShape::Beam);
    assert!(!tracker.state().cursor.blinking);

    // Overflowed modifyOtherKeys param is ignored rather than defaulting to Off
    tracker.apply_sideband(b"\x1b[>4;999999m");
    assert_eq!(
        tracker.state().modify_other_keys,
        ModifyOtherKeysMode::Mode2
    );

    // Malformed Kitty push/pop params are ignored rather than defaulting to 0/1
    tracker.apply_sideband(b"\x1b[>?u\x1b[<?u");
    assert_eq!(tracker.kitty_stack_depth(), 1);
    assert_eq!(
        tracker.state().kitty_flags,
        KittyKeyboardFlags::DISAMBIGUATE
    );
}

#[test]
fn r2_s2_decset_rejects_entire_sequence_with_non_digit_or_intermediate_bytes() {
    let mut tracker = CursorAltScreenTracker::new();

    // Intermediate byte '$' or space inside DECSET must reject the entire sequence,
    // not apply earlier valid params like 2004 or 1049.
    tracker.apply_sideband(b"\x1b[?2004;1049$h");
    assert!(!tracker.state().bracketed_paste);
    assert!(!tracker.state().alternate_screen);

    tracker.apply_sideband(b"\x1b[?2004;1049 h");
    assert!(!tracker.state().bracketed_paste);
    assert!(!tracker.state().alternate_screen);

    // Valid DECSET still applies normally
    tracker.apply_sideband(b"\x1b[?2004;1049h");
    assert!(tracker.state().bracketed_paste);
    assert!(tracker.state().alternate_screen);
}
