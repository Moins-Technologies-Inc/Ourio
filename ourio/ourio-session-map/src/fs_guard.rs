//! Symlink-safe path validation and private permission enforcement (`0700`
//! parent directory, `0600` database and SQLite WAL/SHM/journal sidecar files).

#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
compile_error!("ourio-session-map fs_guard requires Linux x86_64");

use std::ffi::OsString;
use std::fs::{self, DirBuilder, OpenOptions};
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};

use crate::error::SessionMapError;

/// Linux `O_NOFOLLOW` open flag.
const O_NOFOLLOW: i32 = 0o400_000;
/// Linux `O_DIRECTORY` open flag.
const O_DIRECTORY: i32 = 0o200_000;

/// Sidecar suffixes managed alongside the main SQLite database file.
const SIDECAR_SUFFIXES: [&str; 3] = ["-wal", "-shm", "-journal"];

/// Filesystem device and inode pair used to verify that the file opened by
/// SQLite matches the `O_NOFOLLOW`-validated handle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FileIdentity {
    dev: u64,
    ino: u64,
}

/// Validate that `path` is absolute, contains no NUL bytes, trailing slashes,
/// raw `.` or `..` segments, and has no symbolic links along any existing
/// ancestor prefix or leaf.
pub(crate) fn validate_safe_absolute_path(path: &Path) -> Result<(), SessionMapError> {
    let raw_bytes = path.as_os_str().as_bytes();
    if raw_bytes.is_empty() {
        return Err(SessionMapError::UnsafePath {
            reason: "path must not be empty",
        });
    }
    if raw_bytes.contains(&0) {
        return Err(SessionMapError::UnsafePath {
            reason: "path must not contain NUL bytes",
        });
    }
    if !path.is_absolute() {
        return Err(SessionMapError::UnsafePath {
            reason: "path must be absolute",
        });
    }
    if raw_bytes.ends_with(b"/") {
        return Err(SessionMapError::UnsafePath {
            reason: "path must not have a trailing slash",
        });
    }

    for segment in raw_bytes.split(|&byte| byte == b'/') {
        if segment == b"." {
            return Err(SessionMapError::UnsafePath {
                reason: "current directory segment ('.') is forbidden",
            });
        }
        if segment == b".." {
            return Err(SessionMapError::UnsafePath {
                reason: "parent directory traversal ('..') is forbidden",
            });
        }
    }

    let mut prefix = PathBuf::new();
    for component in path.components() {
        match component {
            Component::ParentDir => {
                return Err(SessionMapError::UnsafePath {
                    reason: "parent directory traversal ('..') is forbidden",
                });
            }
            Component::CurDir => {
                return Err(SessionMapError::UnsafePath {
                    reason: "current directory segment ('.') is forbidden",
                });
            }
            Component::RootDir => prefix.push(component.as_os_str()),
            Component::Prefix(p) => prefix.push(p.as_os_str()),
            Component::Normal(part) => {
                prefix.push(part);
                match fs::symlink_metadata(&prefix) {
                    Ok(meta) => {
                        if meta.file_type().is_symlink() {
                            return Err(SessionMapError::UnsafePath {
                                reason: "symbolic links are forbidden in path",
                            });
                        }
                    }
                    Err(err) if err.kind() == io::ErrorKind::NotFound => {}
                    Err(source) => {
                        return Err(SessionMapError::Io {
                            operation: "symlink_metadata",
                            source,
                        });
                    }
                }
            }
        }
    }

    Ok(())
}

/// Validate `db_path` and its SQLite sidecar paths (`-wal`, `-shm`, `-journal`),
/// create missing parent directories with `0700`, enforce `0700` on the
/// immediate parent directory, enforce `0600` on any pre-existing sidecars
/// before SQLite opens them, and pre-create/validate the DB file with
/// `O_NOFOLLOW`, returning its `(dev, ino)` identity.
pub(crate) fn prepare_db_path(db_path: &Path) -> Result<FileIdentity, SessionMapError> {
    validate_safe_absolute_path(db_path)?;

    if db_path.file_name().is_none() {
        return Err(SessionMapError::UnsafePath {
            reason: "database path must include a file name",
        });
    }

    let parent = db_path.parent().ok_or(SessionMapError::UnsafePath {
        reason: "database path must have a parent directory",
    })?;
    if parent == Path::new("/") {
        return Err(SessionMapError::UnsafePath {
            reason: "database parent directory must not be filesystem root '/'",
        });
    }

    // If the target DB file exists, verify it is a regular file (not symlink/dir/fifo).
    match fs::symlink_metadata(db_path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(SessionMapError::UnsafePath {
                    reason: "database path must not be a symbolic link",
                });
            }
            if !meta.file_type().is_file() {
                return Err(SessionMapError::UnsafePath {
                    reason: "database path must be a regular file",
                });
            }
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(source) => {
            return Err(SessionMapError::Io {
                operation: "symlink_metadata_db",
                source,
            });
        }
    }

    ensure_private_dir(parent)?;

    // Verify no pre-existing SQLite sidecars are symlinks or non-regular files
    // and enforce 0600 on them BEFORE SQLite opens the database.
    for suffix in SIDECAR_SUFFIXES {
        let sidecar = sidecar_path(db_path, suffix);
        match fs::symlink_metadata(&sidecar) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Err(SessionMapError::UnsafePath {
                        reason: "SQLite sidecar file must not be a symbolic link",
                    });
                }
                if !meta.file_type().is_file() {
                    return Err(SessionMapError::UnsafePath {
                        reason: "SQLite sidecar file must be a regular file",
                    });
                }
                enforce_sidecar_mode_0600(&sidecar)?;
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(source) => {
                return Err(SessionMapError::Io {
                    operation: "symlink_metadata_sidecar",
                    source,
                });
            }
        }
    }

    // Pre-create the DB file with mode 0600 if it does not yet exist so it is
    // never briefly world-readable before SQLite opens it.
    match OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(O_NOFOLLOW)
        .open(db_path)
    {
        Ok(file) => {
            file.set_permissions(fs::Permissions::from_mode(0o600))
                .map_err(|source| SessionMapError::Io {
                    operation: "chmod_db_create",
                    source,
                })?;
            let meta = file.metadata().map_err(|source| SessionMapError::Io {
                operation: "fstat_db_create",
                source,
            })?;
            Ok(FileIdentity {
                dev: meta.dev(),
                ino: meta.ino(),
            })
        }
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists => enforce_file_mode_0600(db_path),
        Err(source) => Err(SessionMapError::Io {
            operation: "create_db_file",
            source,
        }),
    }
}

/// Verify after `Connection::open_with_flags` that `db_path` still resolves
/// (with `O_NOFOLLOW`) to the exact `(dev, ino)` regular file prepared earlier.
pub(crate) fn verify_db_identity(
    db_path: &Path,
    expected: FileIdentity,
) -> Result<(), SessionMapError> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(O_NOFOLLOW)
        .open(db_path)
        .map_err(|source| SessionMapError::Io {
            operation: "verify_db_identity_open",
            source,
        })?;
    let meta = file.metadata().map_err(|source| SessionMapError::Io {
        operation: "verify_db_identity_fstat",
        source,
    })?;
    if !meta.file_type().is_file() {
        return Err(SessionMapError::UnsafePath {
            reason: "database path must be a regular file",
        });
    }
    let actual = FileIdentity {
        dev: meta.dev(),
        ino: meta.ino(),
    };
    if actual != expected {
        return Err(SessionMapError::UnsafePath {
            reason: "database file identity changed during open",
        });
    }
    Ok(())
}

/// Enforce `0600` permissions on `db_path` and any existing `-wal`, `-shm`, or
/// `-journal` sidecar files using `O_NOFOLLOW`.
pub(crate) fn enforce_db_and_sidecar_permissions(db_path: &Path) -> Result<(), SessionMapError> {
    let _ = enforce_file_mode_0600(db_path)?;
    for suffix in SIDECAR_SUFFIXES {
        let sidecar = sidecar_path(db_path, suffix);
        match fs::symlink_metadata(&sidecar) {
            Ok(meta) => {
                if meta.file_type().is_symlink() || !meta.file_type().is_file() {
                    return Err(SessionMapError::UnsafePath {
                        reason: "SQLite sidecar file must be a regular non-symlink file",
                    });
                }
                enforce_sidecar_mode_0600(&sidecar)?;
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(source) => {
                return Err(SessionMapError::Io {
                    operation: "symlink_metadata_sidecar_chmod",
                    source,
                });
            }
        }
    }
    Ok(())
}

fn ensure_private_dir(dir: &Path) -> Result<(), SessionMapError> {
    validate_safe_absolute_path(dir)?;

    match fs::symlink_metadata(dir) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
                return Err(SessionMapError::UnsafePath {
                    reason: "parent path must be a real directory",
                });
            }
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(dir)
                .map_err(|source| SessionMapError::Io {
                    operation: "create_parent_dir",
                    source,
                })?;
            // Re-validate ancestor no-symlink invariant after DirBuilder.
            validate_safe_absolute_path(dir)?;
        }
        Err(source) => {
            return Err(SessionMapError::Io {
                operation: "symlink_metadata_parent",
                source,
            });
        }
    }

    let dir_fd = OpenOptions::new()
        .read(true)
        .custom_flags(O_DIRECTORY | O_NOFOLLOW)
        .open(dir)
        .map_err(|source| SessionMapError::Io {
            operation: "open_parent_dir",
            source,
        })?;
    dir_fd
        .set_permissions(fs::Permissions::from_mode(0o700))
        .map_err(|source| SessionMapError::Io {
            operation: "chmod_parent_dir",
            source,
        })?;

    Ok(())
}

fn enforce_file_mode_0600(path: &Path) -> Result<FileIdentity, SessionMapError> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(O_NOFOLLOW)
        .open(path)
        .map_err(|source| SessionMapError::Io {
            operation: "open_file_chmod",
            source,
        })?;
    let meta = file.metadata().map_err(|source| SessionMapError::Io {
        operation: "fstat_file_chmod",
        source,
    })?;
    if !meta.file_type().is_file() {
        return Err(SessionMapError::UnsafePath {
            reason: "target must be a regular file",
        });
    }
    file.set_permissions(fs::Permissions::from_mode(0o600))
        .map_err(|source| SessionMapError::Io {
            operation: "chmod_file_0600",
            source,
        })?;
    Ok(FileIdentity {
        dev: meta.dev(),
        ino: meta.ino(),
    })
}

fn enforce_sidecar_mode_0600(sidecar: &Path) -> Result<(), SessionMapError> {
    match enforce_file_mode_0600(sidecar) {
        Ok(_) => Ok(()),
        Err(SessionMapError::Io { ref source, .. }) if source.kind() == io::ErrorKind::NotFound => {
            Ok(())
        }
        Err(err) => Err(err),
    }
}

fn sidecar_path(db_path: &Path, suffix: &str) -> PathBuf {
    let mut raw = OsString::from(db_path.as_os_str());
    raw.push(suffix);
    PathBuf::from(raw)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transient_sidecar_not_found_is_benign_but_db_not_found_fails() {
        let dir = tempfile::tempdir().expect("tempdir");
        let missing_wal = dir.path().join("session-map.db-wal");
        let missing_db = dir.path().join("session-map.db");

        assert!(enforce_sidecar_mode_0600(&missing_wal).is_ok());

        let db_err = enforce_file_mode_0600(&missing_db);
        assert!(matches!(
            db_err,
            Err(SessionMapError::Io { ref source, .. })
                if source.kind() == io::ErrorKind::NotFound
        ));
    }
}
