//! The baseline rule of plan `OUR-041`, section 1.5 A3: a breadcrumb is
//! accepted only when its identity (inode and modification time) differs from
//! the record taken at the last moment the shell was known to be idle.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use ourio_hermes::{
    BreadcrumbBaseline, BreadcrumbSnapshot, ProfileName, TtyBreadcrumbResolver,
};
use tempfile::{TempDir, tempdir};

const DEVICE: &str = "/dev/pts/4";
const KEY: &str = "tty-dev-pts-4";

fn crumb_path(root: &Path, profile: Option<&str>) -> PathBuf {
    let base = match profile {
        Some(name) => root.join("profiles").join(name),
        None => root.to_path_buf(),
    };
    base.join("terminal-sessions").join(KEY)
}

/// Writes the breadcrumb the way Hermes does: a temporary file, then a rename,
/// so every write has a new inode.
fn write_atomic(root: &Path, profile: Option<&str>, session: &str) -> PathBuf {
    let path = crumb_path(root, profile);
    let dir = path.parent().expect("parent");
    fs::create_dir_all(dir).expect("sessions dir");
    let tmp = dir.join(format!(".{KEY}.tmp"));
    fs::write(
        &tmp,
        format!(r#"{{"session_id":"{session}","cwd":"/srv/test/w","ts":1}}"#),
    )
    .expect("write tmp");
    fs::rename(&tmp, &path).expect("rename");
    path
}

fn set_mtime(path: &Path, when: SystemTime) {
    fs::File::options()
        .write(true)
        .open(path)
        .expect("open")
        .set_modified(when)
        .expect("set mtime");
}

fn fixture() -> (TempDir, TtyBreadcrumbResolver) {
    let home = tempdir().expect("tempdir");
    let resolver = TtyBreadcrumbResolver::new(home.path(), DEVICE).expect("resolver");
    (home, resolver)
}

fn work() -> ProfileName {
    ProfileName::new("work").expect("valid")
}

#[test]
fn the_start_record_is_the_baseline_and_an_untouched_file_never_changes() {
    // Criterion 6: a stale breadcrumb left on a reused pts number.
    let (home, mut resolver) = fixture();
    write_atomic(home.path(), None, "ses_stale");
    let baseline = BreadcrumbBaseline::start(resolver.snapshot().expect("start"));
    for _ in 0..3 {
        let now = resolver.snapshot().expect("snapshot");
        assert!(baseline.changed(&now).is_none());
    }
}

#[test]
fn a_rewrite_after_the_start_record_is_a_change() {
    let (home, mut resolver) = fixture();
    write_atomic(home.path(), None, "ses_before");
    let baseline = BreadcrumbBaseline::start(resolver.snapshot().expect("start"));

    let path = write_atomic(home.path(), None, "ses_after");
    let now = resolver.snapshot().expect("snapshot");
    let (profile, identity) = baseline.changed(&now).expect("changed");
    assert!(profile.is_default());
    assert_eq!(
        Some(identity),
        resolver.identity(&profile).expect("identity"),
        "the reported identity is the current one of {}",
        path.display()
    );
}

#[test]
fn a_file_that_appears_after_the_start_record_is_a_change() {
    let (home, mut resolver) = fixture();
    let baseline = BreadcrumbBaseline::start(resolver.snapshot().expect("start"));
    assert!(baseline.changed(&resolver.snapshot().expect("s")).is_none());
    write_atomic(home.path(), None, "ses_new");
    let now = resolver.snapshot().expect("snapshot");
    assert!(baseline.changed(&now).is_some());
}

#[test]
fn modification_time_alone_and_inode_alone_each_count_as_a_change() {
    let (home, mut resolver) = fixture();
    let path = write_atomic(home.path(), None, "ses_one");
    let fixed = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    set_mtime(&path, fixed);
    let baseline = BreadcrumbBaseline::start(resolver.snapshot().expect("start"));

    // Same inode, new modification time.
    set_mtime(&path, fixed + Duration::from_nanos(1));
    assert!(baseline.changed(&resolver.snapshot().expect("s")).is_some());

    // New inode, same modification time as the baseline.
    set_mtime(&path, fixed);
    assert!(baseline.changed(&resolver.snapshot().expect("s")).is_none());
    let replaced = write_atomic(home.path(), None, "ses_two");
    set_mtime(&replaced, fixed);
    assert!(baseline.changed(&resolver.snapshot().expect("s")).is_some());
}

#[test]
fn an_idle_record_moves_the_baseline() {
    let (home, mut resolver) = fixture();
    write_atomic(home.path(), None, "ses_first");
    let mut baseline = BreadcrumbBaseline::start(resolver.snapshot().expect("start"));

    write_atomic(home.path(), None, "ses_second");
    assert!(baseline.changed(&resolver.snapshot().expect("s")).is_some());

    // The shell is seen idle: whatever is on disk now is old news.
    baseline.record_idle(resolver.snapshot().expect("idle"));
    assert!(baseline.changed(&resolver.snapshot().expect("s")).is_none());

    // A write after the last idle record is found even if the watcher sees the
    // job only later.
    write_atomic(home.path(), None, "ses_third");
    assert!(baseline.changed(&resolver.snapshot().expect("s")).is_some());
}

#[test]
fn a_removed_breadcrumb_is_not_a_change() {
    let (home, mut resolver) = fixture();
    let path = write_atomic(home.path(), None, "ses_gone");
    let baseline = BreadcrumbBaseline::start(resolver.snapshot().expect("start"));
    fs::remove_file(path).expect("remove");
    let now = resolver.snapshot().expect("snapshot");
    assert!(now.is_empty());
    assert!(baseline.changed(&now).is_none());
}

#[test]
fn when_two_homes_change_the_newest_wins() {
    let (home, mut resolver) = fixture();
    fs::create_dir_all(home.path().join("profiles").join("work")).expect("profile");
    let baseline = BreadcrumbBaseline::start(resolver.snapshot().expect("start"));

    let root = write_atomic(home.path(), None, "ses_root");
    let profile = write_atomic(home.path(), Some("work"), "ses_work");
    let base = SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000);
    set_mtime(&root, base);
    set_mtime(&profile, base + Duration::from_secs(2));
    let now = resolver.snapshot().expect("snapshot");
    assert_eq!(now.len(), 2);
    assert_eq!(baseline.changed(&now).expect("changed").0, work());

    set_mtime(&root, base + Duration::from_secs(5));
    let now = resolver.snapshot().expect("snapshot");
    assert!(baseline.changed(&now).expect("changed").0.is_default());
}

#[test]
fn only_the_changed_home_is_reported_when_another_holds_a_newer_stale_file() {
    let (home, mut resolver) = fixture();
    let stale = write_atomic(home.path(), Some("work"), "ses_stale_newer");
    let root = write_atomic(home.path(), None, "ses_root_old");
    let base = SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000);
    set_mtime(&stale, base + Duration::from_secs(900));
    set_mtime(&root, base);
    let baseline = BreadcrumbBaseline::start(resolver.snapshot().expect("start"));

    let rewritten = write_atomic(home.path(), None, "ses_root_new");
    set_mtime(&rewritten, base + Duration::from_secs(10));
    let now = resolver.snapshot().expect("snapshot");
    assert!(baseline.changed(&now).expect("changed").0.is_default());
}

#[test]
fn a_profile_created_after_the_start_is_found_by_later_snapshots() {
    let (home, mut resolver) = fixture();
    let baseline = BreadcrumbBaseline::start(resolver.snapshot().expect("start"));
    assert!(resolver.snapshot().expect("s").is_empty());

    write_atomic(home.path(), Some("work"), "ses_late_profile");
    let now = resolver.snapshot().expect("snapshot");
    assert!(now.get(&work()).is_some());
    assert_eq!(baseline.changed(&now).expect("changed").0, work());
}

#[test]
fn snapshots_can_be_built_by_hand() {
    let (home, resolver) = fixture();
    write_atomic(home.path(), None, "ses_manual");
    let default = ProfileName::default_profile();
    let identity = resolver
        .identity(&default)
        .expect("identity")
        .expect("present");

    let mut snapshot = BreadcrumbSnapshot::new();
    assert!(snapshot.is_empty());
    snapshot.insert(default.clone(), identity);
    assert_eq!(snapshot.len(), 1);
    assert_eq!(snapshot.get(&default), Some(&identity));

    let empty_baseline = BreadcrumbBaseline::start(BreadcrumbSnapshot::new());
    assert_eq!(empty_baseline.changed(&snapshot), Some((default, identity)));
}
