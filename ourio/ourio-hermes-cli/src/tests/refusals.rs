//! A refused breadcrumb is reported as a reason word and nothing else
//! (review of Slice 1, major 4 c): the library's error text carries the
//! path of the file, and that text must never reach the log.
//!
//! The real host reads real files here, with the log captured at its most
//! verbose level.

use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use ourio_hermes::{ProfileName, TtyBreadcrumbResolver};
use tempfile::{TempDir, tempdir};
use tracing::Level;

use crate::logging::Reason;
use crate::procfs::ShellProbe;
use crate::watch::host::ProcessHost;
use crate::watch::machine::Host;
use crate::zellij::Zellij;

const DEVICE: &str = "/dev/pts/9";
const KEY: &str = "tty-dev-pts-9";
const SHELL_PID: u32 = 77;
/// A directory name that would show in any logged path.
const HOME_NAME: &str = "SENTINELHOME_e1";

/// Everything the log sink received.
#[derive(Clone, Default)]
struct Capture(Arc<Mutex<Vec<u8>>>);

impl Write for Capture {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0
            .lock()
            .map_err(|_| io::Error::other("poisoned"))?
            .extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Capture {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().expect("capture")).into_owned()
    }
}

/// Runs `body` with every log line of this thread captured, trace level
/// included.
fn captured<T>(body: impl FnOnce() -> T) -> (T, String) {
    let capture = Capture::default();
    let writer = capture.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(move || writer.clone())
        .with_max_level(Level::TRACE)
        .with_target(false)
        .finish();
    let value = tracing::subscriber::with_default(subscriber, || {
        tracing::trace!("capture_is_live");
        body()
    });
    (value, capture.text())
}

/// A Hermes home, a fake `/proc` with one shell, and the real host on them.
struct Fixture {
    dir: TempDir,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempdir().expect("tempdir");
        let fixture = Self { dir };
        fs::create_dir_all(fixture.sessions()).expect("sessions dir");
        let shell = fixture.proc_root().join(SHELL_PID.to_string());
        fs::create_dir_all(&shell).expect("pid dir");
        fs::write(
            shell.join("stat"),
            format!(
                "{SHELL_PID} (bash) S 50 {SHELL_PID} {SHELL_PID} 34825 {SHELL_PID} 4194560 \
                 1 2 3 4 5 6 7 8 20 0 1 0 987654 1000000 100\n"
            ),
        )
        .expect("stat file");
        fixture
    }

    fn home(&self) -> PathBuf {
        fs::canonicalize(self.dir.path())
            .expect("canonical tempdir")
            .join(HOME_NAME)
    }

    fn sessions(&self) -> PathBuf {
        self.home().join("terminal-sessions")
    }

    fn crumb(&self) -> PathBuf {
        self.sessions().join(KEY)
    }

    fn proc_root(&self) -> PathBuf {
        self.dir.path().join("proc")
    }

    fn host(&self) -> ProcessHost {
        let (probe, _) =
            ShellProbe::open(&self.proc_root(), SHELL_PID).expect("the fake shell");
        let resolver = TtyBreadcrumbResolver::new(self.home(), DEVICE).expect("resolver");
        ProcessHost::new(
            probe,
            self.proc_root(),
            SHELL_PID,
            resolver,
            Zellij::new("refusals"),
            "3".to_owned(),
        )
    }

    /// Reads the breadcrumb through the real host and returns the refusal
    /// with everything that was logged meanwhile.
    fn refusal(&self) -> (Reason, String) {
        let mut host = self.host();
        let (read, log) = captured(|| host.read(&ProfileName::default_profile()));
        match read {
            Err(reason) => (reason, log),
            Ok(found) => panic!("the breadcrumb was not refused: {found:?}"),
        }
    }
}

/// The log holds the marker line of the capture and nothing that names a
/// file, a directory, the terminal or the content.
fn assert_no_error_text(log: &str, fixture: &Fixture, case: &str) {
    assert!(log.contains("capture_is_live"), "{case}: the capture works");
    let lowered = log.to_lowercase();
    let root = fixture.dir.path().display().to_string().to_lowercase();
    for forbidden in [
        "sentinel",
        root.as_str(),
        "terminal-sessions",
        KEY,
        "/dev/pts",
        "refusing",
        "malformed breadcrumb",
        "not a regular file",
        "exceeds",
        "expected",
        "/",
    ] {
        assert!(
            !lowered.contains(forbidden),
            "{case}: the log must not contain {forbidden:?}:\n{log}"
        );
    }
}

#[test]
fn malformed_json_is_refused_without_its_error_text() {
    let fixture = Fixture::new();
    fs::write(fixture.crumb(), "{\"session_id\": SENTINELCRUMB not json")
        .expect("breadcrumb");
    let (reason, log) = fixture.refusal();
    assert_eq!(reason, Reason::Malformed);
    assert_no_error_text(&log, &fixture, "malformed");
}

#[test]
fn a_symbolic_link_is_refused_without_its_error_text() {
    let fixture = Fixture::new();
    let target = fixture.home().join("SENTINELTARGET.json");
    fs::write(
        &target,
        r#"{"session_id":"ses_via_link","cwd":"/srv/test/w","ts":1}"#,
    )
    .expect("link target");
    symlink(&target, fixture.crumb()).expect("symlink");
    let (reason, log) = fixture.refusal();
    assert_eq!(reason, Reason::SymlinkRejected);
    assert_no_error_text(&log, &fixture, "symlink");
}

#[test]
fn a_directory_and_an_oversized_file_are_refused_without_their_error_text() {
    let fixture = Fixture::new();
    fs::create_dir_all(fixture.crumb()).expect("a directory in the file's place");
    let (reason, log) = fixture.refusal();
    assert_eq!(reason, Reason::NotRegularFile);
    assert_no_error_text(&log, &fixture, "directory");

    let fixture = Fixture::new();
    fs::write(fixture.crumb(), "SENTINELCRUMB ".repeat(4096)).expect("large file");
    let (reason, log) = fixture.refusal();
    assert_eq!(reason, Reason::TooLarge);
    assert_no_error_text(&log, &fixture, "oversized");
}

#[test]
fn an_invalid_session_id_and_directory_are_refused_without_their_error_text() {
    let fixture = Fixture::new();
    fs::write(fixture.crumb(), r#"{"session_id":"SENTINEL bad id"}"#)
        .expect("breadcrumb");
    let (reason, log) = fixture.refusal();
    assert_eq!(reason, Reason::InvalidSession);
    assert_no_error_text(&log, &fixture, "session id");

    let fixture = Fixture::new();
    fs::write(
        fixture.crumb(),
        r#"{"session_id":"ses_ok","cwd":"SENTINEL/../relative"}"#,
    )
    .expect("breadcrumb");
    let (reason, log) = fixture.refusal();
    assert_eq!(reason, Reason::InvalidDirectory);
    assert_no_error_text(&log, &fixture, "directory value");
}

/// Takes all permissions from a directory and gives them back when the test
/// ends, also when it fails, so the temporary directory can be removed.
struct Locked(PathBuf);

impl Locked {
    fn lock(dir: &Path) -> Self {
        fs::set_permissions(dir, fs::Permissions::from_mode(0o000)).expect("chmod 000");
        Self(dir.to_path_buf())
    }
}

impl Drop for Locked {
    fn drop(&mut self) {
        let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o755));
    }
}

/// Permissions do not stop the superuser, so these cases cannot be built.
fn runs_as_superuser() -> bool {
    let superuser = fs::metadata("/proc/self").is_ok_and(|meta| meta.uid() == 0);
    if superuser {
        eprintln!("SKIPPED: a locked directory does not stop the superuser");
    }
    superuser
}

fn lines_with<'a>(log: &'a str, event: &str) -> Vec<&'a str> {
    log.lines().filter(|line| line.contains(event)).collect()
}

#[test]
fn a_home_that_cannot_be_looked_at_is_reported_once_as_a_reason_word() {
    if runs_as_superuser() {
        return;
    }
    let fixture = Fixture::new();
    let work = fixture.home().join("profiles").join("work");
    fs::create_dir_all(work.join("terminal-sessions")).expect("profile");
    let mut host = fixture.host();

    let (first, log) = captured(|| host.snapshot());
    assert!(first.is_complete());
    assert!(
        lines_with(&log, "snapshot_").is_empty(),
        "nothing to say: {log}"
    );

    let locked = Locked::lock(&work);
    let (blind, log) = captured(|| host.snapshot());
    assert!(!blind.is_complete());
    let said = lines_with(&log, "snapshot_incomplete");
    assert_eq!(said.len(), 1, "{log}");
    for field in ["WARN", "reason=\"home_unreadable\"", "count=1", "pane_id=3"] {
        assert!(
            said.iter().all(|line| line.contains(field)),
            "{field}: {log}"
        );
    }
    assert_no_error_text(&log, &fixture, "unreadable home");
    assert!(!log.contains("work"), "no profile name: {log}");

    // The same state at the next tick is not said again.
    let (_, log) = captured(|| host.snapshot());
    assert!(lines_with(&log, "snapshot_").is_empty(), "{log}");

    drop(locked);
    let (again, log) = captured(|| host.snapshot());
    assert!(again.is_complete());
    assert_eq!(lines_with(&log, "snapshot_complete").len(), 1, "{log}");
    assert_no_error_text(&log, &fixture, "readable again");
}

#[test]
fn a_profile_directory_that_cannot_be_listed_is_reported_as_its_own_reason() {
    if runs_as_superuser() {
        return;
    }
    let fixture = Fixture::new();
    let profiles = fixture.home().join("profiles");
    fs::create_dir_all(profiles.join("work").join("terminal-sessions")).expect("profile");
    fs::write(
        fixture.crumb(),
        r#"{"session_id":"ses_root","cwd":"/srv/test/w","ts":1}"#,
    )
    .expect("root breadcrumb");
    let _locked = Locked::lock(&profiles);
    let mut host = fixture.host();

    let (partial, log) = captured(|| host.snapshot());
    assert!(partial.profiles_unlisted());
    assert_eq!(partial.len(), 1, "the root is still recorded");
    let said = lines_with(&log, "snapshot_incomplete");
    assert_eq!(said.len(), 1, "{log}");
    assert!(
        said.iter()
            .all(|line| line.contains("reason=\"profiles_unlisted\"")),
        "{log}"
    );
    assert_no_error_text(&log, &fixture, "unlisted profiles");
}

/// The control of this file: the same capture does show a path when one is
/// logged, so the assertions above can fail.
#[test]
fn the_capture_would_show_a_logged_error_text() {
    let fixture = Fixture::new();
    let path: &Path = &fixture.crumb();
    let ((), log) = captured(|| tracing::debug!(error = %path.display(), "probe"));
    assert!(log.contains(HOME_NAME) && log.contains(KEY), "{log}");
}
