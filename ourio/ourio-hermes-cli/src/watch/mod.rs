//! `ourio-hermes watch`: one watcher per pane (plan `OUR-041`, section
//! 1.5 A).
//!
//! The watcher is started detached by the hook of the pane's first
//! interactive shell. It installs no signal handler: SIGTERM and SIGHUP end
//! it at once and it clears nothing. It writes nothing to its standard
//! streams; what it has to say goes to the log sink, if one is configured.
//!
//! **Contract for the hook (signals).** The hook must start the watcher with
//! SIGHUP and SIGTERM at their default disposition. A disposition of
//! "ignore" is inherited through `exec`, and this program cannot set it back
//! without `unsafe` code, which is forbidden here. A watcher started with
//! SIGHUP ignored (under `nohup`, or from a shell that ran `trap '' HUP`)
//! would outlive a hang-up until its shell is gone; it still ends then, and
//! still clears nothing, because the shell's end is what it waits for.

pub(crate) mod host;
pub(crate) mod jobs;
pub(crate) mod machine;

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::thread;
use std::time::{Duration, Instant};

use ourio_hermes::TtyBreadcrumbResolver;

use crate::cli::WatchArgs;
use crate::env::{
    Env, PANE_ROOT, PaneTarget, WATCH, clear_grace, recovery_disabled, retry_policy,
};
use crate::logging::{Reason, reason_of};
use crate::procfs::{ShellProbe, pts_device};
use crate::spec::{ResumeSpec, helper_path};
use crate::zellij::Zellij;

use host::ProcessHost;
use machine::{Machine, Settings, Step};

/// Time between two looks at the shell: one wake-up per second (plan T3
/// allows two).
const TICK: Duration = Duration::from_millis(1000);

/// Where the kernel shows processes.
const PROC: &str = "/proc";

/// Exit status of a watcher that refused to run.
const REFUSED: u8 = 1;

/// Runs the watcher until its shell ends.
pub(crate) fn run(args: &WatchArgs, env: &Env) -> ExitCode {
    if recovery_disabled(env) {
        return ExitCode::SUCCESS;
    }
    match prepare(args, env) {
        Ok(Some(mut machine)) => loop {
            match machine.tick(Instant::now()) {
                Step::Sleep(wait) => thread::sleep(wait),
                Step::Exit => return ExitCode::SUCCESS,
            }
        },
        // The shell had already ended.
        Ok(None) => ExitCode::SUCCESS,
        Err(error) => {
            tracing::error!(reason = reason_of(&error).as_str(), "watcher_failed");
            ExitCode::from(REFUSED)
        }
    }
}

fn prepare(args: &WatchArgs, env: &Env) -> anyhow::Result<Option<Machine<ProcessHost>>> {
    let target = PaneTarget::from_env(env)?;
    let marker = target.marker();
    // A marker that names another session or pane was inherited from
    // somewhere else: this is not the pane's own watcher.
    if env.get(WATCH).is_some_and(|value| value != marker) {
        return Err(Reason::MarkerMismatch.into());
    }
    let helper = helper_path().ok_or(Reason::NoHelperPath)?;
    let Some((probe, stat)) = ShellProbe::open(Path::new(PROC), args.shell_pid) else {
        return Ok(None);
    };
    let tty = pts_device(stat.tty_nr).ok_or(Reason::NoTerminal)?;
    let resolver = match hermes_home(env).ok_or(Reason::NoHermesHome)? {
        HermesHome::Configured(home) => TtyBreadcrumbResolver::new(home, &tty),
        HermesHome::Default(root) => TtyBreadcrumbResolver::for_root(root, &tty),
    }
    .map_err(|err| Reason::of(&err))?;

    let seed = seed(args, &target.pane);
    let settings = Settings {
        helper,
        helper_rooted: env.get(PANE_ROOT) == Some(marker.as_str()),
        grace: clear_grace(env),
        tick: TICK,
        retry: retry_policy(env),
        pane_id: target.pane.clone(),
    };
    let host = ProcessHost::new(
        probe,
        PathBuf::from(PROC),
        args.shell_pid,
        resolver,
        Zellij::new(&target.session),
        target.pane,
    );
    Ok(Machine::start(host, settings, seed))
}

/// The seed of a restored pane: all three values, each valid. Anything else
/// is logged and the pane is watched unseeded.
fn seed(args: &WatchArgs, pane_id: &str) -> Option<ResumeSpec> {
    let given = [&args.seed_session, &args.seed_cwd, &args.seed_profile];
    if given.iter().all(|value| value.is_none()) {
        return None;
    }
    let parsed = ResumeSpec::parse(
        args.seed_session.as_deref(),
        args.seed_cwd.as_deref(),
        args.seed_profile.as_deref(),
    );
    if parsed.is_err() {
        tracing::warn!(
            pane_id,
            reason = Reason::InvalidSeed.as_str(),
            "registration_failed"
        );
    }
    parsed.ok()
}

/// Where the Hermes home comes from; the two cases find their root
/// differently (see [`hermes_home`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum HermesHome {
    /// The value of `HERMES_HOME`.
    Configured(PathBuf),
    /// `<HOME>/.hermes`, because `HERMES_HOME` is not set.
    Default(PathBuf),
}

/// The Hermes home, found the way Hermes finds it.
///
/// `HERMES_HOME`, when it holds more than white space, is the configured
/// home (surrounding white space removed, as Hermes does). Its root is
/// decided by the resolver from the path alone, as Hermes decides it for
/// `-p <name>`: a home directly below a directory called `profiles` is a
/// profile of the root two levels up. Without `HERMES_HOME` the home is
/// `<HOME>/.hermes` and is the root whatever its path looks like.
///
/// Not done here, and so a limit: Hermes also expands `~` and `$NAME` in
/// `HERMES_HOME` and honours `HERMES_DATA_DIR_SUFFIX`; such a value is not
/// an absolute path here and is refused (`no_hermes_home`), or names another
/// directory. No file is read to decide any of this, and never a database.
pub(crate) fn hermes_home(env: &Env) -> Option<HermesHome> {
    match env
        .get("HERMES_HOME")
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        Some(home) => Some(HermesHome::Configured(PathBuf::from(home))),
        None => env
            .get("HOME")
            .filter(|value| !value.is_empty())
            .map(|home| HermesHome::Default(Path::new(home).join(".hermes"))),
    }
}
