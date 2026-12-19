//! `ourio-hermes watch`: one watcher per pane (plan `OUR-041`, section
//! 1.5 A).
//!
//! The watcher is started detached by the hook of the pane's first
//! interactive shell. It installs no signal handler: SIGTERM and SIGHUP end
//! it at once and it clears nothing. It writes nothing to its standard
//! streams; what it has to say goes to the log sink, if one is configured.

pub(crate) mod machine;

mod host;

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::thread;
use std::time::{Duration, Instant};

use ourio_hermes::TtyBreadcrumbResolver;

use crate::cli::WatchArgs;
use crate::env::{Env, PANE_ROOT, PaneTarget, WATCH, clear_grace, recovery_disabled};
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
    let home = hermes_home(env).ok_or(Reason::NoHermesHome)?;
    let resolver =
        TtyBreadcrumbResolver::new(home, &tty).map_err(|err| Reason::of(&err))?;

    let seed = seed(args, &target.pane);
    let settings = Settings {
        helper,
        helper_rooted: env.get(PANE_ROOT) == Some(marker.as_str()),
        grace: clear_grace(env),
        tick: TICK,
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

/// The configured Hermes home: `HERMES_HOME` when set, else `<HOME>/.hermes`.
/// A home that is a profile directory is mapped to its root by the resolver.
fn hermes_home(env: &Env) -> Option<PathBuf> {
    match env
        .get("HERMES_HOME")
        .filter(|value| !value.trim().is_empty())
    {
        Some(home) => Some(PathBuf::from(home)),
        None => env
            .get("HOME")
            .filter(|value| !value.is_empty())
            .map(|home| Path::new(home).join(".hermes")),
    }
}
