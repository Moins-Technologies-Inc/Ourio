//! Symlink-safe, bounded reads of files in the Ourio configuration directory.
//!
//! The directory is opened once with `O_NOFOLLOW | O_DIRECTORY`; the file is
//! then opened *through that descriptor* (`/proc/self/fd/<fd>/<name>`) with
//! `O_NOFOLLOW | O_NONBLOCK`, and every decision is taken on descriptor
//! metadata. Swapping the directory or the file for a symlink between two
//! steps therefore cannot redirect the read (E601).
//!
//! Without a mounted `/proc` the read fails with
//! [`SettingsError::Io`] (`settings_io`); it never falls back to a path open.

use std::fs::{File, OpenOptions};
use std::io::{ErrorKind, Read};
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use crate::error::SettingsError;

/// Where the kernel exposes this process's open descriptors.
const PROC_FD_ROOT: &str = "/proc/self/fd";

/// Result of a guarded read.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum GuardedRead {
    /// The directory or the file does not exist.
    Missing,
    /// The file is a regular file within the size limit, decoded as UTF-8.
    Content(String),
}

/// Reads `dir/name`, refusing symlinks and non-regular files on both path
/// components, files larger than `max_bytes`, and invalid UTF-8.
pub(crate) fn read_guarded(
    dir: &Path,
    name: &str,
    max_bytes: u64,
) -> Result<GuardedRead, SettingsError> {
    read_guarded_with(Path::new(PROC_FD_ROOT), dir, name, max_bytes, || {})
}

fn read_guarded_with(
    proc_fd_root: &Path,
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
    if meta.len() > max_bytes {
        return Err(SettingsError::TooLarge);
    }

    String::from_utf8(read_capped(file, max_bytes)?)
        .map(GuardedRead::Content)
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
            &ourio,
            "settings.toml",
            1024,
            || {
                std::fs::rename(&ourio, &moved).expect("move the checked directory away");
                symlink(&attacker, &ourio).expect("swap in a symlink");
            },
        )
        .expect("read stays anchored to the checked directory");
        assert_eq!(read, GuardedRead::Content("genuine".to_owned()));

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

        let result = read_guarded_with(&no_proc, &ourio, "settings.toml", 1024, || {});
        assert!(
            matches!(result, Err(SettingsError::Io(ErrorKind::Unsupported))),
            "{result:?}"
        );
        if let Err(err) = result {
            assert_eq!(err.code(), "settings_io");
        }
        // Also when the file is absent: still not `Missing`.
        let result = read_guarded_with(&no_proc, &ourio, "stack.toml", 1024, || {});
        assert!(matches!(result, Err(SettingsError::Io(_))), "{result:?}");
        // With the real root the same calls work.
        assert_eq!(
            read_guarded(&ourio, "settings.toml", 1024).expect("real /proc"),
            GuardedRead::Content("genuine".to_owned())
        );
        assert_eq!(
            read_guarded(&ourio, "stack.toml", 1024).expect("real /proc"),
            GuardedRead::Missing
        );
    }
}
