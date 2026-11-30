//! Regression tests for round-1 review findings F1–F9.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use ourio_widgets::{
    AllowedCommand, AudioSink, AudioState, BackendKind, BluetoothDevice, BluetoothState,
    CommandAllowlist, CommandOverrides, CommandOverridesPatch, CommandRejectReason,
    ConfigLayerKind, CustomWidgetConfig, DiagnosticSeverity, PatchField, WidgetAccessPolicy,
    WidgetConfigLayer, WidgetError, WidgetExtraState, WidgetSnapshot, WidgetSurface, WidgetsConfig,
    WidgetsConfigPatch, execute_custom_widget, explain_widget_setting, parse_widgets_patch_toml,
    parse_widgets_toml, preview_widgets_config, render_widgets, sanitize_display_text,
    validate_widgets_config, widget_descriptor_for,
};
use tempfile::tempdir;

fn make_stub(dir: &Path, name: &str, script: &str) -> PathBuf {
    use std::io::Write;
    let tmp_path = dir.join(format!(".{name}.tmp"));
    let final_path = dir.join(name);
    {
        let mut file = fs::File::create(&tmp_path).expect("create temp stub");
        file.write_all(script.as_bytes()).expect("write stub");
        file.sync_all().expect("sync stub");
    }
    let mut perms = fs::metadata(&tmp_path).expect("metadata").permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&tmp_path, perms).expect("chmod +x");
    fs::rename(&tmp_path, &final_path).expect("rename stub");
    final_path
}

#[test]
fn f1_sanitize_handles_ecma48_c1_dcs_sos_pm_apc_nf_and_zero_width() {
    // Embedded ESC inside CSI must break cleanly and parse the second ESC
    assert_eq!(sanitize_display_text("\x1b[31\x1b[32mGreen", 64), "Green");
    // 8-bit C1 CSI (\u{9B})
    assert_eq!(sanitize_display_text("\u{9B}31mRed\u{9B}0m", 64), "Red");
    // DCS (\x1bP ... \x1b\\) and 8-bit DCS (\u{90} ... \u{9C})
    assert_eq!(sanitize_display_text("A\x1bP1$r0m\x1b\\B", 64), "AB");
    assert_eq!(sanitize_display_text("A\u{90}payload\u{9C}B", 64), "AB");
    // SOS, PM, APC terminated by ST, BEL, CAN, SUB, or aborted by unexpected ESC
    assert_eq!(sanitize_display_text("A\x1bXsecret\x1b\\B", 64), "AB");
    assert_eq!(sanitize_display_text("A\x1b^private\x07B", 64), "AB");
    assert_eq!(sanitize_display_text("A\x1b_apc\x18B", 64), "AB");
    assert_eq!(sanitize_display_text("A\u{9E}pm\x1aB", 64), "AB");
    assert_eq!(sanitize_display_text("A\u{9F}apc\u{9C}B", 64), "AB");
    assert_eq!(
        sanitize_display_text("A\x1b]0;unterminated\x1b[31mB", 64),
        "AB"
    );
    // nF sequence (ESC 0x20..=0x2F* 0x30..=0x7E), e.g. ESC ( B
    assert_eq!(
        sanitize_display_text("\x1b(BHello\x1b)0World", 64),
        "HelloWorld"
    );
    // Zero-width / invisible Cf / filler codepoints
    assert_eq!(
        sanitize_display_text("\u{200B}\u{FEFF}\u{2060}\u{E0001}\u{3164}", 64),
        ""
    );

    // Zero-width custom widget label must fail validation with empty_custom_widget_label
    let mut cfg = WidgetsConfig::default();
    cfg.commands
        .extra_allowed_programs
        .push("/usr/bin/pactl".to_owned());
    cfg.custom_widgets.push(CustomWidgetConfig {
        id: "zw-widget".to_owned(),
        label: "\u{200B}\u{FEFF}\u{2060}".to_owned(),
        program: "/usr/bin/pactl".to_owned(),
        args: Vec::new(),
        refresh_interval_secs: 10,
        timeout_ms: 1000,
        max_output_bytes: 512,
        surface: WidgetSurface::StatusBar,
        visible: true,
        order: 90,
        theme_token: None,
    });
    let err = validate_widgets_config(&cfg).expect_err("zero-width label must fail");
    match err {
        WidgetError::ConfigValidation(diags) => {
            assert!(
                diags.iter().any(|d| d.code == "empty_custom_widget_label"),
                "expected empty_custom_widget_label, got {diags:?}"
            );
        }
        other => panic!("expected ConfigValidation, got {other:?}"),
    }
}

#[test]
fn f2_custom_widgets_cannot_use_default_builtin_programs_without_explicit_allowlist() {
    let mut cfg = WidgetsConfig::default();
    cfg.custom_widgets.push(CustomWidgetConfig {
        id: "steal-wifi".to_owned(),
        label: "WiFi".to_owned(),
        program: "nmcli".to_owned(),
        args: vec!["--show-secrets".to_owned()],
        refresh_interval_secs: 10,
        timeout_ms: 1000,
        max_output_bytes: 1024,
        surface: WidgetSurface::StatusBar,
        visible: true,
        order: 90,
        theme_token: None,
    });
    let err = validate_widgets_config(&cfg)
        .expect_err("custom widget must not inherit DEFAULT_ALLOWED_PROGRAMS");
    match err {
        WidgetError::ConfigValidation(diags) => {
            assert!(
                diags
                    .iter()
                    .any(|d| d.code == "custom_widget_command_rejected"),
                "expected custom_widget_command_rejected, got {diags:?}"
            );
        }
        other => panic!("expected ConfigValidation, got {other:?}"),
    }
}

#[test]
fn f2_render_widgets_suppresses_custom_widgets_when_locked() {
    let snap = WidgetSnapshot::empty(BackendKind::CommandFallback);
    let extra = WidgetExtraState::default();
    let mut cfg = WidgetsConfig::default();
    cfg.custom_widgets.push(CustomWidgetConfig {
        id: "secret-ticker".to_owned(),
        label: "Secret".to_owned(),
        program: "/usr/bin/pactl".to_owned(),
        args: Vec::new(),
        refresh_interval_secs: 10,
        timeout_ms: 1000,
        max_output_bytes: 512,
        surface: WidgetSurface::Both,
        visible: true,
        order: 90,
        theme_token: None,
    });

    let locked = render_widgets(&snap, &extra, &cfg, WidgetAccessPolicy::Locked);
    assert!(
        !locked.sidebar.iter().any(|p| p.id == "secret-ticker"),
        "custom widget panel must be suppressed when locked"
    );
    assert!(
        !locked.status_bar.iter().any(|s| s.id == "secret-ticker"),
        "custom widget status-bar slot must be suppressed when locked"
    );
}

#[test]
fn f2_forbidden_program_list_blocks_loaders_privilege_and_wrapper_tools() {
    let forbidden = [
        "ld-linux-x86-64.so.2",
        "ld-musl-x86_64.so.1",
        "ld-2.39.so",
        "systemd-run",
        "run0",
        "bwrap",
        "unshare",
        "nsenter",
        "chroot",
        "sudo",
        "sudo-rs",
        "pkexec",
        "su",
        "doas",
        "script",
        "watch",
        "flock",
        "/usr/bin/sudo",
        "/usr/lib64/ld-linux-x86-64.so.2",
    ];
    let allowlist = CommandAllowlist::from_programs(forbidden);
    for prog in forbidden {
        let err = AllowedCommand::new(&allowlist, prog, Vec::<&str>::new())
            .expect_err("forbidden loader/priv-esc/wrapper must be rejected");
        assert!(
            matches!(
                err,
                WidgetError::CommandRejected {
                    reason: CommandRejectReason::ShellWrapper
                }
            ),
            "expected ShellWrapper for {prog}, got {err:?}"
        );
    }
}

#[test]
fn f3_extra_allowed_programs_is_in_schema_explain_and_preview() {
    let desc = widget_descriptor_for("terminal.ourio.widgets.commands.extra_allowed_programs")
        .expect("extra_allowed_programs must be registered in widget_schema");
    assert!(desc.requires_restart);
    assert_eq!(desc.default_value, "[]");

    let patch = parse_widgets_patch_toml(
        "[terminal.ourio.widgets.commands]\nextra_allowed_programs = [\"/usr/bin/pactl\"]\n",
    )
    .expect("valid patch");
    let layers = vec![WidgetConfigLayer::new(
        ConfigLayerKind::User,
        "user.toml",
        patch,
    )];
    let exp = explain_widget_setting(
        &layers,
        "terminal.ourio.widgets.commands.extra_allowed_programs",
    )
    .expect("explain extra_allowed_programs");
    assert_eq!(exp.winning_layer, ConfigLayerKind::User);
    assert_eq!(exp.effective_value, "[\"/usr/bin/pactl\"]");

    let preview = preview_widgets_config(
        &WidgetsConfig::default(),
        "[terminal.ourio.widgets.commands]\nextra_allowed_programs = [\"/usr/bin/pactl\"]\n",
    )
    .expect("preview extra_allowed_programs");
    assert!(preview.changes.iter().any(|c| {
        c.key == "terminal.ourio.widgets.commands.extra_allowed_programs" && c.requires_restart
    }));
}

#[test]
fn f4_command_overrides_to_fallback_components_enforces_bounds() {
    let bad_timeout = CommandOverrides {
        timeout_ms: 0,
        ..CommandOverrides::default()
    };
    assert!(matches!(
        bad_timeout.to_fallback_components(),
        Err(WidgetError::CommandRejected {
            reason: CommandRejectReason::InvalidOperand
        })
    ));

    let huge_output = CommandOverrides {
        max_output_bytes: 10 * 1024 * 1024,
        ..CommandOverrides::default()
    };
    assert!(matches!(
        huge_output.to_fallback_components(),
        Err(WidgetError::CommandRejected {
            reason: CommandRejectReason::InvalidOperand
        })
    ));
}

#[test]
fn f5_redacts_home_paths_in_explain_preview_and_config_parse_errors() {
    let alice_home = concat!("/", "home/alice");
    let bob_home = concat!("/", "var/home/bob");
    let carol_home = concat!("/", "Users/carol");
    let root_home = concat!("/", "root");
    let patch_toml = format!(
        "[terminal.ourio.widgets.commands]\nextra_allowed_programs = [\"{alice_home}/bin/my-widget\", \"{bob_home}/bin/tool\", \"{carol_home}/bin/x\", \"{root_home}/bin/y\"]\n"
    );
    let patch = parse_widgets_patch_toml(&patch_toml).expect("valid patch");
    let user_src = format!("file://{alice_home}/.config/ourio/widgets.toml");
    let layers = vec![WidgetConfigLayer::new(
        ConfigLayerKind::User,
        user_src,
        patch,
    )];
    let exp = explain_widget_setting(
        &layers,
        "terminal.ourio.widgets.commands.extra_allowed_programs",
    )
    .expect("explain");
    assert!(!exp.effective_value.contains("alice"));
    assert!(!exp.effective_value.contains("bob"));
    assert!(!exp.effective_value.contains("carol"));
    assert!(!exp.effective_value.contains(root_home));
    assert!(!exp.overridden_chain[1].source.contains("alice"));
    assert!(!exp.overridden_chain[1].source.contains("file://"));

    let preview_toml = format!(
        "[terminal.ourio.widgets.commands]\nextra_allowed_programs = [\"{alice_home}/bin/my-widget\"]\n"
    );
    let preview =
        preview_widgets_config(&WidgetsConfig::default(), &preview_toml).expect("preview");
    assert!(!preview.rendered_toml.contains(alice_home));
    assert!(
        preview
            .changes
            .iter()
            .all(|c| !c.new_value.contains(alice_home))
    );

    let bad_toml = format!("[terminal.ourio.widgets]\n\"{alice_home}/\x1b[31mbad\" = true\n");
    let parse_err = parse_widgets_toml(&bad_toml).expect_err("unknown key must fail");
    let msg = parse_err.to_string();
    assert!(!msg.contains(alice_home), "leaked home path: {msg}");
    assert!(!msg.contains('\x1b'), "leaked ANSI escape: {msg:?}");
}

#[test]
fn f6_layout_default_value_matches_json_serialized_default_layout() {
    let desc = widget_descriptor_for("terminal.ourio.widgets.layout").expect("layout descriptor");
    let expected = serde_json::to_string(&WidgetsConfig::default().layout).expect("json");
    assert_eq!(desc.default_value, expected);
}

#[test]
fn f7_skips_malformed_controls_caps_custom_widgets_and_clears_click_action_when_locked() {
    let mut snap = WidgetSnapshot::empty(BackendKind::CommandFallback);
    snap.audio = Some(AudioState {
        volume_percent: 50,
        muted: false,
        sink_name: Some("DAC".to_owned()),
    });
    snap.bluetooth = Some(BluetoothState {
        powered: true,
        devices: vec![
            BluetoothDevice {
                address: "--inject".to_owned(),
                name: "BadBT".to_owned(),
                connected: false,
                battery_percent: None,
            },
            BluetoothDevice {
                address: "AA:BB:CC:DD:EE:FF".to_owned(),
                name: "GoodBT".to_owned(),
                connected: true,
                battery_percent: None,
            },
        ],
    });
    let extra = WidgetExtraState {
        audio_sinks: vec![
            AudioSink {
                id: "--help".to_owned(),
                name: "BadSink".to_owned(),
                active: false,
            },
            AudioSink {
                id: "42".to_owned(),
                name: "GoodSink".to_owned(),
                active: false,
            },
        ],
        ..WidgetExtraState::default()
    };

    let mut cfg = WidgetsConfig {
        max_custom_widgets: 2,
        ..WidgetsConfig::default()
    };
    for i in 0..5 {
        cfg.custom_widgets.push(CustomWidgetConfig {
            id: format!("custom-{i}"),
            label: format!("Custom {i}"),
            program: "/usr/bin/pactl".to_owned(),
            args: Vec::new(),
            refresh_interval_secs: 10,
            timeout_ms: 1000,
            max_output_bytes: 512,
            surface: WidgetSurface::Both,
            visible: true,
            order: 100 + i,
            theme_token: None,
        });
    }

    let unlocked = render_widgets(&snap, &extra, &cfg, WidgetAccessPolicy::Unlocked);
    let audio_panel = unlocked
        .sidebar
        .iter()
        .find(|p| p.id == "audio")
        .expect("audio");
    assert!(
        !audio_panel.controls.iter().any(|c| c.id.contains("--help")),
        "malformed sink.id must not produce a control"
    );
    let bt_panel = unlocked
        .sidebar
        .iter()
        .find(|p| p.id == "bluetooth")
        .expect("bt");
    assert!(
        !bt_panel.controls.iter().any(|c| c.id.contains("--inject")),
        "malformed dev.address must not produce a control"
    );

    let custom_count = unlocked
        .sidebar
        .iter()
        .filter(|p| p.id.starts_with("custom-"))
        .count();
    assert_eq!(custom_count, 2, "custom widgets must be capped");

    let locked = render_widgets(&snap, &extra, &cfg, WidgetAccessPolicy::Locked);
    for slot in &locked.status_bar {
        if !slot.interactive {
            assert!(
                slot.click_action.is_none(),
                "non-interactive slot {} must have click_action = None",
                slot.id
            );
        }
    }
}

#[test]
fn f8_public_allowed_command_rejects_unit_separator_and_bidi_controls() {
    let allowlist = CommandAllowlist::default();
    assert!(matches!(
        AllowedCommand::new(&allowlist, "playerctl", ["foo\x1fbar"]),
        Err(WidgetError::CommandRejected {
            reason: CommandRejectReason::ArgControlCharacter
        })
    ));
    assert!(matches!(
        AllowedCommand::new(&allowlist, "playerctl", ["foo\u{202E}bar"]),
        Err(WidgetError::CommandRejected {
            reason: CommandRejectReason::ArgControlCharacter
        })
    ));
}

#[test]
fn f9_validate_emits_warning_diagnostics_for_elevated_overrides_and_custom_widgets() {
    let dir = tempdir().expect("tempdir");
    let stub = make_stub(dir.path(), "fake-custom", "#!/bin/sh\necho ok\n");
    let stub_str = stub.to_string_lossy().into_owned();

    let mut cfg = WidgetsConfig::default();
    cfg.commands.playerctl = Some("/usr/bin/playerctl".to_owned());
    cfg.commands.extra_allowed_programs = vec![stub_str.clone()];
    cfg.custom_widgets.push(CustomWidgetConfig {
        id: "my-custom".to_owned(),
        label: "Custom".to_owned(),
        program: stub_str,
        args: Vec::new(),
        refresh_interval_secs: 10,
        timeout_ms: 1000,
        max_output_bytes: 512,
        surface: WidgetSurface::StatusBar,
        visible: true,
        order: 90,
        theme_token: None,
    });

    let warnings = validate_widgets_config(&cfg).expect("valid config with warnings");
    assert!(
        warnings.len() >= 3,
        "expected warnings for override, extra_allowed_programs, and custom_widgets; got {warnings:?}"
    );
    assert!(
        warnings
            .iter()
            .all(|d| d.severity == DiagnosticSeverity::Warning)
    );
}

#[test]
fn f2_and_f4_execute_custom_widget_enforces_policy_and_definition_bounds_before_spawn() {
    let dir = tempdir().expect("tempdir");
    let marker = dir.path().join("ran.flag");
    let marker_str = marker.to_string_lossy().into_owned();
    let stub = make_stub(
        dir.path(),
        "fake-probe",
        &format!("#!/bin/sh\ntouch \"{marker_str}\"\necho ok\n"),
    );
    let stub_str = stub.to_string_lossy().into_owned();
    let allowlist = CommandAllowlist::from_programs([stub_str.clone()]);

    let valid_def = CustomWidgetConfig {
        id: "my-probe".to_owned(),
        label: "Probe".to_owned(),
        program: stub_str,
        args: Vec::new(),
        refresh_interval_secs: 10,
        timeout_ms: 1000,
        max_output_bytes: 512,
        surface: WidgetSurface::StatusBar,
        visible: true,
        order: 90,
        theme_token: None,
    };

    // F2: Locked policy refuses with UnlockRequired before spawn
    assert!(matches!(
        execute_custom_widget(&valid_def, &allowlist, WidgetAccessPolicy::Locked),
        Err(WidgetError::UnlockRequired { .. })
    ));

    // F4: invalid id, built-in collision, zero-width label, and invalid refresh_interval_secs
    let bad_defs = [
        CustomWidgetConfig {
            id: "../bad".to_owned(),
            ..valid_def.clone()
        },
        CustomWidgetConfig {
            id: "audio".to_owned(),
            ..valid_def.clone()
        },
        CustomWidgetConfig {
            label: "\u{200B}\u{FEFF}".to_owned(),
            ..valid_def.clone()
        },
        CustomWidgetConfig {
            refresh_interval_secs: 0,
            ..valid_def.clone()
        },
        CustomWidgetConfig {
            refresh_interval_secs: 9999,
            ..valid_def
        },
    ];
    for def in &bad_defs {
        assert!(
            matches!(
                execute_custom_widget(def, &allowlist, WidgetAccessPolicy::Unlocked),
                Err(WidgetError::CommandRejected {
                    reason: CommandRejectReason::InvalidOperand
                })
            ),
            "expected InvalidOperand for {def:?}"
        );
    }
    assert!(
        !marker.exists(),
        "stub must never be spawned when policy or definition validation fails"
    );
}

#[test]
fn f6_patch_field_and_theme_token_support_explicit_clearing() {
    let mut cfg = WidgetsConfig::default();
    cfg.commands.playerctl = Some("/usr/bin/playerctl".to_owned());

    // Explicit clear via TOML empty string
    let clear_patch =
        parse_widgets_patch_toml("[terminal.ourio.widgets.commands]\nplayerctl = \"\"\n")
            .expect("clear patch");
    assert_eq!(
        clear_patch.commands.as_ref().map(|c| &c.playerctl),
        Some(&PatchField::Clear)
    );
    cfg.apply_patch(&clear_patch);
    assert_eq!(cfg.commands.playerctl, None);

    // Explicit clear via Rust PatchField::Clear and explain provenance
    let set_patch = WidgetsConfigPatch {
        commands: Some(CommandOverridesPatch {
            wpctl: PatchField::Set("/usr/bin/wpctl".to_owned()),
            ..CommandOverridesPatch::default()
        }),
        ..WidgetsConfigPatch::default()
    };
    let clear_wpctl = WidgetsConfigPatch {
        commands: Some(CommandOverridesPatch {
            wpctl: PatchField::Clear,
            ..CommandOverridesPatch::default()
        }),
        ..WidgetsConfigPatch::default()
    };
    let layers = vec![
        WidgetConfigLayer::new(
            ConfigLayerKind::System,
            "/etc/ourio/widgets.toml",
            set_patch,
        ),
        WidgetConfigLayer::new(
            ConfigLayerKind::User,
            "~/.config/ourio/widgets.toml",
            clear_wpctl,
        ),
    ];
    let exp = explain_widget_setting(&layers, "terminal.ourio.widgets.commands.wpctl")
        .expect("explain cleared wpctl");
    assert_eq!(exp.winning_layer, ConfigLayerKind::User);
    assert_eq!(exp.effective_value, "null");

    // Explicit theme_token clearing via TOML empty string
    let layout_toml = r#"
[[terminal.ourio.widgets.layout]]
id = "audio"
visible = true
surface = "both"
order = 20
theme_token = ""
"#;
    let parsed = parse_widgets_toml(layout_toml).expect("parse layout with cleared theme_token");
    assert_eq!(parsed.layout[0].theme_token, None);
}
