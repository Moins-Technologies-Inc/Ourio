//! Typed Unix domain socket JSON-RPC 2.0 client SDK for `ourio-automation`.

use std::fmt;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use thiserror::Error;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::time::timeout;
use zeroize::Zeroizing;

use crate::backend::{PaneInfo, ServerStatus, SessionInfo, TabInfo, WindowInfo, WorkspaceInfo};
use crate::config::{DEFAULT_IO_TIMEOUT, DEFAULT_MAX_FRAME_BYTES, MIN_MAX_FRAME_BYTES};
use crate::protocol::{
    ERR_INTERNAL, ERR_INVALID_PARAMS, ERR_INVALID_REQUEST, ERR_METHOD_NOT_FOUND, ERR_PARSE,
    ERR_UNAUTHORIZED, JSONRPC_VERSION,
};
use crate::server::{current_euid, verify_peer_uid};

/// Errors returned by [`AutomationClient`] RPC operations.
#[derive(Debug, Error)]
pub enum ClientError {
    /// JSON-RPC 2.0 Parse error (`-32700`).
    #[error("JSON-RPC parse error ({ERR_PARSE}): {message}")]
    ParseError {
        /// Server-provided error message.
        message: String,
    },

    /// JSON-RPC 2.0 Invalid Request (`-32600`).
    #[error("JSON-RPC invalid request ({ERR_INVALID_REQUEST}): {message}")]
    InvalidRequest {
        /// Server-provided error message.
        message: String,
    },

    /// JSON-RPC 2.0 Method not found (`-32601`).
    #[error("JSON-RPC method not found ({ERR_METHOD_NOT_FOUND}): {message}")]
    MethodNotFound {
        /// Server-provided error message.
        message: String,
    },

    /// JSON-RPC 2.0 Invalid params (`-32602`).
    #[error("JSON-RPC invalid params ({ERR_INVALID_PARAMS}): {message}")]
    InvalidParams {
        /// Server-provided error message.
        message: String,
    },

    /// JSON-RPC 2.0 Internal error (`-32603`).
    #[error("JSON-RPC internal error ({ERR_INTERNAL}): {message}")]
    InternalError {
        /// Server-provided error message.
        message: String,
    },

    /// Ourio application-specific Unauthorized error (`-32001`).
    #[error("JSON-RPC unauthorized ({ERR_UNAUTHORIZED}): {message}")]
    Unauthorized {
        /// Server-provided error message.
        message: String,
    },

    /// Any other JSON-RPC 2.0 error code returned by the server.
    #[error("JSON-RPC error ({code}): {message}")]
    Rpc {
        /// Numeric JSON-RPC 2.0 error code.
        code: i32,
        /// Server-provided error message.
        message: String,
    },

    /// Operating system I/O error while connecting or transferring frames.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    /// Connecting, writing, or reading a response exceeded the configured I/O timeout.
    #[error("automation RPC timed out")]
    Timeout,

    /// Response frame exceeded the client's configured maximum frame size.
    #[error("response frame exceeded {max_bytes} bytes")]
    FrameTooLarge {
        /// Maximum allowed response frame size in bytes.
        max_bytes: usize,
    },

    /// Server closed the Unix socket before returning a complete newline-delimited response.
    #[error("server closed connection before sending a complete response")]
    ConnectionClosed,

    /// Server returned malformed JSON, a wrong protocol version, mismatched ID, or unexpected payload.
    #[error("invalid JSON-RPC response: {0}")]
    InvalidResponse(String),

    /// Client or CLI configuration is invalid or incomplete.
    #[error("invalid client configuration: {0}")]
    InvalidConfig(String),

    /// Connected server peer UID did not match the current user's effective UID.
    #[error("peer UID {actual} does not match expected UID {expected}")]
    PeerUidMismatch {
        /// Expected effective UID of the local user.
        expected: u32,
        /// Actual peer UID reported by the kernel via `SO_PEERCRED`.
        actual: u32,
    },
}

impl ClientError {
    /// Maps a JSON-RPC 2.0 error `(code, message)` pair to a typed [`ClientError`] variant.
    ///
    /// ```
    /// use ourio_automation::{ClientError, ERR_UNAUTHORIZED};
    ///
    /// let err = ClientError::from_rpc_error(ERR_UNAUTHORIZED, "Unauthorized");
    /// assert!(matches!(err, ClientError::Unauthorized { .. }));
    /// assert_eq!(err.rpc_code(), Some(ERR_UNAUTHORIZED));
    /// ```
    #[must_use]
    pub fn from_rpc_error(code: i32, message: impl Into<String>) -> Self {
        let message = message.into();
        match code {
            ERR_PARSE => Self::ParseError { message },
            ERR_INVALID_REQUEST => Self::InvalidRequest { message },
            ERR_METHOD_NOT_FOUND => Self::MethodNotFound { message },
            ERR_INVALID_PARAMS => Self::InvalidParams { message },
            ERR_INTERNAL => Self::InternalError { message },
            ERR_UNAUTHORIZED => Self::Unauthorized { message },
            other => Self::Rpc {
                code: other,
                message,
            },
        }
    }

    /// Returns the numeric JSON-RPC 2.0 error code if this error originated from a server RPC error.
    #[must_use]
    pub const fn rpc_code(&self) -> Option<i32> {
        match self {
            Self::ParseError { .. } => Some(ERR_PARSE),
            Self::InvalidRequest { .. } => Some(ERR_INVALID_REQUEST),
            Self::MethodNotFound { .. } => Some(ERR_METHOD_NOT_FOUND),
            Self::InvalidParams { .. } => Some(ERR_INVALID_PARAMS),
            Self::InternalError { .. } => Some(ERR_INTERNAL),
            Self::Unauthorized { .. } => Some(ERR_UNAUTHORIZED),
            Self::Rpc { code, .. } => Some(*code),
            Self::Io(_)
            | Self::Timeout
            | Self::FrameTooLarge { .. }
            | Self::ConnectionClosed
            | Self::InvalidResponse(_)
            | Self::InvalidConfig(_)
            | Self::PeerUidMismatch { .. } => None,
        }
    }
}

/// Typed Unix domain socket JSON-RPC 2.0 client for [`crate::AutomationServer`].
///
/// The capability token is stored in zeroized memory and redacted from [`fmt::Debug`].
///
/// ```
/// use ourio_automation::AutomationClient;
/// use std::time::Duration;
///
/// let client = AutomationClient::new("/run/user/1000/ourio/ctl-1.sock", "token-placeholder")
///     .with_timeout(Duration::from_secs(3));
/// assert!(format!("{client:?}").contains("[REDACTED]"));
/// ```
pub struct AutomationClient {
    socket_path: PathBuf,
    token: Zeroizing<String>,
    io_timeout: Duration,
    max_frame_bytes: usize,
    expected_uid: u32,
    next_id: AtomicU64,
}

impl fmt::Debug for AutomationClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AutomationClient")
            .field("socket_path", &self.socket_path)
            .field("token", &"[REDACTED]")
            .field("io_timeout", &self.io_timeout)
            .field("max_frame_bytes", &self.max_frame_bytes)
            .finish()
    }
}

impl AutomationClient {
    /// Creates a new client targeting `socket_path` using the given capability `token`.
    #[must_use]
    pub fn new(socket_path: impl Into<PathBuf>, token: impl Into<String>) -> Self {
        Self {
            socket_path: socket_path.into(),
            token: Zeroizing::new(token.into()),
            io_timeout: DEFAULT_IO_TIMEOUT,
            max_frame_bytes: DEFAULT_MAX_FRAME_BYTES,
            expected_uid: current_euid(),
            next_id: AtomicU64::new(1),
        }
    }

    /// Overrides the expected peer UID verified via `SO_PEERCRED` (internal testing seam).
    #[doc(hidden)]
    #[must_use]
    pub const fn with_expected_uid_for_test(mut self, expected_uid: u32) -> Self {
        self.expected_uid = expected_uid;
        self
    }

    /// Sets the per-operation connect/read/write timeout.
    #[must_use]
    pub const fn with_timeout(mut self, io_timeout: Duration) -> Self {
        self.io_timeout = io_timeout;
        self
    }

    /// Sets the maximum allowed response frame size in bytes (clamped up to [`MIN_MAX_FRAME_BYTES`]).
    #[must_use]
    pub fn with_max_frame_bytes(mut self, max_frame_bytes: usize) -> Self {
        self.max_frame_bytes = max_frame_bytes.max(MIN_MAX_FRAME_BYTES);
        self
    }

    /// Returns the target Unix domain socket path.
    #[must_use]
    pub fn socket_path(&self) -> &Path {
        &self.socket_path
    }

    /// Queries `ourio.v1.status` (requires `observe` or `control` capability).
    pub async fn status(&self) -> Result<ServerStatus, ClientError> {
        self.call_typed("ourio.v1.status", None).await
    }

    /// Queries `ourio.v1.list_windows` (requires `observe` or `control` capability).
    pub async fn list_windows(&self) -> Result<Vec<WindowInfo>, ClientError> {
        self.call_typed("ourio.v1.list_windows", None).await
    }

    /// Queries `ourio.v1.list_workspaces` (requires `observe` or `control` capability).
    pub async fn list_workspaces(&self) -> Result<Vec<WorkspaceInfo>, ClientError> {
        self.call_typed("ourio.v1.list_workspaces", None).await
    }

    /// Queries `ourio.v1.list_sessions` (requires `observe` or `control` capability).
    pub async fn list_sessions(&self) -> Result<Vec<SessionInfo>, ClientError> {
        self.call_typed("ourio.v1.list_sessions", None).await
    }

    /// Queries `ourio.v1.list_tabs` (requires `observe` or `control` capability).
    pub async fn list_tabs(&self) -> Result<Vec<TabInfo>, ClientError> {
        self.call_typed("ourio.v1.list_tabs", None).await
    }

    /// Queries `ourio.v1.list_panes` (requires `observe` or `control` capability).
    pub async fn list_panes(&self) -> Result<Vec<PaneInfo>, ClientError> {
        self.call_typed("ourio.v1.list_panes", None).await
    }

    /// Invokes `ourio.v1.focus_workspace` (requires `control` capability).
    pub async fn focus_workspace(&self, workspace_id: &str) -> Result<(), ClientError> {
        let _ = self
            .call_raw(
                "ourio.v1.focus_workspace",
                Some(json!({ "workspace_id": workspace_id })),
            )
            .await?;
        Ok(())
    }

    /// Invokes `ourio.v1.focus_pane` (requires `control` capability).
    pub async fn focus_pane(&self, pane_id: &str) -> Result<(), ClientError> {
        let _ = self
            .call_raw("ourio.v1.focus_pane", Some(json!({ "pane_id": pane_id })))
            .await?;
        Ok(())
    }

    /// Invokes `ourio.v1.send_input` (requires `control` capability).
    pub async fn send_input(&self, pane_id: &str, data: &str) -> Result<(), ClientError> {
        let _ = self
            .call_raw(
                "ourio.v1.send_input",
                Some(json!({ "pane_id": pane_id, "data": data })),
            )
            .await?;
        Ok(())
    }

    /// Invokes `ourio.v1.run_command` (requires `control` capability).
    pub async fn run_command(&self, pane_id: &str, command: &str) -> Result<(), ClientError> {
        let _ = self
            .call_raw(
                "ourio.v1.run_command",
                Some(json!({ "pane_id": pane_id, "command": command })),
            )
            .await?;
        Ok(())
    }

    /// Sends a JSON-RPC 2.0 request for `method` with optional `params` and returns the raw `result`.
    pub async fn call_raw(
        &self,
        method: &str,
        params: Option<Value>,
    ) -> Result<Value, ClientError> {
        let req_id = self.next_id.fetch_add(1, Ordering::Relaxed);
        tracing::debug!(method, req_id, "sending automation RPC request");

        validate_socket_path(&self.socket_path, current_euid())?;

        let stream = timeout(self.io_timeout, UnixStream::connect(&self.socket_path))
            .await
            .map_err(|_| ClientError::Timeout)??;

        let expected_uid = self.expected_uid;
        let peer_uid = stream.peer_cred()?.uid();
        if verify_peer_uid(peer_uid, expected_uid).is_err() {
            return Err(ClientError::PeerUidMismatch {
                expected: expected_uid,
                actual: peer_uid,
            });
        }

        let capacity = estimate_wire_request_capacity(method, self.token.as_str(), params.as_ref());
        let wire_req = WireRequest {
            jsonrpc: JSONRPC_VERSION,
            id: req_id,
            method,
            params,
            token: self.token.as_str(),
        };

        let mut encoded = Zeroizing::new(Vec::with_capacity(capacity));
        serde_json::to_writer(&mut *encoded, &wire_req)
            .map_err(|err| ClientError::InvalidConfig(format!("encode request: {err}")))?;
        encoded.push(b'\n');

        let (read_half, mut write_half) = stream.into_split();
        timeout(self.io_timeout, async {
            write_half.write_all(&encoded).await?;
            write_half.flush().await
        })
        .await
        .map_err(|_| ClientError::Timeout)??;
        drop(encoded);

        let mut reader = BufReader::new(read_half);
        let raw_line = timeout(
            self.io_timeout,
            read_bounded_response(&mut reader, self.max_frame_bytes),
        )
        .await
        .map_err(|_| ClientError::Timeout)??;

        parse_wire_response(&raw_line, req_id, method)
    }

    async fn call_typed<T: DeserializeOwned>(
        &self,
        method: &str,
        params: Option<Value>,
    ) -> Result<T, ClientError> {
        let value = self.call_raw(method, params).await?;
        serde_json::from_value(value).map_err(|err| {
            ClientError::InvalidResponse(format!("failed to decode result for {method}: {err}"))
        })
    }
}

fn validate_socket_path(path: &Path, expected_uid: u32) -> Result<(), ClientError> {
    let raw = path.as_os_str().as_bytes();
    if raw.is_empty() {
        return Err(ClientError::InvalidConfig(
            "socket path must not be empty".to_owned(),
        ));
    }
    if raw.contains(&0) {
        return Err(ClientError::InvalidConfig(
            "socket path must not contain NUL bytes".to_owned(),
        ));
    }
    if !path.is_absolute() {
        return Err(ClientError::InvalidConfig(
            "socket path must be an absolute path".to_owned(),
        ));
    }
    if path.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(ClientError::InvalidConfig(
            "socket path must not contain '..' components".to_owned(),
        ));
    }

    let meta = fs::symlink_metadata(path)?;
    if meta.file_type().is_symlink() {
        return Err(ClientError::InvalidConfig(
            "socket path must not be a symlink".to_owned(),
        ));
    }
    if !meta.file_type().is_socket() {
        return Err(ClientError::InvalidConfig(
            "socket path is not a Unix domain socket".to_owned(),
        ));
    }
    if meta.uid() != expected_uid {
        return Err(ClientError::InvalidConfig(
            "socket is not owned by the current user".to_owned(),
        ));
    }
    if (meta.mode() & 0o077) != 0 {
        return Err(ClientError::InvalidConfig(
            "socket must not grant group or world permissions".to_owned(),
        ));
    }

    Ok(())
}

fn estimate_json_encoded_len(value: &Value) -> usize {
    match value {
        Value::Null => 4,
        Value::Bool(_) => 5,
        Value::Number(_) => 32,
        Value::String(s) => s.len().saturating_mul(6).saturating_add(2),
        Value::Array(items) => items
            .iter()
            .map(estimate_json_encoded_len)
            .fold(2usize, |acc, len| acc.saturating_add(len).saturating_add(1)),
        Value::Object(map) => map
            .iter()
            .map(|(k, v)| {
                k.len()
                    .saturating_mul(6)
                    .saturating_add(3)
                    .saturating_add(estimate_json_encoded_len(v))
                    .saturating_add(1)
            })
            .fold(2usize, usize::saturating_add),
    }
}

fn estimate_wire_request_capacity(method: &str, token: &str, params: Option<&Value>) -> usize {
    128usize
        .saturating_add(method.len().saturating_mul(6))
        .saturating_add(token.len().saturating_mul(6))
        .saturating_add(params.map_or(0, estimate_json_encoded_len))
}

#[derive(Serialize)]
struct WireRequest<'a> {
    jsonrpc: &'static str,
    id: u64,
    method: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    params: Option<Value>,
    token: &'a str,
}

#[derive(Deserialize)]
struct WireRpcError {
    code: i32,
    message: String,
}

fn parse_wire_response(raw: &[u8], expected_id: u64, method: &str) -> Result<Value, ClientError> {
    let value: Value = serde_json::from_slice(raw)
        .map_err(|err| ClientError::InvalidResponse(format!("malformed JSON response: {err}")))?;

    let Value::Object(mut obj) = value else {
        return Err(ClientError::InvalidResponse(
            "response must be a JSON object".to_owned(),
        ));
    };

    match obj.remove("jsonrpc") {
        Some(Value::String(ver)) if ver == JSONRPC_VERSION => {}
        Some(other) => {
            return Err(ClientError::InvalidResponse(format!(
                "unexpected jsonrpc version: {other}"
            )));
        }
        None => {
            return Err(ClientError::InvalidResponse(
                "response missing jsonrpc field".to_owned(),
            ));
        }
    }

    let Some(id) = obj.remove("id") else {
        return Err(ClientError::InvalidResponse(
            "response missing id field".to_owned(),
        ));
    };

    let result = obj.remove("result");
    let error = obj.remove("error");

    match (result, error) {
        (Some(_), Some(_)) => Err(ClientError::InvalidResponse(
            "response contained both result and error".to_owned(),
        )),
        (None, None) => Err(ClientError::InvalidResponse(
            "response contained neither result nor error".to_owned(),
        )),
        (Some(res), None) => {
            if id != expected_id {
                return Err(ClientError::InvalidResponse(format!(
                    "response id {id} did not match request id {expected_id}"
                )));
            }
            Ok(res)
        }
        (None, Some(err_val)) => {
            let err: WireRpcError = serde_json::from_value(err_val).map_err(|e| {
                ClientError::InvalidResponse(format!("malformed JSON-RPC error object: {e}"))
            })?;
            let allow_null_id = matches!(err.code, ERR_PARSE | ERR_INVALID_REQUEST) && id.is_null();
            if id != expected_id && !allow_null_id {
                return Err(ClientError::InvalidResponse(format!(
                    "error response id {id} did not match request id {expected_id}"
                )));
            }
            let mapped = ClientError::from_rpc_error(err.code, err.message);
            tracing::debug!(method, code = err.code, "automation RPC returned error");
            Err(mapped)
        }
    }
}

async fn read_bounded_response<R: AsyncBufRead + Unpin>(
    reader: &mut R,
    max_bytes: usize,
) -> Result<Vec<u8>, ClientError> {
    let mut buf = Vec::new();
    loop {
        let chunk = reader.fill_buf().await?;
        if chunk.is_empty() {
            return Err(ClientError::ConnectionClosed);
        }

        if let Some(newline_pos) = chunk.iter().position(|&b| b == b'\n') {
            let take_len = newline_pos.saturating_add(1);
            if buf.len().saturating_add(take_len) > max_bytes {
                reader.consume(take_len);
                return Err(ClientError::FrameTooLarge { max_bytes });
            }
            if let Some(slice) = chunk.get(..newline_pos) {
                buf.extend_from_slice(slice);
            }
            reader.consume(take_len);
            return Ok(buf);
        }

        let chunk_len = chunk.len();
        if buf.len().saturating_add(chunk_len) > max_bytes {
            reader.consume(chunk_len);
            return Err(ClientError::FrameTooLarge { max_bytes });
        }
        buf.extend_from_slice(chunk);
        reader.consume(chunk_len);
    }
}
