//! Integration tests for opt-in bounded terminal recording and deterministic replay.

use ourio_session_tools::{
    MAX_REPLAY_SPEED, MIN_REPLAY_SPEED, RECORDING_FORMAT_VERSION, Recording,
    RecordingConfig, RecordingEvent, RecordingEventKind, RecordingLimitKind,
    RecordingLimits, ReplayPlayer, SessionRecorder, SessionToolError,
};

#[test]
fn recording_is_disabled_by_default_and_refuses_start() {
    let config = RecordingConfig::default();
    assert!(!config.enabled);

    let mut recorder = SessionRecorder::new(config);
    let err = recorder.start(80, 24, 1_700_000_000).unwrap_err();
    assert!(matches!(err, SessionToolError::RecordingDisabled));
}

#[test]
fn opt_in_recording_roundtrips_jsonl_with_exact_microsecond_fidelity() {
    let config = RecordingConfig {
        enabled: true,
        limits: RecordingLimits::default(),
    };
    let mut recorder = SessionRecorder::new(config);
    recorder.start(120, 40, 1_700_000_123).unwrap();
    recorder.record_output(0, "hello\r\n").unwrap();
    recorder.record_output(125_001, "world\r\n").unwrap();
    recorder.record_resize(500_000, 132, 50).unwrap();
    recorder.record_output(1_000_999, "done\r\n").unwrap();

    let recording = recorder.finish().unwrap();
    assert_eq!(recording.header.version, RECORDING_FORMAT_VERSION);
    assert_eq!(recording.header.cols, 120);
    assert_eq!(recording.header.rows, 40);
    assert_eq!(recording.header.timestamp, 1_700_000_123);
    assert_eq!(recording.events.len(), 4);

    let jsonl = recording.to_jsonl().unwrap();
    let parsed = Recording::from_jsonl(&jsonl, &RecordingLimits::default()).unwrap();
    assert_eq!(parsed, recording);
}

#[test]
fn recorder_rejects_non_monotonic_timestamps() {
    let config = RecordingConfig {
        enabled: true,
        limits: RecordingLimits::default(),
    };
    let mut recorder = SessionRecorder::new(config);
    recorder.start(80, 24, 1_700_000_000).unwrap();
    recorder.record_output(100, "a").unwrap();
    let err = recorder.record_output(99, "b").unwrap_err();
    assert!(matches!(
        err,
        SessionToolError::NonMonotonicTimestamp {
            previous_us: 100,
            provided_us: 99,
        }
    ));
}

#[test]
fn recorder_enforces_event_and_byte_bounds() {
    let config = RecordingConfig {
        enabled: true,
        limits: RecordingLimits {
            max_events: 2,
            max_total_bytes: 10,
            max_event_bytes: 6,
        },
    };
    let mut recorder = SessionRecorder::new(config);
    recorder.start(80, 24, 1_700_000_000).unwrap();

    // Per-event byte cap
    let err_event_size = recorder.record_output(10, "1234567").unwrap_err();
    assert!(matches!(
        err_event_size,
        SessionToolError::RecordingLimitExceeded {
            kind: RecordingLimitKind::MaxEventBytes
        }
    ));

    // Cumulative total byte cap
    recorder.record_output(10, "123456").unwrap();
    let err_total = recorder.record_output(20, "12345").unwrap_err();
    assert!(matches!(
        err_total,
        SessionToolError::RecordingLimitExceeded {
            kind: RecordingLimitKind::MaxBytes
        }
    ));

    // Event count cap
    recorder.record_output(20, "1234").unwrap();
    let err_count = recorder.record_output(30, "").unwrap_err();
    assert!(matches!(
        err_count,
        SessionToolError::RecordingLimitExceeded {
            kind: RecordingLimitKind::MaxEvents
        }
    ));
}

#[test]
fn from_jsonl_rejects_bad_version_and_negative_timestamp() {
    let bad_version = "{\"version\":1,\"width\":80,\"height\":24,\"timestamp\":1}\n";
    let err =
        Recording::from_jsonl(bad_version, &RecordingLimits::default()).unwrap_err();
    assert!(matches!(
        err,
        SessionToolError::UnsupportedRecordingVersion { version: 1 }
    ));

    let negative_ts = concat!(
        "{\"version\":2,\"width\":80,\"height\":24,\"timestamp\":1}\n",
        "[-0.5, \"o\", \"oops\"]\n"
    );
    let err =
        Recording::from_jsonl(negative_ts, &RecordingLimits::default()).unwrap_err();
    assert!(matches!(
        err,
        SessionToolError::InvalidRecordingFormat { line: 2, .. }
    ));
}

#[test]
fn replay_player_advances_scales_speed_and_seeks_deterministically() {
    let config = RecordingConfig {
        enabled: true,
        limits: RecordingLimits::default(),
    };
    let mut recorder = SessionRecorder::new(config);
    recorder.start(80, 24, 1_700_000_000).unwrap();
    recorder.record_output(0, "first").unwrap();
    recorder.record_output(200_000, "second").unwrap();
    recorder.record_resize(600_000, 100, 30).unwrap();
    recorder.record_output(1_000_000, "third").unwrap();
    let recording = recorder.finish().unwrap();

    let mut player = ReplayPlayer::new(recording).unwrap();
    assert!((player.speed_multiplier() - 1.0).abs() < f64::EPSILON);

    // Invalid speeds are rejected.
    for bad in [
        0.0,
        -1.0,
        f64::NAN,
        f64::INFINITY,
        f64::NEG_INFINITY,
        MIN_REPLAY_SPEED / 2.0,
        MAX_REPLAY_SPEED * 2.0,
    ] {
        assert!(matches!(
            player.set_speed_multiplier(bad),
            Err(SessionToolError::InvalidReplaySpeed)
        ));
    }

    // 2.0x speed halves frame delays deterministically.
    player.set_speed_multiplier(2.0).unwrap();
    let f0 = player.next_frame().unwrap();
    assert_eq!(f0.index, 0);
    assert_eq!(f0.delay_us, 0);
    assert_eq!(f0.kind, RecordingEventKind::Output("first".to_string()));

    let f1 = player.next_frame().unwrap();
    assert_eq!(f1.index, 1);
    assert_eq!(f1.delay_us, 100_000);

    let f2 = player.next_frame().unwrap();
    assert_eq!(f2.index, 2);
    assert_eq!(f2.delay_us, 200_000);
    assert_eq!(
        f2.kind,
        RecordingEventKind::Resize {
            cols: 100,
            rows: 30
        }
    );

    // Seek backwards to 250_000us -> returns events 0 and 1, next_frame yields event 2.
    let prefix: Vec<RecordingEvent> =
        player.seek_to(250_000).into_iter().cloned().collect();
    assert_eq!(prefix.len(), 2);
    assert_eq!(prefix[0].elapsed_us, 0);
    assert_eq!(prefix[1].elapsed_us, 200_000);
    assert_eq!(player.position(), 2);
    assert_eq!(player.current_elapsed_us(), 250_000);

    let after_seek = player.next_frame().unwrap();
    assert_eq!(after_seek.index, 2);
    assert_eq!(after_seek.elapsed_us, 600_000);
    assert_eq!(after_seek.delay_us, 175_000); // (600_000 - 250_000) / 2

    let last = player.next_frame().unwrap();
    assert_eq!(last.index, 3);
    assert!(player.next_frame().is_none());
}

#[test]
fn jsonl_roundtrips_exact_u64_micros_and_parses_scientific_notation() {
    let timestamps = [
        0u64,
        1,
        9,
        10,
        9_007_199_254_740_993,
        u64::MAX - 1,
        u64::MAX,
    ];
    let config = RecordingConfig {
        enabled: true,
        limits: RecordingLimits::default(),
    };
    let mut recorder = SessionRecorder::new(config);
    recorder.start(80, 24, 1_700_000_000).unwrap();
    for ts in timestamps {
        recorder.record_output(ts, "x").unwrap();
    }
    let recording = recorder.finish().unwrap();
    let jsonl = recording.to_jsonl().unwrap();
    let parsed = Recording::from_jsonl(&jsonl, &RecordingLimits::default()).unwrap();
    assert_eq!(parsed, recording);

    let sci_input = concat!(
        "{\"version\":2,\"width\":80,\"height\":24,\"timestamp\":1}\n",
        "[1e-6, \"o\", \"x\"]\n",
        "[1.5e2, \"o\", \"y\"]\n",
        "[2.5E+3, \"o\", \"z\"]\n"
    );
    let sci_parsed =
        Recording::from_jsonl(sci_input, &RecordingLimits::default()).unwrap();
    assert_eq!(sci_parsed.events.len(), 3);
    assert_eq!(sci_parsed.events[0].elapsed_us, 1);
    assert_eq!(sci_parsed.events[1].elapsed_us, 150_000_000);
    assert_eq!(sci_parsed.events[2].elapsed_us, 2_500_000_000);
}

#[test]
fn from_jsonl_rejects_oversized_header_line_and_excessive_blank_lines() {
    let limits = RecordingLimits {
        max_events: 4,
        max_total_bytes: 256,
        max_event_bytes: 64,
    };

    // 2 MB header must be rejected before parsing.
    let big_pad = "a".repeat(2 * 1024 * 1024);
    let big_header = format!(
        "{{\"version\":2,\"width\":80,\"height\":24,\"timestamp\":1,\"title\":\"{big_pad}\"}}\n"
    );
    assert!(Recording::from_jsonl(&big_header, &RecordingLimits::default()).is_err());

    // Oversized single JSON event line (e.g. huge whitespace/escaping) must be rejected.
    let huge_spaces = " ".repeat(2048);
    let oversized_line = format!(
        "{{\"version\":2,\"width\":80,\"height\":24,\"timestamp\":1}}\n[{huge_spaces}0.0,\"o\",\"a\"]\n"
    );
    let err = Recording::from_jsonl(&oversized_line, &limits).unwrap_err();
    assert!(matches!(
        err,
        SessionToolError::RecordingLimitExceeded {
            kind: RecordingLimitKind::MaxEventBytes | RecordingLimitKind::MaxBytes
        }
    ));

    // Excessive blank lines must be rejected.
    let mut many_blanks =
        String::from("{\"version\":2,\"width\":80,\"height\":24,\"timestamp\":1}\n");
    for _ in 0..500 {
        many_blanks.push('\n');
    }
    many_blanks.push_str("[0.0, \"o\", \"a\"]\n");
    let err = Recording::from_jsonl(&many_blanks, &limits).unwrap_err();
    assert!(matches!(
        err,
        SessionToolError::RecordingLimitExceeded {
            kind: RecordingLimitKind::MaxEvents
        }
    ));
}

#[test]
fn replay_player_rejects_non_monotonic_recording() {
    use ourio_session_tools::RecordingHeader;

    let bad = Recording {
        header: RecordingHeader {
            version: RECORDING_FORMAT_VERSION,
            cols: 80,
            rows: 24,
            timestamp: 1_700_000_000,
        },
        events: vec![
            RecordingEvent {
                elapsed_us: 500,
                kind: RecordingEventKind::Output("a".to_string()),
            },
            RecordingEvent {
                elapsed_us: 400,
                kind: RecordingEventKind::Output("b".to_string()),
            },
        ],
    };
    let err = ReplayPlayer::new(bad).unwrap_err();
    assert!(matches!(
        err,
        SessionToolError::NonMonotonicTimestamp {
            previous_us: 500,
            provided_us: 400,
        }
    ));
}

#[test]
fn to_jsonl_rejects_zero_dimension_resize_event() {
    use ourio_session_tools::RecordingHeader;

    for (cols, rows) in [(0, 24), (80, 0), (0, 0)] {
        let bad = Recording {
            header: RecordingHeader {
                version: RECORDING_FORMAT_VERSION,
                cols: 80,
                rows: 24,
                timestamp: 1_700_000_000,
            },
            events: vec![RecordingEvent {
                elapsed_us: 100,
                kind: RecordingEventKind::Resize { cols, rows },
            }],
        };
        let err = bad.to_jsonl().unwrap_err();
        assert!(
            matches!(err, SessionToolError::InvalidDimensions),
            "expected InvalidDimensions for resize ({cols}, {rows}), got {err:?}"
        );
    }
}

#[test]
fn f4_replay_player_validates_header_version_and_dimensions_and_resize() {
    use ourio_session_tools::RecordingHeader;

    let bad_ver = Recording {
        header: RecordingHeader {
            version: 99,
            cols: 80,
            rows: 24,
            timestamp: 1,
        },
        events: vec![],
    };
    assert!(matches!(
        ReplayPlayer::new(bad_ver),
        Err(SessionToolError::UnsupportedRecordingVersion { version: 99 })
    ));

    let bad_hdr_dims = Recording {
        header: RecordingHeader {
            version: RECORDING_FORMAT_VERSION,
            cols: 0,
            rows: 24,
            timestamp: 1,
        },
        events: vec![],
    };
    assert!(matches!(
        ReplayPlayer::new(bad_hdr_dims),
        Err(SessionToolError::InvalidDimensions)
    ));

    let bad_resize = Recording {
        header: RecordingHeader {
            version: RECORDING_FORMAT_VERSION,
            cols: 80,
            rows: 24,
            timestamp: 1,
        },
        events: vec![RecordingEvent {
            elapsed_us: 10,
            kind: RecordingEventKind::Resize { cols: 80, rows: 0 },
        }],
    };
    assert!(matches!(
        ReplayPlayer::new(bad_resize),
        Err(SessionToolError::InvalidDimensions)
    ));
}

#[test]
fn f4_replay_strips_host_osc_and_queries_while_preserving_sgr_and_cursor_csi() {
    use ourio_session_tools::RecordingHeader;

    let payload = concat!(
        "\x1b[31mhello\x1b[0m",
        "\x1b[2;5H",
        "\x1b]7;file://host/tmp\x07",
        "\x1b]9;notify\x07",
        "\x1b]52;c;c2VjcmV0\x1b\\",
        "\x1b]99;i=1;body\x1b\\",
        "\x1b]777;notify;title;body\x07",
        "\x1b[6n",
        "\x1b[c",
        "\x1b[>c",
        "\x1b[18t",
        "\x1bP+q544e\x1b\\",
        "\x1b_Gi=1;AAAA\x1b\\",
        "world"
    );
    let rec = Recording {
        header: RecordingHeader {
            version: RECORDING_FORMAT_VERSION,
            cols: 80,
            rows: 24,
            timestamp: 1,
        },
        events: vec![RecordingEvent {
            elapsed_us: 0,
            kind: RecordingEventKind::Output(payload.to_string()),
        }],
    };
    let mut player = ReplayPlayer::new(rec).unwrap();
    let frame = player.next_frame().unwrap();
    let RecordingEventKind::Output(rendered) = frame.kind else {
        panic!("expected Output frame");
    };
    assert_eq!(rendered, "\x1b[31mhello\x1b[0m\x1b[2;5Hworld");
}

#[test]
fn f3_save_jsonl_atomic_enforces_0600_refuses_symlinks_and_dirs_without_leftovers() {
    use std::fs;
    use std::os::unix::fs::{PermissionsExt, symlink};
    use tempfile::tempdir;

    let config = RecordingConfig {
        enabled: true,
        limits: RecordingLimits::default(),
    };
    let mut recorder = SessionRecorder::new(config);
    recorder.start(80, 24, 1_700_000_000).unwrap();
    recorder.record_output(0, "hello\n").unwrap();
    let recording = recorder.finish().unwrap();

    let dir = tempdir().unwrap();
    let dest = dir.path().join("session.cast");
    recording.save_jsonl_atomic(&dest).unwrap();

    let meta = fs::symlink_metadata(&dest).unwrap();
    assert!(meta.is_file());
    assert_eq!(meta.permissions().mode() & 0o777, 0o600);
    let parsed = Recording::from_jsonl(
        &fs::read_to_string(&dest).unwrap(),
        &RecordingLimits::default(),
    )
    .unwrap();
    assert_eq!(parsed, recording);

    // Symlink target must be refused without mutating the symlink target's content.
    let victim = dir.path().join("victim.txt");
    fs::write(&victim, "original-victim-data").unwrap();
    let link = dir.path().join("link.cast");
    symlink(&victim, &link).unwrap();
    assert!(recording.save_jsonl_atomic(&link).is_err());
    assert_eq!(fs::read_to_string(&victim).unwrap(), "original-victim-data");

    // Directory target must be refused.
    let subdir = dir.path().join("subdir");
    fs::create_dir(&subdir).unwrap();
    assert!(recording.save_jsonl_atomic(&subdir).is_err());

    // No leftover temp files in parent directory.
    let entries: Vec<String> = fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(
        entries.iter().all(|name| !name.starts_with(".ourio-tmp-")),
        "unexpected leftover temp files: {entries:?}"
    );
}

#[test]
fn r2_f1_vt500_csi_c0_can_sub_esc_ignore_and_string_abort_rules() {
    use ourio_session_tools::RecordingHeader;

    let cases: &[(&str, &str)] = &[
        // C0 controls inside CSI are ignored without breaking the sequence.
        ("\x1b[3\x001mhello\x1b[0m", "\x1b[31mhello\x1b[0m"),
        // CAN (0x18) and SUB (0x1a) abort CSI without emitting.
        ("\x1b[31\x18ok\x1b[32\x1aok", "okok"),
        // ESC inside CSI aborts CSI and re-dispatches the new ESC.
        ("\x1b[31\x1b]52;c;c2VjcmV0\x07ok", "ok"),
        ("\x1b[31\x1b[32mok\x1b[0m", "\x1b[32mok\x1b[0m"),
        // CsiIgnore when parameter byte follows intermediate byte; consumes until final byte.
        ("\x1b[ 1mok", "ok"),
        // CAN/SUB abort OSC and DCS strings.
        ("\x1b]0;title\x18ok\x1bPfoo\x1aok", "okok"),
        // BEL (0x07) terminates DCS/APC string states.
        ("\x1bPfoo\x07ok\x1b_bar\x07ok", "okok"),
        // ESC not followed by '\' inside OSC/DCS re-dispatches the new ESC.
        ("\x1b]0;title\x1b[31mred\x1b[0m", "\x1b[31mred\x1b[0m"),
        ("\x1bPfoo\x1b]52;c;c2VjcmV0\x07ok", "ok"),
    ];

    for &(input, expected) in cases {
        let rec = Recording {
            header: RecordingHeader {
                version: RECORDING_FORMAT_VERSION,
                cols: 80,
                rows: 24,
                timestamp: 1,
            },
            events: vec![RecordingEvent {
                elapsed_us: 0,
                kind: RecordingEventKind::Output(input.to_string()),
            }],
        };
        let mut player = ReplayPlayer::new(rec).unwrap();
        let frame = player.next_frame().unwrap();
        let RecordingEventKind::Output(rendered) = frame.kind else {
            panic!("expected Output frame");
        };
        assert_eq!(
            rendered, expected,
            "VT500 sanitization mismatch for input {input:?}"
        );
    }
}
