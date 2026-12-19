//! `ourio-hermes run-resume`: the foreground job the shell hook starts in a
//! restored Hermes tab (plan `OUR-041`, section 1.5 B).
//!
//! It runs in the interactive shell's environment, finds `hermes`, asks
//! Hermes whether the session exists, and then replaces itself with
//! `hermes -p <profile> --resume <id> --in <dir>`. The check is the only form
//! that prints no conversation (its output target is the null device), and
//! whatever it prints is discarded.

use std::ffi::OsString;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::{CommandExt, parent_id};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::time::{Duration, Instant};

use crate::bounded::{RunError, run_bounded};
use crate::cli::RunResumeArgs;
use crate::env::{Env, PaneTarget, RESUME_PID, RESUME_VARS};
use crate::logging::{Reason, millis};
use crate::notice::print_notice;
use crate::spec::ResumeSpec;

/// Time limit of the session check.
const CHECK_LIMIT: Duration = Duration::from_secs(10);

/// `hermes -p <profile> sessions export /dev/null --session-id <id>`: exits
/// 0 for a session with messages and 1 otherwise, and writes the export to
/// the null device.
pub(crate) fn check_args(spec: &ResumeSpec) -> Vec<OsString> {
    [
        "-p",
        spec.profile.as_str(),
        "sessions",
        "export",
        "/dev/null",
        "--session-id",
        spec.session.as_str(),
    ]
    .iter()
    .map(OsString::from)
    .collect()
}

/// `hermes -p <profile> --resume <id> --in <dir>`.
pub(crate) fn resume_args(spec: &ResumeSpec) -> Vec<OsString> {
    let mut args: Vec<OsString> = [
        "-p",
        spec.profile.as_str(),
        "--resume",
        spec.session.as_str(),
        "--in",
    ]
    .iter()
    .map(OsString::from)
    .collect();
    args.push(spec.cwd.as_os_str().to_owned());
    args
}

/// Finds an executable regular file called `name` in the absolute
/// directories of a `PATH` value.
pub(crate) fn find_in_path(name: &str, path: Option<&str>) -> Option<PathBuf> {
    path?
        .split(':')
        .map(Path::new)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(name))
        .find(|candidate| {
            candidate.metadata().is_ok_and(|meta| {
                meta.is_file() && meta.permissions().mode() & 0o111 != 0
            })
        })
}

/// Runs the command. Ends with status 0 unless Hermes takes over.
pub(crate) fn run(args: Option<&RunResumeArgs>, env: &Env) -> ExitCode {
    let pane = PaneTarget::from_env(env).ok().map(|target| target.pane);
    let pane_id = pane.as_deref().unwrap_or("unknown");
    // The resume values are meant for one shell. If the variable that names
    // it is still around and names another process than the caller, this is
    // a nested shell acting on leftovers: do nothing.
    if let Some(target) = env.get(RESUME_PID)
        && target.parse::<u32>().ok() != Some(parent_id())
    {
        fallback_logged(pane_id, Reason::TargetPidMismatch);
        return ExitCode::SUCCESS;
    }
    let here = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"));
    let give_up = |reason: Reason| {
        fallback_logged(pane_id, reason);
        print_notice(&here);
        ExitCode::SUCCESS
    };

    let Some(args) = args else {
        return give_up(Reason::InvalidArguments);
    };
    let spec = match ResumeSpec::parse(
        args.session.as_deref(),
        args.cwd.as_deref(),
        args.profile.as_deref(),
    ) {
        Ok(spec) => spec,
        Err(reason) => return give_up(reason),
    };
    let Some(hermes) = find_in_path("hermes", env.get("PATH")) else {
        return give_up(Reason::HermesNotFound);
    };

    let mut check = Command::new(&hermes);
    check.args(check_args(&spec));
    without_resume_variables(&mut check);
    // The check runs once and is never repeated: it is not a call that sets
    // a value, and a second try would double the wait in the pane.
    let started = Instant::now();
    let checked = run_bounded(&mut check, CHECK_LIMIT, false);
    tracing::trace!(pane_id, check_ms = millis(started.elapsed()), "check_timed");
    match checked {
        Ok(done) if done.code == Some(0) => {}
        Ok(done) if done.code == Some(1) => return give_up(Reason::SessionNotFound),
        // Anything else is not an answer about the session: resume anyway
        // (decision OD-41-13).
        Ok(_) | Err(RunError::Spawn | RunError::NotFound) => {
            fallback_logged(pane_id, Reason::CheckFailed);
        }
        Err(RunError::TimedOut) => fallback_logged(pane_id, Reason::CheckTimedOut),
    }

    let mut resume = Command::new(&hermes);
    resume.args(resume_args(&spec));
    without_resume_variables(&mut resume);
    // `exec` returns only on failure.
    let _ = resume.exec();
    give_up(Reason::HermesStartFailed)
}

fn without_resume_variables(command: &mut Command) {
    for name in RESUME_VARS {
        command.env_remove(name);
    }
}

fn fallback_logged(pane_id: &str, reason: Reason) {
    tracing::warn!(pane_id, reason = reason.as_str(), "resume_fallback");
}
