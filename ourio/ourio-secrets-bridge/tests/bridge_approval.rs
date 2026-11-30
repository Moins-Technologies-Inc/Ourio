//! Integration tests for `SecretsBridge` lifecycle, approval binding, monotonic
//! TTL, replay protection, and redaction.

mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::{
    CapturingSubscriber, FixedClock, MockTransport, RecordingPtySink, StaticConsentGate,
    TempSocketDir, enabled_config, sample_request,
};
use ourio_secrets_bridge::{
    ApprovalVerifier, AutofillReceipt, Capability, Clock, ConsentDecision, OuroWardenConfig,
    PROTOCOL_INTERFACE, PROTOCOL_VERSION, PaneId, ProviderAvailability, PtySink, RequestNonce,
    SecretBytes, SecretPromptRequest, SecretText, SecretsBridge, SecretsBridgeError,
    SecretsTransport, SshAgentState, SystemClock, UnixSocketTransport,
};
use serde_json::Value;
use zeroize::Zeroizing;

#[test]
fn disabled_by_default_degrades_cleanly_and_blocks_operations() {
    let config = OuroWardenConfig::default();
    assert!(!config.ipc_enabled);

    let mut bridge = SecretsBridge::new(
        config,
        MockTransport::full("top-secret"),
        FixedClock::new(100_000),
    );
    assert!(!bridge.is_enabled());
    assert_eq!(bridge.discover(), ProviderAvailability::Disabled);
    assert!(matches!(
        bridge.ssh_agent_status(),
        Err(SecretsBridgeError::Disabled)
    ));

    let req = sample_request("nonce-disabled", 1);
    let approval = bridge.prepare_approval_request(&req).approve();
    let mut sink = RecordingPtySink::with_focus(PaneId(1));
    assert!(matches!(
        bridge.request_secret_and_autofill(&req, Some(&approval), &mut sink),
        Err(SecretsBridgeError::Disabled)
    ));
    assert!(sink.writes.is_empty());
}

#[test]
fn config_validation_rejects_zero_and_excessive_timeouts_and_ttls() {
    let mut cfg = enabled_config();
    cfg.io_timeout = Duration::ZERO;
    assert!(matches!(
        cfg.validate(),
        Err(SecretsBridgeError::InvalidConfig { .. })
    ));

    cfg.io_timeout = Duration::from_secs(61);
    assert!(matches!(
        cfg.validate(),
        Err(SecretsBridgeError::InvalidConfig { .. })
    ));

    cfg = enabled_config();
    cfg.approval_ttl = Duration::ZERO;
    assert!(matches!(
        cfg.validate(),
        Err(SecretsBridgeError::InvalidConfig { .. })
    ));

    cfg.approval_ttl = Duration::from_secs(301);
    assert!(matches!(
        cfg.validate(),
        Err(SecretsBridgeError::InvalidConfig { .. })
    ));

    cfg = enabled_config();
    cfg.max_payload_bytes = 0;
    assert!(matches!(
        cfg.validate(),
        Err(SecretsBridgeError::InvalidConfig { .. })
    ));

    assert!(enabled_config().validate().is_ok());
}

#[test]
fn absent_provider_degrades_cleanly() {
    let tmp = TempSocketDir::new("ourio-absent");
    let missing_path = tmp.join("nonexistent.sock");
    let config = OuroWardenConfig {
        ipc_enabled: true,
        socket_path: Some(missing_path.clone()),
        ..OuroWardenConfig::default()
    };
    let transport = UnixSocketTransport::new(missing_path, Duration::from_secs(1));
    let mut bridge = SecretsBridge::new(config, transport, FixedClock::new(100_000));

    assert!(matches!(
        bridge.discover(),
        ProviderAvailability::Absent { .. }
    ));
    assert_eq!(bridge.ssh_agent_status().unwrap(), None);

    let req = sample_request("nonce-absent", 1);
    let approval = bridge.prepare_approval_request(&req).approve();
    let mut sink = RecordingPtySink::with_focus(PaneId(1));
    assert!(matches!(
        bridge.request_secret_and_autofill(&req, Some(&approval), &mut sink),
        Err(SecretsBridgeError::ProviderUnavailable { .. })
    ));
    assert!(sink.writes.is_empty());
}

#[test]
fn capability_discovery_and_missing_capability_handling() {
    let mut transport = MockTransport::full("pw");
    transport
        .capabilities
        .supported
        .remove(&Capability::SshAgentStatus);
    transport
        .capabilities
        .supported
        .remove(&Capability::AutoFill);

    let mut bridge = SecretsBridge::new(enabled_config(), transport, FixedClock::new(100_000));
    match bridge.discover() {
        ProviderAvailability::Available(caps) => {
            assert_eq!(caps.interface, PROTOCOL_INTERFACE);
            assert_eq!(caps.version, PROTOCOL_VERSION);
            assert!(caps.supports(Capability::SecretPrompt));
            assert!(!caps.supports(Capability::SshAgentStatus));
            assert!(!caps.supports(Capability::AutoFill));
        }
        other => panic!("expected Available, got {other:?}"),
    }

    assert_eq!(bridge.ssh_agent_status().unwrap(), None);

    let req = sample_request("nonce-cap", 1);
    let approval = bridge.prepare_approval_request(&req).approve();
    let mut sink = RecordingPtySink::with_focus(PaneId(1));
    assert!(matches!(
        bridge.request_secret_and_autofill(&req, Some(&approval), &mut sink),
        Err(SecretsBridgeError::UnsupportedCapability {
            capability: Capability::AutoFill
        })
    ));
    assert!(sink.writes.is_empty());
}

#[test]
fn ssh_agent_status_returns_provider_state() {
    let bridge = SecretsBridge::new(
        enabled_config(),
        MockTransport::full("unused"),
        FixedClock::new(100_000),
    );
    let status = bridge.ssh_agent_status().unwrap().unwrap();
    assert_eq!(status.state, SshAgentState::Unlocked);
    assert_eq!(status.key_count, 2);
    assert!(status.socket_present);
}

#[test]
fn autofill_refuses_unconfirmed_and_denied_requests() {
    let mut bridge = SecretsBridge::new(
        enabled_config(),
        MockTransport::full("super-secret"),
        FixedClock::new(100_000),
    );
    let req = sample_request("nonce-unconfirmed", 7);
    let mut sink = RecordingPtySink::with_focus(PaneId(7));

    assert!(matches!(
        bridge.request_secret_and_autofill(&req, None, &mut sink),
        Err(SecretsBridgeError::UnconfirmedRequest)
    ));
    assert!(sink.writes.is_empty());

    let denied = bridge.prepare_approval_request(&req).deny();
    assert!(matches!(
        bridge.request_secret_and_autofill(&req, Some(&denied), &mut sink),
        Err(SecretsBridgeError::ApprovalDenied)
    ));
    assert!(sink.writes.is_empty());
}

#[test]
fn autofill_refuses_mismatched_nonce_pane_scope_and_unfocused_pane() {
    let mut bridge = SecretsBridge::new(
        enabled_config(),
        MockTransport::full("super-secret"),
        FixedClock::new(100_000),
    );
    let req = sample_request("nonce-expected", 3);
    let mut sink = RecordingPtySink::with_focus(PaneId(3));

    let other_nonce_req = sample_request("nonce-different", 3);
    let wrong_nonce = bridge.prepare_approval_request(&other_nonce_req).approve();
    assert!(matches!(
        bridge.request_secret_and_autofill(&req, Some(&wrong_nonce), &mut sink),
        Err(SecretsBridgeError::ApprovalNonceMismatch)
    ));

    let other_pane_req = sample_request("nonce-expected", 99);
    let wrong_pane = bridge.prepare_approval_request(&other_pane_req).approve();
    assert!(matches!(
        bridge.request_secret_and_autofill(&req, Some(&wrong_pane), &mut sink),
        Err(SecretsBridgeError::ApprovalPaneMismatch { .. })
    ));

    // Scope binding: changing prompt_label or item_hint after approval must fail.
    let approval = bridge.prepare_approval_request(&req).approve();
    let mut tampered_label = req.clone();
    tampered_label.prompt_label = "Different label".to_string();
    assert!(matches!(
        bridge.request_secret_and_autofill(&tampered_label, Some(&approval), &mut sink),
        Err(SecretsBridgeError::ApprovalScopeMismatch)
    ));

    let mut tampered_hint = req.clone();
    tampered_hint.item_hint = Some("staging-db".to_string());
    assert!(matches!(
        bridge.request_secret_and_autofill(&tampered_hint, Some(&approval), &mut sink),
        Err(SecretsBridgeError::ApprovalScopeMismatch)
    ));

    let mut unfocused_sink = RecordingPtySink::with_focus(PaneId(4));
    assert!(matches!(
        bridge.request_secret_and_autofill(&req, Some(&approval), &mut unfocused_sink),
        Err(SecretsBridgeError::ApprovalPaneMismatch { .. })
    ));
    assert!(sink.writes.is_empty());
    assert!(unfocused_sink.writes.is_empty());
}

#[test]
fn autofill_enforces_monotonic_expiry_ttl_bound_and_replay() {
    let clock = FixedClock::new(100_000);
    let mut bridge = SecretsBridge::new(
        enabled_config(),
        MockTransport::full("ephemeral-pass"),
        clock.clone(),
    );
    let req = sample_request("nonce-expiry", 5);
    let mut sink = RecordingPtySink::with_focus(PaneId(5));

    // Issue token at t=100_000 (expires at 130_000), then advance past expiry.
    let expired = bridge.prepare_approval_request(&req).approve();
    clock.set(130_001);
    assert!(matches!(
        bridge.request_secret_and_autofill(&req, Some(&expired), &mut sink),
        Err(SecretsBridgeError::ApprovalExpired)
    ));
    assert!(sink.writes.is_empty());

    // Issue token at t=130_001 (expires at 160_001); if clock jumps backward so
    // expires_at > now + approval_ttl, TTL bound rejects it.
    let ttl_token = bridge.prepare_approval_request(&req).approve();
    clock.set(100_000);
    assert!(matches!(
        bridge.request_secret_and_autofill(&req, Some(&ttl_token), &mut sink),
        Err(SecretsBridgeError::ApprovalTtlExceeded)
    ));

    // Valid token succeeds once and cannot be replayed before expiry.
    clock.set(140_000);
    let receipt: AutofillReceipt = bridge
        .request_secret_and_autofill(&req, Some(&ttl_token), &mut sink)
        .unwrap();
    assert_eq!(receipt.pane_id, PaneId(5));
    assert_eq!(receipt.bytes_written, "ephemeral-pass".len());
    assert_eq!(sink.writes.len(), 1);
    assert_eq!(sink.writes[0], (PaneId(5), b"ephemeral-pass".to_vec()));

    clock.set(145_000);
    assert!(matches!(
        bridge.request_secret_and_autofill(&req, Some(&ttl_token), &mut sink),
        Err(SecretsBridgeError::ApprovalAlreadyUsed)
    ));
    assert_eq!(sink.writes.len(), 1);
}

#[test]
fn focus_steal_or_mid_flight_expiry_burns_nonce_and_blocks_write() {
    struct ClockAdvancingTransport {
        inner: MockTransport,
        clock: FixedClock,
        advance_on_secret_ms: u64,
    }
    impl SecretsTransport for ClockAdvancingTransport {
        fn call(
            &self,
            id: u64,
            method: &str,
            params: Value,
        ) -> Result<Zeroizing<Vec<u8>>, SecretsBridgeError> {
            let res = self.inner.call(id, method, params)?;
            if method == "org.ouro.SecretsBridge1.RequestSecret" && self.advance_on_secret_ms > 0 {
                self.clock.advance(self.advance_on_secret_ms);
            }
            Ok(res)
        }
    }

    // 1. Mid-flight expiry before PTY write must fail AND burn the nonce.
    let clock = FixedClock::new(100_000);
    let transport = ClockAdvancingTransport {
        inner: MockTransport::full("race-secret"),
        clock: clock.clone(),
        advance_on_secret_ms: 40_000,
    };
    let mut bridge = SecretsBridge::new(enabled_config(), transport, clock.clone());
    let req = sample_request("nonce-mid-expiry", 1);
    let approval = bridge.prepare_approval_request(&req).approve();
    let mut sink = RecordingPtySink::with_focus(PaneId(1));

    assert!(matches!(
        bridge.request_secret_and_autofill(&req, Some(&approval), &mut sink),
        Err(SecretsBridgeError::ApprovalExpired)
    ));
    assert!(sink.writes.is_empty());

    // 2. Focus-steal race before PTY write must fail AND burn the nonce so
    //    subsequent replay when focus returns is rejected.
    struct FlakyFocusSink {
        checks: std::cell::Cell<usize>,
        writes: Vec<(PaneId, Vec<u8>)>,
    }
    impl PtySink for FlakyFocusSink {
        fn focused_pane(&self) -> Option<PaneId> {
            let n = self.checks.get();
            self.checks.set(n + 1);
            if n == 0 {
                Some(PaneId(1))
            } else {
                Some(PaneId(2))
            }
        }
        fn write_secret(
            &mut self,
            pane_id: PaneId,
            bytes: &[u8],
        ) -> Result<(), SecretsBridgeError> {
            self.writes.push((pane_id, bytes.to_vec()));
            Ok(())
        }
    }

    let mut bridge2 = SecretsBridge::new(
        enabled_config(),
        MockTransport::full("race-secret"),
        FixedClock::new(200_000),
    );
    let req2 = sample_request("nonce-focus-burn", 1);
    let approval2 = bridge2.prepare_approval_request(&req2).approve();
    let mut flaky = FlakyFocusSink {
        checks: std::cell::Cell::new(0),
        writes: Vec::new(),
    };
    assert!(matches!(
        bridge2.request_secret_and_autofill(&req2, Some(&approval2), &mut flaky),
        Err(SecretsBridgeError::ApprovalPaneMismatch {
            expected: PaneId(1),
            actual: Some(PaneId(2)),
        })
    ));
    assert!(flaky.writes.is_empty());

    let mut ok_sink = RecordingPtySink::with_focus(PaneId(1));
    assert!(matches!(
        bridge2.request_secret_and_autofill(&req2, Some(&approval2), &mut ok_sink),
        Err(SecretsBridgeError::ApprovalAlreadyUsed)
    ));
    assert!(ok_sink.writes.is_empty());
}

#[test]
fn nonce_cache_prunes_expired_and_fails_closed_at_unexpired_capacity() {
    let clock = FixedClock::new(10_000);
    let verifier = ApprovalVerifier::with_capacity(2);
    let mut bridge = SecretsBridge::with_verifier(
        enabled_config(),
        MockTransport::full("pw"),
        clock.clone(),
        verifier,
    );
    let mut sink = RecordingPtySink::with_focus(PaneId(1));

    let req1 = sample_request("nonce-cap-1", 1);
    let tok1 = bridge.prepare_approval_request(&req1).approve();
    assert!(
        bridge
            .request_secret_and_autofill(&req1, Some(&tok1), &mut sink)
            .is_ok()
    );

    let req2 = sample_request("nonce-cap-2", 1);
    let tok2 = bridge.prepare_approval_request(&req2).approve();
    assert!(
        bridge
            .request_secret_and_autofill(&req2, Some(&tok2), &mut sink)
            .is_ok()
    );

    // 3rd unexpired nonce must fail closed (never FIFO-evicting nonce-cap-1).
    let req3 = sample_request("nonce-cap-3", 1);
    let tok3 = bridge.prepare_approval_request(&req3).approve();
    assert!(matches!(
        bridge.request_secret_and_autofill(&req3, Some(&tok3), &mut sink),
        Err(SecretsBridgeError::NonceCacheFull)
    ));
    // And nonce-cap-1 is STILL tracked as already used.
    assert!(matches!(
        bridge.request_secret_and_autofill(&req1, Some(&tok1), &mut sink),
        Err(SecretsBridgeError::ApprovalAlreadyUsed)
    ));

    // Advance past expiry (TTL = 30_000ms): expired nonces are pruned and new
    // requests succeed again.
    clock.set(50_000);
    let req4 = sample_request("nonce-cap-4", 1);
    let tok4 = bridge.prepare_approval_request(&req4).approve();
    assert!(
        bridge
            .request_secret_and_autofill(&req4, Some(&tok4), &mut sink)
            .is_ok()
    );
}

#[test]
fn redacted_debug_display_and_tracing_never_leak_secret_bytes() {
    const CANARY: &str = "s3cr3t-canary-9f8e7d6c-do-not-log";

    let secret_bytes = SecretBytes::from_vec(CANARY.as_bytes().to_vec());
    let secret_text = SecretText::from_string(Zeroizing::new(CANARY.to_string()));
    assert!(!format!("{secret_bytes:?}").contains(CANARY));
    assert!(!format!("{secret_bytes}").contains(CANARY));
    assert!(!format!("{secret_text:?}").contains(CANARY));
    assert!(!format!("{secret_text}").contains(CANARY));

    let logs = Arc::new(Mutex::new(Vec::new()));
    let subscriber = CapturingSubscriber {
        logs: Arc::clone(&logs),
    };

    tracing::subscriber::with_default(subscriber, || {
        let mut bridge = SecretsBridge::new(
            enabled_config(),
            MockTransport::full(CANARY),
            FixedClock::new(1_000),
        );
        let _ = bridge.discover();
        let _ = bridge.ssh_agent_status();
        let req = sample_request("nonce-trace", 11);
        let gate = StaticConsentGate {
            decision: ConsentDecision::Approved,
        };
        let mut sink = RecordingPtySink::with_focus(PaneId(11));
        let receipt = bridge
            .request_confirmed_secret_and_autofill(&req, &gate, &mut sink)
            .unwrap();
        assert!(!format!("{receipt:?}").contains(CANARY));
        assert_eq!(sink.writes[0].1, CANARY.as_bytes());

        // Trigger a guard refusal and confirm a warning is logged without leaking.
        let _ = bridge.request_secret_and_autofill(&req, None, &mut sink);
    });

    let captured = logs.lock().unwrap();
    assert!(
        !captured.is_empty(),
        "expected tracing events to be emitted"
    );
    assert!(
        captured
            .iter()
            .any(|line| line.contains("missing approval token")),
        "expected guard refusal warning in tracing logs"
    );
    for line in captured.iter() {
        assert!(
            !line.contains(CANARY),
            "secret canary leaked into tracing log: {line}"
        );
    }
}

#[test]
fn system_clock_is_monotonic() {
    let clock = SystemClock::new();
    let t1 = clock.now_monotonic_millis();
    std::thread::sleep(Duration::from_millis(5));
    let t2 = clock.now_monotonic_millis();
    assert!(t2 >= t1);
}

#[test]
fn approval_request_sanitizes_prompt_label_and_item_hint() {
    let bridge = SecretsBridge::new(
        enabled_config(),
        MockTransport::full("pw"),
        FixedClock::new(1000),
    );
    let req = SecretPromptRequest {
        nonce: RequestNonce::new("nonce-san").unwrap(),
        pane_id: PaneId(1),
        prompt_label: format!("DB\x1b[31m\u{202E}{}", "x".repeat(200)),
        item_hint: Some("hint\x00\u{2066}ok".to_string()),
    };
    let approval_req = bridge.prepare_approval_request(&req);
    assert!(!approval_req.prompt_label().contains('\x1b'));
    assert!(!approval_req.prompt_label().contains('\u{202E}'));
    assert!(approval_req.prompt_label().chars().count() <= 128);
    assert_eq!(approval_req.item_hint(), Some("hintok"));
}

#[test]
fn autofill_sends_only_sanitized_token_metadata_to_provider() {
    struct CapturingTransport {
        inner: MockTransport,
        captured_params: Arc<Mutex<Option<Value>>>,
    }
    impl SecretsTransport for CapturingTransport {
        fn call(
            &self,
            id: u64,
            method: &str,
            params: Value,
        ) -> Result<Zeroizing<Vec<u8>>, SecretsBridgeError> {
            if method == "org.ouro.SecretsBridge1.RequestSecret" {
                *self.captured_params.lock().unwrap() = Some(params.clone());
            }
            self.inner.call(id, method, params)
        }
    }

    let captured = Arc::new(Mutex::new(None));
    let transport = CapturingTransport {
        inner: MockTransport::full("pw-ok"),
        captured_params: Arc::clone(&captured),
    };
    let mut bridge = SecretsBridge::new(enabled_config(), transport, FixedClock::new(10_000));
    let req = SecretPromptRequest {
        nonce: RequestNonce::new("nonce-wire-san").unwrap(),
        pane_id: PaneId(3),
        prompt_label: format!("DB\x1b[31m\u{202E}{}", "x".repeat(200)),
        item_hint: Some("hint\x00\u{2066}ok".to_string()),
    };
    let approval = bridge.prepare_approval_request(&req).approve();
    let mut sink = RecordingPtySink::with_focus(PaneId(3));

    bridge
        .request_secret_and_autofill(&req, Some(&approval), &mut sink)
        .unwrap();

    let params = captured.lock().unwrap().clone().unwrap();
    assert_eq!(
        params["prompt_label"].as_str(),
        Some(approval.prompt_label())
    );
    assert_eq!(params["item_hint"].as_str(), approval.item_hint());
    assert!(!params["prompt_label"].as_str().unwrap().contains('\x1b'));
    assert!(params["prompt_label"].as_str().unwrap().chars().count() <= 128);
    assert_eq!(params["item_hint"].as_str(), Some("hintok"));
}

#[test]
fn autofill_rejects_post_approval_raw_metadata_mutation_beyond_128_or_controls() {
    let mut bridge = SecretsBridge::new(
        enabled_config(),
        MockTransport::full("pw-ok"),
        FixedClock::new(10_000),
    );
    let base_req = SecretPromptRequest {
        nonce: RequestNonce::new("nonce-raw-bind").unwrap(),
        pane_id: PaneId(2),
        prompt_label: "a".repeat(128),
        item_hint: Some("prod-db".to_string()),
    };
    let approval = bridge.prepare_approval_request(&base_req).approve();
    let mut sink = RecordingPtySink::with_focus(PaneId(2));

    // Mutating characters past the 128-char sanitization cap must fail.
    let mut extended_label = base_req.clone();
    extended_label.prompt_label.push_str("-injected-tail");
    assert!(matches!(
        bridge.request_secret_and_autofill(&extended_label, Some(&approval), &mut sink),
        Err(SecretsBridgeError::ApprovalScopeMismatch)
    ));

    // Inserting stripped control/Bidi chars into prompt_label must fail.
    let mut bidi_label = base_req.clone();
    bidi_label.prompt_label.insert(0, '\u{202E}');
    assert!(matches!(
        bridge.request_secret_and_autofill(&bidi_label, Some(&approval), &mut sink),
        Err(SecretsBridgeError::ApprovalScopeMismatch)
    ));

    // Inserting stripped control/Bidi chars into item_hint must fail.
    let mut ctrl_hint = base_req.clone();
    ctrl_hint.item_hint = Some("prod\x1b-db".to_string());
    assert!(matches!(
        bridge.request_secret_and_autofill(&ctrl_hint, Some(&approval), &mut sink),
        Err(SecretsBridgeError::ApprovalScopeMismatch)
    ));
    assert!(sink.writes.is_empty());
}

#[test]
fn pre_ipc_unfocused_abort_burns_valid_approval_token() {
    let mut bridge = SecretsBridge::new(
        enabled_config(),
        MockTransport::full("secret-once"),
        FixedClock::new(10_000),
    );
    let req = sample_request("nonce-pre-ipc-focus", 1);
    let approval = bridge.prepare_approval_request(&req).approve();

    let mut unfocused_sink = RecordingPtySink::with_focus(PaneId(2));
    assert!(matches!(
        bridge.request_secret_and_autofill(&req, Some(&approval), &mut unfocused_sink),
        Err(SecretsBridgeError::ApprovalPaneMismatch {
            expected: PaneId(1),
            actual: Some(PaneId(2)),
        })
    ));
    assert!(unfocused_sink.writes.is_empty());

    // Regaining focus must NOT allow replaying the burned token.
    let mut focused_sink = RecordingPtySink::with_focus(PaneId(1));
    assert!(matches!(
        bridge.request_secret_and_autofill(&req, Some(&approval), &mut focused_sink),
        Err(SecretsBridgeError::ApprovalAlreadyUsed)
    ));
    assert!(focused_sink.writes.is_empty());
}

#[test]
fn approval_token_from_different_bridge_instance_is_rejected() {
    let clock = FixedClock::new(10_000);
    let bridge_a = SecretsBridge::new(enabled_config(), MockTransport::full("pw-a"), clock.clone());
    let mut bridge_b = SecretsBridge::new(enabled_config(), MockTransport::full("pw-b"), clock);
    let req = sample_request("nonce-cross-bridge", 1);
    let token_from_a = bridge_a.prepare_approval_request(&req).approve();
    let mut sink = RecordingPtySink::with_focus(PaneId(1));

    assert!(matches!(
        bridge_b.request_secret_and_autofill(&req, Some(&token_from_a), &mut sink),
        Err(SecretsBridgeError::ApprovalScopeMismatch)
    ));
    assert!(sink.writes.is_empty());
}

#[test]
fn config_validation_rejects_relative_and_parent_dir_socket_paths() {
    let mut cfg = enabled_config();
    cfg.socket_path = Some(std::path::PathBuf::from("relative/bridge.sock"));
    assert!(matches!(
        cfg.validate(),
        Err(SecretsBridgeError::InvalidConfig { .. })
    ));

    cfg.socket_path = Some(std::path::PathBuf::from("/tmp/dir/../bridge.sock"));
    assert!(matches!(
        cfg.validate(),
        Err(SecretsBridgeError::InvalidConfig { .. })
    ));

    cfg.socket_path = Some(std::path::PathBuf::from("/run/user/1000/bridge.sock"));
    assert!(cfg.validate().is_ok());
}
