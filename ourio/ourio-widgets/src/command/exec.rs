//! Bounded child-process execution for allowlisted commands.

use std::ffi::OsStr;
use std::io::{ErrorKind, Read};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use crate::command::{AllowedCommand, CommandLimits, CommandOutput, resolve_executable};
use crate::error::WidgetError;

const POLL_INTERVAL: Duration = Duration::from_millis(5);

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
    use std::path::PathBuf;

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
