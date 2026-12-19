//! The optional log sink and the closed set of reason words.
//!
//! The helper logs event names with a pane id, a count, a mode or a reason
//! word, and nothing else (plan `OUR-041`, section 6). Session ids,
//! directories, command lines, process names, profile names, breadcrumb
//! content and error text from the system, Zellij or Hermes never reach a
//! log call: every reason is one of the fixed words of [`Reason`].

use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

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
    /// The breadcrumb of a Hermes home (the root or a profile) cannot be
    /// looked at.
    HomeUnreadable,
    /// The profile directory of the Hermes home cannot be listed.
    ProfilesUnlisted,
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
            Self::HomeUnreadable => "home_unreadable",
            Self::ProfilesUnlisted => "profiles_unlisted",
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

/// A duration in whole milliseconds, for the timing fields of the log.
pub(crate) fn millis(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

/// Installs the log sink when one is configured; without one the helper logs
/// nothing and writes nothing to its standard streams.
///
/// `OURIO_HERMES_LOG` names the file (see [`open_sink`]);
/// `OURIO_HERMES_LOG_LEVEL` is `error`, `warn`, `info` (default), `debug` or
/// `trace`. A sink that cannot be opened is ignored silently: logging must
/// never stop the helper.
pub(crate) fn init(env: &Env) {
    let Some(file) = env.get(LOG).map(Path::new).and_then(open_sink) else {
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

/// Opens the log file for appending, or refuses it.
///
/// The path must be absolute. The open itself does not follow a symbolic
/// link in the last component (`O_NOFOLLOW`), does not wait for the reader
/// of a FIFO (`O_NONBLOCK`) and cannot make a terminal the controlling one
/// (`O_NOCTTY`). A new file is created with mode 0600. What was opened is
/// then checked through the open handle, so nothing can be swapped in
/// between: it must be a regular file owned by the user of this process
/// (the owner of `/proc/self`), and a mode other than 0600 on an existing
/// file is set to 0600 through the handle. Anything else is no sink.
pub(crate) fn open_sink(path: &Path) -> Option<File> {
    const PRIVATE: u32 = 0o600;
    if !path.is_absolute() {
        return None;
    }
    let file = OpenOptions::new()
        .append(true)
        .create(true)
        .mode(PRIVATE)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)
        .ok()?;
    let meta = file.metadata().ok()?;
    let own_user = fs::metadata("/proc/self").ok()?.uid();
    if !meta.file_type().is_file() || meta.uid() != own_user {
        return None;
    }
    if meta.permissions().mode() & 0o7777 != PRIVATE {
        file.set_permissions(fs::Permissions::from_mode(PRIVATE))
            .ok()?;
    }
    Some(file)
}
