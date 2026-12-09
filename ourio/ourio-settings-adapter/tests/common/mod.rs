//! Shared fixtures for the settings store tests: a private scratch directory
//! that stands in for `$XDG_CONFIG_HOME` and is removed on drop.

#![allow(dead_code)]

use std::fs;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static SEQ: AtomicU64 = AtomicU64::new(0);

/// Scratch `$XDG_CONFIG_HOME` stand-in; never points at a real user profile.
pub struct ScratchConfig {
    root: PathBuf,
}

impl ScratchConfig {
    /// Creates `<tmp>/ourio-settings-<pid>-<seq>-<tag>` (mode `0700`).
    pub fn new(tag: &str) -> Self {
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir()
            .join(format!("ourio-settings-{}-{seq}-{tag}", std::process::id()));
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&root)
            .expect("create scratch config root");
        Self { root }
    }

    /// The scratch root (parent of the `ourio` directory).
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// `<root>/ourio`, not created.
    pub fn ourio_dir(&self) -> PathBuf {
        self.root.join("ourio")
    }

    /// Creates `<root>/ourio` (mode `0700`) and returns it.
    pub fn create_ourio_dir(&self) -> PathBuf {
        let dir = self.ourio_dir();
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&dir)
            .expect("create ourio dir");
        dir
    }

    /// Writes `<root>/ourio/<name>` with mode `0600`, creating the directory.
    pub fn write(&self, name: &str, content: &[u8]) -> PathBuf {
        let dir = self.ourio_dir();
        if !dir.exists() {
            self.create_ourio_dir();
        }
        let path = dir.join(name);
        fs::write(&path, content).expect("write fixture file");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600))
            .expect("chmod fixture file");
        path
    }
}

impl Drop for ScratchConfig {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

/// A recognisable fake credential; tests assert it never appears in output.
pub const FAKE_TOKEN: &str = "tok-CANARY-9f3b7a1e55d24c0f";

/// Asserts that neither `Display` nor `Debug` of `value` leaks [`FAKE_TOKEN`].
pub fn assert_no_token<T: std::fmt::Display + std::fmt::Debug>(value: &T) {
    let shown = format!("{value} {value:?} {value:#?}");
    assert!(
        !shown.contains(FAKE_TOKEN) && !shown.contains("CANARY"),
        "credential leaked into error text"
    );
}
