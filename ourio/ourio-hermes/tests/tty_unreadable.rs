//! Homes that cannot be looked at (`OUR-041`, review of Slice 1, major 2).
//!
//! One unreadable profile directory must not hide the breadcrumbs of the
//! other homes, and a breadcrumb in a home that could not be looked at when
//! the shell was last idle must never be accepted: nothing tells it from a
//! stale one.

use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use ourio_hermes::{
    BreadcrumbBaseline, BreadcrumbIdentity, BreadcrumbSnapshot, HermesRecoveryError,
    ProfileName, TtyBreadcrumbResolver,
};
use tempfile::tempdir;

const DEVICE: &str = "/dev/pts/6";
const KEY: &str = "tty-dev-pts-6";

fn crumb_path(root: &Path, profile: Option<&str>) -> PathBuf {
    let base = match profile {
        Some(name) => root.join("profiles").join(name),
        None => root.to_path_buf(),
    };
    base.join("terminal-sessions").join(KEY)
}

/// Writes the breadcrumb the way Hermes does: a temporary file, then a rename.
fn write_atomic(root: &Path, profile: Option<&str>, session: &str) {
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
}

/// Takes all permissions from a directory and gives them back when the test
/// ends, also when it fails, so the temporary directory can be removed.
struct Locked(PathBuf);

impl Locked {
    fn lock(dir: &Path) -> Self {
        fs::set_permissions(dir, fs::Permissions::from_mode(0o000)).expect("chmod 000");
        Self(dir.to_path_buf())
    }

    fn unlock(self) {
        drop(self);
    }
}

impl Drop for Locked {
    fn drop(&mut self) {
        let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o700));
    }
}

/// Permission bits do not stop the superuser, so these tests cannot run as root.
fn skip_as_root() -> bool {
    let root = fs::metadata("/proc/self").is_ok_and(|meta| meta.uid() == 0);
    if root {
        eprintln!("SKIPPED: permission bits do not bind the superuser");
    }
    root
}

fn name(profile: &str) -> ProfileName {
    ProfileName::new(profile).expect("valid profile name")
}

fn identity(inode: u64) -> BreadcrumbIdentity {
    BreadcrumbIdentity::new(inode, SystemTime::UNIX_EPOCH + Duration::from_secs(inode))
}

fn snapshot_of(entries: &[(&str, u64)]) -> BreadcrumbSnapshot {
    let mut snapshot = BreadcrumbSnapshot::new();
    for (profile, inode) in entries {
        snapshot.insert(name(profile), identity(*inode));
    }
    snapshot
}

#[test]
fn an_unreadable_profile_directory_does_not_hide_the_other_homes() {
    if skip_as_root() {
        return;
    }
    let home = tempdir().expect("tempdir");
    write_atomic(home.path(), None, "ses_root");
    write_atomic(home.path(), Some("open"), "ses_open");
    write_atomic(home.path(), Some("locked"), "ses_locked");
    let mut resolver = TtyBreadcrumbResolver::new(home.path(), DEVICE).expect("resolver");
    let complete = resolver.snapshot_readable();
    assert!(complete.is_complete());
    assert_eq!(complete.len(), 3);

    let lock = Locked::lock(&home.path().join("profiles").join("locked"));
    let partial = resolver.snapshot_readable();
    assert!(!partial.is_complete());
    assert_eq!(partial.unreadable_count(), 1);
    assert!(partial.is_unreadable(&name("locked")));
    assert!(partial.get(&name("locked")).is_none());
    for readable in ["default", "open"] {
        assert!(!partial.is_unreadable(&name(readable)), "{readable}");
        assert_eq!(
            partial.get(&name(readable)),
            complete.get(&name(readable)),
            "{readable} is still recorded"
        );
    }
    // The strict form reports the failure instead of a partial record.
    assert!(matches!(
        resolver.snapshot(),
        Err(HermesRecoveryError::Io { .. })
    ));
    // A resolver that starts while the home is locked sees the same.
    let mut fresh = TtyBreadcrumbResolver::new(home.path(), DEVICE).expect("resolver");
    assert_eq!(fresh.snapshot_readable(), partial);

    lock.unlock();
    assert_eq!(resolver.snapshot_readable(), complete);
    assert_eq!(resolver.snapshot().expect("readable again"), complete);
}

#[test]
fn a_profile_directory_that_cannot_be_listed_leaves_the_root_readable() {
    if skip_as_root() {
        return;
    }
    let home = tempdir().expect("tempdir");
    write_atomic(home.path(), None, "ses_root");
    write_atomic(home.path(), Some("work"), "ses_work");
    let lock = Locked::lock(&home.path().join("profiles"));

    let mut resolver = TtyBreadcrumbResolver::new(home.path(), DEVICE).expect("resolver");
    let partial = resolver.snapshot_readable();
    assert!(!partial.is_complete());
    assert!(partial.is_unreadable(&name("work")));
    assert!(
        partial.is_unreadable(&name("never-seen")),
        "every named profile"
    );
    assert!(!partial.is_unreadable(&ProfileName::default_profile()));
    assert!(partial.get(&ProfileName::default_profile()).is_some());
    assert_eq!(partial.len(), 1);
    assert!(resolver.snapshot().is_err());

    // The list is read again once the directory can be listed.
    lock.unlock();
    let complete = resolver.snapshot_readable();
    assert!(complete.is_complete());
    assert_eq!(complete.len(), 2);
}

#[test]
fn an_unreadable_root_is_marked_and_nothing_is_reported() {
    if skip_as_root() {
        return;
    }
    let outer = tempdir().expect("tempdir");
    let home = outer.path().join("hermes");
    write_atomic(&home, None, "ses_root");
    write_atomic(&home, Some("work"), "ses_work");
    let _lock = Locked::lock(&home);

    let mut resolver = TtyBreadcrumbResolver::new(&home, DEVICE).expect("resolver");
    let blind = resolver.snapshot_readable();
    assert!(blind.is_empty());
    assert!(blind.is_unreadable(&ProfileName::default_profile()));
    assert!(blind.is_unreadable(&name("work")));
    assert_eq!(blind, BreadcrumbSnapshot::unreadable());
}

#[test]
fn a_stale_breadcrumb_in_a_home_that_was_unreadable_is_never_accepted() {
    if skip_as_root() {
        return;
    }
    let home = tempdir().expect("tempdir");
    write_atomic(home.path(), None, "ses_root_old");
    write_atomic(home.path(), Some("locked"), "ses_stale");
    let lock = Locked::lock(&home.path().join("profiles").join("locked"));
    let mut resolver = TtyBreadcrumbResolver::new(home.path(), DEVICE).expect("resolver");

    // The start record cannot look into `locked`.
    let mut baseline = BreadcrumbBaseline::start(resolver.snapshot_readable());
    lock.unlock();

    // A job runs; the old breadcrumb of `locked` is visible now.
    let seen = resolver.snapshot_readable();
    assert!(seen.get(&name("locked")).is_some());
    assert_eq!(
        baseline.changed(&seen),
        None,
        "nothing tells this breadcrumb from a stale one"
    );
    baseline.adopt_unreadable(&seen);
    assert_eq!(
        baseline.changed(&seen),
        None,
        "what was found counts as old"
    );

    // Hermes writes into that home: this is a change after a real record.
    write_atomic(home.path(), Some("locked"), "ses_fresh");
    let after = resolver.snapshot_readable();
    let (profile, identity) = baseline.changed(&after).expect("a real change");
    assert_eq!(profile, name("locked"));
    assert_eq!(Some(&identity), after.get(&name("locked")));

    // A change in a readable home is accepted while another one is unreadable.
    let relock = Locked::lock(&home.path().join("profiles").join("locked"));
    baseline.record_idle(resolver.snapshot_readable());
    write_atomic(home.path(), None, "ses_root_new");
    let (profile, _) = baseline
        .changed(&resolver.snapshot_readable())
        .expect("the root changed");
    assert!(profile.is_default());
    relock.unlock();
}

#[test]
fn an_idle_record_that_could_not_be_taken_makes_every_home_unknown() {
    // The shell is idle and the root holds A.
    let mut baseline = BreadcrumbBaseline::start(snapshot_of(&[("default", 1)]));
    // A job shorter than a tick writes B and is gone; the idle record of the
    // next tick cannot be taken.
    baseline.record_idle(BreadcrumbSnapshot::unreadable());
    // The next job starts: B is old news, although it differs from A.
    let with_b = snapshot_of(&[("default", 2)]);
    assert_eq!(baseline.changed(&with_b), None);
    baseline.adopt_unreadable(&with_b);
    assert_eq!(baseline.changed(&with_b), None);
    // A write of this job is accepted.
    let with_c = snapshot_of(&[("default", 3)]);
    assert_eq!(
        baseline.changed(&with_c),
        Some((name("default"), identity(3)))
    );
}

#[test]
fn homes_are_adopted_one_by_one_as_they_become_readable() {
    // Nothing could be read at the start.
    let mut baseline = BreadcrumbBaseline::start(BreadcrumbSnapshot::unreadable());

    // First look: the root and `work` are readable, `lab` is not.
    let mut first = snapshot_of(&[("default", 1), ("work", 2)]);
    first.mark_unreadable(name("lab"));
    assert_eq!(baseline.changed(&first), None);
    baseline.adopt_unreadable(&first);
    assert_eq!(baseline.changed(&first), None);

    // `work` changes: accepted. `lab` shows up for the first time: not accepted.
    let second = snapshot_of(&[("default", 1), ("work", 5), ("lab", 9)]);
    assert_eq!(baseline.changed(&second), Some((name("work"), identity(5))));
    baseline.adopt_unreadable(&second);
    let third = snapshot_of(&[("default", 1), ("work", 2), ("lab", 9)]);
    assert_eq!(baseline.changed(&third), None, "lab was adopted as old");
    let fourth = snapshot_of(&[("default", 1), ("work", 2), ("lab", 10)]);
    assert_eq!(baseline.changed(&fourth), Some((name("lab"), identity(10))));

    // A home that held nothing when it was adopted: its first breadcrumb counts.
    let mut blind_root = BreadcrumbBaseline::start(BreadcrumbSnapshot::unreadable());
    blind_root.adopt_unreadable(&BreadcrumbSnapshot::new());
    assert_eq!(
        blind_root.changed(&snapshot_of(&[("work", 4)])),
        Some((name("work"), identity(4)))
    );
}

#[test]
fn marking_a_home_unreadable_drops_what_was_recorded_for_it() {
    let mut snapshot = snapshot_of(&[("default", 1), ("work", 2), ("lab", 3)]);
    snapshot.mark_unreadable(name("work"));
    assert!(snapshot.get(&name("work")).is_none());
    assert_eq!(snapshot.len(), 2);
    assert_eq!(snapshot.unreadable_count(), 1);

    snapshot.mark_profiles_unlisted();
    assert_eq!(snapshot.len(), 1, "only the root is still known");
    assert!(snapshot.is_unreadable(&name("lab")));
    assert_eq!(
        snapshot.unreadable_count(),
        1,
        "one mark for all named profiles"
    );

    // A later record of a home replaces the mark.
    let mut again = BreadcrumbSnapshot::new();
    again.mark_unreadable(name("work"));
    again.insert(name("work"), identity(8));
    assert!(again.is_complete());
    assert_eq!(again.get(&name("work")), Some(&identity(8)));
}
