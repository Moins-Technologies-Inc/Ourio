//! Argv-only stock Zellij `v0.46.1+` action and pipe command executor with
//! bounded I/O capture, strict validation, and timeout + child kill/reap.

use std::ffi::OsString;
use std::io::{self, Read};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::commands::{
    FocusDirection, SessionSummary, SplitDirection, build_close_pane_argv, build_close_tab_argv,
    build_go_to_tab_argv, build_go_to_tab_by_id_argv, build_go_to_tab_name_argv,
    build_list_sessions_argv, build_move_focus_argv, build_new_pane_argv, build_new_tab_argv,
    build_pipe_argv, build_rename_tab_argv, parse_list_sessions_output,
};
use crate::error::BridgeError;
use crate::sanitize::{
    sanitize_title, validate_abs_path, validate_binary, validate_pane_id, validate_session_name,
};

/// Default timeout for a `zellij` CLI action or pipe invocation.
pub const DEFAULT_COMMAND_TIMEOUT: Duration = Duration::from_secs(5);

/// Maximum stdout bytes captured from a `zellij` child process.
const MAX_STDOUT_BYTES: u64 = 64 * 1024;

/// Maximum stderr bytes captured from a `zellij` child process.
const MAX_STDERR_BYTES: u64 = 8 * 1024;

/// Poll interval while waiting for a `zellij` child process to exit.
const POLL_INTERVAL: Duration = Duration::from_millis(15);

/// RAII guard that ensures a spawned child process and its entire Unix process
/// group are killed and reaped on drop, early return, or unwind unless disarmed
/// after `try_wait` observes exit.
struct ChildGuard {
    child: Option<Child>,
    pgid: u32,
}

impl ChildGuard {
    fn new(child: Child) -> Self {
        let pgid = child.id();
        Self {
            child: Some(child),
            pgid,
        }
    }

    fn pgid(&self) -> u32 {
        self.pgid
    }

    fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        let Some(child) = self.child.as_mut() else {
            return Ok(None);
        };
        let status = child.try_wait()?;
        if status.is_some() {
            self.child = None;
        }
        Ok(status)
    }

    fn kill_and_reap(&mut self) {
        if let Some(mut child) = self.child.take() {
            kill_process_group(self.pgid);
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        self.kill_and_reap();
    }
}

fn kill_process_group(pgid: u32) {
    let _ = Command::new("/bin/kill")
        .args(["-KILL", "--", &format!("-{pgid}")])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

struct CapturedOutput {
    stdout: String,
    stderr: String,
    status: ExitStatus,
}

/// Host-side Phase 1 Zellij bridge client executing validated argv-only
/// `zellij --session=<session> action ...` and `pipe --name ourio-bridge`
/// commands against stock `zellij v0.46.1+`.
///
/// # Examples
///
/// ```
/// use std::time::Duration;
/// use ourio_zellij_bridge::ZellijBridgeClient;
///
/// let client = ZellijBridgeClient::try_new("zellij")?
///     .with_timeout(Duration::from_secs(3));
/// assert_eq!(client.timeout(), Duration::from_secs(3));
/// # Ok::<(), ourio_zellij_bridge::BridgeError>(())
/// ```
#[derive(Debug, Clone)]
pub struct ZellijBridgeClient {
    zellij_binary: PathBuf,
    socket_dir: Option<PathBuf>,
    xdg_base_dir: Option<PathBuf>,
    timeout: Duration,
}

impl ZellijBridgeClient {
    /// Creates a new validated bridge client targeting `zellij_binary`.
    ///
    /// # Errors
    ///
    /// Returns [`BridgeError::InvalidBinary`] if `zellij_binary` fails strict
    /// binary path validation.
    pub fn try_new(zellij_binary: impl AsRef<Path>) -> Result<Self, BridgeError> {
        let validated = validate_binary(zellij_binary.as_ref())?;
        Ok(Self {
            zellij_binary: PathBuf::from(validated),
            socket_dir: None,
            xdg_base_dir: None,
            timeout: DEFAULT_COMMAND_TIMEOUT,
        })
    }

    /// Configures an explicit `ZELLIJ_SOCKET_DIR` for isolated or disposable
    /// Zellij server sockets.
    ///
    /// # Errors
    ///
    /// Returns [`BridgeError::InvalidPath`] if `dir` is not a clean absolute path.
    pub fn with_socket_dir(mut self, dir: impl AsRef<Path>) -> Result<Self, BridgeError> {
        let validated = validate_abs_path(dir.as_ref())?;
        self.socket_dir = Some(validated);
        Ok(self)
    }

    /// Configures an isolated XDG base directory root (`XDG_CACHE_HOME`,
    /// `XDG_DATA_HOME`, `XDG_CONFIG_HOME`, and `XDG_RUNTIME_DIR`) for child
    /// `zellij` invocations.
    ///
    /// # Errors
    ///
    /// Returns [`BridgeError::InvalidPath`] if `dir` is not a clean absolute path.
    pub fn with_xdg_base_dir(mut self, dir: impl AsRef<Path>) -> Result<Self, BridgeError> {
        let validated = validate_abs_path(dir.as_ref())?;
        self.xdg_base_dir = Some(validated);
        Ok(self)
    }

    /// Overrides the per-command child process timeout.
    #[must_use]
    pub const fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Returns the configured per-command timeout.
    #[must_use]
    pub const fn timeout(&self) -> Duration {
        self.timeout
    }

    /// Builds validated argv for `zellij --session=<session> action new-tab`.
    ///
    /// # Errors
    ///
    /// Returns validation errors for invalid session name, tab name, or cwd.
    pub fn build_new_tab_args(
        session: &str,
        name: Option<&str>,
        cwd: Option<&Path>,
    ) -> Result<Vec<OsString>, BridgeError> {
        build_new_tab_argv(session, name, cwd)
    }

    /// Builds validated argv for `zellij --session=<session> action go-to-tab <index>`.
    ///
    /// # Errors
    ///
    /// Returns [`BridgeError::InvalidSessionName`] or [`BridgeError::InvalidTabIndex`]
    /// if `index == 0`.
    pub fn build_go_to_tab_args(session: &str, index: usize) -> Result<Vec<OsString>, BridgeError> {
        build_go_to_tab_argv(session, index)
    }

    /// Builds validated argv for `zellij --session=<session> action go-to-tab-by-id <tab_id>`.
    ///
    /// # Errors
    ///
    /// Returns [`BridgeError::InvalidSessionName`] if `session` fails validation.
    pub fn build_go_to_tab_by_id_args(
        session: &str,
        tab_id: u32,
    ) -> Result<Vec<OsString>, BridgeError> {
        build_go_to_tab_by_id_argv(session, tab_id)
    }

    /// Builds validated argv for `zellij --session=<session> action go-to-tab-name [--create] <name>`.
    ///
    /// # Errors
    ///
    /// Returns [`BridgeError::InvalidSessionName`] or [`BridgeError::InvalidTabName`].
    pub fn build_go_to_tab_name_args(
        session: &str,
        name: &str,
        create: bool,
    ) -> Result<Vec<OsString>, BridgeError> {
        build_go_to_tab_name_argv(session, name, create)
    }

    /// Builds validated argv for `zellij --session=<session> action rename-tab [--tab-id <id>] <name>`.
    ///
    /// # Errors
    ///
    /// Returns [`BridgeError::InvalidSessionName`] or [`BridgeError::InvalidTabName`].
    pub fn build_rename_tab_args(
        session: &str,
        name: &str,
        tab_id: Option<u32>,
    ) -> Result<Vec<OsString>, BridgeError> {
        build_rename_tab_argv(session, name, tab_id)
    }

    /// Builds validated argv for `zellij --session=<session> action close-tab [--tab-id <id>]`.
    ///
    /// # Errors
    ///
    /// Returns [`BridgeError::InvalidSessionName`].
    pub fn build_close_tab_args(
        session: &str,
        tab_id: Option<u32>,
    ) -> Result<Vec<OsString>, BridgeError> {
        build_close_tab_argv(session, tab_id)
    }

    /// Builds validated argv for `zellij --session=<session> action new-pane`.
    ///
    /// # Errors
    ///
    /// Returns validation errors for invalid session name, pane name, or cwd.
    pub fn build_new_pane_args(
        session: &str,
        direction: Option<SplitDirection>,
        name: Option<&str>,
        cwd: Option<&Path>,
    ) -> Result<Vec<OsString>, BridgeError> {
        build_new_pane_argv(session, direction, name, cwd)
    }

    /// Builds validated argv for `zellij --session=<session> action move-focus <direction>`.
    ///
    /// # Errors
    ///
    /// Returns [`BridgeError::InvalidSessionName`].
    pub fn build_move_focus_args(
        session: &str,
        direction: FocusDirection,
    ) -> Result<Vec<OsString>, BridgeError> {
        build_move_focus_argv(session, direction)
    }

    /// Builds validated argv for `zellij --session=<session> action close-pane [--pane-id <id>]`.
    ///
    /// # Errors
    ///
    /// Returns [`BridgeError::InvalidSessionName`] or [`BridgeError::InvalidPaneId`].
    pub fn build_close_pane_args(
        session: &str,
        pane_id: Option<&str>,
    ) -> Result<Vec<OsString>, BridgeError> {
        build_close_pane_argv(session, pane_id)
    }

    /// Builds argv for `zellij list-sessions --no-formatting`.
    #[must_use]
    pub fn build_list_sessions_args() -> Vec<OsString> {
        build_list_sessions_argv()
    }

    /// Builds validated argv for
    /// `zellij --session=<session> pipe --name ourio-bridge -- <json>`.
    ///
    /// # Errors
    ///
    /// Returns [`BridgeError::InvalidSessionName`],
    /// [`BridgeError::InvalidPipePayload`], or [`BridgeError::PayloadTooLarge`].
    pub fn build_pipe_args(
        session: &str,
        op: &str,
        args: Value,
    ) -> Result<Vec<OsString>, BridgeError> {
        build_pipe_argv(session, op, args)
    }

    /// Creates a new tab in `session`, returning the created tab ID when
    /// reported by Zellij `v0.46.1+`.
    ///
    /// # Errors
    ///
    /// Returns validation, spawn, timeout, or command failure errors.
    pub fn new_tab(
        &self,
        session: &str,
        name: Option<&str>,
        cwd: Option<&Path>,
    ) -> Result<Option<u32>, BridgeError> {
        let args = Self::build_new_tab_args(session, name, cwd)?;
        let out = self.run_checked("new-tab", Some(session), &args)?;
        Ok(out.trim().parse::<u32>().ok())
    }

    /// Focuses a tab by its 1-based index.
    ///
    /// # Errors
    ///
    /// Returns validation, spawn, timeout, or command failure errors.
    pub fn go_to_tab(&self, session: &str, index: usize) -> Result<(), BridgeError> {
        let args = Self::build_go_to_tab_args(session, index)?;
        let _ = self.run_checked("go-to-tab", Some(session), &args)?;
        Ok(())
    }

    /// Focuses a tab by its stable Zellij tab identifier.
    ///
    /// # Errors
    ///
    /// Returns validation, spawn, timeout, or command failure errors.
    pub fn go_to_tab_by_id(&self, session: &str, tab_id: u32) -> Result<(), BridgeError> {
        let args = Self::build_go_to_tab_by_id_args(session, tab_id)?;
        let _ = self.run_checked("go-to-tab-by-id", Some(session), &args)?;
        Ok(())
    }

    /// Focuses a tab by name, optionally creating it if missing.
    ///
    /// # Errors
    ///
    /// Returns validation, spawn, timeout, or command failure errors.
    pub fn go_to_tab_name(
        &self,
        session: &str,
        name: &str,
        create: bool,
    ) -> Result<Option<u32>, BridgeError> {
        let args = Self::build_go_to_tab_name_args(session, name, create)?;
        let out = self.run_checked("go-to-tab-name", Some(session), &args)?;
        Ok(out.trim().parse::<u32>().ok())
    }

    /// Renames the active tab or a specific `tab_id`.
    ///
    /// # Errors
    ///
    /// Returns validation, spawn, timeout, or command failure errors.
    pub fn rename_tab(
        &self,
        session: &str,
        name: &str,
        tab_id: Option<u32>,
    ) -> Result<(), BridgeError> {
        let args = Self::build_rename_tab_args(session, name, tab_id)?;
        let _ = self.run_checked("rename-tab", Some(session), &args)?;
        Ok(())
    }

    /// Closes the active tab or a specific `tab_id`.
    ///
    /// # Errors
    ///
    /// Returns validation, spawn, timeout, or command failure errors.
    pub fn close_tab(&self, session: &str, tab_id: Option<u32>) -> Result<(), BridgeError> {
        let args = Self::build_close_tab_args(session, tab_id)?;
        let _ = self.run_checked("close-tab", Some(session), &args)?;
        Ok(())
    }

    /// Splits or opens a new pane in `session`, returning the created pane ID
    /// (for example `terminal_2`) when reported by Zellij `v0.46.1+`.
    ///
    /// # Errors
    ///
    /// Returns validation, spawn, timeout, or command failure errors.
    pub fn new_pane(
        &self,
        session: &str,
        direction: Option<SplitDirection>,
        name: Option<&str>,
        cwd: Option<&Path>,
    ) -> Result<Option<String>, BridgeError> {
        let args = Self::build_new_pane_args(session, direction, name, cwd)?;
        let out = self.run_checked("new-pane", Some(session), &args)?;
        let trimmed = out.trim();
        if !trimmed.is_empty() && validate_pane_id(trimmed).is_ok() {
            Ok(Some(trimmed.to_owned()))
        } else {
            Ok(None)
        }
    }

    /// Moves focus between panes in `direction`.
    ///
    /// # Errors
    ///
    /// Returns validation, spawn, timeout, or command failure errors.
    pub fn move_focus(&self, session: &str, direction: FocusDirection) -> Result<(), BridgeError> {
        let args = Self::build_move_focus_args(session, direction)?;
        let _ = self.run_checked("move-focus", Some(session), &args)?;
        Ok(())
    }

    /// Closes the focused pane or a specific `pane_id`.
    ///
    /// # Errors
    ///
    /// Returns validation, spawn, timeout, or command failure errors.
    pub fn close_pane(&self, session: &str, pane_id: Option<&str>) -> Result<(), BridgeError> {
        let args = Self::build_close_pane_args(session, pane_id)?;
        let _ = self.run_checked("close-pane", Some(session), &args)?;
        Ok(())
    }

    /// Lists Zellij sessions via `zellij list-sessions --no-formatting`.
    ///
    /// Returns an empty vector when Zellij reports that no active sessions
    /// exist in the configured socket directory.
    ///
    /// # Errors
    ///
    /// Returns spawn, timeout, or unexpected command failure errors.
    pub fn list_sessions(&self) -> Result<Vec<SessionSummary>, BridgeError> {
        let args = Self::build_list_sessions_args();
        let captured = self.run_raw("list-sessions", None, &args)?;
        if captured.status.success() {
            return Ok(parse_list_sessions_output(&captured.stdout));
        }
        let lower_err = captured.stderr.to_ascii_lowercase();
        let lower_out = captured.stdout.to_ascii_lowercase();
        if lower_err.contains("no active zellij sessions")
            || lower_out.contains("no active zellij sessions")
            || lower_err.contains("no active session")
            || lower_out.contains("no active session")
        {
            return Ok(Vec::new());
        }
        Err(BridgeError::CommandFailed {
            exit_code: captured.status.code(),
            stderr: sanitize_title(&captured.stderr),
        })
    }

    /// Sends a structured `ourio.zellij.bridge.v1` command to the Zellij
    /// background bridge plugin over `zellij pipe --name ourio-bridge`.
    ///
    /// # Errors
    ///
    /// Returns validation, spawn, timeout, or command failure errors.
    pub fn send_pipe(&self, session: &str, op: &str, args: Value) -> Result<String, BridgeError> {
        let argv = Self::build_pipe_args(session, op, args)?;
        self.run_checked("pipe", Some(session), &argv)
    }

    /// Idempotent liveness probe checking whether `session` is currently
    /// running (present in `list-sessions` and not marked `EXITED`).
    ///
    /// # Errors
    ///
    /// Returns [`BridgeError::InvalidSessionName`] or errors from
    /// [`Self::list_sessions`].
    pub fn probe_session(&self, session: &str) -> Result<bool, BridgeError> {
        validate_session_name(session)?;
        let sessions = self.list_sessions()?;
        Ok(sessions.iter().any(|s| s.name == session && !s.is_exited))
    }

    fn run_checked(
        &self,
        op_label: &'static str,
        session: Option<&str>,
        args: &[OsString],
    ) -> Result<String, BridgeError> {
        let captured = self.run_raw(op_label, session, args)?;
        if captured.status.success() {
            return Ok(captured.stdout);
        }
        let sanitized_stderr = sanitize_title(&captured.stderr);
        if let Some(sess) = session {
            let lower = sanitized_stderr.to_ascii_lowercase();
            if lower.contains("no active session")
                || lower.contains("no active zellij sessions")
                || lower.contains("session not found")
                || (lower.contains("session ") && lower.contains(" not found"))
                || lower.contains("failed to connect")
            {
                return Err(BridgeError::SessionDisconnected {
                    session: sess.to_owned(),
                    reason: sanitized_stderr,
                });
            }
        }
        Err(BridgeError::CommandFailed {
            exit_code: captured.status.code(),
            stderr: sanitized_stderr,
        })
    }

    fn run_raw(
        &self,
        op_label: &'static str,
        session: Option<&str>,
        args: &[OsString],
    ) -> Result<CapturedOutput, BridgeError> {
        let validated_bin = validate_binary(&self.zellij_binary)?;
        tracing::debug!(
            op = op_label,
            has_session = session.is_some(),
            argc = args.len(),
            "executing Zellij bridge command"
        );

        let started = Instant::now();
        let deadline = started + self.timeout;
        let timeout_ms = u64::try_from(self.timeout.as_millis()).unwrap_or(u64::MAX);
        let mut child = loop {
            let mut cmd = Command::new(&validated_bin);
            cmd.args(args)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .process_group(0);
            if let Some(socket_dir) = &self.socket_dir {
                cmd.env("ZELLIJ_SOCKET_DIR", socket_dir);
            }
            if let Some(xdg_base) = &self.xdg_base_dir {
                cmd.env("XDG_CACHE_HOME", xdg_base.join("cache"))
                    .env("XDG_DATA_HOME", xdg_base.join("data"))
                    .env("XDG_CONFIG_HOME", xdg_base.join("config"))
                    .env("XDG_RUNTIME_DIR", xdg_base.join("runtime"));
            }
            match cmd.spawn() {
                Ok(child) => break child,
                Err(source)
                    if source.kind() == io::ErrorKind::ExecutableFileBusy
                        && Instant::now() < deadline =>
                {
                    thread::sleep(POLL_INTERVAL);
                }
                Err(source) => {
                    return Err(BridgeError::SpawnFailed {
                        binary: PathBuf::from(&validated_bin),
                        source,
                    });
                }
            }
        };

        let child_stdout = child.stdout.take();
        let child_stderr = child.stderr.take();
        let mut guard = ChildGuard::new(child);
        let pgid = guard.pgid();

        let stdout_rx = spawn_bounded_reader(child_stdout, MAX_STDOUT_BYTES, "ourio-zb-stdout")?;
        let stderr_rx = spawn_bounded_reader(child_stderr, MAX_STDERR_BYTES, "ourio-zb-stderr")?;

        loop {
            match guard.try_wait() {
                Ok(Some(status)) => {
                    let stdout_bytes = match recv_bounded_reader(stdout_rx, deadline) {
                        Ok(bytes) => bytes,
                        Err(mpsc::RecvTimeoutError::Timeout) => {
                            kill_process_group(pgid);
                            tracing::warn!(
                                op = op_label,
                                timeout_ms,
                                "Zellij bridge stdout capture timed out"
                            );
                            return Err(BridgeError::CommandTimedOut { timeout_ms });
                        }
                        Err(mpsc::RecvTimeoutError::Disconnected) => Vec::new(),
                    };
                    let stderr_bytes = match recv_bounded_reader(stderr_rx, deadline) {
                        Ok(bytes) => bytes,
                        Err(mpsc::RecvTimeoutError::Timeout) => {
                            kill_process_group(pgid);
                            tracing::warn!(
                                op = op_label,
                                timeout_ms,
                                "Zellij bridge stderr capture timed out"
                            );
                            return Err(BridgeError::CommandTimedOut { timeout_ms });
                        }
                        Err(mpsc::RecvTimeoutError::Disconnected) => Vec::new(),
                    };
                    let stdout = String::from_utf8_lossy(&stdout_bytes).into_owned();
                    let stderr = String::from_utf8_lossy(&stderr_bytes).into_owned();
                    tracing::debug!(
                        op = op_label,
                        exit_code = status.code(),
                        "Zellij bridge command completed"
                    );
                    return Ok(CapturedOutput {
                        stdout,
                        stderr,
                        status,
                    });
                }
                Ok(None) => {
                    let now = Instant::now();
                    if now >= deadline {
                        guard.kill_and_reap();
                        drop(stdout_rx);
                        drop(stderr_rx);
                        tracing::warn!(
                            op = op_label,
                            timeout_ms,
                            "Zellij bridge command timed out"
                        );
                        return Err(BridgeError::CommandTimedOut { timeout_ms });
                    }
                    thread::sleep(POLL_INTERVAL.min(deadline.saturating_duration_since(now)));
                }
                Err(source) => {
                    guard.kill_and_reap();
                    drop(stdout_rx);
                    drop(stderr_rx);
                    return Err(BridgeError::Io { source });
                }
            }
        }
    }
}

fn spawn_bounded_reader<R: Read + Send + 'static>(
    stream: Option<R>,
    max_bytes: u64,
    thread_name: &'static str,
) -> Result<Option<mpsc::Receiver<Vec<u8>>>, BridgeError> {
    let Some(reader) = stream else {
        return Ok(None);
    };
    let (tx, rx) = mpsc::sync_channel(1);
    thread::Builder::new()
        .name(thread_name.to_owned())
        .spawn(move || {
            let mut buf = Vec::new();
            let _ = reader.take(max_bytes).read_to_end(&mut buf);
            let _ = tx.send(buf);
        })
        .map_err(|source| BridgeError::Io { source })?;
    Ok(Some(rx))
}

fn recv_bounded_reader(
    rx: Option<mpsc::Receiver<Vec<u8>>>,
    deadline: Instant,
) -> Result<Vec<u8>, mpsc::RecvTimeoutError> {
    let Some(rx) = rx else {
        return Ok(Vec::new());
    };
    let remaining = deadline.saturating_duration_since(Instant::now());
    rx.recv_timeout(remaining)
}

#[cfg(test)]
mod tests {
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use std::path::PathBuf;
    use std::process::{Command, Stdio};

    use super::ChildGuard;

    #[test]
    fn child_guard_kills_and_reaps_child_on_unwind() {
        let child = Command::new("sleep")
            .arg("60")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn sleep");
        let pid = child.id();
        let proc_dir = PathBuf::from(format!("/proc/{pid}"));
        assert!(proc_dir.exists(), "expected child {pid} in /proc");

        let res = catch_unwind(AssertUnwindSafe(move || {
            let _guard = ChildGuard::new(child);
            panic!("simulated unwind");
        }));
        assert!(res.is_err());
        assert!(
            !proc_dir.exists(),
            "expected ChildGuard to kill and reap child {pid} on unwind"
        );
    }
}
