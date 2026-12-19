//! Safe read-only resolver for Hermes per-Zellij-pane breadcrumb files under
//! `$HERMES_HOME/terminal-sessions/`.

use std::ffi::OsStr;
use std::fs::{self, OpenOptions};
use std::io::Read;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde::Deserialize;

use crate::command::{SessionId, validate_cwd};
use crate::error::HermesRecoveryError;
use crate::registrar::validate_pane_id;

/// Maximum permitted breadcrumb file size (16 KiB).
pub const MAX_BREADCRUMB_BYTES: u64 = 16 * 1024;

/// Default staleness threshold (30 days).
pub const DEFAULT_MAX_BREADCRUMB_AGE: Duration = Duration::from_secs(30 * 24 * 60 * 60);

/// Subdirectory inside `$HERMES_HOME` containing per-pane breadcrumb files.
const TERMINAL_SESSIONS_DIR: &str = "terminal-sessions";

/// Resolved and validated Hermes session breadcrumb for a Zellij pane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Breadcrumb {
    /// Validated Hermes session identifier.
    pub session_id: SessionId,
    /// Optional validated working directory recorded in the breadcrumb.
    pub cwd: Option<PathBuf>,
}

#[derive(Debug, Deserialize)]
struct RawBreadcrumbJson {
    session_id: String,
    #[serde(default)]
    cwd: Option<String>,
    #[serde(default)]
    ts: Option<f64>,
}

/// Read-only resolver for `$HERMES_HOME/terminal-sessions/` breadcrumb files.
///
/// Enforces:
/// - Strict absolute `$HERMES_HOME` validation (rejecting relative paths, `.`, and `..`)
/// - Trailing-slash normalization and full cumulative ancestor symlink refusal
/// - `O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC` when opening `$HERMES_HOME` and `terminal-sessions`
/// - Pre-open `symlink_metadata` check plus `O_NOFOLLOW | O_CLOEXEC | O_NONBLOCK` when opening
///   `zellij_pane_id-<pane_id>` (no `.json` suffix)
/// - Regular-file check on the opened descriptor and post-open ancestor + `(dev, ino)` re-verification
/// - Bounded read ceiling ([`MAX_BREADCRUMB_BYTES`])
/// - 30-day staleness check ([`DEFAULT_MAX_BREADCRUMB_AGE`]) on both `mtime` and JSON `ts`
///
/// # Examples
///
/// ```
/// use std::path::Path;
/// use std::time::SystemTime;
/// use ourio_hermes::BreadcrumbResolver;
///
/// let resolver = BreadcrumbResolver::new(Path::new("/srv/test/nonexistent-hermes-home"));
/// let resolved = resolver.resolve_for_pane("terminal_1", SystemTime::now())
///     .expect("missing directory yields Ok(None)");
/// assert!(resolved.is_none());
/// ```
#[derive(Debug, Clone)]
pub struct BreadcrumbResolver {
    hermes_home: PathBuf,
    max_age: Duration,
    max_bytes: u64,
}

impl BreadcrumbResolver {
    /// Creates a resolver rooted at `hermes_home` with default 30-day staleness
    /// and 16 KiB size bounds.
    #[must_use]
    pub fn new(hermes_home: impl AsRef<Path>) -> Self {
        Self {
            hermes_home: hermes_home.as_ref().to_path_buf(),
            max_age: DEFAULT_MAX_BREADCRUMB_AGE,
            max_bytes: MAX_BREADCRUMB_BYTES,
        }
    }

    /// Overrides the maximum permitted breadcrumb age.
    #[must_use]
    pub fn with_max_age(mut self, max_age: Duration) -> Self {
        self.max_age = max_age;
        self
    }

    /// Resolves the breadcrumb for `pane_id` relative to `now`, returning
    /// `Ok(None)` if no matching breadcrumb file exists.
    ///
    /// Matches the real Hermes Agent `terminal_breadcrumbs.py` filename for
    /// `ZELLIJ_PANE_ID`: `$HERMES_HOME/terminal-sessions/zellij_pane_id-<pane_id>`
    /// (without a `.json` suffix).
    ///
    /// # Errors
    ///
    /// Returns typed [`HermesRecoveryError`] variants on invalid pane ID,
    /// invalid `hermes_home`, symlink detection, non-regular file, oversized
    /// file, staleness (`mtime` or JSON `ts`), malformed JSON, or I/O failure.
    pub fn resolve_for_pane(
        &self,
        pane_id: &str,
        now: SystemTime,
    ) -> Result<Option<Breadcrumb>, HermesRecoveryError> {
        validate_pane_id(pane_id)?;

        let normalized_home = normalize_and_validate_hermes_home(&self.hermes_home)?;
        let sessions_dir = normalized_home.join(TERMINAL_SESSIONS_DIR);

        // Walk every cumulative ancestor component up through `terminal-sessions`.
        if !verify_ancestor_chain(&sessions_dir)? {
            return Ok(None);
        }

        // Open both directories with O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC
        // and capture their (dev, ino) identities while keeping the descriptors open.
        let Some(home_dir) = open_dir_nofollow(&normalized_home)? else {
            return Ok(None);
        };
        let Some(sessions_dir_fd) = open_dir_nofollow(&sessions_dir)? else {
            return Ok(None);
        };
        let ancestors = OpenedAncestors {
            home_path: &normalized_home,
            home_id: dir_identity(&home_dir, &normalized_home)?,
            sessions_path: &sessions_dir,
            sessions_id: dir_identity(&sessions_dir_fd, &sessions_dir)?,
        };

        let candidate = sessions_dir.join(format!("zellij_pane_id-{pane_id}"));
        let result = self.read_breadcrumb_file(&candidate, &ancestors, now);
        drop(sessions_dir_fd);
        drop(home_dir);
        result
    }

    fn read_breadcrumb_file(
        &self,
        path: &Path,
        ancestors: &OpenedAncestors<'_>,
        now: SystemTime,
    ) -> Result<Option<Breadcrumb>, HermesRecoveryError> {
        // Pre-open lstat refuses symlinks, directories, FIFOs, sockets, and device
        // nodes without ever invoking open(2) on a blocking special file.
        match fs::symlink_metadata(path) {
            Ok(pre_meta) => {
                if pre_meta.file_type().is_symlink() {
                    return Err(HermesRecoveryError::SymlinkRejected {
                        path: path.to_path_buf(),
                    });
                }
                if !pre_meta.file_type().is_file() {
                    return Err(HermesRecoveryError::BreadcrumbNotRegularFile {
                        path: path.to_path_buf(),
                    });
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(source) => {
                return Err(HermesRecoveryError::Io {
                    path: Some(path.to_path_buf()),
                    source,
                });
            }
        }

        let open_res = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK)
            .open(path);

        let file = match open_res {
            Ok(f) => f,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(err) if err.raw_os_error() == Some(libc::ELOOP) => {
                return Err(HermesRecoveryError::SymlinkRejected {
                    path: path.to_path_buf(),
                });
            }
            Err(err)
                if matches!(err.raw_os_error(), Some(libc::EISDIR | libc::ENXIO)) =>
            {
                return Err(HermesRecoveryError::BreadcrumbNotRegularFile {
                    path: path.to_path_buf(),
                });
            }
            Err(source) => {
                return Err(HermesRecoveryError::Io {
                    path: Some(path.to_path_buf()),
                    source,
                });
            }
        };

        // Re-verify the ancestor chain and pre-opened directory (dev, ino) identities
        // after opening to narrow TOCTOU windows.
        if !verify_ancestor_chain(ancestors.sessions_path)? {
            return Ok(None);
        }
        if !verify_dir_identity(ancestors.home_path, ancestors.home_id)? {
            return Ok(None);
        }
        if !verify_dir_identity(ancestors.sessions_path, ancestors.sessions_id)? {
            return Ok(None);
        }

        let meta = file.metadata().map_err(|source| HermesRecoveryError::Io {
            path: Some(path.to_path_buf()),
            source,
        })?;
        if !meta.is_file() {
            return Err(HermesRecoveryError::BreadcrumbNotRegularFile {
                path: path.to_path_buf(),
            });
        }
        if meta.len() > self.max_bytes {
            return Err(HermesRecoveryError::BreadcrumbTooLarge {
                path: path.to_path_buf(),
                max_bytes: self.max_bytes,
            });
        }

        let modified = meta.modified().map_err(|source| HermesRecoveryError::Io {
            path: Some(path.to_path_buf()),
            source,
        })?;
        self.check_staleness(path, now, modified)?;

        let mut buf = Vec::new();
        let read_limit = self.max_bytes.saturating_add(1);
        file.take(read_limit)
            .read_to_end(&mut buf)
            .map_err(|source| HermesRecoveryError::Io {
                path: Some(path.to_path_buf()),
                source,
            })?;
        if u64::try_from(buf.len()).unwrap_or(u64::MAX) > self.max_bytes {
            return Err(HermesRecoveryError::BreadcrumbTooLarge {
                path: path.to_path_buf(),
                max_bytes: self.max_bytes,
            });
        }

        let raw: RawBreadcrumbJson = serde_json::from_slice(&buf).map_err(|e| {
            HermesRecoveryError::BreadcrumbMalformed {
                path: path.to_path_buf(),
                reason: e.to_string(),
            }
        })?;

        if let Some(ts) = raw.ts {
            let ts_time = epoch_secs_to_system_time(path, ts)?;
            self.check_staleness(path, now, ts_time)?;
        }

        let session_id = SessionId::new(raw.session_id)?;
        let cwd = match raw.cwd {
            Some(ref s) => Some(validate_cwd(Path::new(s))?),
            None => None,
        };
        Ok(Some(Breadcrumb { session_id, cwd }))
    }

    fn check_staleness(
        &self,
        path: &Path,
        now: SystemTime,
        timestamp: SystemTime,
    ) -> Result<(), HermesRecoveryError> {
        if let Ok(age) = now.duration_since(timestamp)
            && age > self.max_age
        {
            return Err(HermesRecoveryError::BreadcrumbStale {
                path: path.to_path_buf(),
                age_secs: age.as_secs(),
                max_age_secs: self.max_age.as_secs(),
            });
        }
        Ok(())
    }
}

fn epoch_secs_to_system_time(
    path: &Path,
    ts: f64,
) -> Result<SystemTime, HermesRecoveryError> {
    if !ts.is_finite() || ts < 0.0 {
        return Err(HermesRecoveryError::BreadcrumbMalformed {
            path: path.to_path_buf(),
            reason: "breadcrumb 'ts' must be a finite non-negative epoch timestamp"
                .to_owned(),
        });
    }
    let dur = Duration::try_from_secs_f64(ts).map_err(|_| {
        HermesRecoveryError::BreadcrumbMalformed {
            path: path.to_path_buf(),
            reason: "breadcrumb 'ts' is out of range".to_owned(),
        }
    })?;
    SystemTime::UNIX_EPOCH.checked_add(dur).ok_or_else(|| {
        HermesRecoveryError::BreadcrumbMalformed {
            path: path.to_path_buf(),
            reason: "breadcrumb 'ts' overflows SystemTime".to_owned(),
        }
    })
}

/// Validates that `hermes_home` is an absolute path containing no `.` or `..`
/// components and no NUL bytes, and returns a normalized `PathBuf` with any
/// trailing or redundant slashes stripped so `symlink_metadata` inspects the
/// symlink itself rather than traversing through it.
pub(crate) fn normalize_and_validate_hermes_home(
    path: &Path,
) -> Result<PathBuf, HermesRecoveryError> {
    let bytes = path.as_os_str().as_bytes();
    if bytes.is_empty() {
        return Err(HermesRecoveryError::InvalidHermesHome {
            reason: "hermes_home must not be empty",
        });
    }
    if bytes.contains(&0) {
        return Err(HermesRecoveryError::InvalidHermesHome {
            reason: "hermes_home must not contain NUL bytes",
        });
    }
    if !path.is_absolute() {
        return Err(HermesRecoveryError::InvalidHermesHome {
            reason: "hermes_home must be an absolute path",
        });
    }

    let mut normalized = PathBuf::from("/");
    for seg in bytes.split(|&b| b == b'/') {
        if seg.is_empty() {
            continue;
        }
        if seg == b"." || seg == b".." {
            return Err(HermesRecoveryError::InvalidHermesHome {
                reason: "hermes_home must not contain '.' or '..' components",
            });
        }
        normalized.push(OsStr::from_bytes(seg));
    }
    Ok(normalized)
}

/// Walks every cumulative ancestor component of `target_dir` using
/// `symlink_metadata`, refusing any symbolic link.
///
/// Returns `Ok(false)` if any component does not exist, `Err(SymlinkRejected)`
/// if any component is a symlink, or `Ok(true)` if all components exist and are
/// non-symlinks.
pub(crate) fn verify_ancestor_chain(
    target_dir: &Path,
) -> Result<bool, HermesRecoveryError> {
    let mut cumulative = PathBuf::from("/");
    for seg in target_dir.as_os_str().as_bytes().split(|&b| b == b'/') {
        if seg.is_empty() {
            continue;
        }
        cumulative.push(OsStr::from_bytes(seg));
        match fs::symlink_metadata(&cumulative) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Err(HermesRecoveryError::SymlinkRejected {
                        path: cumulative,
                    });
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(source) => {
                return Err(HermesRecoveryError::Io {
                    path: Some(cumulative),
                    source,
                });
            }
        }
    }
    Ok(true)
}

/// Opens a directory with `O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC`.
pub(crate) fn open_dir_nofollow(
    dir: &Path,
) -> Result<Option<fs::File>, HermesRecoveryError> {
    match OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(dir)
    {
        Ok(file) => Ok(Some(file)),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) if err.raw_os_error() == Some(libc::ELOOP) => {
            Err(HermesRecoveryError::SymlinkRejected {
                path: dir.to_path_buf(),
            })
        }
        Err(source) => Err(HermesRecoveryError::Io {
            path: Some(dir.to_path_buf()),
            source,
        }),
    }
}

struct OpenedAncestors<'a> {
    home_path: &'a Path,
    home_id: (u64, u64),
    sessions_path: &'a Path,
    sessions_id: (u64, u64),
}

pub(crate) fn dir_identity(
    file: &fs::File,
    path: &Path,
) -> Result<(u64, u64), HermesRecoveryError> {
    let meta = file.metadata().map_err(|source| HermesRecoveryError::Io {
        path: Some(path.to_path_buf()),
        source,
    })?;
    Ok((meta.dev(), meta.ino()))
}

pub(crate) fn verify_dir_identity(
    path: &Path,
    expected: (u64, u64),
) -> Result<bool, HermesRecoveryError> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(HermesRecoveryError::SymlinkRejected {
                    path: path.to_path_buf(),
                });
            }
            if (meta.dev(), meta.ino()) != expected {
                return Err(HermesRecoveryError::Io {
                    path: Some(path.to_path_buf()),
                    source: std::io::Error::other(
                        "directory identity changed during breadcrumb resolution",
                    ),
                });
            }
            Ok(true)
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(source) => Err(HermesRecoveryError::Io {
            path: Some(path.to_path_buf()),
            source,
        }),
    }
}
