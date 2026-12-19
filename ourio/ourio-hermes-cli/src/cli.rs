//! The command line of `ourio-hermes` (plan `OUR-041`, section 1.6).

use clap::{Args, Parser, Subcommand};

/// Session-restore helper of Ourio.
#[derive(Debug, Parser)]
#[command(name = "ourio-hermes", version, about, disable_help_subcommand = true)]
pub(crate) struct Cli {
    /// The command to run.
    #[command(subcommand)]
    pub(crate) command: Command,
}

/// The helper's commands.
#[derive(Debug, Subcommand)]
pub(crate) enum Command {
    /// Keep a pane's resurrection command on its Hermes session; ends with
    /// status 0 when the shell ends.
    Watch(WatchArgs),
    /// Started by Zellij in a restored pane: replaces itself with the shell.
    Resume(ResumeArgs),
    /// Started by the shell hook: replaces itself with Hermes, or prints the
    /// notice and ends with status 0.
    RunResume(RunResumeArgs),
    /// After a restore: send Enter to the held panes of this helper. Ends
    /// with status 0 always.
    StartHeld(StartHeldArgs),
}

/// Arguments of `watch`.
#[derive(Debug, Clone, Args)]
pub(crate) struct WatchArgs {
    /// Pid of the pane's first interactive shell.
    #[arg(long)]
    pub(crate) shell_pid: u32,
    /// Session id a restored pane was started with.
    #[arg(long, allow_hyphen_values = true)]
    pub(crate) seed_session: Option<String>,
    /// Directory a restored pane was started with.
    #[arg(long, allow_hyphen_values = true)]
    pub(crate) seed_cwd: Option<String>,
    /// Profile a restored pane was started with.
    #[arg(long, allow_hyphen_values = true)]
    pub(crate) seed_profile: Option<String>,
}

/// Arguments of `resume`. Every value is optional here and checked later, so
/// that an edited layout still ends in a shell instead of a usage error.
#[derive(Debug, Clone, Args)]
pub(crate) struct ResumeArgs {
    /// Hermes session id to resume.
    #[arg(long, allow_hyphen_values = true)]
    pub(crate) session: Option<String>,
    /// Directory of the pane.
    #[arg(long, allow_hyphen_values = true)]
    pub(crate) cwd: Option<String>,
    /// Hermes profile of the session.
    #[arg(long, allow_hyphen_values = true)]
    pub(crate) profile: Option<String>,
    /// Start only the shell.
    #[arg(long)]
    pub(crate) shell_only: bool,
    /// Print the one-line notice before the shell starts.
    #[arg(long)]
    pub(crate) notice: bool,
}

/// Arguments of `run-resume`, checked after parsing like those of `resume`.
#[derive(Debug, Clone, Args)]
pub(crate) struct RunResumeArgs {
    /// Hermes session id to resume.
    #[arg(long, allow_hyphen_values = true)]
    pub(crate) session: Option<String>,
    /// Directory to resume in.
    #[arg(long, allow_hyphen_values = true)]
    pub(crate) cwd: Option<String>,
    /// Hermes profile of the session.
    #[arg(long, allow_hyphen_values = true)]
    pub(crate) profile: Option<String>,
}

/// Arguments of `start-held`.
#[derive(Debug, Clone, Args)]
pub(crate) struct StartHeldArgs {
    /// Name of the restored Zellij session.
    #[arg(long, allow_hyphen_values = true)]
    pub(crate) session: String,
}
