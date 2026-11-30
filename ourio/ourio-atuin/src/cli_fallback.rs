//! Safe `argv`-only CLI fallback (`atuin search --format`) used when
//! [`crate::schema::inspect_history_db`] detects schema skew (OD-3 Option C).
//!
//! Never invokes a shell; separates fields with ASCII Unit Separator (`0x1f`)
//! and records with ASCII Record Separator (`0x1e`), bounds both stdout bytes
//! and wall-clock execution time, and kills/reaps the child on overflow or timeout.

use std::ffi::OsString;
use std::fmt;
use std::io::Read;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use crate::error::AtuinError;

/// ASCII Unit Separator (`0x1f`) used between fields in `--format`.
pub const FIELD_SEPARATOR: char = '\x1f';

/// ASCII Record Separator (`0x1e`) used to terminate each record in `--format`.
pub const RECORD_SEPARATOR: char = '\x1e';

/// Format string passed to `atuin search --format`.
pub const CLI_SEARCH_FORMAT: &str =
    "{time}\x1f{duration}\x1f{exit}\x1f{directory}\x1f{command}\x1e";

const DEFAULT_TIMEOUT: Duration = Duration::from_secs(5);
const DEFAULT_MAX_STDOUT_BYTES: usize = 4 * 1024 * 1024;
const DEFAULT_LIMIT: usize = 200;
const SPAWN_BUSY_RETRY_DELAY: Duration = Duration::from_millis(5);
const MAX_SPAWN_BUSY_ATTEMPTS: usize = 20;

/// Configuration for [`CliAtuinFallback`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliFallbackConfig {
    /// Path or program name of the `atuin` binary (invoked directly via `argv`, never a shell).
    pub binary: PathBuf,
    /// Maximum wall-clock execution time before the child process is killed and reaped.
    pub timeout: Duration,
    /// Maximum number of stdout bytes accepted from the child process before killing it.
    pub max_stdout_bytes: usize,
}

impl Default for CliFallbackConfig {
    fn default() -> Self {
        Self {
            binary: PathBuf::from("atuin"),
            timeout: DEFAULT_TIMEOUT,
            max_stdout_bytes: DEFAULT_MAX_STDOUT_BYTES,
        }
    }
}

/// A single history entry parsed from `atuin search --format` fallback output.
///
/// Its [`fmt::Debug`] implementation redacts [`Self::command`] so command text
/// and secrets cannot leak into debug logs.
#[derive(Clone, PartialEq, Eq)]
pub struct CliHistoryEntry {
    /// Formatted timestamp string emitted by `{time}`.
    pub time: String,
    /// Formatted duration string emitted by `{duration}`.
    pub duration: String,
    /// Exit code parsed from `{exit}` (if numeric).
    pub exit: Option<i64>,
    /// Working directory emitted by `{directory}`.
    pub directory: String,
    /// Command text emitted by `{command}`. Never logged by this crate.
    pub command: String,
}

impl fmt::Debug for CliHistoryEntry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CliHistoryEntry")
            .field("time", &self.time)
            .field("duration", &self.duration)
            .field("exit", &self.exit)
            .field("directory", &self.directory)
            .field("command", &"<redacted>")
            .finish()
    }
}

/// Safe `argv`-only fallback client invoking `atuin search --format ...` when
/// the embedded SQLite reader fails closed with [`AtuinError::SchemaSkew`].
#[derive(Debug, Clone)]
pub struct CliAtuinFallback {
    config: CliFallbackConfig,
}

impl CliAtuinFallback {
    /// Create a CLI fallback client with the supplied [`CliFallbackConfig`].
    #[must_use]
    pub const fn new(config: CliFallbackConfig) -> Self {
        Self { config }
    }

    /// Execute `atuin search --format` with bounded stdout and wall-clock timeout.
    ///
    /// Passes `--` before any `query` argument so queries starting with `-` are
    /// never interpreted as CLI flags. Never logs `query` or returned commands.
    ///
    /// # Errors
    ///
    /// Returns [`AtuinError::CliFallback`] if spawning fails, the process times
    /// out, stdout exceeds `max_stdout_bytes`, the exit code is non-zero, or
    /// the delimited output is malformed.
    pub fn search(
        &self,
        query: Option<&str>,
        cwd: Option<&str>,
        limit: usize,
    ) -> Result<Vec<CliHistoryEntry>, AtuinError> {
        let effective_limit = if limit == 0 { DEFAULT_LIMIT } else { limit };

        let mut cmd = Command::new(&self.config.binary);
        cmd.arg("search")
            .arg("--format")
            .arg(CLI_SEARCH_FORMAT)
            .arg("--limit")
            .arg(effective_limit.to_string())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());

        if let Some(dir) = cwd
            && !dir.is_empty()
        {
            let mut cwd_arg = OsString::from("--cwd=");
            cwd_arg.push(dir);
            cmd.arg(cwd_arg);
        }

        if let Some(q) = query
            && !q.is_empty()
        {
            cmd.arg("--").arg(q);
        }

        let started = Instant::now();
        let mut child = {
            let mut attempt = 0_usize;
            loop {
                match cmd.spawn() {
                    Ok(child) => break child,
                    Err(err)
                        if err.kind() == std::io::ErrorKind::ExecutableFileBusy
                            && attempt < MAX_SPAWN_BUSY_ATTEMPTS
                            && started.elapsed() < self.config.timeout =>
                    {
                        attempt = attempt.saturating_add(1);
                        thread::sleep(SPAWN_BUSY_RETRY_DELAY);
                    }
                    Err(err) => {
                        return Err(AtuinError::CliFallback {
                            reason: format!("failed to spawn atuin binary: {err}"),
                        });
                    }
                }
            }
        };

        let Some(stdout) = child.stdout.take() else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(AtuinError::CliFallback {
                reason: "failed to capture child stdout".to_owned(),
            });
        };

        let max_bytes = self.config.max_stdout_bytes;
        let (tx, rx) = mpsc::channel();
        let reader_thread = thread::spawn(move || {
            let res = read_bounded(stdout, max_bytes);
            let _ = tx.send(res);
        });

        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) => {
                    if let Ok(Err(overflow_or_io)) = rx.try_recv() {
                        let _ = child.kill();
                        let _ = child.wait();
                        return Err(overflow_or_io);
                    }
                    if started.elapsed() >= self.config.timeout {
                        let _ = child.kill();
                        let _ = child.wait();
                        return Err(AtuinError::CliFallback {
                            reason: "atuin search timed out".to_owned(),
                        });
                    }
                    thread::sleep(Duration::from_millis(10));
                }
                Err(err) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(AtuinError::CliFallback {
                        reason: format!("failed waiting on atuin child: {err}"),
                    });
                }
            }
        };

        let _ = reader_thread.join();
        let raw_stdout = rx.recv().map_err(|_| AtuinError::CliFallback {
            reason: "stdout reader channel closed unexpectedly".to_owned(),
        })??;

        if !status.success() {
            return Err(AtuinError::CliFallback {
                reason: format!("atuin search exited with status {status}"),
            });
        }

        let text = String::from_utf8(raw_stdout).map_err(|_| AtuinError::CliFallback {
            reason: "atuin search emitted non-UTF-8 stdout".to_owned(),
        })?;

        let entries = parse_delimited_records(&text)?;
        tracing::debug!(
            result_count = entries.len(),
            "completed atuin CLI fallback search"
        );
        Ok(entries)
    }
}

fn read_bounded<R: Read>(mut reader: R, max_bytes: usize) -> Result<Vec<u8>, AtuinError> {
    let mut buf = Vec::new();
    let mut chunk = [0_u8; 8192];
    loop {
        let n = reader
            .read(&mut chunk)
            .map_err(|err| AtuinError::CliFallback {
                reason: format!("failed reading child stdout: {err}"),
            })?;
        if n == 0 {
            break;
        }
        if buf.len().saturating_add(n) > max_bytes {
            return Err(AtuinError::CliFallback {
                reason: format!("atuin search stdout exceeded {max_bytes} byte limit"),
            });
        }
        if let Some(slice) = chunk.get(..n) {
            buf.extend_from_slice(slice);
        }
    }
    Ok(buf)
}

fn parse_delimited_records(raw: &str) -> Result<Vec<CliHistoryEntry>, AtuinError> {
    let mut entries = Vec::new();
    for record in raw.split(RECORD_SEPARATOR) {
        let trimmed = record.strip_prefix('\n').unwrap_or(record);
        if trimmed.is_empty() {
            continue;
        }
        let mut fields = trimmed.splitn(5, FIELD_SEPARATOR);
        let (Some(time), Some(duration), Some(exit_raw), Some(directory), Some(command)) = (
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
        ) else {
            return Err(AtuinError::CliFallback {
                reason: "malformed delimited record from atuin search".to_owned(),
            });
        };
        entries.push(CliHistoryEntry {
            time: time.to_owned(),
            duration: duration.to_owned(),
            exit: exit_raw.trim().parse::<i64>().ok(),
            directory: directory.to_owned(),
            command: command.to_owned(),
        });
    }
    Ok(entries)
}
