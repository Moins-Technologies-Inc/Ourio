//! `ourio-hermes resume`: what Zellij starts in a restored pane (plan
//! `OUR-041`, section 1.5 B).
//!
//! It validates its arguments, changes to the directory (home if it is
//! gone), exports the values for the shell hook and replaces itself with the
//! user's shell. Whatever is wrong, the pane gets a shell: this command never
//! ends with a usage error and never closes the pane.

use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use crate::cli::ResumeArgs;
use crate::env::{
    Env, HOOK_DIR, PANE_ROOT, PaneTarget, RESUME_CWD, RESUME_PID, RESUME_PROFILE,
    RESUME_SESSION, RESUME_VARS, ZELLIJ_PANE_ID, recovery_disabled,
};
use crate::logging::Reason;
use crate::notice::print_notice;
use crate::spec::{ResumeSpec, directory};

/// The function the fish hook defines for a restored pane.
const FISH_RESUME_FUNCTION: &str = "__ourio_hermes_resume";
/// The fish hook file below `OURIO_HERMES_HOOK_DIR`.
const FISH_HOOK_FILE: &str = "fish/vendor_conf.d/ourio-hermes.fish";
/// The shell of last resort.
const FALLBACK_SHELL: &str = "/bin/sh";

/// What `resume` is going to do, decided before anything is changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Plan {
    /// Directory the shell starts in.
    pub(crate) dir: PathBuf,
    /// The shell program.
    pub(crate) program: PathBuf,
    /// Arguments of the shell (only fish with its resume function has any).
    pub(crate) args: Vec<String>,
    /// The session to hand to the shell hook; `None` starts a plain shell.
    pub(crate) export: Option<ResumeSpec>,
    /// Value of the pane-root marker; `None` outside Zellij.
    pub(crate) pane_root: Option<String>,
    /// Print the one-line notice before the shell starts.
    pub(crate) notice: bool,
    /// Why the session is not resumed, when it was meant to be.
    pub(crate) fallback: Option<Reason>,
}

enum ShellKind {
    Bash,
    Fish,
    Other,
}

/// Decides what to start. `args` is `None` when the command line could not
/// be parsed; `exists` answers whether a directory or file is there.
pub(crate) fn plan(
    args: Option<&ResumeArgs>,
    env: &Env,
    exists: &dyn Fn(&Path) -> bool,
) -> Plan {
    let home = env
        .get("HOME")
        .and_then(directory)
        .filter(|home| exists(home))
        .unwrap_or_else(|| PathBuf::from("/"));
    let (program, kind) = user_shell(env);
    let wanted = args
        .and_then(|args| args.cwd.as_deref())
        .and_then(directory);
    let dir_there = wanted.as_ref().is_some_and(|dir| exists(dir));
    let mut plan = Plan {
        dir: match wanted {
            Some(dir) if dir_there => dir,
            _ => home,
        },
        program,
        args: Vec::new(),
        export: None,
        pane_root: PaneTarget::from_env(env).ok().map(|target| target.marker()),
        notice: false,
        fallback: None,
    };
    let Some(args) = args else {
        return fall_back(plan, Reason::InvalidArguments);
    };
    if args.shell_only {
        plan.notice = args.notice;
        return plan;
    }
    let spec = match ResumeSpec::parse(
        args.session.as_deref(),
        args.cwd.as_deref(),
        args.profile.as_deref(),
    ) {
        Ok(spec) => spec,
        Err(reason) => return fall_back(plan, reason),
    };
    if !dir_there {
        return fall_back(plan, Reason::DirectoryGone);
    }
    if recovery_disabled(env) {
        // Switched off by the user: a shell, and nothing to report.
        return plan;
    }
    match kind {
        ShellKind::Bash => {}
        ShellKind::Fish => {
            let hook_there = env
                .get(HOOK_DIR)
                .and_then(directory)
                .is_some_and(|hooks| exists(&hooks.join(FISH_HOOK_FILE)));
            if !hook_there {
                return fall_back(plan, Reason::HookMissing);
            }
            plan.args = vec!["-C".to_owned(), FISH_RESUME_FUNCTION.to_owned()];
        }
        ShellKind::Other => return fall_back(plan, Reason::UnsupportedShell),
    }
    plan.export = Some(spec);
    plan
}

fn fall_back(mut plan: Plan, reason: Reason) -> Plan {
    plan.notice = true;
    plan.fallback = Some(reason);
    plan
}

/// The user's shell from `SHELL`: an absolute path, recognised by its file
/// name. Anything else is the fallback shell, which cannot resume.
fn user_shell(env: &Env) -> (PathBuf, ShellKind) {
    let Some(shell) = env.get("SHELL").and_then(directory) else {
        return (PathBuf::from(FALLBACK_SHELL), ShellKind::Other);
    };
    let kind = match shell.file_name().and_then(|name| name.to_str()) {
        Some("bash") => ShellKind::Bash,
        Some("fish") => ShellKind::Fish,
        _ => ShellKind::Other,
    };
    (shell, kind)
}

/// Carries the plan out. Returns only when no shell at all could be started.
pub(crate) fn run(args: Option<&ResumeArgs>, env: &Env) -> ExitCode {
    let mut plan = plan(args, env, &|path| path.exists());
    if std::env::set_current_dir(&plan.dir).is_err() {
        // The directory went away after the check: home, then the root.
        plan.dir = match env.get("HOME").and_then(directory) {
            Some(home) if std::env::set_current_dir(&home).is_ok() => home,
            _ => {
                let _ = std::env::set_current_dir("/");
                PathBuf::from("/")
            }
        };
        if plan.export.take().is_some() {
            plan.args.clear();
            plan.notice = true;
            plan.fallback = Some(Reason::DirectoryGone);
        }
    }
    let pane_id = env.get(ZELLIJ_PANE_ID).filter(|_| plan.pane_root.is_some());
    if let Some(reason) = plan.fallback {
        fallback_logged(pane_id, reason);
    }
    if plan.notice {
        print_notice(&plan.dir);
    }

    let mut shell = Command::new(&plan.program);
    shell.args(&plan.args);
    prepare_environment(&mut shell, &plan);
    if let Some(spec) = &plan.export {
        shell
            .env(RESUME_SESSION, spec.session.as_str())
            .env(RESUME_CWD, &spec.cwd)
            .env(RESUME_PROFILE, spec.profile.as_str())
            // After the replacement below this is the shell's own pid.
            .env(RESUME_PID, std::process::id().to_string());
    }
    // `exec` returns only on failure.
    let _ = shell.exec();

    fallback_logged(pane_id, Reason::ShellStartFailed);
    if !plan.notice {
        print_notice(&plan.dir);
    }
    let mut last_resort = Command::new(FALLBACK_SHELL);
    prepare_environment(&mut last_resort, &plan);
    let _ = last_resort.exec();
    ExitCode::FAILURE
}

/// Erases the four resume variables and sets or erases the pane-root marker.
fn prepare_environment(shell: &mut Command, plan: &Plan) {
    for name in RESUME_VARS {
        shell.env_remove(name);
    }
    match &plan.pane_root {
        Some(marker) => shell.env(PANE_ROOT, marker),
        None => shell.env_remove(PANE_ROOT),
    };
}

fn fallback_logged(pane_id: Option<&str>, reason: Reason) {
    tracing::warn!(
        pane_id = pane_id.unwrap_or("unknown"),
        reason = reason.as_str(),
        "resume_fallback"
    );
}
