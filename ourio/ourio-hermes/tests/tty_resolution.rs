//! Breadcrumb resolution by tty and profile (`OUR-041`, Slice 1): key
//! derivation, profile search and read hardening.

use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime};

use ourio_hermes::{
    HermesRecoveryError, MAX_BREADCRUMB_BYTES, ProfileName, TtyBreadcrumbResolver,
    tty_breadcrumb_key, validate_resume_directory,
};
use tempfile::{TempDir, tempdir};

const DEVICE: &str = "/dev/pts/7";
const KEY: &str = "tty-dev-pts-7";

fn home() -> TempDir {
    tempdir().expect("tempdir")
}

fn sessions_dir(root: &Path, profile: Option<&str>) -> PathBuf {
    let base = match profile {
        Some(name) => root.join("profiles").join(name),
        None => root.to_path_buf(),
    };
    base.join("terminal-sessions")
}

fn write_crumb(root: &Path, profile: Option<&str>, body: &str) -> PathBuf {
    let dir = sessions_dir(root, profile);
    fs::create_dir_all(&dir).expect("create sessions dir");
    let path = dir.join(KEY);
    fs::write(&path, body).expect("write breadcrumb");
    path
}

fn crumb_json(session: &str, cwd: &str) -> String {
    format!(r#"{{"session_id":"{session}","cwd":"{cwd}","ts":1.5}}"#)
}

/// Makes a directory writable again when a test ends, also when it fails, so
/// that the temporary directory can always be removed.
struct RestoreWritable(PathBuf);

impl Drop for RestoreWritable {
    fn drop(&mut self) {
        let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o700));
    }
}

fn names(list: &[ProfileName]) -> Vec<&str> {
    list.iter().map(ProfileName::as_str).collect()
}

#[test]
fn key_matches_the_hermes_reference_for_real_device_names() {
    // Expected values produced by Hermes's own `_sanitize` for these inputs.
    let long = format!("/dev/{}", "a".repeat(200));
    let long_key = format!("tty-dev-{}", "a".repeat(116));
    let fixtures: [(&str, &str); 12] = [
        ("/dev/pts/3", "tty-dev-pts-3"),
        ("/dev/pts/12", "tty-dev-pts-12"),
        ("/dev/pts/1048576", "tty-dev-pts-1048576"),
        ("/dev/tty1", "tty-dev-tty1"),
        ("/dev/ttys003", "tty-dev-ttys003"),
        ("/dev/pts/3\n", "tty-dev-pts-3"),
        (" /dev/pts/7 ", "tty-dev-pts-7"),
        ("/dev/pts/my tty", "tty-dev-pts-my-tty"),
        ("/dev/tty\u{e9}9", "tty-dev-tty-9"),
        ("//dev//pts//4//", "tty-dev--pts--4"),
        ("\u{1f}/dev/pts/5\u{1c}", "tty-dev-pts-5"),
        ("/dev/pts/9_.-x", "tty-dev-pts-9_.-x"),
    ];
    for (device, expected) in fixtures {
        assert_eq!(
            tty_breadcrumb_key(device).expect("key"),
            expected,
            "device {device:?}"
        );
    }
    assert_eq!(tty_breadcrumb_key(&long).expect("long key"), long_key);
}

#[test]
fn key_refuses_an_empty_device_and_nul() {
    assert!(matches!(
        tty_breadcrumb_key(""),
        Err(HermesRecoveryError::InvalidTtyDevice { .. })
    ));
    assert!(matches!(
        tty_breadcrumb_key("  \n"),
        Err(HermesRecoveryError::InvalidTtyDevice { .. })
    ));
    assert!(matches!(
        tty_breadcrumb_key("/dev/pts/\u{0}3"),
        Err(HermesRecoveryError::InvalidTtyDevice { .. })
    ));
}

#[test]
fn profile_names_follow_the_hermes_rule() {
    let longest = format!("a{}", "b".repeat(63));
    for ok in ["work", "a", "0", "a-b_c", "x9", longest.as_str(), "default"] {
        assert!(ProfileName::new(ok).is_ok(), "{ok:?} must be accepted");
    }
    let too_long = format!("a{}", "b".repeat(64));
    for bad in [
        "",
        "Work",
        "-work",
        "_work",
        "wo rk",
        "wo/rk",
        "..",
        "wo.rk",
        "caf\u{e9}",
        too_long.as_str(),
    ] {
        assert!(
            matches!(
                ProfileName::new(bad),
                Err(HermesRecoveryError::InvalidProfileName { .. })
            ),
            "{bad:?} must be refused"
        );
    }
    assert!(ProfileName::default_profile().is_default());
    assert_eq!(ProfileName::default_profile().as_str(), "default");
    assert!(!ProfileName::new("work").expect("valid").is_default());
}

#[test]
fn a_home_without_profiles_has_only_the_default_profile() {
    let home = home();
    let resolver = TtyBreadcrumbResolver::new(home.path(), DEVICE).expect("resolver");
    assert_eq!(resolver.key(), KEY);
    assert_eq!(resolver.root(), home.path());
    assert_eq!(names(&resolver.profiles().expect("profiles")), ["default"]);
}

#[test]
fn profiles_are_listed_after_the_root_and_bad_entries_are_skipped() {
    let home = home();
    let profiles = home.path().join("profiles");
    for dir in ["work", "alpha", "Upper", "default", "-dash", "has.dot"] {
        fs::create_dir_all(profiles.join(dir)).expect("profile dir");
    }
    fs::write(profiles.join("afile"), b"x").expect("file entry");
    let resolver = TtyBreadcrumbResolver::new(home.path(), DEVICE).expect("resolver");
    assert_eq!(
        names(&resolver.profiles().expect("profiles")),
        ["default", "alpha", "work"]
    );
}

#[test]
fn a_profile_directory_that_is_a_symbolic_link_is_skipped() {
    let home = home();
    let outside = tempdir().expect("outside");
    write_crumb(
        outside.path(),
        None,
        &crumb_json("ses_linked", "/srv/test/x"),
    );
    let profiles = home.path().join("profiles");
    fs::create_dir_all(profiles.join("real")).expect("real profile");
    symlink(outside.path(), profiles.join("linked")).expect("symlink profile");

    let mut resolver = TtyBreadcrumbResolver::new(home.path(), DEVICE).expect("resolver");
    assert_eq!(
        names(&resolver.profiles().expect("profiles")),
        ["default", "real"]
    );
    let linked = ProfileName::new("linked").expect("valid name");
    assert!(
        resolver
            .snapshot()
            .expect("snapshot")
            .get(&linked)
            .is_none()
    );
    assert!(matches!(
        resolver.read(&linked),
        Err(HermesRecoveryError::SymlinkRejected { .. })
    ));
}

#[test]
fn a_symbolic_link_named_profiles_gives_no_profiles() {
    let home = home();
    let outside = tempdir().expect("outside");
    fs::create_dir_all(outside.path().join("work")).expect("outside profile");
    symlink(outside.path(), home.path().join("profiles")).expect("symlink profiles");
    let resolver = TtyBreadcrumbResolver::new(home.path(), DEVICE).expect("resolver");
    assert_eq!(names(&resolver.profiles().expect("profiles")), ["default"]);
}

#[test]
fn a_configured_home_that_is_a_profile_directory_resolves_to_its_root() {
    let home = home();
    let profile_home = home.path().join("profiles").join("work");
    fs::create_dir_all(&profile_home).expect("profile home");
    write_crumb(home.path(), None, &crumb_json("ses_root", "/srv/test/root"));
    write_crumb(
        home.path(),
        Some("work"),
        &crumb_json("ses_work", "/srv/test/work"),
    );

    let resolver = TtyBreadcrumbResolver::new(&profile_home, DEVICE).expect("resolver");
    assert_eq!(resolver.root(), home.path());
    assert_eq!(
        names(&resolver.profiles().expect("profiles")),
        ["default", "work"]
    );
    let root_crumb = resolver
        .read(&ProfileName::default_profile())
        .expect("read root")
        .expect("root breadcrumb");
    assert_eq!(root_crumb.session_id.as_str(), "ses_root");

    // A directory merely called `profiles` with an invalid child name is a root itself.
    let odd = home.path().join("profiles").join("Not-A-Profile");
    fs::create_dir_all(&odd).expect("odd dir");
    let resolver = TtyBreadcrumbResolver::new(&odd, DEVICE).expect("resolver");
    assert_eq!(resolver.root(), odd.as_path());
}

#[test]
fn read_returns_the_breadcrumb_of_the_root_and_of_a_profile() {
    let home = home();
    let root_path =
        write_crumb(home.path(), None, &crumb_json("ses_root_1", "/srv/test/a"));
    write_crumb(
        home.path(),
        Some("work"),
        &crumb_json("ses_work_1", "/srv/test/b"),
    );
    let resolver = TtyBreadcrumbResolver::new(home.path(), DEVICE).expect("resolver");

    let root = resolver
        .read(&ProfileName::default_profile())
        .expect("read")
        .expect("present");
    assert_eq!(root.session_id.as_str(), "ses_root_1");
    assert_eq!(root.cwd.as_deref(), Some(Path::new("/srv/test/a")));
    assert!(root.profile.is_default());
    let meta = fs::metadata(&root_path).expect("metadata");
    assert_eq!(root.identity.inode(), meta.ino());
    assert_eq!(root.identity.modified(), meta.modified().expect("mtime"));

    let work_name = ProfileName::new("work").expect("valid");
    let work = resolver.read(&work_name).expect("read").expect("present");
    assert_eq!(work.session_id.as_str(), "ses_work_1");
    assert_eq!(work.profile, work_name);
}

#[test]
fn read_of_a_missing_breadcrumb_or_home_is_none() {
    let home = home();
    let resolver = TtyBreadcrumbResolver::new(home.path(), DEVICE).expect("resolver");
    let default = ProfileName::default_profile();
    assert!(resolver.read(&default).expect("read").is_none());
    assert!(resolver.identity(&default).expect("identity").is_none());

    let gone = home.path().join("never-created");
    let resolver = TtyBreadcrumbResolver::new(&gone, DEVICE).expect("resolver");
    assert!(resolver.read(&default).expect("read").is_none());
    assert_eq!(names(&resolver.profiles().expect("profiles")), ["default"]);
}

#[test]
fn read_refuses_symbolic_links_at_the_file_and_in_the_directories() {
    let home = home();
    let target = home.path().join("elsewhere");
    fs::write(&target, crumb_json("ses_target", "/srv/test/t")).expect("target");
    let dir = sessions_dir(home.path(), None);
    fs::create_dir_all(&dir).expect("sessions dir");
    symlink(&target, dir.join(KEY)).expect("symlink file");
    let default = ProfileName::default_profile();
    let resolver = TtyBreadcrumbResolver::new(home.path(), DEVICE).expect("resolver");
    assert!(matches!(
        resolver.read(&default),
        Err(HermesRecoveryError::SymlinkRejected { .. })
    ));
    assert!(resolver.identity(&default).expect("identity").is_none());

    let second = tempdir().expect("second home");
    let real = tempdir().expect("real sessions");
    fs::write(
        real.path().join(KEY),
        crumb_json("ses_dirlink", "/srv/test/d"),
    )
    .expect("crumb");
    symlink(real.path(), second.path().join("terminal-sessions")).expect("symlink dir");
    let resolver = TtyBreadcrumbResolver::new(second.path(), DEVICE).expect("resolver");
    assert!(matches!(
        resolver.read(&default),
        Err(HermesRecoveryError::SymlinkRejected { .. })
    ));
}

#[test]
fn read_refuses_oversized_and_non_regular_files() {
    let default = ProfileName::default_profile();

    let big = home();
    let filler = "x".repeat(usize::try_from(MAX_BREADCRUMB_BYTES).expect("fits") + 64);
    write_crumb(
        big.path(),
        None,
        &crumb_json("ses_big", &format!("/srv/{filler}")),
    );
    let resolver = TtyBreadcrumbResolver::new(big.path(), DEVICE).expect("resolver");
    assert!(matches!(
        resolver.read(&default),
        Err(HermesRecoveryError::BreadcrumbTooLarge { .. })
    ));

    let dir_home = home();
    fs::create_dir_all(sessions_dir(dir_home.path(), None).join(KEY)).expect("dir");
    let resolver = TtyBreadcrumbResolver::new(dir_home.path(), DEVICE).expect("resolver");
    assert!(matches!(
        resolver.read(&default),
        Err(HermesRecoveryError::BreadcrumbNotRegularFile { .. })
    ));
    assert!(resolver.identity(&default).expect("identity").is_none());

    let fifo_home = home();
    let fifo_dir = sessions_dir(fifo_home.path(), None);
    fs::create_dir_all(&fifo_dir).expect("sessions dir");
    let status = Command::new("mkfifo")
        .arg(fifo_dir.join(KEY))
        .status()
        .expect("run mkfifo");
    assert!(status.success());
    let resolver =
        TtyBreadcrumbResolver::new(fifo_home.path(), DEVICE).expect("resolver");
    assert!(matches!(
        resolver.read(&default),
        Err(HermesRecoveryError::BreadcrumbNotRegularFile { .. })
    ));
}

#[test]
fn the_resolver_opens_files_read_only() {
    let home = home();
    let body = crumb_json("ses_readonly", "/srv/test/ro");
    let path = write_crumb(home.path(), Some("work"), &body);
    let old = SystemTime::now() - Duration::from_secs(3600);
    fs::File::options()
        .write(true)
        .open(&path)
        .expect("open for mtime")
        .set_modified(old)
        .expect("set mtime");
    let dir = sessions_dir(home.path(), Some("work"));
    fs::set_permissions(&path, fs::Permissions::from_mode(0o400)).expect("chmod file");
    let _writable_again = RestoreWritable(dir.clone());
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o500)).expect("chmod dir");
    let before = fs::metadata(&path).expect("metadata");

    let mut resolver = TtyBreadcrumbResolver::new(home.path(), DEVICE).expect("resolver");
    let work = ProfileName::new("work").expect("valid");
    let crumb = resolver.read(&work).expect("read").expect("present");
    assert_eq!(crumb.session_id.as_str(), "ses_readonly");
    assert!(resolver.snapshot().expect("snapshot").get(&work).is_some());

    let after = fs::metadata(&path).expect("metadata");
    assert_eq!(before.ino(), after.ino());
    assert_eq!(before.modified().expect("m"), after.modified().expect("m"));
    assert_eq!(before.mode(), after.mode());
    assert_eq!(fs::read_to_string(&path).expect("body"), body);
    let listed: Vec<_> = fs::read_dir(&dir)
        .expect("list")
        .map(|e| e.expect("entry").file_name())
        .collect();
    assert_eq!(
        listed.len(),
        1,
        "no file may be created beside the breadcrumb"
    );
}

#[test]
fn breadcrumb_directories_follow_the_plain_rule_not_the_shell_string_rule() {
    let default = ProfileName::default_profile();
    let home = home();
    for dir in [
        "/srv/test/my dir",
        "/srv/test/it's (old) $x & co",
        "/srv/t\u{e9}st",
    ] {
        write_crumb(home.path(), None, &crumb_json("ses_dir", dir));
        let resolver = TtyBreadcrumbResolver::new(home.path(), DEVICE).expect("resolver");
        let crumb = resolver.read(&default).expect("read").expect("present");
        assert_eq!(crumb.cwd.as_deref(), Some(Path::new(dir)), "{dir:?}");
    }
    for bad in ["relative/dir", "/srv/test/../etc", "/srv/te\\nst", ""] {
        write_crumb(home.path(), None, &crumb_json("ses_dir", bad));
        let resolver = TtyBreadcrumbResolver::new(home.path(), DEVICE).expect("resolver");
        assert!(
            matches!(
                resolver.read(&default),
                Err(HermesRecoveryError::InvalidCwd { .. })
            ),
            "{bad:?} must be refused"
        );
    }
    write_crumb(home.path(), None, r#"{"session_id":"ses_nocwd","ts":2}"#);
    let resolver = TtyBreadcrumbResolver::new(home.path(), DEVICE).expect("resolver");
    let crumb = resolver.read(&default).expect("read").expect("present");
    assert!(crumb.cwd.is_none());
}

#[test]
fn read_refuses_invalid_content() {
    let default = ProfileName::default_profile();
    let home = home();
    write_crumb(home.path(), None, &crumb_json("-rf", "/srv/test/a"));
    let resolver = TtyBreadcrumbResolver::new(home.path(), DEVICE).expect("resolver");
    assert!(matches!(
        resolver.read(&default),
        Err(HermesRecoveryError::InvalidSessionId { .. })
    ));
    write_crumb(home.path(), None, "not json");
    assert!(matches!(
        resolver.read(&default),
        Err(HermesRecoveryError::BreadcrumbMalformed { .. })
    ));
}

#[test]
fn an_old_breadcrumb_is_still_read_because_no_clock_is_compared() {
    let home = home();
    let path = write_crumb(home.path(), None, &crumb_json("ses_old", "/srv/test/o"));
    let old = SystemTime::now() - Duration::from_secs(400 * 24 * 60 * 60);
    fs::File::options()
        .write(true)
        .open(&path)
        .expect("open")
        .set_modified(old)
        .expect("set mtime");
    let resolver = TtyBreadcrumbResolver::new(home.path(), DEVICE).expect("resolver");
    let crumb = resolver
        .read(&ProfileName::default_profile())
        .expect("read")
        .expect("present");
    assert_eq!(crumb.session_id.as_str(), "ses_old");
}

#[test]
fn an_invalid_home_is_refused() {
    for bad in ["relative/home", "/srv/../home", ""] {
        assert!(
            matches!(
                TtyBreadcrumbResolver::new(Path::new(bad), DEVICE),
                Err(HermesRecoveryError::InvalidHermesHome { .. })
            ),
            "{bad:?} must be refused"
        );
    }
}

#[test]
fn resume_directories_are_absolute_without_parent_or_control_characters() {
    for ok in [
        "/",
        "/srv/test",
        "/srv/my dir/it's $HOME (x)",
        "/srv/t\u{e9}st",
    ] {
        assert_eq!(
            validate_resume_directory(Path::new(ok)).expect("valid"),
            PathBuf::from(ok)
        );
    }
    for bad in [
        "",
        "srv/test",
        "/srv/../etc",
        "/srv/a\nb",
        "/srv/a\u{7f}b",
        "/srv/\u{1b}[0m",
    ] {
        assert!(
            matches!(
                validate_resume_directory(Path::new(bad)),
                Err(HermesRecoveryError::InvalidCwd { .. })
            ),
            "{bad:?} must be refused"
        );
    }
}
