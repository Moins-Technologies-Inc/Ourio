//! Integration tests for UI string sanitization, Unicode/Zalgo filtering,
//! identifier & URL validation, payload content guards, and zero-secret audit logging.

use std::sync::{Arc, Mutex, Once};

use ourio_plugin_bridge::{
    BridgeDecision, BridgeEnvelope, BridgeError, DialogAction, FilePickerScope,
    HostPermissionTable, MAX_ENVELOPE_BYTES, MAX_LABEL_LEN, MAX_URL_LEN, MenuItem,
    NotificationUrgency, PROTOCOL_V1, PermissionSet, PermissionType, PipeFrame,
    PluginBridgeGate, ThemeToken, UiRequest, WebMethod, is_valid_identifier,
    sanitize_multiline, sanitize_single_line,
};
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::subscriber::Interest;
use tracing::{Event, Metadata, Subscriber};

fn make_frame(pipe_name: &str, envelope: &BridgeEnvelope) -> PipeFrame {
    PipeFrame {
        pipe_name: pipe_name.to_owned(),
        payload: serde_json::to_vec(envelope).expect("envelope serializes"),
    }
}

fn eval_request(request: UiRequest) -> Result<BridgeDecision, BridgeError> {
    let gate = PluginBridgeGate::new();
    let env = BridgeEnvelope {
        protocol: PROTOCOL_V1.to_owned(),
        plugin_id: "plugin.demo".to_owned(),
        request_id: "req-1".to_owned(),
        payload: request,
    };
    let frame = make_frame(PROTOCOL_V1, &env);
    gate.evaluate("plugin.demo", &frame, PermissionSet::all())
}

#[test]
fn sanitizes_c0_c1_bidi_controls_and_caps_ui_string_lengths() {
    let gate = PluginBridgeGate::new();
    let granted = PermissionSet::from_iter([PermissionType::ReadApplicationState]);

    let long_label = format!(
        "Menu\u{0007}\u{001B}[31m\u{009B}2J\u{202E}gnp.exe\u{2066}{}",
        "A".repeat(400)
    );
    let envelope = BridgeEnvelope {
        protocol: PROTOCOL_V1.to_owned(),
        plugin_id: "plugin.ui".to_owned(),
        request_id: "req-sanitize".to_owned(),
        payload: UiRequest::ShowMenu {
            menu_id: "main-menu".to_owned(),
            title: long_label,
            items: vec![MenuItem {
                item_id: "item-1".to_owned(),
                label: "Open\u{0000}\u{007F}\u{0085}\u{202E}File".to_owned(),
                shortcut: Some("Ctrl+\u{001B}O".to_owned()),
            }],
        },
    };
    let frame = make_frame(PROTOCOL_V1, &envelope);
    let decision = gate
        .evaluate("plugin.ui", &frame, granted)
        .expect("authorized menu request should succeed with sanitized strings");

    let BridgeDecision::Dispatch(auth) = decision else {
        panic!("expected Dispatch");
    };
    let UiRequest::ShowMenu { title, items, .. } = auth.request else {
        panic!("expected ShowMenu");
    };
    assert!(title.chars().count() <= MAX_LABEL_LEN);
    assert!(!title.contains('\u{0007}'));
    assert!(!title.contains('\u{001B}'));
    assert!(!title.contains('\u{009B}'));
    assert!(!title.contains('\u{202E}'));
    assert!(!title.contains('\u{2066}'));
    assert_eq!(items[0].label, "OpenFile");
    assert_eq!(items[0].shortcut.as_deref(), Some("Ctrl+O"));
}

#[test]
fn sanitize_strips_line_paragraph_separators_cf_format_and_caps_combining_marks() {
    assert_eq!(sanitize_single_line("a\u{2028}b\u{2029}c", 64), "abc");
    assert_eq!(sanitize_multiline("a\nb", 64), "a\nb");
    assert_eq!(sanitize_multiline("a\u{2028}b\u{2029}c", 64), "abc");

    // Invisible Unicode Cf format characters must be stripped.
    let invisible_cf = concat!(
        "A",
        "\u{E0001}\u{E007F}",
        "\u{206A}\u{206F}",
        "\u{FFF9}\u{FFFB}",
        "\u{200B}",
        "\u{2060}\u{2064}",
        "\u{FEFF}",
        "\u{00AD}",
        "\u{0600}\u{0605}",
        "\u{06DD}",
        "\u{070F}",
        "\u{0890}\u{0891}",
        "\u{08E2}",
        "B"
    );
    assert_eq!(sanitize_single_line(invisible_cf, 64), "AB");
    assert_eq!(sanitize_multiline(invisible_cf, 64), "AB");

    // Zalgo combining marks must be capped at <= 4 consecutive marks per base scalar.
    let zalgo = format!("e{}x{}", "\u{0301}".repeat(20), "\u{0308}".repeat(10));
    let expected = format!("e{}x{}", "\u{0301}".repeat(4), "\u{0308}".repeat(4));
    assert_eq!(sanitize_single_line(&zalgo, 64), expected);
    assert_eq!(sanitize_multiline(&zalgo, 64), expected);
}

#[derive(Debug, Clone, Default)]
struct CapturedEvent {
    fields: Vec<(String, String)>,
}

#[derive(Default)]
struct FieldCollector {
    fields: Vec<(String, String)>,
}

impl Visit for FieldCollector {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.fields
            .push((field.name().to_owned(), format!("{value:?}")));
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        self.fields
            .push((field.name().to_owned(), value.to_owned()));
    }
}

#[derive(Clone, Default)]
struct AuditCaptureSubscriber {
    events: Arc<Mutex<Vec<CapturedEvent>>>,
}

impl Subscriber for AuditCaptureSubscriber {
    fn enabled(&self, _metadata: &Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, _span: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }

    fn record(&self, _span: &Id, _values: &Record<'_>) {}

    fn record_follows_from(&self, _span: &Id, _follows: &Id) {}

    fn event(&self, event: &Event<'_>) {
        let mut collector = FieldCollector::default();
        event.record(&mut collector);
        self.events.lock().unwrap().push(CapturedEvent {
            fields: collector.fields,
        });
    }

    fn enter(&self, _span: &Id) {}
    fn exit(&self, _span: &Id) {}
}

struct AlwaysInterestNoop;

impl Subscriber for AlwaysInterestNoop {
    fn register_callsite(&self, _metadata: &'static Metadata<'static>) -> Interest {
        Interest::sometimes()
    }

    fn enabled(&self, _metadata: &Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, _span: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }

    fn record(&self, _span: &Id, _values: &Record<'_>) {}
    fn record_follows_from(&self, _span: &Id, _follows: &Id) {}
    fn event(&self, _event: &Event<'_>) {}
    fn enter(&self, _span: &Id) {}
    fn exit(&self, _span: &Id) {}
}

fn ensure_tracing_interest() {
    static INIT: Once = Once::new();
    INIT.call_once(|| {
        let _ = tracing::subscriber::set_global_default(AlwaysInterestNoop);
    });
    tracing::callsite::rebuild_interest_cache();
}

#[test]
fn audit_logs_record_only_metadata_and_never_secrets_or_payload_content() {
    ensure_tracing_interest();
    let subscriber = AuditCaptureSubscriber::default();
    let captured = Arc::clone(&subscriber.events);

    let secret_clipboard = "SUPER_SECRET_CLIPBOARD_TOKEN_987654";
    let secret_notification = "PRIVATE_NOTIFICATION_BODY_XYZ";
    let secret_dialog_body = "CONFIDENTIAL_DIALOG_BODY_ABC";

    tracing::subscriber::with_default(subscriber, || {
        let gate = PluginBridgeGate::new();

        // 1. Allowed clipboard write
        let clip_env = BridgeEnvelope {
            protocol: PROTOCOL_V1.to_owned(),
            plugin_id: "plugin.clip".to_owned(),
            request_id: "req-clip".to_owned(),
            payload: UiRequest::WriteClipboard {
                text: secret_clipboard.to_owned(),
            },
        };
        let clip_frame = make_frame(PROTOCOL_V1, &clip_env);
        let _ = gate
            .evaluate(
                "plugin.clip",
                &clip_frame,
                PermissionSet::from_iter([PermissionType::WriteToClipboard]),
            )
            .expect("clipboard write allowed");

        // 2. Denied notification
        let notif_env = BridgeEnvelope {
            protocol: PROTOCOL_V1.to_owned(),
            plugin_id: "plugin.notif".to_owned(),
            request_id: "req-notif".to_owned(),
            payload: UiRequest::SendNotification {
                title: "Alert".to_owned(),
                body: secret_notification.to_owned(),
                urgency: NotificationUrgency::Normal,
            },
        };
        let notif_frame = make_frame(PROTOCOL_V1, &notif_env);
        let _ = gate
            .evaluate("plugin.notif", &notif_frame, PermissionSet::empty())
            .expect_err("notification denied without ReadApplicationState");

        // 3. Allowed elevated dialog
        let dialog_env = BridgeEnvelope {
            protocol: PROTOCOL_V1.to_owned(),
            plugin_id: "plugin.dialog".to_owned(),
            request_id: "req-dialog".to_owned(),
            payload: UiRequest::ShowDialog {
                dialog_id: "dlg-1".to_owned(),
                title: "Confirm".to_owned(),
                body: secret_dialog_body.to_owned(),
                actions: vec![DialogAction {
                    action_id: "ok".to_owned(),
                    label: "OK".to_owned(),
                }],
                elevated: true,
            },
        };
        let dialog_frame = make_frame(PROTOCOL_V1, &dialog_env);
        let _ = gate
            .evaluate(
                "plugin.dialog",
                &dialog_frame,
                PermissionSet::from_iter([PermissionType::ReadApplicationState]),
            )
            .expect("dialog allowed");

        // 4. Denied file picker
        let picker_env = BridgeEnvelope {
            protocol: PROTOCOL_V1.to_owned(),
            plugin_id: "plugin.picker".to_owned(),
            request_id: "req-picker".to_owned(),
            payload: UiRequest::OpenFilePicker {
                picker_id: "pick-1".to_owned(),
                title: "Pick Secret".to_owned(),
                scope: FilePickerScope::Workspace,
                multiple: false,
            },
        };
        let picker_frame = make_frame(PROTOCOL_V1, &picker_env);
        let _ = gate
            .evaluate("plugin.picker", &picker_frame, PermissionSet::empty())
            .expect_err("file picker denied");

        // 5. Hostile sender_plugin_id across early exits must never enter logs.
        let hostile_sender = "evil\u{001B}[31m\u{0007}\u{202E}SENDER_SECRET_LEAK";
        let legacy_frame = PipeFrame {
            pipe_name: "zellij:status-bar".to_owned(),
            payload: b"legacy".to_vec(),
        };
        let _ = gate
            .evaluate(hostile_sender, &legacy_frame, PermissionSet::empty())
            .expect("legacy pass-through");

        let empty_table = HostPermissionTable::new();
        let _ = gate
            .evaluate_with_table(hostile_sender, &clip_frame, &empty_table)
            .expect_err("unknown plugin denied");

        let unsupported_frame = PipeFrame {
            pipe_name: "ourio.ui.v99\u{001B}bad".to_owned(),
            payload: b"{}".to_vec(),
        };
        let _ = gate
            .evaluate(hostile_sender, &unsupported_frame, PermissionSet::all())
            .expect_err("unsupported version denied");

        let oversized_frame = PipeFrame {
            pipe_name: PROTOCOL_V1.to_owned(),
            payload: vec![b'x'; MAX_ENVELOPE_BYTES + 1],
        };
        let _ = gate
            .evaluate(hostile_sender, &oversized_frame, PermissionSet::all())
            .expect_err("oversized payload denied");

        let malformed_frame = PipeFrame {
            pipe_name: PROTOCOL_V1.to_owned(),
            payload: br#"{"bad_secret_field_\u001b": 1}"#.to_vec(),
        };
        let _ = gate
            .evaluate(hostile_sender, &malformed_frame, PermissionSet::all())
            .expect_err("malformed envelope denied");

        // 6. Payload validation failure must emit rejected_invalid_payload metadata event.
        let invalid_payload_env = BridgeEnvelope {
            protocol: PROTOCOL_V1.to_owned(),
            plugin_id: "plugin.web".to_owned(),
            request_id: "req-bad-url".to_owned(),
            payload: UiRequest::OpenWebRequest {
                url: format!("javascript:{secret_clipboard}"),
                method: WebMethod::Get,
            },
        };
        let invalid_payload_frame = make_frame(PROTOCOL_V1, &invalid_payload_env);
        let _ = gate
            .evaluate(
                "plugin.web",
                &invalid_payload_frame,
                PermissionSet::from_iter([PermissionType::WebAccess]),
            )
            .expect_err("invalid url must fail closed");
    });

    let events = captured.lock().unwrap();
    assert!(events.len() >= 10, "expected at least 10 audit events");

    let saw_rejected_invalid_payload = events.iter().any(|ev| {
        ev.fields
            .iter()
            .any(|(k, v)| k == "outcome" && v == "rejected_invalid_payload")
            && ev
                .fields
                .iter()
                .any(|(k, v)| k == "request_kind" && v == "open_web_request")
    });
    assert!(
        saw_rejected_invalid_payload,
        "expected rejected_invalid_payload audit event in {events:?}"
    );

    for ev in events.iter() {
        let has_plugin_id = ev.fields.iter().any(|(k, _)| k == "plugin_id");
        let has_request_kind = ev.fields.iter().any(|(k, _)| k == "request_kind");
        let has_outcome = ev.fields.iter().any(|(k, _)| k == "outcome");
        assert!(has_plugin_id, "missing plugin_id field in {ev:?}");
        assert!(has_request_kind, "missing request_kind field in {ev:?}");
        assert!(has_outcome, "missing outcome field in {ev:?}");

        for (_, val) in &ev.fields {
            assert!(
                !val.contains(secret_clipboard),
                "clipboard secret leaked to audit log!"
            );
            assert!(
                !val.contains(secret_notification),
                "notification body leaked to audit log!"
            );
            assert!(
                !val.contains(secret_dialog_body),
                "dialog body leaked to audit log!"
            );
            assert!(
                !val.contains("SENDER_SECRET_LEAK"),
                "hostile sender_plugin_id leaked to audit log: {val:?}"
            );
            assert!(
                !val.chars().any(|ch| matches!(
                    ch as u32,
                    0x0000..=0x001F
                        | 0x007F..=0x009F
                        | 0x061C
                        | 0x200E
                        | 0x200F
                        | 0x202A..=0x202E
                        | 0x2066..=0x2069
                )),
                "forbidden control character leaked to audit log: {val:?}"
            );
        }
    }
}

#[test]
fn rejects_path_traversal_and_invalid_identifiers_and_icons() {
    let gate = PluginBridgeGate::new();
    let granted = PermissionSet::from_iter([PermissionType::ReadApplicationState]);

    for good_id in ["plugin.demo", "req-1", "bg.primary", "TERM", "a"] {
        assert!(
            is_valid_identifier(good_id),
            "expected is_valid_identifier({good_id:?}) == true"
        );
    }

    for bad_id in [
        ".", "..", ".hidden", "a..b", "-leading", "", "trail.", "trail:", "trail-",
    ] {
        assert!(
            !is_valid_identifier(bad_id),
            "expected is_valid_identifier({bad_id:?}) == false"
        );
        let env = BridgeEnvelope {
            protocol: PROTOCOL_V1.to_owned(),
            plugin_id: "plugin.demo".to_owned(),
            request_id: bad_id.to_owned(),
            payload: UiRequest::SetStatusWidget {
                widget_id: "w1".to_owned(),
                text: "ok".to_owned(),
                tooltip: None,
            },
        };
        let frame = make_frame(PROTOCOL_V1, &env);
        let err = gate
            .evaluate("plugin.demo", &frame, granted)
            .expect_err("invalid request_id must be rejected");
        assert_eq!(
            err,
            BridgeError::InvalidIdentifier {
                field: "request_id"
            }
        );
    }

    for payload in [
        UiRequest::SetToolbarButton {
            button_id: "btn-1".to_owned(),
            label: "Run".to_owned(),
            tooltip: None,
            icon: Some("../../etc/passwd".to_owned()),
        },
        UiRequest::RegisterSidebarPanel {
            panel_id: "panel-1".to_owned(),
            title: "Files".to_owned(),
            icon: Some("../../etc/passwd".to_owned()),
        },
    ] {
        let env = BridgeEnvelope {
            protocol: PROTOCOL_V1.to_owned(),
            plugin_id: "plugin.demo".to_owned(),
            request_id: "req-icon-bad".to_owned(),
            payload,
        };
        let frame = make_frame(PROTOCOL_V1, &env);
        let err = gate
            .evaluate("plugin.demo", &frame, granted)
            .expect_err("path-traversal icon must be rejected");
        assert_eq!(err, BridgeError::InvalidIdentifier { field: "icon" });
    }

    let valid_icon_env = BridgeEnvelope {
        protocol: PROTOCOL_V1.to_owned(),
        plugin_id: "plugin.demo".to_owned(),
        request_id: "req-icon-ok".to_owned(),
        payload: UiRequest::SetToolbarButton {
            button_id: "btn-1".to_owned(),
            label: "Branch".to_owned(),
            tooltip: None,
            icon: Some("git-branch".to_owned()),
        },
    };
    let valid_icon_frame = make_frame(PROTOCOL_V1, &valid_icon_env);
    assert!(matches!(
        gate.evaluate("plugin.demo", &valid_icon_frame, granted),
        Ok(BridgeDecision::Dispatch(_))
    ));
}

#[test]
fn rejects_unsafe_malformed_and_oversized_web_urls() {
    let gate = PluginBridgeGate::new();
    let granted = PermissionSet::from_iter([PermissionType::WebAccess]);
    let oversized_url = format!("https://example.com/{}", "a".repeat(MAX_URL_LEN));

    for bad_url in [
        "javascript:alert(1)",
        "file:///etc/passwd",
        "data:text/html,x",
        "http://",
        "https://",
        "http:///etc/passwd",
        "https://user:pass@example.com",
        "https://example.com/a b",
        "https://example.com\\evil",
        "https://.example.com",
        "https://example.com.",
        "https://a..b",
        "https://example.com:0",
        "https://example.com:99999",
        "https://example.com:",
        "https://example.com/\u{001B}x",
        "https://example.com/\u{009B}x",
        "https://example.com/\u{202E}x",
        oversized_url.as_str(),
    ] {
        let env = BridgeEnvelope {
            protocol: PROTOCOL_V1.to_owned(),
            plugin_id: "plugin.web".to_owned(),
            request_id: "req-url".to_owned(),
            payload: UiRequest::OpenWebRequest {
                url: bad_url.to_owned(),
                method: WebMethod::Get,
            },
        };
        let frame = make_frame(PROTOCOL_V1, &env);
        let err = gate
            .evaluate("plugin.web", &frame, granted)
            .expect_err("unsafe or malformed URL must be rejected");
        assert_eq!(
            err,
            BridgeError::InvalidIdentifier { field: "url" },
            "expected InvalidIdentifier for {bad_url:?}"
        );
    }

    for good_url in [
        "https://example.com/path?q=1#frag",
        "http://localhost:8080/health",
        "http://127.0.0.1:8080/api",
        "http://[::1]:8080/api",
    ] {
        let env = BridgeEnvelope {
            protocol: PROTOCOL_V1.to_owned(),
            plugin_id: "plugin.web".to_owned(),
            request_id: "req-url-ok".to_owned(),
            payload: UiRequest::OpenWebRequest {
                url: good_url.to_owned(),
                method: WebMethod::Get,
            },
        };
        let frame = make_frame(PROTOCOL_V1, &env);
        assert!(
            matches!(
                gate.evaluate("plugin.web", &frame, granted),
                Ok(BridgeDecision::Dispatch(_))
            ),
            "expected valid URL {good_url:?} to be accepted"
        );
    }
}

#[test]
fn rejects_empty_post_sanitization_titles_labels_and_duplicate_ids() {
    let only_controls = "\u{001B}\u{202E}\u{200B}".to_owned();

    // Empty post-sanitization required titles/labels must fail closed.
    for req in [
        UiRequest::ShowMenu {
            menu_id: "m1".to_owned(),
            title: only_controls.clone(),
            items: vec![],
        },
        UiRequest::ShowMenu {
            menu_id: "m1".to_owned(),
            title: "Menu".to_owned(),
            items: vec![MenuItem {
                item_id: "i1".to_owned(),
                label: "   ".to_owned(),
                shortcut: None,
            }],
        },
        UiRequest::ShowDialog {
            dialog_id: "d1".to_owned(),
            title: only_controls.clone(),
            body: "body".to_owned(),
            actions: vec![],
            elevated: false,
        },
        UiRequest::ShowDialog {
            dialog_id: "d1".to_owned(),
            title: "Dialog".to_owned(),
            body: "body".to_owned(),
            actions: vec![DialogAction {
                action_id: "a1".to_owned(),
                label: only_controls.clone(),
            }],
            elevated: false,
        },
        UiRequest::SetToolbarButton {
            button_id: "b1".to_owned(),
            label: only_controls.clone(),
            tooltip: None,
            icon: None,
        },
        UiRequest::RegisterSidebarPanel {
            panel_id: "p1".to_owned(),
            title: only_controls,
            icon: None,
        },
    ] {
        eval_request(req)
            .expect_err("empty post-sanitization required text must be rejected");
    }

    // Duplicate item_id, action_id, and token.key must fail closed.
    eval_request(UiRequest::ShowMenu {
        menu_id: "m1".to_owned(),
        title: "Menu".to_owned(),
        items: vec![
            MenuItem {
                item_id: "dup".to_owned(),
                label: "One".to_owned(),
                shortcut: None,
            },
            MenuItem {
                item_id: "dup".to_owned(),
                label: "Two".to_owned(),
                shortcut: None,
            },
        ],
    })
    .expect_err("duplicate item_id must be rejected");

    eval_request(UiRequest::ShowDialog {
        dialog_id: "d1".to_owned(),
        title: "Dialog".to_owned(),
        body: "Body".to_owned(),
        actions: vec![
            DialogAction {
                action_id: "ok".to_owned(),
                label: "OK".to_owned(),
            },
            DialogAction {
                action_id: "ok".to_owned(),
                label: "Confirm".to_owned(),
            },
        ],
        elevated: false,
    })
    .expect_err("duplicate action_id must be rejected");

    eval_request(UiRequest::RegisterThemeExtension {
        theme_id: "t1".to_owned(),
        name: "Dark".to_owned(),
        tokens: vec![
            ThemeToken {
                key: "bg.primary".to_owned(),
                value: "#000000".to_owned(),
            },
            ThemeToken {
                key: "bg.primary".to_owned(),
                value: "#111111".to_owned(),
            },
        ],
    })
    .expect_err("duplicate token.key must be rejected");
}

#[test]
fn rejects_pane_stdin_escape_sequences_sensitive_env_vars_and_unbounded_snapshots() {
    // WritePaneStdin rejects ESC / C1 / NUL / BEL sequences.
    for bad_stdin in ["\u{001B}]52;c;ZGF0YQ==\u{0007}", "\u{009B}2J", "ls\u{0000}"] {
        eval_request(UiRequest::WritePaneStdin {
            pane_id: 1,
            data: bad_stdin.to_owned(),
        })
        .expect_err("control sequence in WritePaneStdin must be rejected");
    }
    eval_request(UiRequest::WritePaneStdin {
        pane_id: 1,
        data: "echo hello\t# ok\r\n".to_owned(),
    })
    .expect("safe printable/tab/newline WritePaneStdin must succeed");

    // ReadSessionEnv rejects sensitive env var patterns.
    for denied_var in [
        "AWS_SECRET_ACCESS_KEY",
        "GITHUB_TOKEN",
        "API_KEY",
        "DB_PASSWORD",
        "SSH_AUTH_SOCK",
        "OURIO_AUTH",
        "my_secret_var",
    ] {
        eval_request(UiRequest::ReadSessionEnv {
            variable_names: vec![denied_var.to_owned()],
        })
        .expect_err("sensitive env var must be rejected");
    }
    eval_request(UiRequest::ReadSessionEnv {
        variable_names: vec!["TERM".to_owned(), "COLORTERM".to_owned()],
    })
    .expect("non-sensitive env vars must succeed");

    // ReadPaneSnapshot bounds max_lines to 1..=1000.
    eval_request(UiRequest::ReadPaneSnapshot {
        pane_id: 1,
        max_lines: 0,
    })
    .expect_err("max_lines == 0 must be rejected");
    eval_request(UiRequest::ReadPaneSnapshot {
        pane_id: 1,
        max_lines: 1001,
    })
    .expect_err("max_lines > 1000 must be rejected");
    eval_request(UiRequest::ReadPaneSnapshot {
        pane_id: 1,
        max_lines: 1000,
    })
    .expect("max_lines == 1000 must succeed");
}
