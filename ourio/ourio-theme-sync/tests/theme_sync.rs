//! Integration tests for palette parsing, `OuroTheme` import, Zellij KDL generation, atomic writes, and live sync.

use std::cell::RefCell;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::PathBuf;

use ourio_theme_sync::error::ThemeSyncError;
use ourio_theme_sync::ouro_theme::{import_ouro_theme_json, import_ouro_theme_toml};
use ourio_theme_sync::palette::{OurioThemePalette, Rgb8};
use ourio_theme_sync::zellij::{
    SyncOutcome, ThemeSyncCoordinator, ZellijLiveSyncRequest, ZellijSyncDispatcher,
    ZellijSyncReport, build_zellij_live_sync_args, parse_zellij_themes_kdl,
    render_zellij_theme_kdl, render_zellij_themes_kdl, write_theme_file_atomic,
};
use tempfile::TempDir;

#[derive(Default)]
struct RecordingDispatcher {
    requests: RefCell<Vec<ZellijLiveSyncRequest>>,
    fail_next: RefCell<bool>,
}

impl ZellijSyncDispatcher for RecordingDispatcher {
    fn apply_theme(
        &self,
        request: &ZellijLiveSyncRequest,
    ) -> Result<ZellijSyncReport, ThemeSyncError> {
        if *self.fail_next.borrow() {
            return Err(ThemeSyncError::DispatchFailed {
                session: request.target_sessions.first().cloned(),
                message: "simulated ipc failure".into(),
            });
        }
        self.requests.borrow_mut().push(request.clone());
        Ok(ZellijSyncReport {
            updated_sessions: request.target_sessions.clone(),
            restarted_sessions: 0,
        })
    }
}

#[test]
fn rgb8_parses_short_long_and_alpha_hex_and_rejects_invalid() {
    assert_eq!(
        Rgb8::from_hex("#171918").unwrap(),
        Rgb8::new(0x17, 0x19, 0x18)
    );
    assert_eq!(
        Rgb8::from_hex("FAF9F6").unwrap(),
        Rgb8::new(0xFA, 0xF9, 0xF6)
    );
    assert_eq!(Rgb8::from_hex("#f0a").unwrap(), Rgb8::new(0xFF, 0x00, 0xAA));
    assert_eq!(
        Rgb8::from_hex("#171918E6").unwrap(),
        Rgb8::new(0x17, 0x19, 0x18)
    );
    assert_eq!(Rgb8::new(0x17, 0x19, 0x18).to_hex(), "#171918");
    assert_eq!(Rgb8::new(0x17, 0x19, 0x18).to_zellij_rgb(), "23 25 24");

    assert!(matches!(
        Rgb8::from_hex("#12345"),
        Err(ThemeSyncError::InvalidHexColor { .. })
    ));
    assert!(matches!(
        Rgb8::from_hex("#zzzzzz"),
        Err(ThemeSyncError::InvalidHexColor { .. })
    ));
}

#[test]
fn palette_rejects_unsafe_theme_names() {
    for bad in [
        "",
        "my theme",
        "a/b",
        "../escape",
        "bad\"quote",
        "bad{brace}",
    ] {
        let mut p = OurioThemePalette::moinstech_dark();
        p.name = bad.to_owned();
        assert!(
            matches!(p.validate(), Err(ThemeSyncError::InvalidThemeName { .. })),
            "expected invalid theme name for {bad:?}"
        );
    }
}

#[test]
fn golden_zellij_kdl_theme_output_and_lossless_round_trip() {
    let palette = OurioThemePalette::moinstech_dark();
    let kdl = render_zellij_theme_kdl(&palette).expect("render moinstech_dark KDL");

    let expected = "\
themes {
    moinstech-dark {
        fg 250 249 246
        bg 23 25 24
        black 23 25 24
        red 231 130 132
        green 143 214 148
        yellow 255 212 121
        blue 140 180 232
        magenta 200 164 212
        cyan 128 203 196
        white 217 218 212
        orange 255 221 0
    }
}
";
    assert_eq!(kdl, expected);

    let parsed = parse_zellij_themes_kdl(&kdl).expect("parse generated KDL");
    assert_eq!(parsed.len(), 1);
    let rec = &parsed[0];
    assert_eq!(rec.name, "moinstech-dark");
    assert_eq!(rec.fg, palette.fg);
    assert_eq!(rec.bg, palette.bg);
    assert_eq!(rec.black, palette.ansi[0]);
    assert_eq!(rec.red, palette.ansi[1]);
    assert_eq!(rec.green, palette.ansi[2]);
    assert_eq!(rec.yellow, palette.ansi[3]);
    assert_eq!(rec.blue, palette.ansi[4]);
    assert_eq!(rec.magenta, palette.ansi[5]);
    assert_eq!(rec.cyan, palette.ansi[6]);
    assert_eq!(rec.white, palette.ansi[7]);
    assert_eq!(rec.orange, palette.accent);
}

#[test]
fn multi_theme_zellij_kdl_renders_all_themes_deterministically() {
    let p1 = OurioThemePalette::moinstech_dark();
    let mut p2 = OurioThemePalette::moinstech_dark();
    p2.name = "custom-high-contrast".to_owned();
    p2.bg = Rgb8::new(0, 0, 0);
    p2.fg = Rgb8::new(255, 255, 255);

    let kdl = render_zellij_themes_kdl(&[&p1, &p2]).expect("render multi-theme KDL");
    let parsed = parse_zellij_themes_kdl(&kdl).expect("parse multi-theme KDL");
    assert_eq!(parsed.len(), 2);
    assert_eq!(parsed[0].name, "moinstech-dark");
    assert_eq!(parsed[1].name, "custom-high-contrast");
    assert_eq!(parsed[1].bg, Rgb8::new(0, 0, 0));
    assert_eq!(parsed[1].fg, Rgb8::new(255, 255, 255));
}

#[test]
fn ouro_theme_toml_import_resolves_palette_refs_and_alpha_suffixes() {
    let toml_input = r##"
[theme]
name = "moinstech-night"

[palette]
ink = "#171918"
canvas = "#FAF9F6"
divider = "#D9DAD4"
accent = "#FFDD00"
raised = "#33312D"

[color]
panel = "ink / 0.90"
text = "canvas"
panel_border = "divider / 0.18"
status = "accent"

[ansi]
color0 = "ink"
color1 = "#E78284"
color2 = "#8FD694"
color3 = "#FFD479"
color4 = "#8CB4E8"
color5 = "#C8A4D4"
color6 = "#80CBC4"
color7 = "divider"
color8 = "raised"
color9 = "#FF6B63"
color10 = "#A9E5AD"
color11 = "#FFE09E"
color12 = "#A8CCF0"
color13 = "#DFC2E8"
color14 = "#9ED9D1"
color15 = "canvas"
"##;

    let palette = import_ouro_theme_toml(toml_input).expect("import OuroTheme TOML");
    assert_eq!(palette.name, "moinstech-night");
    assert_eq!(palette.bg, Rgb8::new(0x17, 0x19, 0x18));
    assert_eq!(palette.fg, Rgb8::new(0xFA, 0xF9, 0xF6));
    assert_eq!(palette.accent, Rgb8::new(0xFF, 0xDD, 0x00));
    assert_eq!(palette.border_inactive, Rgb8::new(0xD9, 0xDA, 0xD4));
    assert_eq!(palette.ansi[0], Rgb8::new(0x17, 0x19, 0x18));
    assert_eq!(palette.ansi[8], Rgb8::new(0x33, 0x31, 0x2D));
    assert_eq!(palette.ansi[15], Rgb8::new(0xFA, 0xF9, 0xF6));
}

#[test]
fn ouro_theme_json_import_matches_toml_and_rejects_unresolved_ref() {
    let json_input = r##"{
        "theme": { "name": "moinstech-json" },
        "palette": {
            "ink": "#101214",
            "canvas": "#F4F5F6",
            "accent": "#00D4AA"
        },
        "color": {
            "panel": "ink / 0.90",
            "text": "canvas",
            "accent": "accent"
        },
        "ansi": {
            "color0": "ink",
            "color1": "#FF5555",
            "color15": "canvas"
        }
    }"##;

    let palette = import_ouro_theme_json(json_input).expect("import OuroTheme JSON");
    assert_eq!(palette.name, "moinstech-json");
    assert_eq!(palette.bg, Rgb8::new(0x10, 0x12, 0x14));
    assert_eq!(palette.fg, Rgb8::new(0xF4, 0xF5, 0xF6));
    assert_eq!(palette.accent, Rgb8::new(0x00, 0xD4, 0xAA));
    assert_eq!(palette.ansi[1], Rgb8::new(0xFF, 0x55, 0x55));

    let bad_ref = r##"{
        "palette": { "ink": "#101214" },
        "color": { "panel": "ink", "text": "nonexistent_token" }
    }"##;
    assert!(matches!(
        import_ouro_theme_json(bad_ref),
        Err(ThemeSyncError::MissingToken { .. })
    ));
}

#[test]
fn atomic_theme_file_writer_sets_0600_and_rejects_symlinks() {
    let tmp = TempDir::new().expect("create tempdir");
    let target = tmp.path().join("moinstech-dark.kdl");
    let content = "themes {\n    moinstech-dark {\n    }\n}\n";

    write_theme_file_atomic(&target, content).expect("atomic write succeeds");
    assert_eq!(fs::read_to_string(&target).unwrap(), content);

    let mode = fs::symlink_metadata(&target).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600, "theme file must have 0600 permissions");

    // Ensure no leftover temp files remain in the directory.
    let entries: Vec<_> = fs::read_dir(tmp.path())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(entries.len(), 1);

    // Symlink target must be rejected without modifying the real file.
    let real_secret = tmp.path().join("secret.txt");
    fs::write(&real_secret, "do-not-overwrite").unwrap();
    let link_path = tmp.path().join("evil-theme.kdl");
    symlink(&real_secret, &link_path).unwrap();

    let err = write_theme_file_atomic(&link_path, "overwritten").unwrap_err();
    assert!(matches!(err, ThemeSyncError::SymlinkTargetRejected { .. }));
    assert_eq!(
        fs::read_to_string(&real_secret).unwrap(),
        "do-not-overwrite"
    );

    // Symlink parent directory must also be rejected.
    let real_dir = tmp.path().join("real-dir");
    fs::create_dir(&real_dir).unwrap();
    let link_dir = tmp.path().join("link-dir");
    symlink(&real_dir, &link_dir).unwrap();
    let inside_link_dir = link_dir.join("theme.kdl");

    let dir_err = write_theme_file_atomic(&inside_link_dir, content).unwrap_err();
    assert!(matches!(
        dir_err,
        ThemeSyncError::SymlinkTargetRejected { .. }
    ));
}

#[test]
fn coordinator_live_syncs_without_restarting_and_deduplicates_unchanged_palettes() {
    let tmp = TempDir::new().expect("create tempdir");
    let dispatcher = RecordingDispatcher::default();
    let mut coord = ThemeSyncCoordinator::new(tmp.path().to_path_buf(), dispatcher, true);

    let palette = OurioThemePalette::moinstech_dark();
    let sessions = vec!["work-1".to_owned(), "dev-2".to_owned()];

    let outcome = coord
        .sync_palette(&palette, &sessions)
        .expect("initial sync succeeds");
    match outcome {
        SyncOutcome::Applied { theme_file, report } => {
            assert_eq!(theme_file, tmp.path().join("moinstech-dark.kdl"));
            assert!(theme_file.exists());
            assert_eq!(report.updated_sessions, sessions);
            assert_eq!(report.restarted_sessions, 0);
        }
        other => panic!("expected SyncOutcome::Applied, got {other:?}"),
    }

    // Identical palette is deduplicated without writing or dispatching again.
    let second = coord
        .sync_palette(&palette, &sessions)
        .expect("second sync deduplicated");
    assert!(matches!(second, SyncOutcome::Unchanged));
    assert_eq!(coord.dispatcher().requests.borrow().len(), 1);

    // Changing a color triggers a fresh live sync.
    let mut updated = palette.clone();
    updated.accent = Rgb8::new(0x11, 0xCC, 0x88);
    let third = coord
        .sync_palette(&updated, &sessions)
        .expect("updated palette syncs");
    assert!(matches!(third, SyncOutcome::Applied { .. }));
    assert_eq!(coord.dispatcher().requests.borrow().len(), 2);

    // Verify CLI live-sync argument helper uses the OUR-M2-1 bridge pipe without restart.
    let args = build_zellij_live_sync_args("work-1", "moinstech-dark")
        .expect("valid session and theme build bridge pipe args");
    assert_eq!(args.len(), 6);
    assert_eq!(args[0], "--session=work-1");
    assert_eq!(&args[1..5], ["pipe", "--name", "ourio-bridge", "--"]);
    let payload: serde_json::Value =
        serde_json::from_str(&args[5]).expect("pipe payload is valid JSON");
    assert_eq!(payload["schema"], "ourio.zellij.bridge.v1");
    assert_eq!(payload["op"], "set_theme");
    assert_eq!(payload["args"]["theme"], "moinstech-dark");
}

#[test]
fn coordinator_respects_theme_sync_disabled_flag() {
    let tmp = TempDir::new().expect("create tempdir");
    let dispatcher = RecordingDispatcher::default();
    let mut coord = ThemeSyncCoordinator::new(PathBuf::from(tmp.path()), dispatcher, false);

    let palette = OurioThemePalette::moinstech_dark();
    let outcome = coord
        .sync_palette(&palette, &["main".to_owned()])
        .expect("disabled sync returns ok");
    assert!(matches!(outcome, SyncOutcome::Disabled));
    assert!(coord.dispatcher().requests.borrow().is_empty());
    assert!(!tmp.path().join("moinstech-dark.kdl").exists());
}

#[test]
fn live_sync_args_reject_unsafe_session_and_theme_names() {
    for bad_session in ["", "-evil", "--config", "a b", "a/b", "sess\nname", "a;b"] {
        assert!(
            build_zellij_live_sync_args(bad_session, "moinstech-dark").is_err(),
            "expected invalid session for {bad_session:?}"
        );
    }
    for bad_theme in ["-dark", "0dark", "true", "false", "null", "inf", "nan"] {
        assert!(
            matches!(
                build_zellij_live_sync_args("work-1", bad_theme),
                Err(ThemeSyncError::InvalidThemeName { .. })
            ),
            "expected invalid theme name for {bad_theme:?}"
        );
    }
}

#[test]
fn validate_theme_name_rejects_leading_digit_dash_kdl_keywords_and_overlong() {
    for bad in [
        "0theme",
        "123",
        "-theme",
        "true",
        "false",
        "null",
        "inf",
        "nan",
        &"a".repeat(129),
    ] {
        let mut p = OurioThemePalette::moinstech_dark();
        p.name = bad.to_owned();
        assert!(
            matches!(p.validate(), Err(ThemeSyncError::InvalidThemeName { .. })),
            "expected invalid theme name for {bad:?}"
        );
    }

    for good in ["_valid", "A1-b_2", &"a".repeat(128)] {
        let mut p = OurioThemePalette::moinstech_dark();
        p.name = good.to_owned();
        assert!(
            p.validate().is_ok(),
            "expected valid theme name for {good:?}"
        );
    }
}

#[test]
fn parse_zellij_themes_kdl_requires_themes_block_and_rejects_duplicate_keys() {
    assert!(matches!(
        parse_zellij_themes_kdl(""),
        Err(ThemeSyncError::InvalidTokenFormat { format: "kdl", .. })
    ));
    assert!(matches!(
        parse_zellij_themes_kdl("// comment only\n"),
        Err(ThemeSyncError::InvalidTokenFormat { format: "kdl", .. })
    ));

    let dup_kdl = "\
themes {
    dup-theme {
        fg 250 249 246
        fg 255 255 255
        bg 23 25 24
        black 23 25 24
        red 231 130 132
        green 143 214 148
        yellow 255 212 121
        blue 140 180 232
        magenta 200 164 212
        cyan 128 203 196
        white 217 218 212
        orange 255 221 0
    }
}
";
    assert!(matches!(
        parse_zellij_themes_kdl(dup_kdl),
        Err(ThemeSyncError::InvalidTokenFormat { format: "kdl", .. })
    ));
}

#[test]
fn zellij_setup_check_accepts_generated_kdl() {
    let tmp = TempDir::new().expect("create tempdir");
    let palette = OurioThemePalette::moinstech_dark();
    let kdl = render_zellij_theme_kdl(&palette).expect("render KDL");
    let cfg_path = tmp.path().join("moinstech-dark.kdl");
    write_theme_file_atomic(&cfg_path, &kdl).expect("write KDL file");

    let output = std::process::Command::new("zellij")
        .arg("--config")
        .arg(&cfg_path)
        .args(["setup", "--check"])
        .output()
        .expect("run zellij --config <file> setup --check");
    assert!(
        output.status.success(),
        "zellij setup --check failed: stdout={}, stderr={}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn atomic_writer_rejects_relative_unnormalized_and_symlink_ancestor_paths() {
    let tmp = TempDir::new().expect("create tempdir");
    let content = "themes {\n}\n";

    let rel_err =
        write_theme_file_atomic(std::path::Path::new("rel/theme.kdl"), content).unwrap_err();
    assert!(matches!(rel_err, ThemeSyncError::Io { .. }));

    let unnorm = tmp.path().join("a").join("..").join("theme.kdl");
    let unnorm_err = write_theme_file_atomic(&unnorm, content).unwrap_err();
    assert!(matches!(unnorm_err, ThemeSyncError::Io { .. }));

    // Symlink ancestor must be rejected even when nested leaf subdirectory does not exist yet.
    let real_dir = tmp.path().join("real-ancestor");
    fs::create_dir(&real_dir).unwrap();
    let link_dir = tmp.path().join("link-ancestor");
    symlink(&real_dir, &link_dir).unwrap();
    let nested_under_link = link_dir.join("nonexistent-sub").join("theme.kdl");
    let anc_err = write_theme_file_atomic(&nested_under_link, content).unwrap_err();
    assert!(matches!(
        anc_err,
        ThemeSyncError::SymlinkTargetRejected { .. }
    ));
    assert!(!real_dir.join("nonexistent-sub").exists());

    // Missing parent directories are created with 0700 permissions.
    let nested_ok = tmp.path().join("fresh-dir").join("sub").join("theme.kdl");
    write_theme_file_atomic(&nested_ok, content).expect("nested write succeeds");
    let sub_mode = fs::symlink_metadata(nested_ok.parent().unwrap())
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(sub_mode, 0o700);
}

#[test]
fn coordinator_dispatches_new_sessions_and_clears_cache_on_disable_or_missing_file() {
    let tmp = TempDir::new().expect("create tempdir");
    let dispatcher = RecordingDispatcher::default();
    let mut coord = ThemeSyncCoordinator::new(tmp.path().to_path_buf(), dispatcher, true);
    let palette = OurioThemePalette::moinstech_dark();

    let first = coord
        .sync_palette(&palette, &["work-1".to_owned()])
        .expect("initial sync");
    assert!(matches!(first, SyncOutcome::Applied { .. }));
    assert_eq!(coord.dispatcher().requests.borrow().len(), 1);

    // Newly attached session "dev-2" must receive live dispatch even when palette is unchanged.
    let second = coord
        .sync_palette(&palette, &["work-1".to_owned(), "dev-2".to_owned()])
        .expect("new session sync");
    match second {
        SyncOutcome::Applied { report, .. } => {
            assert_eq!(report.updated_sessions, vec!["dev-2".to_owned()]);
        }
        other => panic!("expected Applied for newly attached session, got {other:?}"),
    }
    assert_eq!(coord.dispatcher().requests.borrow().len(), 2);

    // Repeating with both already-synced sessions is deduplicated.
    let third = coord
        .sync_palette(&palette, &["work-1".to_owned(), "dev-2".to_owned()])
        .expect("deduplicated sync");
    assert!(matches!(third, SyncOutcome::Unchanged));

    // Deleting the theme file clears cached fingerprints and re-applies.
    fs::remove_file(tmp.path().join("moinstech-dark.kdl")).unwrap();
    let fourth = coord
        .sync_palette(&palette, &["work-1".to_owned()])
        .expect("missing file triggers re-sync");
    assert!(matches!(fourth, SyncOutcome::Applied { .. }));
    assert!(tmp.path().join("moinstech-dark.kdl").exists());

    // Disabling clears cached fingerprints so re-enabling dispatches again.
    coord.set_enabled(false);
    assert!(matches!(
        coord
            .sync_palette(&palette, &["work-1".to_owned()])
            .unwrap(),
        SyncOutcome::Disabled
    ));
    coord.set_enabled(true);
    let fifth = coord
        .sync_palette(&palette, &["work-1".to_owned()])
        .expect("re-enabled sync applies");
    assert!(matches!(fifth, SyncOutcome::Applied { .. }));
}

#[test]
fn ouro_theme_validates_alpha_suffix_and_requires_hash_for_hex_literals() {
    for bad_alpha in [
        "ink / 1.5",
        "ink / -0.1",
        "ink / NaN",
        "ink / inf",
        "ink / abc",
        "ink / 0.5 / 0.2",
        "ink / ",
    ] {
        let json = format!(
            r##"{{"palette":{{"ink":"#101214","canvas":"#F4F5F6"}},"color":{{"panel":"{bad_alpha}","text":"canvas"}}}}"##
        );
        assert!(
            matches!(
                import_ouro_theme_json(&json),
                Err(ThemeSyncError::InvalidTokenFormat { format: "json", .. })
            ),
            "expected InvalidTokenFormat for alpha expr {bad_alpha:?}"
        );
    }

    // Boundary alphas 0.0 and 1.0 are valid.
    let valid_alpha = r##"{"palette":{"ink":"#101214","canvas":"#F4F5F6"},"color":{"panel":"ink / 0.0","text":"canvas / 1.0"}}"##;
    assert!(import_ouro_theme_json(valid_alpha).is_ok());

    // Unknown 6/8-char hex-like token names without `#` must fail with MissingToken.
    let bare_hex_name =
        r##"{"palette":{"ink":"#101214"},"color":{"panel":"ink","text":"facade"}}"##;
    assert!(matches!(
        import_ouro_theme_json(bare_hex_name),
        Err(ThemeSyncError::MissingToken { ref token }) if token == "facade"
    ));

    let bare_hex_ansi = r##"
[palette]
ink = "#101214"
canvas = "#F4F5F6"

[color]
panel = "ink"
text = "canvas"

[ansi]
color1 = "deadbeef"
"##;
    assert!(matches!(
        import_ouro_theme_toml(bare_hex_ansi),
        Err(ThemeSyncError::MissingToken { ref token }) if token == "deadbeef"
    ));
}
