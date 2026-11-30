//! Configuration and secure runtime directory validation for `ourio-automation`.

use std::fs;
use std::io::ErrorKind;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::os::unix::net::UnixStream as StdUnixStream;
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use rustix::fd::OwnedFd;
use rustix::fs::{
    AtFlags, CWD, FileType, Mode, OFlags, fchmod, fstat, mkdirat, openat, statat, unlinkat,
};
use rustix::io::Errno;

use crate::error::AutomationError;

/// Default maximum JSON-RPC frame size in bytes (64 KiB).
pub const DEFAULT_MAX_FRAME_BYTES: usize = 64 * 1024;

/// Minimum effective JSON-RPC frame size floor in bytes.
pub const MIN_MAX_FRAME_BYTES: usize = 64;

/// Default maximum concurrent client connections.
pub const DEFAULT_MAX_CONNECTIONS: usize = 16;

/// Minimum effective concurrent client connection floor.
pub const MIN_MAX_CONNECTIONS: usize = 1;

/// Default per-connection read/write timeout.
pub const DEFAULT_IO_TIMEOUT: Duration = Duration::from_secs(5);

/// Minimum allowed per-connection read/write timeout (10 ms).
pub const MIN_IO_TIMEOUT: Duration = Duration::from_millis(10);

/// Maximum allowed per-connection read/write timeout (300 s).
pub const MAX_IO_TIMEOUT: Duration = Duration::from_secs(300);

/// Configuration for [`crate::AutomationServer`].
///
/// Defaults are fail-closed: both `enabled` and `allow_control` are `false`.
///
/// Bounds and floors enforced by [`crate::AutomationServer::bind`]:
/// - `io_timeout`: must be within `[MIN_IO_TIMEOUT, MAX_IO_TIMEOUT]` (10 ms ..= 300 s);
///   out-of-range values fail closed with [`AutomationError::InvalidConfig`].
/// - `max_frame_bytes`: clamped up to [`MIN_MAX_FRAME_BYTES`] (64 bytes).
/// - `max_connections`: clamped up to [`MIN_MAX_CONNECTIONS`] (1 connection).
///
/// ```
/// use ourio_automation::AutomationConfig;
///
/// let cfg = AutomationConfig::default();
/// assert!(!cfg.enabled);
/// assert!(!cfg.allow_control);
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutomationConfig {
    /// Whether the automation socket is enabled. Defaults to `false`.
    pub enabled: bool,
    /// Whether mutating `control` RPCs are enabled. Defaults to `false`.
    pub allow_control: bool,
    /// Optional explicit runtime directory; falls back to `XDG_RUNTIME_DIR`.
    pub runtime_dir: Option<PathBuf>,
    /// Hard cap on a single newline-delimited JSON-RPC frame in bytes
    /// (clamped to at least [`MIN_MAX_FRAME_BYTES`]).
    pub max_frame_bytes: usize,
    /// Maximum number of concurrent Unix socket connections
    /// (clamped to at least [`MIN_MAX_CONNECTIONS`]).
    pub max_connections: usize,
    /// Per-operation read/write timeout on client sockets.
    /// Must be within `[MIN_IO_TIMEOUT, MAX_IO_TIMEOUT]`.
    pub io_timeout: Duration,
}

impl Default for AutomationConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            allow_control: false,
            runtime_dir: None,
            max_frame_bytes: DEFAULT_MAX_FRAME_BYTES,
            max_connections: DEFAULT_MAX_CONNECTIONS,
            io_timeout: DEFAULT_IO_TIMEOUT,
        }
    }
}

/// Validates numeric and duration configuration bounds before touching the filesystem.
pub(crate) fn validate_config(config: &AutomationConfig) -> Result<(), AutomationError> {
    if config.io_timeout < MIN_IO_TIMEOUT || config.io_timeout > MAX_IO_TIMEOUT {
        return Err(AutomationError::InvalidConfig(format!(
            "io_timeout must be between {MIN_IO_TIMEOUT:?} and {MAX_IO_TIMEOUT:?}"
        )));
    }
    Ok(())
}

/// Validates the runtime directory, ensures `<runtime_dir>/ourio` exists with mode `0700`
/// and matching owner via descriptor-relative operations, and returns `<runtime_dir>/ourio/ctl-<pid>.sock`.
pub(crate) fn prepare_socket_path(
    config: &AutomationConfig,
    expected_uid: u32,
) -> Result<PathBuf, AutomationError> {
    let runtime_dir = match &config.runtime_dir {
        Some(dir) if !dir.as_os_str().is_empty() => dir.clone(),
        Some(_) => {
            return Err(AutomationError::InvalidRuntimeDir(
                "runtime directory path is empty".to_owned(),
            ));
        }
        None => std::env::var_os("XDG_RUNTIME_DIR")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .ok_or(AutomationError::MissingRuntimeDir)?,
    };

    validate_runtime_dir_syntax_and_ancestors(&runtime_dir, expected_uid)?;

    let rt_fd = openat(
        CWD,
        &runtime_dir,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(|err| map_dir_open_err("runtime directory", err))?;

    let rt_stat = fstat(&rt_fd).map_err(|err| AutomationError::Io(err.into()))?;
    if FileType::from_raw_mode(rt_stat.st_mode) != FileType::Directory {
        return Err(AutomationError::InvalidRuntimeDir(
            "runtime directory path is not a directory".to_owned(),
        ));
    }
    if rt_stat.st_uid != expected_uid {
        return Err(AutomationError::InvalidRuntimeDir(
            "runtime directory is not owned by the current user".to_owned(),
        ));
    }
    if (rt_stat.st_mode & 0o077) != 0 {
        return Err(AutomationError::InvalidRuntimeDir(
            "runtime directory must not grant group or world permissions".to_owned(),
        ));
    }

    let ourio_fd = ensure_private_subdir(&rt_fd, expected_uid)?;

    let sock_name = format!("ctl-{}.sock", std::process::id());
    let socket_path = runtime_dir.join("ourio").join(&sock_name);
    remove_stale_socket(&ourio_fd, &sock_name, &socket_path, expected_uid)?;

    Ok(socket_path)
}

fn validate_runtime_dir_syntax_and_ancestors(
    path: &Path,
    expected_uid: u32,
) -> Result<(), AutomationError> {
    let raw = path.as_os_str().as_bytes();
    if raw.is_empty() {
        return Err(AutomationError::InvalidRuntimeDir(
            "runtime directory path is empty".to_owned(),
        ));
    }
    if raw.contains(&0) {
        return Err(AutomationError::InvalidRuntimeDir(
            "runtime directory must not contain NUL bytes".to_owned(),
        ));
    }
    if !raw.starts_with(b"/") {
        return Err(AutomationError::InvalidRuntimeDir(
            "runtime directory must be an absolute path".to_owned(),
        ));
    }
    if raw.ends_with(b"/") {
        return Err(AutomationError::InvalidRuntimeDir(
            "runtime directory must not have a trailing '/'".to_owned(),
        ));
    }
    for segment in raw.split(|&b| b == b'/').skip(1) {
        if segment.is_empty() || segment == b"." || segment == b".." {
            return Err(AutomationError::InvalidRuntimeDir(
                "runtime directory must not contain empty, '.' or '..' segments".to_owned(),
            ));
        }
    }

    let mut current = PathBuf::from("/");
    for component in path.components() {
        match component {
            Component::RootDir => {}
            Component::Normal(seg) => {
                current.push(seg);
                let meta = fs::symlink_metadata(&current).map_err(|err| {
                    AutomationError::InvalidRuntimeDir(format!(
                        "cannot inspect runtime directory ancestor: {err}"
                    ))
                })?;
                if meta.file_type().is_symlink() {
                    return Err(AutomationError::InvalidRuntimeDir(
                        "runtime directory and its ancestors must not be symlinks".to_owned(),
                    ));
                }
                if !meta.is_dir() {
                    return Err(AutomationError::InvalidRuntimeDir(
                        "runtime directory ancestor is not a directory".to_owned(),
                    ));
                }
                let uid = meta.uid();
                if uid != 0 && uid != expected_uid {
                    return Err(AutomationError::InvalidRuntimeDir(
                        "runtime directory ancestor is not owned by root or the current user"
                            .to_owned(),
                    ));
                }
                let mode = meta.mode();
                if (mode & 0o022) != 0 && (mode & 0o1000) == 0 {
                    return Err(AutomationError::InvalidRuntimeDir(
                        "writable runtime directory ancestor must have the sticky bit set"
                            .to_owned(),
                    ));
                }
            }
            Component::CurDir | Component::ParentDir | Component::Prefix(_) => {
                return Err(AutomationError::InvalidRuntimeDir(
                    "runtime directory contains unsupported path components".to_owned(),
                ));
            }
        }
    }

    Ok(())
}

fn ensure_private_subdir(rt_fd: &OwnedFd, expected_uid: u32) -> Result<OwnedFd, AutomationError> {
    match mkdirat(rt_fd, "ourio", Mode::from_raw_mode(0o700)) {
        Ok(()) | Err(Errno::EXIST) => {}
        Err(err) => return Err(AutomationError::Io(err.into())),
    }

    let ourio_fd = openat(
        rt_fd,
        "ourio",
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(|err| map_dir_open_err("ourio runtime subdirectory", err))?;

    let stat = fstat(&ourio_fd).map_err(|err| AutomationError::Io(err.into()))?;
    if FileType::from_raw_mode(stat.st_mode) != FileType::Directory {
        return Err(AutomationError::InvalidRuntimeDir(
            "ourio runtime path exists and is not a directory".to_owned(),
        ));
    }
    if stat.st_uid != expected_uid {
        return Err(AutomationError::InvalidRuntimeDir(
            "ourio runtime subdirectory is not owned by the current user".to_owned(),
        ));
    }

    fchmod(&ourio_fd, Mode::from_raw_mode(0o700)).map_err(|err| AutomationError::Io(err.into()))?;
    let verified = fstat(&ourio_fd).map_err(|err| AutomationError::Io(err.into()))?;
    if (verified.st_mode & 0o777) != 0o700 {
        return Err(AutomationError::InvalidRuntimeDir(
            "failed to enforce 0700 permissions on ourio runtime subdirectory".to_owned(),
        ));
    }

    Ok(ourio_fd)
}

fn map_dir_open_err(label: &str, err: Errno) -> AutomationError {
    match err {
        Errno::LOOP => AutomationError::InvalidRuntimeDir(format!("{label} must not be a symlink")),
        Errno::NOTDIR => AutomationError::InvalidRuntimeDir(format!("{label} is not a directory")),
        other => AutomationError::InvalidRuntimeDir(format!("cannot open {label}: {other}")),
    }
}

fn remove_stale_socket(
    ourio_fd: &OwnedFd,
    sock_name: &str,
    socket_path: &Path,
    expected_uid: u32,
) -> Result<(), AutomationError> {
    let st = match statat(ourio_fd, sock_name, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(st) => st,
        Err(Errno::NOENT) => return Ok(()),
        Err(err) => return Err(AutomationError::Io(err.into())),
    };

    match FileType::from_raw_mode(st.st_mode) {
        FileType::Symlink => {
            return Err(AutomationError::InvalidRuntimeDir(
                "socket path must not be a symlink".to_owned(),
            ));
        }
        FileType::Socket => {}
        _ => {
            return Err(AutomationError::InvalidRuntimeDir(
                "socket path exists and is not a Unix domain socket".to_owned(),
            ));
        }
    }
    if st.st_uid != expected_uid {
        return Err(AutomationError::InvalidRuntimeDir(
            "existing socket is not owned by the current user".to_owned(),
        ));
    }

    let orig_dev = st.st_dev;
    let orig_ino = st.st_ino;

    match StdUnixStream::connect(socket_path) {
        Ok(_live) => Err(AutomationError::InvalidRuntimeDir(
            "automation socket is already in use by a live listener".to_owned(),
        )),
        Err(err) if err.kind() == ErrorKind::ConnectionRefused => {
            let recheck = match statat(ourio_fd, sock_name, AtFlags::SYMLINK_NOFOLLOW) {
                Ok(recheck) => recheck,
                Err(Errno::NOENT) => return Ok(()),
                Err(err) => return Err(AutomationError::Io(err.into())),
            };
            if FileType::from_raw_mode(recheck.st_mode) != FileType::Socket
                || recheck.st_uid != expected_uid
                || recheck.st_dev != orig_dev
                || recheck.st_ino != orig_ino
            {
                return Err(AutomationError::InvalidRuntimeDir(
                    "existing socket entry changed before stale cleanup".to_owned(),
                ));
            }
            match unlinkat(ourio_fd, sock_name, AtFlags::empty()) {
                Ok(()) | Err(Errno::NOENT) => Ok(()),
                Err(err) => Err(AutomationError::Io(err.into())),
            }
        }
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(()),
        Err(err) => Err(AutomationError::Io(err)),
    }
}
