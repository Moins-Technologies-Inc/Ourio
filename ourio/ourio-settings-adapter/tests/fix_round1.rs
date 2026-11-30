//! Regression tests for Ourio #40 fix round 1 (F1-F10).

use ourio_settings_adapter::{
    AtuinQueryBackend, ConfigLayer, Constraint, DiagnosticSeverity, LayerKind,
    OurioSettings, PatchField, SettingValue, SettingsError, StackMode, WidgetsPolicy,
    ZellijMode, descriptor_for, explain, parse_patch_toml, parse_settings_toml, preview,
    preview_toml, resolve_layers, schema, validate, validate_toml,
};

#[test]
fn f1_preview_rendered_toml_redacts_personal_paths_and_round_trips_validate() {
    let personal_prefix = ["/", "home", "/example-user/"].concat();
    let user_shell = format!("{personal_prefix}bin/fish");
    let secret = "ourio_secret_token_round1_12345";

    let patch_toml = format!(
        "[terminal.ourio.stack]\nshell = \"{user_shell}\"\n\n[terminal.ourio.atuin]\nsync_token = \"{secret}\"\n"
    );
    let patch = parse_patch_toml(&patch_toml).expect("valid patch");
    let current = OurioSettings::default();
    let preview_res = preview(&current, &patch).expect("valid preview");

    assert!(
        !preview_res.rendered_toml.contains(&personal_prefix),
        "rendered_toml must redact personal home paths: {}",
        preview_res.rendered_toml
    );
    assert!(
        !preview_res.rendered_toml.contains(secret),
        "rendered_toml must never contain sync_token"
    );
    assert!(
        preview_res.rendered_toml.contains("~/bin/fish"),
        "rendered_toml should contain redacted home-relative shell path: {}",
        preview_res.rendered_toml
    );
    assert!(
        validate_toml(&preview_res.rendered_toml).is_ok(),
        "rendered_toml must round-trip parse and validate cleanly: {:?}",
        validate_toml(&preview_res.rendered_toml)
    );
}

#[test]
fn f3_preview_detects_unredacted_secret_rotation_and_cross_user_shell_change() {
    // 1. sync_token rotation: Some("a") -> Some("b") emits 1 Redacted -> Redacted change.
    let mut current = OurioSettings::default();
    current.terminal.ourio.atuin.sync_token = Some("token-alpha".to_owned());

    let rotate_patch =
        parse_patch_toml("[terminal.ourio.atuin]\nsync_token = \"token-beta\"\n")
            .expect("valid patch");
    let rotated = preview(&current, &rotate_patch).expect("valid preview");
    assert_eq!(
        rotated.changes.len(),
        1,
        "token rotation must emit 1 change"
    );
    assert_eq!(rotated.changes[0].key, "terminal.ourio.atuin.sync_token");
    assert_eq!(rotated.changes[0].old_value, SettingValue::Redacted);
    assert_eq!(rotated.changes[0].new_value, SettingValue::Redacted);

    // 2. Same sync_token: Some("a") -> Some("a") emits 0 changes.
    let same_patch =
        parse_patch_toml("[terminal.ourio.atuin]\nsync_token = \"token-alpha\"\n")
            .expect("valid patch");
    let unchanged = preview(&current, &same_patch).expect("valid preview");
    assert!(
        unchanged.changes.is_empty(),
        "unchanged sync_token must emit 0 changes: {:?}",
        unchanged.changes
    );

    // 3. Cross-user home shell change emits 1 change.
    let mut shell_current = OurioSettings::default();
    shell_current.terminal.ourio.stack.shell =
        Some(["/", "home", "/alice/bin/fish"].concat());
    let bob_shell = ["/", "home", "/bob/bin/fish"].concat();
    let shell_patch = parse_patch_toml(&format!(
        "[terminal.ourio.stack]\nshell = \"{bob_shell}\"\n"
    ))
    .expect("valid patch");
    let shell_res = preview(&shell_current, &shell_patch).expect("valid preview");
    assert_eq!(
        shell_res.changes.len(),
        1,
        "cross-user shell change must emit 1 change"
    );
    assert_eq!(shell_res.changes[0].key, "terminal.ourio.stack.shell");
    assert_eq!(
        shell_res.changes[0].old_value,
        SettingValue::OptionalString(Some("~/bin/fish".to_owned()))
    );
    assert_eq!(
        shell_res.changes[0].new_value,
        SettingValue::OptionalString(Some("~/bin/fish".to_owned()))
    );
}

#[test]
fn f4_strict_shell_widget_layout_and_token_validation() {
    // Valid shells: executable name, normalized absolute path, normalized home-relative path.
    for valid_shell in ["fish", "zsh-5.9", "/usr/bin/fish", "~/bin/fish"] {
        let mut cfg = OurioSettings::default();
        cfg.terminal.ourio.stack.shell = Some(valid_shell.to_owned());
        assert!(
            validate(&cfg).is_ok(),
            "expected valid shell {valid_shell:?} to pass"
        );
    }

    // Invalid shells: args/whitespace, metachars, traversal, leading dot/dash, relative path, control/bidi.
    for bad_shell in [
        "/bin/sh -c id",
        "fish;id",
        "fish|cat",
        "$(id)",
        "/usr/bin/../bin/sh",
        "~/../bin/fish",
        "./fish",
        "-fish",
        "bin/fish",
        "/usr/bin/fish\u{202E}",
        "/usr/bin/fish\0",
    ] {
        let mut cfg = OurioSettings::default();
        cfg.terminal.ourio.stack.shell = Some(bad_shell.to_owned());
        let err =
            validate(&cfg).expect_err(&format!("shell {bad_shell:?} must be rejected"));
        assert!(
            matches!(err, SettingsError::Validation(ref diags) if diags.iter().any(|d| d.key == "terminal.ourio.stack.shell")),
            "expected stack.shell validation error for {bad_shell:?}, got {err:?}"
        );
    }

    // enabled_widgets schema constraint must be IdentifierPattern.
    let widgets_desc = descriptor_for("terminal.ourio.ui.enabled_widgets")
        .expect("enabled_widgets descriptor");
    assert_eq!(widgets_desc.constraint, Constraint::IdentifierPattern);

    // Invalid widget identifiers rejected in BOTH Unlocked and Locked modes.
    for bad_widget in [
        "",
        ".",
        ".hidden",
        "-h",
        "bad/widget",
        "a..b",
        "bad widget",
        "w\u{202E}x",
    ] {
        for policy in [WidgetsPolicy::Unlocked, WidgetsPolicy::Locked] {
            let mut cfg = OurioSettings::default();
            cfg.terminal.ourio.ui.widgets_policy = policy;
            cfg.terminal.ourio.ui.enabled_widgets = vec![bad_widget.to_owned()];
            let err = validate(&cfg)
                .expect_err(&format!("widget {bad_widget:?} under {policy:?} must fail"));
            assert!(
                matches!(err, SettingsError::Validation(ref diags) if diags.iter().any(|d| d.code == "ui_invalid_widget_name")),
                "expected ui_invalid_widget_name for {bad_widget:?} under {policy:?}, got {err:?}"
            );
        }
    }

    // Tightened layout identifier rejects leading dot/dash.
    for bad_layout in [".", ".hidden", "-h", "--help"] {
        let mut cfg = OurioSettings::default();
        cfg.terminal.ourio.zellij.default_layout = bad_layout.to_owned();
        let err =
            validate(&cfg).expect_err(&format!("layout {bad_layout:?} must be rejected"));
        assert!(
            matches!(err, SettingsError::Validation(ref diags) if diags.iter().any(|d| d.code == "zellij_invalid_layout_name")),
            "expected zellij_invalid_layout_name for {bad_layout:?}, got {err:?}"
        );
    }

    // sync_token rejects empty/whitespace-only and control/bidi characters.
    for bad_token in ["", "   ", "tok\nen", "tok\u{202E}en", "tok\0en"] {
        let mut cfg = OurioSettings::default();
        cfg.terminal.ourio.atuin.sync_token = Some(bad_token.to_owned());
        let err = validate(&cfg)
            .expect_err(&format!("sync_token {bad_token:?} must be rejected"));
        assert!(
            matches!(err, SettingsError::Validation(ref diags) if diags.iter().any(|d| d.key == "terminal.ourio.atuin.sync_token")),
            "expected sync_token error for {bad_token:?}, got {err:?}"
        );
    }
}

#[test]
fn f6_elevated_security_notices_for_atuin_and_automation() {
    let mut cfg = OurioSettings::default();
    cfg.terminal.ourio.atuin.local_only_lock = false;
    cfg.terminal.ourio.atuin.auto_sync = true;
    cfg.terminal.ourio.atuin.secrets_filter = false;
    cfg.terminal.ourio.automation.enabled = true;

    let diags =
        validate(&cfg).expect("elevated settings should validate with security notices");
    for expected_key in [
        "terminal.ourio.atuin.local_only_lock",
        "terminal.ourio.atuin.auto_sync",
        "terminal.ourio.atuin.secrets_filter",
        "terminal.ourio.automation.enabled",
    ] {
        assert!(
            diags.iter().any(|d| {
                d.key == expected_key && d.severity == DiagnosticSeverity::SecurityNotice
            }),
            "expected SecurityNotice for {expected_key}, got {diags:?}"
        );
    }
}

#[test]
fn f7_stack_mode_wire_alignment_and_extended_schema_keys() {
    // StackMode wire serialization is "default" | "plain", with alias "full".
    let defaults = OurioSettings::default();
    assert_eq!(defaults.terminal.ourio.stack.mode, StackMode::Default);
    let rendered = preview_toml(&defaults, "")
        .expect("empty preview")
        .rendered_toml;
    assert!(
        rendered.contains("mode = \"default\""),
        "default StackMode must serialize as \"default\": {rendered}"
    );
    let parsed_default =
        parse_settings_toml("[terminal.ourio.stack]\nmode = \"default\"\n")
            .expect("default mode");
    assert_eq!(parsed_default.terminal.ourio.stack.mode, StackMode::Default);
    let parsed_full_alias =
        parse_settings_toml("[terminal.ourio.stack]\nmode = \"full\"\n")
            .expect("full alias");
    assert_eq!(
        parsed_full_alias.terminal.ourio.stack.mode,
        StackMode::Default
    );

    // Verify all new F7 keys are registered and have expected defaults.
    let exported = schema();
    for key in [
        "terminal.ourio.atuin.output_enabled",
        "terminal.ourio.atuin.threads_enabled",
        "terminal.ourio.atuin.sync_address",
        "terminal.ourio.atuin.query_backend",
        "terminal.ourio.zellij.trust_osc7501",
        "terminal.ourio.zellij.kitty_file_transfer",
        "terminal.ourio.zellij.dcs_passthrough",
        "terminal.ourio.zellij.csi_passthrough",
        "terminal.ourio.zellij.mode",
        "terminal.ourio.automation.max_connections",
        "terminal.ourio.ourowarden.ipc_enabled",
        "terminal.ourio.recording.enabled",
        "terminal.ourio.links.max_uri_bytes",
    ] {
        assert!(
            exported.settings.iter().any(|d| d.key == key),
            "missing F7 key in schema: {key}"
        );
    }

    let cfg = &defaults.terminal.ourio;
    assert!(!cfg.atuin.output_enabled);
    assert!(!cfg.atuin.threads_enabled);
    assert_eq!(cfg.atuin.sync_address, None);
    assert_eq!(cfg.atuin.query_backend, AtuinQueryBackend::Sqlite);
    assert!(cfg.zellij.trust_osc7501);
    assert!(!cfg.zellij.kitty_file_transfer);
    assert!(!cfg.zellij.dcs_passthrough);
    assert!(!cfg.zellij.csi_passthrough);
    assert_eq!(cfg.zellij.mode, ZellijMode::Managed);
    assert_eq!(cfg.automation.max_connections, 16);
    assert!(!cfg.ourowarden.ipc_enabled);
    assert!(!cfg.recording.enabled);
    assert_eq!(cfg.links.max_uri_bytes, 512);

    // zellij.mode accepts "off".
    let off_cfg = parse_settings_toml("[terminal.ourio.zellij]\nmode = \"off\"\n")
        .expect("zellij off");
    assert_eq!(off_cfg.terminal.ourio.zellij.mode, ZellijMode::Off);

    // Out-of-range automation.max_connections and links.max_uri_bytes are rejected.
    let mut bad = OurioSettings::default();
    bad.terminal.ourio.automation.max_connections = 0;
    bad.terminal.ourio.links.max_uri_bytes = 64;
    let err = validate(&bad).unwrap_err();
    match err {
        SettingsError::Validation(diags) => {
            assert!(
                diags
                    .iter()
                    .any(|d| d.key == "terminal.ourio.automation.max_connections")
            );
            assert!(
                diags
                    .iter()
                    .any(|d| d.key == "terminal.ourio.links.max_uri_bytes")
            );
        }
        other => panic!("expected Validation error, got {other:?}"),
    }
}

#[test]
fn f8_nullable_fields_can_be_cleared_in_layers_and_preview() {
    let user_patch = parse_patch_toml(
        r#"
[terminal.ourio.stack]
shell = "/usr/bin/fish"

[terminal.ourio.atuin]
sync_token = "secret-token-value"
sync_address = "https://sync.example.test"
"#,
    )
    .expect("valid user patch");

    let clear_patch = parse_patch_toml(
        r#"
[terminal.ourio.stack]
shell = { clear = true }

[terminal.ourio.atuin]
sync_token = { clear = true }
sync_address = { clear = true }
"#,
    )
    .expect("valid clear patch");

    let layers = vec![
        ConfigLayer::new(LayerKind::User, "user.toml", user_patch),
        ConfigLayer::new(LayerKind::CliOverride, "cli:--clear", clear_patch.clone()),
    ];

    let resolved = resolve_layers(&layers);
    assert_eq!(resolved.terminal.ourio.stack.shell, None);
    assert_eq!(resolved.terminal.ourio.atuin.sync_token, None);
    assert_eq!(resolved.terminal.ourio.atuin.sync_address, None);

    let shell_exp =
        explain(&layers, "terminal.ourio.stack.shell").expect("explain shell");
    assert_eq!(shell_exp.winning_layer, LayerKind::CliOverride);
    assert_eq!(
        shell_exp.effective_value,
        SettingValue::OptionalString(None)
    );

    let token_exp =
        explain(&layers, "terminal.ourio.atuin.sync_token").expect("explain token");
    assert_eq!(token_exp.winning_layer, LayerKind::CliOverride);
    assert_eq!(
        token_exp.effective_value,
        SettingValue::OptionalString(None)
    );

    // Preview clearing from populated current settings.
    let mut current = OurioSettings::default();
    current.terminal.ourio.stack.shell = Some("/usr/bin/fish".to_owned());
    current.terminal.ourio.atuin.sync_token = Some("secret-token-value".to_owned());
    current.terminal.ourio.atuin.sync_address =
        Some("https://sync.example.test".to_owned());

    let res = preview(&current, &clear_patch).expect("preview clear");
    assert_eq!(res.changes.len(), 3);
    let shell_change = res
        .changes
        .iter()
        .find(|c| c.key == "terminal.ourio.stack.shell")
        .expect("shell change");
    assert_eq!(
        shell_change.old_value,
        SettingValue::OptionalString(Some("/usr/bin/fish".to_owned()))
    );
    assert_eq!(shell_change.new_value, SettingValue::OptionalString(None));

    let token_change = res
        .changes
        .iter()
        .find(|c| c.key == "terminal.ourio.atuin.sync_token")
        .expect("token change");
    assert_eq!(token_change.old_value, SettingValue::Redacted);
    assert_eq!(token_change.new_value, SettingValue::OptionalString(None));

    // Also verify PatchField::Clear can be constructed directly in Rust.
    assert_eq!(
        clear_patch
            .terminal
            .as_ref()
            .and_then(|t| t.ourio.as_ref())
            .and_then(|o| o.stack.as_ref())
            .map(|s| &s.shell),
        Some(&PatchField::Clear)
    );
}

#[test]
fn f9_warns_when_atuin_sync_fields_set_under_local_only_lock() {
    let mut cfg = OurioSettings::default();
    cfg.terminal.ourio.atuin.sync_token = Some("valid-token".to_owned());
    cfg.terminal.ourio.atuin.sync_address = Some("https://sync.example.test".to_owned());

    let diags =
        validate(&cfg).expect("local_only_lock with sync_token/sync_address warns only");
    assert!(
        diags.iter().any(|d| {
            d.key == "terminal.ourio.atuin.sync_token"
                && d.severity == DiagnosticSeverity::Warning
        }),
        "expected Warning for sync_token under local_only_lock, got {diags:?}"
    );
    assert!(
        diags.iter().any(|d| {
            d.key == "terminal.ourio.atuin.sync_address"
                && d.severity == DiagnosticSeverity::Warning
        }),
        "expected Warning for sync_address under local_only_lock, got {diags:?}"
    );

    // When local_only_lock = false, those unused warnings are not emitted.
    cfg.terminal.ourio.atuin.local_only_lock = false;
    let diags_unlocked = validate(&cfg).expect("unlocked validates");
    assert!(
        !diags_unlocked
            .iter()
            .any(|d| d.severity == DiagnosticSeverity::Warning),
        "expected no unused warnings when local_only_lock is false, got {diags_unlocked:?}"
    );
}
