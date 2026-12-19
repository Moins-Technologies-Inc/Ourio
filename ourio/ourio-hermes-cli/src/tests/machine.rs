//! Unit tests for the watcher's state machine (plan `OUR-041`, section 1.5 A)
//! against a scripted host: no process, no clock, no file.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use ourio_hermes::{
    BreadcrumbIdentity, BreadcrumbSnapshot, ProfileName, SessionId, TtyBreadcrumb,
};

use crate::env::RetryPolicy;
use crate::logging::Reason;
use crate::spec::{ResumeSpec, resume_argv, shell_only_argv};
use crate::watch::machine::{Host, Machine, Settings, ShellView, Step};

const HELPER: &str = "/usr/bin/ourio-hermes";
pub(super) const SHELL: i32 = 100;
const SERVER: i32 = 50;
const GRACE: Duration = Duration::from_millis(3000);
const TICK: Duration = Duration::from_millis(1000);

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Call {
    Register(Vec<String>),
    Clear,
    Save,
}

#[derive(Default)]
pub(super) struct FakeHost {
    pub(super) shell: Option<ShellView>,
    /// Groups with a live member; `membership_reads` counts the walks.
    pub(super) members: BTreeSet<i32>,
    pub(super) membership_reads: usize,
    /// `/proc` cannot be read: no walk gives an answer.
    pub(super) proc_unreadable: bool,
    pub(super) cwd: Option<PathBuf>,
    pub(super) cwd_reads: usize,
    crumbs: BTreeMap<ProfileName, (BreadcrumbIdentity, Result<TtyBreadcrumb, Reason>)>,
    /// The next records cannot look at any home.
    pub(super) blind_records: usize,
    /// Homes no record can look at until they are removed from here.
    pub(super) unreadable: BTreeSet<ProfileName>,
    pub(super) reads: usize,
    pub(super) calls: Vec<Call>,
    failures_left: usize,
    pub(super) pauses: Vec<Duration>,
    next_inode: u64,
}

impl FakeHost {
    pub(super) fn at_prompt() -> Self {
        Self {
            shell: Some(ShellView {
                group: SHELL,
                foreground: SHELL,
                parent: SERVER,
            }),
            cwd: Some(PathBuf::from("/srv/shell dir")),
            next_inode: 1,
            ..Self::default()
        }
    }

    pub(super) fn foreground(&mut self, group: i32) {
        if let Some(shell) = self.shell.as_mut() {
            shell.foreground = group;
        }
        if group != SHELL {
            self.members.insert(group);
        }
    }

    /// The job's processes are gone and the terminal is back with the shell.
    pub(super) fn job_ends(&mut self, group: i32) {
        self.members.remove(&group);
        self.foreground(SHELL);
    }

    fn identity(&mut self) -> BreadcrumbIdentity {
        self.next_inode += 1;
        BreadcrumbIdentity::new(
            self.next_inode,
            SystemTime::UNIX_EPOCH + Duration::from_secs(self.next_inode),
        )
    }

    /// Hermes writes a breadcrumb: a new file with a new identity.
    pub(super) fn write(&mut self, profile: &str, session: &str, cwd: Option<&str>) {
        let profile = ProfileName::new(profile).expect("profile");
        let identity = self.identity();
        let crumb = TtyBreadcrumb {
            session_id: SessionId::new(session).expect("session id"),
            cwd: cwd.map(PathBuf::from),
            profile: profile.clone(),
            identity,
        };
        self.crumbs.insert(profile, (identity, Ok(crumb)));
    }

    fn write_refused(&mut self, reason: Reason) {
        let identity = self.identity();
        self.crumbs
            .insert(ProfileName::default_profile(), (identity, Err(reason)));
    }

    pub(super) fn fail(&mut self, registration_calls: usize) {
        self.failures_left = registration_calls;
    }

    fn outcome(&mut self) -> Result<(), Reason> {
        if self.failures_left > 0 {
            self.failures_left -= 1;
            Err(Reason::ZellijFailed)
        } else {
            Ok(())
        }
    }
}

impl Host for FakeHost {
    fn shell(&mut self) -> Option<ShellView> {
        self.shell
    }

    fn live_groups(&mut self) -> Option<BTreeSet<i32>> {
        self.membership_reads += 1;
        (!self.proc_unreadable).then(|| self.members.clone())
    }

    fn shell_cwd(&mut self) -> Option<PathBuf> {
        self.cwd_reads += 1;
        self.cwd.clone()
    }

    fn snapshot(&mut self) -> BreadcrumbSnapshot {
        if self.blind_records > 0 {
            self.blind_records -= 1;
            return BreadcrumbSnapshot::unreadable();
        }
        let mut snapshot = BreadcrumbSnapshot::new();
        for (profile, (identity, _)) in &self.crumbs {
            snapshot.insert(profile.clone(), *identity);
        }
        for profile in &self.unreadable {
            snapshot.mark_unreadable(profile.clone());
        }
        snapshot
    }

    fn read(&mut self, profile: &ProfileName) -> Result<Option<TtyBreadcrumb>, Reason> {
        self.reads += 1;
        match self.crumbs.get(profile) {
            Some((_, Ok(crumb))) => Ok(Some(crumb.clone())),
            Some((_, Err(reason))) => Err(*reason),
            None => Ok(None),
        }
    }

    fn register(&mut self, _cwd: &Path, argv: &[String]) -> Result<(), Reason> {
        self.calls.push(Call::Register(argv.to_vec()));
        self.outcome()
    }

    fn clear(&mut self) -> Result<(), Reason> {
        self.calls.push(Call::Clear);
        self.outcome()
    }

    fn save(&mut self) -> Result<(), Reason> {
        self.calls.push(Call::Save);
        self.outcome()
    }

    fn pause(&mut self, wait: Duration) {
        self.pauses.push(wait);
    }
}

pub(super) fn settings(helper_rooted: bool) -> Settings {
    Settings {
        helper: HELPER.to_owned(),
        pane_id: "3".to_owned(),
        helper_rooted,
        grace: GRACE,
        tick: TICK,
        retry: RetryPolicy::default(),
    }
}

pub(super) fn spec(session: &str, cwd: &str, profile: &str) -> ResumeSpec {
    ResumeSpec::parse(Some(session), Some(cwd), Some(profile)).expect("valid spec")
}

pub(super) fn resume(session: &str, cwd: &str, profile: &str) -> Call {
    Call::Register(resume_argv(HELPER, &spec(session, cwd, profile)))
}

fn shell_only(cwd: &str) -> Call {
    Call::Register(shell_only_argv(HELPER, Path::new(cwd)).expect("utf-8"))
}

/// A machine with its own clock: every `tick` moves the time on by `TICK`.
pub(super) struct Run {
    pub(super) machine: Machine<FakeHost>,
    now: Instant,
}

impl Run {
    pub(super) fn start(
        host: FakeHost,
        helper_rooted: bool,
        seed: Option<ResumeSpec>,
    ) -> Self {
        Self::with(host, settings(helper_rooted), seed)
    }

    pub(super) fn with(
        host: FakeHost,
        settings: Settings,
        seed: Option<ResumeSpec>,
    ) -> Self {
        let machine = Machine::start(host, settings, seed).expect("the shell is alive");
        Self {
            machine,
            now: Instant::now(),
        }
    }

    pub(super) fn host(&mut self) -> &mut FakeHost {
        self.machine.host_mut()
    }

    pub(super) fn tick(&mut self) -> Step {
        let step = self.machine.tick(self.now);
        self.now += TICK;
        step
    }

    pub(super) fn ticks(&mut self, count: usize) {
        for _ in 0..count {
            assert!(
                matches!(self.tick(), Step::Sleep(_)),
                "the watcher keeps running"
            );
        }
    }

    pub(super) fn calls(&mut self) -> Vec<Call> {
        self.host().calls.clone()
    }
}

#[test]
fn an_unseeded_plain_pane_saves_once_and_idles_cheaply() {
    let mut run = Run::start(FakeHost::at_prompt(), false, None);
    assert_eq!(run.calls(), [Call::Save]);
    run.ticks(30);
    assert_eq!(run.calls(), [Call::Save]);
    let host = run.host();
    assert_eq!(
        host.membership_reads, 0,
        "membership is not part of the idle tick"
    );
    assert_eq!(
        host.cwd_reads, 0,
        "a plain pane never reads the shell's directory"
    );
    assert_eq!(
        host.reads, 0,
        "no breadcrumb is opened while the shell is idle"
    );
}

#[test]
fn a_breadcrumb_written_during_a_job_is_registered_and_followed() {
    let mut run = Run::start(FakeHost::at_prompt(), false, None);
    run.ticks(2);
    run.host().foreground(200);
    run.ticks(2);
    assert_eq!(run.calls(), [Call::Save], "a job alone registers nothing");

    run.host().write("default", "ses_a", Some("/srv/a"));
    run.ticks(1);
    let mut expected = vec![Call::Save, resume("ses_a", "/srv/a", "default"), Call::Save];
    assert_eq!(run.calls(), expected);
    run.ticks(5);
    assert_eq!(
        run.calls(),
        expected,
        "an unchanged breadcrumb is registered once"
    );
    assert_eq!(run.host().reads, 1, "and read once");

    run.host().write("default", "ses_b", Some("/srv/a"));
    run.ticks(1);
    expected.extend([resume("ses_b", "/srv/a", "default"), Call::Save]);
    assert_eq!(run.calls(), expected);

    // Rewritten with the same content: nothing new to register.
    run.host().write("default", "ses_b", Some("/srv/a"));
    run.ticks(2);
    assert_eq!(run.calls(), expected);
}

#[test]
fn a_write_that_lands_before_the_job_is_first_seen_is_not_missed() {
    let mut run = Run::start(FakeHost::at_prompt(), false, None);
    run.ticks(1);
    // Between two ticks: the job starts and Hermes writes at once.
    run.host().foreground(200);
    run.host().write("work", "ses_fast", Some("/srv/w"));
    run.ticks(1);
    assert_eq!(
        run.calls(),
        [Call::Save, resume("ses_fast", "/srv/w", "work"), Call::Save]
    );
}

#[test]
fn a_stale_breadcrumb_is_never_registered_and_a_finished_job_leaves_no_trace() {
    let mut host = FakeHost::at_prompt();
    host.write("default", "ses_stale", Some("/srv/old"));
    let mut run = Run::start(host, false, None);
    run.host().foreground(200);
    run.ticks(3);
    run.host().job_ends(200);
    run.ticks(6);
    assert_eq!(run.calls(), [Call::Save]);

    // A job shorter than a tick wrote a breadcrumb and is gone: the next idle
    // record makes it old news.
    run.host().write("default", "ses_missed", Some("/srv/old"));
    run.ticks(1);
    run.host().foreground(300);
    run.ticks(3);
    assert_eq!(run.calls(), [Call::Save]);
}

#[test]
fn a_deliberate_quit_clears_after_the_grace_period_and_not_before() {
    let mut run = Run::start(FakeHost::at_prompt(), false, None);
    run.host().foreground(200);
    run.host().write("default", "ses_a", Some("/srv/a"));
    run.ticks(1);
    let mut expected = vec![Call::Save, resume("ses_a", "/srv/a", "default"), Call::Save];

    run.host().job_ends(200);
    run.ticks(1); // the end is seen; the grace period starts
    assert_eq!(run.host().membership_reads, 1, "read once, at that moment");
    run.ticks(2); // 1 s and 2 s into the grace period
    assert_eq!(
        run.calls(),
        expected,
        "nothing is cleared inside the grace period"
    );
    run.ticks(1); // 3 s: the quit was deliberate
    expected.extend([Call::Clear, Call::Save]);
    assert_eq!(run.calls(), expected);
    run.ticks(5);
    assert_eq!(run.calls(), expected, "cleared once");
    assert_eq!(run.host().membership_reads, 1);
}

#[test]
fn the_wake_up_is_shortened_to_the_end_of_the_grace_period() {
    let mut host = FakeHost::at_prompt();
    host.foreground(200);
    let mut machine = Machine::start(
        host,
        Settings {
            grace: Duration::from_millis(500),
            ..settings(false)
        },
        None,
    )
    .expect("alive");
    let start = Instant::now();
    assert!(matches!(machine.tick(start), Step::Sleep(wait) if wait == TICK));
    machine.host_mut().job_ends(200);
    let Step::Sleep(wait) = machine.tick(start + TICK) else {
        panic!("still running");
    };
    assert_eq!(wait, Duration::from_millis(500));
}

#[test]
fn a_shell_that_ends_inside_the_grace_period_clears_nothing() {
    let mut run = Run::start(FakeHost::at_prompt(), false, None);
    run.host().foreground(200);
    run.host().write("default", "ses_a", Some("/srv/a"));
    run.ticks(1);
    run.host().job_ends(200);
    run.ticks(2);
    run.host().shell = None; // shutdown: the shell is gone
    assert!(matches!(run.tick(), Step::Exit));
    assert_eq!(
        run.calls(),
        [Call::Save, resume("ses_a", "/srv/a", "default"), Call::Save]
    );
}

#[test]
fn a_dead_zellij_server_clears_nothing() {
    let mut run = Run::start(FakeHost::at_prompt(), false, None);
    run.host().foreground(200);
    run.host().write("default", "ses_a", Some("/srv/a"));
    run.ticks(1);
    run.host().job_ends(200);
    // The server died: the shell was handed to another parent.
    if let Some(shell) = run.host().shell.as_mut() {
        shell.parent = 1;
    }
    run.ticks(8);
    assert_eq!(
        run.calls(),
        [Call::Save, resume("ses_a", "/srv/a", "default"), Call::Save]
    );
}

#[test]
fn a_new_foreground_job_cancels_the_grace_period_but_not_the_quit() {
    let mut run = Run::start(FakeHost::at_prompt(), false, None);
    run.host().foreground(200);
    run.host().write("default", "ses_a", Some("/srv/a"));
    run.ticks(1);
    let mut expected = vec![Call::Save, resume("ses_a", "/srv/a", "default"), Call::Save];
    run.host().job_ends(200);
    run.ticks(2);

    run.host().foreground(300); // another command, inside the grace period
    run.ticks(10);
    assert_eq!(
        run.calls(),
        expected,
        "the wait is cancelled while the job runs"
    );

    run.host().job_ends(300);
    run.ticks(4);
    expected.extend([Call::Clear, Call::Save]);
    assert_eq!(
        run.calls(),
        expected,
        "Hermes was quit, so the tab returns as a shell"
    );
}

#[test]
fn a_suspended_job_changes_nothing_until_its_group_is_empty() {
    let mut run = Run::start(FakeHost::at_prompt(), false, None);
    run.host().foreground(200);
    run.host().write("default", "ses_a", Some("/srv/a"));
    run.ticks(1);
    let mut expected = vec![Call::Save, resume("ses_a", "/srv/a", "default"), Call::Save];

    run.host().foreground(SHELL); // Ctrl-Z: the terminal is back, the group lives
    run.ticks(10);
    assert_eq!(run.calls(), expected);
    assert_eq!(
        run.host().membership_reads,
        1,
        "read at the return, not at every tick"
    );

    // Another command while Hermes is suspended.
    run.host().foreground(300);
    run.ticks(2);
    run.host().job_ends(300);
    run.ticks(6);
    assert_eq!(run.calls(), expected, "Hermes is still suspended");

    run.host().foreground(200); // fg
    run.ticks(2);
    run.host().job_ends(200);
    run.ticks(4);
    expected.extend([Call::Clear, Call::Save]);
    assert_eq!(run.calls(), expected);
}

#[test]
fn the_watcher_ends_when_the_shell_ends_or_its_pid_is_reused() {
    let mut run = Run::start(FakeHost::at_prompt(), false, None);
    run.ticks(3);
    // The host reports `None` for a gone shell and for a pid whose start time
    // changed (see the probe tests).
    run.host().shell = None;
    assert!(matches!(run.tick(), Step::Exit));

    let mut gone = FakeHost::at_prompt();
    gone.shell = None;
    assert!(Machine::start(gone, settings(false), None).is_none());
}

#[test]
fn a_seed_is_registered_before_the_first_save() {
    let seed = spec("ses_seed", "/srv/seed", "work");
    let mut run = Run::start(FakeHost::at_prompt(), true, Some(seed));
    assert_eq!(
        run.calls(),
        [resume("ses_seed", "/srv/seed", "work"), Call::Save]
    );
    run.ticks(10);
    assert_eq!(
        run.calls().len(),
        2,
        "a seeded pane does not follow the directory"
    );
    assert_eq!(run.host().cwd_reads, 0);
}

#[test]
fn in_a_restored_pane_a_quit_registers_the_shell_only_form() {
    let seed = spec("ses_seed", "/srv/seed", "work");
    let mut run = Run::start(FakeHost::at_prompt(), true, Some(seed));
    let mut expected = vec![resume("ses_seed", "/srv/seed", "work"), Call::Save];

    // The resume job: Hermes writes the same id again (K12).
    run.host().foreground(200);
    run.ticks(1);
    run.host().write("work", "ses_seed", Some("/srv/seed"));
    run.ticks(2);
    assert_eq!(
        run.calls(),
        expected,
        "the same value is not registered twice"
    );

    run.host().job_ends(200);
    run.ticks(4);
    expected.extend([shell_only("/srv/shell dir"), Call::Save]);
    assert_eq!(
        run.calls(),
        expected,
        "never a clear: a cleared command pane returns held"
    );

    // From now on the pane follows the shell's directory.
    run.host().cwd = Some(PathBuf::from("/srv/elsewhere"));
    run.ticks(1);
    expected.extend([shell_only("/srv/elsewhere"), Call::Save]);
    assert_eq!(run.calls(), expected);
}

#[test]
fn in_a_restored_pane_a_quit_stays_pending_when_another_job_cancels_the_wait() {
    let seed = spec("ses_seed", "/srv/seed", "work");
    let mut run = Run::start(FakeHost::at_prompt(), true, Some(seed));
    let mut expected = vec![resume("ses_seed", "/srv/seed", "work"), Call::Save];
    run.host().foreground(200);
    run.host().write("work", "ses_seed", Some("/srv/seed"));
    run.ticks(1);
    run.host().job_ends(200); // Hermes is quit on purpose
    run.ticks(2);
    run.host().foreground(300); // a command without a breadcrumb, inside the grace period
    run.ticks(6);
    assert_eq!(run.calls(), expected);
    run.host().job_ends(300);
    run.ticks(4);
    expected.extend([shell_only("/srv/shell dir"), Call::Save]);
    assert_eq!(run.calls(), expected, "the quit of Hermes still counts");
}

#[test]
fn in_a_restored_pane_a_job_without_a_breadcrumb_keeps_the_seed() {
    let seed = spec("ses_seed", "/srv/seed", "work");
    let mut run = Run::start(FakeHost::at_prompt(), true, Some(seed));
    run.host().foreground(200); // run-resume prints the notice and ends
    run.ticks(2);
    run.host().job_ends(200);
    run.ticks(8);
    assert_eq!(
        run.calls(),
        [resume("ses_seed", "/srv/seed", "work"), Call::Save],
        "the tab keeps its link to the session"
    );
}

#[test]
fn an_unseeded_restored_pane_registers_the_shell_only_form_and_follows_the_directory() {
    let mut run = Run::start(FakeHost::at_prompt(), true, None);
    let mut expected = vec![shell_only("/srv/shell dir"), Call::Save];
    assert_eq!(run.calls(), expected);
    run.ticks(3);
    assert_eq!(run.calls(), expected);

    run.host().cwd = Some(PathBuf::from("/srv/next"));
    run.ticks(1);
    expected.extend([shell_only("/srv/next"), Call::Save]);
    assert_eq!(run.calls(), expected);

    // A directory that cannot be passed on is skipped.
    run.host().cwd = Some(PathBuf::from("relative (deleted)"));
    run.ticks(2);
    assert_eq!(run.calls(), expected);

    // Hermes started by hand in this pane is registered like anywhere else.
    run.host().foreground(200);
    run.host().write("default", "ses_new", None);
    run.host().cwd = Some(PathBuf::from("/srv/next"));
    run.ticks(1);
    expected.extend([resume("ses_new", "/srv/next", "default"), Call::Save]);
    assert_eq!(
        run.calls(),
        expected,
        "a breadcrumb without a directory uses the shell's"
    );
}

#[test]
fn when_two_profiles_change_the_newest_is_registered() {
    let mut run = Run::start(FakeHost::at_prompt(), false, None);
    run.host().foreground(200);
    run.host().write("default", "ses_older", Some("/srv/a"));
    run.host().write("work", "ses_newer", Some("/srv/b"));
    run.ticks(1);
    assert_eq!(
        run.calls(),
        [
            Call::Save,
            resume("ses_newer", "/srv/b", "work"),
            Call::Save
        ]
    );
}

#[test]
fn a_refused_breadcrumb_registers_nothing_and_is_read_once() {
    let mut run = Run::start(FakeHost::at_prompt(), false, None);
    run.host().foreground(200);
    run.host().write_refused(Reason::InvalidSession);
    run.ticks(5);
    assert_eq!(run.calls(), [Call::Save]);
    assert_eq!(run.host().reads, 1);

    // A later valid write is taken.
    run.host().write("default", "ses_ok", Some("/srv/a"));
    run.ticks(1);
    assert_eq!(run.calls().len(), 3);
}

#[test]
fn a_failing_registration_is_retried_a_bounded_number_of_times() {
    let mut run = Run::start(FakeHost::at_prompt(), false, None);
    run.host().foreground(200);
    run.host().fail(100);
    run.host().write("default", "ses_a", Some("/srv/a"));
    run.ticks(10);
    let attempt = resume("ses_a", "/srv/a", "default");
    assert_eq!(
        run.calls(),
        [
            Call::Save,
            attempt.clone(),
            attempt.clone(),
            attempt.clone()
        ],
        "three attempts of the same value, then it is given up and not saved"
    );
    assert_eq!(run.host().pauses.len(), 2, "a pause between attempts");

    // One failure, then success: the second attempt is enough.
    let mut run = Run::start(FakeHost::at_prompt(), false, None);
    run.host().foreground(200);
    run.host().fail(1);
    run.host().write("default", "ses_a", Some("/srv/a"));
    run.ticks(1);
    assert_eq!(
        run.calls(),
        [Call::Save, attempt.clone(), attempt, Call::Save]
    );
}

#[test]
fn a_shell_without_a_terminal_reading_changes_nothing() {
    let mut run = Run::start(FakeHost::at_prompt(), false, None);
    run.host().foreground(200);
    run.host().write("default", "ses_a", Some("/srv/a"));
    run.ticks(1);
    run.host().members.remove(&200);
    run.host().foreground(-1); // the terminal is gone (hang-up in progress)
    run.ticks(8);
    assert_eq!(
        run.calls(),
        [Call::Save, resume("ses_a", "/srv/a", "default"), Call::Save]
    );
}
