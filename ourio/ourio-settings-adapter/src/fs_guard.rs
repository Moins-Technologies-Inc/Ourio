//! Symlink-safe, bounded reads of files in the Ourio configuration directory.
//!
//! The directory is opened once with `O_NOFOLLOW | O_DIRECTORY | O_CLOEXEC`;
//! the file is then opened *through that descriptor* via `rustix::fs::openat`
//! with `O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC`, and every decision is taken on
//! descriptor metadata (`fstat`). Swapping the directory or the file for a
//! symlink between two steps therefore cannot redirect the read (E601, OD-B3).
//!
//! The directory and the file must be owned by the effective user
//! (`rustix::process::geteuid()`), and the directory must not be group- or
//! world-writable; a file that is writable by others is read and flagged
//! (owner question Q1 / E637).

use std::fs::File;
use std::io::Read;
use std::os::fd::OwnedFd;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use rustix::fs::{CWD, FileType, Mode, OFlags, fstat, openat};
use rustix::io::Errno;

use crate::error::SettingsError;

/// Group- and world-write permission bits.
pub(crate) const WRITABLE_BY_OTHERS: u32 = 0o022;

/// The users that must own the directory and the file: in production both
/// are the effective user.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ExpectedOwners {
    pub(crate) dir: u32,
    pub(crate) file: u32,
}

/// The effective user ID of this process via `rustix::process::geteuid()`.
#[must_use]
pub(crate) fn current_owners() -> ExpectedOwners {
    let uid = rustix::process::geteuid().as_raw();
    ExpectedOwners {
        dir: uid,
        file: uid,
    }
}

/// Result of a guarded read.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum GuardedRead {
    /// The directory or the file does not exist.
    Missing,
    /// The file is a regular file within the size limit, decoded as UTF-8.
    Content {
        /// The file content.
        text: String,
        /// The file is group- or world-writable (accepted, with a warning).
        writable_by_others: bool,
    },
}

/// Reads `dir/name`, refusing symlinks and non-regular files on both path
/// components, a directory or file owned by another user, a group- or
/// world-writable directory, files larger than `max_bytes`, and invalid
/// UTF-8. Ownership and modes are checked on the open descriptors.
pub(crate) fn read_guarded(
    dir: &Path,
    name: &str,
    max_bytes: u64,
) -> Result<GuardedRead, SettingsError> {
    read_guarded_with(current_owners, dir, name, max_bytes, || {})
}

/// Reads `name` through an already-opened and verified directory descriptor.
pub(crate) fn read_file_from_dir_fd(
    dir_fd: &OwnedFd,
    name: &str,
    expected_file_uid: u32,
    max_bytes: u64,
) -> Result<GuardedRead, SettingsError> {
    if !is_safe_single_name(name) {
        return Err(SettingsError::UnsafePath);
    }
    let fd = match openat(
        dir_fd,
        name,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    ) {
        Ok(fd) => fd,
        Err(err) if is_unsafe_errno(err) => return Err(SettingsError::UnsafePath),
        Err(Errno::NOENT) => return Ok(GuardedRead::Missing),
        Err(err) => return Err(SettingsError::Io(std::io::Error::from(err).kind())),
    };
    read_verified_file(fd, Some(expected_file_uid), max_bytes)
}

/// Reads an explicit single file path (for `ourio settings validate --file`),
/// refusing symlinks and non-regular files on the target path and capping the
/// read at `max_bytes`.
pub(crate) fn read_guarded_single_file(
    path: &Path,
    max_bytes: u64,
) -> Result<GuardedRead, SettingsError> {
    let normalized = normalize_no_trailing_slash(path)?;
    let fd = match openat(
        CWD,
        &normalized,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    ) {
        Ok(fd) => fd,
        Err(err) if is_unsafe_errno(err) => return Err(SettingsError::UnsafePath),
        Err(Errno::NOENT) => return Ok(GuardedRead::Missing),
        Err(err) => return Err(SettingsError::Io(std::io::Error::from(err).kind())),
    };
    read_verified_file(fd, None, max_bytes)
}

fn read_verified_file(
    fd: OwnedFd,
    expected_file_uid: Option<u32>,
    max_bytes: u64,
) -> Result<GuardedRead, SettingsError> {
    let file = File::from(fd);
    let meta = file
        .metadata()
        .map_err(|err| SettingsError::Io(err.kind()))?;
    if !meta.is_file() {
        return Err(SettingsError::UnsafePath);
    }
    if let Some(uid) = expected_file_uid
        && meta.uid() != uid
    {
        return Err(SettingsError::OwnerOrMode);
    }
    if meta.len() > max_bytes {
        return Err(SettingsError::TooLarge);
    }

    let writable_by_others = meta.mode() & WRITABLE_BY_OTHERS != 0;
    String::from_utf8(read_capped(file, max_bytes)?)
        .map(|text| GuardedRead::Content {
            text,
            writable_by_others,
        })
        .map_err(|_| SettingsError::InvalidUtf8)
}

fn read_guarded_with(
    expected_owners: impl FnOnce() -> ExpectedOwners,
    dir: &Path,
    name: &str,
    max_bytes: u64,
    after_dir_open: impl FnOnce(),
) -> Result<GuardedRead, SettingsError> {
    if !is_safe_single_name(name) {
        return Err(SettingsError::UnsafePath);
    }
    let Some(dir_fd) = open_dir(dir)? else {
        return Ok(GuardedRead::Missing);
    };
    after_dir_open();
    // Q1: the directory belongs to the effective user and only that user
    // can create, replace or remove files in it.
    let owners = expected_owners();
    let dir_stat = fstat(&dir_fd)
        .map_err(|err| SettingsError::Io(std::io::Error::from(err).kind()))?;
    if dir_stat.st_uid != owners.dir || (dir_stat.st_mode & WRITABLE_BY_OTHERS) != 0 {
        return Err(SettingsError::OwnerOrMode);
    }

    read_file_from_dir_fd(&dir_fd, name, owners.file, max_bytes)
}

/// Returns `true` when `name` is a single safe filename component inside a directory.
pub(crate) fn is_safe_single_name(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && !name.contains('/')
}

/// Removes any trailing `/` or `/.` so `O_NOFOLLOW` applies to the final component.
pub(crate) fn normalize_no_trailing_slash(path: &Path) -> Result<PathBuf, SettingsError> {
    let Some(name) = path.file_name() else {
        return Err(SettingsError::UnsafePath);
    };
    Ok(path
        .parent()
        .map_or_else(|| PathBuf::from(name), |parent| parent.join(name)))
}

/// Reads `reader` to its end but never asks it for more than `max_bytes + 1`
/// bytes; more than `max_bytes` is [`SettingsError::TooLarge`]. This bounds
/// the read even when the file grows after its size was checked.
pub(crate) fn read_capped(
    reader: impl Read,
    max_bytes: u64,
) -> Result<Vec<u8>, SettingsError> {
    let mut bytes = Vec::new();
    reader
        .take(max_bytes.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|err| SettingsError::Io(err.kind()))?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > max_bytes {
        return Err(SettingsError::TooLarge);
    }
    Ok(bytes)
}

pub(crate) fn open_dir(dir: &Path) -> Result<Option<OwnedFd>, SettingsError> {
    let normalized = normalize_no_trailing_slash(dir)?;
    let dir_fd = match openat(
        CWD,
        &normalized,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    ) {
        Ok(fd) => fd,
        Err(err) if is_unsafe_errno(err) => return Err(SettingsError::UnsafePath),
        Err(Errno::NOENT) => return Ok(None),
        Err(err) => return Err(SettingsError::Io(std::io::Error::from(err).kind())),
    };
    let stat = fstat(&dir_fd)
        .map_err(|err| SettingsError::Io(std::io::Error::from(err).kind()))?;
    if FileType::from_raw_mode(stat.st_mode) != FileType::Directory {
        return Err(SettingsError::UnsafePath);
    }
    Ok(Some(dir_fd))
}

/// `ELOOP`: the last component is a symlink (`O_NOFOLLOW`). `ENOTDIR`: a
/// symlink or other non-directory where `O_DIRECTORY` wants a directory.
/// `ENXIO`: a socket.
pub(crate) fn is_unsafe_errno(err: Errno) -> bool {
    matches!(err, Errno::LOOP | Errno::NOTDIR | Errno::NXIO)
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;

    use super::*;

    struct Scratch(PathBuf);

    impl Scratch {
        fn new(tag: &str) -> Self {
            let root = std::env::temp_dir()
                .join(format!("ourio-fs-guard-{}-{tag}", std::process::id()));
            std::fs::create_dir(&root).expect("create scratch root");
            Self(root)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn content(text: &str, writable_by_others: bool) -> GuardedRead {
        GuardedRead::Content {
            text: text.to_owned(),
            writable_by_others,
        }
    }

    fn chmod(path: &Path, mode: u32) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
            .expect("chmod");
    }

    /// `ourio/settings.toml` holding "genuine", directory 0700, file 0600.
    fn ourio_with_file(scratch: &Scratch) -> PathBuf {
        let ourio = scratch.0.join("ourio");
        std::fs::create_dir(&ourio).expect("ourio dir");
        chmod(&ourio, 0o700);
        std::fs::write(ourio.join("settings.toml"), "genuine").expect("write");
        chmod(&ourio.join("settings.toml"), 0o600);
        ourio
    }

    fn read_as(
        owners: ExpectedOwners,
        ourio: &Path,
    ) -> Result<GuardedRead, SettingsError> {
        read_guarded_with(|| owners, ourio, "settings.toml", 1024, || {})
    }

    #[test]
    fn current_owners_matches_process_effective_uid() {
        let scratch = Scratch::new("euid");
        let mine = std::fs::metadata(&scratch.0).expect("meta").uid();
        let owners = current_owners();
        assert_eq!((owners.dir, owners.file), (mine, mine));
    }

    #[test]
    fn a_directory_owned_by_another_user_is_refused() {
        let scratch = Scratch::new("dir-owner");
        let ourio = ourio_with_file(&scratch);
        let mine = current_owners();
        let other = mine.dir.wrapping_add(1);

        let foreign_dir = ExpectedOwners { dir: other, ..mine };
        assert!(matches!(
            read_as(foreign_dir, &ourio),
            Err(SettingsError::OwnerOrMode)
        ));
        assert_eq!(
            read_as(mine, &ourio).expect("own"),
            content("genuine", false)
        );
    }

    #[test]
    fn a_file_owned_by_another_user_is_refused() {
        let scratch = Scratch::new("file-owner");
        let ourio = ourio_with_file(&scratch);
        let mine = current_owners();
        let foreign_file = ExpectedOwners {
            file: mine.file.wrapping_add(1),
            ..mine
        };
        assert!(matches!(
            read_as(foreign_file, &ourio),
            Err(SettingsError::OwnerOrMode)
        ));
        // The owner is checked before any byte is read or decoded: content
        // that is not UTF-8 is refused for its owner, not for its bytes.
        std::fs::write(ourio.join("settings.toml"), b"\xff").expect("write");
        let result = read_as(foreign_file, &ourio);
        assert!(
            matches!(result, Err(SettingsError::OwnerOrMode)),
            "{result:?}"
        );
        assert!(matches!(
            read_as(mine, &ourio),
            Err(SettingsError::InvalidUtf8)
        ));
        // A non-regular file of a foreign owner is refused as non-regular.
        std::fs::remove_file(ourio.join("settings.toml")).expect("remove");
        std::fs::create_dir(ourio.join("settings.toml")).expect("dir in place");
        assert!(matches!(
            read_as(foreign_file, &ourio),
            Err(SettingsError::UnsafePath)
        ));
        std::fs::remove_dir(ourio.join("settings.toml")).expect("remove dir");
        std::fs::write(ourio.join("settings.toml"), "genuine").expect("write");
        // A missing file in an acceptable directory is still just missing.
        std::fs::remove_file(ourio.join("settings.toml")).expect("remove");
        assert_eq!(
            read_as(foreign_file, &ourio).expect("missing"),
            GuardedRead::Missing
        );
    }

    #[test]
    fn a_group_or_world_writable_directory_is_refused() {
        let scratch = Scratch::new("dir-mode");
        let ourio = ourio_with_file(&scratch);
        for mode in [0o770, 0o707, 0o720, 0o702, 0o777, 0o1777] {
            chmod(&ourio, mode);
            let result = read_guarded(&ourio, "settings.toml", 1024);
            assert!(
                matches!(result, Err(SettingsError::OwnerOrMode)),
                "mode {mode:o}: {result:?}"
            );
            // Also when the file is absent: the directory itself is refused.
            let result = read_guarded(&ourio, "stack.toml", 1024);
            assert!(
                matches!(result, Err(SettingsError::OwnerOrMode)),
                "mode {mode:o}, absent file: {result:?}"
            );
        }
        for mode in [0o700, 0o750, 0o755, 0o705] {
            chmod(&ourio, mode);
            assert_eq!(
                read_guarded(&ourio, "settings.toml", 1024).expect("accepted"),
                content("genuine", false),
                "mode {mode:o}"
            );
        }
    }

    #[test]
    fn a_file_writable_by_others_is_read_and_flagged() {
        let scratch = Scratch::new("file-mode");
        let ourio = ourio_with_file(&scratch);
        let file = ourio.join("settings.toml");
        for (mode, flagged) in [
            (0o600, false),
            (0o640, false),
            (0o644, false),
            (0o664, true),
            (0o646, true),
            (0o620, true),
            (0o602, true),
            (0o666, true),
        ] {
            chmod(&file, mode);
            assert_eq!(
                read_guarded(&ourio, "settings.toml", 1024).expect("accepted"),
                content("genuine", flagged),
                "mode {mode:o}"
            );
        }
    }

    #[test]
    fn directory_swapped_for_a_symlink_after_the_check_cannot_redirect_the_read() {
        let scratch = Scratch::new("dirswap");
        let ourio = scratch.0.join("ourio");
        let moved = scratch.0.join("ourio-moved");
        let attacker = scratch.0.join("attacker");
        std::fs::create_dir(&ourio).expect("ourio dir");
        chmod(&ourio, 0o700);
        std::fs::create_dir(&attacker).expect("attacker dir");
        std::fs::write(ourio.join("settings.toml"), "genuine").expect("write genuine");
        std::fs::write(attacker.join("settings.toml"), "attacker")
            .expect("write attacker");

        let read =
            read_guarded_with(current_owners, &ourio, "settings.toml", 1024, || {
                std::fs::rename(&ourio, &moved).expect("move the checked directory away");
                symlink(&attacker, &ourio).expect("swap in a symlink");
            })
            .expect("read stays anchored to the checked directory");
        assert_eq!(read, content("genuine", false));

        // The next read starts at the path again and refuses the symlink.
        assert!(matches!(
            read_guarded(&ourio, "settings.toml", 1024),
            Err(SettingsError::UnsafePath)
        ));
    }

    #[test]
    fn file_swapped_for_a_symlink_after_the_directory_check_is_refused() {
        let scratch = Scratch::new("fileswap");
        let ourio = scratch.0.join("ourio");
        std::fs::create_dir(&ourio).expect("ourio dir");
        chmod(&ourio, 0o700);
        let file = ourio.join("settings.toml");
        let outside = scratch.0.join("outside.toml");
        std::fs::write(&file, "genuine").expect("write genuine");
        std::fs::write(&outside, "attacker").expect("write attacker");

        let result =
            read_guarded_with(current_owners, &ourio, "settings.toml", 1024, || {
                std::fs::remove_file(&file).expect("remove");
                symlink(&outside, &file).expect("swap in a symlink");
            });
        assert!(
            matches!(result, Err(SettingsError::UnsafePath)),
            "{result:?}"
        );
    }

    #[test]
    fn names_that_could_leave_the_directory_are_refused() {
        let scratch = Scratch::new("names");
        for name in ["", ".", "..", "a/b", "../x", "/etc/hostname"] {
            assert!(
                matches!(
                    read_guarded(&scratch.0, name, 1024),
                    Err(SettingsError::UnsafePath)
                ),
                "name {name:?}"
            );
        }
    }

    #[test]
    fn missing_directory_and_missing_file_are_both_missing() {
        let scratch = Scratch::new("missing");
        chmod(&scratch.0, 0o700);
        assert_eq!(
            read_guarded(&scratch.0.join("absent"), "settings.toml", 1024).expect("ok"),
            GuardedRead::Missing
        );
        assert_eq!(
            read_guarded(&scratch.0, "settings.toml", 1024).expect("ok"),
            GuardedRead::Missing
        );
    }

    /// Endless reader that fails as soon as more than `budget` bytes in total
    /// have been asked of it.
    struct Metered {
        budget: u64,
        asked: u64,
    }

    impl Read for Metered {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            self.asked = self
                .asked
                .saturating_add(u64::try_from(buf.len()).expect("fits"));
            if self.asked > self.budget {
                return Err(std::io::Error::other("asked for more than max + 1 bytes"));
            }
            buf.fill(b'x');
            Ok(buf.len())
        }
    }

    #[test]
    fn read_capped_never_asks_the_reader_for_more_than_max_plus_one_bytes() {
        for max in [0_u64, 1, 10, 4096, 256 * 1024] {
            let mut reader = Metered {
                budget: max + 1,
                asked: 0,
            };
            let result = read_capped(&mut reader, max);
            assert!(
                matches!(result, Err(SettingsError::TooLarge)),
                "max {max}: {result:?}"
            );
            assert_eq!(reader.asked, max + 1, "max {max}");
        }
    }

    #[test]
    fn read_capped_returns_content_up_to_the_limit() {
        assert_eq!(
            read_capped(&b"hello"[..], 5).expect("at the limit"),
            b"hello"
        );
        assert_eq!(read_capped(&b"hello"[..], 64).expect("under"), b"hello");
        assert_eq!(read_capped(&b""[..], 0).expect("empty"), b"");
        assert!(matches!(
            read_capped(&b"hello!"[..], 5),
            Err(SettingsError::TooLarge)
        ));
    }

    #[test]
    fn single_file_read_refuses_symlinks_and_directories() {
        let scratch = Scratch::new("single");
        let real = scratch.0.join("real.toml");
        let link = scratch.0.join("link.toml");
        std::fs::write(&real, "ok").expect("write");
        symlink(&real, &link).expect("symlink");
        assert_eq!(
            read_guarded_single_file(&real, 1024).expect("real"),
            content("ok", false)
        );
        assert!(matches!(
            read_guarded_single_file(&link, 1024),
            Err(SettingsError::UnsafePath)
        ));
        assert!(matches!(
            read_guarded_single_file(&scratch.0, 1024),
            Err(SettingsError::UnsafePath)
        ));
        assert_eq!(
            read_guarded_single_file(&scratch.0.join("absent.toml"), 1024)
                .expect("absent"),
            GuardedRead::Missing
        );
    }
}
