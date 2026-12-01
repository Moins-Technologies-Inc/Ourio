//! Integration tests for widget TOML configuration, non-Ouro command overrides,
//! custom widget safety bounds, and Terminal > Ourio > Widgets management schema
//! (`validate`, `explain`, `preview`).

use ourio_widgets::{
    CommandOverrides, ConfigLayerKind, CustomWidgetConfig, DiagnosticSeverity, WIDGETS_BREADCRUMB,
    WidgetConfigLayer, WidgetError, WidgetSurface, WidgetsConfig, explain_widget_setting,
    parse_widgets_patch_toml, parse_widgets_toml, preview_widgets_config, render_widgets_toml,
    validate_widgets_config, widget_descriptor_for, widget_schema,
};

#[test]
fn parses_and_roundtrips_terminal_ourio_widgets_toml() {
    let raw = r#"
[terminal.ourio.widgets]
enabled = true
sidebar_visible = true
status_bar_visible = true
max_custom_widgets = 4

[terminal.ourio.widgets.theme]
surface_bg = "widget.surface.bg"
surface_fg = "widget.surface.fg"
accent = "widget.accent.primary"
warning = "widget.state.warn"
critical = "widget.state.crit"
muted = "widget.state.muted"
border = "widget.border.subtle"

[[terminal.ourio.widgets.layout]]
id = "spotify-media"
visible = true
surface = "both"
order = 10

[[terminal.ourio.widgets.layout]]
id = "audio"
visible = true
surface = "both"
order = 20
theme_token = "widget.audio.accent"

[[terminal.ourio.widgets.layout]]
id = "bluetooth"
visible = true
surface = "sidebar"
order = 30

[[terminal.ourio.widgets.layout]]
id = "network"
visible = true
surface = "status-bar"
order = 40

[[terminal.ourio.widgets.layout]]
id = "battery"
visible = true
surface = "both"
order = 50

[terminal.ourio.widgets.commands]
playerctl = "/usr/bin/playerctl"
timeout_ms = 2500
max_output_bytes = 32768
extra_allowed_programs = ["/usr/bin/pactl"]

[[terminal.ourio.widgets.custom_widgets]]
id = "cpu-load"
label = "CPU Load"
program = "/usr/bin/pactl"
args = ["info"]
refresh_interval_secs = 10
timeout_ms = 1500
max_output_bytes = 2048
surface = "status-bar"
visible = true
order = 60
"#;

    let cfg = parse_widgets_toml(raw).expect("valid widgets TOML");
    let diags = validate_widgets_config(&cfg).expect("valid widgets config");
    assert!(
        !diags.is_empty()
            && diags
                .iter()
                .all(|d| d.severity == DiagnosticSeverity::Warning),
        "expected warning-only diagnostics for elevated overrides/custom widgets, got {diags:?}"
    );

    let rendered = render_widgets_toml(&cfg).expect("render TOML");
    let reparsed = parse_widgets_toml(&rendered).expect("reparse rendered TOML");
    assert_eq!(reparsed, cfg);

    // Unknown fields must be rejected strictly
    let unknown = "[terminal.ourio.widgets]\nunknown_toggle = true\n";
    assert!(matches!(
        parse_widgets_toml(unknown),
        Err(WidgetError::ConfigParse { .. })
    ));
}

#[test]
fn validates_command_overrides_and_builds_fallback_components() {
    let overrides = CommandOverrides {
        playerctl: Some("/usr/bin/playerctl".to_owned()),
        wpctl: Some("wpctl".to_owned()),
        bluetoothctl: None,
        nmcli: None,
        upower: None,
        brightnessctl: None,
        extra_allowed_programs: vec!["/usr/bin/pactl".to_owned()],
        timeout_ms: 3000,
        max_output_bytes: 16_384,
    };

    let (allowlist, runner, programs) = overrides
        .to_fallback_components()
        .expect("valid command overrides");
    assert!(allowlist.contains("/usr/bin/playerctl"));
    assert!(allowlist.contains("/usr/bin/pactl"));
    assert_eq!(programs.playerctl, "/usr/bin/playerctl");
    assert_eq!(programs.wpctl, "wpctl");
    assert_eq!(runner.limits().timeout.as_millis(), 3000);
    assert_eq!(runner.limits().max_output_bytes, 16_384);

    // Shell wrapper override rejected
    let mut bad_cfg = WidgetsConfig::default();
    bad_cfg.commands.playerctl = Some("/bin/bash".to_owned());
    let err = validate_widgets_config(&bad_cfg).unwrap_err();
    assert!(matches!(err, WidgetError::ConfigValidation(_)));

    // Relative path override rejected
    let mut rel_cfg = WidgetsConfig::default();
    rel_cfg.commands.wpctl = Some("./wpctl".to_owned());
    assert!(matches!(
        validate_widgets_config(&rel_cfg),
        Err(WidgetError::ConfigValidation(_))
    ));

    // Path traversal override rejected
    let mut trav_cfg = WidgetsConfig::default();
    trav_cfg.commands.nmcli = Some("/usr/bin/../bin/nmcli".to_owned());
    assert!(matches!(
        validate_widgets_config(&trav_cfg),
        Err(WidgetError::ConfigValidation(_))
    ));

    // Zero or excessive timeout/output limits rejected
    let mut zero_timeout = WidgetsConfig::default();
    zero_timeout.commands.timeout_ms = 0;
    assert!(matches!(
        validate_widgets_config(&zero_timeout),
        Err(WidgetError::ConfigValidation(_))
    ));

    let mut huge_output = WidgetsConfig::default();
    huge_output.commands.max_output_bytes = 10_000_000;
    assert!(matches!(
        validate_widgets_config(&huge_output),
        Err(WidgetError::ConfigValidation(_))
    ));
}

#[test]
fn enforces_custom_widget_safety_bounds_and_layout_integrity() {
    // Collision with built-in widget ID rejected
    let mut cfg = WidgetsConfig::default();
    cfg.custom_widgets.push(CustomWidgetConfig {
        id: "audio".to_owned(),
        label: "Fake Audio".to_owned(),
        program: "upower".to_owned(),
        args: Vec::new(),
        refresh_interval_secs: 10,
        timeout_ms: 1000,
        max_output_bytes: 512,
        surface: WidgetSurface::StatusBar,
        visible: true,
        order: 99,
        theme_token: None,
    });
    assert!(matches!(
        validate_widgets_config(&cfg),
        Err(WidgetError::ConfigValidation(_))
    ));

    // Unallowlisted program rejected
    let mut unlisted = WidgetsConfig::default();
    unlisted.custom_widgets.push(CustomWidgetConfig {
        id: "my-custom".to_owned(),
        label: "Custom".to_owned(),
        program: "/usr/bin/curl".to_owned(),
        args: Vec::new(),
        refresh_interval_secs: 10,
        timeout_ms: 1000,
        max_output_bytes: 512,
        surface: WidgetSurface::StatusBar,
        visible: true,
        order: 99,
        theme_token: None,
    });
    assert!(matches!(
        validate_widgets_config(&unlisted),
        Err(WidgetError::ConfigValidation(_))
    ));

    // Invalid refresh interval (0s) and excessive args (>16) rejected
    let mut bad_bounds = WidgetsConfig::default();
    bad_bounds.custom_widgets.push(CustomWidgetConfig {
        id: "bounded".to_owned(),
        label: "Bounded".to_owned(),
        program: "upower".to_owned(),
        args: (0..20).map(|i| format!("arg{i}")).collect(),
        refresh_interval_secs: 0,
        timeout_ms: 50_000,
        max_output_bytes: 100_000,
        surface: WidgetSurface::StatusBar,
        visible: true,
        order: 99,
        theme_token: None,
    });
    assert!(matches!(
        validate_widgets_config(&bad_bounds),
        Err(WidgetError::ConfigValidation(_))
    ));

    // Invalid theme token rejected
    let mut bad_theme = WidgetsConfig::default();
    bad_theme.theme.accent = "Bad Token With Spaces".to_owned();
    assert!(matches!(
        validate_widgets_config(&bad_theme),
        Err(WidgetError::ConfigValidation(_))
    ));

    // Unknown widget ID in layout rejected
    let mut bad_layout = WidgetsConfig::default();
    bad_layout.layout[0].id = "does-not-exist".to_owned();
    assert!(matches!(
        validate_widgets_config(&bad_layout),
        Err(WidgetError::ConfigValidation(_))
    ));
}

#[test]
fn management_schema_explain_and_preview_align_with_terminal_ourio_widgets() {
    let schema = widget_schema();
    assert_eq!(schema.breadcrumb, WIDGETS_BREADCRUMB);
    assert_eq!(schema.breadcrumb, "Terminal > Ourio > Widgets");
    assert!(!schema.settings.is_empty());

    let desc = widget_descriptor_for("terminal.ourio.widgets.sidebar_visible")
        .expect("descriptor for sidebar_visible");
    assert_eq!(desc.breadcrumb, "Terminal > Ourio > Widgets");
    assert!(widget_descriptor_for("terminal.ourio.widgets.nonexistent").is_none());

    // Layered explain: BuiltinDefault < System < User < Workspace
    let sys_patch = parse_widgets_patch_toml(
        "[terminal.ourio.widgets]\nsidebar_visible = false\nmax_custom_widgets = 6\n",
    )
    .expect("valid system patch");
    let user_patch = parse_widgets_patch_toml("[terminal.ourio.widgets]\nsidebar_visible = true\n")
        .expect("valid user patch");

    let layers = vec![
        WidgetConfigLayer::new(
            ConfigLayerKind::User,
            "~/.config/ourio/widgets.toml",
            user_patch,
        ),
        WidgetConfigLayer::new(
            ConfigLayerKind::System,
            "/etc/ourio/widgets.toml",
            sys_patch,
        ),
    ];

    let exp = explain_widget_setting(&layers, "terminal.ourio.widgets.sidebar_visible")
        .expect("explain sidebar_visible");
    assert_eq!(exp.winning_layer, ConfigLayerKind::User);
    assert_eq!(exp.effective_value, "true");
    assert_eq!(exp.overridden_chain.len(), 3);
    assert_eq!(
        exp.overridden_chain[0].layer,
        ConfigLayerKind::BuiltinDefault
    );
    assert_eq!(exp.overridden_chain[1].layer, ConfigLayerKind::System);
    assert_eq!(exp.overridden_chain[2].layer, ConfigLayerKind::User);

    let unknown = explain_widget_setting(&layers, "terminal.ourio.widgets.nope");
    assert!(matches!(
        unknown,
        Err(WidgetError::UnknownSettingKey { .. })
    ));

    // Non-mutating preview computes diff and deterministic TOML
    let current = WidgetsConfig::default();
    let preview = preview_widgets_config(
        &current,
        "[terminal.ourio.widgets]\nstatus_bar_visible = false\n[terminal.ourio.widgets.commands]\ntimeout_ms = 2500\n",
    )
    .expect("valid preview");

    assert!(
        current.status_bar_visible,
        "preview must not mutate current config"
    );
    assert_eq!(preview.changes.len(), 2);
    assert!(
        preview
            .changes
            .iter()
            .any(|c| c.key == "terminal.ourio.widgets.status_bar_visible")
    );
    assert!(
        preview
            .changes
            .iter()
            .any(|c| c.key == "terminal.ourio.widgets.commands.timeout_ms")
    );
    assert!(preview.rendered_toml.contains("status_bar_visible = false"));
    assert!(preview.rendered_toml.contains("timeout_ms = 2500"));

    // Invalid preview fails validation
    let bad_preview = preview_widgets_config(
        &current,
        "[terminal.ourio.widgets.commands]\nplayerctl = \"sh\"\n",
    );
    assert!(matches!(bad_preview, Err(WidgetError::ConfigValidation(_))));
}
