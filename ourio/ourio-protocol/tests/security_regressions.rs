//! Security regression tests for `ourio-protocol` fix round 1 (F1-F7).

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use ourio_protocol::{
    DropReason, Osc52Action, ProtocolCapabilities, ProtocolError, ProtocolGate,
    ProtocolKind, TrustPolicy,
};

fn make_png_ihdr_b64(width: u32, height: u32) -> String {
    let mut bytes = Vec::with_capacity(24);
    bytes.extend_from_slice(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]);
    bytes.extend_from_slice(&13u32.to_be_bytes());
    bytes.extend_from_slice(b"IHDR");
    bytes.extend_from_slice(&width.to_be_bytes());
    bytes.extend_from_slice(&height.to_be_bytes());
    STANDARD.encode(&bytes)
}

// ---------------------------------------------------------------------------
// F1: Kitty duplicate control keys & immediate non-Direct t= rejection
// ---------------------------------------------------------------------------

#[test]
fn kitty_rejects_duplicate_control_keys_and_immediate_file_transfer() {
    let mut gate = ProtocolGate::from_policy(TrustPolicy::default());

    // Non-Direct t=f must be rejected immediately even if followed by t=d.
    let err = gate
        .validate_kitty_graphics(b"Ga=t,t=f,t=d,f=32,s=1,v=1;AAAA")
        .unwrap_err();
    assert_eq!(
        err,
        ProtocolError::Dropped {
            protocol: ProtocolKind::KittyGraphics,
            reason: DropReason::UnsupportedTransmissionMedium,
            byte_len: b"Ga=t,t=f,t=d,f=32,s=1,v=1;AAAA".len(),
        }
    );

    // Duplicate keys must be rejected with MalformedSyntax.
    let dup_cases: &[&[u8]] = &[
        b"Ga=t,t=d,t=f,f=32,s=1,v=1;AAAA",
        b"Ga=t,t=d,t=d,f=32,s=1,v=1;AAAA",
        b"Ga=t,a=T,f=32,s=1,v=1;AAAA",
        b"Ga=t,f=32,s=1,s=2,v=1;AAAA",
        b"Ga=t,f=32,s=1,v=1,v=2;AAAA",
        b"Ga=t,f=32,s=1,v=1,m=0,m=1;AAAA",
        b"Ga=t,f=32,f=24,s=1,v=1;AAAA",
    ];
    for payload in dup_cases {
        let err = gate.validate_kitty_graphics(payload).unwrap_err();
        assert_eq!(
            err,
            ProtocolError::Dropped {
                protocol: ProtocolKind::KittyGraphics,
                reason: DropReason::MalformedSyntax,
                byte_len: payload.len(),
            },
            "expected MalformedSyntax for {payload:?}"
        );
    }

    // Even when file transfer is allowed, duplicate t= must still be rejected.
    let mut ft_gate =
        ProtocolGate::from_policy(TrustPolicy::default().with_kitty_file_transfer(true));
    let err = ft_gate
        .validate_kitty_graphics(b"Ga=t,t=f,t=d,f=32,s=1,v=1;AAAA")
        .unwrap_err();
    assert!(matches!(
        err,
        ProtocolError::Dropped {
            reason: DropReason::MalformedSyntax,
            ..
        }
    ));
}

// ---------------------------------------------------------------------------
// F2: Kitty chunked transfers, Frame quota, o=z, raw s/v bounds, PNG IHDR
// ---------------------------------------------------------------------------

#[test]
fn kitty_chunked_transfer_caps_cumulative_bytes_and_reserves_slot() {
    let mut caps = ProtocolCapabilities::default();
    caps.limits.kitty_max_images = 1;
    caps.limits.kitty_max_payload_bytes = 16;
    let mut gate = ProtocolGate::from_policy(TrustPolicy::new(caps));

    // Chunk 1: 9 decoded bytes (12 base64 chars), m=1 starts transfer and reserves slot.
    let chunk1 = format!("Ga=t,f=32,s=1,v=1,m=1;{}", STANDARD.encode([1u8; 9]));
    gate.validate_kitty_graphics(chunk1.as_bytes()).unwrap();

    // Chunk 2: 9 more decoded bytes -> cumulative 18 > 16 -> PayloadTooLarge & resets state.
    let chunk2 = format!("Gm=1;{}", STANDARD.encode([2u8; 9]));
    let err = gate.validate_kitty_graphics(chunk2.as_bytes()).unwrap_err();
    assert!(matches!(
        err,
        ProtocolError::Dropped {
            protocol: ProtocolKind::KittyGraphics,
            reason: DropReason::PayloadTooLarge,
            ..
        }
    ));

    // Because abort reset in-flight state, a fresh valid 1-image transmit succeeds.
    gate.validate_kitty_graphics(b"Ga=t,f=32,s=1,v=1,m=0;AAAA")
        .unwrap();

    // Now the 1-image quota is full.
    let err = gate
        .validate_kitty_graphics(b"Ga=t,f=32,s=1,v=1,m=0;AAAA")
        .unwrap_err();
    assert!(matches!(
        err,
        ProtocolError::Dropped {
            reason: DropReason::ImageCountQuotaExceeded,
            ..
        }
    ));
}

#[test]
fn kitty_chunked_transfer_completes_and_consumes_slot() {
    let mut caps = ProtocolCapabilities::default();
    caps.limits.kitty_max_images = 1;
    caps.limits.kitty_max_payload_bytes = 32;
    let mut gate = ProtocolGate::from_policy(TrustPolicy::new(caps));

    gate.validate_kitty_graphics(b"Ga=t,f=32,s=1,v=1,m=1;AAAA")
        .unwrap();
    gate.validate_kitty_graphics(b"Gm=0;AAAA").unwrap();

    let err = gate
        .validate_kitty_graphics(b"Ga=t,f=32,s=1,v=1,m=0;AAAA")
        .unwrap_err();
    assert!(matches!(
        err,
        ProtocolError::Dropped {
            reason: DropReason::ImageCountQuotaExceeded,
            ..
        }
    ));
}

#[test]
fn kitty_frame_counts_toward_image_quota_and_rejects_zlib() {
    let mut caps = ProtocolCapabilities::default();
    caps.limits.kitty_max_images = 1;
    let mut gate = ProtocolGate::from_policy(TrustPolicy::new(caps));

    // o=z compression is rejected.
    let err = gate
        .validate_kitty_graphics(b"Ga=t,f=32,s=1,v=1,o=z;AAAA")
        .unwrap_err();
    assert!(matches!(
        err,
        ProtocolError::Dropped {
            reason: DropReason::MalformedSyntax,
            ..
        }
    ));

    // a=f (Frame) consumes image quota.
    gate.validate_kitty_graphics(b"Ga=f,f=32,s=1,v=1;AAAA")
        .unwrap();
    let err = gate
        .validate_kitty_graphics(b"Ga=f,f=32,s=1,v=1;AAAA")
        .unwrap_err();
    assert!(matches!(
        err,
        ProtocolError::Dropped {
            reason: DropReason::ImageCountQuotaExceeded,
            ..
        }
    ));
}

#[test]
fn kitty_raw_format_requires_nonzero_dimensions_and_byte_bound() {
    let mut caps = ProtocolCapabilities::default();
    caps.limits.kitty_max_pixels = 10_000;
    caps.limits.kitty_max_payload_bytes = 1024;
    let mut gate = ProtocolGate::from_policy(TrustPolicy::new(caps));

    // Missing s= or v=, or zero dimensions on raw format (f=32, f=24, default).
    for payload in [
        &b"Ga=t,f=32;AAAA"[..],
        &b"Ga=t,f=32,s=4;AAAA"[..],
        &b"Ga=t,f=32,v=4;AAAA"[..],
        &b"Ga=t,f=24,s=0,v=4;AAAA"[..],
        &b"Ga=t,s=4,v=0;AAAA"[..],
    ] {
        let err = gate.validate_kitty_graphics(payload).unwrap_err();
        assert!(
            matches!(
                err,
                ProtocolError::Dropped {
                    reason: DropReason::MalformedSyntax,
                    ..
                }
            ),
            "expected MalformedSyntax for {payload:?}, got {err:?}"
        );
    }

    // 20 * 20 = 400 pixels (<= 10_000), but 400 * 4 = 1600 bytes > 1024 max_payload_bytes.
    let err = gate
        .validate_kitty_graphics(b"Ga=t,f=32,s=20,v=20;AAAA")
        .unwrap_err();
    assert!(matches!(
        err,
        ProtocolError::Dropped {
            reason: DropReason::PayloadTooLarge,
            ..
        }
    ));
}

#[test]
fn kitty_png_validates_ihdr_and_blocks_dimension_bombs() {
    let mut caps = ProtocolCapabilities::default();
    caps.limits.kitty_max_pixels = 1000;
    let mut gate = ProtocolGate::from_policy(TrustPolicy::new(caps));

    // Valid 10x10 PNG IHDR succeeds.
    let ok_png = format!("Ga=t,f=100;{}", make_png_ihdr_b64(10, 10));
    gate.validate_kitty_graphics(ok_png.as_bytes()).unwrap();

    // PNG IHDR bomb (100x100 = 10_000 > 1000 pixels) is rejected.
    let bomb_png = format!("Ga=t,f=100;{}", make_png_ihdr_b64(100, 100));
    let err = gate
        .validate_kitty_graphics(bomb_png.as_bytes())
        .unwrap_err();
    assert!(matches!(
        err,
        ProtocolError::Dropped {
            reason: DropReason::PixelQuotaExceeded,
            ..
        }
    ));

    // Zero width/height in PNG IHDR is rejected.
    let zero_png = format!("Ga=t,f=100;{}", make_png_ihdr_b64(0, 10));
    let err = gate
        .validate_kitty_graphics(zero_png.as_bytes())
        .unwrap_err();
    assert!(matches!(
        err,
        ProtocolError::Dropped {
            reason: DropReason::MalformedSyntax,
            ..
        }
    ));

    // Truncated or non-PNG payload for f=100 is rejected.
    for bad in [&b"Ga=t,f=100;AAAA"[..], &b"Ga=t,f=100;"[..]] {
        let err = gate.validate_kitty_graphics(bad).unwrap_err();
        assert!(matches!(
            err,
            ProtocolError::Dropped {
                reason: DropReason::MalformedSyntax,
                ..
            }
        ));
    }
}

// ---------------------------------------------------------------------------
// F3: DCS strict printable 7-bit ASCII (blocks raw C1, UTF-8 C1, non-ASCII)
// ---------------------------------------------------------------------------

#[test]
fn dcs_rejects_raw_c1_utf8_c1_and_non_ascii() {
    let mut gate =
        ProtocolGate::from_policy(TrustPolicy::default().with_dcs_passthrough(true));

    // Raw C1 controls (including 0x9c ST and 0x9d OSC) and UTF-8 C1 (U+009C = C2 9C).
    for payload in [
        &[b'+', b'q', 0x9c][..],
        &[b'+', b'q', 0x9d][..],
        &[0x80][..],
        &[0x9f][..],
        &[b'+', 0xc2, 0x9c][..],
        &[b'+', 0xc2, 0x85][..],
    ] {
        let err = gate.validate_dcs(payload).unwrap_err();
        assert_eq!(
            err,
            ProtocolError::Dropped {
                protocol: ProtocolKind::DcsPassthrough,
                reason: DropReason::ControlCharacter,
                byte_len: payload.len(),
            },
            "expected ControlCharacter for {payload:?}"
        );
    }

    // Valid non-ASCII UTF-8 must be rejected with MalformedSyntax.
    let err = gate.validate_dcs("caf\u{00e9}".as_bytes()).unwrap_err();
    assert!(matches!(
        err,
        ProtocolError::Dropped {
            reason: DropReason::MalformedSyntax,
            ..
        }
    ));

    // Invalid UTF-8 non-ASCII must be rejected with InvalidUtf8.
    let err = gate.validate_dcs(&[0xff, 0xfe]).unwrap_err();
    assert!(matches!(
        err,
        ProtocolError::Dropped {
            reason: DropReason::InvalidUtf8,
            ..
        }
    ));
}

// ---------------------------------------------------------------------------
// F4: Bidi RLO / isolate control rejection across OSC 7, OSC 133, OSC 7501
// ---------------------------------------------------------------------------

#[test]
fn osc7_osc133_osc7501_reject_bidi_controls() {
    let mut gate = ProtocolGate::from_policy(TrustPolicy::default());

    let bidi_chars = [
        '\u{202A}', '\u{202E}', '\u{2066}', '\u{2069}', '\u{200E}', '\u{200F}',
        '\u{061C}',
    ];
    for ch in bidi_chars {
        let osc7 = format!("file:///tmp/dir{ch}name");
        assert!(matches!(
            gate.validate_osc7(osc7.as_bytes()),
            Err(ProtocolError::Dropped {
                protocol: ProtocolKind::Osc7,
                reason: DropReason::ControlCharacter,
                ..
            })
        ));

        let osc133 = format!("A;k=val{ch}x");
        assert!(matches!(
            gate.validate_osc133(osc133.as_bytes()),
            Err(ProtocolError::Dropped {
                protocol: ProtocolKind::Osc133,
                reason: DropReason::ControlCharacter,
                ..
            })
        ));

        let osc7501 = format!("label=build{ch}ok");
        assert!(matches!(
            gate.validate_osc7501(osc7501.as_bytes()),
            Err(ProtocolError::Dropped {
                protocol: ProtocolKind::Osc7501,
                reason: DropReason::ControlCharacter,
                ..
            })
        ));
    }

    // Percent-encoded RLO (%E2%80%AE) in OSC 7 path must also be rejected.
    assert!(matches!(
        gate.validate_osc7(b"file:///tmp/dir%E2%80%AEname"),
        Err(ProtocolError::Dropped {
            protocol: ProtocolKind::Osc7,
            reason: DropReason::ControlCharacter,
            ..
        })
    ));
}

// ---------------------------------------------------------------------------
// F5: OSC 52 exact-cap base64 length bound
// ---------------------------------------------------------------------------

#[test]
fn osc52_allows_exact_cap_writes_and_rejects_cap_plus_one() {
    for cap in [1usize, 2, 3, 16, 17] {
        let mut caps = ProtocolCapabilities::default();
        caps.limits.osc52_max_encoded_bytes = 256;
        caps.limits.osc52_max_decoded_bytes = cap;
        let mut gate = ProtocolGate::from_policy(TrustPolicy::new(caps));

        let exact_bytes = vec![b'A'; cap];
        let exact_payload = format!("c;{}", STANDARD.encode(&exact_bytes));
        let action = gate.validate_osc52(exact_payload.as_bytes()).unwrap();
        assert_eq!(
            action,
            Osc52Action::Write {
                targets: vec![ourio_protocol::ClipboardTarget::Clipboard],
                data: exact_bytes,
            },
            "exact cap {cap} must succeed"
        );

        let over_bytes = vec![b'A'; cap + 1];
        let over_payload = format!("c;{}", STANDARD.encode(&over_bytes));
        let err = gate.validate_osc52(over_payload.as_bytes()).unwrap_err();
        assert!(
            matches!(
                err,
                ProtocolError::Dropped {
                    protocol: ProtocolKind::Osc52,
                    reason: DropReason::PayloadTooLarge,
                    ..
                }
            ),
            "cap+1 ({}) must fail with PayloadTooLarge",
            cap + 1
        );
    }
}

// ---------------------------------------------------------------------------
// F6: OSC 7 ?/# and // prefix; OSC 133 duplicate metadata keys
// ---------------------------------------------------------------------------

#[test]
fn osc7_rejects_query_fragment_and_double_slash_prefix() {
    let mut gate = ProtocolGate::from_policy(TrustPolicy::default());

    for payload in [
        &b"file:///tmp/dir?query=1"[..],
        &b"file:///tmp/dir#fragment"[..],
        &b"file://localhost//server/share"[..],
        &b"file://localhost/%2fserver/share"[..],
    ] {
        let err = gate.validate_osc7(payload).unwrap_err();
        assert_eq!(
            err,
            ProtocolError::Dropped {
                protocol: ProtocolKind::Osc7,
                reason: DropReason::MalformedSyntax,
                byte_len: payload.len(),
            },
            "expected MalformedSyntax for {payload:?}"
        );
    }
}

#[test]
fn osc133_rejects_duplicate_metadata_keys() {
    let mut gate = ProtocolGate::from_policy(TrustPolicy::default());

    for payload in [&b"A;aid=1;aid=2"[..], &b"D;0;k=i;k=s"[..]] {
        let err = gate.validate_osc133(payload).unwrap_err();
        assert_eq!(
            err,
            ProtocolError::Dropped {
                protocol: ProtocolKind::Osc133,
                reason: DropReason::MalformedSyntax,
                byte_len: payload.len(),
            },
            "expected MalformedSyntax for {payload:?}"
        );
    }
}

// ---------------------------------------------------------------------------
// F7: ProtocolGate::validate_osc7_canonical records drop stats
// ---------------------------------------------------------------------------

#[test]
fn validate_osc7_canonical_records_canonicalization_rejections() {
    let base = std::env::temp_dir()
        .join(format!("ourio-protocol-f7-test-{}", std::process::id()));
    let root = base.join("allowed");
    let outside = base.join("outside");
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(&outside).unwrap();

    let mut gate = ProtocolGate::from_policy(TrustPolicy::default());

    #[cfg(unix)]
    {
        let link = root.join("escape");
        std::os::unix::fs::symlink(&outside, &link).unwrap();

        let escape_uri = format!("file://{}", link.display());
        let err = gate
            .validate_osc7_canonical(escape_uri.as_bytes(), Some(&root))
            .unwrap_err();
        assert!(matches!(
            err,
            ProtocolError::Dropped {
                protocol: ProtocolKind::Osc7,
                reason: DropReason::SymlinkEscape,
                ..
            }
        ));
        assert_eq!(gate.drop_stats(ProtocolKind::Osc7).total_drops, 1);

        let missing_uri = format!("file://{}/does-not-exist", root.display());
        let err = gate
            .validate_osc7_canonical(missing_uri.as_bytes(), Some(&root))
            .unwrap_err();
        assert!(matches!(
            err,
            ProtocolError::Dropped {
                protocol: ProtocolKind::Osc7,
                reason: DropReason::PathNotDirectory,
                ..
            }
        ));
        assert_eq!(gate.drop_stats(ProtocolKind::Osc7).total_drops, 2);

        let ok_uri = format!("file://{}", root.display());
        let canonical = gate
            .validate_osc7_canonical(ok_uri.as_bytes(), Some(&root))
            .unwrap();
        assert_eq!(canonical, std::fs::canonicalize(&root).unwrap());
    }

    let _ = std::fs::remove_dir_all(&base);
}

// ---------------------------------------------------------------------------
// D1-F1: Strict Kitty m=1 continuation key allowlist & interleaved rejection
// ---------------------------------------------------------------------------

#[test]
fn kitty_continuation_rejects_disallowed_keys_and_resets_state() {
    let mut caps = ProtocolCapabilities::default();
    caps.limits.kitty_max_images = 1;
    caps.limits.kitty_max_pixels = 10_000;
    caps.limits.kitty_max_payload_bytes = 1024;
    let mut gate = ProtocolGate::from_policy(TrustPolicy::new(caps));

    let png_bomb = format!("Gm=0,f=100;{}", make_png_ihdr_b64(65_535, 65_535));
    let disallowed_continuations: Vec<Vec<u8>> = vec![
        png_bomb.into_bytes(),
        b"Gm=0,s=0,v=0;AAAA".to_vec(),
        b"Gm=0,s=20,v=20;AAAA".to_vec(),
        b"Gm=0,f=32;AAAA".to_vec(),
        b"Gm=0,i=9;AAAA".to_vec(),
        b"Gm=0,t=d;AAAA".to_vec(),
        b"Gm=0,o=z;AAAA".to_vec(),
        b"Ga=T,m=0;AAAA".to_vec(),
        b"Ga=f,m=0;AAAA".to_vec(),
        b"Ga=q,f=32,s=1,v=1;AAAA".to_vec(),
        b"Ga=d".to_vec(),
    ];

    for bad_cont in &disallowed_continuations {
        gate.validate_kitty_graphics(b"Ga=t,f=32,s=1,v=1,m=1;AAAA")
            .unwrap();
        let err = gate.validate_kitty_graphics(bad_cont).unwrap_err();
        assert_eq!(
            err,
            ProtocolError::Dropped {
                protocol: ProtocolKind::KittyGraphics,
                reason: DropReason::MalformedSyntax,
                byte_len: bad_cont.len(),
            },
            "expected MalformedSyntax for continuation {:?}",
            String::from_utf8_lossy(bad_cont)
        );
    }

    // In-flight state was cleanly reset after each rejection; a valid transfer now completes.
    gate.validate_kitty_graphics(b"Ga=t,f=32,s=1,v=1,m=1;AAAA")
        .unwrap();
    gate.validate_kitty_graphics(b"Gm=0,q=2;AAAA").unwrap();

    // Quota is now consumed by that completed image.
    assert!(matches!(
        gate.validate_kitty_graphics(b"Ga=t,f=32,s=1,v=1;AAAA"),
        Err(ProtocolError::Dropped {
            reason: DropReason::ImageCountQuotaExceeded,
            ..
        })
    ));
}

#[test]
fn kitty_frame_continuation_allows_a_f_and_rejects_non_direct_or_non_alloc_m1() {
    let mut gate =
        ProtocolGate::from_policy(TrustPolicy::default().with_kitty_file_transfer(true));

    // Frame continuation may repeat a=f along with m= and q=.
    gate.validate_kitty_graphics(b"Ga=f,f=32,s=1,v=1,m=1;AAAA")
        .unwrap();
    gate.validate_kitty_graphics(b"Ga=f,m=0,q=1;AAAA").unwrap();

    // m=1 is disallowed on non-Direct medium even when file transfer is allowed,
    // and disallowed on Query/Put/Delete/Animate/Compose.
    for payload in [
        &b"Ga=t,f=100,t=f,m=1;L3RtcC9pbWcucG5n"[..],
        &b"Ga=q,f=32,s=1,v=1,m=1;AAAA"[..],
        &b"Ga=p,i=1,m=1"[..],
        &b"Ga=d,m=1"[..],
        &b"Ga=a,m=1"[..],
        &b"Ga=c,m=1"[..],
    ] {
        let err = gate.validate_kitty_graphics(payload).unwrap_err();
        assert_eq!(
            err,
            ProtocolError::Dropped {
                protocol: ProtocolKind::KittyGraphics,
                reason: DropReason::MalformedSyntax,
                byte_len: payload.len(),
            },
            "expected MalformedSyntax for {:?}",
            String::from_utf8_lossy(payload)
        );
    }
}

// ---------------------------------------------------------------------------
// D1-F2: Query dimension/IHDR validation, non-payload actions, single-axis s/v
// ---------------------------------------------------------------------------

#[test]
fn kitty_query_validates_dimensions_and_ihdr_without_consuming_image_quota() {
    let mut caps = ProtocolCapabilities::default();
    caps.limits.kitty_max_images = 1;
    caps.limits.kitty_max_pixels = 1000;
    let mut gate = ProtocolGate::from_policy(TrustPolicy::new(caps));

    // Query with 65535x65535 PNG bomb must be rejected with PixelQuotaExceeded.
    let bomb = format!("Ga=q,f=100;{}", make_png_ihdr_b64(65_535, 65_535));
    let err = gate.validate_kitty_graphics(bomb.as_bytes()).unwrap_err();
    assert!(matches!(
        err,
        ProtocolError::Dropped {
            protocol: ProtocolKind::KittyGraphics,
            reason: DropReason::PixelQuotaExceeded,
            ..
        }
    ));

    // Query with zero dimensions must be rejected with MalformedSyntax.
    let err = gate
        .validate_kitty_graphics(b"Ga=q,f=32,s=0,v=0;AAAA")
        .unwrap_err();
    assert!(matches!(
        err,
        ProtocolError::Dropped {
            protocol: ProtocolKind::KittyGraphics,
            reason: DropReason::MalformedSyntax,
            ..
        }
    ));

    // Valid queries must succeed and NOT consume active_kitty_images quota.
    gate.validate_kitty_graphics(b"Ga=q,f=32,s=1,v=1;AAAA")
        .unwrap();
    let ok_png_q = format!("Ga=q,f=100;{}", make_png_ihdr_b64(10, 10));
    gate.validate_kitty_graphics(ok_png_q.as_bytes()).unwrap();
    gate.validate_kitty_graphics(b"Ga=t,f=32,s=1,v=1;AAAA")
        .unwrap();
}

#[test]
fn kitty_non_payload_actions_reject_payload_format_medium_and_single_axis_bounds() {
    let mut caps = ProtocolCapabilities::default();
    caps.limits.kitty_max_pixels = 1000;
    let mut gate = ProtocolGate::from_policy(TrustPolicy::new(caps));

    // Non-empty payload, f=, and t= on Put/Delete/Animate/Compose -> MalformedSyntax.
    for payload in [
        &b"Ga=p,i=1;AAAA"[..],
        &b"Ga=d;AAAA"[..],
        &b"Ga=a,i=1;AAAA"[..],
        &b"Ga=c,i=1;AAAA"[..],
        &b"Ga=p,i=1,f=32"[..],
        &b"Ga=d,f=100"[..],
        &b"Ga=a,i=1,t=d"[..],
        &b"Ga=c,i=1,t=d"[..],
    ] {
        let err = gate.validate_kitty_graphics(payload).unwrap_err();
        assert_eq!(
            err,
            ProtocolError::Dropped {
                protocol: ProtocolKind::KittyGraphics,
                reason: DropReason::MalformedSyntax,
                byte_len: payload.len(),
            },
            "expected MalformedSyntax for {:?}",
            String::from_utf8_lossy(payload)
        );
    }

    // Single-axis s=4294967295 / v=4294967295 on f=100 and Put -> PixelQuotaExceeded.
    let png_s_huge = format!("Ga=t,f=100,s=4294967295;{}", make_png_ihdr_b64(10, 10));
    let png_v_huge = format!("Ga=t,f=100,v=4294967295;{}", make_png_ihdr_b64(10, 10));
    for payload in [
        png_s_huge.as_bytes(),
        png_v_huge.as_bytes(),
        &b"Ga=p,i=1,s=4294967295"[..],
        &b"Ga=p,i=1,v=4294967295"[..],
    ] {
        let err = gate.validate_kitty_graphics(payload).unwrap_err();
        assert_eq!(
            err,
            ProtocolError::Dropped {
                protocol: ProtocolKind::KittyGraphics,
                reason: DropReason::PixelQuotaExceeded,
                byte_len: payload.len(),
            },
            "expected PixelQuotaExceeded for {:?}",
            String::from_utf8_lossy(payload)
        );
    }

    // Single-axis s=0 / v=0 on f=100 and Put -> MalformedSyntax.
    let png_s_zero = format!("Ga=t,f=100,s=0;{}", make_png_ihdr_b64(10, 10));
    for payload in [
        png_s_zero.as_bytes(),
        &b"Ga=p,i=1,s=0"[..],
        &b"Ga=p,i=1,v=0"[..],
    ] {
        let err = gate.validate_kitty_graphics(payload).unwrap_err();
        assert_eq!(
            err,
            ProtocolError::Dropped {
                protocol: ProtocolKind::KittyGraphics,
                reason: DropReason::MalformedSyntax,
                byte_len: payload.len(),
            },
            "expected MalformedSyntax for {:?}",
            String::from_utf8_lossy(payload)
        );
    }
}
