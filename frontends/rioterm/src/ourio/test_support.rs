//! Test-only scratch `$XDG_CONFIG_HOME` stand-in for the Ourio settings tests.
//! It never points at a real user profile and is removed on drop.

use std::fs;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static SEQ: AtomicU64 = AtomicU64::new(0);

pub struct ScratchConfig {
    root: PathBuf,
}

impl ScratchConfig {
    pub fn new(tag: &str) -> Self {
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir()
            .join(format!("ourio-rioterm-{}-{seq}-{tag}", std::process::id()));
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&root)
            .expect("create scratch root");
        Self { root }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn ourio_dir(&self) -> PathBuf {
        self.root.join("ourio")
    }

    pub fn create_ourio_dir(&self) -> PathBuf {
        let dir = self.ourio_dir();
        if !dir.exists() {
            fs::DirBuilder::new()
                .mode(0o700)
                .create(&dir)
                .expect("create ourio dir");
        }
        dir
    }

    pub fn write(&self, name: &str, content: &str) -> PathBuf {
        let path = self.create_ourio_dir().join(name);
        fs::write(&path, content).expect("write fixture");
        path
    }

    /// Writes to a temporary name and renames over `name` (an atomic save).
    pub fn write_atomic(&self, name: &str, content: &str) -> PathBuf {
        let dir = self.create_ourio_dir();
        let tmp = dir.join(format!(".{name}.tmp"));
        fs::write(&tmp, content).expect("write temp");
        let path = dir.join(name);
        fs::rename(&tmp, &path).expect("rename over target");
        path
    }
}

impl Drop for ScratchConfig {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}
