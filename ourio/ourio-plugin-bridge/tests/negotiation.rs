//! Integration tests for `ourio.ui.v1` protocol negotiation, legacy Zellij WASM
//! pass-through, pre-JSON bounds, and error sanitization.

use ourio_plugin_bridge::{
    BridgeDecision, BridgeEnvelope, BridgeError, HostPermissionTable, MAX_ENVELOPE_BYTES,
    NegotiationOutcome, PROTOCOL_V1, PermissionSet, PipeFrame, PluginBridgeGate,
    ProtocolVersion, UiRequest, negotiate_pipe,
};

fn make_frame(pipe_name: &str, envelope: &BridgeEnvelope) -> PipeFrame {
    PipeFrame {
        pipe_name: pipe_name.to_owned(),
        payload: serde_json::to_vec(envelope).expect("envelope serializes"),
    }
}

#[test]
fn negotiates_v1_and_passes_through_legacy_pipes() {
    assert_eq!(
        negotiate_pipe(PROTOCOL_V1),
        NegotiationOutcome::Supported(ProtocolVersion::V1)
    );
    assert_eq!(
        negotiate_pipe("zellij:strider"),
        NegotiationOutcome::PassThroughLegacy
    );
    assert_eq!(
        negotiate_pipe("custom-wasm-plugin"),
        NegotiationOutcome::PassThroughLegacy
    );
    assert_eq!(negotiate_pipe(""), NegotiationOutcome::PassThroughLegacy);
}

#[test]
fn reserves_case_insensitive_ourio_ui_prefixes_as_unsupported() {
    for reserved in [
        "ourio.ui",
        "ourio.ui.",
        "OURIO.UI.V1",
        "Ourio.Ui.v1",
        "Ourio.Ui.v2",
        "ourio.ui_v1",
        "ourio.ui2",
    ] {
        assert!(
            matches!(negotiate_pipe(reserved), NegotiationOutcome::Unsupported(_)),
            "expected {reserved:?} to be reserved as Unsupported"
        );
    }
}

#[test]
fn rejects_unknown_ourio_ui_protocol_versions() {
    let gate = PluginBridgeGate::new();
    let granted = PermissionSet::all();

    for bad_version in [
        "ourio.ui.v2",
        "ourio.ui.v0",
        "ourio.ui.",
        "ourio.ui.v1.1",
        "ourio.ui.malformed",
    ] {
        let frame = PipeFrame {
            pipe_name: bad_version.to_owned(),
            payload: br#"{"protocol":"ourio.ui.v2"}"#.to_vec(),
        };
        let err = gate
            .evaluate("plugin.demo", &frame, granted)
            .expect_err("unknown version must fail closed");
        assert!(
            matches!(
                err,
                BridgeError::UnsupportedProtocolVersion { ref version } if version == bad_version
            ),
            "expected UnsupportedProtocolVersion for {bad_version}, got {err:?}"
        );
    }
}

#[test]
fn rejects_envelope_protocol_mismatch_on_v1_pipe() {
    let gate = PluginBridgeGate::new();
    let frame = PipeFrame {
        pipe_name: PROTOCOL_V1.to_owned(),
        payload: br#"{
            "protocol": "ourio.ui.v2",
            "plugin_id": "plugin.demo",
            "request_id": "req-1",
            "payload": {
                "kind": "set_status_widget",
                "widget_id": "w1",
                "text": "ok",
                "tooltip": null
            }
        }"#
        .to_vec(),
    };
    let err = gate
        .evaluate("plugin.demo", &frame, PermissionSet::all())
        .expect_err("protocol mismatch must fail closed");
    assert!(matches!(
        err,
        BridgeError::UnsupportedProtocolVersion { ref version } if version == "ourio.ui.v2"
    ));
}

#[test]
fn unmodified_legacy_wasm_plugins_pass_through_untouched() {
    let gate = PluginBridgeGate::new();
    // Even with zero permissions and arbitrary non-JSON binary bytes, legacy pipes pass through.
    let legacy_frame = PipeFrame {
        pipe_name: "zellij:status-bar".to_owned(),
        payload: vec![0xFF, 0x00, 0x42, b'x'],
    };
    let decision = gate
        .evaluate("legacy.wasm.plugin", &legacy_frame, PermissionSet::empty())
        .expect("legacy pipe traffic must pass through without error");
    assert_eq!(decision, BridgeDecision::PassThroughLegacy);

    // Even oversized legacy payloads are not touched by the ourio.ui.v1 gate.
    let big_legacy = PipeFrame {
        pipe_name: "thirdparty.sync".to_owned(),
        payload: vec![b'a'; MAX_ENVELOPE_BYTES + 4096],
    };
    let decision = gate
        .evaluate("legacy.wasm.plugin", &big_legacy, PermissionSet::empty())
        .expect("oversized legacy pipe must pass through");
    assert_eq!(decision, BridgeDecision::PassThroughLegacy);
}

#[test]
fn rejects_oversized_ourio_payload_before_json_parsing() {
    let gate = PluginBridgeGate::new();
    // Invalid UTF-8 + non-JSON bytes exceeding MAX_ENVELOPE_BYTES must still fail with PayloadTooLarge.
    let frame = PipeFrame {
        pipe_name: PROTOCOL_V1.to_owned(),
        payload: vec![0xFF; MAX_ENVELOPE_BYTES + 1],
    };
    let err = gate
        .evaluate("plugin.demo", &frame, PermissionSet::all())
        .expect_err("oversized payload must fail closed");
    assert_eq!(
        err,
        BridgeError::PayloadTooLarge {
            size: MAX_ENVELOPE_BYTES + 1,
            limit: MAX_ENVELOPE_BYTES,
        }
    );
}

#[test]
fn validates_sender_plugin_id_and_pipe_name_len_before_json_deserialization() {
    let gate = PluginBridgeGate::new();

    // Invalid sender_plugin_id with invalid JSON must fail with InvalidIdentifier, not MalformedEnvelope.
    let bad_json_frame = PipeFrame {
        pipe_name: PROTOCOL_V1.to_owned(),
        payload: b"not valid json {{{".to_vec(),
    };
    let err = gate
        .evaluate("../evil", &bad_json_frame, PermissionSet::all())
        .expect_err("invalid sender_plugin_id must fail before JSON parsing");
    assert_eq!(
        err,
        BridgeError::InvalidIdentifier {
            field: "sender_plugin_id"
        }
    );

    // Oversized ourio.ui* pipe_name with invalid JSON must fail before JSON parsing.
    let huge_pipe = PipeFrame {
        pipe_name: format!("ourio.ui.{}", "x".repeat(4096)),
        payload: b"not valid json {{{".to_vec(),
    };
    let err = gate
        .evaluate("plugin.demo", &huge_pipe, PermissionSet::all())
        .expect_err("oversized ourio.ui pipe_name must fail closed");
    assert!(!matches!(err, BridgeError::MalformedEnvelope { .. }));
}

#[test]
fn rejects_unknown_fields_and_self_asserted_permissions() {
    let gate = PluginBridgeGate::new();
    let hostile_json = br#"{
        "protocol": "ourio.ui.v1",
        "plugin_id": "plugin.untrusted",
        "request_id": "req-escalation",
        "granted_permissions": ["FullHdAccess", "WriteToClipboard"],
        "payload": {
            "kind": "write_clipboard",
            "text": "pwned"
        }
    }"#;
    let frame = PipeFrame {
        pipe_name: PROTOCOL_V1.to_owned(),
        payload: hostile_json.to_vec(),
    };
    let err = gate
        .evaluate("plugin.untrusted", &frame, PermissionSet::empty())
        .expect_err("unknown fields / self-asserted permissions must be rejected");
    assert!(matches!(err, BridgeError::MalformedEnvelope { .. }));

    // Also reject unknown fields nested inside payload.
    let hostile_payload = br#"{
        "protocol": "ourio.ui.v1",
        "plugin_id": "plugin.untrusted",
        "request_id": "req-nested",
        "payload": {
            "kind": "set_status_widget",
            "widget_id": "w1",
            "text": "hi",
            "tooltip": null,
            "permissions": ["Reconfigure"]
        }
    }"#;
    let frame2 = PipeFrame {
        pipe_name: PROTOCOL_V1.to_owned(),
        payload: hostile_payload.to_vec(),
    };
    let err2 = gate
        .evaluate("plugin.untrusted", &frame2, PermissionSet::all())
        .expect_err("unknown nested payload fields must be rejected");
    assert!(matches!(err2, BridgeError::MalformedEnvelope { .. }));
}

#[test]
fn rejects_spoofed_plugin_id_in_envelope() {
    let gate = PluginBridgeGate::new();
    let envelope = BridgeEnvelope {
        protocol: PROTOCOL_V1.to_owned(),
        plugin_id: "plugin.privileged".to_owned(),
        request_id: "req-spoof".to_owned(),
        payload: UiRequest::SetStatusWidget {
            widget_id: "status-1".to_owned(),
            text: "ok".to_owned(),
            tooltip: None,
        },
    };
    let frame = make_frame(PROTOCOL_V1, &envelope);
    let err = gate
        .evaluate("plugin.attacker", &frame, PermissionSet::all())
        .expect_err("spoofed plugin_id must fail closed");
    assert_eq!(
        err,
        BridgeError::PluginIdMismatch {
            expected: "plugin.attacker".to_owned(),
            claimed: "plugin.privileged".to_owned(),
        }
    );
}

#[test]
fn bridge_errors_and_negotiation_strip_controls_secrets_and_bound_length() {
    let gate = PluginBridgeGate::new();
    let has_forbidden_ctrl = |s: &str| {
        s.chars().any(|ch| {
            matches!(
                ch as u32,
                0x0000..=0x001F
                    | 0x007F..=0x009F
                    | 0x061C
                    | 0x200E
                    | 0x200F
                    | 0x2028
                    | 0x2029
                    | 0x202A..=0x202E
                    | 0x2066..=0x2069
            )
        })
    };

    // 1. Unsupported pipe_name with controls and length > 64.
    let hostile_pipe = format!(
        "ourio.ui.v99\u{001B}[31m\u{0007}\u{202E}{}",
        "Z".repeat(120)
    );
    let NegotiationOutcome::Unsupported(sanitized_pipe) = negotiate_pipe(&hostile_pipe)
    else {
        panic!("expected Unsupported");
    };
    assert!(sanitized_pipe.chars().count() <= 64);
    assert!(!has_forbidden_ctrl(&sanitized_pipe));

    let err = gate
        .evaluate(
            "plugin.demo",
            &PipeFrame {
                pipe_name: hostile_pipe,
                payload: b"{}".to_vec(),
            },
            PermissionSet::all(),
        )
        .expect_err("unsupported pipe must fail");
    let rendered = err.to_string();
    assert!(!has_forbidden_ctrl(&rendered));

    // 2. Envelope protocol mismatch with controls and length > 64.
    let hostile_proto = format!("ourio.ui.v2\u{001B}\u{0007}\u{202E}{}", "P".repeat(120));
    let proto_env = BridgeEnvelope {
        protocol: hostile_proto,
        plugin_id: "plugin.demo".to_owned(),
        request_id: "req-1".to_owned(),
        payload: UiRequest::SetStatusWidget {
            widget_id: "w1".to_owned(),
            text: "ok".to_owned(),
            tooltip: None,
        },
    };
    let err = gate
        .evaluate(
            "plugin.demo",
            &make_frame(PROTOCOL_V1, &proto_env),
            PermissionSet::all(),
        )
        .expect_err("protocol mismatch must fail");
    let BridgeError::UnsupportedProtocolVersion { ref version } = err else {
        panic!("expected UnsupportedProtocolVersion, got {err:?}");
    };
    assert!(version.chars().count() <= 64);
    assert!(!has_forbidden_ctrl(version));
    assert!(!has_forbidden_ctrl(&err.to_string()));

    // 3. Spoofed plugin_id with controls and length > 64.
    let hostile_claimed = format!("evil\u{001B}\u{0007}\u{202E}{}", "C".repeat(120));
    let spoof_env = BridgeEnvelope {
        protocol: PROTOCOL_V1.to_owned(),
        plugin_id: hostile_claimed,
        request_id: "req-1".to_owned(),
        payload: UiRequest::SetStatusWidget {
            widget_id: "w1".to_owned(),
            text: "ok".to_owned(),
            tooltip: None,
        },
    };
    let err = gate
        .evaluate(
            "plugin.demo",
            &make_frame(PROTOCOL_V1, &spoof_env),
            PermissionSet::all(),
        )
        .expect_err("spoofed plugin_id must fail");
    let BridgeError::PluginIdMismatch { ref claimed, .. } = err else {
        panic!("expected PluginIdMismatch, got {err:?}");
    };
    assert!(claimed.chars().count() <= 64);
    assert!(!has_forbidden_ctrl(claimed));
    assert!(!has_forbidden_ctrl(&err.to_string()));

    // 4. UnknownPlugin with controls and length > 64.
    let empty_table = HostPermissionTable::new();
    let hostile_unknown = format!("unk\u{001B}\u{0007}\u{202E}{}", "U".repeat(120));
    let err = gate
        .evaluate_with_table(
            &hostile_unknown,
            &make_frame(PROTOCOL_V1, &spoof_env),
            &empty_table,
        )
        .expect_err("unknown plugin must fail");
    let BridgeError::UnknownPlugin { ref plugin_id } = err else {
        panic!("expected UnknownPlugin, got {err:?}");
    };
    assert!(plugin_id.chars().count() <= 64);
    assert!(!has_forbidden_ctrl(plugin_id));
    assert!(!has_forbidden_ctrl(&err.to_string()));

    // 5. Malformed JSON with secret + controls in unknown field name.
    let hostile_json = br#"{
        "protocol": "ourio.ui.v1",
        "plugin_id": "plugin.demo",
        "request_id": "req-1",
        "secret_field_\u001b\u0007\u202eTOP_SECRET_LEAK": 1,
        "payload": {"kind": "set_status_widget", "widget_id": "w1", "text": "ok", "tooltip": null}
    }"#;
    let err = gate
        .evaluate(
            "plugin.demo",
            &PipeFrame {
                pipe_name: PROTOCOL_V1.to_owned(),
                payload: hostile_json.to_vec(),
            },
            PermissionSet::all(),
        )
        .expect_err("unknown field must fail");
    let rendered = err.to_string();
    assert!(
        rendered.contains("line") && rendered.contains("column"),
        "expected structural location in MalformedEnvelope, got {rendered:?}"
    );
    assert!(
        !rendered.contains("TOP_SECRET_LEAK"),
        "secret leaked: {rendered:?}"
    );
    assert!(
        !rendered.contains("secret_field"),
        "raw field leaked: {rendered:?}"
    );
    assert!(
        !has_forbidden_ctrl(&rendered),
        "control leaked: {rendered:?}"
    );
}
