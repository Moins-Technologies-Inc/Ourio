//! Integration tests for Kitty keyboard encoding, `modifyOtherKeys`, SGR/X10 mouse
//! encoding, z-order pane hit testing, rapid 10,000 pane-switch routing, and idle policy.

use ourio_renderframe::records::{
    PANE_FLOATING, PANE_FOCUSED, PANE_POPUP, PANE_UNDER_FLOATING, PANE_WANTS_MOUSE,
    PaneRect,
};
use ourio_renderframe_input::{
    IdleWaitPolicy, InputError, KeyEvent, KeyEventKind, KeyModifiers, KittyKeyboardFlags,
    LogicalKey, ModifyOtherKeysMode, MouseButton, MouseEncoding, MouseEventKind,
    MouseInputEvent, MouseTrackingMode, PaneInputRouter, TerminalModeState,
    encode_key_into, encode_mouse_into,
};

fn make_pane(x: u16, y: u16, cols: u16, rows: u16, flags: u8) -> PaneRect {
    PaneRect {
        x,
        y,
        cols,
        rows,
        top: 0,
        bottom: 0,
        left: 0,
        right: 0,
        flags,
    }
}

#[test]
fn kitty_keyboard_disambiguate_events_alternates_and_text() {
    let mut modes = TerminalModeState {
        kitty_flags: KittyKeyboardFlags::DISAMBIGUATE,
        ..Default::default()
    };
    let mut buf = [0u8; 64];

    // Escape in disambiguate mode -> CSI 27 u
    let esc = KeyEvent::press(LogicalKey::Escape, KeyModifiers::NONE);
    let n = encode_key_into(&esc, &modes, &mut buf).expect("encode esc");
    assert_eq!(&buf[..n], b"\x1b[27u");

    // Ctrl+a -> CSI 97;5u (1 + CTRL(4) = 5)
    let ctrl_a = KeyEvent::press(LogicalKey::Char('a'), KeyModifiers::CTRL);
    let n = encode_key_into(&ctrl_a, &modes, &mut buf).expect("encode ctrl+a");
    assert_eq!(&buf[..n], b"\x1b[97;5u");

    // Release event without REPORT_EVENTS produces 0 bytes
    let rel = KeyEvent {
        kind: KeyEventKind::Release,
        ..ctrl_a
    };
    let n = encode_key_into(&rel, &modes, &mut buf).expect("encode release ignored");
    assert_eq!(n, 0);

    // Enable REPORT_EVENTS + REPORT_ALTERNATES + REPORT_ALL_KEYS + REPORT_TEXT
    modes.kitty_flags = KittyKeyboardFlags::DISAMBIGUATE
        .union(KittyKeyboardFlags::REPORT_EVENTS)
        .union(KittyKeyboardFlags::REPORT_ALTERNATES)
        .union(KittyKeyboardFlags::REPORT_ALL_KEYS)
        .union(KittyKeyboardFlags::REPORT_TEXT);

    let shift_a = KeyEvent {
        key: LogicalKey::Char('a'),
        modifiers: KeyModifiers::SHIFT,
        kind: KeyEventKind::Repeat,
        shifted_key: Some('A'),
        base_key: Some('a'),
        text: Some("A"),
    };
    let n = encode_key_into(&shift_a, &modes, &mut buf).expect("encode full kitty");
    assert_eq!(&buf[..n], b"\x1b[97:65:97;2:2;65u");

    let rel_a = KeyEvent {
        kind: KeyEventKind::Release,
        ..shift_a
    };
    let n = encode_key_into(&rel_a, &modes, &mut buf).expect("encode kitty release");
    assert_eq!(&buf[..n], b"\x1b[97:65:97;2:3u");
}

#[test]
fn modify_other_keys_mode1_and_mode2_and_legacy_fallback() {
    let mut modes = TerminalModeState::default();
    let mut buf = [0u8; 64];

    // Legacy Ctrl+C -> 0x03
    let ctrl_c = KeyEvent::press(LogicalKey::Char('c'), KeyModifiers::CTRL);
    let n = encode_key_into(&ctrl_c, &modes, &mut buf).expect("legacy ctrl+c");
    assert_eq!(&buf[..n], b"\x03");

    // modifyOtherKeys Mode 1: Shift+Enter -> CSI 27;2;13~
    modes.modify_other_keys = ModifyOtherKeysMode::Mode1;
    let shift_enter = KeyEvent::press(LogicalKey::Enter, KeyModifiers::SHIFT);
    let n = encode_key_into(&shift_enter, &modes, &mut buf).expect("mok1 shift+enter");
    assert_eq!(&buf[..n], b"\x1b[27;2;13~");

    // modifyOtherKeys Mode 2: Ctrl+A -> CSI 27;5;97~
    modes.modify_other_keys = ModifyOtherKeysMode::Mode2;
    let ctrl_a = KeyEvent::press(LogicalKey::Char('a'), KeyModifiers::CTRL);
    let n = encode_key_into(&ctrl_a, &modes, &mut buf).expect("mok2 ctrl+a");
    assert_eq!(&buf[..n], b"\x1b[27;5;97~");

    // Oversized text returns BufferTooSmall without panicking
    modes.modify_other_keys = ModifyOtherKeysMode::Off;
    let long_text = "x".repeat(80);
    let huge = KeyEvent {
        key: LogicalKey::Char('x'),
        modifiers: KeyModifiers::NONE,
        kind: KeyEventKind::Press,
        shifted_key: None,
        base_key: None,
        text: Some(long_text.as_str()),
    };
    let err = encode_key_into(&huge, &modes, &mut buf).expect_err("must reject >64B");
    assert!(matches!(err, InputError::BufferTooSmall { .. }));
}

#[test]
fn sgr_and_x10_mouse_encoding_and_mode_filtering() {
    let mut modes = TerminalModeState::default();
    let mut buf = [0u8; 32];

    let press = MouseInputEvent {
        kind: MouseEventKind::Press,
        button: MouseButton::Left,
        modifiers: KeyModifiers::NONE,
        col: 9,
        row: 4,
    };

    // Off -> 0 bytes
    assert_eq!(encode_mouse_into(&press, &modes, &mut buf).unwrap(), 0);

    // SGR + ButtonEvent
    modes.mouse_tracking = MouseTrackingMode::ButtonEvent;
    modes.mouse_encoding = MouseEncoding::Sgr;

    let n = encode_mouse_into(&press, &modes, &mut buf).expect("sgr press");
    assert_eq!(&buf[..n], b"\x1b[<0;10;5M");

    let drag = MouseInputEvent {
        kind: MouseEventKind::Drag,
        button: MouseButton::Left,
        modifiers: KeyModifiers::CTRL,
        col: 12,
        row: 7,
    };
    // cb = 0 (left) + 32 (drag) + 16 (ctrl) = 48
    let n = encode_mouse_into(&drag, &modes, &mut buf).expect("sgr drag");
    assert_eq!(&buf[..n], b"\x1b[<48;13;8M");

    let release = MouseInputEvent {
        kind: MouseEventKind::Release,
        button: MouseButton::Left,
        modifiers: KeyModifiers::NONE,
        col: 12,
        row: 7,
    };
    let n = encode_mouse_into(&release, &modes, &mut buf).expect("sgr release");
    assert_eq!(&buf[..n], b"\x1b[<0;13;8m");

    let wheel = MouseInputEvent {
        kind: MouseEventKind::WheelUp,
        button: MouseButton::None,
        modifiers: KeyModifiers::NONE,
        col: 0,
        row: 0,
    };
    let n = encode_mouse_into(&wheel, &modes, &mut buf).expect("sgr wheel up");
    assert_eq!(&buf[..n], b"\x1b[<64;1;1M");

    // Motion filtered out in ButtonEvent, allowed in AnyEvent
    let motion = MouseInputEvent {
        kind: MouseEventKind::Motion,
        button: MouseButton::None,
        modifiers: KeyModifiers::NONE,
        col: 3,
        row: 2,
    };
    assert_eq!(encode_mouse_into(&motion, &modes, &mut buf).unwrap(), 0);
    modes.mouse_tracking = MouseTrackingMode::AnyEvent;
    let n = encode_mouse_into(&motion, &modes, &mut buf).expect("sgr motion");
    assert_eq!(&buf[..n], b"\x1b[<35;4;3M");

    // X10 coordinate clamping (col=500, row=500 -> clamped to 223 -> +32 = 255)
    modes.mouse_encoding = MouseEncoding::X10;
    let far = MouseInputEvent {
        kind: MouseEventKind::Press,
        button: MouseButton::Right,
        modifiers: KeyModifiers::NONE,
        col: 500,
        row: 500,
    };
    let n = encode_mouse_into(&far, &modes, &mut buf).expect("x10 clamped");
    assert_eq!(&buf[..n], &[0x1b, b'[', b'M', 2 + 32, 255, 255]);
}

#[test]
fn z_order_popup_floating_tiled_occlusion_and_idle_policy() {
    let mut router = PaneInputRouter::new();
    assert_eq!(router.idle_policy(), IdleWaitPolicy::EventDrivenZeroWakeup);
    assert!(!router.idle_policy().spawns_polling_thread());
    assert!(!router.idle_policy().uses_timer());
    assert_eq!(router.idle_policy().idle_wakeups_per_sec(), 0);

    let panes = [
        // 0: Tiled pane underneath floating pane
        make_pane(0, 0, 80, 24, PANE_WANTS_MOUSE | PANE_UNDER_FLOATING),
        // 1: Floating pane covering (10..50, 5..15)
        make_pane(10, 5, 40, 10, PANE_FLOATING | PANE_WANTS_MOUSE),
        // 2: Popup covering (20..35, 8..12)
        make_pane(20, 8, 15, 4, PANE_POPUP | PANE_WANTS_MOUSE | PANE_FOCUSED),
    ];
    let epoch = router.update_layout(&panes);
    assert_eq!(epoch, 1);
    assert_eq!(router.focused_pane(), Some(2));

    // Inside popup -> hits popup (2)
    let hit_popup = router.hit_test(&panes, 25, 9).expect("hit popup");
    assert_eq!(hit_popup.pane_index, 2);
    assert_eq!(hit_popup.local_col, 5);
    assert_eq!(hit_popup.local_row, 1);

    // Inside floating but outside popup -> hits floating (1)
    let hit_float = router.hit_test(&panes, 12, 6).expect("hit floating");
    assert_eq!(hit_float.pane_index, 1);
    assert_eq!(hit_float.local_col, 2);
    assert_eq!(hit_float.local_row, 1);

    // Outside floating & popup -> hits tiled (0)
    let hit_tiled = router.hit_test(&panes, 2, 2).expect("hit tiled");
    assert_eq!(hit_tiled.pane_index, 0);

    // Floating pane without PANE_WANTS_MOUSE still occludes tiled pane underneath,
    // and route_mouse returns None because top pane does not want mouse.
    let panes_no_mouse = [
        make_pane(0, 0, 80, 24, PANE_WANTS_MOUSE | PANE_UNDER_FLOATING),
        make_pane(10, 5, 40, 10, PANE_FLOATING),
    ];
    router.update_layout(&panes_no_mouse);
    let click = MouseInputEvent {
        kind: MouseEventKind::Press,
        button: MouseButton::Left,
        modifiers: KeyModifiers::NONE,
        col: 15,
        row: 8,
    };
    assert!(router.route_mouse(&panes_no_mouse, &click).is_none());
    assert_eq!(router.focused_pane(), Some(1));
}

#[test]
fn rapid_10000_pane_switch_routing_drops_or_misroutes_zero_events() {
    let mut router = PaneInputRouter::new();
    let panes = [
        make_pane(0, 0, 40, 24, PANE_WANTS_MOUSE | PANE_FOCUSED),
        make_pane(40, 0, 40, 24, PANE_WANTS_MOUSE),
        make_pane(10, 4, 30, 12, PANE_FLOATING | PANE_WANTS_MOUSE),
    ];
    let mut prev_epoch = router.update_layout(&panes);

    for i in 0..10_000usize {
        let target_idx = i % panes.len();
        let new_epoch = router
            .set_focus(target_idx, &panes)
            .expect("valid pane index");
        assert!(new_epoch > prev_epoch);
        prev_epoch = new_epoch;

        let routed = router.route_key(&panes).expect("must route key");
        assert_eq!(routed.pane_index, target_idx);
        assert_eq!(routed.epoch, new_epoch);
    }
}

#[test]
fn f1_lock_modifiers_do_not_trigger_csi_or_mok_or_pollute_legacy() {
    let mut buf = [0u8; 64];

    assert_eq!(
        KeyModifiers::CAPS_LOCK
            .union(KeyModifiers::NUM_LOCK)
            .without_locks(),
        KeyModifiers::NONE
    );
    assert!(!KeyModifiers::CAPS_LOCK.has_action_mods());
    assert!(!KeyModifiers::NUM_LOCK.has_action_mods());
    assert!(
        KeyModifiers::CTRL
            .union(KeyModifiers::CAPS_LOCK)
            .has_action_mods()
    );
    assert_eq!(
        KeyModifiers::CTRL
            .union(KeyModifiers::CAPS_LOCK)
            .without_locks(),
        KeyModifiers::CTRL
    );

    // Legacy Char with CAPS_LOCK uses text when no action modifiers are held
    let legacy_modes = TerminalModeState::default();
    let caps_a = KeyEvent {
        key: LogicalKey::Char('a'),
        modifiers: KeyModifiers::CAPS_LOCK,
        kind: KeyEventKind::Press,
        shifted_key: None,
        base_key: None,
        text: Some("A"),
    };
    let n = encode_key_into(&caps_a, &legacy_modes, &mut buf).expect("legacy caps a");
    assert_eq!(&buf[..n], b"A");

    // Legacy functional key with NUM_LOCK stays unmodified CSI A
    let num_up = KeyEvent::press(LogicalKey::Up, KeyModifiers::NUM_LOCK);
    let n = encode_key_into(&num_up, &legacy_modes, &mut buf).expect("legacy num up");
    assert_eq!(&buf[..n], b"\x1b[A");

    // modifyOtherKeys Mode1 ignores lock-only modifiers
    let mok_modes = TerminalModeState {
        modify_other_keys: ModifyOtherKeysMode::Mode1,
        ..Default::default()
    };
    let caps_enter = KeyEvent::press(LogicalKey::Enter, KeyModifiers::CAPS_LOCK);
    let n = encode_key_into(&caps_enter, &mok_modes, &mut buf).expect("mok caps enter");
    assert_eq!(&buf[..n], b"\r");

    // Kitty DISAMBIGUATE ignores lock-only modifiers on Enter
    let disambig_modes = TerminalModeState {
        kitty_flags: KittyKeyboardFlags::DISAMBIGUATE,
        ..Default::default()
    };
    let n = encode_key_into(&caps_enter, &disambig_modes, &mut buf)
        .expect("kitty caps enter");
    assert_eq!(&buf[..n], b"\r");

    // Kitty DISAMBIGUATE strips lock bits on Escape when no action mods/event type
    let caps_esc = KeyEvent::press(LogicalKey::Escape, KeyModifiers::CAPS_LOCK);
    let n =
        encode_key_into(&caps_esc, &disambig_modes, &mut buf).expect("kitty caps esc");
    assert_eq!(&buf[..n], b"\x1b[27u");

    // Kitty DISAMBIGUATE preserves lock bits when action mods emit Kitty CSI
    let ctrl_caps_a = KeyEvent::press(
        LogicalKey::Char('a'),
        KeyModifiers::CTRL.union(KeyModifiers::CAPS_LOCK),
    );
    let n = encode_key_into(&ctrl_caps_a, &disambig_modes, &mut buf)
        .expect("kitty ctrl+caps a");
    assert_eq!(&buf[..n], b"\x1b[97;69u");

    // Kitty REPORT_ALL_KEYS preserves lock bits
    let all_modes = TerminalModeState {
        kitty_flags: KittyKeyboardFlags::REPORT_ALL_KEYS,
        ..Default::default()
    };
    let n = encode_key_into(&caps_a, &all_modes, &mut buf).expect("kitty all caps a");
    assert_eq!(&buf[..n], b"\x1b[97;65u");
}

#[test]
fn f2_disambiguate_report_events_repeat_and_release_rules() {
    let mut buf = [0u8; 64];
    let modes = TerminalModeState {
        kitty_flags: KittyKeyboardFlags::DISAMBIGUATE
            .union(KittyKeyboardFlags::REPORT_EVENTS),
        ..Default::default()
    };

    // Repeat on non-CSI-encoded keys falls through to legacy/text
    let rep_a = KeyEvent {
        kind: KeyEventKind::Repeat,
        ..KeyEvent::press(LogicalKey::Char('a'), KeyModifiers::NONE)
    };
    let n = encode_key_into(&rep_a, &modes, &mut buf).expect("repeat a");
    assert_eq!(&buf[..n], b"a");

    let rep_enter = KeyEvent {
        kind: KeyEventKind::Repeat,
        ..KeyEvent::press(LogicalKey::Enter, KeyModifiers::NONE)
    };
    let n = encode_key_into(&rep_enter, &modes, &mut buf).expect("repeat enter");
    assert_eq!(&buf[..n], b"\r");

    // Repeat on functional key or DISAMBIGUATE match uses Kitty :2
    let rep_up = KeyEvent {
        kind: KeyEventKind::Repeat,
        ..KeyEvent::press(LogicalKey::Up, KeyModifiers::NONE)
    };
    let n = encode_key_into(&rep_up, &modes, &mut buf).expect("repeat up");
    assert_eq!(&buf[..n], b"\x1b[1;1:2A");

    let rep_esc = KeyEvent {
        kind: KeyEventKind::Repeat,
        ..KeyEvent::press(LogicalKey::Escape, KeyModifiers::NONE)
    };
    let n = encode_key_into(&rep_esc, &modes, &mut buf).expect("repeat esc");
    assert_eq!(&buf[..n], b"\x1b[27;1:2u");

    // Release without REPORT_ALL_KEYS suppresses unmodified Enter/Tab/Backspace
    for key in [LogicalKey::Enter, LogicalKey::Tab, LogicalKey::Backspace] {
        let rel = KeyEvent {
            kind: KeyEventKind::Release,
            ..KeyEvent::press(key, KeyModifiers::NONE)
        };
        let n = encode_key_into(&rel, &modes, &mut buf).expect("suppress release");
        assert_eq!(n, 0, "expected unmodified {key:?} release to be suppressed");
    }

    // Modified Enter release and other key releases still report :3
    let rel_shift_enter = KeyEvent {
        kind: KeyEventKind::Release,
        ..KeyEvent::press(LogicalKey::Enter, KeyModifiers::SHIFT)
    };
    let n =
        encode_key_into(&rel_shift_enter, &modes, &mut buf).expect("release shift enter");
    assert_eq!(&buf[..n], b"\x1b[13;2:3u");

    let rel_a = KeyEvent {
        kind: KeyEventKind::Release,
        ..KeyEvent::press(LogicalKey::Char('a'), KeyModifiers::NONE)
    };
    let n = encode_key_into(&rel_a, &modes, &mut buf).expect("release a");
    assert_eq!(&buf[..n], b"\x1b[97;1:3u");

    // With REPORT_ALL_KEYS, unmodified Enter release reports :3
    let all_modes = TerminalModeState {
        kitty_flags: modes.kitty_flags.union(KittyKeyboardFlags::REPORT_ALL_KEYS),
        ..Default::default()
    };
    let rel_enter = KeyEvent {
        kind: KeyEventKind::Release,
        ..KeyEvent::press(LogicalKey::Enter, KeyModifiers::NONE)
    };
    let n = encode_key_into(&rel_enter, &all_modes, &mut buf).expect("all release enter");
    assert_eq!(&buf[..n], b"\x1b[13;1:3u");
}

#[test]
fn f3_kitty_f1_f4_lowercase_shifted_and_text_filtering() {
    let mut buf = [0u8; 64];
    let all_modes = TerminalModeState {
        kitty_flags: KittyKeyboardFlags::REPORT_ALL_KEYS,
        ..Default::default()
    };

    // Kitty F1/F2/F4 use CSI P/Q/S even without modifiers; F3 uses 13~
    for (key, mods, expected) in [
        (LogicalKey::F(1), KeyModifiers::NONE, b"\x1b[P".as_slice()),
        (LogicalKey::F(2), KeyModifiers::NONE, b"\x1b[Q".as_slice()),
        (LogicalKey::F(3), KeyModifiers::NONE, b"\x1b[13~".as_slice()),
        (
            LogicalKey::F(3),
            KeyModifiers::CTRL,
            b"\x1b[13;5~".as_slice(),
        ),
        (LogicalKey::F(4), KeyModifiers::NONE, b"\x1b[S".as_slice()),
    ] {
        let ev = KeyEvent::press(key, mods);
        let n = encode_key_into(&ev, &all_modes, &mut buf).expect("encode fn key");
        assert_eq!(&buf[..n], expected, "mismatch for {key:?} with {mods:?}");
    }

    // Lowercase normalization + shifted only when SHIFT held and shifted != base_cp
    let alt_modes = TerminalModeState {
        kitty_flags: KittyKeyboardFlags::DISAMBIGUATE
            .union(KittyKeyboardFlags::REPORT_ALTERNATES),
        ..Default::default()
    };
    let ctrl_upper_a = KeyEvent {
        key: LogicalKey::Char('A'),
        modifiers: KeyModifiers::CTRL,
        kind: KeyEventKind::Press,
        shifted_key: Some('A'),
        base_key: None,
        text: None,
    };
    let n = encode_key_into(&ctrl_upper_a, &alt_modes, &mut buf).expect("ctrl upper A");
    assert_eq!(&buf[..n], b"\x1b[97;5u");

    let ctrl_shift_upper_a = KeyEvent {
        modifiers: KeyModifiers::CTRL.union(KeyModifiers::SHIFT),
        ..ctrl_upper_a
    };
    let n = encode_key_into(&ctrl_shift_upper_a, &alt_modes, &mut buf)
        .expect("ctrl+shift upper A");
    assert_eq!(&buf[..n], b"\x1b[97:65;6u");

    let same_shifted = KeyEvent {
        key: LogicalKey::Char('a'),
        modifiers: KeyModifiers::CTRL.union(KeyModifiers::SHIFT),
        kind: KeyEventKind::Press,
        shifted_key: Some('a'),
        base_key: None,
        text: None,
    };
    let n = encode_key_into(&same_shifted, &alt_modes, &mut buf).expect("same shifted");
    assert_eq!(&buf[..n], b"\x1b[97;6u");

    // REPORT_TEXT filters control characters < 0x20 and 0x7f..=0x9f
    let text_modes = TerminalModeState {
        kitty_flags: KittyKeyboardFlags::REPORT_ALL_KEYS
            .union(KittyKeyboardFlags::REPORT_TEXT),
        ..Default::default()
    };
    let only_ctrl_text = KeyEvent {
        key: LogicalKey::Char('a'),
        modifiers: KeyModifiers::NONE,
        kind: KeyEventKind::Press,
        shifted_key: None,
        base_key: None,
        text: Some("\x01\x1f\x7f\u{80}\u{9f}"),
    };
    let n =
        encode_key_into(&only_ctrl_text, &text_modes, &mut buf).expect("only ctrl text");
    assert_eq!(&buf[..n], b"\x1b[97u");

    let mixed_text = KeyEvent {
        text: Some("\x07a\x7fb"),
        ..only_ctrl_text
    };
    let n = encode_key_into(&mixed_text, &text_modes, &mut buf).expect("mixed text");
    assert_eq!(&buf[..n], b"\x1b[97;1;97:98u");
}

#[test]
fn s2_legacy_ascii_ctrl_table_parity() {
    let modes = TerminalModeState::default();
    let mut buf = [0u8; 64];
    for (ch, expected) in [
        ('/', 0x1fu8),
        ('?', 0x7f),
        ('~', 0x1e),
        ('2', 0x00),
        ('3', 0x1b),
        ('4', 0x1c),
        ('5', 0x1d),
        ('6', 0x1e),
        ('7', 0x1f),
        ('8', 0x7f),
    ] {
        let ev = KeyEvent::press(LogicalKey::Char(ch), KeyModifiers::CTRL);
        let n = encode_key_into(&ev, &modes, &mut buf).expect("encode ctrl char");
        assert_eq!(&buf[..n], &[expected], "ctrl+{ch:?} mismatch");
    }
}

#[test]
fn s3_sgr_mouse_max_u16_coordinates_encode_65536() {
    let modes = TerminalModeState {
        mouse_tracking: MouseTrackingMode::X10,
        mouse_encoding: MouseEncoding::Sgr,
        ..Default::default()
    };
    let mut buf = [0u8; 32];
    let ev = MouseInputEvent {
        kind: MouseEventKind::Press,
        button: MouseButton::Left,
        modifiers: KeyModifiers::NONE,
        col: u16::MAX,
        row: u16::MAX,
    };
    let n = encode_mouse_into(&ev, &modes, &mut buf).expect("sgr max u16");
    assert_eq!(&buf[..n], b"\x1b[<0;65536;65536M");
}

#[test]
fn r2_b1_kitty_disambiguate_f1_f4_unmodified_lock_only_and_f3_events() {
    let mut buf = [0u8; 64];
    let disambig = TerminalModeState {
        kitty_flags: KittyKeyboardFlags::DISAMBIGUATE,
        ..Default::default()
    };

    for (key, expected) in [
        (LogicalKey::F(1), b"\x1b[P".as_slice()),
        (LogicalKey::F(2), b"\x1b[Q".as_slice()),
        (LogicalKey::F(3), b"\x1b[13~".as_slice()),
        (LogicalKey::F(4), b"\x1b[S".as_slice()),
    ] {
        let ev = KeyEvent::press(key, KeyModifiers::NONE);
        let n = encode_key_into(&ev, &disambig, &mut buf).expect("disambig fn key");
        assert_eq!(&buf[..n], expected, "unmodified {key:?} mismatch");

        let lock_ev = KeyEvent::press(key, KeyModifiers::CAPS_LOCK);
        let n =
            encode_key_into(&lock_ev, &disambig, &mut buf).expect("disambig lock fn key");
        assert_eq!(&buf[..n], expected, "lock-only {key:?} mismatch");
    }

    let disambig_events = TerminalModeState {
        kitty_flags: KittyKeyboardFlags::DISAMBIGUATE
            .union(KittyKeyboardFlags::REPORT_EVENTS),
        ..Default::default()
    };
    for (kind, expected) in [
        (KeyEventKind::Press, b"\x1b[13~".as_slice()),
        (KeyEventKind::Repeat, b"\x1b[13;1:2~".as_slice()),
        (KeyEventKind::Release, b"\x1b[13;1:3~".as_slice()),
    ] {
        let ev = KeyEvent {
            kind,
            ..KeyEvent::press(LogicalKey::F(3), KeyModifiers::NONE)
        };
        let n =
            encode_key_into(&ev, &disambig_events, &mut buf).expect("disambig+events F3");
        assert_eq!(&buf[..n], expected, "F3 {kind:?} mismatch");
    }
}

#[test]
fn r2_b2_legacy_char_ctrl_shifted_alt_and_text_precedence() {
    let mut buf = [0u8; 64];
    let modes = TerminalModeState::default();

    // SHIFT + text emits text
    let shift_text = KeyEvent {
        key: LogicalKey::Char('a'),
        modifiers: KeyModifiers::SHIFT,
        kind: KeyEventKind::Press,
        shifted_key: Some('A'),
        base_key: None,
        text: Some("A"),
    };
    let n = encode_key_into(&shift_text, &modes, &mut buf).expect("shift text");
    assert_eq!(&buf[..n], b"A");

    // SHIFT without text uses shifted_key
    let shift_no_text = KeyEvent {
        text: None,
        ..shift_text
    };
    let n = encode_key_into(&shift_no_text, &modes, &mut buf).expect("shift no text");
    assert_eq!(&buf[..n], b"A");

    // Empty text falls back to character (shifted when SHIFT held)
    let empty_text = KeyEvent {
        text: Some(""),
        ..shift_text
    };
    let n = encode_key_into(&empty_text, &modes, &mut buf).expect("empty text");
    assert_eq!(&buf[..n], b"A");

    // ALT + SHIFT + text prepends ESC and emits text
    let alt_shift = KeyEvent {
        modifiers: KeyModifiers::ALT.union(KeyModifiers::SHIFT),
        ..shift_text
    };
    let n = encode_key_into(&alt_shift, &modes, &mut buf).expect("alt+shift text");
    assert_eq!(&buf[..n], b"\x1bA");

    // CTRL + SHIFT checks shifted_key for C0 byte before ch ('-' -> '_' -> 0x1f)
    let ctrl_shift_underscore = KeyEvent {
        key: LogicalKey::Char('-'),
        modifiers: KeyModifiers::CTRL.union(KeyModifiers::SHIFT),
        kind: KeyEventKind::Press,
        shifted_key: Some('_'),
        base_key: None,
        text: Some("_"),
    };
    let n = encode_key_into(&ctrl_shift_underscore, &modes, &mut buf)
        .expect("ctrl+shift underscore");
    assert_eq!(&buf[..n], b"\x1f");

    // CTRL + ALT + SHIFT prepends ESC before C0 byte
    let ctrl_alt_shift_underscore = KeyEvent {
        modifiers: KeyModifiers::CTRL
            .union(KeyModifiers::ALT)
            .union(KeyModifiers::SHIFT),
        ..ctrl_shift_underscore
    };
    let n = encode_key_into(&ctrl_alt_shift_underscore, &modes, &mut buf)
        .expect("ctrl+alt+shift underscore");
    assert_eq!(&buf[..n], b"\x1b\x1f");
}

#[test]
fn r2_s1_modify_other_keys_uses_shifted_key_when_shift_held() {
    let mut buf = [0u8; 64];
    let modes = TerminalModeState {
        modify_other_keys: ModifyOtherKeysMode::Mode2,
        ..Default::default()
    };

    let ctrl_shift_a = KeyEvent {
        key: LogicalKey::Char('a'),
        modifiers: KeyModifiers::CTRL.union(KeyModifiers::SHIFT),
        kind: KeyEventKind::Press,
        shifted_key: Some('A'),
        base_key: None,
        text: None,
    };
    let n = encode_key_into(&ctrl_shift_a, &modes, &mut buf).expect("mok2 ctrl+shift+a");
    assert_eq!(&buf[..n], b"\x1b[27;6;65~");

    // Without SHIFT, shifted_key is ignored
    let ctrl_a = KeyEvent {
        modifiers: KeyModifiers::CTRL,
        ..ctrl_shift_a
    };
    let n = encode_key_into(&ctrl_a, &modes, &mut buf).expect("mok2 ctrl+a");
    assert_eq!(&buf[..n], b"\x1b[27;5;97~");
}

#[test]
fn r2_s2_pane_contains_handles_u16_max_boundary_without_saturation() {
    let router = PaneInputRouter::new();
    let panes = [make_pane(u16::MAX, u16::MAX, 1, 1, PANE_WANTS_MOUSE)];
    let hit = router
        .hit_test(&panes, u16::MAX, u16::MAX)
        .expect("pane at u16::MAX with 1x1 size must contain (u16::MAX, u16::MAX)");
    assert_eq!(hit.pane_index, 0);
    assert_eq!((hit.local_col, hit.local_row), (0, 0));
}
