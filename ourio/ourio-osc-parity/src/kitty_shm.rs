//! Hardened `/dev/shm/` shared-file and `shm_open` validation for Kitty graphics.

#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
compile_error!("ourio-osc-parity Kitty shared-memory validation requires Linux x86_64");

use std::fs::{self, OpenOptions};
use std::io::Read;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Component, Path, PathBuf};

use crate::error::ParityError;
use crate::is_forbidden_control_or_bidi;

const MAX_SHM_PATH_BYTES: usize = 4096;
/// Linux `x86_64` `O_NOFOLLOW` flag (`0o400_000`).
const O_NOFOLLOW: i32 = 0o400_000;
/// Linux `x86_64` `O_NONBLOCK` flag (`0o4_000`).
const O_NONBLOCK: i32 = 0o4_000;

/// Validates that a decoded `SharedFile` path is strictly a regular, non-symlink file
/// directly inside `/dev/shm/` (no subdirectories, symlinks, traversal, or control chars).
///
/// # Errors
///
/// Returns [`ParityError::InvalidSharedFile`] if any security invariant is violated.
///
/// # Examples
///
/// ```
/// use ourio_osc_parity::validate_shm_path;
///
/// assert!(validate_shm_path(b"/etc/passwd").is_err());
/// assert!(validate_shm_path(b"/tmp/image.raw").is_err());
/// assert!(validate_shm_path(b"/dev/shm/../etc/passwd").is_err());
/// ```
pub fn validate_shm_path(raw_path: &[u8]) -> Result<PathBuf, ParityError> {
    let path_str = validate_raw_shm_bytes(raw_path)?;

    let file_name =
        path_str
            .strip_prefix("/dev/shm/")
            .ok_or(ParityError::InvalidSharedFile {
                reason: "shared-file path must be inside /dev/shm/",
            })?;

    if file_name.is_empty()
        || file_name.contains('/')
        || file_name == "."
        || file_name == ".."
    {
        return Err(ParityError::InvalidSharedFile {
            reason: "shared-file path must be a single filename directly inside /dev/shm/",
        });
    }

    let path = Path::new(path_str);
    let mut components = path.components();
    let valid_components = matches!(components.next(), Some(Component::RootDir))
        && matches!(components.next(), Some(Component::Normal(s)) if s == "dev")
        && matches!(components.next(), Some(Component::Normal(s)) if s == "shm")
        && matches!(components.next(), Some(Component::Normal(s)) if s == file_name)
        && components.next().is_none();

    if !valid_components {
        return Err(ParityError::InvalidSharedFile {
            reason: "shared-file path contains non-canonical component",
        });
    }

    verify_dev_shm_dir()?;

    let mut cursor = PathBuf::from("/dev/shm");
    cursor.push(file_name);

    let meta =
        fs::symlink_metadata(&cursor).map_err(|_| ParityError::InvalidSharedFile {
            reason: "shared-file path does not exist or is unreadable",
        })?;
    let ftype = meta.file_type();
    if ftype.is_symlink() || !ftype.is_file() {
        return Err(ParityError::InvalidSharedFile {
            reason: "shared-file target is not a regular non-symlink file",
        });
    }

    Ok(cursor)
}

/// Resolves either a `/dev/shm/<name>` path or (when `allow_shm_name` is true for `t=s`)
/// a `shm_open`-style `/<name>` or `<name>` object name mapped into `/dev/shm/<name>`.
pub(crate) fn resolve_shm_path(
    raw_path: &[u8],
    allow_shm_name: bool,
) -> Result<PathBuf, ParityError> {
    let path_str = validate_raw_shm_bytes(raw_path)?;
    if allow_shm_name && !path_str.starts_with("/dev/shm/") {
        let candidate = path_str.strip_prefix('/').unwrap_or(path_str);
        if candidate.is_empty()
            || candidate.contains('/')
            || candidate == "."
            || candidate == ".."
        {
            return Err(ParityError::InvalidSharedFile {
                reason: "invalid Kitty shm_open object name",
            });
        }
        let mapped = format!("/dev/shm/{candidate}");
        return validate_shm_path(mapped.as_bytes());
    }
    validate_shm_path(raw_path)
}

/// Opens and reads a validated `/dev/shm/<name>` regular file using `O_NOFOLLOW | O_NONBLOCK`,
/// verifying `fstat` `(dev, ino)`, `is_file()`, and size caps against `max_bytes`.
pub(crate) fn load_shm_file(
    path: &Path,
    max_bytes: usize,
) -> Result<Vec<u8>, ParityError> {
    verify_dev_shm_dir()?;

    let lstat_meta =
        fs::symlink_metadata(path).map_err(|_| ParityError::InvalidSharedFile {
            reason: "shared-file metadata lookup failed",
        })?;
    if lstat_meta.file_type().is_symlink() || !lstat_meta.file_type().is_file() {
        return Err(ParityError::InvalidSharedFile {
            reason: "shared-file target is not a regular non-symlink file",
        });
    }
    let max_u64 = u64::try_from(max_bytes).unwrap_or(u64::MAX);
    if lstat_meta.len() > max_u64 {
        return Err(ParityError::ImageLimitExceeded { limit: max_bytes });
    }

    let file = OpenOptions::new()
        .read(true)
        .custom_flags(O_NOFOLLOW | O_NONBLOCK)
        .open(path)
        .map_err(|_| ParityError::InvalidSharedFile {
            reason: "failed to open shared-file target",
        })?;

    let fd_meta = file
        .metadata()
        .map_err(|_| ParityError::InvalidSharedFile {
            reason: "failed to inspect opened shared-file descriptor",
        })?;
    if !fd_meta.is_file() {
        return Err(ParityError::InvalidSharedFile {
            reason: "opened shared-file descriptor is not a regular file",
        });
    }
    if fd_meta.dev() != lstat_meta.dev() || fd_meta.ino() != lstat_meta.ino() {
        return Err(ParityError::InvalidSharedFile {
            reason: "shared-file target changed during open",
        });
    }
    if fd_meta.len() > max_u64 {
        return Err(ParityError::ImageLimitExceeded { limit: max_bytes });
    }

    let mut reader = file.take(max_u64.saturating_add(1));
    let mut buf = Vec::new();
    reader
        .read_to_end(&mut buf)
        .map_err(|_| ParityError::InvalidSharedFile {
            reason: "failed to read shared-file target",
        })?;
    if buf.len() > max_bytes {
        return Err(ParityError::ImageLimitExceeded { limit: max_bytes });
    }
    Ok(buf)
}

fn validate_raw_shm_bytes(raw_path: &[u8]) -> Result<&str, ParityError> {
    if raw_path.is_empty() {
        return Err(ParityError::InvalidSharedFile {
            reason: "empty shared-file path",
        });
    }
    if raw_path.len() > MAX_SHM_PATH_BYTES {
        return Err(ParityError::InvalidSharedFile {
            reason: "shared-file path exceeds maximum length",
        });
    }
    if raw_path.contains(&0) {
        return Err(ParityError::InvalidSharedFile {
            reason: "shared-file path contains NUL byte",
        });
    }
    let path_str =
        std::str::from_utf8(raw_path).map_err(|_| ParityError::InvalidSharedFile {
            reason: "shared-file path is not valid UTF-8",
        })?;
    if path_str.chars().any(is_forbidden_control_or_bidi) {
        return Err(ParityError::InvalidSharedFile {
            reason: "shared-file path contains control or bidi character",
        });
    }
    Ok(path_str)
}

fn verify_dev_shm_dir() -> Result<(), ParityError> {
    let meta =
        fs::symlink_metadata("/dev/shm").map_err(|_| ParityError::InvalidSharedFile {
            reason: "/dev/shm directory is inaccessible",
        })?;
    if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
        return Err(ParityError::InvalidSharedFile {
            reason: "/dev/shm is not a non-symlink directory",
        });
    }
    Ok(())
}
