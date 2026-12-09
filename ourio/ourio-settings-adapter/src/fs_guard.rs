//! Symlink-safe, bounded reads of files in the Ourio configuration directory.
//!
//! The directory is opened once with `O_NOFOLLOW | O_DIRECTORY`; the file is
//! then opened *through that descriptor* (`/proc/self/fd/<fd>/<name>`) with
//! `O_NOFOLLOW | O_NONBLOCK`, and every decision is taken on descriptor
//! metadata. Swapping the directory or the file for a symlink between two
//! steps therefore cannot redirect the read (E601).
//!
//! The directory and the file must be owned by the effective user (the owner
//! of `/proc/self`), and the directory must not be group- or world-writable;
//! a file that is writable by others is read and flagged (owner question Q1).
//!
//! Without a mounted `/proc` the read fails with
//! [`SettingsError::Io`] (`settings_io`); it never falls back to a path open.

use std::fs::{File, OpenOptions};
use std::io::{ErrorKind, Read};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use crate::error::SettingsError;

/// Where the kernel exposes this process's open descriptors.
const PROC_FD_ROOT: &str = "/proc/self/fd";
/// Owned by the effective user of this process (owner question Q1).
const PROC_SELF: &str = "/proc/self";
/// Group- and world-write permission bits.
const WRITABLE_BY_OTHERS: u32 = 0o022;

/// The users that must own the directory and the file: in production both
/// are the effective user.
#[derive(Debug, Clone, Copy)]
struct ExpectedOwners {
    dir: u32,
    file: u32,
}

/// The effective user as the owner of `/proc/self`, read without `unsafe`.
/// Without a readable `/proc` this fails like the descriptor open does.
fn effective_owners(proc_self: &Path) -> Result<ExpectedOwners, SettingsError> {
    let uid = std::fs::metadata(proc_self)
        .map_err(|_| SettingsError::Io(ErrorKind::Unsupported))?
        .uid();
    Ok(ExpectedOwners {
        dir: uid,
        file: uid,
    })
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
    read_guarded_with(
        Path::new(PROC_FD_ROOT),
        || effective_owners(Path::new(PROC_SELF)),
        dir,
        name,
        max_bytes,
        || {},
    )
}

fn read_guarded_with(
    proc_fd_root: &Path,
    expected_owners: impl FnOnce() -> Result<ExpectedOwners, SettingsError>,
    dir: &Path,
    name: &str,
    max_bytes: u64,
    after_dir_open: impl FnOnce(),
) -> Result<GuardedRead, SettingsError> {
    if name.is_empty() || name == "." || name == ".." || name.contains('/') {
        return Err(SettingsError::UnsafePath);
    }
    let Some(dir_file) = open_dir(dir)? else {
        return Ok(GuardedRead::Missing);
    };
    after_dir_open();
    // Q1: the directory belongs to the effective user and only that user
    // can create, replace or remove files in it.
    let owners = expected_owners()?;
    let dir_meta = dir_file
        .metadata()
        .map_err(|err| SettingsError::Io(err.kind()))?;
    if dir_meta.uid() != owners.dir || dir_meta.mode() & WRITABLE_BY_OTHERS != 0 {
        return Err(SettingsError::OwnerOrMode);
    }

    let anchor = proc_fd_root.join(dir_file.as_raw_fd().to_string());
    let file = match OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(anchor.join(name))
    {
        Ok(file) => file,
        Err(err) if is_unsafe_open_error(&err) => return Err(SettingsError::UnsafePath),
        Err(err) if err.kind() == ErrorKind::NotFound => {
            // A missing `/proc` must not look like a missing settings file.
            return match std::fs::symlink_metadata(&anchor) {
                Ok(_) => Ok(GuardedRead::Missing),
                Err(_) => Err(SettingsError::Io(ErrorKind::Unsupported)),
            };
        }
        Err(err) => return Err(SettingsError::Io(err.kind())),
    };

    let meta = file
        .metadata()
        .map_err(|err| SettingsError::Io(err.kind()))?;
    if !meta.is_file() {
        return Err(SettingsError::UnsafePath);
    }
    if meta.uid() != owners.file {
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

fn open_dir(dir: &Path) -> Result<Option<File>, SettingsError> {
    // `O_NOFOLLOW` only guards the final component, and a trailing `/` or
    // `/.` makes the kernel resolve a symlink there. Open `parent/name`.
    let Some(name) = dir.file_name() else {
        return Err(SettingsError::UnsafePath);
    };
    let normalized = dir
        .parent()
        .map_or_else(|| PathBuf::from(name), |parent| parent.join(name));
    let dir_file = match OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_DIRECTORY)
        .open(normalized)
    {
        Ok(file) => file,
        Err(err) if is_unsafe_open_error(&err) => return Err(SettingsError::UnsafePath),
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(SettingsError::Io(err.kind())),
    };
    let meta = dir_file
        .metadata()
        .map_err(|err| SettingsError::Io(err.kind()))?;
    if !meta.is_dir() {
        return Err(SettingsError::UnsafePath);
    }
    Ok(Some(dir_file))
}

/// `ELOOP`: the last component is a symlink (`O_NOFOLLOW`). `ENOTDIR`: a
/// symlink or other non-directory where `O_DIRECTORY` wants a directory.
/// `ENXIO`: a socket.
fn is_unsafe_open_error(err: &std::io::Error) -> bool {
    matches!(
        err.raw_os_error(),
        Some(libc::ELOOP | libc::ENOTDIR | libc::ENXIO)
    )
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

    /// The production owner source.
    fn own() -> Result<ExpectedOwners, SettingsError> {
        effective_owners(Path::new(PROC_SELF))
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
        owners: Result<ExpectedOwners, SettingsError>,
        ourio: &Path,
    ) -> Result<GuardedRead, SettingsError> {
        read_guarded_with(
            Path::new(PROC_FD_ROOT),
            || owners,
            ourio,
            "settings.toml",
            1024,
            || {},
        )
    }

    #[test]
    fn the_effective_user_is_the_owner_of_proc_self() {
        let scratch = Scratch::new("euid");
        let mine = std::fs::metadata(&scratch.0).expect("meta").uid();
        let owners = own().expect("/proc/self");
        assert_eq!((owners.dir, owners.file), (mine, mine));
        assert!(matches!(
            effective_owners(&scratch.0.join("no-proc-self")),
            Err(SettingsError::Io(ErrorKind::Unsupported))
        ));
    }

    #[test]
    fn a_directory_owned_by_another_user_is_refused() {
        let scratch = Scratch::new("dir-owner");
        let ourio = ourio_with_file(&scratch);
        let mine = own().expect("owners");
        let other = mine.dir.wrapping_add(1);

        let foreign_dir = ExpectedOwners { dir: other, ..mine };
        assert!(matches!(
            read_as(Ok(foreign_dir), &ourio),
            Err(SettingsError::OwnerOrMode)
        ));
        assert_eq!(
            read_as(Ok(mine), &ourio).expect("own"),
            content("genuine", false)
        );
    }

    #[test]
    fn a_file_owned_by_another_user_is_refused() {
        let scratch = Scratch::new("file-owner");
        let ourio = ourio_with_file(&scratch);
        let mine = own().expect("owners");
        let foreign_file = ExpectedOwners {
            file: mine.file.wrapping_add(1),
            ..mine
        };
        assert!(matches!(
            read_as(Ok(foreign_file), &ourio),
            Err(SettingsError::OwnerOrMode)
        ));
        // The owner is checked before any byte is read or decoded: content
        // that is not UTF-8 is refused for its owner, not for its bytes.
        std::fs::write(ourio.join("settings.toml"), b"\xff").expect("write");
        let result = read_as(Ok(foreign_file), &ourio);
        assert!(
            matches!(result, Err(SettingsError::OwnerOrMode)),
            "{result:?}"
        );
        assert!(matches!(
            read_as(Ok(mine), &ourio),
            Err(SettingsError::InvalidUtf8)
        ));
        // A non-regular file of a foreign owner is refused as non-regular.
        std::fs::remove_file(ourio.join("settings.toml")).expect("remove");
        std::fs::create_dir(ourio.join("settings.toml")).expect("dir in place");
        assert!(matches!(
            read_as(Ok(foreign_file), &ourio),
            Err(SettingsError::UnsafePath)
        ));
        std::fs::remove_dir(ourio.join("settings.toml")).expect("remove dir");
        std::fs::write(ourio.join("settings.toml"), "genuine").expect("write");
        // A missing file in an acceptable directory is still just missing.
        std::fs::remove_file(ourio.join("settings.toml")).expect("remove");
        assert_eq!(
            read_as(Ok(foreign_file), &ourio).expect("missing"),
            GuardedRead::Missing
        );
    }

    #[test]
    fn an_unknown_effective_user_fails_as_io_but_a_missing_directory_stays_missing() {
        let scratch = Scratch::new("no-euid");
        let ourio = ourio_with_file(&scratch);
        let unknown = || Err(SettingsError::Io(ErrorKind::Unsupported));
        let result = read_as(unknown(), &ourio);
        assert!(
            matches!(result, Err(SettingsError::Io(ErrorKind::Unsupported))),
            "{result:?}"
        );
        assert_eq!(
            read_as(unknown(), &scratch.0.join("absent")).expect("missing dir"),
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
        std::fs::create_dir(&attacker).expect("attacker dir");
        std::fs::write(ourio.join("settings.toml"), "genuine").expect("write genuine");
        std::fs::write(attacker.join("settings.toml"), "attacker")
            .expect("write attacker");

        let read = read_guarded_with(
            Path::new(PROC_FD_ROOT),
            own,
            &ourio,
            "settings.toml",
            1024,
            || {
                std::fs::rename(&ourio, &moved).expect("move the checked directory away");
                symlink(&attacker, &ourio).expect("swap in a symlink");
            },
        )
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
        let file = ourio.join("settings.toml");
        let outside = scratch.0.join("outside.toml");
        std::fs::write(&file, "genuine").expect("write genuine");
        std::fs::write(&outside, "attacker").expect("write attacker");

        let result = read_guarded_with(
            Path::new(PROC_FD_ROOT),
            own,
            &ourio,
            "settings.toml",
            1024,
            || {
                std::fs::remove_file(&file).expect("remove");
                symlink(&outside, &file).expect("swap in a symlink");
            },
        );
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
    fn without_proc_the_read_fails_as_io_and_never_looks_like_a_missing_file() {
        let scratch = Scratch::new("noproc");
        let ourio = scratch.0.join("ourio");
        std::fs::create_dir(&ourio).expect("ourio dir");
        std::fs::write(ourio.join("settings.toml"), "genuine").expect("write");
        let no_proc = scratch.0.join("no-proc-here");

        let result =
            read_guarded_with(&no_proc, own, &ourio, "settings.toml", 1024, || {});
        assert!(
            matches!(result, Err(SettingsError::Io(ErrorKind::Unsupported))),
            "{result:?}"
        );
        if let Err(err) = result {
            assert_eq!(err.code(), "settings_io");
        }
        // Also when the file is absent: still not `Missing`.
        let result = read_guarded_with(&no_proc, own, &ourio, "stack.toml", 1024, || {});
        assert!(matches!(result, Err(SettingsError::Io(_))), "{result:?}");
        // With the real root the same calls work.
        assert_eq!(
            read_guarded(&ourio, "settings.toml", 1024).expect("real /proc"),
            content("genuine", false)
        );
        assert_eq!(
            read_guarded(&ourio, "stack.toml", 1024).expect("real /proc"),
            GuardedRead::Missing
        );
    }
}
