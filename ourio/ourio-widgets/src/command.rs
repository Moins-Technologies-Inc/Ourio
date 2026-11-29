//! Allowlisted external `argv` command validation and bounded execution.

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs;
use std::io::{ErrorKind, Read};
use std::os::unix::fs::PermissionsExt;
use std::path::{Component, Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use crate::error::{CommandRejectReason, WidgetError};

/// Default allowlisted program names for non-Ouro fallback execution.
pub const DEFAULT_ALLOWED_PROGRAMS: &[&str] = &[
    "playerctl",
    "wpctl",
    "bluetoothctl",
    "nmcli",
    "upower",
    "brightnessctl",
];

const FORBIDDEN_SHELL_WRAPPERS: &[&str] = &[
    "sh", "bash", "dash", "fish", "zsh", "ksh", "csh", "tcsh", "ash", "python", "python3", "perl",
    "ruby", "node", "env", "exec", "eval", "awk", "gawk", "mawk", "nawk", "xargs", "busybox",
    "find", "lua", "php", "pwsh", "nu", "tclsh", "expect", "deno", "bun", "nohup", "nice",
    "timeout", "setsid", "stdbuf", "strace", "gdb",
];

const POLL_INTERVAL: Duration = Duration::from_millis(5);

fn is_forbidden_program_name(basename: &str) -> bool {
    let lower = basename.to_ascii_lowercase();
    if FORBIDDEN_SHELL_WRAPPERS.contains(&lower.as_str()) {
        return true;
    }
    let stem = lower.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.');
    !stem.is_empty() && FORBIDDEN_SHELL_WRAPPERS.contains(&stem)
}

fn check_canonical_not_forbidden(path: &Path) -> Result<PathBuf, WidgetError> {
    let canonical = fs::canonicalize(path).map_err(|source| WidgetError::Io {
        program: path.to_string_lossy().into_owned(),
        source,
    })?;
    let canonical_name =
        canonical
            .file_name()
            .and_then(OsStr::to_str)
            .ok_or(WidgetError::CommandRejected {
                reason: CommandRejectReason::EmptyProgram,
            })?;
    if is_forbidden_program_name(canonical_name) {
        return Err(WidgetError::CommandRejected {
            reason: CommandRejectReason::ShellWrapper,
        });
    }
    Ok(canonical)
}

fn resolve_executable(program: &str, search_path: Option<&OsStr>) -> Result<PathBuf, WidgetError> {
    if program.starts_with('/') {
        return check_canonical_not_forbidden(Path::new(program));
    }

    if let Some(paths) = search_path {
        for dir in std::env::split_paths(paths) {
            let candidate = dir.join(program);
            if let Ok(meta) = fs::metadata(&candidate)
                && meta.is_file()
                && (meta.permissions().mode() & 0o111) != 0
            {
                return check_canonical_not_forbidden(&candidate);
            }
        }
    }

    Err(WidgetError::Io {
        program: program.to_owned(),
        source: std::io::Error::new(
            ErrorKind::NotFound,
            format!("executable '{program}' not found in PATH"),
        ),
    })
}

/// Allowlist of permitted non-Ouro command names or absolute executable paths.
///
/// # Examples
///
/// ```
/// use ourio_widgets::CommandAllowlist;
///
/// let list = CommandAllowlist::default();
/// assert!(list.contains("playerctl"));
/// assert!(!list.contains("sh"));
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandAllowlist {
    programs: BTreeSet<String>,
}

impl Default for CommandAllowlist {
    fn default() -> Self {
        Self::from_programs(DEFAULT_ALLOWED_PROGRAMS.iter().copied())
    }
}

impl CommandAllowlist {
    /// Creates an allowlist from an iterator of program names or absolute paths.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_widgets::CommandAllowlist;
    ///
    /// let list = CommandAllowlist::from_programs(["playerctl", "wpctl"]);
    /// assert!(list.contains("wpctl"));
    /// ```
    #[must_use]
    pub fn from_programs<I, S>(programs: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self {
            programs: programs.into_iter().map(Into::into).collect(),
        }
    }

    /// Adds a program name or absolute path to this allowlist.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_widgets::CommandAllowlist;
    ///
    /// let list = CommandAllowlist::default().with_allowed_program("/srv/test/bin/playerctl");
    /// assert!(list.contains("/srv/test/bin/playerctl"));
    /// ```
    #[must_use]
    pub fn with_allowed_program(mut self, program: impl Into<String>) -> Self {
        self.programs.insert(program.into());
        self
    }

    /// Returns `true` if `program` is explicitly present in this allowlist.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_widgets::CommandAllowlist;
    ///
    /// let list = CommandAllowlist::default();
    /// assert!(list.contains("nmcli"));
    /// ```
    #[must_use]
    pub fn contains(&self, program: &str) -> bool {
        self.programs.contains(program)
    }
}

/// Validated `argv` command ready for direct execution without a shell.
///
/// # Examples
///
/// ```
/// use ourio_widgets::{AllowedCommand, CommandAllowlist};
///
/// let allowlist = CommandAllowlist::default();
/// let cmd = AllowedCommand::new(&allowlist, "playerctl", ["status"])?;
/// assert_eq!(cmd.program(), "playerctl");
/// assert_eq!(cmd.args(), &["status".to_owned()]);
/// # Ok::<(), ourio_widgets::WidgetError>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AllowedCommand {
    program: String,
    args: Vec<String>,
}

impl AllowedCommand {
    /// Validates `program` and `args` against `allowlist` and security rules.
    ///
    /// Rejects empty program names, shell/interpreter wrappers, relative paths,
    /// parent-directory traversals (`..`), control characters/NUL bytes, and
    /// programs not present in `allowlist`.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_widgets::{AllowedCommand, CommandAllowlist, CommandRejectReason, WidgetError};
    ///
    /// let allowlist = CommandAllowlist::default();
    /// let err = AllowedCommand::new(&allowlist, "sh", ["-c", "true"]).unwrap_err();
    /// assert!(matches!(
    ///     err,
    ///     WidgetError::CommandRejected {
    ///         reason: CommandRejectReason::ShellWrapper
    ///     }
    /// ));
    /// ```
    pub fn new<I, S>(
        allowlist: &CommandAllowlist,
        program: impl Into<String>,
        args: I,
    ) -> Result<Self, WidgetError>
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let program = program.into();
        if program.is_empty() {
            return Err(WidgetError::CommandRejected {
                reason: CommandRejectReason::EmptyProgram,
            });
        }
        if program.chars().any(char::is_control) {
            return Err(WidgetError::CommandRejected {
                reason: CommandRejectReason::ControlCharacter,
            });
        }
        if program.contains('/') {
            if !program.starts_with('/') {
                return Err(WidgetError::CommandRejected {
                    reason: CommandRejectReason::RelativePath,
                });
            }
            if Path::new(&program)
                .components()
                .any(|c| matches!(c, Component::ParentDir))
            {
                return Err(WidgetError::CommandRejected {
                    reason: CommandRejectReason::PathTraversal,
                });
            }
        }

        let basename = Path::new(&program)
            .file_name()
            .and_then(OsStr::to_str)
            .ok_or(WidgetError::CommandRejected {
                reason: CommandRejectReason::EmptyProgram,
            })?;
        if is_forbidden_program_name(basename) {
            return Err(WidgetError::CommandRejected {
                reason: CommandRejectReason::ShellWrapper,
            });
        }
        if program.starts_with('/')
            && let Ok(canonical) = fs::canonicalize(&program)
        {
            let canonical_name = canonical.file_name().and_then(OsStr::to_str).ok_or(
                WidgetError::CommandRejected {
                    reason: CommandRejectReason::EmptyProgram,
                },
            )?;
            if is_forbidden_program_name(canonical_name) {
                return Err(WidgetError::CommandRejected {
                    reason: CommandRejectReason::ShellWrapper,
                });
            }
        }

        if !allowlist.contains(&program) {
            return Err(WidgetError::CommandRejected {
                reason: CommandRejectReason::NotAllowlisted,
            });
        }

        let mut validated_args = Vec::new();
        for arg in args {
            let arg = arg.into();
            if arg.chars().any(|c| c.is_control() && c != '\x1f') {
                return Err(WidgetError::CommandRejected {
                    reason: CommandRejectReason::ArgControlCharacter,
                });
            }
            validated_args.push(arg);
        }

        Ok(Self {
            program,
            args: validated_args,
        })
    }

    /// Returns the validated program name or absolute path.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_widgets::{AllowedCommand, CommandAllowlist};
    ///
    /// let cmd = AllowedCommand::new(&CommandAllowlist::default(), "wpctl", ["status"])?;
    /// assert_eq!(cmd.program(), "wpctl");
    /// # Ok::<(), ourio_widgets::WidgetError>(())
    /// ```
    #[must_use]
    pub fn program(&self) -> &str {
        &self.program
    }

    /// Returns the validated argument vector.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_widgets::{AllowedCommand, CommandAllowlist};
    ///
    /// let cmd = AllowedCommand::new(&CommandAllowlist::default(), "wpctl", ["status"])?;
    /// assert_eq!(cmd.args(), &["status".to_owned()]);
    /// # Ok::<(), ourio_widgets::WidgetError>(())
    /// ```
    #[must_use]
    pub fn args(&self) -> &[String] {
        &self.args
    }
}

/// Resource limits applied to each fallback command execution.
///
/// # Examples
///
/// ```
/// use std::time::Duration;
/// use ourio_widgets::CommandLimits;
///
/// let limits = CommandLimits {
///     timeout: Duration::from_secs(2),
///     max_output_bytes: 8192,
/// };
/// assert_eq!(limits.max_output_bytes, 8192);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CommandLimits {
    /// Maximum wall-clock runtime before the child is killed and reaped.
    pub timeout: Duration,
    /// Maximum byte count accepted from stdout or stderr.
    pub max_output_bytes: usize,
}

impl Default for CommandLimits {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(5),
            max_output_bytes: 64 * 1024,
        }
    }
}

/// Captured output from a completed allowlisted command.
///
/// # Examples
///
/// ```
/// use ourio_widgets::CommandOutput;
///
/// let out = CommandOutput {
///     stdout: b"ok\n".to_vec(),
///     stderr: Vec::new(),
///     exit_code: 0,
/// };
/// assert_eq!(out.exit_code, 0);
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandOutput {
    /// Captured standard output bytes.
    pub stdout: Vec<u8>,
    /// Captured standard error bytes.
    pub stderr: Vec<u8>,
    /// Process exit code.
    pub exit_code: i32,
}

enum PipeReadOutcome {
    Ok(Vec<u8>),
    TooLarge,
    Io(std::io::Error),
}

struct ChildGuard {
    child: Child,
    reaped: bool,
}

impl ChildGuard {
    const fn new(child: Child) -> Self {
        Self {
            child,
            reaped: false,
        }
    }

    fn try_wait(&mut self) -> std::io::Result<Option<ExitStatus>> {
        let status = self.child.try_wait()?;
        if status.is_some() {
            self.reaped = true;
        }
        Ok(status)
    }

    fn kill_and_reap(&mut self) {
        if !self.reaped {
            let _ = self.child.kill();
            let _ = self.child.wait();
            self.reaped = true;
        }
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        self.kill_and_reap();
    }
}

fn read_bounded<R: Read>(
    reader: &mut R,
    max_bytes: usize,
    overflow_flag: &AtomicBool,
) -> PipeReadOutcome {
    let mut buf = Vec::new();
    let mut chunk = [0_u8; 4096];
    loop {
        match reader.read(&mut chunk) {
            Ok(0) => return PipeReadOutcome::Ok(buf),
            Ok(n) => {
                let remaining = max_bytes.saturating_sub(buf.len());
                if n > remaining {
                    overflow_flag.store(true, Ordering::Release);
                    return PipeReadOutcome::TooLarge;
                }
                if let Some(slice) = chunk.get(..n) {
                    buf.extend_from_slice(slice);
                }
            }
            Err(err) if err.kind() == ErrorKind::Interrupted => continue,
            Err(err) => return PipeReadOutcome::Io(err),
        }
    }
}

fn spawn_bounded_reader<R>(
    mut reader: R,
    max_bytes: usize,
    overflow_flag: Arc<AtomicBool>,
    program: &str,
) -> Result<mpsc::Receiver<PipeReadOutcome>, WidgetError>
where
    R: Read + Send + 'static,
{
    let (tx, rx) = mpsc::sync_channel(1);
    thread::Builder::new()
        .name("ourio-widget-pipe".to_owned())
        .spawn(move || {
            let outcome = read_bounded(&mut reader, max_bytes, &overflow_flag);
            let _ = tx.send(outcome);
        })
        .map_err(|source| WidgetError::Io {
            program: program.to_owned(),
            source,
        })?;
    Ok(rx)
}

/// Executes [`AllowedCommand`] instances directly with bounded output and monotonic timeout.
///
/// # Examples
///
/// ```
/// use std::time::Duration;
/// use ourio_widgets::{CommandLimits, CommandRunner};
///
/// let runner = CommandRunner::new(CommandLimits {
///     timeout: Duration::from_secs(3),
///     max_output_bytes: 16 * 1024,
/// });
/// assert_eq!(runner.limits().timeout, Duration::from_secs(3));
/// ```
#[derive(Debug, Clone, Copy, Default)]
pub struct CommandRunner {
    limits: CommandLimits,
}

impl CommandRunner {
    /// Creates a runner with the specified resource limits.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_widgets::{CommandLimits, CommandRunner};
    ///
    /// let runner = CommandRunner::new(CommandLimits::default());
    /// assert_eq!(runner.limits(), CommandLimits::default());
    /// ```
    #[must_use]
    pub const fn new(limits: CommandLimits) -> Self {
        Self { limits }
    }

    /// Returns the configured resource limits.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_widgets::CommandRunner;
    ///
    /// let runner = CommandRunner::default();
    /// assert!(runner.limits().max_output_bytes > 0);
    /// ```
    #[must_use]
    pub const fn limits(&self) -> CommandLimits {
        self.limits
    }

    /// Spawns and waits for `command` without invoking any shell.
    ///
    /// Resolves and canonicalizes the target executable before spawning,
    /// forces `LC_ALL=C.UTF-8`, uses a saturating monotonic elapsed check
    /// (`started.elapsed() >= timeout`) so `Duration::MAX` never overflows,
    /// bounds stdout/stderr reads, and deterministically kills and reaps the
    /// child process on timeout, overflow, or unwind.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use ourio_widgets::{AllowedCommand, CommandAllowlist, CommandRunner};
    ///
    /// let allowlist = CommandAllowlist::default();
    /// let cmd = AllowedCommand::new(&allowlist, "playerctl", ["status"])?;
    /// let output = CommandRunner::default().run(&cmd)?;
    /// assert_eq!(output.exit_code, 0);
    /// # Ok::<(), ourio_widgets::WidgetError>(())
    /// ```
    pub fn run(&self, command: &AllowedCommand) -> Result<CommandOutput, WidgetError> {
        let env_path = std::env::var_os("PATH");
        self.run_with_search_path(command, env_path.as_deref())
    }

    /// Spawns and waits for `command`, resolving bare executable names against `search_path`.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use std::ffi::OsStr;
    /// use ourio_widgets::{AllowedCommand, CommandAllowlist, CommandRunner};
    ///
    /// let allowlist = CommandAllowlist::default();
    /// let cmd = AllowedCommand::new(&allowlist, "playerctl", ["status"])?;
    /// let output = CommandRunner::default().run_with_path(&cmd, OsStr::new("/usr/bin"))?;
    /// assert_eq!(output.exit_code, 0);
    /// # Ok::<(), ourio_widgets::WidgetError>(())
    /// ```
    pub fn run_with_path(
        &self,
        command: &AllowedCommand,
        search_path: &OsStr,
    ) -> Result<CommandOutput, WidgetError> {
        self.run_with_search_path(command, Some(search_path))
    }

    fn run_with_search_path(
        &self,
        command: &AllowedCommand,
        search_path: Option<&OsStr>,
    ) -> Result<CommandOutput, WidgetError> {
        let program = command.program().to_owned();
        let canonical = resolve_executable(command.program(), search_path)?;
        tracing::debug!(
            program = %program,
            argc = command.args().len(),
            "spawning allowlisted fallback command"
        );

        let started = Instant::now();
        let mut cmd = Command::new(&canonical);
        cmd.args(command.args())
            .env("LC_ALL", "C.UTF-8")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        let child = loop {
            match cmd.spawn() {
                Ok(child) => break child,
                Err(source)
                    if source.kind() == ErrorKind::ExecutableFileBusy
                        && started.elapsed() < self.limits.timeout =>
                {
                    thread::sleep(POLL_INTERVAL);
                }
                Err(source) => {
                    return Err(WidgetError::Io { program, source });
                }
            }
        };

        let mut guard = ChildGuard::new(child);
        let overflowed = Arc::new(AtomicBool::new(false));
        let stdout_rx = guard
            .child
            .stdout
            .take()
            .map(|pipe| {
                spawn_bounded_reader(
                    pipe,
                    self.limits.max_output_bytes,
                    Arc::clone(&overflowed),
                    &program,
                )
            })
            .transpose()?;
        let stderr_rx = guard
            .child
            .stderr
            .take()
            .map(|pipe| {
                spawn_bounded_reader(
                    pipe,
                    self.limits.max_output_bytes,
                    Arc::clone(&overflowed),
                    &program,
                )
            })
            .transpose()?;

        let status = loop {
            if overflowed.load(Ordering::Acquire) {
                guard.kill_and_reap();
                return Err(WidgetError::OutputTooLarge {
                    program,
                    max_bytes: self.limits.max_output_bytes,
                });
            }

            match guard.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) => {
                    if started.elapsed() >= self.limits.timeout {
                        guard.kill_and_reap();
                        tracing::warn!(
                            program = %program,
                            timeout_ms = self.limits.timeout.as_millis(),
                            "fallback command timed out and was killed"
                        );
                        return Err(WidgetError::CommandTimedOut {
                            program,
                            timeout: self.limits.timeout,
                        });
                    }
                    thread::sleep(POLL_INTERVAL);
                }
                Err(source) => {
                    guard.kill_and_reap();
                    return Err(WidgetError::Io { program, source });
                }
            }
        };

        let stdout = collect_pipe(
            stdout_rx,
            &program,
            self.limits.max_output_bytes,
            self.limits.timeout,
            started,
        )?;
        let stderr = collect_pipe(
            stderr_rx,
            &program,
            self.limits.max_output_bytes,
            self.limits.timeout,
            started,
        )?;

        if !status.success() {
            return Err(WidgetError::CommandFailed {
                program,
                exit_code: status.code(),
            });
        }

        Ok(CommandOutput {
            stdout,
            stderr,
            exit_code: status.code().unwrap_or(0),
        })
    }
}

fn collect_pipe(
    rx: Option<mpsc::Receiver<PipeReadOutcome>>,
    program: &str,
    max_bytes: usize,
    timeout: Duration,
    started: Instant,
) -> Result<Vec<u8>, WidgetError> {
    let Some(rx) = rx else {
        return Ok(Vec::new());
    };
    let remaining = timeout.saturating_sub(started.elapsed());
    let outcome = if Instant::now().checked_add(remaining).is_some() {
        match rx.recv_timeout(remaining) {
            Ok(outcome) => outcome,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                return Err(WidgetError::CommandTimedOut {
                    program: program.to_owned(),
                    timeout,
                });
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return Err(WidgetError::Io {
                    program: program.to_owned(),
                    source: std::io::Error::other("pipe reader thread terminated unexpectedly"),
                });
            }
        }
    } else {
        rx.recv().map_err(|_| WidgetError::Io {
            program: program.to_owned(),
            source: std::io::Error::other("pipe reader thread terminated unexpectedly"),
        })?
    };

    match outcome {
        PipeReadOutcome::Ok(bytes) => Ok(bytes),
        PipeReadOutcome::TooLarge => Err(WidgetError::OutputTooLarge {
            program: program.to_owned(),
            max_bytes,
        }),
        PipeReadOutcome::Io(source) => Err(WidgetError::Io {
            program: program.to_owned(),
            source,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn child_guard_kills_and_reaps_child_on_unwind() {
        let child = Command::new("/bin/sleep")
            .arg("30")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn /bin/sleep");
        let pid = child.id();

        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
            let _guard = ChildGuard::new(child);
            panic!("simulated unwind with active child");
        }));
        assert!(panicked.is_err(), "closure must unwind");

        let proc_dir = PathBuf::from(format!("/proc/{pid}"));
        assert!(
            !proc_dir.exists(),
            "ChildGuard::drop must kill and reap child pid {pid}"
        );
    }
}
