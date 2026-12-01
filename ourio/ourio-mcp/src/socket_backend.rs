//! Synchronous Unix domain socket [`McpBackend`] for `ourio-automation`.

use std::fmt;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::os::unix::net::UnixStream;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use ourio_automation::{
    ClientError, DEFAULT_MAX_FRAME_BYTES, ERR_INVALID_REQUEST, ERR_PARSE, JSONRPC_VERSION,
    MAX_IO_TIMEOUT, MIN_IO_TIMEOUT, PaneInfo, ServerStatus, SessionInfo, TabInfo, WindowInfo,
    WorkspaceInfo, current_euid, verify_peer_uid,
};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use zeroize::{Zeroize, Zeroizing};

use crate::backend::{McpBackend, SplitDirection};
use crate::error::McpError;
use crate::protocol::zeroize_json_value;

/// Synchronous [`McpBackend`] communicating directly with `ourio-automation` over a Unix
/// domain socket using blocking `std::os::unix::net::UnixStream` I/O.
///
/// Enforces pre-connect socket path, symlink, UID, and `0600` permission checks, post-connect
/// `SO_PEERCRED` peer UID verification, bounded response framing, and zeroized token storage
/// without owning any Tokio runtime.
///
/// # Examples
///
/// ```
/// use ourio_mcp::SocketMcpBackend;
/// use std::time::Duration;
///
/// let backend = SocketMcpBackend::new(
///     "/run/user/1000/ourio/ctl-1.sock",
///     "placeholder-value",
///     Duration::from_secs(3),
/// )
/// .unwrap();
/// assert!(format!("{backend:?}").contains("SocketMcpBackend"));
/// ```
pub struct SocketMcpBackend {
    socket_path: PathBuf,
    token: Zeroizing<String>,
    io_timeout: Duration,
    max_frame_bytes: usize,
    expected_uid: u32,
    next_id: AtomicU64,
}

impl fmt::Debug for SocketMcpBackend {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SocketMcpBackend")
            .field("socket_path", &self.socket_path)
            .field("token", &"[REDACTED]")
            .field("io_timeout", &self.io_timeout)
            .field("max_frame_bytes", &self.max_frame_bytes)
            .finish()
    }
}

impl SocketMcpBackend {
    /// Creates a synchronous socket-backed MCP backend targeting `socket_path` with `token`.
    ///
    /// # Errors
    ///
    /// Returns [`McpError::InvalidConfig`] if `io_timeout` is outside
    /// `[MIN_IO_TIMEOUT, MAX_IO_TIMEOUT]` (`10 ms..=300 s`).
    pub fn new(
        socket_path: impl AsRef<Path>,
        token: impl Into<String>,
        io_timeout: Duration,
    ) -> Result<Self, McpError> {
        if !(MIN_IO_TIMEOUT..=MAX_IO_TIMEOUT).contains(&io_timeout) {
            return Err(McpError::InvalidConfig(format!(
                "io_timeout must be between {} and {} ms",
                MIN_IO_TIMEOUT.as_millis(),
                MAX_IO_TIMEOUT.as_millis()
            )));
        }

        Ok(Self {
            socket_path: socket_path.as_ref().to_path_buf(),
            token: Zeroizing::new(token.into()),
            io_timeout,
            max_frame_bytes: DEFAULT_MAX_FRAME_BYTES,
            expected_uid: current_euid(),
            next_id: AtomicU64::new(1),
        })
    }

    fn call_raw(&self, method: &'static str, mut params: Option<Value>) -> Result<Value, McpError> {
        let req_id = self.next_id.fetch_add(1, Ordering::Relaxed);
        tracing::debug!(method, req_id, "sending synchronous automation RPC request");

        let result = self.call_raw_inner(req_id, method, params.as_ref());
        if let Some(ref mut p) = params {
            zeroize_json_value(p);
        }
        result.map_err(McpError::from)
    }

    fn call_raw_inner(
        &self,
        req_id: u64,
        method: &'static str,
        params: Option<&Value>,
    ) -> Result<Value, ClientError> {
        validate_socket_path(&self.socket_path, current_euid())?;

        let mut stream = UnixStream::connect(&self.socket_path)?;
        stream.set_read_timeout(Some(self.io_timeout))?;
        stream.set_write_timeout(Some(self.io_timeout))?;

        let peer_cred = rustix::net::sockopt::socket_peercred(&stream)
            .map_err(|err| ClientError::Io(std::io::Error::from(err)))?;
        let peer_uid = peer_cred.uid.as_raw();
        if verify_peer_uid(peer_uid, self.expected_uid).is_err() {
            return Err(ClientError::PeerUidMismatch {
                expected: self.expected_uid,
                actual: peer_uid,
            });
        }

        let capacity = estimate_wire_request_capacity(method, self.token.as_str(), params);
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

        stream.write_all(&encoded)?;
        stream.flush()?;
        drop(encoded);

        let mut reader = BufReader::new(&stream);
        let raw_line = read_bounded_response(&mut reader, self.max_frame_bytes)?;
        parse_wire_response(&raw_line, req_id, method)
    }

    fn call_typed<T: DeserializeOwned>(
        &self,
        method: &'static str,
        params: Option<Value>,
    ) -> Result<T, McpError> {
        let value = self.call_raw(method, params)?;
        serde_json::from_value(value).map_err(|err| {
            McpError::Backend(format!("failed to decode result for {method}: {err}"))
        })
    }
}

impl McpBackend for SocketMcpBackend {
    fn supports_extended_layout(&self) -> bool {
        false
    }

    fn status(&self, control_enabled: bool) -> Result<ServerStatus, McpError> {
        let mut status: ServerStatus = self.call_typed("ourio.v1.status", None)?;
        status.control_enabled = status.control_enabled && control_enabled;
        Ok(status)
    }

    fn list_windows(&self) -> Result<Vec<WindowInfo>, McpError> {
        self.call_typed("ourio.v1.list_windows", None)
    }

    fn list_workspaces(&self) -> Result<Vec<WorkspaceInfo>, McpError> {
        self.call_typed("ourio.v1.list_workspaces", None)
    }

    fn list_sessions(&self) -> Result<Vec<SessionInfo>, McpError> {
        self.call_typed("ourio.v1.list_sessions", None)
    }

    fn list_tabs(&self) -> Result<Vec<TabInfo>, McpError> {
        self.call_typed("ourio.v1.list_tabs", None)
    }

    fn list_panes(&self) -> Result<Vec<PaneInfo>, McpError> {
        self.call_typed("ourio.v1.list_panes", None)
    }

    fn open_workspace(
        &self,
        _name: &str,
        _window_id: Option<&str>,
    ) -> Result<WorkspaceInfo, McpError> {
        Err(McpError::UnsupportedOperation(
            "ourio_open_workspace is not implemented by the underlying automation backend"
                .to_owned(),
        ))
    }

    fn switch_workspace(&self, workspace_id: &str) -> Result<(), McpError> {
        let _ = self.call_raw(
            "ourio.v1.focus_workspace",
            Some(json!({ "workspace_id": workspace_id })),
        )?;
        Ok(())
    }

    fn new_tab(&self, _session_id: &str, _title: Option<&str>) -> Result<TabInfo, McpError> {
        Err(McpError::UnsupportedOperation(
            "ourio_new_tab is not implemented by the underlying automation backend".to_owned(),
        ))
    }

    fn split_pane(&self, _pane_id: &str, _direction: SplitDirection) -> Result<PaneInfo, McpError> {
        Err(McpError::UnsupportedOperation(
            "ourio_split_pane is not implemented by the underlying automation backend".to_owned(),
        ))
    }

    fn focus_pane(&self, pane_id: &str) -> Result<(), McpError> {
        let _ = self.call_raw("ourio.v1.focus_pane", Some(json!({ "pane_id": pane_id })))?;
        Ok(())
    }

    fn send_input(&self, pane_id: &str, data: &str) -> Result<(), McpError> {
        let _ = self.call_raw(
            "ourio.v1.send_input",
            Some(json!({ "pane_id": pane_id, "data": data })),
        )?;
        Ok(())
    }

    fn run_command(&self, pane_id: &str, command: &str) -> Result<(), McpError> {
        let _ = self.call_raw(
            "ourio.v1.run_command",
            Some(json!({ "pane_id": pane_id, "command": command })),
        )?;
        Ok(())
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
    params: Option<&'a Value>,
    token: &'a str,
}

#[derive(Deserialize)]
struct WireRpcError {
    code: i32,
    message: String,
}

fn read_bounded_response<R: BufRead>(
    reader: &mut R,
    max_bytes: usize,
) -> Result<Zeroizing<Vec<u8>>, ClientError> {
    let mut buf = Zeroizing::new(Vec::new());
    loop {
        let chunk = reader.fill_buf()?;
        if chunk.is_empty() {
            buf.zeroize();
            return Err(ClientError::ConnectionClosed);
        }

        if let Some(newline_pos) = chunk.iter().position(|&b| b == b'\n') {
            let take_len = newline_pos.saturating_add(1);
            if buf.len().saturating_add(newline_pos) > max_bytes {
                reader.consume(take_len);
                buf.zeroize();
                return Err(ClientError::FrameTooLarge { max_bytes });
            }
            if let Some(slice) = chunk.get(..newline_pos) {
                buf.extend_from_slice(slice);
            }
            reader.consume(take_len);
            if buf.last() == Some(&b'\r') {
                let _ = buf.pop();
            }
            return Ok(buf);
        }

        let chunk_len = chunk.len();
        if buf.len().saturating_add(chunk_len) > max_bytes {
            reader.consume(chunk_len);
            buf.zeroize();
            return Err(ClientError::FrameTooLarge { max_bytes });
        }
        buf.extend_from_slice(chunk);
        reader.consume(chunk_len);
    }
}

fn parse_wire_response(
    raw: &[u8],
    expected_id: u64,
    method: &'static str,
) -> Result<Value, ClientError> {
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
