//! Hardened `/dev/shm` Kitty `SharedFile` loader (zero `unsafe`).
//!
//! Effective UID ownership is verified via `/proc/self/status` combined with
//! `std::os::unix::fs::MetadataExt::uid()` and `O_NOFOLLOW | O_NONBLOCK`
//! descriptor checks.

#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
compile_error!(
    "ourio-renderframe-parity graphics shared-memory loader requires Linux x86_64"
);

use std::fs::{self, OpenOptions};
use std::io::Read;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};

use ourio_osc_parity::validate_shm_path;

use crate::error::ParityError;

/// Linux `x86_64` `O_NOFOLLOW` flag (`0o400_000`).
const O_NOFOLLOW: i32 = 0o400_000;
/// Linux `x86_64` `O_NONBLOCK` flag (`0o4_000`).
const O_NONBLOCK: i32 = 0o4_000;

/// Return the current process effective UID (`euid`) without `unsafe` by reading
/// `/proc/self/status` (`Uid:` field 2).
///
/// # Errors
///
/// Returns [`ParityError::InvalidSharedFile`] if `/proc/self/status` cannot be
/// read or parsed.
///
/// # Examples
///
/// ```
/// use ourio_renderframe_parity::graphics::current_euid;
///
/// let uid = current_euid().unwrap();
/// assert_eq!(uid, current_euid().unwrap());
/// ```
pub fn current_euid() -> Result<u32, ParityError> {
    let status = fs::read_to_string("/proc/self/status").map_err(|_| {
        ParityError::InvalidSharedFile {
            reason: "failed to read /proc/self/status for effective uid",
        }
    })?;
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("Uid:") {
            // Format: Real Effective Saved Filesystem
            let mut cols = rest.split_whitespace();
            let _real = cols.next();
            if let Some(eff) = cols.next()
                && let Ok(uid) = eff.parse::<u32>()
            {
                return Ok(uid);
            }
        }
    }
    Err(ParityError::InvalidSharedFile {
        reason: "missing effective uid entry in /proc/self/status",
    })
}

/// Verify that `actual_uid` matches `expected_uid`.
///
/// # Errors
///
/// Returns [`ParityError::SharedFileOwnershipMismatch`] when the UIDs differ.
///
/// # Examples
///
/// ```
/// use ourio_renderframe_parity::graphics::verify_file_owner;
///
/// assert!(verify_file_owner(1000, 1000).is_ok());
/// assert!(verify_file_owner(1000, 0).is_err());
/// ```
pub fn verify_file_owner(expected_uid: u32, actual_uid: u32) -> Result<(), ParityError> {
    if actual_uid != expected_uid {
        return Err(ParityError::SharedFileOwnershipMismatch {
            expected_uid,
            actual_uid,
        });
    }
    Ok(())
}

/// Load and strictly validate a Kitty `SharedFile` inside `/dev/shm/`.
///
/// Enforces:
/// 1. `expected_byte_len <= max_image_bytes`
/// 2. `ourio_osc_parity::validate_shm_path` (UTF-8, no NUL/control/bidi, non-symlink
///    `/dev/shm` directory, single direct filename)
/// 3. `lstat` regular non-symlink file owned by [`current_euid`]
/// 4. `open(O_NOFOLLOW | O_NONBLOCK)` + `fstat` regular file with matching `(dev, ino)`
///    and matching `uid == current_euid()`
/// 5. Exact byte length match `file_len == expected_byte_len`
///
/// # Errors
///
/// Returns a typed [`ParityError`] if any security, ownership, or size check fails.
///
/// # Examples
///
/// ```
/// use ourio_renderframe_parity::graphics::load_verified_shared_file;
///
/// assert!(load_verified_shared_file(b"/etc/passwd", 16, 1024).is_err());
/// assert!(load_verified_shared_file(b"/dev/shm/../etc/passwd", 16, 1024).is_err());
/// ```
pub fn load_verified_shared_file(
    raw_path: &[u8],
    expected_byte_len: usize,
    max_image_bytes: usize,
) -> Result<Vec<u8>, ParityError> {
    if expected_byte_len > max_image_bytes {
        return Err(ParityError::ImageLimitExceeded {
            limit: max_image_bytes,
        });
    }

    let path = validate_shm_path(raw_path)?;
    let euid = current_euid()?;

    let lstat_meta =
        fs::symlink_metadata(&path).map_err(|_| ParityError::InvalidSharedFile {
            reason: "shared-file metadata lookup failed",
        })?;
    if lstat_meta.file_type().is_symlink() || !lstat_meta.file_type().is_file() {
        return Err(ParityError::InvalidSharedFile {
            reason: "shared-file target is not a regular non-symlink file",
        });
    }
    verify_file_owner(euid, lstat_meta.uid())?;

    let expected_u64 = u64::try_from(expected_byte_len).map_err(|_| {
        ParityError::ImageLimitExceeded {
            limit: max_image_bytes,
        }
    })?;
    if lstat_meta.len() != expected_u64 {
        return Err(ParityError::SharedFileSizeMismatch {
            expected: expected_byte_len,
            actual: usize::try_from(lstat_meta.len()).unwrap_or(usize::MAX),
        });
    }

    let file = OpenOptions::new()
        .read(true)
        .custom_flags(O_NOFOLLOW | O_NONBLOCK)
        .open(&path)
        .map_err(|_| ParityError::InvalidSharedFile {
            reason: "failed to open shared-file target with O_NOFOLLOW | O_NONBLOCK",
        })?;

    let fd_meta = file
        .metadata()
        .map_err(|_| ParityError::InvalidSharedFile {
            reason: "failed to fstat opened shared-file descriptor",
        })?;
    if !fd_meta.is_file() {
        return Err(ParityError::InvalidSharedFile {
            reason: "opened shared-file descriptor is not a regular file",
        });
    }
    if fd_meta.dev() != lstat_meta.dev() || fd_meta.ino() != lstat_meta.ino() {
        return Err(ParityError::InvalidSharedFile {
            reason: "shared-file target changed between lstat and open",
        });
    }
    verify_file_owner(euid, fd_meta.uid())?;
    if fd_meta.len() != expected_u64 {
        return Err(ParityError::SharedFileSizeMismatch {
            expected: expected_byte_len,
            actual: usize::try_from(fd_meta.len()).unwrap_or(usize::MAX),
        });
    }

    let mut reader = file.take(expected_u64.saturating_add(1));
    let mut buf = Vec::with_capacity(expected_byte_len);
    reader
        .read_to_end(&mut buf)
        .map_err(|_| ParityError::InvalidSharedFile {
            reason: "failed to read shared-file payload",
        })?;
    if buf.len() != expected_byte_len {
        return Err(ParityError::SharedFileSizeMismatch {
            expected: expected_byte_len,
            actual: buf.len(),
        });
    }
    Ok(buf)
}
