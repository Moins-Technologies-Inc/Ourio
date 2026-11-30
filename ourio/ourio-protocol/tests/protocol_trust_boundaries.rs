//! Integration tests for `ourio-protocol` capability negotiation and trust boundaries.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ourio_protocol::{
    ClipboardTarget, DropReason, KittyAction, KittyTransmissionMedium, Osc52Action,
    ProtocolCapabilities, ProtocolError, ProtocolGate, ProtocolKind, ProtocolLimits,
    SessionActivityState, ShellIntegrationEvent, TrustPolicy, negotiate,
};

// ---------------------------------------------------------------------------
// Capability negotiation
// ---------------------------------------------------------------------------

#[test]
fn default_capabilities_disable_osc52_read_and_kitty_file_transfer() {
    let caps = ProtocolCapabilities::default();
    assert!(caps.osc7);
    assert!(caps.osc52_write);
    assert!(!caps.osc52_read, "osc52_read must default to false");
    assert!(caps.osc133);
    assert!(caps.osc7501);
    assert!(caps.kitty_graphics);
    assert!(
        !caps.kitty_file_transfer,
        "kitty_file_transfer must default to false"
    );
    assert!(!caps.dcs_passthrough);
    assert!(caps.csi_passthrough);
}

#[test]
fn negotiate_never_enables_capability_refused_by_local_policy() {
    let local = TrustPolicy::default();
    let remote = ProtocolCapabilities {
        osc52_read: true,
        kitty_file_transfer: true,
        dcs_passthrough: true,
        limits: ProtocolLimits {
            osc7_max_bytes: 1_000_000,
            osc52_max_encoded_bytes: 10_000_000,
            kitty_max_pixels: u64::MAX,
            ..Default::default()
        },
        ..Default::default()
    };

    let negotiated = negotiate(&local, &remote);
    assert!(!negotiated.osc52_read);
    assert!(!negotiated.kitty_file_transfer);
    assert!(!negotiated.dcs_passthrough);
    assert_eq!(
        negotiated.limits.osc7_max_bytes,
        local.capabilities.limits.osc7_max_bytes
    );
    assert_eq!(
        negotiated.limits.osc52_max_encoded_bytes,
        local.capabilities.limits.osc52_max_encoded_bytes
    );
    assert_eq!(
        negotiated.limits.kitty_max_pixels,
        local.capabilities.limits.kitty_max_pixels
    );
}

#[test]
fn negotiate_respects_stricter_remote_limits_and_disabled_flags() {
    let local = TrustPolicy::default().with_osc52_read(true);
    let remote = ProtocolCapabilities {
        osc7: false,
        osc52_read: true,
        limits: ProtocolLimits {
            osc52_max_encoded_bytes: 2048,
            ..Default::default()
        },
        ..Default::default()
    };

    let negotiated = negotiate(&local, &remote);
    assert!(!negotiated.osc7);
    assert!(negotiated.osc52_read);
    assert_eq!(negotiated.limits.osc52_max_encoded_bytes, 2048);
}

#[test]
fn all_disabled_gate_rejects_every_protocol_with_capability_disabled() {
    let mut gate =
        ProtocolGate::from_policy(TrustPolicy::new(ProtocolCapabilities::all_disabled()));

    assert!(matches!(
        gate.validate_osc7(b"file:///tmp"),
        Err(ProtocolError::Dropped {
            protocol: ProtocolKind::Osc7,
            reason: DropReason::CapabilityDisabled,
            ..
        })
    ));
    assert!(matches!(
        gate.validate_osc52(b"c;aGVsbG8="),
        Err(ProtocolError::Dropped {
            protocol: ProtocolKind::Osc52,
            reason: DropReason::CapabilityDisabled,
            ..
        })
    ));
    assert!(matches!(
        gate.validate_osc133(b"A"),
        Err(ProtocolError::Dropped {
            protocol: ProtocolKind::Osc133,
            reason: DropReason::CapabilityDisabled,
            ..
        })
    ));
    assert!(matches!(
        gate.validate_osc7501(b"idle"),
        Err(ProtocolError::Dropped {
            protocol: ProtocolKind::Osc7501,
            reason: DropReason::CapabilityDisabled,
            ..
        })
    ));
    assert!(matches!(
        gate.validate_kitty_graphics(b"Ga=q;"),
        Err(ProtocolError::Dropped {
            protocol: ProtocolKind::KittyGraphics,
            reason: DropReason::CapabilityDisabled,
            ..
        })
    ));
    assert!(matches!(
        gate.validate_dcs(b"+q544e"),
        Err(ProtocolError::Dropped {
            protocol: ProtocolKind::DcsPassthrough,
            reason: DropReason::CapabilityDisabled,
            ..
        })
    ));
    assert!(matches!(
        gate.validate_csi(b"0m"),
        Err(ProtocolError::Dropped {
            protocol: ProtocolKind::CsiPassthrough,
            reason: DropReason::CapabilityDisabled,
            ..
        })
    ));
    assert_eq!(gate.total_drops(), 7);
}

// ---------------------------------------------------------------------------
// OSC 7 (CWD)
// ---------------------------------------------------------------------------

#[test]
fn osc7_accepts_valid_local_file_uris_and_percent_decodes() {
    let policy = TrustPolicy::default().with_local_hostname("workstation.local");
    let mut gate = ProtocolGate::from_policy(policy);

    let cwd1 = gate.validate_osc7(b"file:///var/tmp/project").unwrap();
    assert_eq!(cwd1.as_path(), Path::new("/var/tmp/project"));

    let cwd2 = gate
        .validate_osc7(b"file://localhost/var/tmp/my%20dir")
        .unwrap();
    assert_eq!(cwd2.as_path(), Path::new("/var/tmp/my dir"));

    let cwd3 = gate
        .validate_osc7(b"file://WORKSTATION.LOCAL/opt/apps")
        .unwrap();
    assert_eq!(cwd3.as_path(), Path::new("/opt/apps"));
}

#[test]
fn osc7_rejects_foreign_host_traversal_nul_control_and_bad_scheme() {
    let policy = TrustPolicy::default().with_local_hostname("box-a");
    let mut gate = ProtocolGate::from_policy(policy);

    let cases: &[(&[u8], DropReason)] = &[
        (b"file://evil.example/etc/passwd", DropReason::ForeignHost),
        (b"file://user@localhost/tmp", DropReason::ForeignHost),
        (b"http://localhost/tmp", DropReason::InvalidScheme),
        (b"file:/tmp/no-double-slash", DropReason::InvalidScheme),
        (
            b"file://localhost/tmp/../etc/passwd",
            DropReason::PathTraversal,
        ),
        (b"file:///tmp/%2e%2e/etc", DropReason::PathTraversal),
        (b"file:///tmp/bad%00path", DropReason::NulByte),
        (b"file:///tmp/bad\x00path", DropReason::NulByte),
        (b"file:///tmp/bad%1bpath", DropReason::ControlCharacter),
        (b"file:///tmp/bad%07bell", DropReason::ControlCharacter),
        (b"file:///tmp/bad%ffutf8", DropReason::InvalidUtf8),
        (b"file:///tmp/bad%2", DropReason::MalformedSyntax),
        (b"file://localhost", DropReason::RelativePath),
    ];

    for (payload, expected_reason) in cases {
        let err = gate.validate_osc7(payload).unwrap_err();
        assert_eq!(
            err,
            ProtocolError::Dropped {
                protocol: ProtocolKind::Osc7,
                reason: *expected_reason,
                byte_len: payload.len(),
            },
            "unexpected result for payload {payload:?}"
        );
    }
}

#[test]
fn osc7_enforces_max_length_and_symlink_canonicalization() {
    let mut caps = ProtocolCapabilities::default();
    caps.limits.osc7_max_bytes = 32;
    let mut gate = ProtocolGate::from_policy(TrustPolicy::new(caps));

    let oversized = b"file:///aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    let err = gate.validate_osc7(oversized).unwrap_err();
    assert_eq!(
        err,
        ProtocolError::Dropped {
            protocol: ProtocolKind::Osc7,
            reason: DropReason::PayloadTooLarge,
            byte_len: oversized.len(),
        }
    );

    // Canonicalization helper: rejects symlink escaping allowed root.
    let base = std::env::temp_dir()
        .join(format!("ourio-protocol-osc7-test-{}", std::process::id()));
    let root = base.join("allowed");
    let outside = base.join("outside");
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(&outside).unwrap();

    #[cfg(unix)]
    {
        let link = root.join("escape");
        std::os::unix::fs::symlink(&outside, &link).unwrap();

        let mut gate_full = ProtocolGate::from_policy(TrustPolicy::default());
        let uri = format!("file://{}", link.display());
        let validated = gate_full.validate_osc7(uri.as_bytes()).unwrap();
        let canon_err = validated.canonicalize(Some(&root)).unwrap_err();
        assert!(matches!(
            canon_err,
            ProtocolError::Dropped {
                protocol: ProtocolKind::Osc7,
                reason: DropReason::SymlinkEscape,
                ..
            }
        ));

        let ok_uri = format!("file://{}", root.display());
        let ok_cwd = gate_full.validate_osc7(ok_uri.as_bytes()).unwrap();
        let canonical = ok_cwd.canonicalize(Some(&root)).unwrap();
        assert_eq!(canonical, std::fs::canonicalize(&root).unwrap());
    }

    let _ = std::fs::remove_dir_all(&base);
}

// ---------------------------------------------------------------------------
// OSC 52 (Clipboard)
// ---------------------------------------------------------------------------

#[test]
fn osc52_rejects_read_by_default_and_allows_when_opted_in() {
    let mut default_gate = ProtocolGate::from_policy(TrustPolicy::default());
    let err = default_gate.validate_osc52(b"c;?").unwrap_err();
    assert_eq!(
        err,
        ProtocolError::Dropped {
            protocol: ProtocolKind::Osc52,
            reason: DropReason::ClipboardReadDisabled,
            byte_len: 3,
        }
    );

    let opt_in = TrustPolicy::default().with_osc52_read(true);
    let mut opt_in_gate = ProtocolGate::from_policy(opt_in);
    let action = opt_in_gate.validate_osc52(b"cp;?").unwrap();
    assert_eq!(
        action,
        Osc52Action::Read {
            targets: vec![ClipboardTarget::Clipboard, ClipboardTarget::Primary],
        }
    );
}

#[test]
fn osc52_validates_write_clear_and_rejects_bad_base64_or_oversized() {
    let mut caps = ProtocolCapabilities::default();
    caps.limits.osc52_max_encoded_bytes = 64;
    caps.limits.osc52_max_decoded_bytes = 16;
    let mut gate = ProtocolGate::from_policy(TrustPolicy::new(caps));

    // "hello" -> aGVsbG8=
    let write = gate.validate_osc52(b"c;aGVsbG8=").unwrap();
    assert_eq!(
        write,
        Osc52Action::Write {
            targets: vec![ClipboardTarget::Clipboard],
            data: b"hello".to_vec(),
        }
    );

    // Empty selector defaults to Clipboard; empty payload is Clear.
    let clear = gate.validate_osc52(b";").unwrap();
    assert_eq!(
        clear,
        Osc52Action::Clear {
            targets: vec![ClipboardTarget::Clipboard],
        }
    );

    // Invalid target selector
    let err = gate.validate_osc52(b"z;aGVsbG8=").unwrap_err();
    assert!(matches!(
        err,
        ProtocolError::Dropped {
            reason: DropReason::InvalidClipboardTarget,
            ..
        }
    ));

    // Invalid base64
    let err = gate.validate_osc52(b"c;!!!not-base64!!!").unwrap_err();
    assert!(matches!(
        err,
        ProtocolError::Dropped {
            reason: DropReason::InvalidBase64,
            ..
        }
    ));

    // Decoded size exceeds 16 bytes (24 bytes -> 32 base64 chars, within 64 encoded)
    let too_big_decoded = b"c;QUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFB";
    let err = gate.validate_osc52(too_big_decoded).unwrap_err();
    assert!(matches!(
        err,
        ProtocolError::Dropped {
            reason: DropReason::PayloadTooLarge,
            ..
        }
    ));
}

// ---------------------------------------------------------------------------
// OSC 133 (Shell Integration)
// ---------------------------------------------------------------------------

#[test]
fn osc133_parses_lifecycle_markers_and_rejects_invalid() {
    let mut gate = ProtocolGate::from_policy(TrustPolicy::default());

    assert_eq!(
        gate.validate_osc133(b"A").unwrap(),
        ShellIntegrationEvent::PromptStart { metadata: vec![] }
    );
    assert_eq!(
        gate.validate_osc133(b"B").unwrap(),
        ShellIntegrationEvent::CommandStart { metadata: vec![] }
    );
    assert_eq!(
        gate.validate_osc133(b"C").unwrap(),
        ShellIntegrationEvent::CommandExecuted { metadata: vec![] }
    );
    assert_eq!(
        gate.validate_osc133(b"D;0;aid=123;k=i").unwrap(),
        ShellIntegrationEvent::CommandFinished {
            exit_code: Some(0),
            metadata: vec![
                ("aid".to_string(), "123".to_string()),
                ("k".to_string(), "i".to_string()),
            ],
        }
    );
    assert_eq!(
        gate.validate_osc133(b"D").unwrap(),
        ShellIntegrationEvent::CommandFinished {
            exit_code: None,
            metadata: vec![],
        }
    );

    assert!(matches!(
        gate.validate_osc133(b"D;not_a_number"),
        Err(ProtocolError::Dropped {
            reason: DropReason::InvalidExitCode,
            ..
        })
    ));
    assert!(matches!(
        gate.validate_osc133(b"X"),
        Err(ProtocolError::Dropped {
            reason: DropReason::MalformedSyntax,
            ..
        })
    ));
    assert!(matches!(
        gate.validate_osc133(b"A;k=\x1b[31m"),
        Err(ProtocolError::Dropped {
            reason: DropReason::ControlCharacter,
            ..
        })
    ));
}

// ---------------------------------------------------------------------------
// OSC 7501 (Session Activity / Progress / Attention)
// ---------------------------------------------------------------------------

#[test]
fn osc7501_parses_activity_and_rejects_ansi_or_out_of_range_progress() {
    let mut gate = ProtocolGate::from_policy(TrustPolicy::default());

    let act = gate
        .validate_osc7501(b"state=running;progress=75;label=Compiling crate")
        .unwrap();
    assert_eq!(act.state, Some(SessionActivityState::Running));
    assert_eq!(act.progress, Some(75));
    assert_eq!(act.label.as_deref(), Some("Compiling crate"));

    let bare = gate.validate_osc7501(b"attention").unwrap();
    assert_eq!(bare.state, Some(SessionActivityState::Attention));
    assert_eq!(bare.progress, None);

    assert!(matches!(
        gate.validate_osc7501(b"progress=101"),
        Err(ProtocolError::Dropped {
            reason: DropReason::InvalidProgress,
            ..
        })
    ));
    assert!(matches!(
        gate.validate_osc7501(b"label=\x1b[31mred"),
        Err(ProtocolError::Dropped {
            reason: DropReason::ControlCharacter,
            ..
        })
    ));
    assert!(matches!(
        gate.validate_osc7501(b"state=unknown"),
        Err(ProtocolError::Dropped {
            reason: DropReason::MalformedSyntax,
            ..
        })
    ));
}

// ---------------------------------------------------------------------------
// Kitty Graphics & DCS/CSI Passthrough
// ---------------------------------------------------------------------------

#[test]
fn kitty_graphics_blocks_file_transfer_by_default_and_enforces_quotas() {
    let mut caps = ProtocolCapabilities::default();
    caps.limits.kitty_max_pixels = 1000;
    caps.limits.kitty_max_images = 2;
    let mut gate = ProtocolGate::from_policy(TrustPolicy::new(caps));

    // Rejects t=f, t=t, t=s by default (prevents local file exfiltration!)
    for payload in [
        &b"Ga=t,f=100,t=f;/ZXRjL3Bhc3N3ZA=="[..],
        &b"Ga=t,f=100,t=t;/dG1wL3RlbXA="[..],
        &b"Ga=t,f=100,t=s;c2htX25hbWU="[..],
    ] {
        let err = gate.validate_kitty_graphics(payload).unwrap_err();
        assert_eq!(
            err,
            ProtocolError::Dropped {
                protocol: ProtocolKind::KittyGraphics,
                reason: DropReason::UnsupportedTransmissionMedium,
                byte_len: payload.len(),
            }
        );
    }

    // Valid direct transmit
    let cmd = gate
        .validate_kitty_graphics(b"Ga=T,f=32,t=d,i=7,s=10,v=10,m=0;AAAA")
        .unwrap();
    assert_eq!(cmd.action, KittyAction::TransmitAndDisplay);
    assert_eq!(cmd.medium, KittyTransmissionMedium::Direct);
    assert_eq!(cmd.image_id, Some(7));
    assert_eq!(cmd.width, Some(10));
    assert_eq!(cmd.height, Some(10));
    assert!(!cmd.more_chunks);
    assert_eq!(cmd.payload, vec![0, 0, 0]);

    // Pixel quota exceeded (100 * 100 = 10000 > 1000)
    let err = gate
        .validate_kitty_graphics(b"Ga=t,f=32,s=100,v=100;AAAA")
        .unwrap_err();
    assert!(matches!(
        err,
        ProtocolError::Dropped {
            reason: DropReason::PixelQuotaExceeded,
            ..
        }
    ));

    // Second image succeeds, third hits image count quota (max 2)
    gate.validate_kitty_graphics(b"Ga=t,f=32,s=2,v=2;AAAA")
        .unwrap();
    let err = gate
        .validate_kitty_graphics(b"Ga=t,f=32,s=2,v=2;AAAA")
        .unwrap_err();
    assert!(matches!(
        err,
        ProtocolError::Dropped {
            reason: DropReason::ImageCountQuotaExceeded,
            ..
        }
    ));

    // Releasing an image frees quota
    gate.release_kitty_image();
    gate.validate_kitty_graphics(b"Ga=t,f=32,s=2,v=2;AAAA")
        .unwrap();
}

#[test]
fn dcs_and_csi_passthrough_enforce_policy_and_bounds() {
    let mut default_gate = ProtocolGate::from_policy(TrustPolicy::default());
    assert!(matches!(
        default_gate.validate_dcs(b"+q544e"),
        Err(ProtocolError::Dropped {
            protocol: ProtocolKind::DcsPassthrough,
            reason: DropReason::CapabilityDisabled,
            ..
        })
    ));

    let csi = default_gate.validate_csi(b"38;2;255;0;0m").unwrap();
    assert_eq!(csi.as_bytes(), b"38;2;255;0;0m");

    assert!(matches!(
        default_gate.validate_csi(b"38;\x00m"),
        Err(ProtocolError::Dropped {
            protocol: ProtocolKind::CsiPassthrough,
            reason: DropReason::NulByte,
            ..
        })
    ));

    let enabled_dcs = TrustPolicy::default().with_dcs_passthrough(true);
    let mut dcs_gate = ProtocolGate::from_policy(enabled_dcs);
    let dcs = dcs_gate.validate_dcs(b"+q544e").unwrap();
    assert_eq!(dcs.as_bytes(), b"+q544e");
}

// ---------------------------------------------------------------------------
// Rate-limited tracing subscriber: zero raw payload logging
// ---------------------------------------------------------------------------

#[derive(Default)]
struct CapturedEvent {
    fields: BTreeMap<String, String>,
}

struct FieldVisitor {
    fields: BTreeMap<String, String>,
}

impl tracing::field::Visit for FieldVisitor {
    fn record_debug(
        &mut self,
        field: &tracing::field::Field,
        value: &dyn std::fmt::Debug,
    ) {
        self.fields
            .insert(field.name().to_string(), format!("{value:?}"));
    }

    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        self.fields
            .insert(field.name().to_string(), value.to_string());
    }

    fn record_u64(&mut self, field: &tracing::field::Field, value: u64) {
        self.fields
            .insert(field.name().to_string(), value.to_string());
    }
}

struct CaptureSubscriber {
    thread_id: std::thread::ThreadId,
    events: Arc<Mutex<Vec<CapturedEvent>>>,
}

impl tracing::Subscriber for CaptureSubscriber {
    fn enabled(&self, _metadata: &tracing::Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, _span: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(1)
    }

    fn record(&self, _span: &tracing::span::Id, _values: &tracing::span::Record<'_>) {}

    fn record_follows_from(
        &self,
        _span: &tracing::span::Id,
        _follows: &tracing::span::Id,
    ) {
    }

    fn event(&self, event: &tracing::Event<'_>) {
        if std::thread::current().id() != self.thread_id {
            return;
        }
        let mut visitor = FieldVisitor {
            fields: BTreeMap::new(),
        };
        event.record(&mut visitor);
        self.events.lock().unwrap().push(CapturedEvent {
            fields: visitor.fields,
        });
    }

    fn enter(&self, _span: &tracing::span::Id) {}
    fn exit(&self, _span: &tracing::span::Id) {}
}

#[test]
fn dropped_sequences_rate_limit_warnings_and_never_log_raw_payload() {
    let events = Arc::new(Mutex::new(Vec::new()));
    let subscriber = CaptureSubscriber {
        thread_id: std::thread::current().id(),
        events: Arc::clone(&events),
    };
    tracing::subscriber::set_global_default(subscriber).unwrap();

    let caps = ProtocolCapabilities {
        limits: ProtocolLimits {
            warn_rate_limit_window: Duration::from_secs(60),
            warn_rate_limit_burst: 3,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut gate = ProtocolGate::from_policy(TrustPolicy::new(caps));

    let secret_canary = "TOP_SECRET_CANARY_987654321";
    let bad_osc7 = format!("file://evil.host/{secret_canary}");
    let bad_osc52 = format!("c;NOT_BASE64_{secret_canary}");
    let bad_kitty = format!("Ga=t,t=f;{secret_canary}");

    for _ in 0..10 {
        let _ = gate.validate_osc7(bad_osc7.as_bytes());
    }
    let _ = gate.validate_osc52(bad_osc52.as_bytes());
    let _ = gate.validate_kitty_graphics(bad_kitty.as_bytes());

    let osc7_stats = gate.drop_stats(ProtocolKind::Osc7);
    assert_eq!(osc7_stats.total_drops, 10);
    assert_eq!(osc7_stats.warnings_emitted, 3);
    assert_eq!(osc7_stats.warnings_suppressed, 7);

    let captured = events.lock().unwrap();
    // 3 from osc7 + 1 from osc52 + 1 from kitty = 5 events total
    assert_eq!(captured.len(), 5);

    for ev in captured.iter() {
        assert!(ev.fields.contains_key("protocol"));
        assert!(ev.fields.contains_key("reason"));
        assert!(ev.fields.contains_key("byte_len"));
        for (k, v) in &ev.fields {
            assert!(
                !v.contains(secret_canary),
                "raw payload canary leaked into tracing field {k}={v}"
            );
            assert!(
                !v.contains("evil.host"),
                "raw payload host leaked into tracing field {k}={v}"
            );
        }
    }
}
