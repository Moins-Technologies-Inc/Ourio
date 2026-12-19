//! A private environment for tests that start a real program which keeps
//! files in the user's home (`zellij`: cache, configuration, data, state and
//! sockets).
//!
//! Such a test must not touch the user's own files. A test cannot change the
//! environment of its own process safely, and the library under test starts
//! `zellij` with the environment it inherits. So the test runs twice: the
//! first run starts the same test again in a child process whose whole
//! environment is private ([`PrivateEnv::rerun`]), and the real work happens
//! in that child ([`PrivateEnv::of_this_process`]).
//!
//! The private root is created under a short directory, so the path of a
//! Unix socket below it fits the kernel's limit (108 bytes) however long the
//! checkout path or `TMPDIR` is.
#![allow(dead_code)]

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use tempfile::TempDir;

/// Names the private root to the child process.
const ROOT_VAR: &str = "OURIO_HERMES_TEST_PRIVATE_ROOT";

/// Roots that give short paths, in the order they are tried.
const SHORT_ROOTS: [&str; 2] = ["/tmp", "/var/tmp"];

/// Sub-directories of the private root.
const SUBDIRS: [&str; 8] = [
    "home", "cache", "config", "data", "state", "run", "s", "tmp",
];

/// Creates a temporary directory with a short path.
pub fn short_tempdir() -> TempDir {
    for root in SHORT_ROOTS {
        if let Ok(dir) = tempfile::Builder::new().prefix("oh").tempdir_in(root) {
            return dir;
        }
    }
    tempfile::tempdir().expect("temporary directory")
}

/// One private root with everything a program looks for in a home.
pub struct PrivateEnv {
    root: PathBuf,
    /// Present in the process that created the root; removes it at the end.
    owner: Option<TempDir>,
}

impl PrivateEnv {
    /// Creates a new private root (first run of the test).
    pub fn create() -> Self {
        let dir = short_tempdir();
        let root = dir.path().to_path_buf();
        for sub in SUBDIRS {
            fs::create_dir_all(root.join(sub)).expect("private sub-directory");
        }
        Self {
            root,
            owner: Some(dir),
        }
    }

    /// The private root this process was started with (second run), or
    /// `None` in the first run.
    pub fn of_this_process() -> Option<Self> {
        let root = PathBuf::from(std::env::var_os(ROOT_VAR)?);
        let env = Self { root, owner: None };
        // The child must really be private: every variable points below the root.
        for (name, value) in env.vars() {
            if name == "PATH" || name == "SHELL" || name == "TERM" {
                continue;
            }
            assert_eq!(
                std::env::var_os(name).as_deref(),
                Some(value.as_os_str()),
                "{name} is private in the child"
            );
            assert!(
                Path::new(&value).starts_with(&env.root),
                "{name} is below the root"
            );
        }
        Some(env)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Directory of the Unix sockets (`ZELLIJ_SOCKET_DIR`).
    pub fn socket_dir(&self) -> PathBuf {
        self.root.join("s")
    }

    /// The private cache home (`XDG_CACHE_HOME`).
    pub fn cache_home(&self) -> PathBuf {
        self.root.join("cache")
    }

    /// The private Zellij configuration directory (`ZELLIJ_CONFIG_DIR`).
    pub fn zellij_config_dir(&self) -> PathBuf {
        self.root.join("config").join("zellij")
    }

    /// The whole environment of a private process. Nothing is inherited.
    pub fn vars(&self) -> Vec<(&'static str, OsString)> {
        let below = |sub: &str| self.root.join(sub).into_os_string();
        vec![
            ("PATH", OsString::from("/usr/bin:/bin")),
            ("SHELL", OsString::from("/bin/sh")),
            ("TERM", OsString::from("dumb")),
            ("HOME", below("home")),
            ("XDG_CACHE_HOME", below("cache")),
            ("XDG_CONFIG_HOME", below("config")),
            ("XDG_DATA_HOME", below("data")),
            ("XDG_STATE_HOME", below("state")),
            ("XDG_RUNTIME_DIR", below("run")),
            ("ZELLIJ_SOCKET_DIR", below("s")),
            (
                "ZELLIJ_CONFIG_DIR",
                self.zellij_config_dir().into_os_string(),
            ),
            ("TMPDIR", below("tmp")),
            (ROOT_VAR, self.root.clone().into_os_string()),
        ]
    }

    /// A command that sees only the private environment.
    pub fn command(&self, program: impl AsRef<Path>) -> Command {
        let mut cmd = Command::new(program.as_ref());
        cmd.env_clear().envs(self.vars()).stdin(Stdio::null());
        cmd
    }

    /// Runs the test called `test_name` of this test binary again, alone, in
    /// the private environment, and returns what it printed.
    ///
    /// # Panics
    ///
    /// Panics when the child fails or did not run exactly that one test.
    pub fn rerun(&self, test_name: &str) -> Output {
        let exe = std::env::current_exe().expect("path of this test binary");
        let out = self
            .command(exe)
            .args([test_name, "--exact", "--nocapture", "--test-threads=1"])
            .output()
            .expect("start the test again in the private environment");
        let stdout = String::from_utf8_lossy(&out.stdout);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            out.status.success(),
            "{test_name} failed in the private environment:\n{stdout}\n{stderr}"
        );
        assert!(
            stdout.contains("test result: ok. 1 passed; 0 failed; 0 ignored"),
            "exactly the one test ran in the private environment:\n{stdout}\n{stderr}"
        );
        out
    }
}
