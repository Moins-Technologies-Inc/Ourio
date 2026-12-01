//! Streaming conformance tests for OSC 7, OSC 133, OSC 7501, and Kitty graphics parity.

use std::fs;
use std::io::Write;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use flate2::Compression;
use flate2::write::ZlibEncoder;
use ourio_osc_parity::{
    AttentionBadge, CommandPhase, KittyCompression, KittyTransmission,
    MAX_DECOMPRESSED_BYTES, Osc133Event, PaneId, ParityError, ParityEvent, ParityLimits,
    ParityTracker, ProgressState,
};

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct ShmGuard {
    path: PathBuf,
}

impl ShmGuard {
    fn create_file(tag: &str, bytes: &[u8]) -> Self {
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let path =
            PathBuf::from(format!("/dev/shm/ourio_osc_parity_test_{pid}_{id}_{tag}"));
        fs::write(&path, bytes).expect("write test shm file");
        Self { path }
    }

    fn create_symlink(tag: &str, target: &Path) -> Self {
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let path =
            PathBuf::from(format!("/dev/shm/ourio_osc_parity_sym_{pid}_{id}_{tag}"));
        symlink(target, &path).expect("create test shm symlink");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for ShmGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

fn feed_chunked(
    tracker: &mut ParityTracker,
    pane: &PaneId,
    bytes: &[u8],
    chunk_sizes: &[usize],
) -> (Vec<ParityEvent>, Vec<ParityError>) {
    let mut events = Vec::new();
    let mut errors = Vec::new();
    let mut offset = 0usize;
    let mut idx = 0usize;
    while offset < bytes.len() {
        let size = chunk_sizes[idx % chunk_sizes.len()].max(1);
        let end = (offset + size).min(bytes.len());
        let batch = tracker.feed(pane, &bytes[offset..end]);
        for outcome in batch {
            match outcome {
                Ok(ev) => events.push(ev),
                Err(err) => errors.push(err),
            }
        }
        offset = end;
        idx += 1;
    }
    (events, errors)
}

fn pane(session: &str, tab: &str, id: u64) -> PaneId {
    PaneId::new(session, tab, id)
}

fn zlib_compress(raw: &[u8]) -> Vec<u8> {
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(raw).expect("zlib write");
    encoder.finish().expect("zlib finish")
}

// ============================================================================
// 1. OSC 7 — Focused Pane CWD
// ============================================================================

#[test]
fn osc7_parses_7bit_bel_st_and_c1_byte_by_byte() {
    let mut tracker = ParityTracker::new(ParityLimits::default());
    let p1 = pane("work", "editor", 1);
    tracker.focus_pane(&p1);

    // 7-bit BEL with percent-encoded space and UTF-8
    let seq_bel = b"\x1b]7;file://workstation/tmp/my%20dir/caf%C3%A9\x07";
    let (events, errors) = feed_chunked(&mut tracker, &p1, seq_bel, &[1]);
    assert!(errors.is_empty(), "unexpected errors: {errors:?}");
    assert_eq!(events.len(), 1);
    assert_eq!(
        tracker
            .focused_cwd()
            .map(|c| c.as_path().to_string_lossy().into_owned()),
        Some("/tmp/my dir/café".to_owned())
    );

    // 7-bit ST (ESC \)
    let seq_st = b"\x1b]7;file://localhost/var/tmp/build\x1b\\";
    let (events, errors) = feed_chunked(&mut tracker, &p1, seq_st, &[3, 2, 1]);
    assert!(errors.is_empty(), "unexpected errors: {errors:?}");
    assert_eq!(events.len(), 1);
    assert_eq!(
        tracker
            .focused_cwd()
            .map(|c| c.as_path().to_string_lossy().into_owned()),
        Some("/var/tmp/build".to_owned())
    );

    // C1 OSC (0x9D) terminated by C1 ST (0x9C)
    let mut seq_c1 = vec![0x9D];
    seq_c1.extend_from_slice(b"7;file:///opt/ourio");
    seq_c1.push(0x9C);
    let (events, errors) = feed_chunked(&mut tracker, &p1, &seq_c1, &[1]);
    assert!(errors.is_empty(), "unexpected errors: {errors:?}");
    assert_eq!(events.len(), 1);
    assert_eq!(
        tracker
            .focused_cwd()
            .map(|c| c.as_path().to_string_lossy().into_owned()),
        Some("/opt/ourio".to_owned())
    );
}

#[test]
fn osc7_rejects_unsafe_uris_and_traversal() {
    let mut tracker = ParityTracker::new(ParityLimits::default());
    let p1 = pane("work", "shell", 1);

    let bad_payloads: &[&[u8]] = &[
        b"\x1b]7;http://example.com/tmp\x07",
        b"\x1b]7;file://localhost/tmp/bad%00path\x07",
        b"\x1b]7;file://localhost/tmp/bad\x00path\x07",
        b"\x1b]7;file://localhost/tmp/bad\npath\x07",
        b"\x1b]7;file://localhost/tmp/../etc/passwd\x07",
        b"\x1b]7;file://localhost/tmp/%2e%2e/etc/passwd\x07",
        b"\x1b]7;file://localhost\x07",
        b"\x1b]7;file:relative/path\x07",
        b"\x1b]7;file://localhost%2Ftmp\x07",
        b"\x1b]7;file://localhost/tmp/%ZZ\x07",
        b"\x1b]7;file://localhost/tmp/%2\x07",
    ];

    for payload in bad_payloads {
        let (events, errors) = feed_chunked(&mut tracker, &p1, payload, &[4, 1]);
        assert!(
            events.is_empty(),
            "unsafe OSC 7 must not emit event: {payload:?}"
        );
        assert_eq!(
            errors.len(),
            1,
            "unsafe OSC 7 must emit exactly one error: {payload:?}"
        );
    }
    assert!(tracker.pane_state(&p1).and_then(|s| s.cwd()).is_none());
}

#[test]
fn osc7_updates_focused_cwd_on_pane_focus_switch() {
    let mut tracker = ParityTracker::new(ParityLimits::default());
    let p1 = pane("sess-a", "tab-1", 1);
    let p2 = pane("sess-a", "tab-2", 2);

    let (_, e1) =
        feed_chunked(&mut tracker, &p1, b"\x1b]7;file:///tmp/pane-one\x07", &[5]);
    let (_, e2) =
        feed_chunked(&mut tracker, &p2, b"\x1b]7;file:///tmp/pane-two\x07", &[5]);
    assert!(e1.is_empty());
    assert!(e2.is_empty());

    tracker.focus_pane(&p1);
    assert_eq!(
        tracker.focused_cwd().map(|c| c.as_path()),
        Some(Path::new("/tmp/pane-one"))
    );

    tracker.focus_pane(&p2);
    assert_eq!(
        tracker.focused_cwd().map(|c| c.as_path()),
        Some(Path::new("/tmp/pane-two"))
    );
}

// ============================================================================
// 2. OSC 133 — Command Lifecycle & Exit Status
// ============================================================================

#[test]
fn osc133_tracks_command_lifecycle_exit_codes_and_metadata() {
    let mut tracker = ParityTracker::new(ParityLimits::default());
    let p1 = pane("sess", "main", 10);

    // Full shell cycle with raw command text interleaved between B and C
    let mut stream = Vec::new();
    stream.extend_from_slice(b"\x1b]133;A;aid=77;cl=m\x07");
    stream.extend_from_slice(b"user@host:~$ ");
    stream.extend_from_slice(b"\x1b]133;B\x07");
    stream.extend_from_slice(b"echo super_secret_command_payload");
    stream.extend_from_slice(b"\x1b]133;C\x1b\\");
    stream.extend_from_slice(b"output line\r\n");
    stream.extend_from_slice(b"\x1b]133;D;0;err=none\x07");

    let (events, errors) = feed_chunked(&mut tracker, &p1, &stream, &[1, 2, 3]);
    assert!(errors.is_empty(), "unexpected errors: {errors:?}");
    assert_eq!(events.len(), 4);

    assert!(matches!(
        &events[0],
        ParityEvent::Osc133 {
            event: Osc133Event::PromptStart { .. },
            ..
        }
    ));
    assert!(matches!(
        &events[1],
        ParityEvent::Osc133 {
            event: Osc133Event::CommandStart { .. },
            ..
        }
    ));
    assert!(matches!(
        &events[2],
        ParityEvent::Osc133 {
            event: Osc133Event::CommandExecuted { .. },
            ..
        }
    ));
    assert!(matches!(
        &events[3],
        ParityEvent::Osc133 {
            event: Osc133Event::CommandFinished {
                exit_code: Some(0),
                ..
            },
            ..
        }
    ));

    let state = tracker.pane_state(&p1).expect("pane state");
    assert_eq!(state.command_lifecycle().phase(), CommandPhase::Finished);
    assert_eq!(state.command_lifecycle().last_exit_code(), Some(0));

    // Must never store raw command text
    let debug_dump = format!("{state:?}");
    assert!(
        !debug_dump.contains("super_secret_command_payload"),
        "raw command text leaked into state: {debug_dump}"
    );

    // Signed negative exit code and non-zero unsigned exit code
    let (_, errs) = feed_chunked(&mut tracker, &p1, b"\x1b]133;D;-15\x07", &[2]);
    assert!(errs.is_empty());
    assert_eq!(
        tracker
            .pane_state(&p1)
            .expect("pane")
            .command_lifecycle()
            .last_exit_code(),
        Some(-15)
    );

    let (_, errs) = feed_chunked(&mut tracker, &p1, b"\x1b]133;D;127\x07", &[1]);
    assert!(errs.is_empty());
    assert_eq!(
        tracker
            .pane_state(&p1)
            .expect("pane")
            .command_lifecycle()
            .last_exit_code(),
        Some(127)
    );
}

// ============================================================================
// 3. OSC 7501 — Program Progress & Attention Badges
// ============================================================================

#[test]
fn osc7501_parses_states_and_aggregates_pane_tab_workspace_badges() {
    let mut tracker = ParityTracker::new(ParityLimits::default());
    let p1 = pane("ws-1", "tab-a", 1);
    let p2 = pane("ws-1", "tab-a", 2);
    let p3 = pane("ws-1", "tab-b", 3);

    let (_, e1) = feed_chunked(
        &mut tracker,
        &p1,
        b"\x1b]7501;state=normal;progress=40;attention=0\x07",
        &[1],
    );
    let (_, e2) = feed_chunked(
        &mut tracker,
        &p2,
        b"\x1b]7501;state=paused;progress=80;attention=1\x1b\\",
        &[3],
    );
    let (_, e3) = feed_chunked(
        &mut tracker,
        &p3,
        b"\x1b]7501;state=error;progress=100;attention=1\x07",
        &[2],
    );
    assert!(e1.is_empty() && e2.is_empty() && e3.is_empty());

    // Pane-level badge
    let b1 = tracker.pane_badge(&p1);
    assert_eq!(b1.state, ProgressState::Normal);
    assert_eq!(b1.percent, Some(40));
    assert!(!b1.attention);

    // Tab-a aggregates Normal(40) + Paused(80, attention=true) => Paused dominates Normal
    let tab_a: AttentionBadge = tracker.tab_badge("ws-1", "tab-a");
    assert_eq!(tab_a.state, ProgressState::Paused);
    assert!(tab_a.attention);
    assert_eq!(tab_a.attention_count, 1);

    // Workspace ws-1 aggregates tab-a (Paused) + tab-b (Error, attention=true) => Error dominates
    let ws_badge: AttentionBadge = tracker.workspace_badge("ws-1");
    assert_eq!(ws_badge.state, ProgressState::Error);
    assert!(ws_badge.attention);
    assert_eq!(ws_badge.attention_count, 2);

    // Indeterminate and hidden transitions
    let (_, e4) = feed_chunked(
        &mut tracker,
        &p3,
        b"\x1b]7501;state=indeterminate;attention=0\x07",
        &[4],
    );
    assert!(e4.is_empty());
    assert_eq!(tracker.pane_badge(&p3).state, ProgressState::Indeterminate);

    let (_, e5) = feed_chunked(&mut tracker, &p3, b"\x1b]7501;state=hidden\x07", &[2]);
    assert!(e5.is_empty());
    assert_eq!(tracker.pane_badge(&p3).state, ProgressState::Hidden);

    // Reject percentage > 100
    let (events, errors) = feed_chunked(
        &mut tracker,
        &p1,
        b"\x1b]7501;state=normal;progress=101\x07",
        &[2],
    );
    assert!(events.is_empty());
    assert_eq!(errors.len(), 1);
}

// ============================================================================
// 4. Kitty Graphics Protocol (APC G ... ST)
// ============================================================================

#[test]
fn kitty_direct_single_and_chunked_reassembly_across_arbitrary_boundaries() {
    let mut tracker = ParityTracker::new(ParityLimits::default());
    let p1 = pane("ws", "gfx", 1);

    // Direct single-frame (t=d)
    let raw_pixels = vec![0xAAu8, 0xBB, 0xCC, 0xDD, 0x11, 0x22, 0x33, 0x44];
    let b64 = BASE64.encode(&raw_pixels);
    let frame = format!("\x1b_Ga=T,t=d,f=32,s=2,v=1,i=42;{b64}\x1b\\");
    let (events, errors) = feed_chunked(&mut tracker, &p1, frame.as_bytes(), &[1]);
    assert!(errors.is_empty(), "unexpected errors: {errors:?}");
    assert_eq!(events.len(), 1);
    match &events[0] {
        ParityEvent::KittyImage { image, .. } => {
            assert_eq!(image.id, Some(42));
            assert_eq!(image.transmission, KittyTransmission::Direct);
            assert_eq!(image.compression, KittyCompression::None);
            assert_eq!(image.payload, raw_pixels);
        }
        other => panic!("expected KittyImage, got {other:?}"),
    }

    // Chunked multi-frame m=1 -> m=1 -> m=0 across irregular byte boundaries
    let multi_payload: Vec<u8> = (0u8..96).collect();
    let full_b64 = BASE64.encode(&multi_payload);
    let c1 = &full_b64[..32];
    let c2 = &full_b64[32..80];
    let c3 = &full_b64[80..];

    let mut stream = Vec::new();
    stream
        .extend_from_slice(format!("\x1b_Ga=T,t=d,f=24,i=99,m=1;{c1}\x1b\\").as_bytes());
    stream.extend_from_slice(format!("\x1b_Gm=1;{c2}\x1b\\").as_bytes());
    stream.extend_from_slice(format!("\x1b_Gm=0;{c3}\x1b\\").as_bytes());

    let (events, errors) = feed_chunked(&mut tracker, &p1, &stream, &[1, 5, 2, 7, 1]);
    assert!(errors.is_empty(), "unexpected errors: {errors:?}");
    assert_eq!(events.len(), 1);
    match &events[0] {
        ParityEvent::KittyImage { image, .. } => {
            assert_eq!(image.id, Some(99));
            assert_eq!(image.payload, multi_payload);
        }
        other => panic!("expected KittyImage, got {other:?}"),
    }
}

#[test]
fn kitty_zlib_roundtrip_and_zip_bomb_rejection() {
    assert_eq!(MAX_DECOMPRESSED_BYTES, 16 * 1024 * 1024);

    let limits = ParityLimits {
        max_decompressed_bytes: 64 * 1024,
        max_image_bytes: 64 * 1024,
        ..ParityLimits::default()
    };
    let mut tracker = ParityTracker::new(limits);
    let p1 = pane("ws", "gfx", 2);

    // Valid zlib round-trip
    let original = b"ouro-kitty-zlib-roundtrip-payload-".repeat(128);
    let compressed = zlib_compress(&original);
    let b64 = BASE64.encode(&compressed);
    let frame = format!("\x1b_Ga=T,t=d,o=z,i=7;{b64}\x1b\\");
    let (events, errors) = feed_chunked(&mut tracker, &p1, frame.as_bytes(), &[3, 7]);
    assert!(errors.is_empty(), "unexpected errors: {errors:?}");
    assert_eq!(events.len(), 1);
    match &events[0] {
        ParityEvent::KittyImage { image, .. } => {
            assert_eq!(image.compression, KittyCompression::Zlib);
            assert_eq!(image.payload, original);
        }
        other => panic!("expected KittyImage, got {other:?}"),
    }

    // Zip bomb: 2 MiB of zeros compresses to ~2 KiB, far exceeding 64 KiB cap
    let bomb_raw = vec![0u8; 2 * 1024 * 1024];
    let bomb_compressed = zlib_compress(&bomb_raw);
    assert!(bomb_compressed.len() < 8 * 1024);
    let bomb_b64 = BASE64.encode(&bomb_compressed);
    let bomb_frame = format!("\x1b_Ga=T,t=d,o=z,i=8;{bomb_b64}\x1b\\");
    let (events, errors) = feed_chunked(&mut tracker, &p1, bomb_frame.as_bytes(), &[11]);
    assert!(events.is_empty(), "zip bomb must not emit image");
    assert!(
        matches!(
            errors.as_slice(),
            [ParityError::DecompressionLimitExceeded { .. }]
        ),
        "expected DecompressionLimitExceeded, got {errors:?}"
    );
}

#[test]
fn kitty_shared_file_allows_dev_shm_and_rejects_escape_paths_and_symlinks() {
    let mut tracker = ParityTracker::new(ParityLimits::default());
    let p1 = pane("ws", "gfx", 3);

    // 1. Valid regular file in /dev/shm via t=f and t=s
    let payload = b"valid-shm-rgba-pixels-1234";
    let valid_file = ShmGuard::create_file("ok", payload);
    let path_b64 = BASE64.encode(valid_file.path().to_str().expect("utf8").as_bytes());

    for mode in ["f", "s"] {
        let frame = format!("\x1b_Ga=T,t={mode},i=55;{path_b64}\x1b\\");
        let (events, errors) = feed_chunked(&mut tracker, &p1, frame.as_bytes(), &[4]);
        assert!(errors.is_empty(), "t={mode} failed: {errors:?}");
        assert_eq!(events.len(), 1);
        match &events[0] {
            ParityEvent::KittyImage { image, .. } => {
                assert_eq!(image.transmission, KittyTransmission::SharedFile);
                assert_eq!(image.payload, payload);
            }
            other => panic!("expected KittyImage, got {other:?}"),
        }
    }

    // 2. Symlink in /dev/shm pointing to /etc/passwd MUST be rejected
    let sym = ShmGuard::create_symlink("evil", Path::new("/etc/passwd"));
    let sym_b64 = BASE64.encode(sym.path().to_str().expect("utf8").as_bytes());
    let sym_frame = format!("\x1b_Ga=T,t=f,i=56;{sym_b64}\x1b\\");
    let (events, errors) = feed_chunked(&mut tracker, &p1, sym_frame.as_bytes(), &[5]);
    assert!(events.is_empty(), "symlink must be rejected");
    assert_eq!(errors.len(), 1);

    // 3. Forbidden paths: /etc/passwd, /tmp/..., traversal, relative, NUL
    let forbidden_paths: &[&[u8]] = &[
        b"/etc/passwd",
        b"/tmp/not_shm_file",
        b"/dev/shm/../etc/passwd",
        b"dev/shm/relative_file",
        b"/dev/shm/bad\0name",
        b"/dev/shm/",
    ];
    for bad in forbidden_paths {
        let bad_b64 = BASE64.encode(bad);
        let frame = format!("\x1b_Ga=T,t=s,i=57;{bad_b64}\x1b\\");
        let (events, errors) = feed_chunked(&mut tracker, &p1, frame.as_bytes(), &[6]);
        assert!(events.is_empty(), "forbidden path accepted: {bad:?}");
        assert_eq!(errors.len(), 1, "expected error for path: {bad:?}");
    }
}

#[test]
fn kitty_enforces_allocation_caps_and_evicts_on_pane_close_and_clear() {
    let limits = ParityLimits {
        max_chunk_bytes: 256,
        max_image_bytes: 512,
        max_total_bytes: 768,
        ..ParityLimits::default()
    };
    let mut tracker = ParityTracker::new(limits);
    let p1 = pane("ws", "gfx", 10);
    let p2 = pane("ws", "gfx", 11);

    // Oversized single chunk rejected
    let big_chunk = BASE64.encode(vec![1u8; 300]);
    let frame = format!("\x1b_Ga=T,t=d,i=1;{big_chunk}\x1b\\");
    let (events, errors) = feed_chunked(&mut tracker, &p1, frame.as_bytes(), &[32]);
    assert!(events.is_empty());
    assert!(matches!(
        errors.as_slice(),
        [ParityError::ChunkLimitExceeded { .. }]
    ));

    // Store 400 bytes in p1 (via two 200-byte chunks) -> succeeds (400 <= 768)
    let p1_data = vec![0x42u8; 400];
    let p1_b64 = BASE64.encode(&p1_data);
    let (c1, c2) = p1_b64.split_at(p1_b64.len() / 2);
    let stream1 = format!("\x1b_Ga=T,t=d,i=10,m=1;{c1}\x1b\\\x1b_Gm=0;{c2}\x1b\\");
    let (events, errors) = feed_chunked(&mut tracker, &p1, stream1.as_bytes(), &[17]);
    assert!(errors.is_empty(), "unexpected errors: {errors:?}");
    assert_eq!(events.len(), 1);
    assert_eq!(tracker.total_image_bytes(), 400);

    // Attempt another 400 bytes in p2 -> exceeds max_total_bytes (800 > 768)
    let (events, errors) = feed_chunked(&mut tracker, &p2, stream1.as_bytes(), &[17]);
    assert!(events.is_empty());
    assert!(matches!(
        errors.as_slice(),
        [ParityError::TotalMemoryLimitExceeded { .. }]
    ));

    // Close p1 -> evicts 400 bytes, now p2 succeeds
    tracker.close_pane(&p1);
    assert_eq!(tracker.total_image_bytes(), 0);

    let (events, errors) = feed_chunked(&mut tracker, &p2, stream1.as_bytes(), &[17]);
    assert!(
        errors.is_empty(),
        "unexpected errors after close_pane: {errors:?}"
    );
    assert_eq!(events.len(), 1);
    assert_eq!(tracker.total_image_bytes(), 400);

    // Clear p2 images -> evicts cleanly
    tracker.clear_pane_images(&p2);
    assert_eq!(tracker.total_image_bytes(), 0);
}
