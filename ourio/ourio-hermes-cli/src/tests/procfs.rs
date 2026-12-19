//! Unit tests for `/proc` reading: the stat line is parsed from the last `)`,
//! so a process name with spaces and brackets cannot shift the fields, and
//! process names are never looked at.

use std::fs;
use std::path::Path;

use tempfile::tempdir;

use crate::procfs::{ShellProbe, live_groups, parse_stat, pts_device};

/// A stat line as the kernel writes it; only the fields the helper uses vary.
fn stat_line(pid: u32, name: &str, state: char, group: i32, foreground: i32) -> String {
    format!(
        "{pid} ({name}) {state} 4242 {group} {group} 34819 {foreground} 4194560 1 2 3 4 \
         5 6 7 8 20 0 1 0 987654 1000000 100 18446744073709551615 1 1 0 0 0 0 0 0 0 0 0 \
         0 17 3 0 0 0 0 0 0 0 0 0 0 0 0 0\n"
    )
}

fn write_stat(root: &Path, pid: u32, line: &str) {
    let dir = root.join(pid.to_string());
    fs::create_dir_all(&dir).expect("pid dir");
    fs::write(dir.join("stat"), line).expect("stat file");
}

#[test]
fn fields_are_read_after_the_last_closing_bracket() {
    for name in [
        "bash",
        "my shell",
        "weird) R 1 2 3 4 5",
        "a (b) (c)) S 9 9 9 9 9",
        ")))",
        "",
    ] {
        let stat = parse_stat(&stat_line(77, name, 'S', 500, 612)).expect(name);
        assert_eq!(stat.state, b'S', "{name:?}");
        assert_eq!(stat.parent, 4242, "{name:?}");
        assert_eq!(stat.group, 500, "{name:?}");
        assert_eq!(stat.tty_nr, 34819, "{name:?}");
        assert_eq!(stat.foreground, 612, "{name:?}");
        assert_eq!(stat.start_time, 987_654, "{name:?}");
    }
}

#[test]
fn a_shell_without_a_terminal_reports_no_foreground_group() {
    let line = stat_line(5, "sh", 'S', 5, -1).replace(" 34819 ", " 0 ");
    let stat = parse_stat(&line).expect("parse");
    assert_eq!(stat.foreground, -1);
    assert_eq!(stat.tty_nr, 0);
}

#[test]
fn broken_stat_text_is_refused() {
    for bad in [
        "",
        "12 (bash",
        "12 (bash) S 1 2",
        "12 (bash) S x 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20",
        "no brackets at all",
    ] {
        assert!(parse_stat(bad).is_none(), "{bad:?}");
    }
}

#[test]
fn the_terminal_number_maps_to_the_pts_device() {
    // major 136, minor 0 and 3
    assert_eq!(pts_device(34816).as_deref(), Some("/dev/pts/0"));
    assert_eq!(pts_device(34819).as_deref(), Some("/dev/pts/3"));
    // minor 300: low byte 0x2c, high bits in bits 20..
    assert_eq!(
        pts_device((1 << 20) | (136 << 8) | 0x2c).as_deref(),
        Some("/dev/pts/300")
    );
    // major 137 continues the numbering after 2^20 devices
    assert_eq!(
        pts_device((137 << 8) | 5).as_deref(),
        Some("/dev/pts/1048581")
    );
    // a virtual console (major 4), no terminal, and nonsense
    assert_eq!(pts_device((4 << 8) | 1), None);
    assert_eq!(pts_device(0), None);
    assert_eq!(pts_device(-1), None);
}

#[test]
fn the_probe_follows_one_shell_and_notices_its_end_and_a_reused_pid() {
    let root = tempdir().expect("tempdir");
    write_stat(root.path(), 900, &stat_line(900, "bash", 'S', 900, 900));
    let (probe, first) = ShellProbe::open(root.path(), 900).expect("open");
    assert_eq!(first.group, 900);
    assert_eq!(probe.read().expect("alive").foreground, 900);

    // A job takes the terminal.
    write_stat(root.path(), 900, &stat_line(900, "bash", 'S', 900, 950));
    assert_eq!(probe.read().expect("alive").foreground, 950);

    // The pid is reused: same number, another start time.
    let reused = stat_line(900, "bash", 'S', 900, 900).replace(" 987654 ", " 987999 ");
    write_stat(root.path(), 900, &reused);
    assert!(probe.read().is_none(), "another process has the pid now");

    // A zombie is an ended shell.
    write_stat(root.path(), 901, &stat_line(901, "bash", 'S', 901, 901));
    let (probe, _) = ShellProbe::open(root.path(), 901).expect("open");
    write_stat(root.path(), 901, &stat_line(901, "bash", 'Z', 901, 901));
    assert!(probe.read().is_none());

    assert!(
        ShellProbe::open(root.path(), 12345).is_none(),
        "no such process"
    );
    write_stat(root.path(), 902, &stat_line(902, "bash", 'Z', 902, 902));
    assert!(
        ShellProbe::open(root.path(), 902).is_none(),
        "already ended"
    );
}

#[test]
fn a_real_process_is_followed_until_it_ends() {
    let mut child = std::process::Command::new("sleep")
        .arg("30")
        .spawn()
        .expect("spawn sleep");
    let (probe, stat) = ShellProbe::open(Path::new("/proc"), child.id()).expect("open");
    assert_eq!(stat.parent, i32::try_from(std::process::id()).expect("pid"));
    assert!(probe.read().is_some());
    child.kill().expect("kill");
    child.wait().expect("wait");
    assert!(
        probe.read().is_none(),
        "the kernel reports the process gone"
    );
}

#[test]
fn group_membership_is_read_from_the_group_field_only() {
    let root = tempdir().expect("tempdir");
    write_stat(root.path(), 10, &stat_line(10, "bash", 'S', 10, 10));
    write_stat(
        root.path(),
        20,
        &stat_line(20, "has (700) inside", 'T', 600, 10),
    );
    write_stat(root.path(), 21, &stat_line(21, "dead", 'Z', 610, 10));
    write_stat(root.path(), 22, &stat_line(22, "second", 'S', 600, 10));
    fs::create_dir_all(root.path().join("self")).expect("non-numeric entry");
    fs::write(root.path().join("uptime"), "1 1\n").expect("file entry");

    // One walk answers for every group at once.
    let live = live_groups(root.path()).expect("the fake /proc can be listed");
    assert_eq!(
        live.iter().copied().collect::<Vec<_>>(),
        [10, 600],
        "a stopped job is a member; names are not searched (700); \
         a zombie is not a member (610)"
    );
    // If /proc cannot be listed there is no answer: the caller clears nothing.
    assert!(live_groups(&root.path().join("missing")).is_none());
}

#[test]
fn an_entry_without_a_readable_stat_does_not_end_the_walk() {
    // A process can end between the listing and the read, and under
    // `hidepid` an entry can be unreadable. Such an entry says nothing about
    // the other processes: the walk goes on, and a group with a live member
    // further on is still reported alive. An empty answer here would clear a
    // registration on a guess.
    //
    // The order in which a directory is listed is not defined (some file
    // systems list the newest entry first, some the oldest, some by hash), so
    // entries without a usable stat file and live members are created in
    // turn: whichever way the listing runs, entries of the first kind stand
    // before live members.
    let root = tempdir().expect("tempdir");
    let mut expected = Vec::new();
    for pid in 1..=60_u32 {
        if pid % 3 == 0 {
            let group = 7000 + i32::try_from(pid).expect("pid");
            write_stat(root.path(), pid, &stat_line(pid, "job", 'T', group, 10));
            expected.push(group);
            continue;
        }
        let dir = root.path().join(pid.to_string());
        fs::create_dir_all(&dir).expect("pid dir");
        match pid % 5 {
            // The process ended after the listing: no stat file at all.
            0 => {}
            // Bytes that are not text: the read itself fails.
            1 => fs::write(dir.join("stat"), [0xff_u8, 0xfe, 0x00, 0xc3]).expect("stat"),
            // Something that cannot be read as a file.
            2 => fs::create_dir(dir.join("stat")).expect("stat dir"),
            // A link to nothing.
            3 => std::os::unix::fs::symlink("gone", dir.join("stat")).expect("stat link"),
            // Readable text that is not a stat line.
            _ => fs::write(dir.join("stat"), "not a stat line\n").expect("stat"),
        }
    }

    let groups = live_groups(root.path()).expect("the fake /proc can be listed");
    assert_eq!(
        groups.into_iter().collect::<Vec<_>>(),
        expected,
        "every live member is found, whatever stands before it in the listing"
    );

    // The smallest case, with the entry without a stat file created before
    // the live member and after it, so that one of the two is listed first.
    let before = tempdir().expect("tempdir");
    fs::create_dir_all(before.path().join("1")).expect("pid dir");
    write_stat(before.path(), 2, &stat_line(2, "job", 'T', 800, 10));
    assert!(live_groups(before.path()).expect("listed").contains(&800));
    let after = tempdir().expect("tempdir");
    write_stat(after.path(), 2, &stat_line(2, "job", 'T', 800, 10));
    fs::create_dir_all(after.path().join("1")).expect("pid dir");
    assert!(live_groups(after.path()).expect("listed").contains(&800));
}

#[test]
fn a_member_that_runs_as_another_user_keeps_its_group_alive() {
    // A fake /proc whose `self` belongs to another user than the entries
    // below it (the system root directory is owned by uid 0, the entries by
    // the user running the test): seen from `self`, pid 30 is a process of
    // someone else. That is a job started through `sudo`: it runs as another
    // user and stays in the process group the shell gave it. Its group is
    // alive, so a suspended job of that kind is not taken as ended.
    let foreign = tempdir().expect("tempdir");
    std::os::unix::fs::symlink("/", foreign.path().join("self")).expect("self link");
    write_stat(foreign.path(), 30, &stat_line(30, "job", 'T', 300, 10));
    write_stat(foreign.path(), 31, &stat_line(31, "gone", 'Z', 310, 10));
    assert_eq!(
        live_groups(foreign.path())
            .expect("listed")
            .into_iter()
            .collect::<Vec<_>>(),
        [300],
        "the owner of an entry is not looked at; a zombie is still no member"
    );

    // The same entry under a `self` of this user, and without any `self`.
    let own = tempdir().expect("tempdir");
    fs::create_dir_all(own.path().join("self")).expect("self dir");
    write_stat(own.path(), 30, &stat_line(30, "job", 'T', 300, 10));
    assert!(live_groups(own.path()).expect("listed").contains(&300));
    let bare = tempdir().expect("tempdir");
    write_stat(bare.path(), 30, &stat_line(30, "job", 'T', 300, 10));
    assert!(live_groups(bare.path()).expect("listed").contains(&300));
}
