//! Regression tests for Ourio #40 fix round 2 (R2-F2, R2-F3, R2-S1, R2-S2).

use ourio_settings_adapter::{
    ConfigLayer, DiagnosticSeverity, LayerKind, LinksSettings, OurioSettings,
    OurioSettingsPatch, SettingValue, SettingsError, descriptor_for, explain,
    parse_patch_toml, preview, validate, validate_toml,
};

#[test]
fn r2_f2_explain_redacts_file_uris_quoted_and_delimited_paths() {
    let localhost_uri = [
        "file://localhost/",
        "home",
        "/example-user/.config/ourio/config.toml",
    ]
    .concat();
    let win_uri = ["file:///C:/", "Users", "/example-user/config.toml"].concat();
    let win_lower_uri = ["file:///C:/", "users", "/example-user/config.toml"].concat();
    let colon_delimited =
        ["\"", "/", "home", "/example-user:/etc/ourio/config.toml\""].concat();
    let bracketed_root = ["[", "/", "root", "]"].concat();

    let patch = parse_patch_toml("[terminal.ourio.ui]\nsidebar_width_px = 300\n")
        .expect("valid patch");

    for (source, expected) in [
        (localhost_uri, "file://localhost~/.config/ourio/config.toml"),
        (win_uri, "file://~/config.toml"),
        (win_lower_uri, "file://~/config.toml"),
        (colon_delimited, "\"~:/etc/ourio/config.toml\""),
        (bracketed_root, "[~]"),
    ] {
        let layers = vec![ConfigLayer::new(LayerKind::User, source, patch.clone())];
        let exp = explain(&layers, "terminal.ourio.ui.sidebar_width_px")
            .expect("explain sidebar_width_px");
        let sanitized_source = &exp
            .overridden_chain
            .last()
            .expect("user layer contribution")
            .source;
        assert_eq!(sanitized_source, expected);
        assert!(
            !sanitized_source.contains("example-user"),
            "personal user segment leaked in {sanitized_source}"
        );
        assert!(
            !sanitized_source.contains("C:~"),
            "mangled Windows file URI in {sanitized_source}"
        );
    }
}

#[test]
fn r2_f3_rejects_bare_home_directory_roots_as_shell() {
    let bare_home_roots = [
        "~".to_owned(),
        ["/", "root"].concat(),
        ["/", "home", "/example-user"].concat(),
        ["/", "var/", "home", "/example-user"].concat(),
        ["/", "Users", "/example-user"].concat(),
        ["/", "users", "/example-user"].concat(),
        ["C:/", "Users", "/example-user"].concat(),
    ];

    for bad_shell in bare_home_roots {
        let mut cfg = OurioSettings::default();
        cfg.terminal.ourio.stack.shell = Some(bad_shell.clone());
        let err = validate(&cfg)
            .expect_err(&format!("bare home root {bad_shell:?} must be rejected"));
        assert!(
            matches!(
                err,
                SettingsError::Validation(ref diags)
                    if diags.iter().any(|d| d.key == "terminal.ourio.stack.shell")
            ),
            "expected stack.shell validation error for {bad_shell:?}, got {err:?}"
        );

        let patch_toml = format!("[terminal.ourio.stack]\nshell = \"{bad_shell}\"\n");
        let patch = parse_patch_toml(&patch_toml).expect("valid patch syntax");
        assert!(
            preview(&OurioSettings::default(), &patch).is_err(),
            "preview must reject bare home root {bad_shell:?}"
        );
    }

    // Valid executables beneath home directories still pass and round-trip validate_toml.
    for valid_shell in [
        ["/", "home", "/example-user/bin/fish"].concat(),
        ["/", "root", "/bin/fish"].concat(),
        "~/bin/fish".to_owned(),
    ] {
        let patch_toml = format!("[terminal.ourio.stack]\nshell = \"{valid_shell}\"\n");
        let patch = parse_patch_toml(&patch_toml).expect("valid patch syntax");
        let res = preview(&OurioSettings::default(), &patch)
            .expect("valid shell beneath home directory");
        assert!(
            validate_toml(&res.rendered_toml).is_ok(),
            "rendered_toml must round-trip validate_toml for {valid_shell:?}: {}",
            res.rendered_toml
        );
    }
}

#[test]
fn r2_s1_links_max_uri_bytes_default_aligned_to_512() {
    assert_eq!(LinksSettings::default().max_uri_bytes, 512);
    let desc = descriptor_for("terminal.ourio.links.max_uri_bytes")
        .expect("links.max_uri_bytes descriptor");
    assert_eq!(desc.default_value, SettingValue::Integer(512));

    let current = OurioSettings::default();
    let res = preview(&current, &OurioSettingsPatch::default()).expect("default preview");
    assert!(
        res.rendered_toml.contains("max_uri_bytes = 512"),
        "rendered default TOML should contain max_uri_bytes = 512: {}",
        res.rendered_toml
    );
}

#[test]
fn r2_s2_atuin_update_check_output_and_threads_diagnostics() {
    // Under local_only_lock = true, enabling update_check, output_enabled, and
    // threads_enabled emits SecurityNotice / Warning diagnostics.
    let mut locked = OurioSettings::default();
    locked.terminal.ourio.atuin.update_check = true;
    locked.terminal.ourio.atuin.output_enabled = true;
    locked.terminal.ourio.atuin.threads_enabled = true;

    let locked_diags = validate(&locked)
        .expect("update_check/output/threads under local_only_lock are non-fatal");
    assert!(
        locked_diags.iter().any(|d| {
            d.key == "terminal.ourio.atuin.update_check"
                && d.severity == DiagnosticSeverity::SecurityNotice
        }),
        "expected SecurityNotice for update_check under local_only_lock, got {locked_diags:?}"
    );
    assert!(
        locked_diags.iter().any(|d| {
            d.key == "terminal.ourio.atuin.output_enabled"
                && matches!(
                    d.severity,
                    DiagnosticSeverity::Warning | DiagnosticSeverity::SecurityNotice
                )
        }),
        "expected Warning/SecurityNotice for output_enabled under local_only_lock, got {locked_diags:?}"
    );
    assert!(
        locked_diags.iter().any(|d| {
            d.key == "terminal.ourio.atuin.threads_enabled"
                && matches!(
                    d.severity,
                    DiagnosticSeverity::Warning | DiagnosticSeverity::SecurityNotice
                )
        }),
        "expected Warning/SecurityNotice for threads_enabled under local_only_lock, got {locked_diags:?}"
    );

    // When local_only_lock = false, update_check = true still emits SecurityNotice.
    let mut unlocked = OurioSettings::default();
    unlocked.terminal.ourio.atuin.local_only_lock = false;
    unlocked.terminal.ourio.atuin.update_check = true;

    let unlocked_diags =
        validate(&unlocked).expect("unlocked with update_check validates");
    assert!(
        unlocked_diags.iter().any(|d| {
            d.key == "terminal.ourio.atuin.update_check"
                && d.severity == DiagnosticSeverity::SecurityNotice
        }),
        "expected SecurityNotice for update_check when unlocked, got {unlocked_diags:?}"
    );
}
