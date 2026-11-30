//! Regression tests for Track B round-2 security hardening (B1–B4, S3):
//! Unicode Cf/combining-mark/blank-filler sanitization, dialog/sidebar invariants,
//! POSIX env var validation & expanded sensitive blocklist, reserved `ourio.ui`
//! channel rejection, strict URL host validation, and optional hint normalization.

use ourio_plugin_bridge::{
    BridgeDecision, BridgeEnvelope, BridgeError, DialogAction, MenuItem, PROTOCOL_V1,
    PermissionSet, PipeFrame, PluginBridgeGate, UiRequest, WebMethod, is_valid_web_url,
    sanitize_multiline, sanitize_single_line,
};

fn eval_request(request: UiRequest) -> Result<BridgeDecision, BridgeError> {
    let gate = PluginBridgeGate::new();
    let env = BridgeEnvelope {
        protocol: PROTOCOL_V1.to_owned(),
        plugin_id: "plugin.demo".to_owned(),
        request_id: "req-sec".to_owned(),
        payload: request,
    };
    let frame = PipeFrame {
        pipe_name: PROTOCOL_V1.to_owned(),
        payload: serde_json::to_vec(&env).expect("envelope serializes"),
    };
    gate.evaluate("plugin.demo", &frame, PermissionSet::all())
}

#[test]
fn b1_strips_remaining_unicode_cf_format_ranges() {
    let payload = concat!(
        "A",
        "\u{180E}",
        "\u{110BD}\u{110CD}",
        "\u{13430}\u{1343F}",
        "\u{1BCA0}\u{1BCA3}",
        "\u{1D173}\u{1D17A}",
        "B"
    );
    assert_eq!(sanitize_single_line(payload, 64), "AB");
    assert_eq!(sanitize_multiline(payload, 64), "AB");
}

#[test]
fn b1_caps_non_latin_combining_marks_variation_selectors_drops_orphans_and_preserves_zwj_run()
 {
    // Non-Latin combining marks (Tibetan U+0F71, Devanagari U+093C, enclosing U+20DD)
    // and variation selectors (U+FE0F, U+E0100) must be capped at 4.
    for mark in ['\u{0F71}', '\u{093C}', '\u{20DD}', '\u{FE0F}', '\u{E0100}'] {
        let flood = format!("a{}", mark.to_string().repeat(12));
        let expected = format!("a{}", mark.to_string().repeat(4));
        assert_eq!(
            sanitize_single_line(&flood, 64),
            expected,
            "expected mark U+{:04X} to be capped at 4",
            mark as u32
        );
    }

    // Orphan combining marks at start of string or after whitespace / newline must be dropped.
    assert_eq!(sanitize_single_line("\u{0301}\u{0308}a", 64), "a");
    assert_eq!(sanitize_single_line("a \u{0301}\u{0308}b", 64), "a b");
    assert_eq!(sanitize_multiline("a\n\u{0301}\u{0308}b", 64), "a\nb");
    assert_eq!(sanitize_single_line("\u{200D}\u{0301}a", 64), "\u{200D}a");

    // U+200C (ZWNJ) and U+200D (ZWJ) must NOT reset the consecutive combining-mark run.
    let zwj_bypass = "e\u{0301}\u{0301}\u{0301}\u{0301}\u{200D}\u{0301}\u{0301}";
    assert_eq!(
        sanitize_single_line(zwj_bypass, 64),
        "e\u{0301}\u{0301}\u{0301}\u{0301}\u{200D}"
    );
    let zwnj_bypass = "e\u{0301}\u{0301}\u{200C}\u{0301}\u{0301}\u{200C}\u{0301}";
    assert_eq!(
        sanitize_single_line(zwnj_bypass, 64),
        "e\u{0301}\u{0301}\u{200C}\u{0301}\u{0301}\u{200C}"
    );
}

#[test]
fn b1_rejects_blank_filler_and_default_ignorable_only_required_text() {
    for invisible in [
        "\u{2800}",
        "\u{115F}",
        "\u{1160}",
        "\u{3164}",
        "\u{FFA0}",
        "\u{200C}",
        "\u{200D}",
        "\u{FE0F}",
        " \u{2800}\u{200D}\u{FE0F} ",
    ] {
        let err = eval_request(UiRequest::SetStatusWidget {
            widget_id: "w1".to_owned(),
            text: invisible.to_owned(),
            tooltip: None,
        })
        .expect_err("blank-filler or invisible-only required text must be rejected");
        assert_eq!(
            err,
            BridgeError::EmptyField { field: "text" },
            "expected EmptyField for {invisible:?}"
        );
    }
}

#[test]
fn b1_enforces_update_sidebar_panel_title_and_show_dialog_actions() {
    // UpdateSidebarPanel rejects empty/invisible Some(title), allows None and visible Some(title).
    for bad_title in ["", "   ", "\u{001B}\u{202E}", "\u{2800}"] {
        let err = eval_request(UiRequest::UpdateSidebarPanel {
            panel_id: "sb-1".to_owned(),
            title: Some(bad_title.to_owned()),
            body: "content".to_owned(),
        })
        .expect_err("empty/invisible UpdateSidebarPanel title must fail");
        assert_eq!(err, BridgeError::EmptyField { field: "title" });
    }
    eval_request(UiRequest::UpdateSidebarPanel {
        panel_id: "sb-1".to_owned(),
        title: None,
        body: "content".to_owned(),
    })
    .expect("UpdateSidebarPanel with None title must succeed");

    // ShowDialog requires non-empty actions.
    let err = eval_request(UiRequest::ShowDialog {
        dialog_id: "dlg-empty".to_owned(),
        title: "Confirm".to_owned(),
        body: "Proceed?".to_owned(),
        actions: vec![],
        elevated: false,
    })
    .expect_err("ShowDialog with empty actions must fail");
    assert_eq!(err, BridgeError::EmptyField { field: "actions" });

    // ShowDialog requires unique sanitized action labels.
    let err = eval_request(UiRequest::ShowDialog {
        dialog_id: "dlg-dup-label".to_owned(),
        title: "Confirm".to_owned(),
        body: "Proceed?".to_owned(),
        actions: vec![
            DialogAction {
                action_id: "allow".to_owned(),
                label: "Confirm".to_owned(),
            },
            DialogAction {
                action_id: "deny".to_owned(),
                label: "Con\u{001B}firm".to_owned(),
            },
        ],
        elevated: false,
    })
    .expect_err("ShowDialog with duplicate sanitized action labels must fail");
    assert_eq!(
        err,
        BridgeError::DuplicateIdentifier {
            field: "action.label"
        }
    );
}

#[test]
fn b2_enforces_strict_posix_env_names_and_expanded_sensitive_blocklist() {
    for bad_env_name in ["", "1TERM", "FOO.BAR", "FOO-BAR", "FOO:BAR", "A B"] {
        let err = eval_request(UiRequest::ReadSessionEnv {
            variable_names: vec![bad_env_name.to_owned()],
        })
        .expect_err("non-POSIX env variable name must be rejected");
        assert_eq!(
            err,
            BridgeError::InvalidIdentifier {
                field: "variable_name"
            },
            "expected InvalidIdentifier for {bad_env_name:?}"
        );
    }

    for sensitive_var in [
        "DB_PASS",
        "USER_CREDENTIAL",
        "OAUTH_STATE",
        "SESSION_COOKIE",
        "BEARER_HEADER",
        "RSA_PRIVATE_PEM",
        "CLIENT_CERT",
        "SERVICE_JWT",
        "SSH_ASKPASS",
        "DATABASE_URL",
        "REDIS_URL",
        "POSTGRES_HOST",
        "MONGO_URI",
        "AMQP_URI",
        "SENTRY_DSN",
        "BW_SESSION",
        "OP_SESSION_DEFAULT",
        "KRB5CCNAME",
        "GNUPGHOME",
        "NETRC_FILE",
        "HERMES_PROFILE",
        "OURO_SOCKET",
        "OUROHUB_ROOT",
        "OURONEXUS_URL",
        "OUROWARDEN_SOCK",
        "ouro_lower_case",
        "my_database_url",
    ] {
        let err = eval_request(UiRequest::ReadSessionEnv {
            variable_names: vec![sensitive_var.to_owned()],
        })
        .expect_err("sensitive env var must be rejected");
        assert_eq!(
            err,
            BridgeError::InvalidPayload {
                field: "variable_names",
                reason: "sensitive environment variable denied",
            },
            "expected sensitive env var rejection for {sensitive_var:?}"
        );
    }

    eval_request(UiRequest::ReadSessionEnv {
        variable_names: vec![
            "TERM".to_owned(),
            "COLORTERM".to_owned(),
            "ZELLIJ_SESSION_NAME".to_owned(),
            "_CUSTOM_VAR_1".to_owned(),
        ],
    })
    .expect("valid non-sensitive POSIX env vars must succeed");
}

#[test]
fn b3_rejects_reserved_ourio_ui_namespace_in_pipe_and_plugin_channels() {
    for reserved in ["ourio.ui", "ourio.ui.v1", "OURIO.UI.V1", "Ourio.Ui.custom"] {
        let err = eval_request(UiRequest::SubscribePipeEvents {
            channel: reserved.to_owned(),
        })
        .expect_err("SubscribePipeEvents on reserved ourio.ui channel must fail");
        assert_eq!(
            err,
            BridgeError::InvalidPayload {
                field: "channel",
                reason: "reserved ourio.ui channel namespace",
            }
        );

        let err = eval_request(UiRequest::DispatchPluginMessage {
            target_plugin_id: "plugin.target".to_owned(),
            channel: reserved.to_owned(),
            message: "ping".to_owned(),
        })
        .expect_err("DispatchPluginMessage on reserved ourio.ui channel must fail");
        assert_eq!(
            err,
            BridgeError::InvalidPayload {
                field: "channel",
                reason: "reserved ourio.ui channel namespace",
            }
        );
    }

    eval_request(UiRequest::SubscribePipeEvents {
        channel: "build-events".to_owned(),
    })
    .expect("non-reserved pipe channel must succeed");
    eval_request(UiRequest::DispatchPluginMessage {
        target_plugin_id: "plugin.target".to_owned(),
        channel: "sync.v1".to_owned(),
        message: "ping".to_owned(),
    })
    .expect("non-reserved plugin message channel must succeed");
}

#[test]
fn b4_rejects_obfuscated_numeric_hex_ipv4_and_overlong_hosts() {
    let overlong_host = format!(
        "{}.{}.{}.{}.com",
        "a".repeat(63),
        "b".repeat(63),
        "c".repeat(63),
        "d".repeat(60)
    );
    assert!(overlong_host.len() > 253);
    let overlong_url = format!("https://{overlong_host}/");

    for bad_url in [
        "https://999.999.999.999/",
        "http://2130706433/",
        "http://0x7f000001/",
        "http://0177.0.0.1/",
        "http://127.1/",
        "http://0x7f.0.0.1/",
        overlong_url.as_str(),
    ] {
        assert!(
            !is_valid_web_url(bad_url),
            "expected is_valid_web_url({bad_url:?}) == false"
        );
        let err = eval_request(UiRequest::OpenWebRequest {
            url: bad_url.to_owned(),
            method: WebMethod::Get,
        })
        .expect_err("obfuscated or overlong host URL must fail");
        assert_eq!(err, BridgeError::InvalidIdentifier { field: "url" });
    }

    for good_url in [
        "https://example.com/path",
        "http://localhost:8080/health",
        "http://127.0.0.1:8080/api",
        "http://[::1]:8080/api",
        "https://123.example.com/",
    ] {
        assert!(
            is_valid_web_url(good_url),
            "expected is_valid_web_url({good_url:?}) == true"
        );
    }
}

#[test]
fn s3_normalizes_empty_post_sanitization_optional_hints_to_none() {
    let invisible = Some("\u{001B}\u{202E}\u{2800}   ".to_owned());

    let BridgeDecision::Dispatch(menu_auth) = eval_request(UiRequest::ShowMenu {
        menu_id: "m1".to_owned(),
        title: "Menu".to_owned(),
        items: vec![MenuItem {
            item_id: "i1".to_owned(),
            label: "Open".to_owned(),
            shortcut: invisible.clone(),
        }],
    })
    .expect("menu allowed") else {
        panic!("expected Dispatch");
    };
    let UiRequest::ShowMenu { items, .. } = menu_auth.request else {
        panic!("expected ShowMenu");
    };
    assert_eq!(items[0].shortcut, None);

    let BridgeDecision::Dispatch(btn_auth) = eval_request(UiRequest::SetToolbarButton {
        button_id: "b1".to_owned(),
        label: "Run".to_owned(),
        tooltip: invisible.clone(),
        icon: None,
    })
    .expect("button allowed") else {
        panic!("expected Dispatch");
    };
    let UiRequest::SetToolbarButton { tooltip, .. } = btn_auth.request else {
        panic!("expected SetToolbarButton");
    };
    assert_eq!(tooltip, None);

    let BridgeDecision::Dispatch(status_auth) =
        eval_request(UiRequest::SetStatusWidget {
            widget_id: "w1".to_owned(),
            text: "Ready".to_owned(),
            tooltip: invisible.clone(),
        })
        .expect("status allowed")
    else {
        panic!("expected Dispatch");
    };
    let UiRequest::SetStatusWidget { tooltip, .. } = status_auth.request else {
        panic!("expected SetStatusWidget");
    };
    assert_eq!(tooltip, None);

    let BridgeDecision::Dispatch(cp_auth) =
        eval_request(UiRequest::RegisterCommandPaletteEntry {
            entry_id: "cp1".to_owned(),
            title: "Inspect".to_owned(),
            subtitle: invisible,
        })
        .expect("palette allowed")
    else {
        panic!("expected Dispatch");
    };
    let UiRequest::RegisterCommandPaletteEntry { subtitle, .. } = cp_auth.request else {
        panic!("expected RegisterCommandPaletteEntry");
    };
    assert_eq!(subtitle, None);
}
