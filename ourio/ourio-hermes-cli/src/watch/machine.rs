//! The watcher's state machine (plan `OUR-041`, section 1.5 A).
//!
//! One watcher follows one pane. It is the only writer of that pane's
//! resurrection command. Everything it needs from the outside comes through
//! [`Host`], so the rules below can be tested without a process or a clock.
//!
//! - **Idle**: the terminal is with the shell and no job is open. Every tick
//!   takes an idle record of the breadcrumb identities.
//! - **Job**: a foreground group other than the shell's was seen. A
//!   breadcrumb whose identity differs from the last idle record is read and
//!   registered. The job ends when the terminal is back with the shell *and*
//!   none of the groups seen has a member left (a suspended job keeps its
//!   members). Membership is read once, at the moment the terminal returns.
//! - **Grace**: the job ended. A new foreground start cancels the wait. When
//!   the grace period passes with the shell and the Zellij server alive, the
//!   quit was deliberate.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use ourio_hermes::{
    BreadcrumbBaseline, BreadcrumbIdentity, BreadcrumbSnapshot, ProfileName,
    TtyBreadcrumb,
};

use crate::logging::Reason;
use crate::spec::{ResumeSpec, directory, resume_argv, shell_only_argv};

/// Attempts for one registration, clear or save.
const ATTEMPTS: usize = 3;
/// Pause between two attempts.
const RETRY_PAUSE: Duration = Duration::from_millis(200);
/// Shortest sleep, so a passed deadline cannot turn into a busy loop.
const MIN_SLEEP: Duration = Duration::from_millis(10);

/// What the watcher sees of its shell at one tick.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ShellView {
    /// The shell's own process group.
    pub(crate) group: i32,
    /// The group that owns the terminal, `<= 0` when unknown.
    pub(crate) foreground: i32,
    /// The shell's parent: the Zellij server while it lives.
    pub(crate) parent: i32,
}

/// The outside world of a watcher.
pub(crate) trait Host {
    /// The shell's current state; `None` when it has ended or its pid now
    /// names another process.
    fn shell(&mut self) -> Option<ShellView>;
    /// Whether process group `group` still has a live member.
    fn group_has_members(&mut self, group: i32) -> bool;
    /// The shell's working directory.
    fn shell_cwd(&mut self) -> Option<PathBuf>;
    /// The breadcrumb identities of this terminal in every profile; `None`
    /// when they cannot be read at this tick.
    fn snapshot(&mut self) -> Option<BreadcrumbSnapshot>;
    /// Reads and validates the breadcrumb of `profile`.
    fn read(&mut self, profile: &ProfileName) -> Result<Option<TtyBreadcrumb>, Reason>;
    /// Registers `argv` as the pane's resurrection command.
    fn register(&mut self, cwd: &Path, argv: &[String]) -> Result<(), Reason>;
    /// Clears the pane's resurrection command.
    fn clear(&mut self) -> Result<(), Reason>;
    /// Saves the session layout now.
    fn save(&mut self) -> Result<(), Reason>;
    /// Waits between two attempts.
    fn pause(&mut self, wait: Duration);
}

/// Fixed values of one watcher.
#[derive(Debug, Clone)]
pub(crate) struct Settings {
    /// The helper's own executable path, first element of what is registered.
    pub(crate) helper: String,
    /// Pane id, used as a log field only.
    pub(crate) pane_id: String,
    /// The pane's root process was `ourio-hermes resume`.
    pub(crate) helper_rooted: bool,
    /// Wait before a quit counts as deliberate.
    pub(crate) grace: Duration,
    /// Time between two looks at the shell.
    pub(crate) tick: Duration,
}

/// What the caller does after a tick.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Step {
    /// Sleep this long, then tick again.
    Sleep(Duration),
    /// The shell has ended: exit with status 0.
    Exit,
}

/// The command this watcher last registered for its pane.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Registered {
    /// Nothing (or cleared).
    Nothing,
    /// `resume --session ... --cwd ... --profile ...`.
    Resume(ResumeSpec),
    /// `resume --shell-only --cwd ...`.
    ShellOnly(PathBuf),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum State {
    Idle,
    Job {
        /// Foreground groups seen since the job began that may still live.
        groups: Vec<i32>,
        /// The terminal is with the shell and membership was already read.
        at_shell: bool,
        /// A breadcrumb was accepted in this job, or a quit is still pending.
        accepted: bool,
    },
    Grace {
        until: Instant,
        accepted: bool,
    },
}

/// Where the terminal is.
enum Terminal {
    WithShell,
    WithJob(i32),
    Unknown,
}

/// One pane's watcher.
pub(crate) struct Machine<H: Host> {
    host: H,
    settings: Settings,
    baseline: BreadcrumbBaseline,
    registered: Registered,
    state: State,
    /// Parent of the shell when the watcher started.
    server: i32,
    /// The breadcrumb file that was last read, so a file is read once.
    last_read: Option<(ProfileName, BreadcrumbIdentity)>,
}

impl<H: Host> Machine<H> {
    /// Starts watching. Takes the start record before anything else, then
    /// registers the seed (or, unseeded in a helper-rooted pane, the
    /// shell-only form), then saves the session once. `None` when the shell
    /// has already ended.
    pub(crate) fn start(
        mut host: H,
        settings: Settings,
        seed: Option<ResumeSpec>,
    ) -> Option<Self> {
        let start_record = host.snapshot().unwrap_or_default();
        let shell = host.shell()?;
        let mut machine = Self {
            host,
            settings,
            baseline: BreadcrumbBaseline::start(start_record),
            registered: Registered::Nothing,
            state: State::Idle,
            server: shell.parent,
            last_read: None,
        };
        let registered = match seed {
            Some(spec) => machine.register_resume(spec),
            None if machine.settings.helper_rooted => machine.register_shell_only(),
            None => false,
        };
        if !registered {
            machine.save();
        }
        Some(machine)
    }

    /// The host, for tests that script it.
    #[cfg(test)]
    pub(crate) fn host_mut(&mut self) -> &mut H {
        &mut self.host
    }

    /// Looks at the shell once and acts on what changed.
    pub(crate) fn tick(&mut self, now: Instant) -> Step {
        let Some(shell) = self.host.shell() else {
            return Step::Exit;
        };
        let terminal = if shell.foreground <= 0 {
            Terminal::Unknown
        } else if shell.foreground == shell.group {
            Terminal::WithShell
        } else {
            Terminal::WithJob(shell.foreground)
        };
        if matches!(terminal, Terminal::Unknown) {
            // No terminal reading (a hang-up is in progress): conclude nothing.
            return Step::Sleep(self.settings.tick);
        }
        let snapshot = self.host.snapshot();

        match (std::mem::replace(&mut self.state, State::Idle), terminal) {
            (State::Idle, Terminal::WithShell) => {
                self.record_idle(snapshot);
                self.follow_directory();
            }
            (State::Idle, Terminal::WithJob(group)) => {
                self.begin_job(group, false, snapshot);
            }
            (
                State::Job {
                    mut groups,
                    at_shell,
                    mut accepted,
                },
                terminal,
            ) => {
                accepted |= self.follow_breadcrumb(snapshot);
                self.state = match terminal {
                    Terminal::WithJob(group) => {
                        if !groups.contains(&group) {
                            groups.push(group);
                        }
                        State::Job {
                            groups,
                            at_shell: false,
                            accepted,
                        }
                    }
                    _ if at_shell => State::Job {
                        groups,
                        at_shell,
                        accepted,
                    },
                    _ => {
                        // The moment the terminal returns to the shell.
                        groups.retain(|group| self.host.group_has_members(*group));
                        if groups.is_empty() {
                            tracing::trace!(
                                pane_id = %self.settings.pane_id,
                                "foreground_changed"
                            );
                            State::Grace {
                                until: now + self.settings.grace,
                                accepted,
                            }
                        } else {
                            State::Job {
                                groups,
                                at_shell: true,
                                accepted,
                            }
                        }
                    }
                };
            }
            (State::Grace { accepted, .. }, Terminal::WithJob(group)) => {
                // A new foreground start cancels the wait; the quit stays pending.
                self.begin_job(group, accepted, snapshot);
            }
            (State::Grace { until, accepted }, _) => {
                self.record_idle(snapshot);
                if now >= until {
                    self.deliberate_quit(accepted, shell);
                } else {
                    self.state = State::Grace { until, accepted };
                }
            }
            (State::Idle, Terminal::Unknown) => {}
        }

        let wait = match self.state {
            State::Grace { until, .. } => until
                .saturating_duration_since(now)
                .clamp(MIN_SLEEP, self.settings.tick.max(MIN_SLEEP)),
            _ => self.settings.tick,
        };
        Step::Sleep(wait)
    }

    fn begin_job(
        &mut self,
        group: i32,
        pending_quit: bool,
        snapshot: Option<BreadcrumbSnapshot>,
    ) {
        tracing::trace!(pane_id = %self.settings.pane_id, "foreground_changed");
        let accepted = self.follow_breadcrumb(snapshot) || pending_quit;
        self.state = State::Job {
            groups: vec![group],
            at_shell: false,
            accepted,
        };
    }

    fn record_idle(&mut self, snapshot: Option<BreadcrumbSnapshot>) {
        if let Some(snapshot) = snapshot {
            self.baseline.record_idle(snapshot);
        }
    }

    /// Registers the breadcrumb that changed since the last idle record.
    /// Returns `true` when a breadcrumb was accepted.
    fn follow_breadcrumb(&mut self, snapshot: Option<BreadcrumbSnapshot>) -> bool {
        let Some((profile, identity)) =
            snapshot.and_then(|now| self.baseline.changed(&now))
        else {
            return false;
        };
        let seen = (profile, identity);
        if self.last_read.as_ref() == Some(&seen) {
            return false;
        }
        let read = self.host.read(&seen.0);
        self.last_read = Some(seen);
        let crumb = match read {
            Ok(Some(crumb)) => crumb,
            Ok(None) => return false,
            Err(reason) => {
                tracing::debug!(reason = reason.as_str(), "breadcrumb_rejected");
                return false;
            }
        };
        // The file may have been replaced between the two looks: remember
        // the one that was read.
        self.last_read = Some((crumb.profile.clone(), crumb.identity));
        let Some(cwd) = crumb.cwd.or_else(|| self.shell_directory()) else {
            tracing::debug!(reason = Reason::NoDirectory.as_str(), "breadcrumb_rejected");
            return false;
        };
        let spec = ResumeSpec {
            session: crumb.session_id,
            cwd,
            profile: crumb.profile,
        };
        if self.registered == Registered::Resume(spec.clone()) {
            return true;
        }
        self.register_resume(spec)
    }

    /// In a helper-rooted pane that holds the shell-only form, renews it
    /// when the shell's directory changed.
    fn follow_directory(&mut self) {
        let Registered::ShellOnly(old) = self.registered.clone() else {
            return;
        };
        if let Some(cwd) = self.shell_directory()
            && cwd != old
        {
            self.register_shell_only_in(cwd);
        }
    }

    /// The grace period passed. If the shell is alive (the caller just saw
    /// it) and its parent is still the server it started under, the quit was
    /// deliberate.
    fn deliberate_quit(&mut self, accepted: bool, shell: ShellView) {
        if shell.parent != self.server {
            return;
        }
        if self.settings.helper_rooted {
            // A cleared command pane would come back held, so the shell-only
            // form is registered instead, and only if this job put a session
            // there: a job that ended after the notice keeps the seed.
            if accepted {
                self.register_shell_only();
            }
        } else if self.registered != Registered::Nothing {
            match self.retry(|host| host.clear()) {
                Ok(()) => {
                    tracing::info!(
                        pane_id = %self.settings.pane_id,
                        mode = "clear",
                        "resurrection_cleared"
                    );
                    self.registered = Registered::Nothing;
                    self.save();
                }
                Err(reason) => self.registration_failed(reason),
            }
        }
    }

    fn shell_directory(&mut self) -> Option<PathBuf> {
        let cwd = self.host.shell_cwd()?;
        directory(cwd.to_str()?)
    }

    fn register_resume(&mut self, spec: ResumeSpec) -> bool {
        let argv = resume_argv(&self.settings.helper, &spec);
        let cwd = spec.cwd.clone();
        self.register(&cwd, &argv, "resume", Registered::Resume(spec))
    }

    fn register_shell_only(&mut self) -> bool {
        match self.shell_directory() {
            Some(cwd) => self.register_shell_only_in(cwd),
            None => {
                self.registration_failed(Reason::NoDirectory);
                false
            }
        }
    }

    fn register_shell_only_in(&mut self, cwd: PathBuf) -> bool {
        let Some(argv) = shell_only_argv(&self.settings.helper, &cwd) else {
            return false;
        };
        self.register(
            &cwd.clone(),
            &argv,
            "shell_only",
            Registered::ShellOnly(cwd),
        )
    }

    /// Registers, then saves. Returns `true` when the registration reached
    /// Zellij.
    fn register(
        &mut self,
        cwd: &Path,
        argv: &[String],
        mode: &'static str,
        value: Registered,
    ) -> bool {
        match self.retry(|host| host.register(cwd, argv)) {
            Ok(()) => {
                tracing::info!(
                    pane_id = %self.settings.pane_id,
                    mode,
                    "resurrection_registered"
                );
                self.registered = value;
                self.save();
                true
            }
            Err(reason) => {
                self.registration_failed(reason);
                false
            }
        }
    }

    fn save(&mut self) {
        if let Err(reason) = self.retry(|host| host.save()) {
            self.registration_failed(reason);
        }
    }

    fn registration_failed(&self, reason: Reason) {
        tracing::warn!(
            pane_id = %self.settings.pane_id,
            reason = reason.as_str(),
            "registration_failed"
        );
    }

    /// Bounded retries of the same call: every call here sets a value and is
    /// safe to repeat.
    fn retry(
        &mut self,
        mut call: impl FnMut(&mut H) -> Result<(), Reason>,
    ) -> Result<(), Reason> {
        let mut last = Reason::ZellijFailed;
        for attempt in 0..ATTEMPTS {
            if attempt > 0 {
                self.host.pause(RETRY_PAUSE);
            }
            match call(&mut self.host) {
                Ok(()) => return Ok(()),
                // Without the program a repeat cannot help.
                Err(Reason::ZellijNotFound) => return Err(Reason::ZellijNotFound),
                Err(reason) => last = reason,
            }
        }
        Err(last)
    }
}
