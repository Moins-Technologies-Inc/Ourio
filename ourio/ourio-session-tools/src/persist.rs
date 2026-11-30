//! Atomic `0600` symlink-rejecting file persistence helpers.

use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::error::SessionToolError;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);
const MAX_TEMP_ATTEMPTS: usize = 64;

struct TempFileGuard {
    path: PathBuf,
    armed: bool,
}

impl TempFileGuard {
    fn new(path: PathBuf) -> Self {
        Self { path, armed: true }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        if self.armed {
            let _ = fs::remove_file(&self.path);
        }
    }
}

fn validate_target_path(path: &Path) -> Result<&Path, SessionToolError> {
    if path.file_name().is_none() {
        return Err(SessionToolError::Io(io::Error::new(
            ErrorKind::InvalidInput,
            "target path must include a file name",
        )));
    }
    let parent = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    let parent_meta = fs::symlink_metadata(parent)?;
    if parent_meta.file_type().is_symlink() || !parent_meta.is_dir() {
        return Err(SessionToolError::Io(io::Error::new(
            ErrorKind::InvalidInput,
            "parent directory must be an existing real directory, not a symlink",
        )));
    }
    Ok(parent)
}

fn ensure_target_is_not_symlink_or_non_regular(
    path: &Path,
) -> Result<(), SessionToolError> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(SessionToolError::Io(io::Error::new(
                    ErrorKind::InvalidInput,
                    "refusing to write through a symlink target",
                )));
            }
            if !meta.file_type().is_file() {
                return Err(SessionToolError::Io(io::Error::new(
                    ErrorKind::InvalidInput,
                    "refusing to overwrite a non-regular file target",
                )));
            }
            Ok(())
        }
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(()),
        Err(err) => Err(SessionToolError::Io(err)),
    }
}

fn create_sibling_temp_file(
    parent: &Path,
) -> Result<(File, TempFileGuard), SessionToolError> {
    let pid = std::process::id();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0u128, |d| d.as_nanos());

    for _ in 0..MAX_TEMP_ATTEMPTS {
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let candidate = parent.join(format!(".ourio-tmp-{pid}-{nanos}-{seq}.tmp"));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&candidate)
        {
            Ok(file) => {
                let guard = TempFileGuard::new(candidate);
                // Enforce exact 0o600 even under restrictive or unusual process umasks.
                file.set_permissions(fs::Permissions::from_mode(0o600))?;
                return Ok((file, guard));
            }
            Err(err) if err.kind() == ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(SessionToolError::Io(err)),
        }
    }

    Err(SessionToolError::Io(io::Error::new(
        ErrorKind::AlreadyExists,
        "failed to allocate unique sibling temporary file",
    )))
}

/// Atomically persists `contents` to `path` with `0o600` permissions, refusing symlinks
/// and non-regular targets, syncing file and parent directory, and cleaning up on error.
pub(crate) fn write_atomic_0600(
    path: &Path,
    contents: &[u8],
) -> Result<(), SessionToolError> {
    let parent = validate_target_path(path)?;
    ensure_target_is_not_symlink_or_non_regular(path)?;

    let (mut tmp_file, mut guard) = create_sibling_temp_file(parent)?;
    tmp_file.write_all(contents)?;
    tmp_file.sync_all()?;
    drop(tmp_file);

    // Re-check immediately before rename to narrow TOCTOU against symlink/directory swaps.
    ensure_target_is_not_symlink_or_non_regular(path)?;
    fs::rename(&guard.path, path)?;
    guard.disarm();

    let dir = File::open(parent)?;
    dir.sync_all()?;
    Ok(())
}
