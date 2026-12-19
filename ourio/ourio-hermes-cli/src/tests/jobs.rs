//! Bounded job bookkeeping (review of Slice 1, major 3): membership is read
//! with one walk over `/proc`, the list of remembered groups is pruned and
//! bounded, and a shell loop that starts thousands of short jobs neither
//! grows the list nor causes many walks in one tick.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use ourio_hermes::{BreadcrumbSnapshot, ProfileName, TtyBreadcrumb};
use tempfile::{TempDir, tempdir};

use crate::logging::Reason;
use crate::procfs::live_groups;
use crate::watch::jobs::{FIRST_PRUNE_AT, JobGroups, MAX_GROUPS};
use crate::watch::machine::{Host, Machine, ShellView, Step};

use super::machine::{Call, FakeHost, Run, SHELL, resume, settings};

const TICK: Duration = Duration::from_millis(1000);

fn set(groups: &[i32]) -> BTreeSet<i32> {
    groups.iter().copied().collect()
}

/// A host whose processes are the entries of a fake `/proc` directory, read
/// by the real walk.
struct ProcHost {
    proc_root: TempDir,
    foreground: i32,
    walks: usize,
}

impl ProcHost {
    fn new() -> Self {
        let proc_root = tempdir().expect("tempdir");
        fs::create_dir_all(proc_root.path().join("self")).expect("self entry");
        Self {
            proc_root,
            foreground: SHELL,
            walks: 0,
        }
    }

    fn stat_path(&self, pid: i32) -> PathBuf {
        self.proc_root.path().join(pid.to_string())
    }

    /// A process that is its own group leader appears.
    fn spawn(&self, pid: i32) {
        let dir = self.stat_path(pid);
        fs::create_dir_all(&dir).expect("pid dir");
        fs::write(
            dir.join("stat"),
            format!(
                "{pid} (short job) S {SHELL} {pid} {pid} 34819 {pid} 4194560 1 2 3 4 5 6 7 \
                 8 20 0 1 0 987654 1000000 100\n"
            ),
        )
        .expect("stat file");
    }

    fn exit(&self, pid: i32) {
        fs::remove_dir_all(self.stat_path(pid)).expect("remove pid dir");
    }
}

impl Host for ProcHost {
    fn shell(&mut self) -> Option<ShellView> {
        Some(ShellView {
            group: SHELL,
            foreground: self.foreground,
            parent: 50,
        })
    }
    fn live_groups(&mut self) -> Option<BTreeSet<i32>> {
        self.walks += 1;
        live_groups(self.proc_root.path())
    }
    fn shell_cwd(&mut self) -> Option<PathBuf> {
        None
    }
    fn snapshot(&mut self) -> BreadcrumbSnapshot {
        BreadcrumbSnapshot::new()
    }
    fn read(&mut self, _profile: &ProfileName) -> Result<Option<TtyBreadcrumb>, Reason> {
        Ok(None)
    }
    fn register(&mut self, _cwd: &Path, _argv: &[String]) -> Result<(), Reason> {
        Ok(())
    }
    fn clear(&mut self) -> Result<(), Reason> {
        Ok(())
    }
    fn save(&mut self) -> Result<(), Reason> {
        Ok(())
    }
    fn pause(&mut self, _wait: Duration) {}
}

#[test]
fn a_loop_of_thousands_of_short_jobs_keeps_the_list_and_the_walks_bounded() {
    const JOBS: i32 = 5000;
    let mut machine = Machine::start(ProcHost::new(), settings(false), None)
        .expect("the shell is alive");
    let mut now = Instant::now();
    let mut most_remembered = 0;
    let mut most_walks_in_one_tick = 0;

    // `while :; do short-command; done`: at every look another group owns
    // the terminal, and the one before has ended.
    for job in 0..JOBS {
        let pid = 1000 + job;
        machine.host_mut().spawn(pid);
        machine.host_mut().foreground = pid;
        let before = machine.host_mut().walks;
        assert!(matches!(machine.tick(now), Step::Sleep(_)));
        most_walks_in_one_tick =
            most_walks_in_one_tick.max(machine.host_mut().walks - before);
        most_remembered = most_remembered.max(machine.remembered_groups());
        machine.host_mut().exit(pid);
        now += TICK;
    }
    let walks_during_the_loop = machine.host_mut().walks;

    // The loop ends: the terminal is back with the shell.
    machine.host_mut().foreground = SHELL;
    assert!(matches!(machine.tick(now), Step::Sleep(_)));
    let walks_at_the_end = machine.host_mut().walks - walks_during_the_loop;

    assert_eq!(
        walks_at_the_end, 1,
        "one walk at the moment the terminal returns"
    );
    assert!(
        most_walks_in_one_tick <= 1,
        "never more than one walk in a tick"
    );
    assert!(
        most_remembered <= FIRST_PRUNE_AT,
        "the list stays short: {most_remembered} groups at most"
    );
    let jobs = usize::try_from(JOBS).expect("count");
    assert!(
        walks_during_the_loop <= jobs / (FIRST_PRUNE_AT - 1) + 1,
        "one walk per {FIRST_PRUNE_AT} new groups, not one per tick: {walks_during_the_loop}"
    );
    assert_eq!(machine.remembered_groups(), 0, "the job has ended");
}

#[test]
fn many_living_groups_are_bounded_and_such_a_job_never_counts_as_ended() {
    // Every group stays alive (a pile of suspended jobs).
    let everything: Vec<i32> = (1..=1000).collect();
    let live = set(&everything);
    let mut walks = 0;
    let mut groups = JobGroups::new(1);
    for group in 2..=1000 {
        groups.remember(group, || {
            walks += 1;
            Some(live.clone())
        });
        assert!(groups.len() <= MAX_GROUPS, "never more than {MAX_GROUPS}");
    }
    assert_eq!(groups.len(), MAX_GROUPS);
    assert!(walks <= 1000, "at most one walk per new group");

    // All of them end. A group that was forgotten may still live for all
    // the watcher knows, so the job is not taken as ended: nothing is
    // cleared on a guess.
    assert!(!groups.ended(Some(&BTreeSet::new())));
    assert_eq!(groups.len(), 0);
}

#[test]
fn the_list_is_pruned_when_it_reaches_its_threshold_and_not_before() {
    let mut walks = 0;
    let mut groups = JobGroups::new(1);
    for group in 2..=i32::try_from(FIRST_PRUNE_AT).expect("small") {
        groups.remember(group, || {
            walks += 1;
            Some(BTreeSet::new())
        });
    }
    assert_eq!(walks, 0, "below the threshold nothing is read");
    assert_eq!(groups.len(), FIRST_PRUNE_AT);

    // The next new group triggers one walk; only group 7 still lives.
    groups.remember(500, || {
        walks += 1;
        Some(set(&[7]))
    });
    assert_eq!(walks, 1);
    assert_eq!(groups.len(), 2, "group 7 and the new one");

    // A group that is already remembered costs nothing.
    groups.remember(7, || {
        walks += 1;
        None
    });
    assert_eq!(walks, 1);

    assert!(!groups.ended(Some(&set(&[7]))), "group 7 lives");
    assert!(groups.ended(Some(&BTreeSet::new())));
}

#[test]
fn without_an_answer_from_proc_every_group_counts_as_alive() {
    let mut groups = JobGroups::new(1);
    assert!(!groups.ended(None), "nothing is cleared on a guess");
    assert_eq!(groups.len(), 1);
    assert!(groups.ended(Some(&BTreeSet::new())));

    // The same through the machine: no clear while /proc cannot be read.
    let mut run = Run::start(FakeHost::at_prompt(), false, None);
    run.host().foreground(200);
    run.host().write("default", "ses_a", Some("/srv/a"));
    run.ticks(1);
    run.host().proc_unreadable = true;
    run.host().job_ends(200);
    run.ticks(8);
    assert_eq!(
        run.calls(),
        [Call::Save, resume("ses_a", "/srv/a", "default"), Call::Save]
    );
}

#[test]
fn a_suspended_job_among_a_loop_of_short_ones_is_still_remembered() {
    let mut run = Run::start(FakeHost::at_prompt(), false, None);
    run.host().foreground(200); // Hermes
    run.host().write("default", "ses_a", Some("/srv/a"));
    run.ticks(1);
    let expected = [Call::Save, resume("ses_a", "/srv/a", "default"), Call::Save];
    run.host().foreground(SHELL); // Ctrl-Z
    run.ticks(1);
    // A long loop of short commands while Hermes stays suspended.
    for group in 1000..1300 {
        run.host().foreground(group);
        run.ticks(1);
        run.host().members.remove(&group);
    }
    run.host().foreground(SHELL);
    run.ticks(8);
    assert_eq!(run.calls(), expected, "Hermes is suspended, not quit");
    assert!(run.machine.remembered_groups() <= FIRST_PRUNE_AT);
    assert!(
        run.host().membership_reads <= 300 / (FIRST_PRUNE_AT - 2) + 3,
        "walks: {}",
        run.host().membership_reads
    );
}
