//! Unix domain socket listener, `SO_PEERCRED` verification, and connection lifecycle.

use std::fmt;
use std::fs;
use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};
use std::os::unix::net::UnixListener as StdUnixListener;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use rustix::fs::{FileType, Mode, fchmod, fstat};
use rustix::net::{
    AddressFamily, SocketAddrUnix, SocketFlags, SocketType, bind as rustix_bind,
    listen as rustix_listen, socket_with,
};
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{Semaphore, watch};
use tokio::task::{JoinHandle, JoinSet};
use tokio::time::{Instant, timeout};
use zeroize::Zeroizing;

use crate::auth::SessionTokens;
use crate::backend::AutomationBackend;
use crate::config::{
    AutomationConfig, MIN_MAX_CONNECTIONS, MIN_MAX_FRAME_BYTES, prepare_socket_path,
    validate_config,
};
use crate::dispatch::dispatch_frame;
use crate::error::AutomationError;
use crate::protocol::{ERR_INVALID_REQUEST, RpcResponse};

const MAX_UNAUTH_BLANK_LINES: u8 = 4;

/// Returns the effective UID of the current process.
#[must_use]
pub fn current_euid() -> u32 {
    rustix::process::geteuid().as_raw()
}

/// Verifies that a connecting peer's UID matches `expected_uid`.
///
/// ```
/// use ourio_automation::verify_peer_uid;
///
/// assert!(verify_peer_uid(1000, 1000).is_ok());
/// assert!(verify_peer_uid(1001, 1000).is_err());
/// ```
pub fn verify_peer_uid(peer_uid: u32, expected_uid: u32) -> Result<(), AutomationError> {
    if peer_uid == expected_uid {
        Ok(())
    } else {
        Err(AutomationError::PeerUidMismatch {
            expected: expected_uid,
            actual: peer_uid,
        })
    }
}

/// RAII guard that removes the bound Unix domain socket file only if its `(dev, ino)`
/// still matches the socket bound by this server.
struct SocketGuard {
    path: PathBuf,
    dev: u64,
    ino: u64,
}

impl Drop for SocketGuard {
    fn drop(&mut self) {
        if let Ok(meta) = fs::symlink_metadata(&self.path)
            && !meta.file_type().is_symlink()
            && meta.file_type().is_socket()
            && meta.dev() == self.dev
            && meta.ino() == self.ino
        {
            let _ = fs::remove_file(&self.path);
        }
    }
}

/// RAII guard that unlinks a newly bound Unix socket path if an error or unwind
/// occurs before [`SocketGuard`] takes ownership with `(dev, ino)`.
struct BindRollbackGuard {
    path: PathBuf,
    armed: bool,
}

impl BindRollbackGuard {
    fn into_socket_guard(mut self, dev: u64, ino: u64) -> SocketGuard {
        self.armed = false;
        SocketGuard {
            path: std::mem::take(&mut self.path),
            dev,
            ino,
        }
    }
}

impl Drop for BindRollbackGuard {
    fn drop(&mut self) {
        if self.armed
            && let Ok(meta) = fs::symlink_metadata(&self.path)
            && !meta.file_type().is_symlink()
            && meta.file_type().is_socket()
        {
            let _ = fs::remove_file(&self.path);
        }
    }
}

pub(crate) struct ServerContext {
    pub(crate) backend: Arc<dyn AutomationBackend>,
    pub(crate) tokens: SessionTokens,
    pub(crate) allow_control: bool,
    pub(crate) expected_uid: u32,
    pub(crate) max_frame_bytes: usize,
    pub(crate) io_timeout: Duration,
}

/// Opt-in Unix domain socket JSON-RPC 2.0 automation server.
pub struct AutomationServer {
    listener: StdUnixListener,
    socket_guard: SocketGuard,
    ctx: Arc<ServerContext>,
    max_connections: usize,
}

impl fmt::Debug for AutomationServer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AutomationServer")
            .field("socket_path", &self.socket_guard.path)
            .field("allow_control", &self.ctx.allow_control)
            .field("tokens", &self.ctx.tokens)
            .finish()
    }
}

impl AutomationServer {
    /// Binds the automation Unix domain socket inside `<runtime_dir>/ourio/ctl-<pid>.sock`.
    ///
    /// Returns [`AutomationError::Disabled`] without touching the filesystem when
    /// `config.enabled` is `false`.
    pub fn bind(
        config: AutomationConfig,
        backend: Arc<dyn AutomationBackend>,
    ) -> Result<Self, AutomationError> {
        if !config.enabled {
            return Err(AutomationError::Disabled);
        }
        validate_config(&config)?;

        let expected_uid = current_euid();
        let socket_path = prepare_socket_path(&config, expected_uid)?;
        let (listener, socket_guard) = bind_private_socket(socket_path, expected_uid)?;

        let tokens = SessionTokens::generate(config.allow_control)?;
        let ctx = Arc::new(ServerContext {
            backend,
            tokens,
            allow_control: config.allow_control,
            expected_uid,
            max_frame_bytes: config.max_frame_bytes.max(MIN_MAX_FRAME_BYTES),
            io_timeout: config.io_timeout,
        });

        Ok(Self {
            listener,
            socket_guard,
            ctx,
            max_connections: config.max_connections.max(MIN_MAX_CONNECTIONS),
        })
    }

    /// Returns the filesystem path of the bound Unix domain socket.
    #[must_use]
    pub fn socket_path(&self) -> &Path {
        &self.socket_guard.path
    }

    /// Returns the per-session capability tokens for this server.
    #[must_use]
    pub fn tokens(&self) -> &SessionTokens {
        &self.ctx.tokens
    }

    /// Spawns the accept loop on the current Tokio runtime and returns a handle for shutdown.
    #[must_use]
    pub fn spawn(self) -> AutomationHandle {
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let socket_guard = self.socket_guard;
        let ctx = self.ctx;
        let listener = self.listener;
        let permits = Arc::new(Semaphore::new(self.max_connections));

        let task = tokio::spawn(run_accept_loop(listener, ctx.clone(), permits, shutdown_rx));

        AutomationHandle {
            socket_guard,
            ctx,
            shutdown_tx,
            task: Some(task),
        }
    }
}

fn bind_private_socket(
    socket_path: PathBuf,
    expected_uid: u32,
) -> Result<(StdUnixListener, SocketGuard), AutomationError> {
    let sock_fd = socket_with(
        AddressFamily::UNIX,
        SocketType::STREAM,
        SocketFlags::CLOEXEC | SocketFlags::NONBLOCK,
        None,
    )
    .map_err(|err| AutomationError::Io(err.into()))?;

    fchmod(&sock_fd, Mode::from_raw_mode(0o600)).map_err(|err| AutomationError::Io(err.into()))?;

    let addr = SocketAddrUnix::new(&socket_path).map_err(|err| {
        AutomationError::InvalidRuntimeDir(format!("invalid Unix socket path: {err}"))
    })?;
    rustix_bind(&sock_fd, &addr).map_err(|err| AutomationError::Io(err.into()))?;
    let rollback = BindRollbackGuard {
        path: socket_path,
        armed: true,
    };

    rustix_listen(&sock_fd, 128).map_err(|err| AutomationError::Io(err.into()))?;

    let fd_stat = fstat(&sock_fd).map_err(|err| AutomationError::Io(err.into()))?;
    if FileType::from_raw_mode(fd_stat.st_mode) != FileType::Socket
        || fd_stat.st_uid != expected_uid
        || (fd_stat.st_mode & 0o777) != 0o600
    {
        return Err(AutomationError::InvalidRuntimeDir(
            "failed to verify bound automation socket descriptor".to_owned(),
        ));
    }

    let sock_meta = fs::symlink_metadata(&rollback.path)?;
    if sock_meta.file_type().is_symlink()
        || !sock_meta.file_type().is_socket()
        || sock_meta.uid() != expected_uid
        || (sock_meta.permissions().mode() & 0o777) != 0o600
    {
        return Err(AutomationError::InvalidRuntimeDir(
            "failed to enforce 0600 permissions on automation socket".to_owned(),
        ));
    }

    let std_listener = StdUnixListener::from(sock_fd);
    let guard = rollback.into_socket_guard(sock_meta.dev(), sock_meta.ino());
    Ok((std_listener, guard))
}

/// Handle to a running [`AutomationServer`] spawned on a Tokio runtime.
///
/// Dropping this handle signals shutdown, aborts active connections, and removes
/// the Unix socket file via RAII.
pub struct AutomationHandle {
    socket_guard: SocketGuard,
    ctx: Arc<ServerContext>,
    shutdown_tx: watch::Sender<bool>,
    task: Option<JoinHandle<()>>,
}

impl AutomationHandle {
    /// Returns the filesystem path of the bound Unix domain socket.
    #[must_use]
    pub fn socket_path(&self) -> &Path {
        &self.socket_guard.path
    }

    /// Returns the per-session capability tokens for this server.
    #[must_use]
    pub fn tokens(&self) -> &SessionTokens {
        &self.ctx.tokens
    }

    /// Gracefully stops the accept loop, drains/aborts active connections, and removes the socket.
    pub async fn shutdown(mut self) {
        let _ = self.shutdown_tx.send(true);
        if let Some(task) = self.task.take() {
            let _ = task.await;
        }
    }
}

impl Drop for AutomationHandle {
    fn drop(&mut self) {
        let _ = self.shutdown_tx.send(true);
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }
}

impl fmt::Debug for AutomationHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AutomationHandle")
            .field("socket_path", &self.socket_guard.path)
            .field("allow_control", &self.ctx.allow_control)
            .field("tokens", &self.ctx.tokens)
            .finish()
    }
}

async fn run_accept_loop(
    std_listener: StdUnixListener,
    ctx: Arc<ServerContext>,
    permits: Arc<Semaphore>,
    mut shutdown_rx: watch::Receiver<bool>,
) {
    let listener = match UnixListener::from_std(std_listener) {
        Ok(listener) => listener,
        Err(_) => {
            tracing::warn!(
                method = "accept",
                scope = "none",
                outcome = "listener_init_error"
            );
            return;
        }
    };
    let mut connections: JoinSet<()> = JoinSet::new();

    loop {
        tokio::select! {
            changed = shutdown_rx.changed() => {
                if changed.is_err() || *shutdown_rx.borrow() {
                    break;
                }
            }
            Some(_) = connections.join_next(), if !connections.is_empty() => {}
            accepted = listener.accept() => {
                while connections.try_join_next().is_some() {}
                match accepted {
                    Ok((stream, _addr)) => {
                        let Ok(permit) = permits.clone().try_acquire_owned() else {
                            tracing::warn!(
                                method = "connect",
                                scope = "none",
                                outcome = "connection_limit"
                            );
                            continue;
                        };
                        let conn_ctx = ctx.clone();
                        let conn_shutdown = shutdown_rx.clone();
                        connections.spawn(async move {
                            let _permit = permit;
                            handle_connection(stream, conn_ctx, conn_shutdown).await;
                        });
                    }
                    Err(_) => {
                        tracing::warn!(
                            method = "accept",
                            scope = "none",
                            outcome = "io_error"
                        );
                    }
                }
            }
        }
    }

    connections.abort_all();
    while connections.join_next().await.is_some() {}
}

async fn handle_connection(
    stream: UnixStream,
    ctx: Arc<ServerContext>,
    mut shutdown_rx: watch::Receiver<bool>,
) {
    let peer_uid = match stream.peer_cred() {
        Ok(cred) => cred.uid(),
        Err(_) => {
            tracing::warn!(
                method = "connect",
                scope = "none",
                outcome = "peer_cred_error"
            );
            return;
        }
    };

    if verify_peer_uid(peer_uid, ctx.expected_uid).is_err() {
        tracing::warn!(method = "connect", scope = "none", outcome = "rejected_uid");
        return;
    }

    let (read_half, mut write_half) = stream.into_split();
    let mut reader = BufReader::new(read_half);
    let mut authenticated = false;
    let auth_deadline = Instant::now() + ctx.io_timeout;
    let mut unauth_blank_lines: u8 = 0;

    loop {
        if *shutdown_rx.borrow() {
            break;
        }

        let read_timeout = if authenticated {
            ctx.io_timeout
        } else {
            let remaining = auth_deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                tracing::warn!(method = "frame", scope = "none", outcome = "auth_timeout");
                break;
            }
            remaining
        };

        let read_result = tokio::select! {
            changed = shutdown_rx.changed() => {
                if changed.is_err() || *shutdown_rx.borrow() {
                    break;
                }
                continue;
            }
            res = timeout(
                read_timeout,
                read_bounded_line(&mut reader, ctx.max_frame_bytes),
            ) => res,
        };

        let line = match read_result {
            Ok(Ok(ReadOutcome::Line(bytes))) => bytes,
            Ok(Ok(ReadOutcome::Eof)) => break,
            Ok(Ok(ReadOutcome::IncompleteEof)) => {
                tracing::warn!(
                    method = "frame",
                    scope = "none",
                    outcome = "incomplete_frame"
                );
                break;
            }
            Ok(Ok(ReadOutcome::TooLarge)) => {
                tracing::warn!(
                    method = "frame",
                    scope = "none",
                    outcome = "frame_too_large"
                );
                let resp = RpcResponse::err(Value::Null, ERR_INVALID_REQUEST, "Frame too large");
                let _ = write_response(&mut write_half, &resp, ctx.io_timeout).await;
                break;
            }
            Ok(Err(_)) | Err(_) => {
                tracing::warn!(
                    method = "frame",
                    scope = "none",
                    outcome = "io_timeout_or_error"
                );
                break;
            }
        };

        if line.iter().all(u8::is_ascii_whitespace) {
            if !authenticated {
                unauth_blank_lines = unauth_blank_lines.saturating_add(1);
                if unauth_blank_lines >= MAX_UNAUTH_BLANK_LINES {
                    break;
                }
            }
            continue;
        }

        if *shutdown_rx.borrow() {
            break;
        }

        let outcome = dispatch_frame(&line, &ctx);
        drop(line);

        if let Some(ref response) = outcome.response
            && write_response(&mut write_half, response, ctx.io_timeout)
                .await
                .is_err()
        {
            break;
        }

        if outcome.authenticated {
            authenticated = true;
        } else if !authenticated {
            break;
        }
    }
}

enum ReadOutcome {
    Line(Zeroizing<Vec<u8>>),
    Eof,
    IncompleteEof,
    TooLarge,
}

async fn read_bounded_line<R: tokio::io::AsyncBufRead + Unpin>(
    reader: &mut R,
    max_bytes: usize,
) -> std::io::Result<ReadOutcome> {
    let mut buf = Zeroizing::new(Vec::new());
    loop {
        let chunk = reader.fill_buf().await?;
        if chunk.is_empty() {
            return if buf.is_empty() {
                Ok(ReadOutcome::Eof)
            } else {
                Ok(ReadOutcome::IncompleteEof)
            };
        }

        if let Some(newline_pos) = chunk.iter().position(|&b| b == b'\n') {
            let take_len = newline_pos.saturating_add(1);
            if buf.len().saturating_add(take_len) > max_bytes {
                reader.consume(take_len);
                return Ok(ReadOutcome::TooLarge);
            }
            if let Some(slice) = chunk.get(..newline_pos) {
                buf.extend_from_slice(slice);
            }
            reader.consume(take_len);
            return Ok(ReadOutcome::Line(buf));
        }

        let chunk_len = chunk.len();
        if buf.len().saturating_add(chunk_len) > max_bytes {
            reader.consume(chunk_len);
            return Ok(ReadOutcome::TooLarge);
        }
        buf.extend_from_slice(chunk);
        reader.consume(chunk_len);
    }
}

async fn write_response<W: tokio::io::AsyncWrite + Unpin>(
    writer: &mut W,
    response: &RpcResponse,
    io_timeout: Duration,
) -> Result<(), AutomationError> {
    let mut encoded = serde_json::to_vec(response)
        .map_err(|err| AutomationError::Backend(format!("response serialization failed: {err}")))?;
    encoded.push(b'\n');
    timeout(io_timeout, async {
        writer.write_all(&encoded).await?;
        writer.flush().await
    })
    .await
    .map_err(|_| {
        AutomationError::Io(std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            "write timeout",
        ))
    })??;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::InMemoryBackend;
    use tokio::io::AsyncReadExt;

    #[tokio::test]
    async fn af5_handle_connection_rejects_mismatched_peer_uid_with_immediate_eof() {
        let (server_stream, mut client_stream) = UnixStream::pair().unwrap();
        let ctx = Arc::new(ServerContext {
            backend: Arc::new(InMemoryBackend::new()),
            tokens: SessionTokens::generate(false).unwrap(),
            allow_control: false,
            expected_uid: current_euid().wrapping_add(1),
            max_frame_bytes: 1024,
            io_timeout: Duration::from_secs(1),
        });
        let (_tx, rx) = watch::channel(false);

        let conn_task = tokio::spawn(handle_connection(server_stream, ctx, rx));
        conn_task.await.unwrap();

        let mut buf = Vec::new();
        let n = client_stream.read_to_end(&mut buf).await.unwrap();
        assert_eq!(
            n, 0,
            "server must close immediately with zero bytes written"
        );
        assert!(buf.is_empty());
    }
}
