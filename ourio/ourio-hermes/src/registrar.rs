//! Argv-only Zellij `set-resurrect-command` registrar with bounded timeout.

use std::ffi::OsString;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use crate::command::{ResumeCommand, validate_binary, validate_cwd};
use crate::error::HermesRecoveryError;

/// Default timeout for a `zellij action set-resurrect-command` invocation.
pub const DEFAULT_REGISTRAR_TIMEOUT: Duration = Duration::from_secs(5);

/// Zellij CLI action subcommand used to register pane resurrection commands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZellijResurrectionSubcommand {
    /// Stock Zellij `v0.46.1` subcommand name (`set-resurrect-command`).
    SetResurrectCommand,
}

impl ZellijResurrectionSubcommand {
    /// Returns the exact CLI action subcommand token passed to `zellij action`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SetResurrectCommand => "set-resurrect-command",
        }
    }
}

/// Maximum stderr bytes retained when reporting a failed Zellij invocation.
const MAX_STDERR_BYTES: u64 = 4096;

/// Poll interval while waiting for the child process to exit.
const POLL_INTERVAL: Duration = Duration::from_millis(15);

/// RAII guard that ensures a spawned child process is killed and reaped on
/// drop, early return, or unwind unless disarmed after `try_wait` observes exit.
struct ChildGuard {
    child: Option<Child>,
}

impl ChildGuard {
    fn new(child: Child) -> Self {
        Self { child: Some(child) }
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

/// Invokes `zellij action set-resurrect-command` strictly via argv (never via a
/// shell) with a bounded execution timeout.
///
/// # Examples
///
/// ```
/// use std::time::Duration;
/// use ourio_hermes::ZellijResurrectionRegistrar;
///
/// let registrar = ZellijResurrectionRegistrar::try_new("zellij")
///     .expect("valid zellij binary")
///     .with_timeout(Duration::from_secs(3))
///     .with_pane_id("terminal_1")
///     .expect("valid pane id");
/// assert_eq!(registrar.pane_id(), Some("terminal_1"));
/// ```
#[derive(Debug, Clone)]
pub struct ZellijResurrectionRegistrar {
    zellij_binary: PathBuf,
    subcommand: ZellijResurrectionSubcommand,
    session_name: Option<String>,
    pane_id: Option<String>,
    socket_dir: Option<PathBuf>,
    timeout: Duration,
}

impl ZellijResurrectionRegistrar {
    /// Creates a new registrar targeting the given `zellij` binary path or name.
    ///
    /// Uses stock Zellij `v0.46.1` [`ZellijResurrectionSubcommand::SetResurrectCommand`].
    ///
    /// Binary validation is also enforced when [`Self::register`],
    /// [`Self::register_argv`], or [`Self::clear`] is called. Prefer
    /// [`Self::try_new`] or [`Self::for_zellij_v0_46`] to validate eagerly.
    #[must_use]
    pub fn new(zellij_binary: impl AsRef<Path>) -> Self {
        Self {
            zellij_binary: zellij_binary.as_ref().to_path_buf(),
            subcommand: ZellijResurrectionSubcommand::SetResurrectCommand,
            session_name: None,
            pane_id: None,
            socket_dir: None,
            timeout: DEFAULT_REGISTRAR_TIMEOUT,
        }
    }

    /// Creates a new registrar after validating the `zellij` binary path or name.
    ///
    /// # Errors
    ///
    /// Returns [`HermesRecoveryError::InvalidBinary`] if `zellij_binary` is not
    /// valid UTF-8 or fails strict binary validation (bare name or absolute path
    /// without `.`/`..`, control characters, or shell metacharacters).
    pub fn try_new(zellij_binary: impl AsRef<Path>) -> Result<Self, HermesRecoveryError> {
        let validated = validate_zellij_binary(zellij_binary.as_ref())?;
        Ok(Self::new(validated))
    }

    /// Creates a validated registrar configured for stock Zellij `v0.46.1`
    /// `action set-resurrect-command`.
    ///
    /// # Errors
    ///
    /// Returns [`HermesRecoveryError::InvalidBinary`] if `zellij_binary` fails
    /// strict binary validation.
    pub fn for_zellij_v0_46(
        zellij_binary: impl AsRef<Path>,
    ) -> Result<Self, HermesRecoveryError> {
        Ok(Self::try_new(zellij_binary)?
            .with_subcommand(ZellijResurrectionSubcommand::SetResurrectCommand))
    }

    /// Sets an explicit `ZELLIJ_SOCKET_DIR` environment variable on the spawned
    /// `zellij` child process (for isolated or disposable sessions).
    ///
    /// # Errors
    ///
    /// Returns [`HermesRecoveryError::InvalidCwd`] if `dir` fails strict
    /// absolute path validation.
    pub fn with_socket_dir(
        mut self,
        dir: impl AsRef<Path>,
    ) -> Result<Self, HermesRecoveryError> {
        let validated = validate_cwd(dir.as_ref())?;
        self.socket_dir = Some(validated);
        Ok(self)
    }

    /// Overrides the Zellij action subcommand used for registration and clearing.
    #[must_use]
    pub const fn with_subcommand(
        mut self,
        subcommand: ZellijResurrectionSubcommand,
    ) -> Self {
        self.subcommand = subcommand;
        self
    }

    /// Returns the configured Zellij action subcommand.
    #[must_use]
    pub const fn subcommand(&self) -> ZellijResurrectionSubcommand {
        self.subcommand
    }

    /// Sets an explicit `--session=<name>` flag on the `zellij` invocation.
    ///
    /// # Errors
    ///
    /// Returns [`HermesRecoveryError::InvalidSessionName`] if `name` is empty,
    /// `.`, `..`, starts with `-`, or contains control characters or path
    /// separators.
    pub fn with_session_name(
        mut self,
        name: impl AsRef<str>,
    ) -> Result<Self, HermesRecoveryError> {
        let s = name.as_ref();
        if s.is_empty() || s.len() > 128 {
            return Err(HermesRecoveryError::InvalidSessionName {
                reason: "session name must be 1..=128 bytes",
            });
        }
        if s == "." || s == ".." {
            return Err(HermesRecoveryError::InvalidSessionName {
                reason: "session name must not be '.' or '..'",
            });
        }
        if s.starts_with('-') {
            return Err(HermesRecoveryError::InvalidSessionName {
                reason: "session name must not start with '-'",
            });
        }
        if s.chars().any(|c| c.is_control() || matches!(c, '/' | '\\')) {
            return Err(HermesRecoveryError::InvalidSessionName {
                reason: "session name must not contain control characters or path separators",
            });
        }
        self.session_name = Some(s.to_owned());
        Ok(self)
    }

    /// Sets an explicit `--pane-id=<id>` flag (either `<digits>` or `terminal_<digits>`).
    ///
    /// When omitted, Zellij defaults to `$ZELLIJ_PANE_ID`.
    ///
    /// # Errors
    ///
    /// Returns [`HermesRecoveryError::InvalidPaneId`] if `pane_id` does not match
    /// `<digits>` or `terminal_<digits>`.
    pub fn with_pane_id(
        mut self,
        pane_id: impl AsRef<str>,
    ) -> Result<Self, HermesRecoveryError> {
        validate_pane_id(pane_id.as_ref())?;
        self.pane_id = Some(pane_id.as_ref().to_owned());
        Ok(self)
    }

    /// Overrides the child process timeout.
    #[must_use]
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Returns the configured pane ID, if any.
    #[must_use]
    pub fn pane_id(&self) -> Option<&str> {
        self.pane_id.as_deref()
    }

    /// Registers `cmd` as the pane's resurrection command in Zellij via
    /// `zellij [--session=<name>] action <subcommand> [--pane-id=<id>] --cwd=<cwd> -- <argv...>`.
    ///
    /// # Errors
    ///
    /// Returns [`HermesRecoveryError::InvalidBinary`],
    /// [`HermesRecoveryError::RegistrarSpawnFailed`],
    /// [`HermesRecoveryError::RegistrarTimedOut`], or
    /// [`HermesRecoveryError::RegistrarFailed`] on failure.
    pub fn register(&self, cmd: &ResumeCommand) -> Result<(), HermesRecoveryError> {
        let mut args = self.base_args();
        let mut cwd_flag = OsString::from("--cwd=");
        cwd_flag.push(cmd.cwd().as_os_str());
        args.push(cwd_flag);
        args.push(OsString::from("--"));
        args.extend(cmd.argv().into_iter().map(OsString::from));
        tracing::debug!(
            subcommand = self.subcommand.as_str(),
            has_pane_id = self.pane_id.is_some(),
            argc = cmd.argv().len(),
            "registering Hermes resurrection command via Zellij"
        );
        self.run_zellij(&args)
    }

    /// Registers an arbitrary validated command strictly via argv (zero shell
    /// interpolation) for a pane's resurrection command.
    ///
    /// Validates `cwd` via strict CWD checks, `argv[0]` via strict binary checks,
    /// and ensures no argument contains control characters or NUL bytes.
    ///
    /// # Errors
    ///
    /// Returns [`HermesRecoveryError::InvalidArgv`],
    /// [`HermesRecoveryError::InvalidBinary`], [`HermesRecoveryError::InvalidCwd`],
    /// [`HermesRecoveryError::RegistrarSpawnFailed`],
    /// [`HermesRecoveryError::RegistrarTimedOut`], or
    /// [`HermesRecoveryError::RegistrarFailed`] on failure.
    pub fn register_argv(
        &self,
        cwd: &Path,
        argv: &[String],
    ) -> Result<(), HermesRecoveryError> {
        let Some((program, rest)) = argv.split_first() else {
            return Err(HermesRecoveryError::InvalidArgv {
                reason: "argv must contain at least one program element",
            });
        };
        let validated_program = validate_binary(program)?;
        for arg in rest {
            if arg.chars().any(char::is_control) {
                return Err(HermesRecoveryError::InvalidArgv {
                    reason: "argv elements must not contain control characters or NUL",
                });
            }
        }
        let validated_cwd = validate_cwd(cwd)?;

        let mut args = self.base_args();
        let mut cwd_flag = OsString::from("--cwd=");
        cwd_flag.push(validated_cwd.as_os_str());
        args.push(cwd_flag);
        args.push(OsString::from("--"));
        args.push(OsString::from(validated_program));
        args.extend(rest.iter().map(OsString::from));
        tracing::debug!(
            subcommand = self.subcommand.as_str(),
            has_pane_id = self.pane_id.is_some(),
            argc = argv.len(),
            "registering argv resurrection command via Zellij"
        );
        self.run_zellij(&args)
    }

    /// Clears a previously registered resurrection command via
    /// `zellij [--session=<name>] action <subcommand> [--pane-id=<id>] --clear`.
    ///
    /// # Errors
    ///
    /// Returns [`HermesRecoveryError::InvalidBinary`],
    /// [`HermesRecoveryError::RegistrarSpawnFailed`],
    /// [`HermesRecoveryError::RegistrarTimedOut`], or
    /// [`HermesRecoveryError::RegistrarFailed`] on failure.
    pub fn clear(&self) -> Result<(), HermesRecoveryError> {
        let mut args = self.base_args();
        args.push(OsString::from("--clear"));
        tracing::debug!(
            subcommand = self.subcommand.as_str(),
            has_pane_id = self.pane_id.is_some(),
            "clearing Zellij resurrection command"
        );
        self.run_zellij(&args)
    }

    fn base_args(&self) -> Vec<OsString> {
        let mut args = Vec::with_capacity(8);
        if let Some(session) = &self.session_name {
            args.push(OsString::from(format!("--session={session}")));
        }
        args.push(OsString::from("action"));
        args.push(OsString::from(self.subcommand.as_str()));
        if let Some(pane_id) = &self.pane_id {
            args.push(OsString::from(format!("--pane-id={pane_id}")));
        }
        args
    }

    fn run_zellij(&self, args: &[OsString]) -> Result<(), HermesRecoveryError> {
        let validated_bin = validate_zellij_binary(&self.zellij_binary)?;

        let started = Instant::now();
        let mut child = loop {
            let mut cmd = Command::new(&validated_bin);
            cmd.args(args)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::piped());
            if let Some(socket_dir) = &self.socket_dir {
                cmd.env("ZELLIJ_SOCKET_DIR", socket_dir);
            }
            match cmd.spawn() {
                Ok(child) => break child,
                Err(source)
                    if source.kind() == io::ErrorKind::ExecutableFileBusy
                        && started.elapsed() < self.timeout =>
                {
                    thread::sleep(POLL_INTERVAL);
                }
                Err(source) => {
                    return Err(HermesRecoveryError::RegistrarSpawnFailed {
                        binary: PathBuf::from(&validated_bin),
                        source,
                    });
                }
            }
        };

        // Take stderr and arm ChildGuard immediately so any subsequent error or
        // unwind (including stderr drain thread creation failure) kills and reaps
        // the child process.
        let child_stderr = child.stderr.take();
        let mut guard = ChildGuard::new(child);

        // Drain stderr concurrently so a child writing > pipe buffer never deadlocks.
        let stderr_handle = match child_stderr {
            Some(mut stderr) => Some(
                thread::Builder::new()
                    .name("ourio-hermes-stderr".to_owned())
                    .spawn(move || {
                        let mut buf = Vec::new();
                        let _ =
                            (&mut stderr).take(MAX_STDERR_BYTES).read_to_end(&mut buf);
                        let _ = io::copy(&mut stderr, &mut io::sink());
                        buf
                    })
                    .map_err(|source| HermesRecoveryError::Io { path: None, source })?,
            ),
            None => None,
        };
        loop {
            match guard.try_wait() {
                Ok(Some(status)) => {
                    let stderr_buf = join_stderr(stderr_handle);
                    if status.success() {
                        return Ok(());
                    }
                    let stderr = String::from_utf8_lossy(&stderr_buf).trim().to_owned();
                    return Err(HermesRecoveryError::RegistrarFailed {
                        exit_code: status.code(),
                        stderr,
                    });
                }
                Ok(None) => {
                    if started.elapsed() >= self.timeout {
                        guard.kill_and_reap();
                        // Do not block on `stderr_handle.join()` after a timeout:
                        // a grandchild process may still hold the inherited stderr
                        // pipe open. Dropping the handle detaches the drain thread
                        // so the timeout error returns immediately.
                        drop(stderr_handle);
                        let timeout_ms =
                            u64::try_from(self.timeout.as_millis()).unwrap_or(u64::MAX);
                        return Err(HermesRecoveryError::RegistrarTimedOut {
                            timeout_ms,
                        });
                    }
                    thread::sleep(POLL_INTERVAL);
                }
                Err(source) => {
                    guard.kill_and_reap();
                    drop(stderr_handle);
                    return Err(HermesRecoveryError::Io { path: None, source });
                }
            }
        }
    }
}

fn join_stderr(handle: Option<thread::JoinHandle<Vec<u8>>>) -> Vec<u8> {
    handle.and_then(|h| h.join().ok()).unwrap_or_default()
}

fn validate_zellij_binary(binary: &Path) -> Result<String, HermesRecoveryError> {
    let Some(s) = binary.to_str() else {
        return Err(HermesRecoveryError::InvalidBinary {
            reason: "binary must be valid UTF-8",
        });
    };
    validate_binary(s)
}

/// Validates a Zellij terminal pane identifier (`<digits>` or `terminal_<digits>`).
pub(crate) fn validate_pane_id(raw: &str) -> Result<(), HermesRecoveryError> {
    let digits = raw.strip_prefix("terminal_").unwrap_or(raw);
    if digits.is_empty()
        || digits.len() > 20
        || !digits.bytes().all(|b| b.is_ascii_digit())
    {
        return Err(HermesRecoveryError::InvalidPaneId {
            reason: "pane id must be '<digits>' or 'terminal_<digits>'",
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use std::path::PathBuf;
    use std::process::{Command, Stdio};

    use super::ChildGuard;

    #[test]
    fn child_guard_kills_and_reaps_sleeping_child_on_unwind() {
        let child = Command::new("sleep")
            .arg("60")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn sleep");
        let pid = child.id();
        let proc_dir = PathBuf::from(format!("/proc/{pid}"));
        assert!(
            proc_dir.exists(),
            "expected spawned child {pid} to exist in /proc"
        );

        let unwind_res = catch_unwind(AssertUnwindSafe(move || {
            let _guard = ChildGuard::new(child);
            panic!("simulated unwind while holding ChildGuard");
        }));
        assert!(unwind_res.is_err(), "expected panic to be caught");
        assert!(
            !proc_dir.exists(),
            "expected ChildGuard drop on unwind to kill and reap child {pid}"
        );
    }
}
