//! Safe directory-descriptor-anchored atomic writes for `settings.toml`.
//!
//! Uses `rustix::fs` (`openat`, `mkdirat`, `statat`, `fstat`, `fchmod`,
//! `renameat`, `unlinkat`, `fsync`) with zero `unsafe`, writer-only advisory
//! locking via `std::fs::File::lock`, and `std::mem::DropGuard` cleanup of
//! temporary files on any error path.

use std::fs::File;
use std::io::Write;
use std::mem::DropGuard;
use std::os::fd::OwnedFd;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use rustix::fs::{
    AtFlags, CWD, FileType, Mode, OFlags, fchmod, fstat, fsync, mkdirat, openat,
    renameat, statat, unlinkat,
};
use rustix::io::Errno;

use crate::error::SettingsError;
use crate::fs_guard::{
    ExpectedOwners, GuardedRead, WRITABLE_BY_OTHERS, current_owners, is_safe_single_name,
    is_unsafe_errno, normalize_no_trailing_slash, read_file_from_dir_fd,
};

/// Writer lock file name inside the Ourio configuration directory.
pub(crate) const LOCK_FILE_NAME: &str = ".settings.toml.lock";
const DIR_MODE: u32 = 0o700;
const FILE_MODE: u32 = 0o600;

static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// Exclusive writer lock anchored to a verified `$XDG_CONFIG_HOME/ourio`
/// directory descriptor.
pub(crate) struct WriterLock {
    dir_fd: OwnedFd,
    _lock_file: File,
    expected_owners: ExpectedOwners,
}

impl WriterLock {
    /// Opens or auto-creates `dir` (mode `0700`, symlink-guarded on the final
    /// component), verifies ownership and directory permissions, and acquires
    /// an exclusive advisory lock on `.settings.toml.lock` (mode `0600`).
    pub(crate) fn acquire(dir: &Path) -> Result<Self, SettingsError> {
        Self::acquire_with(dir, current_owners())
    }

    fn acquire_with(dir: &Path, owners: ExpectedOwners) -> Result<Self, SettingsError> {
        let dir_fd = open_or_create_dir(dir, owners.dir)?;
        let lock_fd = match openat(
            &dir_fd,
            LOCK_FILE_NAME,
            OFlags::CREATE
                | OFlags::RDWR
                | OFlags::NOFOLLOW
                | OFlags::NONBLOCK
                | OFlags::CLOEXEC,
            Mode::from_raw_mode(FILE_MODE),
        ) {
            Ok(fd) => fd,
            Err(err) if is_unsafe_errno(err) || err == Errno::ISDIR => {
                return Err(SettingsError::UnsafePath);
            }
            Err(err) => {
                return Err(SettingsError::Io(std::io::Error::from(err).kind()));
            }
        };

        let lock_stat = fstat(&lock_fd)
            .map_err(|err| SettingsError::Io(std::io::Error::from(err).kind()))?;
        if FileType::from_raw_mode(lock_stat.st_mode) != FileType::RegularFile {
            return Err(SettingsError::UnsafePath);
        }
        if lock_stat.st_uid != owners.file {
            return Err(SettingsError::OwnerOrMode);
        }

        fchmod(&lock_fd, Mode::from_raw_mode(FILE_MODE))
            .map_err(|err| SettingsError::Io(std::io::Error::from(err).kind()))?;

        let lock_file = File::from(lock_fd);
        lock_file
            .lock()
            .map_err(|err| SettingsError::Io(err.kind()))?;

        Ok(Self {
            dir_fd,
            _lock_file: lock_file,
            expected_owners: owners,
        })
    }

    /// Reads `name` through the verified directory descriptor while holding
    /// the writer lock.
    pub(crate) fn read_target(
        &self,
        name: &str,
        max_bytes: u64,
    ) -> Result<GuardedRead, SettingsError> {
        read_file_from_dir_fd(&self.dir_fd, name, self.expected_owners.file, max_bytes)
    }

    /// Atomically writes `content` to `target_name` inside the locked directory:
    /// creates a `0600` temp file (`O_CREAT | O_EXCL | O_NOFOLLOW`), writes and
    /// `sync_all()`s it, `renameat`s over `target_name`, and `fsync`s the
    /// parent directory. Any error unlinks the temp file via [`DropGuard`].
    pub(crate) fn write_atomic(
        &self,
        target_name: &str,
        content: &[u8],
    ) -> Result<(), SettingsError> {
        let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let tmp_name = format!(".{target_name}.tmp.{}.{seq}", std::process::id());
        self.write_atomic_named(target_name, &tmp_name, content, || Ok(()))
    }

    fn write_atomic_named<F>(
        &self,
        target_name: &str,
        tmp_name: &str,
        content: &[u8],
        before_rename: F,
    ) -> Result<(), SettingsError>
    where
        F: FnOnce() -> Result<(), SettingsError>,
    {
        if !is_safe_single_name(target_name) || !is_safe_single_name(tmp_name) {
            return Err(SettingsError::UnsafePath);
        }

        // Refuse replacing an existing symlink, non-regular file, or foreign-owned target.
        match statat(&self.dir_fd, target_name, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(stat) => {
                if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile {
                    return Err(SettingsError::UnsafePath);
                }
                if stat.st_uid != self.expected_owners.file {
                    return Err(SettingsError::OwnerOrMode);
                }
            }
            Err(Errno::NOENT) => {}
            Err(err) => {
                return Err(SettingsError::Io(std::io::Error::from(err).kind()));
            }
        }

        let tmp_fd = match openat(
            &self.dir_fd,
            tmp_name,
            OFlags::CREATE
                | OFlags::EXCL
                | OFlags::WRONLY
                | OFlags::NOFOLLOW
                | OFlags::CLOEXEC,
            Mode::from_raw_mode(FILE_MODE),
        ) {
            Ok(fd) => fd,
            Err(Errno::EXIST) => return Err(SettingsError::UnsafePath),
            Err(err) if is_unsafe_errno(err) => return Err(SettingsError::UnsafePath),
            Err(err) => {
                return Err(SettingsError::Io(std::io::Error::from(err).kind()));
            }
        };

        let cleanup = DropGuard::new((), |()| {
            let _ = unlinkat(&self.dir_fd, tmp_name, AtFlags::empty());
        });

        fchmod(&tmp_fd, Mode::from_raw_mode(FILE_MODE))
            .map_err(|err| SettingsError::Io(std::io::Error::from(err).kind()))?;

        let mut tmp_file = File::from(tmp_fd);
        tmp_file
            .write_all(content)
            .map_err(|err| SettingsError::Io(err.kind()))?;
        tmp_file
            .sync_all()
            .map_err(|err| SettingsError::Io(err.kind()))?;
        drop(tmp_file);

        before_rename()?;

        renameat(&self.dir_fd, tmp_name, &self.dir_fd, target_name)
            .map_err(|err| SettingsError::Io(std::io::Error::from(err).kind()))?;

        // Renamed successfully: disarm temp-file cleanup.
        DropGuard::dismiss(cleanup);

        fsync(&self.dir_fd)
            .map_err(|err| SettingsError::Io(std::io::Error::from(err).kind()))?;
        Ok(())
    }
}

fn open_or_create_dir(dir: &Path, expected_uid: u32) -> Result<OwnedFd, SettingsError> {
    let normalized = normalize_no_trailing_slash(dir)?;
    let dir_fd = match openat(
        CWD,
        &normalized,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    ) {
        Ok(fd) => fd,
        Err(Errno::NOENT) => {
            if let Some(parent) = normalized.parent()
                && !parent.as_os_str().is_empty()
            {
                std::fs::create_dir_all(parent)
                    .map_err(|err| SettingsError::Io(err.kind()))?;
            }
            match mkdirat(CWD, &normalized, Mode::from_raw_mode(DIR_MODE)) {
                Ok(()) | Err(Errno::EXIST) => {}
                Err(err) if is_unsafe_errno(err) => {
                    return Err(SettingsError::UnsafePath);
                }
                Err(err) => {
                    return Err(SettingsError::Io(std::io::Error::from(err).kind()));
                }
            }
            match openat(
                CWD,
                &normalized,
                OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                Mode::empty(),
            ) {
                Ok(fd) => fd,
                Err(err) if is_unsafe_errno(err) => {
                    return Err(SettingsError::UnsafePath);
                }
                Err(err) => {
                    return Err(SettingsError::Io(std::io::Error::from(err).kind()));
                }
            }
        }
        Err(err) if is_unsafe_errno(err) => return Err(SettingsError::UnsafePath),
        Err(err) => return Err(SettingsError::Io(std::io::Error::from(err).kind())),
    };

    let stat = fstat(&dir_fd)
        .map_err(|err| SettingsError::Io(std::io::Error::from(err).kind()))?;
    if FileType::from_raw_mode(stat.st_mode) != FileType::Directory {
        return Err(SettingsError::UnsafePath);
    }
    if stat.st_uid != expected_uid || (stat.st_mode & WRITABLE_BY_OTHERS) != 0 {
        return Err(SettingsError::OwnerOrMode);
    }
    Ok(dir_fd)
}

#[cfg(test)]
mod tests {
    use std::io::ErrorKind;
    use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
    use std::path::PathBuf;

    use super::*;

    struct Scratch(PathBuf);

    impl Scratch {
        fn new(tag: &str) -> Self {
            let root = std::env::temp_dir()
                .join(format!("ourio-fs-write-{}-{tag}", std::process::id()));
            std::fs::create_dir(&root).expect("create scratch");
            Self(root)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn drop_guard_unlinks_temp_file_on_injected_error() {
        let scratch = Scratch::new("dropguard");
        let ourio = scratch.0.join("ourio");
        let lock = WriterLock::acquire(&ourio).expect("acquire");
        let tmp = ".settings.toml.tmp.injected";

        let err = lock
            .write_atomic_named("settings.toml", tmp, b"abc", || {
                assert!(ourio.join(tmp).exists(), "temp must exist before failure");
                Err(SettingsError::Io(ErrorKind::Interrupted))
            })
            .expect_err("injected failure");
        assert!(matches!(err, SettingsError::Io(ErrorKind::Interrupted)));
        assert!(
            !ourio.join(tmp).exists(),
            "DropGuard must unlink temp file on error"
        );
        assert!(!ourio.join("settings.toml").exists());
    }

    #[test]
    fn preplanted_temp_file_is_refused() {
        let scratch = Scratch::new("preplant");
        let ourio = scratch.0.join("ourio");
        let lock = WriterLock::acquire(&ourio).expect("acquire");
        let tmp = ".settings.toml.tmp.preplanted";
        let outside = scratch.0.join("outside");
        std::fs::write(&outside, "keep").expect("write");
        symlink(&outside, ourio.join(tmp)).expect("symlink");

        let err = lock
            .write_atomic_named("settings.toml", tmp, b"new", || Ok(()))
            .expect_err("pre-planted symlink must fail");
        assert!(matches!(err, SettingsError::UnsafePath), "{err:?}");
        assert_eq!(std::fs::read_to_string(&outside).expect("read"), "keep");
    }

    #[test]
    fn foreign_owner_dir_is_refused() {
        let scratch = Scratch::new("foreign");
        let ourio = scratch.0.join("ourio");
        std::fs::create_dir(&ourio).expect("mkdir");
        std::fs::set_permissions(&ourio, std::fs::Permissions::from_mode(0o700))
            .expect("chmod");
        let mine = current_owners();
        let foreign_dir = ExpectedOwners {
            dir: mine.dir.wrapping_add(1),
            ..mine
        };
        let err = WriterLock::acquire_with(&ourio, foreign_dir);
        assert!(matches!(err, Err(SettingsError::OwnerOrMode)));
    }

    #[test]
    fn foreign_owner_lockfile_is_refused() {
        let scratch = Scratch::new("foreign-lock");
        let ourio = scratch.0.join("ourio");
        std::fs::create_dir(&ourio).expect("mkdir");
        std::fs::set_permissions(&ourio, std::fs::Permissions::from_mode(0o700))
            .expect("chmod");
        std::fs::write(ourio.join(LOCK_FILE_NAME), "").expect("write lock");
        let mine = current_owners();
        let foreign_lock = ExpectedOwners {
            file: mine.file.wrapping_add(1),
            ..mine
        };
        let err = WriterLock::acquire_with(&ourio, foreign_lock);
        assert!(matches!(err, Err(SettingsError::OwnerOrMode)));
    }

    #[test]
    fn created_dir_and_written_file_have_strict_0700_and_0600_modes() {
        let scratch = Scratch::new("modes");
        let ourio = scratch.0.join("ourio");
        let lock = WriterLock::acquire(&ourio).expect("acquire");
        lock.write_atomic("settings.toml", b"ok = true\n")
            .expect("write");
        assert_eq!(
            std::fs::metadata(&ourio).expect("dir").mode() & 0o777,
            0o700
        );
        assert_eq!(
            std::fs::metadata(ourio.join("settings.toml"))
                .expect("file")
                .mode()
                & 0o777,
            0o600
        );
    }

    #[test]
    fn directory_at_lockfile_path_is_refused() {
        let scratch = Scratch::new("lock-dir");
        let ourio = scratch.0.join("ourio");
        std::fs::create_dir(&ourio).expect("mkdir");
        std::fs::set_permissions(&ourio, std::fs::Permissions::from_mode(0o700))
            .expect("chmod");
        std::fs::create_dir(ourio.join(LOCK_FILE_NAME)).expect("mkdir lock");

        let err = WriterLock::acquire(&ourio);
        assert!(matches!(err, Err(SettingsError::UnsafePath)));
    }

    #[test]
    fn preexisting_permissive_lockfile_is_tightened_to_0600() {
        let scratch = Scratch::new("lock-mode");
        let ourio = scratch.0.join("ourio");
        std::fs::create_dir(&ourio).expect("mkdir");
        std::fs::set_permissions(&ourio, std::fs::Permissions::from_mode(0o700))
            .expect("chmod");
        let lock_path = ourio.join(LOCK_FILE_NAME);
        std::fs::write(&lock_path, "").expect("write lock");
        std::fs::set_permissions(&lock_path, std::fs::Permissions::from_mode(0o644))
            .expect("chmod lock");

        let _lock = WriterLock::acquire(&ourio).expect("acquire");
        assert_eq!(
            std::fs::metadata(&lock_path).expect("meta").mode() & 0o777,
            0o600
        );
    }

    #[test]
    fn write_atomic_refuses_symlink_and_directory_targets() {
        let scratch = Scratch::new("atomic-target-kind");
        let ourio = scratch.0.join("ourio");
        let lock = WriterLock::acquire(&ourio).expect("acquire");

        // (a) Symlink target -> UnsafePath, destination unmodified.
        let outside = scratch.0.join("outside.toml");
        std::fs::write(&outside, "untouched").expect("write outside");
        let target = ourio.join("settings.toml");
        symlink(&outside, &target).expect("symlink");
        let err = lock
            .write_atomic("settings.toml", b"overwrite")
            .expect_err("symlink target must fail");
        assert!(matches!(err, SettingsError::UnsafePath), "{err:?}");
        assert_eq!(
            std::fs::read_to_string(&outside).expect("read outside"),
            "untouched"
        );
        std::fs::remove_file(&target).expect("rm symlink");

        // (b) Directory target -> UnsafePath.
        std::fs::create_dir(&target).expect("mkdir target");
        let err = lock
            .write_atomic("settings.toml", b"overwrite")
            .expect_err("directory target must fail");
        assert!(matches!(err, SettingsError::UnsafePath), "{err:?}");
    }

    #[test]
    fn write_atomic_refuses_foreign_owned_target() {
        let scratch = Scratch::new("atomic-foreign-target");
        let ourio = scratch.0.join("ourio");
        let mut lock = WriterLock::acquire(&ourio).expect("acquire");
        let target = ourio.join("settings.toml");
        std::fs::write(&target, "original").expect("write target");

        // Simulate a foreign-owned regular target via the ExpectedOwners seam.
        lock.expected_owners.file = current_owners().file.wrapping_add(1);
        let err = lock
            .write_atomic("settings.toml", b"overwrite")
            .expect_err("foreign-owned target must fail");
        assert!(matches!(err, SettingsError::OwnerOrMode), "{err:?}");
        assert_eq!(
            std::fs::read_to_string(&target).expect("read target"),
            "original"
        );
    }
}
