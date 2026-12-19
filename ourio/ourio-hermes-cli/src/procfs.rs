//! What the watcher reads from `/proc`: numbers only.
//!
//! The stat line is parsed from its last `)`, because the process name in
//! front of it may hold spaces and brackets. The name itself, command lines
//! and environments are never read.

use std::collections::BTreeSet;
use std::fs::{self, File};
use std::os::unix::fs::{FileExt, MetadataExt};
use std::path::{Path, PathBuf};

/// The fields of `/proc/<pid>/stat` the helper uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Stat {
    /// Process state letter (`R`, `S`, `T`, `Z`, ...).
    pub(crate) state: u8,
    /// Pid of the parent process.
    pub(crate) parent: i32,
    /// Process group of the process.
    pub(crate) group: i32,
    /// Controlling terminal as the kernel's device number.
    pub(crate) tty_nr: i32,
    /// Process group that owns the terminal in the foreground, `-1` without
    /// a terminal.
    pub(crate) foreground: i32,
    /// Start time in clock ticks since boot; with the pid it names one
    /// process for good.
    pub(crate) start_time: u64,
}

impl Stat {
    /// A zombie or dead entry is a process that has ended.
    fn ended(&self) -> bool {
        matches!(self.state, b'Z' | b'X' | b'x')
    }
}

/// Parses the text of a stat file.
pub(crate) fn parse_stat(text: &str) -> Option<Stat> {
    let (_, after_name) = text.rsplit_once(')')?;
    let mut fields = after_name.split_ascii_whitespace();
    let state = *fields.next()?.as_bytes().first()?;
    let parent = fields.next()?.parse().ok()?;
    let group = fields.next()?.parse().ok()?;
    let _session = fields.next()?;
    let tty_nr = fields.next()?.parse().ok()?;
    let foreground = fields.next()?.parse().ok()?;
    // Field 22 of the line: 13 more fields follow the foreground group.
    let start_time = fields.nth(13)?.parse().ok()?;
    Some(Stat {
        state,
        parent,
        group,
        tty_nr,
        foreground,
        start_time,
    })
}

/// Maps a terminal device number to its `/dev/pts/<N>` path, the name Hermes
/// derives its breadcrumb key from. `None` when the terminal is not a
/// pseudo-terminal (or there is none).
pub(crate) fn pts_device(tty_nr: i32) -> Option<String> {
    const FIRST_PTS_MAJOR: u32 = 136;
    const LAST_PTS_MAJOR: u32 = 143;
    let number = u32::try_from(tty_nr).ok()?;
    let major = (number >> 8) & 0xfff;
    let minor = (number & 0xff) | ((number >> 12) & 0xfff00);
    if !(FIRST_PTS_MAJOR..=LAST_PTS_MAJOR).contains(&major) {
        return None;
    }
    let index = ((major - FIRST_PTS_MAJOR) << 20) | minor;
    Some(format!("/dev/pts/{index}"))
}

/// An open handle on one process's stat file.
///
/// The file is opened once. Later reads go through the same descriptor, so
/// they cost one system call, and the kernel answers "no such process" once
/// that very process is gone, even if its pid number is in use again. The
/// start time is compared as well.
#[derive(Debug)]
pub(crate) struct ShellProbe {
    stat: File,
    start_time: u64,
}

impl ShellProbe {
    /// Opens the stat file of `pid` under `proc_root` (`/proc`). `None` when
    /// the process does not exist or has ended.
    pub(crate) fn open(proc_root: &Path, pid: u32) -> Option<(Self, Stat)> {
        let stat = File::open(proc_root.join(pid.to_string()).join("stat")).ok()?;
        let first = read_stat(&stat).filter(|stat| !stat.ended())?;
        let probe = Self {
            stat,
            start_time: first.start_time,
        };
        Some((probe, first))
    }

    /// Reads the current values. `None` when the process has ended or the pid
    /// now belongs to another process.
    pub(crate) fn read(&self) -> Option<Stat> {
        read_stat(&self.stat)
            .filter(|stat| !stat.ended() && stat.start_time == self.start_time)
    }
}

fn read_stat(file: &File) -> Option<Stat> {
    // A stat line is well under 1 KiB; the name is at most 16 bytes.
    let mut buf = [0_u8; 1024];
    let len = file.read_at(&mut buf, 0).ok()?;
    parse_stat(std::str::from_utf8(buf.get(..len)?).ok()?)
}

/// Collects the process groups that have a live member among this user's
/// processes, in one walk over `proc_root`.
///
/// Only the group field of each stat line is looked at. The walk is done at
/// the moment the terminal returns to the shell (and when the list of
/// remembered groups has to be pruned), never at an idle tick. The user is
/// the owner of `<proc_root>/self`; when that cannot be read, every entry
/// counts. `None` when `proc_root` cannot be listed: the caller then assumes
/// that every group still lives, so nothing is cleared on a guess.
pub(crate) fn live_groups(proc_root: &Path) -> Option<BTreeSet<i32>> {
    let entries = fs::read_dir(proc_root).ok()?;
    let own_user = fs::metadata(proc_root.join("self"))
        .map(|meta| meta.uid())
        .ok();
    let mut groups = BTreeSet::new();
    for entry in entries.flatten() {
        let name = entry.file_name();
        if !name.as_encoded_bytes().iter().all(u8::is_ascii_digit) {
            continue;
        }
        if let Some(user) = own_user
            && entry.metadata().is_ok_and(|meta| meta.uid() != user)
        {
            continue;
        }
        let Ok(text) = fs::read_to_string(entry.path().join("stat")) else {
            continue;
        };
        if let Some(stat) = parse_stat(&text)
            && !stat.ended()
        {
            groups.insert(stat.group);
        }
    }
    Some(groups)
}

/// Returns the working directory of `pid`, read from its `cwd` link.
pub(crate) fn cwd_of(proc_root: &Path, pid: u32) -> Option<PathBuf> {
    fs::read_link(proc_root.join(pid.to_string()).join("cwd")).ok()
}
