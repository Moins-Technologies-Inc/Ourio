//! OUR-037 AC-A2..AC-A4: live reload through the frontend host.

use std::os::unix::fs::symlink;
use std::sync::mpsc::channel;
use std::time::Duration;

use ourio_host::ourio_settings_adapter::{OurioSettings, SettingsStore};
use ourio_host::{SidebarDock, SidebarMode};
use ourio_stack::EffectiveStackMode;

use super::*;
use crate::ourio::settings_notice::Rejection;
use crate::ourio::startup::OurioStartup;
use crate::ourio::test_support::ScratchConfig;
use crate::ourio::watcher::WatchSignal;
use crate::ourio::OurioFrontendHost;

pub(super) fn host_for(
    cfg: &ScratchConfig,
    mode: EffectiveStackMode,
) -> OurioFrontendHost {
    let store = SettingsStore::new(cfg.create_ourio_dir());
    let loaded = store.load().ok();
    OurioFrontendHost::from_startup(OurioStartup {
        mode,
        file_present: loaded.as_ref().is_some_and(|loaded| loaded.file_present),
        settings: loaded.map(|loaded| loaded.settings),
        rejection: None,
        store: Some(store),
        file_writable_by_others: Default::default(),
    })
}

pub(super) fn active_host(cfg: &ScratchConfig) -> OurioFrontendHost {
    host_for(cfg, EffectiveStackMode::FullStack)
}

pub(super) fn ui(host: &OurioFrontendHost) -> (SidebarDock, u16, bool) {
    let ws = host.runtime().workspace().expect("active");
    (
        ws.sidebar_dock(),
        ws.sidebar_width_px(),
        ws.overview_enabled(),
    )
}

#[test]
fn start_up_settings_reach_the_runtime() {
    let cfg = ScratchConfig::new("live-start");
    cfg.write(
        "settings.toml",
        "[terminal.ourio.ui]\nsidebar_position = \"right\"\nsidebar_width_px = 360\n",
    );
    let host = active_host(&cfg);
    assert_eq!(ui(&host), (SidebarDock::Right, 360, true));
    assert_eq!(
        host.runtime().workspace().expect("active").sidebar_mode(),
        SidebarMode::Hidden
    );
}

#[test]
fn valid_edit_applies_live_and_requests_a_redraw() {
    let cfg = ScratchConfig::new("live-valid");
    let mut host = active_host(&cfg);
    assert_eq!(ui(&host), (SidebarDock::Left, 220, true));

    cfg.write(
        "settings.toml",
        "[terminal.ourio.ui]\nsidebar_position = \"right\"\nsidebar_width_px = 500\noverview_grid = false\n",
    );
    assert!(host.reload_settings(), "a change needs a redraw");
    assert_eq!(ui(&host), (SidebarDock::Right, 500, false));
    assert!(host.settings_notice().is_none());

    assert!(!host.reload_settings(), "an unchanged file needs no redraw");
}

#[test]
fn atomic_rename_edit_applies_live() {
    let cfg = ScratchConfig::new("live-rename");
    let mut host = active_host(&cfg);
    cfg.write_atomic(
        "settings.toml",
        "[terminal.ourio.ui]\nsidebar_width_px = 333\n",
    );
    assert!(host.reload_settings());
    assert_eq!(ui(&host).1, 333);
}

#[test]
fn invalid_edit_keeps_previous_settings_and_shows_a_redacted_notice() {
    let cfg = ScratchConfig::new("live-invalid");
    cfg.write(
        "settings.toml",
        "[terminal.ourio.ui]\nsidebar_width_px = 400\n",
    );
    let mut host = active_host(&cfg);
    let before = host.runtime().settings().cloned();

    for (body, code) in [
        ("[terminal.ourio.ui\nsidebar_width_px = ", "settings_parse"),
        (
            "[terminal.ourio.ui]\nno_such = \"CANARY-value\"\n",
            "settings_parse",
        ),
        (
            "[terminal.ourio.ui]\nsidebar_width_px = 100000\n",
            "ui_sidebar_width_out_of_range",
        ),
        (
            "[terminal.ourio.ui]\nsidebar_width_px = 700\n",
            "ui_sidebar_width_out_of_range",
        ),
        (
            "[terminal.ourio.atuin]\nsync_token = \"tok-CANARY-2\"\n",
            "atuin_sync_token_file_forbidden",
        ),
    ] {
        cfg.write("settings.toml", body);
        assert!(host.reload_settings(), "the notice needs a redraw: {code}");
        assert_eq!(host.runtime().settings().cloned(), before, "kept: {code}");
        assert_eq!(ui(&host).1, 400, "kept: {code}");
        let notice = host.settings_notice().expect("notice shown").to_owned();
        assert!(notice.contains(code), "{notice}");
        assert!(notice.contains("kept previous settings"), "{notice}");
        assert!(!notice.contains("CANARY"), "{notice}");
    }

    // A truncated write followed by the complete write recovers and clears.
    cfg.write(
        "settings.toml",
        "[terminal.ourio.ui]\nsidebar_width_px = 450\n",
    );
    assert!(host.reload_settings());
    assert_eq!(ui(&host).1, 450);
    assert!(host.settings_notice().is_none(), "cleared by a valid save");
}

#[test]
fn deleting_the_file_reverts_live_keys_to_defaults_with_a_notice() {
    let cfg = ScratchConfig::new("live-delete");
    let path = cfg.write(
        "settings.toml",
        "[terminal.ourio.ui]\nsidebar_position = \"right\"\nsidebar_width_px = 400\noverview_grid = false\n",
    );
    let mut host = active_host(&cfg);
    assert_eq!(ui(&host), (SidebarDock::Right, 400, false));

    std::fs::remove_file(&path).expect("delete");
    assert!(host.reload_settings());
    assert_eq!(ui(&host), (SidebarDock::Left, 220, true));
    assert_eq!(host.runtime().settings(), Some(&OurioSettings::default()));
    assert_eq!(
        host.settings_notice(),
        Some("Ourio settings file removed; using defaults.")
    );

    // Recreating the file applies again and clears the notice.
    cfg.write(
        "settings.toml",
        "[terminal.ourio.ui]\nsidebar_width_px = 300\n",
    );
    assert!(host.reload_settings());
    assert_eq!(ui(&host).1, 300);
    assert!(host.settings_notice().is_none());
}

#[test]
fn file_swapped_for_a_symlink_while_running_keeps_previous_settings() {
    let cfg = ScratchConfig::new("live-symlink");
    let path = cfg.write(
        "settings.toml",
        "[terminal.ourio.ui]\nsidebar_width_px = 400\n",
    );
    let mut host = active_host(&cfg);

    let outside = cfg.root().join("outside.toml");
    std::fs::write(&outside, "[terminal.ourio.zellij]\nosc52_read = true\n")
        .expect("write");
    std::fs::remove_file(&path).expect("remove");
    symlink(&outside, &path).expect("symlink");

    assert!(host.reload_settings());
    assert_eq!(ui(&host).1, 400, "previous settings stay in force");
    assert!(
        !host
            .runtime()
            .settings()
            .expect("active")
            .terminal
            .ourio
            .zellij
            .osc52_read,
        "the symlink target is never applied"
    );
    assert_eq!(
        host.settings_notice(),
        Some("Refusing symlinked or non-regular Ourio settings path.")
    );
}

#[test]
fn start_up_notice_is_shown_and_cleared_by_the_first_valid_save() {
    let cfg = ScratchConfig::new("live-startnotice");
    let store = SettingsStore::new(cfg.create_ourio_dir());
    let mut host = OurioFrontendHost::from_startup(OurioStartup {
        mode: EffectiveStackMode::FullStack,
        settings: Some(OurioSettings::default()),
        rejection: Some(Rejection {
            key: None,
            code: "settings_parse".to_owned(),
        }),
        file_present: true,
        file_writable_by_others: Default::default(),
        store: Some(store),
    });
    let notice = host.settings_notice().expect("start-up notice").to_owned();
    assert!(notice.contains("settings_parse"));
    assert!(host.runtime().has_visual_overlay());

    cfg.write(
        "settings.toml",
        "[terminal.ourio.ui]\nsidebar_width_px = 300\n",
    );
    assert!(host.reload_settings());
    assert!(host.settings_notice().is_none());
}

#[test]
fn watcher_signals_drive_a_reload_end_to_end_in_two_hosts() {
    let cfg = ScratchConfig::new("live-e2e");
    let mut first = active_host(&cfg);
    let mut second = active_host(&cfg);
    let (tx1, rx1) = channel();
    let (tx2, rx2) = channel();
    assert!(first.start_settings_watcher(move |s| {
        let _ = tx1.send(s);
    }));
    assert!(second.start_settings_watcher(move |s| {
        let _ = tx2.send(s);
    }));
    assert!(first.has_settings_watcher() && second.has_settings_watcher());

    cfg.write_atomic(
        "settings.toml",
        "[terminal.ourio.ui]\nsidebar_position = \"right\"\n",
    );
    let deadline = Duration::from_millis(500);
    assert_eq!(rx1.recv_timeout(deadline), Ok(WatchSignal::SettingsChanged));
    assert_eq!(rx2.recv_timeout(deadline), Ok(WatchSignal::SettingsChanged));
    assert!(first.reload_settings());
    assert!(second.reload_settings());
    assert_eq!(ui(&first).0, SidebarDock::Right);
    assert_eq!(ui(&second).0, SidebarDock::Right);
}

#[test]
fn directory_lost_stops_live_reload_with_a_notice() {
    let cfg = ScratchConfig::new("live-dirlost");
    let mut host = active_host(&cfg);
    assert!(host.start_settings_watcher(|_| {}));
    assert!(host.on_settings_dir_lost());
    assert!(!host.has_settings_watcher());
    assert_eq!(
        host.settings_notice(),
        Some("Live settings reload stopped (config directory removed).")
    );
}

#[test]
fn plain_hosts_start_no_watcher_hold_no_settings_and_ignore_edits() {
    for mode in [EffectiveStackMode::Plain, EffectiveStackMode::PlainFallback] {
        let cfg = ScratchConfig::new("live-plain");
        cfg.write(
            "settings.toml",
            "[terminal.ourio.ui]\nsidebar_width_px = 400\n",
        );
        let mut host = host_for(&cfg, mode);
        assert!(host.is_plain());
        assert!(host.runtime().settings().is_none());

        let (tx, rx) = channel();
        assert!(
            !host.start_settings_watcher(move |s: WatchSignal| {
                let _ = tx.send(s);
            }),
            "no watcher thread in plain mode"
        );
        assert!(!host.has_settings_watcher());

        cfg.write(
            "settings.toml",
            "[terminal.ourio.ui]\nsidebar_width_px = 500\n",
        );
        assert!(rx.recv_timeout(Duration::from_millis(200)).is_err());
        assert!(!host.reload_settings());
        assert!(!host.on_settings_dir_lost());
        assert!(host.settings_notice().is_none());
        assert!(host.runtime().settings().is_none());
        assert!(!host.runtime().has_visual_overlay());
    }

    // The plain constructor used by --plain keeps no store at all.
    let mut host =
        OurioFrontendHost::from_startup(OurioStartup::plain(EffectiveStackMode::Plain));
    assert!(!host.start_settings_watcher(|_| {}));
    assert!(!host.reload_settings());
}

#[derive(Clone)]
pub(super) struct RecordingProxy(pub(super) std::sync::mpsc::Sender<String>);

impl crate::event::EventListener for RecordingProxy {
    fn send_event(
        &self,
        event: crate::event::RioEvent,
        _id: rio_backend::event::WindowId,
    ) {
        let _ = self.0.send(format!("{event:?}"));
    }
}

#[test]
fn start_watch_posts_the_debounce_event_and_reports_a_lost_directory() {
    let cfg = ScratchConfig::new("live-proxy");
    let mut host = active_host(&cfg);
    let (tx, rx) = channel();
    start_watch(&mut host, RecordingProxy(tx));
    assert!(host.has_settings_watcher());
    // The signal start_watch posts itself: received, timer runs, no change.
    assert_eq!(
        rx.recv_timeout(Duration::from_millis(500)).as_deref(),
        Ok("PrepareUpdateOurioSettings")
    );
    assert_eq!(host.arm_settings_reload(false), Some(RELOAD_DEBOUNCE));
    assert!(!host.reload_settings());

    cfg.write(
        "settings.toml",
        "[terminal.ourio.ui]\nsidebar_width_px = 300\n",
    );
    assert_eq!(
        rx.recv_timeout(Duration::from_millis(500)).as_deref(),
        Ok("PrepareUpdateOurioSettings")
    );
    assert_eq!(drain_events(&rx, Duration::from_millis(200)), 0);
    assert_eq!(host.arm_settings_reload(false), Some(RELOAD_DEBOUNCE));
    assert!(host.reload_settings());
    assert_eq!(ui(&host).1, 300);

    std::fs::remove_dir_all(cfg.ourio_dir()).expect("remove dir");
    assert_eq!(
        drain_events(&rx, Duration::from_millis(500)),
        1,
        "the event loop is woken once when the directory goes"
    );
    assert_eq!(host.arm_settings_reload(false), Some(RELOAD_DEBOUNCE));
    assert!(host.reload_settings());
    assert!(!host.has_settings_watcher());
    assert_eq!(
        host.settings_notice(),
        Some("Live settings reload stopped (config directory removed).")
    );
    assert_eq!(ui(&host).1, 220, "the live keys are back at the defaults");
    assert!(!host.reload_settings(), "and nothing is read after that");
}

#[test]
fn start_watch_in_plain_mode_starts_nothing() {
    let cfg = ScratchConfig::new("live-proxy-plain");
    let mut host = host_for(&cfg, EffectiveStackMode::Plain);
    let (tx, rx) = channel();
    start_watch(&mut host, RecordingProxy(tx));
    assert!(!host.has_settings_watcher());
    cfg.write(
        "settings.toml",
        "[terminal.ourio.ui]\nsidebar_width_px = 300\n",
    );
    assert!(rx.recv_timeout(Duration::from_millis(200)).is_err());
}

#[test]
fn a_watch_that_cannot_start_leaves_start_up_settings_and_shows_a_notice() {
    let cfg = ScratchConfig::new("live-nowatch");
    cfg.write(
        "settings.toml",
        "[terminal.ourio.ui]\nsidebar_width_px = 300\n",
    );
    let mut host = active_host(&cfg);
    // The directory vanishes between start-up and the watch: inotify fails.
    std::fs::remove_dir_all(cfg.ourio_dir()).expect("remove dir");

    assert!(!host.start_settings_watcher(|_| {}));
    assert!(!host.has_settings_watcher());
    assert_eq!(
        host.settings_notice(),
        Some("Live settings reload unavailable (directory watch failed).")
    );
    assert_eq!(ui(&host).1, 300, "start-up settings still apply");
}

#[test]
fn rewriting_identical_valid_content_after_a_rejection_clears_the_notice() {
    let cfg = ScratchConfig::new("live-clear");
    let valid = "[terminal.ourio.ui]\nsidebar_width_px = 400\n";
    cfg.write("settings.toml", valid);
    let mut host = active_host(&cfg);
    assert!(!host.reload_settings(), "nothing changed yet");

    cfg.write("settings.toml", "[terminal.ourio.ui\n");
    assert!(host.reload_settings());
    assert!(host.settings_notice().is_some());

    cfg.write("settings.toml", valid);
    assert!(
        host.reload_settings(),
        "no key changed, but the cleared notice needs a redraw"
    );
    assert_eq!(host.settings_notice(), None);
    assert!(!host.reload_settings(), "and then nothing more");
}

#[test]
fn reload_rejection_notice_names_the_key_and_code_but_never_the_value() {
    let cfg = ScratchConfig::new("live-key");
    // A file loaded at start-up, so a rejected reload keeps real settings.
    cfg.write(
        "settings.toml",
        "[terminal.ourio.ui]\nsidebar_width_px = 300\n",
    );
    let mut host = active_host(&cfg);
    for (body, expected) in [
        (
            "[terminal.ourio.ui]\nsidebar_width_px = 700\n",
            "Ourio settings reload rejected: terminal.ourio.ui.sidebar_width_px ui_sidebar_width_out_of_range (kept previous settings).",
        ),
        (
            "[terminal.ourio.atuin]\nsync_token = \"tok-CANARY-4\"\n",
            "Ourio settings reload rejected: terminal.ourio.atuin.sync_token atuin_sync_token_file_forbidden (kept previous settings).",
        ),
        (
            "[terminal.ourio.ui]\nCANARY_key = 1\n",
            "Ourio settings reload rejected: settings_parse (kept previous settings).",
        ),
    ] {
        cfg.write("settings.toml", body);
        assert!(host.reload_settings());
        assert_eq!(host.settings_notice(), Some(expected));
    }
}

pub(super) fn drain_events(
    rx: &std::sync::mpsc::Receiver<String>,
    quiet: Duration,
) -> usize {
    let mut count = 0;
    while rx.recv_timeout(quiet).is_ok() {
        count += 1;
    }
    count
}

#[test]
fn a_burst_of_file_events_queues_one_signal_until_the_event_loop_receives_it() {
    let cfg = ScratchConfig::new("live-burst");
    let mut host = active_host(&cfg);
    let (tx, rx) = channel();
    start_watch(&mut host, RecordingProxy(tx));
    let quiet = Duration::from_millis(300);
    assert_eq!(drain_events(&rx, quiet), 1);
    assert_eq!(host.arm_settings_reload(false), Some(RELOAD_DEBOUNCE));
    let _ = host.reload_settings();

    for width in 300..340 {
        cfg.write(
            "settings.toml",
            &format!("[terminal.ourio.ui]\nsidebar_width_px = {width}\n"),
        );
    }
    assert_eq!(
        drain_events(&rx, quiet),
        1,
        "40 saves (several inotify events each) queue exactly one signal"
    );

    assert_eq!(host.arm_settings_reload(false), Some(RELOAD_DEBOUNCE));
    assert!(host.reload_settings());
    assert_eq!(ui(&host).1, 339);
    assert_eq!(
        drain_events(&rx, quiet),
        0,
        "the reload itself queues nothing"
    );

    // A write after the signal was received queues a new one.
    cfg.write(
        "settings.toml",
        "[terminal.ourio.ui]\nsidebar_width_px = 350\n",
    );
    assert_eq!(drain_events(&rx, quiet), 1);
    assert_eq!(host.arm_settings_reload(false), Some(RELOAD_DEBOUNCE));
    assert!(host.reload_settings());
    assert_eq!(ui(&host).1, 350);
}

#[test]
fn an_edit_between_the_start_up_load_and_the_watch_start_is_picked_up() {
    let cfg = ScratchConfig::new("live-gap");
    let mut host = active_host(&cfg);
    // Saved after the start-up load, before the watch exists.
    cfg.write(
        "settings.toml",
        "[terminal.ourio.ui]\nsidebar_width_px = 300\n",
    );

    let (tx, rx) = channel();
    start_watch(&mut host, RecordingProxy(tx));
    assert_eq!(
        rx.recv_timeout(Duration::from_millis(500)).as_deref(),
        Ok("PrepareUpdateOurioSettings"),
        "start_watch posts one reload signal itself"
    );
    assert!(host.reload_settings());
    assert_eq!(ui(&host).1, 300);
}

#[test]
fn the_reload_posted_by_start_watch_is_a_no_op_when_nothing_changed() {
    let cfg = ScratchConfig::new("live-gap-noop");
    cfg.write(
        "settings.toml",
        "[terminal.ourio.ui]\nsidebar_width_px = 300\n",
    );
    let mut host = active_host(&cfg);
    let (tx, rx) = channel();
    start_watch(&mut host, RecordingProxy(tx));
    assert_eq!(drain_events(&rx, Duration::from_millis(300)), 1);
    assert!(!host.reload_settings(), "no change, no redraw");
    assert_eq!(host.settings_notice(), None);
}

#[test]
fn a_signal_schedules_the_timer_unless_one_is_already_scheduled() {
    let cfg = ScratchConfig::new("live-debounce");
    let mut host = active_host(&cfg);
    assert_eq!(RELOAD_DEBOUNCE, Duration::from_millis(250));

    assert_eq!(
        host.arm_settings_reload(false),
        Some(RELOAD_DEBOUNCE),
        "no timer scheduled: schedule one"
    );
    let pending =
        std::sync::Arc::clone(&host.live_settings.as_ref().expect("live").pending);
    let set = || pending.store(true, std::sync::atomic::Ordering::Release);
    let is_set = || pending.load(std::sync::atomic::Ordering::Acquire);
    set();
    assert_eq!(
        host.arm_settings_reload(true),
        None,
        "absorbed by the scheduled timer"
    );
    assert!(!is_set(), "an absorbed signal clears the flag too");
    set();
    assert_eq!(host.arm_settings_reload(true), None, "still absorbed");
    assert!(!is_set());

    // The timer pops: the reload runs and the next signal schedules again.
    let _ = host.reload_settings();
    assert_eq!(host.arm_settings_reload(false), Some(RELOAD_DEBOUNCE));

    // The helper holds no state of its own: it follows the scheduler.
    assert_eq!(host.arm_settings_reload(false), Some(RELOAD_DEBOUNCE));
    assert_eq!(host.arm_settings_reload(true), None);
}

#[test]
fn debounce_never_arms_in_plain_mode() {
    for mode in [EffectiveStackMode::Plain, EffectiveStackMode::PlainFallback] {
        let cfg = ScratchConfig::new("live-debounce-plain");
        let mut host = host_for(&cfg, mode);
        assert_eq!(host.arm_settings_reload(false), None);
        assert!(!host.reload_settings());
        assert_eq!(host.arm_settings_reload(true), None);
    }
}

#[test]
fn start_watch_posts_no_signal_when_the_watch_cannot_start() {
    let cfg = ScratchConfig::new("live-nowatch-proxy");
    let mut host = active_host(&cfg);
    std::fs::remove_dir_all(cfg.ourio_dir()).expect("remove dir");
    let (tx, rx) = channel();
    start_watch(&mut host, RecordingProxy(tx));
    assert!(!host.has_settings_watcher());
    assert_eq!(drain_events(&rx, Duration::from_millis(200)), 0);
    assert!(host.settings_notice().is_some(), "the failure is shown");
}
