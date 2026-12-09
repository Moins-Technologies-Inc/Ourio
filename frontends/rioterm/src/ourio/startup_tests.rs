//! OUR-037 AC-A1: start-up precedence and fail-closed handling.

use std::os::unix::fs::symlink;
use std::path::PathBuf;

use ourio_host::ourio_settings_adapter::SidebarPosition;
use ourio_stack::{BinaryProbe, EffectiveStackMode, LaunchEnv};

use super::*;
use crate::ourio::settings_notice::{NoticeState, Rejection};
use crate::ourio::test_support::ScratchConfig;

struct AllBins;
impl BinaryProbe for AllBins {
    fn find_binary(&self, name: &str) -> Option<PathBuf> {
        Some(PathBuf::from(format!("/usr/bin/{name}")))
    }
}

fn decide(cfg: &ScratchConfig, cli_plain: bool, explicit_shell: bool) -> StartupDecision {
    let env = LaunchEnv {
        xdg_config_home: Some(cfg.root().to_path_buf()),
        shell: Some("/bin/sh".to_owned()),
        ..LaunchEnv::default()
    };
    decide_startup(cli_plain, explicit_shell, &env, &AllBins, &cfg.ourio_dir())
}

const SETTINGS_PLAIN: &str = "[terminal.ourio.stack]\nmode = \"plain\"\n";
const SETTINGS_DEFAULT: &str = "[terminal.ourio.stack]\nmode = \"default\"\n";
const STACK_PLAIN: &str = "[stack]\nmode = \"plain\"\n";
const STACK_DEFAULT: &str = "[stack]\nmode = \"default\"\n";

#[test]
fn no_files_starts_the_full_stack_with_default_settings() {
    let cfg = ScratchConfig::new("nofiles");
    let d = decide(&cfg, false, false);
    assert_eq!(d.plan.mode, EffectiveStackMode::FullStack);
    assert!(!d.explicit_shell_plain);
    assert_eq!(d.settings, Some(OurioSettings::default()));
    assert!(d.rejection.is_none());
    assert!(!cfg.ourio_dir().exists(), "resolving never creates files");
}

#[test]
fn settings_toml_mode_beats_stack_toml_in_both_directions() {
    let cfg = ScratchConfig::new("settingswins");
    cfg.write("stack.toml", STACK_DEFAULT);
    cfg.write("settings.toml", SETTINGS_PLAIN);
    assert_eq!(
        decide(&cfg, false, false).plan.mode,
        EffectiveStackMode::Plain
    );

    cfg.write("stack.toml", STACK_PLAIN);
    cfg.write("settings.toml", SETTINGS_DEFAULT);
    assert_eq!(
        decide(&cfg, false, false).plan.mode,
        EffectiveStackMode::FullStack
    );
}

#[test]
fn stack_toml_applies_when_settings_toml_is_absent_or_silent() {
    let cfg = ScratchConfig::new("stackfallback");
    cfg.write("stack.toml", STACK_PLAIN);
    assert_eq!(
        decide(&cfg, false, false).plan.mode,
        EffectiveStackMode::Plain
    );

    cfg.write(
        "settings.toml",
        "[terminal.ourio.ui]\nsidebar_position = \"right\"\n",
    );
    let d = decide(&cfg, false, false);
    assert_eq!(d.plan.mode, EffectiveStackMode::Plain);
    assert_eq!(
        d.settings.map(|s| s.terminal.ourio.ui.sidebar_position),
        Some(SidebarPosition::Right)
    );
    assert_eq!(
        std::fs::read_to_string(cfg.ourio_dir().join("stack.toml")).expect("read"),
        STACK_PLAIN,
        "stack.toml is never rewritten"
    );
}

#[test]
fn cli_plain_beats_both_files_and_reads_neither() {
    let cfg = ScratchConfig::new("cliplain");
    cfg.write("stack.toml", STACK_DEFAULT);
    cfg.write("settings.toml", SETTINGS_DEFAULT);
    let d = decide(&cfg, true, false);
    assert_eq!(d.plan.mode, EffectiveStackMode::Plain);
    assert!(d.settings.is_none(), "--plain loads no settings at all");
    assert!(d.rejection.is_none());

    // Even a symlinked settings file cannot turn --plain into anything else.
    let cfg = ScratchConfig::new("cliplainsym");
    let dir = cfg.create_ourio_dir();
    symlink(cfg.root().join("elsewhere.toml"), dir.join("settings.toml"))
        .expect("symlink");
    let d = decide(&cfg, true, false);
    assert_eq!(d.plan.mode, EffectiveStackMode::Plain);
    assert!(d.rejection.is_none());
}

#[test]
fn plain_escape_hatch_false_never_disables_cli_plain() {
    let cfg = ScratchConfig::new("hatch");
    cfg.write(
        "settings.toml",
        "[terminal.ourio.stack]\nplain_escape_hatch = false\nmode = \"default\"\n",
    );
    assert_eq!(
        decide(&cfg, true, false).plan.mode,
        EffectiveStackMode::Plain
    );

    // Without --plain the file validates (warning only) and the stack starts.
    let d = decide(&cfg, false, false);
    assert_eq!(d.plan.mode, EffectiveStackMode::FullStack);
    assert!(d.rejection.is_none());
    assert!(d.settings.is_some());
}

#[test]
fn explicit_shell_beats_cli_plain_settings_and_stack() {
    let cfg = ScratchConfig::new("explicit");
    cfg.write("settings.toml", SETTINGS_DEFAULT);
    let d = decide(&cfg, false, true);
    assert!(
        d.explicit_shell_plain,
        "-e / config.shell bypasses the stack"
    );

    let d = decide(&cfg, true, true);
    assert_eq!(d.plan.mode, EffectiveStackMode::Plain);
    assert!(!d.plan.mode.uses_zellij());
}

fn assert_fails_closed(cfg: &ScratchConfig, what: &str) {
    let d = decide(cfg, false, false);
    assert_eq!(d.plan.mode, EffectiveStackMode::PlainFallback, "{what}");
    assert!(!d.plan.mode.uses_zellij(), "{what}");
    assert!(d.settings.is_none(), "{what}");
    assert_eq!(
        d.rejection,
        Some(Rejection {
            key: None,
            code: "settings_path_unsafe".to_owned()
        }),
        "{what}"
    );
    assert!(!d.explicit_shell_plain, "{what}");
}

#[test]
fn symlinked_settings_toml_fails_closed_to_plain_fallback() {
    let cfg = ScratchConfig::new("symsettings");
    let dir = cfg.create_ourio_dir();
    let outside = cfg.root().join("outside.toml");
    std::fs::write(&outside, SETTINGS_DEFAULT).expect("write");
    symlink(&outside, dir.join("settings.toml")).expect("symlink");
    assert_fails_closed(&cfg, "symlinked settings.toml");
}

#[test]
fn symlinked_stack_toml_fails_closed_even_with_valid_or_malformed_settings() {
    let cfg = ScratchConfig::new("symstack");
    let dir = cfg.create_ourio_dir();
    let outside = cfg.root().join("outside-stack.toml");
    std::fs::write(&outside, STACK_DEFAULT).expect("write");
    symlink(&outside, dir.join("stack.toml")).expect("symlink");
    assert_fails_closed(&cfg, "symlinked stack.toml alone");

    cfg.write("settings.toml", SETTINGS_DEFAULT);
    assert_fails_closed(&cfg, "symlinked stack.toml + explicit settings mode");

    cfg.write("settings.toml", "[terminal.ourio.ui\n");
    assert_fails_closed(&cfg, "symlinked stack.toml + malformed settings");
}

#[test]
fn symlinked_or_non_directory_config_dir_fails_closed() {
    let cfg = ScratchConfig::new("symdir");
    let real = cfg.root().join("real");
    std::fs::create_dir(&real).expect("mkdir");
    std::fs::write(real.join("settings.toml"), SETTINGS_DEFAULT).expect("write");
    symlink(&real, cfg.ourio_dir()).expect("symlink dir");
    assert_fails_closed(&cfg, "symlinked ourio dir");

    let cfg = ScratchConfig::new("filedir");
    std::fs::write(cfg.ourio_dir(), "x").expect("write");
    assert_fails_closed(&cfg, "regular file in place of ourio dir");

    let cfg = ScratchConfig::new("dirfile");
    std::fs::create_dir(cfg.create_ourio_dir().join("settings.toml")).expect("mkdir");
    assert_fails_closed(&cfg, "directory in place of settings.toml");
}

fn assert_refused_with_stack_active(body: &str, code: &str) {
    let cfg = ScratchConfig::new("refused");
    cfg.write("settings.toml", body);
    let d = decide(&cfg, false, false);
    assert_eq!(
        d.plan.mode,
        EffectiveStackMode::FullStack,
        "stack stays active: {code}"
    );
    assert_eq!(
        d.settings,
        Some(OurioSettings::default()),
        "defaults in force: {code}"
    );
    let key = match code {
        "ui_sidebar_width_out_of_range" => Some("terminal.ourio.ui.sidebar_width_px"),
        "atuin_sync_token_file_forbidden" => Some("terminal.ourio.atuin.sync_token"),
        _ => None,
    };
    assert_eq!(
        d.rejection,
        Some(Rejection {
            key: key.map(str::to_owned),
            code: code.to_owned()
        })
    );
    assert!(d.store.is_some(), "a refused file is still watched");
}

#[test]
fn malformed_regular_settings_toml_falls_back_to_defaults_with_stack_active() {
    assert_refused_with_stack_active("[terminal.ourio.ui\nsidebar", "settings_parse");
    assert_refused_with_stack_active(
        "[terminal.ourio.ui]\nsidebar_width_px = 9999\n",
        "ui_sidebar_width_out_of_range",
    );
    assert_refused_with_stack_active(
        "[terminal.ourio.ui]\nbogus = 1\n",
        "settings_parse",
    );
    assert_refused_with_stack_active(
        &"#".repeat(256 * 1024 + 1),
        "settings_file_too_large",
    );
}

#[test]
fn settings_toml_with_sync_token_is_refused_whole_at_start_up() {
    let body = "[terminal.ourio.ui]\nsidebar_position = \"right\"\n\n[terminal.ourio.atuin]\nsync_token = \"tok-CANARY-1\"\n";
    assert_refused_with_stack_active(body, "atuin_sync_token_file_forbidden");

    let cfg = ScratchConfig::new("tokenmsg");
    cfg.write("settings.toml", body);
    let d = decide(&cfg, false, false);
    let text = notice_text(&d).expect("notice");
    assert!(!text.contains("CANARY"));
    assert!(!format!("{:?}", d.rejection).contains("CANARY"));
}

#[test]
fn refused_settings_toml_still_honours_stack_toml_mode() {
    let cfg = ScratchConfig::new("refusedstack");
    cfg.write("stack.toml", STACK_PLAIN);
    cfg.write(
        "settings.toml",
        "[terminal.ourio.stack]\nmode = \"default\"\nbogus = 1\n",
    );
    let d = decide(&cfg, false, false);
    assert_eq!(d.plan.mode, EffectiveStackMode::Plain);
    assert!(d.rejection.is_some());
}

fn notice_text(d: &StartupDecision) -> Option<String> {
    // The banner the host shows right after this start-up.
    NoticeState::at_startup(d.rejection.clone(), d.file_present, d.settings.as_ref())
        .text()
}

#[test]
fn elevated_keys_off_default_at_start_up_show_a_count_notice() {
    let cfg = ScratchConfig::new("elevated");
    cfg.write(
        "settings.toml",
        "[terminal.ourio.zellij]\nosc52_read = true\nkitty_file_transfer = true\n\n[terminal.ourio.atuin]\nsecrets_filter = false\n",
    );
    let d = decide(&cfg, false, false);
    assert_eq!(d.plan.mode, EffectiveStackMode::FullStack);
    assert!(d
        .settings
        .as_ref()
        .is_some_and(|s| s.terminal.ourio.zellij.osc52_read));
    let text = notice_text(&d).expect("an elevated-keys notice");
    assert_eq!(
        text,
        "Ourio settings: 3 elevated key(s) off safe defaults (names in the log)."
    );
    assert!(!text.contains("osc52") && !text.contains("true"));

    // Elevated keys at their defaults, or only ordinary keys: nothing shown.
    cfg.write(
        "settings.toml",
        "[terminal.ourio.zellij]\nosc52_read = false\n\n[terminal.ourio.ui]\nsidebar_width_px = 300\n",
    );
    assert_eq!(notice_text(&decide(&cfg, false, false)), None);
}

#[test]
fn explicit_shell_reads_no_settings_file_and_keeps_no_settings() {
    // A valid settings.toml that asks for plain is not consulted: the stack
    // would start by default, so the explicit shell bypasses it.
    let cfg = ScratchConfig::new("explicit-noread");
    cfg.write("settings.toml", SETTINGS_PLAIN);
    let d = decide(&cfg, false, true);
    assert!(d.explicit_shell_plain, "settings.toml is not read with -e");
    assert!(d.settings.is_none(), "no settings are held with -e");
    assert!(d.rejection.is_none());

    // Valid, elevated, malformed, credential-bearing: never loaded, no notice.
    for body in [
        SETTINGS_DEFAULT,
        "[terminal.ourio.zellij]\nosc52_read = true\n",
        "[terminal.ourio.ui\n",
        "[terminal.ourio.atuin]\nsync_token = \"tok-CANARY-3\"\n",
    ] {
        cfg.write("settings.toml", body);
        let d = decide(&cfg, false, true);
        assert!(d.explicit_shell_plain);
        assert!(d.settings.is_none(), "no settings are held with -e");
        assert!(d.rejection.is_none(), "no notice with -e");
    }

    // A symlinked settings.toml is not opened: no fail-closed fallback.
    let cfg = ScratchConfig::new("explicit-symlink");
    let dir = cfg.create_ourio_dir();
    symlink(cfg.root().join("elsewhere.toml"), dir.join("settings.toml"))
        .expect("symlink");
    let d = decide(&cfg, false, true);
    assert!(d.explicit_shell_plain);
    assert_ne!(d.plan.mode, EffectiveStackMode::PlainFallback);
    assert!(d.rejection.is_none());
}

#[test]
fn explicit_shell_with_cli_plain_or_stack_toml_plain_takes_the_plain_plan() {
    // --plain + -e: the plain plan, not the bypass (as before OUR-037).
    let cfg = ScratchConfig::new("explicit-plain");
    cfg.write("settings.toml", SETTINGS_DEFAULT);
    let d = decide(&cfg, true, true);
    assert!(!d.explicit_shell_plain);
    assert_eq!(d.plan.mode, EffectiveStackMode::Plain);
    assert!(d.settings.is_none());

    // stack.toml plain + -e, no --plain: also the plain plan (as before).
    let cfg = ScratchConfig::new("explicit-stackplain");
    cfg.write("stack.toml", STACK_PLAIN);
    let d = decide(&cfg, false, true);
    assert!(!d.explicit_shell_plain);
    assert_eq!(d.plan.mode, EffectiveStackMode::Plain);
    assert!(d.settings.is_none());
    assert!(d.rejection.is_none());

    // stack.toml default (or absent) + -e: the bypass.
    cfg.write("stack.toml", STACK_DEFAULT);
    assert!(decide(&cfg, false, true).explicit_shell_plain);

    // --plain + -e reads nothing: a symlinked stack.toml changes nothing.
    let cfg = ScratchConfig::new("explicit-plain-symstack");
    let dir = cfg.create_ourio_dir();
    symlink(cfg.root().join("elsewhere.toml"), dir.join("stack.toml")).expect("symlink");
    let d = decide(&cfg, true, true);
    assert_eq!(d.plan.mode, EffectiveStackMode::Plain);
    assert!(!d.explicit_shell_plain);
    // Without --plain an unusable stack.toml is ignored, as before OUR-037.
    let d = decide(&cfg, false, true);
    assert!(d.explicit_shell_plain);
    assert!(d.rejection.is_none());
}

#[test]
fn start_up_rejection_notice_names_the_key_for_validation_errors() {
    let cfg = ScratchConfig::new("rejected-key");
    cfg.write(
        "settings.toml",
        "[terminal.ourio.ui]\nsidebar_width_px = 700\n",
    );
    assert_eq!(
        notice_text(&decide(&cfg, false, false)).as_deref(),
        Some("Ourio settings file rejected: terminal.ourio.ui.sidebar_width_px ui_sidebar_width_out_of_range (using defaults).")
    );
    cfg.write("settings.toml", "[terminal.ourio.ui\n");
    assert_eq!(
        notice_text(&decide(&cfg, false, false)).as_deref(),
        Some("Ourio settings file rejected: settings_parse (using defaults).")
    );
}

#[test]
fn a_store_exists_only_when_settings_toml_may_be_read() {
    let cfg = ScratchConfig::new("store-built");
    cfg.write("settings.toml", SETTINGS_DEFAULT);
    assert!(decide(&cfg, false, false).store.is_some());
    assert!(decide(&cfg, true, false).store.is_none(), "--plain");
    assert!(decide(&cfg, false, true).store.is_none(), "explicit shell");
    assert!(decide(&cfg, true, true).store.is_none());

    // Fail-closed start-ups keep the store out of reach of the plain host,
    // which drops it; the decision itself still names what was refused.
    let cfg = ScratchConfig::new("store-stackplain");
    cfg.write("stack.toml", STACK_PLAIN);
    let d = decide(&cfg, false, true);
    assert!(d.store.is_none() && d.settings.is_none());
}

#[test]
fn the_decision_records_whether_settings_toml_existed() {
    let cfg = ScratchConfig::new("file-present");
    assert!(!decide(&cfg, false, false).file_present, "no file");

    cfg.write("stack.toml", STACK_DEFAULT);
    assert!(!decide(&cfg, false, false).file_present, "stack.toml alone");

    cfg.write("settings.toml", SETTINGS_DEFAULT);
    assert!(decide(&cfg, false, false).file_present, "loaded");

    cfg.write("settings.toml", "[terminal.ourio.ui\n");
    assert!(
        decide(&cfg, false, false).file_present,
        "a refused file still exists"
    );
    assert!(
        !decide(&cfg, true, false).file_present,
        "--plain reads nothing"
    );
    assert!(!decide(&cfg, false, true).file_present, "explicit shell");
}
