//! OUR-037 fix round 3: the settings notice is a state of the host, not an
//! event of the last reload. A reload that changes nothing must not erase or
//! reword what is still true.

use std::path::PathBuf;
use std::sync::mpsc::channel;
use std::time::Duration;

use ourio_stack::{BinaryProbe, EffectiveStackMode, LaunchEnv};

use super::tests::{active_host, drain_events, ui, RecordingProxy};
use super::*;
use crate::ourio::startup::{decide_startup, OurioStartup};
use crate::ourio::test_support::ScratchConfig;
use crate::ourio::OurioFrontendHost;

struct AllBins;
impl BinaryProbe for AllBins {
    fn find_binary(&self, name: &str) -> Option<PathBuf> {
        Some(PathBuf::from(format!("/usr/bin/{name}")))
    }
}

const REMOVED: &str = "Ourio settings file removed; using defaults.";
pub(super) const OSC52: &str = "[terminal.ourio.zellij]\nosc52_read = true\n";
const OSC52_AND_FILTER: &str =
    "[terminal.ourio.zellij]\nosc52_read = true\n\n[terminal.ourio.atuin]\nsecrets_filter = false\n";
pub(super) const WIDTH_300: &str = "[terminal.ourio.ui]\nsidebar_width_px = 300\n";

/// Builds the host the way `main` does: the start-up decision, then the host.
pub(super) fn started_host(cfg: &ScratchConfig) -> OurioFrontendHost {
    cfg.create_ourio_dir();
    let env = LaunchEnv {
        xdg_config_home: Some(cfg.root().to_path_buf()),
        shell: Some("/bin/sh".to_owned()),
        ..LaunchEnv::default()
    };
    let decision = decide_startup(false, false, &env, &AllBins, &cfg.ourio_dir());
    assert_eq!(decision.plan.mode, EffectiveStackMode::FullStack);
    OurioFrontendHost::from_startup(startup_of(decision))
}

/// Starts the watch and runs the one reload its queued signal triggers.
fn watch_and_run_queued_reload(host: &mut OurioFrontendHost) -> bool {
    let (tx, rx) = channel();
    start_watch(host, RecordingProxy(tx));
    assert_eq!(
        drain_events(&rx, Duration::from_millis(300)),
        1,
        "start_watch queues exactly one reload"
    );
    host.reload_settings()
}

/// The count named by an elevated-keys notice, if that is what is shown.
fn elevated_count(host: &OurioFrontendHost) -> Option<usize> {
    let text = host.settings_notice()?;
    let rest = text.strip_prefix("Ourio settings: ")?;
    let (count, tail) = rest.split_once(' ')?;
    tail.starts_with("elevated key(s)")
        .then(|| count.parse().ok())
        .flatten()
}

#[test]
fn no_settings_file_shows_no_notice_after_the_queued_reload() {
    let cfg = ScratchConfig::new("notice-nofile");
    let mut host = started_host(&cfg);
    assert_eq!(host.settings_notice(), None);

    let redraw = watch_and_run_queued_reload(&mut host);
    assert_eq!(
        host.settings_notice(),
        None,
        "a user who never had a settings file is told nothing"
    );
    assert!(!redraw, "nothing changed, nothing to redraw");
    assert!(!host.reload_settings());
    assert_eq!(host.settings_notice(), None);
}

#[test]
fn file_removed_is_shown_only_on_a_present_to_absent_transition() {
    let cfg = ScratchConfig::new("notice-removed");
    let mut host = started_host(&cfg);
    assert!(
        !host.reload_settings(),
        "absent at start-up and still absent"
    );
    assert_eq!(host.settings_notice(), None);

    let path = cfg.write("settings.toml", WIDTH_300);
    assert!(host.reload_settings());
    assert_eq!(host.settings_notice(), None, "absent to present: no notice");

    std::fs::remove_file(&path).expect("delete");
    assert!(host.reload_settings());
    assert_eq!(host.settings_notice(), Some(REMOVED), "present to absent");
    assert_eq!(ui(&host).1, 220);

    assert!(!host.reload_settings(), "still absent: nothing new");
    assert_eq!(host.settings_notice(), Some(REMOVED), "and still true");

    cfg.write("settings.toml", WIDTH_300);
    assert!(host.reload_settings());
    assert_eq!(host.settings_notice(), None, "the file is back");

    std::fs::remove_file(&path).expect("delete again");
    assert!(host.reload_settings());
    assert_eq!(host.settings_notice(), Some(REMOVED));
}

#[test]
fn file_present_at_start_up_then_deleted_shows_file_removed() {
    let cfg = ScratchConfig::new("notice-present-start");
    let path = cfg.write("settings.toml", WIDTH_300);
    let mut host = started_host(&cfg);
    assert!(!watch_and_run_queued_reload(&mut host));
    assert_eq!(host.settings_notice(), None);

    std::fs::remove_file(&path).expect("delete");
    assert!(host.reload_settings());
    assert_eq!(host.settings_notice(), Some(REMOVED));
}

#[test]
fn start_up_elevated_notice_survives_the_queued_reload() {
    let cfg = ScratchConfig::new("notice-elevated-start");
    cfg.write("settings.toml", OSC52_AND_FILTER);
    let mut host = started_host(&cfg);
    assert_eq!(elevated_count(&host), Some(2));
    let at_start = host.settings_notice().map(str::to_owned);

    let redraw = watch_and_run_queued_reload(&mut host);
    assert_eq!(
        host.settings_notice().map(str::to_owned),
        at_start,
        "the reload 250 ms after start-up changes nothing and erases nothing"
    );
    assert!(!redraw);
}

#[test]
fn elevated_notice_survives_an_unrelated_edit_and_clears_at_defaults() {
    let cfg = ScratchConfig::new("notice-elevated-edit");
    let mut host = active_host(&cfg);
    assert_eq!(host.settings_notice(), None);

    cfg.write("settings.toml", OSC52);
    assert!(host.reload_settings());
    assert_eq!(elevated_count(&host), Some(1));

    // A second, unrelated save 300 ms later must not hide it.
    cfg.write("settings.toml", &format!("{OSC52}\n{WIDTH_300}"));
    assert!(host.reload_settings());
    assert_eq!(ui(&host).1, 300);
    assert_eq!(elevated_count(&host), Some(1), "still off its safe default");

    // The count is the current state, not the size of the last change.
    cfg.write("settings.toml", &format!("{OSC52_AND_FILTER}\n{WIDTH_300}"));
    assert!(host.reload_settings());
    assert_eq!(elevated_count(&host), Some(2));
    cfg.write("settings.toml", &format!("{OSC52}\n{WIDTH_300}"));
    assert!(host.reload_settings());
    assert_eq!(elevated_count(&host), Some(1));

    // Back to the safe defaults: cleared.
    cfg.write("settings.toml", WIDTH_300);
    assert!(host.reload_settings());
    assert_eq!(host.settings_notice(), None);
}

#[test]
fn a_rejection_becomes_primary_and_fixing_it_brings_the_elevated_notice_back() {
    let cfg = ScratchConfig::new("notice-reject-elevated");
    cfg.write("settings.toml", OSC52);
    let mut host = active_host(&cfg);
    let _ = host.reload_settings();
    assert_eq!(elevated_count(&host), Some(1));

    cfg.write("settings.toml", "[terminal.ourio.zellij\n");
    assert!(host.reload_settings());
    assert_eq!(
        host.settings_notice(),
        Some("Ourio settings reload rejected: settings_parse (kept previous settings); 1 elevated key(s) off safe defaults.")
    );

    // The identical valid content again: no key changes, the rejection ends.
    cfg.write("settings.toml", OSC52);
    assert!(host.reload_settings());
    assert_eq!(
        elevated_count(&host),
        Some(1),
        "the kept settings still have the key off its safe default"
    );
}

#[test]
fn start_up_rejection_text_is_kept_by_the_queued_reload() {
    let cfg = ScratchConfig::new("notice-reject-start");
    cfg.write(
        "settings.toml",
        "[terminal.ourio.ui]\nsidebar_width_px = 700\n",
    );
    let mut host = started_host(&cfg);
    let at_start = "Ourio settings file rejected: terminal.ourio.ui.sidebar_width_px ui_sidebar_width_out_of_range (using defaults).";
    assert_eq!(host.settings_notice(), Some(at_start));

    let _ = watch_and_run_queued_reload(&mut host);
    assert_eq!(
        host.settings_notice(),
        Some(at_start),
        "the same failure is not reworded: the defaults are still in force"
    );

    cfg.write("settings.toml", WIDTH_300);
    assert!(host.reload_settings());
    assert_eq!(host.settings_notice(), None);
}

fn startup_of(decision: crate::ourio::startup::StartupDecision) -> OurioStartup {
    OurioStartup {
        mode: EffectiveStackMode::FullStack,
        settings: decision.settings,
        rejection: decision.rejection,
        store: decision.store,
        file_present: decision.file_present,
        file_writable_by_others: decision.file_writable_by_others,
    }
}

#[test]
fn a_rejected_file_present_at_start_up_then_deleted_shows_file_removed() {
    let cfg = ScratchConfig::new("notice-rejected-removed");
    let path = cfg.write("settings.toml", "[terminal.ourio.ui\n");
    let mut host = started_host(&cfg);
    assert!(host.settings_notice().is_some());

    std::fs::remove_file(&path).expect("delete");
    let _ = host.reload_settings();
    assert_eq!(host.settings_notice(), Some(REMOVED));
}

#[test]
fn a_stopped_watch_is_primary_and_never_clears_for_the_process() {
    let cfg = ScratchConfig::new("notice-watch-elevated");
    cfg.write("settings.toml", OSC52);
    let mut host = started_host(&cfg);
    assert_eq!(elevated_count(&host), Some(1));

    assert!(host.on_settings_dir_lost());
    // The defaults are back in force, so no elevated key is off its default.
    let stopped = "Live settings reload stopped (config directory removed).";
    assert_eq!(host.settings_notice(), Some(stopped));
    assert!(!host.on_settings_dir_lost(), "already stopped: nothing new");

    // Later saves are not read, so nothing can change or clear the line.
    cfg.write("settings.toml", "[terminal.ourio.ui\n");
    assert!(!host.reload_settings());
    cfg.write("settings.toml", WIDTH_300);
    assert!(!host.reload_settings());
    assert_eq!(host.settings_notice(), Some(stopped));
    assert!(host.runtime().settings().is_some_and(|settings| !settings
        .terminal
        .ourio
        .zellij
        .osc52_read));
}

#[test]
fn the_debounce_never_arms_in_plain_mode_even_without_a_timer() {
    let mut host =
        OurioFrontendHost::from_startup(OurioStartup::plain(EffectiveStackMode::Plain));
    assert_eq!(host.arm_settings_reload(false), None);
    assert_eq!(host.arm_settings_reload(true), None);
}
