//! OUR-037 fix round 4: the banner shows everything that is true in one
//! line, and the signal -> timer -> reload pipeline never loses a save.
//!
//! The tests of items A1 to A3 and A5 to A7 use only behaviour-level entry
//! points, so they ran unchanged against the round-3 code (RED) and the
//! round-4 code (GREEN). The hook and event-loop tests at the end need the
//! round-4 shape.

use std::sync::atomic::Ordering;
use std::sync::mpsc::channel;
use std::sync::Arc;
use std::time::Duration;

use notify::{Event, EventKind};

use super::notice_tests::{started_host, OSC52, WIDTH_300};
use super::tests::{drain_events, ui, RecordingProxy};
use super::*;
use crate::ourio::settings_notice::WatchCondition;
use crate::ourio::test_support::ScratchConfig;
use crate::ourio::watcher::{classify, WatchSignal};

const OUT_OF_RANGE: &str = "[terminal.ourio.ui]\nsidebar_width_px = 9999\n";
const PARSE_ERROR: &str = "[terminal.ourio.ui\n";
const STOPPED: &str = "Live settings reload stopped (config directory removed)";
const UNAVAILABLE: &str = "Live settings reload unavailable (directory watch failed)";

fn text(host: &OurioFrontendHost) -> String {
    host.settings_notice().unwrap_or("<none>").to_owned()
}

// A1 ------------------------------------------------------------------

#[test]
fn a_rejected_reload_then_a_lost_directory_shows_the_stopped_watch_first() {
    let cfg = ScratchConfig::new("r4-reject-lost");
    cfg.write("settings.toml", WIDTH_300);
    let mut host = started_host(&cfg);
    cfg.write("settings.toml", PARSE_ERROR);
    assert!(host.reload_settings());
    assert!(host.on_settings_dir_lost());

    assert_eq!(
        text(&host),
        format!("{STOPPED}; last file rejected: settings_parse."),
        "no reload can ever clear that rejection: the stopped watch must be said"
    );
}

#[test]
fn a_start_up_rejection_with_a_watch_that_cannot_start_says_both() {
    let cfg = ScratchConfig::new("r4-reject-nowatch");
    cfg.write("settings.toml", OUT_OF_RANGE);
    let mut host = started_host(&cfg);
    std::fs::remove_dir_all(cfg.ourio_dir()).expect("remove dir");
    assert!(!host.start_settings_watcher(|_| {}));

    let expected = format!(
        "{UNAVAILABLE}; last file rejected: terminal.ourio.ui.sidebar_width_px ui_sidebar_width_out_of_range."
    );
    assert_eq!(text(&host), expected);

    // The user fixes the file; nothing will ever reload it. The line still
    // says why: live reload is unavailable.
    cfg.write("settings.toml", WIDTH_300);
    assert_eq!(text(&host), expected);
    assert_eq!(ui(&host).1, 220, "defaults stay in force until a restart");
}

// A2 ------------------------------------------------------------------

#[test]
fn using_defaults_is_said_for_as_long_as_no_file_has_loaded() {
    let cfg = ScratchConfig::new("r4-defaults-in-force");
    cfg.write("settings.toml", OUT_OF_RANGE);
    let mut host = started_host(&cfg);
    let out_of_range = "Ourio settings file rejected: terminal.ourio.ui.sidebar_width_px ui_sidebar_width_out_of_range (using defaults).";
    assert_eq!(text(&host), out_of_range);

    cfg.write("settings.toml", PARSE_ERROR);
    let _ = host.reload_settings();
    assert_eq!(
        text(&host),
        "Ourio settings file rejected: settings_parse (using defaults).",
        "a different error does not make 'kept previous settings' true"
    );
    assert_eq!(ui(&host).1, 220);

    cfg.write("settings.toml", OUT_OF_RANGE);
    let _ = host.reload_settings();
    assert_eq!(text(&host), out_of_range);

    // The first successful load ends it; a later rejection keeps what loaded.
    cfg.write("settings.toml", WIDTH_300);
    assert!(host.reload_settings());
    assert_eq!(text(&host), "<none>");
    cfg.write("settings.toml", PARSE_ERROR);
    assert!(host.reload_settings());
    assert_eq!(
        text(&host),
        "Ourio settings reload rejected: settings_parse (kept previous settings)."
    );
    assert_eq!(ui(&host).1, 300);
}

#[test]
fn absent_at_start_then_an_invalid_file_says_using_defaults() {
    let cfg = ScratchConfig::new("r5-absent-invalid");
    let mut host = started_host(&cfg);
    assert_eq!(text(&host), "<none>");

    cfg.write("settings.toml", PARSE_ERROR);
    assert!(host.reload_settings());
    assert_eq!(
        text(&host),
        "Ourio settings file rejected: settings_parse (using defaults).",
        "no file has loaded since start: the defaults are in force"
    );
    assert_eq!(ui(&host).1, 220);

    // A file that loads ends it.
    cfg.write("settings.toml", WIDTH_300);
    assert!(host.reload_settings());
    cfg.write("settings.toml", PARSE_ERROR);
    assert!(host.reload_settings());
    assert_eq!(
        text(&host),
        "Ourio settings reload rejected: settings_parse (kept previous settings)."
    );
}

#[test]
fn rejected_at_start_deleted_then_invalid_again_says_using_defaults() {
    let cfg = ScratchConfig::new("r5-rejected-deleted-invalid");
    cfg.write("settings.toml", OUT_OF_RANGE);
    let mut host = started_host(&cfg);

    std::fs::remove_file(cfg.ourio_dir().join("settings.toml")).expect("remove");
    assert!(host.reload_settings());
    assert_eq!(text(&host), "Ourio settings file removed; using defaults.");

    cfg.write("settings.toml", PARSE_ERROR);
    assert!(host.reload_settings());
    assert_eq!(
        text(&host),
        "Ourio settings file rejected: settings_parse (using defaults).",
        "a load that found no file did not load one"
    );
}

// A3 ------------------------------------------------------------------

#[test]
fn an_invalid_save_cannot_hide_the_elevated_count() {
    let cfg = ScratchConfig::new("r4-elevated-invalid");
    cfg.write("settings.toml", OSC52);
    let mut host = started_host(&cfg);
    assert_eq!(
        text(&host),
        "Ourio settings: 1 elevated key(s) off safe defaults (names in the log)."
    );

    cfg.write("settings.toml", PARSE_ERROR);
    assert!(host.reload_settings());
    assert_eq!(
        text(&host),
        "Ourio settings reload rejected: settings_parse (kept previous settings); 1 elevated key(s) off safe defaults."
    );
}

#[test]
fn losing_the_directory_reverts_the_elevated_keys_so_the_count_is_zero() {
    // Q5: the directory is gone, the defaults are in force, and no elevated
    // key is off its default any more. The count is not hidden: it is zero.
    let cfg = ScratchConfig::new("r4-elevated-lost");
    cfg.write("settings.toml", OSC52);
    let mut host = started_host(&cfg);
    assert!(host.on_settings_dir_lost());
    assert_eq!(text(&host), format!("{STOPPED}."));
    assert_eq!(
        host.runtime().settings(),
        Some(&ourio_host::ourio_settings_adapter::OurioSettings::default())
    );

    // With a rejection as well: the watch and the rejection in one line.
    let cfg = ScratchConfig::new("r4-elevated-all");
    cfg.write("settings.toml", OSC52);
    let mut host = started_host(&cfg);
    cfg.write("settings.toml", PARSE_ERROR);
    assert!(host.reload_settings());
    assert!(host.on_settings_dir_lost());
    assert_eq!(
        text(&host),
        format!("{STOPPED}; last file rejected: settings_parse.")
    );
}

// A5 ------------------------------------------------------------------

#[test]
fn a_lost_timer_recovers_on_the_next_save() {
    let cfg = ScratchConfig::new("r4-lost-timer");
    cfg.write("settings.toml", WIDTH_300);
    let mut host = started_host(&cfg);
    let pending = Arc::clone(&host.live_settings.as_ref().expect("live").pending);
    let (tx, rx) = channel();
    let proxy = RecordingProxy(tx);
    let quiet = Duration::from_millis(100);

    queue_reload(&pending, &proxy);
    assert_eq!(drain_events(&rx, quiet), 1);
    assert_eq!(host.arm_settings_reload(false), Some(RELOAD_DEBOUNCE));

    // The timer is lost: no reload runs. Two more saves arrive.
    cfg.write(
        "settings.toml",
        "[terminal.ourio.ui]\nsidebar_width_px = 400\n",
    );
    queue_reload(&pending, &proxy);
    queue_reload(&pending, &proxy);
    assert_eq!(
        drain_events(&rx, quiet),
        1,
        "a save after the signal was received must reach the event loop again"
    );
    assert_eq!(
        host.arm_settings_reload(false),
        Some(RELOAD_DEBOUNCE),
        "no timer is scheduled, so this signal schedules one"
    );
    assert!(host.reload_settings());
    assert_eq!(ui(&host).1, 400, "the final content is read");
    assert!(!pending.load(Ordering::Acquire));
}

// A6 ------------------------------------------------------------------

#[test]
fn a_late_reload_after_the_directory_is_lost_does_nothing() {
    let cfg = ScratchConfig::new("r4-late-reload");
    cfg.write("settings.toml", WIDTH_300);
    let mut host = started_host(&cfg);
    assert_eq!(ui(&host).1, 300);

    std::fs::remove_dir_all(cfg.ourio_dir()).expect("remove dir");
    assert!(host.on_settings_dir_lost());
    let before = text(&host);
    assert_eq!(
        ui(&host).1,
        220,
        "Q5: losing the directory reverts the live keys"
    );

    assert!(
        !host.reload_settings(),
        "a reload queued before the loss must do nothing"
    );
    assert_eq!(ui(&host).1, 220, "the defaults stay in force");
    assert_eq!(text(&host), before);
    assert_eq!(before, format!("{STOPPED}."));
}

#[test]
fn a_watch_that_could_not_start_does_not_block_a_reload() {
    // Only a stopped watch (directory gone) makes the reload a no-op. No
    // signal arrives without a watch, but a reload that does run still reads.
    let cfg = ScratchConfig::new("r4-unavailable-reload");
    cfg.write("settings.toml", WIDTH_300);
    let mut host = started_host(&cfg);
    host.live_settings.as_mut().expect("live").notices.watch =
        Some(WatchCondition::Unavailable { watch_limit: false });
    cfg.write(
        "settings.toml",
        "[terminal.ourio.ui]\nsidebar_width_px = 400\n",
    );
    assert!(host.reload_settings());
    assert_eq!(ui(&host).1, 400);
    assert_eq!(text(&host), format!("{UNAVAILABLE}."));
}

// A7 ------------------------------------------------------------------

#[test]
fn a_rescan_event_is_treated_as_a_settings_change() {
    let dir = std::path::Path::new("/xdg/ourio");
    let rescan = Event::new(EventKind::Other).set_flag(notify::event::Flag::Rescan);
    assert!(rescan.need_rescan());
    assert_eq!(
        classify(&rescan, dir),
        Some(WatchSignal::SettingsChanged),
        "events were dropped by the kernel queue: the file may have changed"
    );
    // An ordinary `Other` event without the flag is still ignored.
    assert_eq!(classify(&Event::new(EventKind::Other), dir), None);
}

// A4 ------------------------------------------------------------------

/// A host with one signal received and its timer just popped: the state in
/// which `reload_settings` runs.
fn host_about_to_reload(
    tag: &str,
) -> (
    ScratchConfig,
    OurioFrontendHost,
    Arc<std::sync::atomic::AtomicBool>,
    RecordingProxy,
    std::sync::mpsc::Receiver<String>,
) {
    let cfg = ScratchConfig::new(tag);
    cfg.write("settings.toml", WIDTH_300);
    let mut host = started_host(&cfg);
    let pending = Arc::clone(&host.live_settings.as_ref().expect("live").pending);
    let (tx, rx) = channel();
    let proxy = RecordingProxy(tx);
    queue_reload(&pending, &proxy);
    assert_eq!(drain_events(&rx, Duration::from_millis(100)), 1);
    assert_eq!(host.arm_settings_reload(false), Some(RELOAD_DEBOUNCE));
    assert!(
        !pending.load(Ordering::Acquire),
        "received: the flag is clear"
    );
    (cfg, host, pending, proxy, rx)
}

const WIDTH_400: &str = "[terminal.ourio.ui]\nsidebar_width_px = 400\n";

#[test]
fn a_save_just_before_the_read_is_applied_by_this_reload_and_still_signalled() {
    let (cfg, mut host, pending, proxy, rx) = host_about_to_reload("r4-before-read");
    let quiet = Duration::from_millis(100);

    let redraw = host.reload_settings_with(
        || {
            cfg.write("settings.toml", WIDTH_400);
            queue_reload(&pending, &proxy);
            queue_reload(&pending, &proxy);
        },
        || {},
    );
    assert!(redraw);
    assert_eq!(ui(&host).1, 400, "the hook ran before the read");
    assert_eq!(
        drain_events(&rx, quiet),
        1,
        "exactly one new signal is posted"
    );
    assert!(
        pending.load(Ordering::Acquire),
        "the reload must not clear a signal the event loop has not received"
    );

    // The event loop receives it and runs one more, empty, reload.
    assert_eq!(host.arm_settings_reload(false), Some(RELOAD_DEBOUNCE));
    assert!(!pending.load(Ordering::Acquire));
    assert!(!host.reload_settings());
    assert_eq!(drain_events(&rx, quiet), 0);
}

#[test]
fn a_save_during_the_read_is_never_lost() {
    let (cfg, mut host, pending, proxy, rx) = host_about_to_reload("r4-after-read");
    let quiet = Duration::from_millis(100);

    let redraw = host.reload_settings_with(
        || {},
        || {
            cfg.write("settings.toml", WIDTH_400);
            queue_reload(&pending, &proxy);
            queue_reload(&pending, &proxy);
        },
    );
    assert!(!redraw, "this reload had already read the old content");
    assert_eq!(ui(&host).1, 300);
    assert_eq!(
        drain_events(&rx, quiet),
        1,
        "exactly one new signal is posted"
    );
    assert!(pending.load(Ordering::Acquire), "and it is still owed");

    assert_eq!(host.arm_settings_reload(false), Some(RELOAD_DEBOUNCE));
    assert!(host.reload_settings());
    assert_eq!(ui(&host).1, 400, "the save made during the read is read");
}

// A5: the whole pipeline behind a fake scheduler ------------------------

/// The event-loop side of the pipeline, as `application.rs` assembles it:
/// every received signal calls `arm_settings_reload(timer scheduled?)` and
/// schedules the timer when told to; the timer runs `reload_settings`.
pub(super) struct FakeLoop {
    pub(super) host: OurioFrontendHost,
    rx: std::sync::mpsc::Receiver<String>,
    timer_scheduled: bool,
    signals: usize,
    pub(super) timers_scheduled: usize,
}

impl FakeLoop {
    pub(super) fn start(cfg: &ScratchConfig) -> Self {
        let mut host = started_host(cfg);
        let (tx, rx) = channel();
        start_watch(&mut host, RecordingProxy(tx));
        assert!(host.has_settings_watcher());
        Self {
            host,
            rx,
            timer_scheduled: false,
            signals: 0,
            timers_scheduled: 0,
        }
    }

    /// Handle every signal that arrives until the queue is quiet.
    pub(super) fn pump(&mut self) {
        while self.rx.recv_timeout(Duration::from_millis(300)).is_ok() {
            self.signals += 1;
            if let Some(delay) = self.host.arm_settings_reload(self.timer_scheduled) {
                assert_eq!(delay, RELOAD_DEBOUNCE);
                self.timer_scheduled = true;
                self.timers_scheduled += 1;
            }
        }
    }

    /// The timer pops, if one is scheduled. Returns the reload's result.
    pub(super) fn fire(&mut self) -> Option<bool> {
        std::mem::take(&mut self.timer_scheduled).then(|| self.host.reload_settings())
    }

    fn width(&self) -> u16 {
        ui(&self.host).1
    }
}

#[test]
fn pipeline_one_timer_per_burst_and_the_last_content_is_read() {
    let cfg = ScratchConfig::new("r4-pipeline-burst");
    cfg.write("settings.toml", WIDTH_300);
    let mut event_loop = FakeLoop::start(&cfg);

    // The signal posted when the watch starts: one timer, an empty reload.
    event_loop.pump();
    assert_eq!((event_loop.signals, event_loop.timers_scheduled), (1, 1));
    assert_eq!(event_loop.fire(), Some(false));
    assert_eq!(event_loop.fire(), None, "the timer is one-shot");

    for width in 301..341 {
        cfg.write(
            "settings.toml",
            &format!("[terminal.ourio.ui]\nsidebar_width_px = {width}\n"),
        );
    }
    event_loop.pump();
    assert_eq!(
        event_loop.timers_scheduled, 2,
        "40 saves schedule exactly one timer"
    );
    // The events of a burst arrive while the loop is already handling the
    // first: it may be woken more than once, each time absorbed by the timer.
    assert!(event_loop.signals >= 2);
    let signals = event_loop.signals;
    assert_eq!(event_loop.fire(), Some(true));
    assert_eq!(event_loop.width(), 340);

    event_loop.pump();
    assert_eq!(event_loop.signals, signals, "a reload posts nothing itself");
    assert_eq!(event_loop.fire(), None);
}

#[test]
fn pipeline_a_save_while_the_timer_is_scheduled_is_absorbed_and_read() {
    let cfg = ScratchConfig::new("r4-pipeline-absorb");
    cfg.write("settings.toml", WIDTH_300);
    let mut event_loop = FakeLoop::start(&cfg);
    event_loop.pump();
    assert_eq!(event_loop.fire(), Some(false));

    cfg.write("settings.toml", WIDTH_400);
    event_loop.pump();
    assert_eq!(event_loop.timers_scheduled, 2);
    // Still before the timer pops: another save. It reaches the event loop
    // (the flag was cleared on receipt) and is absorbed by the pending timer.
    cfg.write(
        "settings.toml",
        "[terminal.ourio.ui]\nsidebar_width_px = 450\n",
    );
    let signals = event_loop.signals;
    event_loop.pump();
    assert!(
        event_loop.signals > signals,
        "the save reached the event loop"
    );
    assert_eq!(event_loop.timers_scheduled, 2, "no second timer");

    assert_eq!(event_loop.fire(), Some(true));
    assert_eq!(event_loop.width(), 450, "the one reload read the last save");
    assert_eq!(event_loop.fire(), None);

    // The absorbed signal cleared the flag too: the next save is signalled.
    cfg.write("settings.toml", WIDTH_300);
    event_loop.pump();
    assert_eq!(event_loop.timers_scheduled, 3);
    assert_eq!(event_loop.fire(), Some(true));
    assert_eq!(event_loop.width(), 300);
}

#[test]
fn pipeline_recovers_from_a_lost_timer_on_the_next_save() {
    let cfg = ScratchConfig::new("r4-pipeline-lost");
    cfg.write("settings.toml", WIDTH_300);
    let mut event_loop = FakeLoop::start(&cfg);
    event_loop.pump();
    assert_eq!(event_loop.fire(), Some(false));

    cfg.write("settings.toml", WIDTH_400);
    event_loop.pump();
    assert_eq!(event_loop.timers_scheduled, 2);
    // The timer is dropped without ever running the reload.
    event_loop.timer_scheduled = false;
    assert_eq!(event_loop.width(), 300, "nothing was read");

    // Two more saves: a new timer is scheduled and the final content read.
    cfg.write(
        "settings.toml",
        "[terminal.ourio.ui]\nsidebar_width_px = 410\n",
    );
    cfg.write(
        "settings.toml",
        "[terminal.ourio.ui]\nsidebar_width_px = 420\n",
    );
    event_loop.pump();
    assert_eq!(event_loop.timers_scheduled, 3, "live reload is not dead");
    assert_eq!(event_loop.fire(), Some(true));
    assert_eq!(event_loop.width(), 420);
}

#[test]
fn pipeline_stops_cleanly_when_the_directory_is_lost() {
    let cfg = ScratchConfig::new("r4-pipeline-dirlost");
    cfg.write("settings.toml", WIDTH_300);
    let mut event_loop = FakeLoop::start(&cfg);
    event_loop.pump();
    assert_eq!(event_loop.fire(), Some(false));

    std::fs::remove_dir_all(cfg.ourio_dir()).expect("remove dir");
    event_loop.pump();
    assert_eq!(event_loop.timers_scheduled, 2);
    assert_eq!(event_loop.fire(), Some(true), "the stopped notice is drawn");
    assert_eq!(text(&event_loop.host), format!("{STOPPED}."));
    assert_eq!(
        event_loop.width(),
        220,
        "the live keys are back at the defaults"
    );
    assert!(!event_loop.host.has_settings_watcher());

    // A reload that was still queued does nothing at all.
    assert!(!event_loop.host.reload_settings());
    assert_eq!(event_loop.width(), 220);
}

#[test]
fn the_signal_flag_is_never_touched_in_plain_mode() {
    use ourio_stack::EffectiveStackMode;

    use crate::ourio::startup::OurioStartup;

    let mut host =
        OurioFrontendHost::from_startup(OurioStartup::plain(EffectiveStackMode::Plain));
    assert_eq!(host.arm_settings_reload(false), None);
    assert!(!host.reload_settings_with(
        || panic!("plain mode reads nothing"),
        || panic!("plain mode reads nothing")
    ));
    assert!(!host.on_settings_dir_lost());
}
