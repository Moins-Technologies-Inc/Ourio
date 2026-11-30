//! Integration tests for `ourio-settings-adapter`.

use std::collections::BTreeSet;

use ourio_settings_adapter::{
    AtuinHistoryScope, ConfigLayer, DiagnosticSeverity, LayerKind, OurioSettings,
    OurioSettingsPatch, SecurityImpact, SettingValue, SettingsError, SidebarPosition,
    StackMode, WidgetsPolicy, ZellijRenderMode, explain, parse_patch_toml,
    parse_settings_toml, preview, preview_toml, resolve_layers, schema, validate,
    validate_toml,
};

#[test]
fn schema_covers_all_sections_and_round_trips_explain() {
    let exported = schema();
    assert!(
        !exported.settings.is_empty(),
        "schema must register settings"
    );

    // Deterministic sorted order by key.
    let keys: Vec<&str> = exported.settings.iter().map(|d| d.key.as_str()).collect();
    let mut sorted = keys.clone();
    sorted.sort_unstable();
    assert_eq!(keys, sorted, "schema keys must be deterministically sorted");

    // Unique keys.
    let unique: BTreeSet<&str> = keys.iter().copied().collect();
    assert_eq!(unique.len(), keys.len(), "schema keys must be unique");

    // Exact Zellij breadcrumb check.
    let zellij_entries: Vec<_> = exported
        .settings
        .iter()
        .filter(|d| d.key.starts_with("terminal.ourio.zellij."))
        .collect();
    assert!(
        zellij_entries.len() >= 11,
        "expected all Zellij settings registered"
    );
    for entry in &zellij_entries {
        assert_eq!(
            entry.breadcrumb, "Terminal > Ourio > Zellij (multiplexer)",
            "Zellij breadcrumb must match specification"
        );
    }

    // All six required sections are present.
    for prefix in [
        "terminal.ourio.stack.",
        "terminal.ourio.ui.",
        "terminal.ourio.zellij.",
        "terminal.ourio.atuin.",
        "terminal.ourio.automation.",
        "terminal.ourio.links.",
    ] {
        assert!(
            exported.settings.iter().any(|d| d.key.starts_with(prefix)),
            "missing section prefix {prefix}"
        );
    }

    // Every registered key must be explainable with empty layers (BuiltinDefault).
    for descriptor in &exported.settings {
        let explanation =
            explain(&[], &descriptor.key).expect("every schema key must be explainable");
        assert_eq!(explanation.winning_layer, LayerKind::BuiltinDefault);
        assert_eq!(explanation.effective_value, descriptor.default_value);
        assert_eq!(explanation.default_value, descriptor.default_value);
        assert!(!explanation.descriptor.description.is_empty());
    }
}

#[test]
fn defaults_enforce_od5_od8_and_stack_invariants() {
    let defaults = OurioSettings::default();
    let diagnostics = validate(&defaults).expect("defaults must be valid");
    assert!(
        diagnostics.is_empty(),
        "default config should have zero warnings/notices: {diagnostics:?}"
    );

    let cfg = &defaults.terminal.ourio;
    // Stack defaults
    assert_eq!(cfg.stack.mode, StackMode::Default);
    assert!(cfg.stack.plain_escape_hatch);
    assert!(!cfg.stack.migrate_existing);
    assert_eq!(cfg.stack.shell, None);

    // UI defaults
    assert_eq!(cfg.ui.sidebar_position, SidebarPosition::Left);
    assert_eq!(cfg.ui.sidebar_width_px, 240);
    assert!(cfg.ui.overview_grid);
    assert!(cfg.ui.animations);
    assert!(!cfg.ui.reduced_motion);
    assert!(cfg.ui.theme_sync);
    assert!(!cfg.ui.quake_dropdown);
    assert!(cfg.ui.tray_icon);
    assert_eq!(cfg.ui.widgets_policy, WidgetsPolicy::Locked);
    assert!(cfg.ui.enabled_widgets.is_empty());

    // Zellij defaults
    assert_eq!(cfg.zellij.default_layout, "ourio-default");
    assert!(!cfg.zellij.serialize_pane_viewport);
    assert!(cfg.zellij.offscreen_client_non_clamping);
    assert_eq!(cfg.zellij.render_mode, ZellijRenderMode::Phase1Bridge);
    assert!(cfg.zellij.trust_osc7);
    assert!(cfg.zellij.trust_osc52_write);
    assert!(!cfg.zellij.osc52_read);
    assert!(cfg.zellij.trust_osc133);
    assert!(cfg.zellij.trust_osc7501);
    assert!(cfg.zellij.trust_kitty_graphics);
    assert!(!cfg.zellij.native_plugin_bridge);

    // Atuin OD-5 local-only defaults
    assert!(cfg.atuin.enabled);
    assert!(cfg.atuin.local_only_lock);
    assert!(!cfg.atuin.auto_sync);
    assert!(!cfg.atuin.update_check);
    assert!(cfg.atuin.secrets_filter);
    assert!(cfg.atuin.disable_up_arrow);
    assert_eq!(cfg.atuin.history_scope, AtuinHistoryScope::Workspace);
    assert!(cfg.atuin.sidecar_correlation);
    assert_eq!(cfg.atuin.sync_token, None);

    // Automation OD-8 fail-closed defaults
    assert!(!cfg.automation.enabled);
    assert!(!cfg.automation.allow_control);
    assert_eq!(cfg.automation.max_frame_bytes, 65_536);
    assert_eq!(cfg.automation.io_timeout_ms, 5_000);

    // Links defaults
    assert!(cfg.links.enable_ourio_scheme);
    assert!(!cfg.links.enable_rio_compat_scheme);
}

#[test]
fn strict_parsing_rejects_unknown_keys_and_type_coercion() {
    let unknown_key_toml = r#"
[terminal.ourio.zellij]
nonexistent_option = true
"#;
    let err = parse_patch_toml(unknown_key_toml).unwrap_err();
    assert!(
        matches!(err, SettingsError::Parse(_)),
        "expected Parse error for unknown key, got {err:?}"
    );

    let unknown_root_toml = r#"
[terminal.unknown_app]
foo = "bar"
"#;
    let err = parse_settings_toml(unknown_root_toml).unwrap_err();
    assert!(
        matches!(err, SettingsError::Parse(_)),
        "expected Parse error for unknown root table, got {err:?}"
    );

    // No TOML string-to-bool coercion!
    let string_for_bool = r#"
[terminal.ourio.atuin]
auto_sync = "true"
"#;
    let err = parse_patch_toml(string_for_bool).unwrap_err();
    assert!(
        matches!(err, SettingsError::Parse(_)),
        "string must not coerce to bool, got {err:?}"
    );
}

#[test]
fn validation_rejects_out_of_range_and_cross_field_conflicts() {
    // 1. Out-of-range sidebar_width_px
    let mut cfg = OurioSettings::default();
    cfg.terminal.ourio.ui.sidebar_width_px = 40;
    let err = validate(&cfg).unwrap_err();
    assert!(
        matches!(err, SettingsError::Validation(ref diags) if diags.iter().any(|d| d.key == "terminal.ourio.ui.sidebar_width_px")),
        "expected sidebar_width_px range error, got {err:?}"
    );

    // 2. Out-of-range max_frame_bytes & io_timeout_ms
    let mut cfg = OurioSettings::default();
    cfg.terminal.ourio.automation.max_frame_bytes = 128;
    cfg.terminal.ourio.automation.io_timeout_ms = 10;
    let err = validate(&cfg).unwrap_err();
    match err {
        SettingsError::Validation(diags) => {
            assert!(
                diags
                    .iter()
                    .any(|d| d.key == "terminal.ourio.automation.max_frame_bytes")
            );
            assert!(
                diags
                    .iter()
                    .any(|d| d.key == "terminal.ourio.automation.io_timeout_ms")
            );
        }
        other => panic!("expected Validation error, got {other:?}"),
    }

    // 3. Cross-field conflict: automation.allow_control = true while automation.enabled = false
    let mut cfg = OurioSettings::default();
    cfg.terminal.ourio.automation.allow_control = true;
    let err = validate(&cfg).unwrap_err();
    assert!(
        matches!(err, SettingsError::Validation(ref diags) if diags.iter().any(|d| d.code == "automation_control_requires_enabled")),
        "expected automation_control_requires_enabled error, got {err:?}"
    );

    // 4. Cross-field conflict: atuin.auto_sync = true while local_only_lock = true
    let mut cfg = OurioSettings::default();
    cfg.terminal.ourio.atuin.auto_sync = true;
    let err = validate(&cfg).unwrap_err();
    assert!(
        matches!(err, SettingsError::Validation(ref diags) if diags.iter().any(|d| d.code == "atuin_local_only_conflict")),
        "expected atuin_local_only_conflict error, got {err:?}"
    );

    // 5. Cross-field conflict: widgets_policy = locked with enabled_widgets non-empty
    let mut cfg = OurioSettings::default();
    cfg.terminal.ourio.ui.enabled_widgets = vec!["custom-clock".to_owned()];
    let err = validate(&cfg).unwrap_err();
    assert!(
        matches!(err, SettingsError::Validation(ref diags) if diags.iter().any(|d| d.code == "widgets_locked_conflict")),
        "expected widgets_locked_conflict error, got {err:?}"
    );

    // 6. Elevated security notice: zellij.osc52_read = true
    let mut cfg = OurioSettings::default();
    cfg.terminal.ourio.zellij.osc52_read = true;
    let diags = validate(&cfg).expect("osc52_read is allowed with elevated notice");
    assert!(
        diags.iter().any(|d| {
            d.key == "terminal.ourio.zellij.osc52_read"
                && d.severity == DiagnosticSeverity::SecurityNotice
        }),
        "expected SecurityNotice for osc52_read, got {diags:?}"
    );

    // 7. Warning: reduced_motion = true while animations = true
    let mut cfg = OurioSettings::default();
    cfg.terminal.ourio.ui.reduced_motion = true;
    let diags = validate(&cfg).expect("reduced_motion + animations emits warning");
    assert!(
        diags.iter().any(|d| {
            d.code == "reduced_motion_overrides_animations"
                && d.severity == DiagnosticSeverity::Warning
        }),
        "expected warning for reduced_motion + animations, got {diags:?}"
    );

    // 8. Invalid layout traversal name and blank shell are rejected
    let mut cfg = OurioSettings::default();
    cfg.terminal.ourio.zellij.default_layout = "../escape".to_owned();
    cfg.terminal.ourio.stack.shell = Some("   ".to_owned());
    let err = validate(&cfg).unwrap_err();
    match err {
        SettingsError::Validation(diags) => {
            assert!(diags.iter().any(|d| d.code == "zellij_invalid_layout_name"));
            assert!(diags.iter().any(|d| d.code == "stack_shell_empty"));
        }
        other => panic!("expected Validation error, got {other:?}"),
    }

    // 9. Automation enabled + allow_control emits elevated security notice
    let (parsed, diags) = validate_toml(
        r#"
[terminal.ourio.automation]
enabled = true
allow_control = true
"#,
    )
    .expect("enabled + allow_control is valid with security notice");
    assert!(parsed.terminal.ourio.automation.allow_control);
    assert!(
        diags.iter().any(|d| {
            d.code == "automation_control_elevated"
                && d.severity == DiagnosticSeverity::SecurityNotice
        }),
        "expected SecurityNotice for automation.allow_control, got {diags:?}"
    );
}

#[test]
fn explain_resolves_multi_layer_precedence_and_chain() {
    let sys_patch = parse_patch_toml(
        r#"
[terminal.ourio.ui]
sidebar_width_px = 280
"#,
    )
    .expect("valid system patch");

    let user_patch = parse_patch_toml(
        r#"
[terminal.ourio.ui]
sidebar_width_px = 320
"#,
    )
    .expect("valid user patch");

    let ws_patch = parse_patch_toml(
        r#"
[terminal.ourio.ui]
sidebar_width_px = 360
"#,
    )
    .expect("valid workspace patch");

    let cli_patch = parse_patch_toml(
        r#"
[terminal.ourio.ui]
sidebar_width_px = 400
"#,
    )
    .expect("valid cli patch");

    // Deliberately pass layers out of order to prove explain sorts by precedence.
    let layers = vec![
        ConfigLayer::new(LayerKind::CliOverride, "cli:--sidebar-width", cli_patch),
        ConfigLayer::new(LayerKind::System, "system-policy.toml", sys_patch),
        ConfigLayer::new(LayerKind::Workspace, "workspace.toml", ws_patch),
        ConfigLayer::new(LayerKind::User, "user-config.toml", user_patch),
    ];

    let explanation =
        explain(&layers, "terminal.ourio.ui.sidebar_width_px").expect("known key");
    assert_eq!(explanation.winning_layer, LayerKind::CliOverride);
    assert_eq!(explanation.default_value, SettingValue::Integer(240));
    assert_eq!(explanation.effective_value, SettingValue::Integer(400));

    let chain_layers: Vec<LayerKind> = explanation
        .overridden_chain
        .iter()
        .map(|c| c.layer)
        .collect();
    assert_eq!(
        chain_layers,
        vec![
            LayerKind::BuiltinDefault,
            LayerKind::System,
            LayerKind::User,
            LayerKind::Workspace,
            LayerKind::CliOverride,
        ]
    );

    // resolve_layers agrees with explain's winning value.
    let resolved = resolve_layers(&layers);
    assert_eq!(resolved.terminal.ourio.ui.sidebar_width_px, 400);

    // Unknown key returns UnknownKey error.
    let err = explain(&layers, "terminal.ourio.does.not.exist").unwrap_err();
    assert!(matches!(err, SettingsError::UnknownKey(_)));
}

#[test]
fn preview_is_non_mutating_and_renders_deterministic_diff_and_toml() {
    let current = OurioSettings::default();
    let snapshot = current.clone();

    let patch_toml = r#"
[terminal.ourio.zellij]
osc52_read = true
render_mode = "phase2-renderframe"

[terminal.ourio.atuin]
history_scope = "combined"
"#;

    let result = preview_toml(&current, patch_toml).expect("valid preview");
    assert_eq!(
        current, snapshot,
        "preview must not mutate current settings"
    );

    // Changes are deterministically sorted by key.
    let keys: Vec<&str> = result.changes.iter().map(|c| c.key.as_str()).collect();
    assert_eq!(
        keys,
        vec![
            "terminal.ourio.atuin.history_scope",
            "terminal.ourio.zellij.osc52_read",
            "terminal.ourio.zellij.render_mode",
        ]
    );

    // Check osc52_read has Elevated security impact.
    let osc52_change = result
        .changes
        .iter()
        .find(|c| c.key == "terminal.ourio.zellij.osc52_read")
        .expect("osc52_read change present");
    assert_eq!(osc52_change.old_value, SettingValue::Bool(false));
    assert_eq!(osc52_change.new_value, SettingValue::Bool(true));
    assert_eq!(osc52_change.security_impact, SecurityImpact::Elevated);

    // Check render_mode requires restart.
    let render_change = result
        .changes
        .iter()
        .find(|c| c.key == "terminal.ourio.zellij.render_mode")
        .expect("render_mode change present");
    assert!(render_change.requires_restart);

    // Rendered TOML parses back cleanly to the exact merged config.
    let reparsed =
        parse_settings_toml(&result.rendered_toml).expect("rendered TOML must parse");
    assert_eq!(
        reparsed.terminal.ourio.zellij.render_mode,
        ZellijRenderMode::Phase2Renderframe
    );
    assert!(reparsed.terminal.ourio.zellij.osc52_read);
    assert_eq!(
        reparsed.terminal.ourio.atuin.history_scope,
        AtuinHistoryScope::Combined
    );

    // Deterministic repeated preview produces byte-identical TOML.
    let patch: OurioSettingsPatch = parse_patch_toml(patch_toml).expect("valid patch");
    let second = preview(&current, &patch).expect("second preview");
    assert_eq!(result.rendered_toml, second.rendered_toml);

    // Invalid proposed patch is rejected without writing anything.
    let bad_patch = r#"
[terminal.ourio.automation]
allow_control = true
"#;
    let err = preview_toml(&current, bad_patch).unwrap_err();
    assert!(matches!(err, SettingsError::Validation(_)));
}

#[test]
fn privacy_exports_never_leak_secrets_or_personal_paths() {
    let personal_prefix = ["/", "home", "/example-user/"].concat();
    let secret_value = "ourio_secret_token_do_not_export_98765";

    // 1. Schema export must never contain personal path prefixes or secret values.
    let exported_schema = schema();
    let schema_debug = format!("{exported_schema:?}");
    assert!(
        !schema_debug.contains(&personal_prefix),
        "schema must not contain personal paths"
    );
    let token_desc = exported_schema
        .settings
        .iter()
        .find(|d| d.key == "terminal.ourio.atuin.sync_token")
        .expect("sync_token must be registered");
    assert!(token_desc.sensitive, "sync_token must be marked sensitive");

    // 2. Explain export must redact sensitive values and personal home paths.
    let user_shell = format!("{personal_prefix}bin/fish");
    let user_source = format!("{personal_prefix}.config/ourio/config.toml");
    let patch_toml = format!(
        "[terminal.ourio.stack]\nshell = \"{user_shell}\"\n\n[terminal.ourio.atuin]\nsync_token = \"{secret_value}\"\n"
    );
    let patch = parse_patch_toml(&patch_toml).expect("valid patch");
    let layers = vec![ConfigLayer::new(
        LayerKind::User,
        user_source,
        patch.clone(),
    )];

    let token_explain =
        explain(&layers, "terminal.ourio.atuin.sync_token").expect("explain sync_token");
    assert_eq!(token_explain.effective_value, SettingValue::Redacted);
    let token_explain_debug = format!("{token_explain:?}");
    assert!(
        !token_explain_debug.contains(secret_value),
        "explain output must never leak secret values"
    );
    assert!(
        !token_explain_debug.contains(&personal_prefix),
        "explain layer sources must redact personal home paths"
    );

    let shell_explain =
        explain(&layers, "terminal.ourio.stack.shell").expect("explain shell");
    let shell_explain_debug = format!("{shell_explain:?}");
    assert!(
        !shell_explain_debug.contains(&personal_prefix),
        "explain values must redact personal home paths"
    );

    // 3. Preview export must never leak secret values in diff or rendered TOML.
    let current = OurioSettings::default();
    let preview_res = preview(&current, &patch).expect("valid preview");
    let preview_debug = format!("{preview_res:?}");
    assert!(
        !preview_debug.contains(secret_value),
        "preview diff and rendered TOML must never leak secret values"
    );
}
