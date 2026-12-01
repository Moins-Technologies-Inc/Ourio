//! Regression tests for round-1 review findings F1–F10.

use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use flate2::Compression;
use flate2::write::ZlibEncoder;
use ourio_osc_parity::{
    AttentionBadge, KittyAction, KittyAssembler, PaneId, ParityError, ParityEvent,
    ParityLimits, ParityTracker, ProgressState, RawFrame, StreamParser, parse_osc7,
    parse_osc133, parse_osc7501, validate_shm_path,
};

static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

struct ShmFileGuard {
    path: PathBuf,
}

impl ShmFileGuard {
    fn create(tag: &str, bytes: &[u8]) -> Self {
        let id = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let path = PathBuf::from(format!("/dev/shm/ourio_r1_{pid}_{id}_{tag}"));
        fs::write(&path, bytes).expect("write shm test file");
        Self { path }
    }

    fn file_name(&self) -> String {
        self.path
            .file_name()
            .expect("file name")
            .to_string_lossy()
            .into_owned()
    }
}

impl Drop for ShmFileGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

struct ShmSubdirGuard {
    dir: PathBuf,
    file: PathBuf,
}

impl ShmSubdirGuard {
    fn create(tag: &str, bytes: &[u8]) -> Self {
        let id = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let dir = PathBuf::from(format!("/dev/shm/ourio_r1_dir_{pid}_{id}_{tag}"));
        fs::create_dir(&dir).expect("create shm subdir");
        let file = dir.join("nested.bin");
        fs::write(&file, bytes).expect("write nested shm file");
        Self { dir, file }
    }
}

impl Drop for ShmSubdirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.file);
        let _ = fs::remove_dir(&self.dir);
    }
}

fn feed_byte_by_byte(
    tracker: &mut ParityTracker,
    pane: &PaneId,
    bytes: &[u8],
) -> (Vec<ParityEvent>, Vec<ParityError>) {
    let mut events = Vec::new();
    let mut errors = Vec::new();
    for b in bytes {
        for outcome in tracker.feed(pane, std::slice::from_ref(b)) {
            match outcome {
                Ok(ev) => events.push(ev),
                Err(err) => errors.push(err),
            }
        }
    }
    (events, errors)
}

fn zlib_compress(raw: &[u8]) -> Vec<u8> {
    let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
    enc.write_all(raw).expect("zlib write");
    enc.finish().expect("zlib finish")
}

// ============================================================================
// F1: UTF-8 multi-byte continuations vs C1 controls
// ============================================================================

#[test]
fn f1_utf8_multibyte_continuations_never_match_c1_in_output_or_payloads() {
    let mut tracker = ParityTracker::new(ParityLimits::default());
    let pane = PaneId::new("ws", "tab", 1);
    tracker.focus_pane(&pane);

    // Output containing emoji 🚀 (F0 9F 9A 80), curly quotes “ (E2 80 9C) / ” (E2 80 9D),
    // and Ü (C3 9C) must NOT start fake APC/OSC or terminate frames prematurely.
    let mut stream = Vec::new();
    stream.extend_from_slice("prompt 🚀 “hello” Ü > ".as_bytes());
    stream.extend_from_slice("\x1b]7;file://localhost/tmp/Ü_“dir”_🚀\x07".as_bytes());
    stream.extend_from_slice("\x1b]133;A;label=Ü_“ok”_🚀\x1b\\".as_bytes());
    // UTF-8 encoded C1 OSC (0xC2 0x9D) terminated by UTF-8 encoded C1 ST (0xC2 0x9C)
    stream.extend_from_slice(b"\xC2\x9D7;file://localhost/tmp/utf8_c1\xC2\x9C");
    // Standalone 8-bit C1 OSC (0x9D) terminated by 8-bit C1 ST (0x9C)
    stream.extend_from_slice(b"\x9D133;B\x9C");

    let (events, errors) = feed_byte_by_byte(&mut tracker, &pane, &stream);
    assert!(errors.is_empty(), "unexpected errors: {errors:?}");
    assert_eq!(events.len(), 4, "expected 4 events, got: {events:?}");
    assert_eq!(
        tracker
            .focused_cwd()
            .map(|c| c.as_path().to_string_lossy().into_owned()),
        Some("/tmp/utf8_c1".to_owned())
    );
}

// ============================================================================
// F2: ESC <b != '\\'> aborts broken sequence and dispatches via Escape; CAN/SUB cancel
// ============================================================================

#[test]
fn f2_esc_non_backslash_aborts_broken_osc_apc_overflow_and_dispatches_escape() {
    let mut parser = StreamParser::new(16);

    // Broken OSC interrupted by ESC ] starting a new OSC
    let mut frames = Vec::new();
    for &b in b"\x1b]7;broken\x1b]7;file:///tmp/ok\x07" {
        frames.extend(parser.push(&[b]));
    }
    assert_eq!(
        frames,
        vec![Ok(RawFrame::Osc(b"7;file:///tmp/ok".to_vec()))]
    );

    // Broken APC interrupted by ESC _ starting a new APC
    frames.clear();
    for &b in b"\x1b_Gbroken\x1b_Ga=q;\x1b\\" {
        frames.extend(parser.push(&[b]));
    }
    assert_eq!(frames, vec![Ok(RawFrame::Apc(b"Ga=q;".to_vec()))]);

    // Overflowed OSC interrupted by ESC ] starting a new valid OSC
    frames.clear();
    let mut overflow_then_valid = b"\x1b]7;".to_vec();
    overflow_then_valid.extend_from_slice(&[b'x'; 32]);
    overflow_then_valid.extend_from_slice(b"\x1b]7;file:///tmp/r\x07");
    for &b in &overflow_then_valid {
        frames.extend(parser.push(&[b]));
    }
    assert!(
        frames
            .iter()
            .any(|f| f == &Ok(RawFrame::Osc(b"7;file:///tmp/r".to_vec()))),
        "expected recovered OSC frame after overflow + ESC ], got: {frames:?}"
    );
}

#[test]
fn f2_can_and_sub_cancel_in_flight_sequences_to_ground() {
    let mut parser = StreamParser::new(64);
    let mut frames = Vec::new();
    // CAN (0x18) cancels OSC; SUB (0x1A) cancels APC; following valid OSC parses cleanly.
    for &b in b"\x1b]7;aborted\x18\x1b_Gaborted\x1a\x1b]7;file:///tmp/after\x07" {
        frames.extend(parser.push(&[b]));
    }
    assert_eq!(
        frames,
        vec![Ok(RawFrame::Osc(b"7;file:///tmp/after".to_vec()))]
    );
}

// ============================================================================
// F3 & F9: /dev/shm hardening (length cap, no subdirs, t=s shm_open names)
// ============================================================================

#[test]
fn f3_shm_rejects_oversized_path_and_subdirectories() {
    let mut oversized = b"/dev/shm/".to_vec();
    oversized.extend_from_slice(&[b'a'; 4100]);
    assert!(matches!(
        validate_shm_path(&oversized),
        Err(ParityError::InvalidSharedFile { .. })
    ));

    let subdir = ShmSubdirGuard::create("nested", b"secret");
    let nested_bytes = subdir.file.to_str().expect("utf8").as_bytes();
    assert!(
        matches!(
            validate_shm_path(nested_bytes),
            Err(ParityError::InvalidSharedFile { .. })
        ),
        "subdirectories under /dev/shm must be rejected"
    );
}

#[test]
fn f9_kitty_t_s_supports_shm_open_style_names() {
    let guard = ShmFileGuard::create("shmname", b"kitty-shm-open-bytes");
    let name = guard.file_name();

    let mut tracker = ParityTracker::new(ParityLimits::default());
    let pane = PaneId::new("ws", "gfx", 9);

    for candidate in [format!("/{name}"), name] {
        let b64 = BASE64.encode(candidate.as_bytes());
        let frame = format!("\x1b_Ga=T,t=s,i=71;{b64}\x1b\\");
        let (events, errors) = feed_byte_by_byte(&mut tracker, &pane, frame.as_bytes());
        assert!(
            errors.is_empty(),
            "candidate {candidate} failed: {errors:?}"
        );
        assert_eq!(events.len(), 1);
        match &events[0] {
            ParityEvent::KittyImage { image, .. } => {
                assert_eq!(image.payload, b"kitty-shm-open-bytes");
            }
            other => panic!("expected KittyImage, got {other:?}"),
        }
    }
}

// ============================================================================
// F4: Zlib remaining budget, Delete/control frames, same-id replacement,
//     max_images cap, and PendingTransfer accounting under max_total_bytes
// ============================================================================

#[test]
fn f4_zlib_respects_max_image_bytes_and_remaining_total_budget() {
    let limits = ParityLimits {
        max_decompressed_bytes: 1024 * 1024,
        max_image_bytes: 64,
        max_total_bytes: 96,
        ..ParityLimits::default()
    };
    let mut tracker = ParityTracker::new(limits);
    let pane = PaneId::new("ws", "gfx", 4);

    // 1. Decompressed size 128 > max_image_bytes (64), even though < max_decompressed_bytes
    let big_z = zlib_compress(&[0xAB; 128]);
    let frame1 = format!("\x1b_Ga=T,t=d,o=z,i=1;{}\x1b\\", BASE64.encode(&big_z));
    let (events, errors) = feed_byte_by_byte(&mut tracker, &pane, frame1.as_bytes());
    assert!(events.is_empty());
    assert!(
        matches!(
            errors.as_slice(),
            [ParityError::DecompressionLimitExceeded { limit: 64 }]
        ),
        "expected DecompressionLimitExceeded(64), got {errors:?}"
    );

    // 2. Store 60 bytes -> remaining total budget is 36 bytes.
    let ok_frame = format!("\x1b_Ga=T,t=d,i=2;{}\x1b\\", BASE64.encode([1u8; 60]));
    let (events, errors) = feed_byte_by_byte(&mut tracker, &pane, ok_frame.as_bytes());
    assert!(errors.is_empty());
    assert_eq!(events.len(), 1);
    assert_eq!(tracker.total_image_bytes(), 60);

    // 3. Zlib payload expanding to 50 bytes (< max_image_bytes 64, but > remaining 36)
    let over_rem_z = zlib_compress(&[0xCD; 50]);
    let frame2 = format!("\x1b_Ga=T,t=d,o=z,i=3;{}\x1b\\", BASE64.encode(&over_rem_z));
    let (events, errors) = feed_byte_by_byte(&mut tracker, &pane, frame2.as_bytes());
    assert!(events.is_empty());
    assert!(
        matches!(
            errors.as_slice(),
            [ParityError::TotalMemoryLimitExceeded { limit: 96 }]
        ),
        "expected TotalMemoryLimitExceeded(96), got {errors:?}"
    );
}

#[test]
fn f4_delete_evicts_control_frames_not_stored_and_same_id_replaces() {
    let mut tracker = ParityTracker::new(ParityLimits::default());
    let pane = PaneId::new("ws", "gfx", 5);

    // Store id=1 (10 bytes) and id=2 (20 bytes)
    let f1 = format!("\x1b_Ga=T,t=d,i=1;{}\x1b\\", BASE64.encode([1u8; 10]));
    let f2 = format!("\x1b_Ga=T,t=d,i=2;{}\x1b\\", BASE64.encode([2u8; 20]));
    let (_, e1) = feed_byte_by_byte(&mut tracker, &pane, f1.as_bytes());
    let (_, e2) = feed_byte_by_byte(&mut tracker, &pane, f2.as_bytes());
    assert!(e1.is_empty() && e2.is_empty());
    assert_eq!(tracker.total_image_bytes(), 30);
    assert_eq!(tracker.pane_state(&pane).expect("pane").images().len(), 2);

    // Query and Place control frames must NOT be stored in state.images
    let (_, eq) = feed_byte_by_byte(&mut tracker, &pane, b"\x1b_Ga=q,i=1;\x1b\\");
    let (_, ep) = feed_byte_by_byte(&mut tracker, &pane, b"\x1b_Ga=p,i=1;\x1b\\");
    assert!(eq.is_empty() && ep.is_empty());
    assert_eq!(
        tracker.pane_state(&pane).expect("pane").images().len(),
        2,
        "Query/Place must not be stored in state.images"
    );

    // Replace id=1 with 15 bytes -> count stays 2, total becomes 35
    let f1_rep = format!("\x1b_Ga=T,t=d,i=1;{}\x1b\\", BASE64.encode([9u8; 15]));
    let (_, er) = feed_byte_by_byte(&mut tracker, &pane, f1_rep.as_bytes());
    assert!(er.is_empty());
    assert_eq!(tracker.pane_state(&pane).expect("pane").images().len(), 2);
    assert_eq!(tracker.total_image_bytes(), 35);

    // Delete id=1 -> evicts 15 bytes, count becomes 1, total becomes 20
    let (ev_del, ed) = feed_byte_by_byte(&mut tracker, &pane, b"\x1b_Ga=d,i=1;\x1b\\");
    assert!(ed.is_empty());
    assert!(matches!(
        ev_del.as_slice(),
        [ParityEvent::KittyImage { image, .. }] if image.action == KittyAction::Delete
    ));
    assert_eq!(tracker.pane_state(&pane).expect("pane").images().len(), 1);
    assert_eq!(tracker.total_image_bytes(), 20);

    // Delete without id -> evicts all remaining images for pane
    let (_, ed_all) = feed_byte_by_byte(&mut tracker, &pane, b"\x1b_Ga=d;\x1b\\");
    assert!(ed_all.is_empty());
    assert_eq!(tracker.pane_state(&pane).expect("pane").images().len(), 0);
    assert_eq!(tracker.total_image_bytes(), 0);
}

#[test]
fn f4_pending_transfers_counted_under_max_total_bytes_and_max_images_enforced() {
    let limits = ParityLimits {
        max_chunk_bytes: 256,
        max_image_bytes: 512,
        max_total_bytes: 200,
        ..ParityLimits::default()
    };
    let mut tracker = ParityTracker::new(limits);
    let p1 = PaneId::new("ws", "gfx", 10);
    let p2 = PaneId::new("ws", "gfx", 11);

    // Pane 1 starts m=1 with 120 base64 bytes (<= 200)
    let c1 = BASE64.encode([0x11u8; 90]); // 120 b64 bytes
    let f1 = format!("\x1b_Ga=T,t=d,i=1,m=1;{c1}\x1b\\");
    let (_, e1) = feed_byte_by_byte(&mut tracker, &p1, f1.as_bytes());
    assert!(e1.is_empty(), "first pending chunk should fit: {e1:?}");

    // Pane 2 starts m=1 with 120 base64 bytes -> 240 > max_total_bytes (200) -> rejected!
    let f2 = format!("\x1b_Ga=T,t=d,i=2,m=1;{c1}\x1b\\");
    let (_, e2) = feed_byte_by_byte(&mut tracker, &p2, f2.as_bytes());
    assert!(
        matches!(
            e2.as_slice(),
            [ParityError::TotalMemoryLimitExceeded { limit: 200 }]
        ),
        "multi-pane pending transfers must respect max_total_bytes, got: {e2:?}"
    );

    // Enforce bounded max_images count even for tiny 1-byte images
    let mut tracker2 = ParityTracker::new(ParityLimits::default());
    let p3 = PaneId::new("ws", "gfx", 12);
    let mut rejected = false;
    for id in 1u32..=300 {
        let frame = format!("\x1b_Ga=T,t=d,i={id};AQ==\x1b\\");
        let (_, errs) = feed_byte_by_byte(&mut tracker2, &p3, frame.as_bytes());
        if !errs.is_empty() {
            rejected = true;
            break;
        }
    }
    assert!(
        rejected,
        "expected bounded max_images cap to reject unbounded images"
    );
}

// ============================================================================
// F5: OSC 133 cmdline/cmd*/command* rejection, pair_count before alloc,
//     bare 133;D clears stale exit code
// ============================================================================

#[test]
fn f5_osc133_rejects_cmd_variants_enforces_pair_count_and_clears_exit_code() {
    for forbidden in [
        b"C;cmdline=ls".as_slice(),
        b"C;cmdline_url=ls%20-la".as_slice(),
        b"C;cmd_raw=secret".as_slice(),
        b"C;COMMAND_LINE=secret".as_slice(),
    ] {
        assert!(
            matches!(
                parse_osc133(forbidden, 16),
                Err(ParityError::InvalidOsc133 { .. })
            ),
            "forbidden metadata accepted: {forbidden:?}"
        );
    }

    // Duplicate keys must still count toward max_metadata_pairs
    assert!(
        matches!(
            parse_osc133(b"A;k=1;k=2;k=3", 2),
            Err(ParityError::InvalidOsc133 { .. })
        ),
        "duplicate keys must not bypass max_metadata_pairs"
    );

    // Bare 133;D must clear stale last_exit_code
    let mut tracker = ParityTracker::new(ParityLimits::default());
    let pane = PaneId::new("ws", "sh", 1);
    let (_, e1) = feed_byte_by_byte(&mut tracker, &pane, b"\x1b]133;D;42\x07");
    assert!(e1.is_empty());
    assert_eq!(
        tracker
            .pane_state(&pane)
            .expect("pane")
            .command_lifecycle()
            .last_exit_code(),
        Some(42)
    );

    let (_, e2) = feed_byte_by_byte(&mut tracker, &pane, b"\x1b]133;D\x07");
    assert!(e2.is_empty());
    assert_eq!(
        tracker
            .pane_state(&pane)
            .expect("pane")
            .command_lifecycle()
            .last_exit_code(),
        None,
        "bare 133;D must clear stale exit code"
    );
}

// ============================================================================
// F6: Kitty continuation header validation
// ============================================================================

#[test]
fn f6_kitty_continuation_rejects_conflicting_headers_and_aborts_pending() {
    let mut assembler = KittyAssembler::new(ParityLimits::default());

    // Start m=1 transfer with i=10, t=d, f=32
    assert_eq!(
        assembler.push_apc(b"Ga=T,t=d,f=32,i=10,m=1;AQID").unwrap(),
        None
    );

    // Conflicting non-transmit action a=d must error and abort pending
    assert!(matches!(
        assembler.push_apc(b"Ga=d,i=10;"),
        Err(ParityError::InvalidKitty { .. })
    ));

    // Pending was aborted, so a fresh single-chunk transfer now succeeds cleanly
    let img = assembler
        .push_apc(b"Ga=T,t=d,i=11;BAUG")
        .unwrap()
        .expect("fresh image after abort");
    assert_eq!(img.id, Some(11));
    assert_eq!(img.payload, vec![4, 5, 6]);

    // Conflicting id in continuation chunk must error and abort pending
    assert_eq!(
        assembler.push_apc(b"Ga=T,t=d,f=32,i=20,m=1;AQID").unwrap(),
        None
    );
    assert!(matches!(
        assembler.push_apc(b"Gi=21,m=0;BAUG"),
        Err(ParityError::InvalidKitty { .. })
    ));
}

// ============================================================================
// F7: OSC 7501 length/field bounds, empty positional slots, duplicate keys,
//     AttentionBadge::from_pane normalization
// ============================================================================

#[test]
fn f7_osc7501_bounds_empty_positional_slots_duplicate_keys_and_badge_normalization() {
    // Oversized body > 512 bytes rejected
    let huge = format!("state=normal;progress={}", "1".repeat(600));
    assert!(matches!(
        parse_osc7501(huge.as_bytes()),
        Err(ParityError::InvalidOsc7501 { .. })
    ));

    // Positional empty middle slot: indeterminate;;1 => percent: None, attention: true
    let u = parse_osc7501(b"indeterminate;;1").expect("indeterminate;;1 should parse");
    assert_eq!(u.state, ProgressState::Indeterminate);
    assert_eq!(u.percent, None);
    assert!(u.attention);

    // Duplicate keys in k=v mode rejected
    assert!(matches!(
        parse_osc7501(b"state=normal;state=error"),
        Err(ParityError::InvalidOsc7501 { .. })
    ));
    assert!(matches!(
        parse_osc7501(b"state=normal;progress=10;percent=20"),
        Err(ParityError::InvalidOsc7501 { .. })
    ));

    // AttentionBadge::from_pane normalizes percent to None for Hidden and Indeterminate
    let b_hidden = AttentionBadge::from_pane(ProgressState::Hidden, Some(50), false);
    assert_eq!(b_hidden.percent, None);
    let b_indet = AttentionBadge::from_pane(ProgressState::Indeterminate, Some(50), true);
    assert_eq!(b_indet.percent, None);
}

// ============================================================================
// F8 & F10: Semicolon-less OSC 7/133/7501 errors & OSC 7 negative tests
// ============================================================================

#[test]
fn f8_semicolon_less_known_osc_codes_emit_parity_error() {
    let mut tracker = ParityTracker::new(ParityLimits::default());
    let pane = PaneId::new("ws", "sh", 8);

    for seq in [b"\x1b]7\x07".as_slice(), b"\x1b]133\x07", b"\x1b]7501\x07"] {
        let (events, errors) = feed_byte_by_byte(&mut tracker, &pane, seq);
        assert!(events.is_empty(), "empty OSC must not emit event: {seq:?}");
        assert_eq!(
            errors.len(),
            1,
            "semicolon-less known OSC must emit ParityError: {seq:?}"
        );
    }
}

#[test]
fn f10_osc7_rejects_invalid_utf8_overlong_and_bidi_percent_encodings() {
    for bad in [
        b"file://localhost/tmp/%FF".as_slice(),
        b"file://localhost/tmp/%C0%AFetc".as_slice(),
        b"file://localhost/tmp/safe%E2%80%AEtxt".as_slice(),
    ] {
        assert!(
            matches!(parse_osc7(bad), Err(ParityError::InvalidOsc7 { .. })),
            "expected InvalidOsc7 for {bad:?}"
        );
    }
}
