//! OUR-037 AC-A2/AC-A3: the directory watch on `$XDG_CONFIG_HOME/ourio`.

use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver};
use std::time::Duration;

use notify::event::{AccessKind, AccessMode, CreateKind, ModifyKind, RemoveKind};
use notify::{Event, EventKind};

use super::*;
use crate::ourio::test_support::ScratchConfig;

/// AC-A2 bound: an edit reaches every watcher within 500 ms.
const DEADLINE: Duration = Duration::from_millis(500);
const QUIET: Duration = Duration::from_millis(200);

fn watch(cfg: &ScratchConfig) -> (OurioSettingsWatcher, Receiver<WatchSignal>) {
    let (tx, rx) = channel();
    let watcher = OurioSettingsWatcher::start(&cfg.create_ourio_dir(), move |signal| {
        let _ = tx.send(signal);
    })
    .expect("inotify watch starts");
    (watcher, rx)
}

fn drain(rx: &Receiver<WatchSignal>) {
    while rx.recv_timeout(QUIET).is_ok() {}
}

fn event(kind: EventKind, path: &str) -> Event {
    Event::new(kind).add_path(PathBuf::from(path))
}

#[test]
fn classify_accepts_only_settings_toml_in_the_watched_directory() {
    let dir = Path::new("/xdg/ourio");
    let data = EventKind::Modify(ModifyKind::Any);
    for kind in [
        EventKind::Create(CreateKind::File),
        data,
        EventKind::Modify(ModifyKind::Name(notify::event::RenameMode::To)),
        EventKind::Remove(RemoveKind::File),
        EventKind::Access(AccessKind::Close(AccessMode::Write)),
    ] {
        assert_eq!(
            classify(&event(kind, "/xdg/ourio/settings.toml"), dir),
            Some(WatchSignal::SettingsChanged),
            "{kind:?}"
        );
    }
    for path in [
        "/xdg/ourio/stack.toml",
        "/xdg/ourio/.settings.toml.tmp",
        "/xdg/ourio/settings.toml.bak",
        "/xdg/ourio/zellij/settings.toml",
        "/xdg/other/settings.toml",
    ] {
        assert_eq!(classify(&event(data, path), dir), None, "{path}");
    }
    // Reads (including Ourio's own reload) never trigger a reload.
    for kind in [
        EventKind::Access(AccessKind::Open(AccessMode::Any)),
        EventKind::Access(AccessKind::Read),
        EventKind::Access(AccessKind::Close(AccessMode::Read)),
    ] {
        assert_eq!(
            classify(&event(kind, "/xdg/ourio/settings.toml"), dir),
            None,
            "{kind:?}"
        );
    }
}

#[test]
fn classify_reports_the_watched_directory_being_removed_or_moved() {
    let dir = Path::new("/xdg/ourio");
    for kind in [
        EventKind::Remove(RemoveKind::Folder),
        EventKind::Remove(RemoveKind::Any),
        EventKind::Modify(ModifyKind::Name(notify::event::RenameMode::Any)),
    ] {
        assert_eq!(
            classify(&event(kind, "/xdg/ourio"), dir),
            Some(WatchSignal::DirectoryLost),
            "{kind:?}"
        );
    }
    assert_eq!(
        classify(
            &event(EventKind::Modify(ModifyKind::Any), "/xdg/ourio"),
            dir
        ),
        None
    );
}

#[test]
fn two_watchers_each_receive_one_in_place_edit_within_500_ms() {
    let cfg = ScratchConfig::new("twowatch");
    let (_w1, rx1) = watch(&cfg);
    let (_w2, rx2) = watch(&cfg);

    cfg.write(
        "settings.toml",
        "[terminal.ourio.ui]\nsidebar_width_px = 300\n",
    );
    assert_eq!(rx1.recv_timeout(DEADLINE), Ok(WatchSignal::SettingsChanged));
    assert_eq!(rx2.recv_timeout(DEADLINE), Ok(WatchSignal::SettingsChanged));
}

#[test]
fn atomic_rename_save_is_detected() {
    let cfg = ScratchConfig::new("rename");
    let (_w, rx) = watch(&cfg);
    cfg.write_atomic(
        "settings.toml",
        "[terminal.ourio.ui]\nsidebar_width_px = 300\n",
    );
    assert_eq!(rx.recv_timeout(DEADLINE), Ok(WatchSignal::SettingsChanged));
}

#[test]
fn deletion_is_detected_and_the_directory_stays_watched() {
    let cfg = ScratchConfig::new("delete");
    let path = cfg.write("settings.toml", "");
    let (_w, rx) = watch(&cfg);

    std::fs::remove_file(&path).expect("delete");
    assert_eq!(rx.recv_timeout(DEADLINE), Ok(WatchSignal::SettingsChanged));
    drain(&rx);

    // Recreating the file after the deletion is still seen.
    cfg.write(
        "settings.toml",
        "[terminal.ourio.ui]\noverview_grid = false\n",
    );
    assert_eq!(rx.recv_timeout(DEADLINE), Ok(WatchSignal::SettingsChanged));
}

#[test]
fn other_files_in_the_directory_cause_no_signal() {
    let cfg = ScratchConfig::new("others");
    let (_w, rx) = watch(&cfg);
    cfg.write("stack.toml", "[stack]\nmode = \"plain\"\n");
    cfg.write("notes.txt", "hello");
    std::fs::create_dir(cfg.ourio_dir().join("zellij")).expect("mkdir");
    std::fs::write(cfg.ourio_dir().join("zellij").join("settings.toml"), "x")
        .expect("write");
    assert!(
        rx.recv_timeout(QUIET).is_err(),
        "no wake-up for unrelated files"
    );
}

#[test]
fn removing_the_watched_directory_reports_directory_lost_without_panicking() {
    let cfg = ScratchConfig::new("dirlost");
    let (_w, rx) = watch(&cfg);
    std::fs::remove_dir_all(cfg.ourio_dir()).expect("remove dir");
    assert_eq!(rx.recv_timeout(DEADLINE), Ok(WatchSignal::DirectoryLost));
}

#[test]
fn starting_a_watch_on_a_missing_directory_is_an_error_not_a_panic() {
    let cfg = ScratchConfig::new("missingdir");
    let result = OurioSettingsWatcher::start(&cfg.ourio_dir(), |_| {});
    assert!(result.is_err());
}
