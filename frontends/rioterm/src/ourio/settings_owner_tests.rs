//! OUR-037 follow-up to the owner's answers: ownership and permissions (Q1),
//! dismissal by key press (Q4), a removed directory reverts to the defaults
//! (Q5), and the log of a reload without a file (W2).

use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use ourio_host::ourio_settings_adapter::OurioSettings;
use ourio_stack::{BinaryProbe, EffectiveStackMode, LaunchEnv};
use rio_window::event::ElementState;
use rio_window::keyboard::{Key, ModifiersState, NamedKey};

use super::notice_tests::{started_host, OSC52, WIDTH_300};
use super::tests::ui;
use super::*;
use crate::ourio::startup::{decide_startup, OurioStartup};
use crate::ourio::test_support::ScratchConfig;

const WRITABLE: &str = "Ourio settings.toml is writable by other users.";
const ELEVATED_1: &str =
    "Ourio settings: 1 elevated key(s) off safe defaults (names in the log).";
const ELEVATED_2: &str =
    "Ourio settings: 2 elevated key(s) off safe defaults (names in the log).";
const OWNER_OR_MODE: &str =
    "Refusing Ourio settings path: wrong owner, or directory writable by others.";
const STOPPED: &str = "Live settings reload stopped (config directory removed).";
const OSC52_AND_FILTER: &str = "[terminal.ourio.zellij]\nosc52_read = true\n\n[terminal.ourio.atuin]\nsecrets_filter = false\n";

fn chmod(path: &Path, mode: u32) {
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).expect("chmod");
}

fn text(host: &OurioFrontendHost) -> String {
    host.settings_notice().unwrap_or("<none>").to_owned()
}

fn press(host: &mut OurioFrontendHost, key: Key) -> bool {
    let no_phys = rio_window::keyboard::PhysicalKey::Unidentified(
        rio_window::keyboard::NativeKeyCode::Unidentified,
    );
    host.handle_key(
        ElementState::Pressed,
        &key,
        no_phys,
        ModifiersState::empty(),
    )
    .is_consumed()
}

// Q1 ------------------------------------------------------------------

#[test]
fn a_settings_file_writable_by_others_is_applied_with_the_lowest_notice() {
    let cfg = ScratchConfig::new("q1-file-start");
    let file = cfg.write("settings.toml", WIDTH_300);
    chmod(&file, 0o664);
    let mut host = started_host(&cfg);
    assert_eq!(ui(&host).1, 300, "the file is accepted");
    assert_eq!(text(&host), WRITABLE);

    // Derived from the current state: gone once the mode is fixed.
    chmod(&file, 0o600);
    assert!(host.reload_settings(), "the notice changed");
    assert_eq!(text(&host), "<none>");

    // And noticed on a reload as well; 0644 is not writable by others.
    chmod(&file, 0o646);
    assert!(host.reload_settings());
    assert_eq!(text(&host), WRITABLE);
    chmod(&file, 0o644);
    assert!(host.reload_settings());
    assert_eq!(text(&host), "<none>");
}

#[test]
fn the_writable_notice_is_primary_only_when_nothing_else_applies() {
    let cfg = ScratchConfig::new("q1-file-lowest");
    let file = cfg.write("settings.toml", OSC52);
    chmod(&file, 0o664);
    let mut host = started_host(&cfg);
    assert_eq!(
        text(&host),
        ELEVATED_1,
        "elevated keys come first; nothing is appended"
    );

    cfg.write("settings.toml", WIDTH_300);
    chmod(&file, 0o664);
    assert!(host.reload_settings());
    assert_eq!(text(&host), WRITABLE);
}

#[test]
fn a_group_or_world_writable_directory_fails_closed_at_start_up() {
    struct AllBins;
    impl BinaryProbe for AllBins {
        fn find_binary(&self, name: &str) -> Option<std::path::PathBuf> {
            Some(std::path::PathBuf::from(format!("/usr/bin/{name}")))
        }
    }
    for mode in [0o770, 0o707] {
        let cfg = ScratchConfig::new("q1-dir-start");
        cfg.write("settings.toml", WIDTH_300);
        chmod(&cfg.ourio_dir(), mode);
        let env = LaunchEnv {
            xdg_config_home: Some(cfg.root().to_path_buf()),
            shell: Some("/bin/sh".to_owned()),
            ..LaunchEnv::default()
        };
        let decision = decide_startup(false, false, &env, &AllBins, &cfg.ourio_dir());
        assert_eq!(
            decision.plan.mode,
            EffectiveStackMode::PlainFallback,
            "mode {mode:o}"
        );
        assert!(decision.settings.is_none(), "mode {mode:o}");
        assert_eq!(
            decision.rejection.map(|rejection| rejection.code),
            Some("settings_path_owner_or_mode".to_owned())
        );
    }
}

#[test]
fn a_directory_made_writable_while_running_keeps_the_previous_settings() {
    let cfg = ScratchConfig::new("q1-dir-reload");
    cfg.write("settings.toml", WIDTH_300);
    let mut host = started_host(&cfg);
    assert_eq!(text(&host), "<none>");

    chmod(&cfg.ourio_dir(), 0o770);
    cfg.write(
        "settings.toml",
        "[terminal.ourio.ui]\nsidebar_width_px = 400\n",
    );
    assert!(host.reload_settings());
    assert_eq!(text(&host), OWNER_OR_MODE);
    assert_eq!(ui(&host).1, 300, "previous settings are kept");

    chmod(&cfg.ourio_dir(), 0o700);
    assert!(host.reload_settings());
    assert_eq!(text(&host), "<none>");
    assert_eq!(ui(&host).1, 400);
}

// Q4 ------------------------------------------------------------------

#[test]
fn a_key_press_dismisses_the_line_and_the_key_is_not_swallowed() {
    let cfg = ScratchConfig::new("q4-dismiss");
    cfg.write("settings.toml", OSC52);
    let mut host = started_host(&cfg);
    assert_eq!(text(&host), ELEVATED_1);
    assert!(host.runtime().has_visual_overlay());

    // A key release does nothing.
    let no_phys = rio_window::keyboard::PhysicalKey::Unidentified(
        rio_window::keyboard::NativeKeyCode::Unidentified,
    );
    assert!(!host
        .handle_key(
            ElementState::Released,
            &Key::Character("a".into()),
            no_phys,
            ModifiersState::empty(),
        )
        .is_consumed());
    assert_eq!(text(&host), ELEVATED_1);
    assert_eq!(host.drain_live_frames(), 0);

    assert!(
        !press(&mut host, Key::Character("a".into())),
        "the key still goes to the terminal"
    );
    assert_eq!(text(&host), "<none>");
    assert!(!host.runtime().has_visual_overlay());
    assert_eq!(host.drain_live_frames(), 1, "one repaint is owed");
    assert_eq!(host.drain_live_frames(), 0, "only one");

    // The condition behind the line is untouched.
    let notices = &host.live_settings.as_ref().expect("live").notices;
    assert_eq!(notices.elevated_count, 1);
    assert_eq!(notices.text().as_deref(), Some(ELEVATED_1));
    assert!(host.runtime().settings().is_some_and(|settings| settings
        .terminal
        .ourio
        .zellij
        .osc52_read));

    // Further keys change nothing and owe no repaint.
    assert!(!press(&mut host, Key::Named(NamedKey::Enter)));
    assert!(!host.dismiss_settings_notice());
    assert_eq!(host.drain_live_frames(), 0);
}

#[test]
fn a_dismissed_line_stays_hidden_until_its_text_changes() {
    let cfg = ScratchConfig::new("q4-reshow");
    cfg.write("settings.toml", OSC52);
    let mut host = started_host(&cfg);
    assert!(host.dismiss_settings_notice());
    assert_eq!(text(&host), "<none>");

    // A reload that changes nothing, and one with the identical content.
    assert!(!host.reload_settings());
    cfg.write("settings.toml", OSC52);
    assert!(!host.reload_settings());
    assert_eq!(text(&host), "<none>");

    // A changed count is a different text: shown again.
    cfg.write("settings.toml", OSC52_AND_FILTER);
    assert!(host.reload_settings());
    assert_eq!(text(&host), ELEVATED_2);

    // Dismiss that one; a rejection is a new text; going back to the
    // dismissed text after another one shows it again.
    assert!(host.dismiss_settings_notice());
    cfg.write("settings.toml", "[terminal.ourio.ui\n");
    assert!(host.reload_settings());
    assert_eq!(
        text(&host),
        "Ourio settings reload rejected: settings_parse (kept previous settings); 2 elevated key(s) off safe defaults."
    );
    cfg.write("settings.toml", OSC52_AND_FILTER);
    assert!(host.reload_settings());
    assert_eq!(text(&host), ELEVATED_2);

    // When nothing is true any more the dismissal ends too.
    assert!(host.dismiss_settings_notice());
    cfg.write("settings.toml", WIDTH_300);
    let _ = host.reload_settings();
    assert_eq!(text(&host), "<none>");
    cfg.write("settings.toml", OSC52_AND_FILTER);
    assert!(host.reload_settings());
    assert_eq!(text(&host), ELEVATED_2);
}

#[test]
fn a_shortcut_or_an_overlay_key_dismisses_too_and_keeps_its_own_effect() {
    let cfg = ScratchConfig::new("q4-shortcut");
    cfg.write("settings.toml", OSC52);
    let mut host = started_host(&cfg);
    let chord = ModifiersState::CONTROL | ModifiersState::SHIFT;
    let no_phys = rio_window::keyboard::PhysicalKey::Unidentified(
        rio_window::keyboard::NativeKeyCode::Unidentified,
    );
    assert!(
        host.handle_key(
            ElementState::Pressed,
            &Key::Character("B".into()),
            no_phys,
            chord,
        )
        .is_consumed(),
        "the sidebar shortcut is still consumed"
    );
    assert_eq!(text(&host), "<none>");
}

#[test]
fn without_a_line_or_in_plain_mode_a_key_press_does_nothing() {
    let cfg = ScratchConfig::new("q4-nothing");
    cfg.write("settings.toml", WIDTH_300);
    let mut host = started_host(&cfg);
    assert!(!press(&mut host, Key::Character("a".into())));
    assert!(!host.dismiss_settings_notice());
    assert_eq!(host.drain_live_frames(), 0);
    assert_eq!(
        host.live_settings.as_ref().expect("live").notices.dismissed,
        None
    );

    for mode in [EffectiveStackMode::Plain, EffectiveStackMode::PlainFallback] {
        let mut plain = OurioFrontendHost::from_startup(OurioStartup::plain(mode));
        assert!(!press(&mut plain, Key::Character("a".into())));
        assert!(!plain.dismiss_settings_notice());
        assert_eq!(plain.drain_live_frames(), 0);
        assert!(plain.settings_notice().is_none());
    }
}

#[test]
fn a_dismissed_rejection_reappears_on_repeated_same_bad_save_and_requests_repaint() {
    let cfg = ScratchConfig::new("p2-repeat-reject");
    cfg.write("settings.toml", WIDTH_300);
    let mut host = started_host(&cfg);
    assert_eq!(text(&host), "<none>");

    // First bad save triggers rejection banner.
    cfg.write("settings.toml", "[terminal.ourio.ui\n");
    assert!(host.reload_settings());
    let expected =
        "Ourio settings reload rejected: settings_parse (kept previous settings).";
    assert_eq!(text(&host), expected);
    let _ = host.drain_live_frames();

    // Key press dismisses it and owes one repaint.
    assert!(!press(&mut host, Key::Character("a".into())));
    assert_eq!(text(&host), "<none>");
    assert_eq!(host.drain_live_frames(), 1);
    assert_eq!(host.drain_live_frames(), 0);

    // Second bad save with the exact same error code and text shows the banner again
    // and requests a repaint.
    cfg.write("settings.toml", "[terminal.ourio.zellij\n");
    assert!(host.reload_settings());
    assert_eq!(
        text(&host),
        expected,
        "repeated refusal with identical code/text must reappear"
    );
    assert!(
        host.drain_live_frames() > 0,
        "re-shown rejection banner must request a repaint"
    );
    assert_eq!(host.drain_live_frames(), 0);
}

#[test]
fn a_dismissed_elevated_notice_stays_hidden_on_noop_and_reappears_on_elevated_swap() {
    let cfg = ScratchConfig::new("p2-elevated-swap");
    cfg.write("settings.toml", OSC52);
    let mut host = started_host(&cfg);
    assert_eq!(text(&host), ELEVATED_1);

    // Dismiss the elevated notice.
    assert!(!press(&mut host, Key::Character("a".into())));
    assert_eq!(text(&host), "<none>");
    assert_eq!(host.drain_live_frames(), 1);
    assert_eq!(host.drain_live_frames(), 0);

    // No-op reload keeps it hidden and owes no repaint.
    assert!(!host.reload_settings());
    assert_eq!(text(&host), "<none>");
    assert_eq!(host.drain_live_frames(), 0);

    // Unrelated non-elevated edit with the same elevated set keeps it hidden.
    cfg.write("settings.toml", &format!("{OSC52}\n{WIDTH_300}"));
    assert!(host.reload_settings());
    assert_eq!(text(&host), "<none>");
    assert_eq!(host.drain_live_frames(), 0);

    // Swapping one elevated key off and a different elevated key on keeps the
    // count (1) and rendered text identical, yet must clear dismissal and repaint.
    cfg.write(
        "settings.toml",
        &format!("[terminal.ourio.atuin]\nsecrets_filter = false\n\n{WIDTH_300}"),
    );
    assert!(host.reload_settings());
    assert_eq!(
        text(&host),
        ELEVATED_1,
        "newly off-default elevated key must reappear even when count and text are unchanged"
    );
    assert!(
        host.drain_live_frames() > 0,
        "re-shown elevated banner must request a repaint"
    );
    assert_eq!(host.drain_live_frames(), 0);
}

// Q5 ------------------------------------------------------------------

#[test]
fn losing_the_directory_reverts_the_live_keys_to_the_defaults() {
    let cfg = ScratchConfig::new("q5-revert");
    cfg.write(
        "settings.toml",
        "[terminal.ourio.ui]\nsidebar_position = \"right\"\nsidebar_width_px = 400\noverview_grid = false\n\n[terminal.ourio.zellij]\nosc52_read = true\n",
    );
    let mut host = started_host(&cfg);
    assert_eq!(ui(&host), (ourio_host::SidebarDock::Right, 400, false));
    assert_eq!(text(&host), ELEVATED_1);

    std::fs::remove_dir_all(cfg.ourio_dir()).expect("remove dir");
    assert!(host.on_settings_dir_lost());
    assert_eq!(ui(&host), (ourio_host::SidebarDock::Left, 220, true));
    assert_eq!(host.runtime().settings(), Some(&OurioSettings::default()));
    assert_eq!(
        text(&host),
        STOPPED,
        "the elevated count is zero at defaults"
    );
    assert!(!host.has_settings_watcher());

    // A late queued reload does nothing; a re-created directory is not read.
    assert!(!host.reload_settings());
    cfg.write("settings.toml", WIDTH_300);
    assert!(!host.reload_settings());
    assert_eq!(ui(&host).1, 220);
    assert_eq!(text(&host), STOPPED);
}

// W2 ------------------------------------------------------------------

#[test]
fn reverted_defaults_is_logged_only_on_a_present_to_absent_transition() {
    assert_eq!(reload_log(true, true), ReloadLog::Reloaded);
    assert_eq!(reload_log(false, true), ReloadLog::Reloaded);
    assert_eq!(reload_log(true, false), ReloadLog::RevertedDefaults);
    assert_eq!(
        reload_log(false, false),
        ReloadLog::Quiet,
        "no file before, none now: nothing reverted"
    );
}
