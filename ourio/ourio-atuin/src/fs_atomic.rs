//! Symlink-safe filesystem helpers and atomic persistence enforcing `0700`
//! directory and `0600` file modes on Linux.

use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::error::AtuinError;

/// Linux `O_NOFOLLOW` open flag.
const O_NOFOLLOW: i32 = 0o400_000;
/// Linux `O_DIRECTORY` open flag.
const O_DIRECTORY: i32 = 0o200_000;

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Reject `Component::ParentDir` (`..`) and verify that no existing ancestor or
/// leaf component (including dangling symlinks) is a symbolic link.
pub(crate) fn reject_parent_dir_and_symlinks(path: &Path) -> Result<(), AtuinError> {
    if path.as_os_str().is_empty() {
        return Err(AtuinError::UnsafePath {
            path: path.to_path_buf(),
            reason: "path must not be empty",
        });
    }

    let mut prefix = PathBuf::new();
    for component in path.components() {
        match component {
            Component::ParentDir => {
                return Err(AtuinError::UnsafePath {
                    path: path.to_path_buf(),
                    reason: "parent directory traversal ('..') is forbidden",
                });
            }
            Component::Prefix(p) => prefix.push(p.as_os_str()),
            Component::RootDir => prefix.push(component.as_os_str()),
            Component::CurDir => {
                if prefix.as_os_str().is_empty() {
                    prefix.push(".");
                }
            }
            Component::Normal(part) => {
                prefix.push(part);
                match fs::symlink_metadata(&prefix) {
                    Ok(meta) => {
                        if meta.file_type().is_symlink() {
                            return Err(AtuinError::UnsafePath {
                                path: prefix,
                                reason: "symbolic links are forbidden in path",
                            });
                        }
                    }
                    Err(err) if err.kind() == io::ErrorKind::NotFound => {
                        // Continue scanning remaining components only for `..`;
                        // deeper path prefixes cannot exist if an ancestor does not.
                    }
                    Err(source) => {
                        return Err(AtuinError::Io {
                            path: prefix,
                            source,
                        });
                    }
                }
            }
        }
    }

    Ok(())
}

/// Validate a read-only SQLite database path and its sidecar journal paths
/// (`-wal`, `-shm`, `-journal`).
///
/// Returns `Ok(None)` when `db_path` does not exist, or `Ok(Some((dev, ino)))`
/// when `db_path` is a verified regular file with no symlinked ancestors or
/// symlinked sidecars.
pub(crate) fn validate_readonly_db_path(db_path: &Path) -> Result<Option<(u64, u64)>, AtuinError> {
    reject_parent_dir_and_symlinks(db_path)?;

    let meta = match fs::symlink_metadata(db_path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(source) => {
            return Err(AtuinError::Io {
                path: db_path.to_path_buf(),
                source,
            });
        }
    };

    if meta.file_type().is_symlink() {
        return Err(AtuinError::UnsafePath {
            path: db_path.to_path_buf(),
            reason: "database path must not be a symbolic link",
        });
    }
    if !meta.file_type().is_file() {
        return Err(AtuinError::UnsafePath {
            path: db_path.to_path_buf(),
            reason: "database path must be a regular file",
        });
    }

    for suffix in ["-wal", "-shm", "-journal"] {
        let mut raw = OsString::from(db_path.as_os_str());
        raw.push(suffix);
        let sidecar = PathBuf::from(raw);
        match fs::symlink_metadata(&sidecar) {
            Ok(sidecar_meta) => {
                if sidecar_meta.file_type().is_symlink() {
                    return Err(AtuinError::UnsafePath {
                        path: sidecar,
                        reason: "SQLite sidecar journal must not be a symbolic link",
                    });
                }
                if !sidecar_meta.file_type().is_file() {
                    return Err(AtuinError::UnsafePath {
                        path: sidecar,
                        reason: "SQLite sidecar journal must be a regular file",
                    });
                }
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(source) => {
                return Err(AtuinError::Io {
                    path: sidecar,
                    source,
                });
            }
        }
    }

    Ok(Some((meta.dev(), meta.ino())))
}

/// Read an existing regular file to a UTF-8 string using `O_NOFOLLOW`, returning
/// `Ok(None)` if the file does not exist.
pub(crate) fn read_to_string_nofollow(path: &Path) -> Result<Option<String>, AtuinError> {
    reject_parent_dir_and_symlinks(path)?;

    let mut file = match OpenOptions::new()
        .read(true)
        .custom_flags(O_NOFOLLOW)
        .open(path)
    {
        Ok(file) => file,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(source) => {
            return Err(AtuinError::Io {
                path: path.to_path_buf(),
                source,
            });
        }
    };

    let meta = file.metadata().map_err(|source| AtuinError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    if !meta.file_type().is_file() {
        return Err(AtuinError::UnsafePath {
            path: path.to_path_buf(),
            reason: "path must be a regular file",
        });
    }

    let mut content = String::new();
    file.read_to_string(&mut content)
        .map_err(|source| AtuinError::Io {
            path: path.to_path_buf(),
            source,
        })?;
    Ok(Some(content))
}

/// Ensure `dir` exists as a non-symlink directory with mode `0700` applied via
/// an `O_DIRECTORY | O_NOFOLLOW` descriptor.
pub(crate) fn ensure_private_dir(dir: &Path) -> Result<(), AtuinError> {
    reject_parent_dir_and_symlinks(dir)?;

    match fs::symlink_metadata(dir) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
                return Err(AtuinError::UnsafePath {
                    path: dir.to_path_buf(),
                    reason: "parent path must be a real directory",
                });
            }
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(dir)
                .map_err(|source| AtuinError::Io {
                    path: dir.to_path_buf(),
                    source,
                })?;
        }
        Err(source) => {
            return Err(AtuinError::Io {
                path: dir.to_path_buf(),
                source,
            });
        }
    }

    let dir_file = OpenOptions::new()
        .read(true)
        .custom_flags(O_DIRECTORY | O_NOFOLLOW)
        .open(dir)
        .map_err(|source| AtuinError::Io {
            path: dir.to_path_buf(),
            source,
        })?;
    dir_file
        .set_permissions(fs::Permissions::from_mode(0o700))
        .map_err(|source| AtuinError::Io {
            path: dir.to_path_buf(),
            source,
        })?;
    Ok(())
}

/// Write `bytes` atomically to `path` with `0700` parent directory, `0600` file
/// mode (set via fd before `sync_all`), `O_NOFOLLOW`, and parent directory `fsync`.
pub(crate) fn write_atomic_private(path: &Path, bytes: &[u8]) -> Result<(), AtuinError> {
    reject_parent_dir_and_symlinks(path)?;

    if let Ok(meta) = fs::symlink_metadata(path)
        && !meta.file_type().is_file()
    {
        return Err(AtuinError::UnsafePath {
            path: path.to_path_buf(),
            reason: "target path exists and is not a regular file",
        });
    }

    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    ensure_private_dir(parent)?;

    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("ourio-atuin");
    let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let tmp_path: PathBuf = parent.join(format!(".{file_name}.tmp.{pid}.{seq}"));

    let write_res = (|| -> Result<(), AtuinError> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .custom_flags(O_NOFOLLOW)
            .open(&tmp_path)
            .map_err(|source| AtuinError::Io {
                path: tmp_path.clone(),
                source,
            })?;
        file.write_all(bytes).map_err(|source| AtuinError::Io {
            path: tmp_path.clone(),
            source,
        })?;
        file.set_permissions(fs::Permissions::from_mode(0o600))
            .map_err(|source| AtuinError::Io {
                path: tmp_path.clone(),
                source,
            })?;
        file.sync_all().map_err(|source| AtuinError::Io {
            path: tmp_path.clone(),
            source,
        })?;
        Ok(())
    })();

    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }

    if let Err(source) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(AtuinError::Io {
            path: path.to_path_buf(),
            source,
        });
    }

    let dir_file = OpenOptions::new()
        .read(true)
        .custom_flags(O_DIRECTORY | O_NOFOLLOW)
        .open(parent)
        .map_err(|source| AtuinError::Io {
            path: parent.to_path_buf(),
            source,
        })?;
    dir_file.sync_all().map_err(|source| AtuinError::Io {
        path: parent.to_path_buf(),
        source,
    })?;

    Ok(())
}
