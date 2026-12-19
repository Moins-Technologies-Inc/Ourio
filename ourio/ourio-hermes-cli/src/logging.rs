//! The optional log sink and the closed set of reason words.
//!
//! The helper logs event names with a pane id, a count, a mode or a reason
//! word, and nothing else (plan `OUR-041`, section 6). Session ids,
//! directories, command lines, process names, profile names, breadcrumb
//! content and error text from the system, Zellij or Hermes never reach a
//! log call: every reason is one of the fixed words of [`Reason`].

use std::fmt;
use std::fs::{self, OpenOptions};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::sync::Mutex;

use ourio_hermes::HermesRecoveryError;
use tracing::Level;

use crate::env::{Env, LOG, LOG_LEVEL};

/// Why something was refused, fell back or failed: a fixed word, never text
/// taken from input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Reason {
    /// The command line could not be parsed.
    InvalidArguments,
    /// The session id is missing or not a valid Hermes session id.
    InvalidSession,
    /// The directory is missing, relative, or holds `..` or control characters.
    InvalidDirectory,
    /// The profile name is missing or breaks the profile name rule.
    InvalidProfile,
    /// The seed arguments are incomplete or invalid.
    InvalidSeed,
    /// The Zellij session name or pane id is missing or invalid.
    NotInZellij,
    /// The watcher marker names another session or pane.
    MarkerMismatch,
    /// The shell has no pseudo-terminal.
    NoTerminal,
    /// Neither `HERMES_HOME` nor `HOME` gives a usable Hermes home.
    NoHermesHome,
    /// The helper cannot name its own executable.
    NoHelperPath,
    /// The directory to resume in does not exist any more.
    DirectoryGone,
    /// The user's shell is neither bash nor fish.
    UnsupportedShell,
    /// The fish hook directory is not set or holds no hook file.
    HookMissing,
    /// The shell could not be started.
    ShellStartFailed,
    /// No executable `hermes` is on the search path.
    HermesNotFound,
    /// Hermes reports that the session does not exist or has no message.
    SessionNotFound,
    /// The session check ran into its time limit.
    CheckTimedOut,
    /// The session check ended in another way than "found" or "not found".
    CheckFailed,
    /// Hermes could not be started.
    HermesStartFailed,
    /// The resume variables were meant for another shell.
    TargetPidMismatch,
    /// No `zellij` program was found.
    ZellijNotFound,
    /// `zellij` could not be started.
    ZellijSpawnFailed,
    /// `zellij` did not finish within its time limit.
    ZellijTimedOut,
    /// `zellij` ended with a failure status.
    ZellijFailed,
    /// `zellij` printed something that is not a pane list.
    UnexpectedOutput,
    /// The session did not answer within the time limit.
    SessionNotAnswering,
    /// A symbolic link was found on the way to the breadcrumb.
    SymlinkRejected,
    /// The breadcrumb is not a regular file.
    NotRegularFile,
    /// The breadcrumb is larger than the size cap.
    TooLarge,
    /// The breadcrumb is not the expected JSON.
    Malformed,
    /// A file-system error.
    Io,
    /// Neither the breadcrumb nor the shell gives a usable directory.
    NoDirectory,
}

impl Reason {
    /// The word written to the log.
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::InvalidArguments => "invalid_arguments",
            Self::InvalidSession => "invalid_session",
            Self::InvalidDirectory => "invalid_directory",
            Self::InvalidProfile => "invalid_profile",
            Self::InvalidSeed => "invalid_seed",
            Self::NotInZellij => "not_in_zellij",
            Self::MarkerMismatch => "marker_mismatch",
            Self::NoTerminal => "no_terminal",
            Self::NoHermesHome => "no_hermes_home",
            Self::NoHelperPath => "no_helper_path",
            Self::DirectoryGone => "directory_gone",
            Self::UnsupportedShell => "unsupported_shell",
            Self::HookMissing => "hook_missing",
            Self::ShellStartFailed => "shell_start_failed",
            Self::HermesNotFound => "hermes_not_found",
            Self::SessionNotFound => "session_not_found",
            Self::CheckTimedOut => "check_timed_out",
            Self::CheckFailed => "check_failed",
            Self::HermesStartFailed => "hermes_start_failed",
            Self::TargetPidMismatch => "target_pid_mismatch",
            Self::ZellijNotFound => "zellij_not_found",
            Self::ZellijSpawnFailed => "zellij_spawn_failed",
            Self::ZellijTimedOut => "zellij_timed_out",
            Self::ZellijFailed => "zellij_failed",
            Self::UnexpectedOutput => "unexpected_output",
            Self::SessionNotAnswering => "session_not_answering",
            Self::SymlinkRejected => "symlink_rejected",
            Self::NotRegularFile => "not_regular_file",
            Self::TooLarge => "too_large",
            Self::Malformed => "malformed",
            Self::Io => "io",
            Self::NoDirectory => "no_directory",
        }
    }

    /// Maps a library error to its reason word, dropping the error's text
    /// (which carries paths).
    pub(crate) fn of(error: &HermesRecoveryError) -> Self {
        match error {
            HermesRecoveryError::InvalidSessionId { .. } => Self::InvalidSession,
            HermesRecoveryError::InvalidCwd { .. } => Self::InvalidDirectory,
            HermesRecoveryError::InvalidProfileName { .. } => Self::InvalidProfile,
            HermesRecoveryError::InvalidHermesHome { .. } => Self::NoHermesHome,
            HermesRecoveryError::InvalidTtyDevice { .. } => Self::NoTerminal,
            HermesRecoveryError::SymlinkRejected { .. } => Self::SymlinkRejected,
            HermesRecoveryError::BreadcrumbNotRegularFile { .. } => Self::NotRegularFile,
            HermesRecoveryError::BreadcrumbTooLarge { .. } => Self::TooLarge,
            HermesRecoveryError::BreadcrumbMalformed { .. } => Self::Malformed,
            _ => Self::Io,
        }
    }
}

impl fmt::Display for Reason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl std::error::Error for Reason {}

/// The reason word an error chain was started with. The chain's own text is
/// never logged; an error that carries no reason is reported as `io`.
pub(crate) fn reason_of(error: &anyhow::Error) -> Reason {
    error
        .downcast_ref::<Reason>()
        .copied()
        .unwrap_or(Reason::Io)
}

/// Installs the log sink when one is configured; without one the helper logs
/// nothing and writes nothing to its standard streams.
///
/// `OURIO_HERMES_LOG` names the file (absolute path, appended to, created
/// with mode 0600, never a symbolic link); `OURIO_HERMES_LOG_LEVEL` is
/// `error`, `warn`, `info` (default), `debug` or `trace`. A sink that cannot
/// be opened is ignored silently: logging must never stop the helper.
pub(crate) fn init(env: &Env) {
    let Some(path) = env.get(LOG).map(Path::new) else {
        return;
    };
    if !path.is_absolute() {
        return;
    }
    if fs::symlink_metadata(path).is_ok_and(|meta| !meta.file_type().is_file()) {
        return;
    }
    let Ok(file) = OpenOptions::new()
        .append(true)
        .create(true)
        .mode(0o600)
        .open(path)
    else {
        return;
    };
    let level = match env.get(LOG_LEVEL) {
        Some("error") => Level::ERROR,
        Some("warn") => Level::WARN,
        Some("debug") => Level::DEBUG,
        Some("trace") => Level::TRACE,
        _ => Level::INFO,
    };
    let _ = tracing_subscriber::fmt()
        .with_writer(Mutex::new(file))
        .with_max_level(level)
        .with_target(false)
        .try_init();
}
