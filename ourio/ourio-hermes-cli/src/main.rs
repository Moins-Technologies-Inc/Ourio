//! `ourio-hermes`: the session-restore helper of Ourio (`OUR-041`).
//!
//! Zellij keeps the state of a session; this helper keeps one fact in it
//! current: which Hermes Agent session a pane was running, so that the pane
//! comes back into that session after a shutdown.
//!
//! ```text
//! ourio-hermes watch --shell-pid <pid> [--seed-session <id> --seed-cwd <dir> --seed-profile <name>]
//! ourio-hermes resume --session <id> --cwd <dir> --profile <name>
//! ourio-hermes resume --shell-only --cwd <dir> [--notice]
//! ourio-hermes run-resume --session <id> --cwd <dir> --profile <name>
//! ourio-hermes start-held --session <name>
//! ```
//!
//! Every other program is started by an argument list, never through a shell
//! command string. The helper reads the Hermes home and never writes to it.
//! See `docs/ourio/SESSION-RESTORE-HELPER.md`.

mod bounded;
mod cli;
mod env;
mod logging;
mod notice;
mod procfs;
mod resume;
mod run_resume;
mod spec;
mod start_held;
mod watch;
mod zellij;

#[cfg(test)]
mod tests;

use std::ffi::OsString;
use std::process::ExitCode;

use clap::Parser;

use cli::{Cli, Command};
use env::Env;
use logging::Reason;

/// Exit status of a command line that names no known command.
const USAGE_ERROR: u8 = 2;

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().collect();
    let env = Env::from_process();
    logging::init(&env);
    match Cli::try_parse_from(&args) {
        Ok(cli) => match cli.command {
            Command::Watch(args) => watch::run(&args, &env),
            Command::Resume(args) => resume::run(Some(&args), &env),
            Command::RunResume(args) => run_resume::run(Some(&args), &env),
            Command::StartHeld(args) => start_held::run(Some(&args)),
        },
        Err(error) => unparsed(&args, &error, &env),
    }
}

/// A command line that does not parse. The four commands must not answer
/// with a usage error: `resume` and `run-resume` still owe the pane a shell,
/// and `start-held` and `watch` run with no one to read a message.
fn unparsed(args: &[OsString], error: &clap::Error, env: &Env) -> ExitCode {
    match args.get(1).and_then(|command| command.to_str()) {
        Some("resume") => resume::run(None, env),
        Some("run-resume") => run_resume::run(None, env),
        Some("start-held") => start_held::run(None),
        Some("watch") => {
            tracing::error!(reason = Reason::InvalidArguments.as_str(), "watcher_failed");
            ExitCode::from(USAGE_ERROR)
        }
        // Help, version, or a mistyped command at a terminal.
        _ => {
            let _ = error.print();
            if error.use_stderr() {
                ExitCode::from(USAGE_ERROR)
            } else {
                ExitCode::SUCCESS
            }
        }
    }
}
