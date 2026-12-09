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
fn classify_accepts_only_the_two_settings_files_in_the_watched_directory() {
    let dir = Path::new("/xdg/ourio");
    let data = EventKind::Modify(ModifyKind::Any);
    for kind in [
        EventKind::Create(CreateKind::File),
        data,
        EventKind::Modify(ModifyKind::Name(notify::event::RenameMode::To)),
        EventKind::Remove(RemoveKind::File),
        EventKind::Access(AccessKind::Close(AccessMode::Write)),
    ] {
        for file in ["/xdg/ourio/settings.toml", "/xdg/ourio/stack.toml"] {
            assert_eq!(
                classify(&event(kind, file), dir),
                Some(WatchSignal::SettingsChanged),
                "{kind:?} {file}"
            );
        }
    }
    // A mode or owner change (`chmod`, `chown`) on either file.
    let metadata = EventKind::Modify(ModifyKind::Metadata(
        notify::event::MetadataKind::Permissions,
    ));
    for file in ["/xdg/ourio/settings.toml", "/xdg/ourio/stack.toml"] {
        assert_eq!(
            classify(&event(metadata, file), dir),
            Some(WatchSignal::SettingsChanged),
            "{file}"
        );
    }
    for path in [
        "/xdg/ourio/stack.toml.bak",
        "/xdg/ourio/zellij/stack.toml",
        "/xdg/other/stack.toml",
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

#[test]
fn classify_treats_a_metadata_change_of_the_directory_as_a_settings_change() {
    use notify::event::{MetadataKind, RenameMode};

    let dir = Path::new("/xdg/ourio");
    for kind in [
        MetadataKind::Permissions,
        MetadataKind::Ownership,
        MetadataKind::Any,
    ] {
        assert_eq!(
            classify(
                &event(EventKind::Modify(ModifyKind::Metadata(kind)), "/xdg/ourio"),
                dir
            ),
            Some(WatchSignal::SettingsChanged),
            "{kind:?}"
        );
    }
    // Losing the directory keeps precedence over everything about it.
    for kind in [
        EventKind::Remove(RemoveKind::Folder),
        EventKind::Remove(RemoveKind::Any),
        EventKind::Modify(ModifyKind::Name(RenameMode::From)),
    ] {
        assert_eq!(
            classify(&event(kind, "/xdg/ourio"), dir),
            Some(WatchSignal::DirectoryLost),
            "{kind:?}"
        );
    }
    // Only a metadata event, and only on the directory itself.
    for kind in [
        EventKind::Modify(ModifyKind::Any),
        EventKind::Modify(ModifyKind::Data(notify::event::DataChange::Any)),
        EventKind::Create(CreateKind::Folder),
        EventKind::Access(AccessKind::Close(AccessMode::Write)),
    ] {
        assert_eq!(classify(&event(kind, "/xdg/ourio"), dir), None, "{kind:?}");
    }
    let metadata = EventKind::Modify(ModifyKind::Metadata(MetadataKind::Permissions));
    for path in [
        "/xdg",
        "/xdg/ourio/zellij",
        "/xdg/ourio/other.toml",
        "/xdg/other",
    ] {
        assert_eq!(classify(&event(metadata, path), dir), None, "{path}");
    }
}

#[test]
fn a_write_to_stack_toml_reaches_the_watcher() {
    let cfg = ScratchConfig::new("stack-write");
    let (_w, rx) = watch(&cfg);
    cfg.write("stack.toml", "[stack]\nmode = \"plain\"\n");
    assert_eq!(rx.recv_timeout(DEADLINE), Ok(WatchSignal::SettingsChanged));
}
