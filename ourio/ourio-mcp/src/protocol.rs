//! JSON-RPC 2.0 and MCP wire types, error codes, and bounded stdio frame reader.

use std::io::BufRead;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use zeroize::{Zeroize, Zeroizing};

/// JSON-RPC 2.0 protocol version string.
pub const JSONRPC_VERSION: &str = "2.0";

/// Supported Model Context Protocol (MCP) revision.
pub const MCP_PROTOCOL_VERSION: &str = "2024-11-05";

/// Default maximum stdio JSON-RPC line/frame size in bytes (64 KiB).
pub const DEFAULT_MAX_FRAME_BYTES: usize = 65_536;

/// Minimum allowed maximum frame size in bytes (1 KiB).
pub const MIN_MAX_FRAME_BYTES: usize = 1_024;

/// Maximum allowed maximum frame size in bytes (1 MiB).
pub const MAX_MAX_FRAME_BYTES: usize = 1_048_576;

/// Maximum allowed byte length of a JSON-RPC `method` string.
pub(crate) const MAX_METHOD_BYTES: usize = 128;

/// JSON-RPC 2.0 Parse error code.
pub const ERR_PARSE: i32 = -32700;

/// JSON-RPC 2.0 Invalid Request error code.
pub const ERR_INVALID_REQUEST: i32 = -32600;

/// JSON-RPC 2.0 Method not found error code.
pub const ERR_METHOD_NOT_FOUND: i32 = -32601;

/// JSON-RPC 2.0 Invalid params error code.
pub const ERR_INVALID_PARAMS: i32 = -32602;

/// JSON-RPC 2.0 Internal error code.
pub const ERR_INTERNAL: i32 = -32603;

/// Application-specific capability-denied error code.
pub const ERR_CAPABILITY_DENIED: i32 = -32001;

/// Application-specific resource-not-found error code.
pub const ERR_NOT_FOUND: i32 = -32002;

/// Application-specific unsupported-operation error code.
pub const ERR_UNSUPPORTED: i32 = -32003;

/// Application-specific backend failure error code.
pub const ERR_BACKEND: i32 = -32004;

/// Maps an incoming JSON-RPC method string to a static known method label or `"unknown"`
/// so untrusted method strings are never emitted to tracing logs.
pub(crate) fn static_method_label(method: &str) -> &'static str {
    match method {
        "initialize" => "initialize",
        "notifications/initialized" => "notifications/initialized",
        "ping" => "ping",
        "tools/list" => "tools/list",
        "tools/call" => "tools/call",
        _ => "unknown",
    }
}

/// Recursively zeroizes all string leaves inside a `serde_json::Value`.
pub(crate) fn zeroize_json_value(value: &mut Value) {
    match value {
        Value::String(s) => s.zeroize(),
        Value::Array(items) => {
            for item in items {
                zeroize_json_value(item);
            }
        }
        Value::Object(map) => {
            for (_, v) in map.iter_mut() {
                zeroize_json_value(v);
            }
        }
        Value::Null | Value::Bool(_) | Value::Number(_) => {}
    }
}

fn zeroize_json_map(map: &mut Map<String, Value>) {
    for (_, v) in map.iter_mut() {
        zeroize_json_value(v);
    }
}

/// Result of reading a single bounded newline-delimited frame from a `BufRead` stream.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum FrameRead {
    /// Complete frame within `max_bytes` (excluding trailing `\r?\n`).
    Frame(Zeroizing<Vec<u8>>),
    /// Frame exceeded `max_bytes`; the remainder of the line was discarded up to `\n` or EOF.
    Oversized,
    /// Non-empty bytes were buffered before EOF without a terminating `\n`; discarded.
    IncompleteEof,
    /// Clean end-of-file with no buffered bytes remaining.
    Eof,
}

/// Reads a single newline-delimited frame from `reader` without ever allocating more than
/// `max_bytes + 1` bytes (excluding trailing `\r?\n`).
pub(crate) fn read_bounded_line<R: BufRead>(
    reader: &mut R,
    max_bytes: usize,
) -> std::io::Result<FrameRead> {
    let mut buf = Zeroizing::new(Vec::new());
    let mut oversized = false;

    loop {
        let chunk = reader.fill_buf()?;
        if chunk.is_empty() {
            if oversized {
                buf.zeroize();
                buf.clear();
                return Ok(FrameRead::Oversized);
            }
            if buf.is_empty() {
                return Ok(FrameRead::Eof);
            }
            buf.zeroize();
            buf.clear();
            return Ok(FrameRead::IncompleteEof);
        }

        if let Some(newline_pos) = chunk.iter().position(|&b| b == b'\n') {
            let take_len = newline_pos.saturating_add(1);
            let (payload_in_chunk, drop_buf_cr) =
                if newline_pos > 0 && chunk.get(newline_pos - 1) == Some(&b'\r') {
                    (newline_pos - 1, false)
                } else if newline_pos == 0 && buf.last() == Some(&b'\r') {
                    (0, true)
                } else {
                    (newline_pos, false)
                };

            let effective_buf_len = if drop_buf_cr {
                buf.len().saturating_sub(1)
            } else {
                buf.len()
            };
            let total_len = effective_buf_len.saturating_add(payload_in_chunk);

            if oversized || total_len > max_bytes {
                reader.consume(take_len);
                buf.zeroize();
                buf.clear();
                return Ok(FrameRead::Oversized);
            }
            if drop_buf_cr {
                let _ = buf.pop();
            }
            if let Some(slice) = chunk.get(..payload_in_chunk) {
                buf.extend_from_slice(slice);
            }
            reader.consume(take_len);
            return Ok(FrameRead::Frame(buf));
        }

        let chunk_len = chunk.len();
        if !oversized {
            let next_len = buf.len().saturating_add(chunk_len);
            let pending_crlf =
                next_len == max_bytes.saturating_add(1) && chunk.last() == Some(&b'\r');
            if next_len > max_bytes && !pending_crlf {
                oversized = true;
                buf.zeroize();
                buf.clear();
            } else {
                buf.extend_from_slice(chunk);
            }
        }
        reader.consume(chunk_len);
    }
}

/// Validated incoming JSON-RPC 2.0 request or notification.
///
/// Intentionally does not implement `Debug` so raw params cannot be logged, and zeroizes
/// `method` and `params` string leaves on `Drop`.
pub(crate) struct RpcRequest {
    /// `None` denotes a JSON-RPC 2.0 Notification (no `id` member).
    pub(crate) id: Option<Value>,
    pub(crate) method: String,
    pub(crate) params: Option<Value>,
}

impl Drop for RpcRequest {
    fn drop(&mut self) {
        self.method.zeroize();
        if let Some(ref mut params) = self.params {
            zeroize_json_value(params);
        }
    }
}

/// Outgoing JSON-RPC 2.0 response frame.
///
/// # Examples
///
/// ```
/// use ourio_mcp::{ERR_PARSE, RpcResponse};
/// use serde_json::Value;
///
/// let resp = RpcResponse::err(Value::Null, ERR_PARSE, "Parse error", None);
/// let encoded = serde_json::to_string(&resp).unwrap();
/// assert!(encoded.contains("-32700"));
/// ```
#[derive(Debug, Clone, Serialize)]
pub struct RpcResponse {
    jsonrpc: &'static str,
    id: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<RpcError>,
}

/// JSON-RPC 2.0 error object with optional structured `data`.
#[derive(Debug, Clone, Serialize)]
struct RpcError {
    code: i32,
    message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    data: Option<Value>,
}

impl RpcResponse {
    /// Constructs a successful JSON-RPC 2.0 response.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_mcp::RpcResponse;
    /// use serde_json::json;
    ///
    /// let resp = RpcResponse::ok(json!(1), json!({}));
    /// let value = serde_json::to_value(&resp).unwrap();
    /// assert_eq!(value["id"], 1);
    /// ```
    #[must_use]
    pub fn ok(id: Value, result: Value) -> Self {
        Self {
            jsonrpc: JSONRPC_VERSION,
            id,
            result: Some(result),
            error: None,
        }
    }

    /// Constructs a JSON-RPC 2.0 error response with optional structured `data`.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_mcp::{ERR_INVALID_PARAMS, RpcResponse};
    /// use serde_json::json;
    ///
    /// let resp = RpcResponse::err(json!(2), ERR_INVALID_PARAMS, "invalid params", None);
    /// let value = serde_json::to_value(&resp).unwrap();
    /// assert_eq!(value["error"]["code"], ERR_INVALID_PARAMS);
    /// ```
    #[must_use]
    pub fn err(id: Value, code: i32, message: impl Into<String>, data: Option<Value>) -> Self {
        Self {
            jsonrpc: JSONRPC_VERSION,
            id,
            result: None,
            error: Some(RpcError {
                code,
                message: message.into(),
                data,
            }),
        }
    }
}

/// Parses and validates a raw JSON-RPC 2.0 frame.
///
/// Returns `Err(Some(resp))` for requests that require a JSON-RPC error response,
/// or `Err(None)` for invalid notifications that must not emit a response.
pub(crate) fn parse_rpc_request(raw: &[u8]) -> Result<RpcRequest, Option<Box<RpcResponse>>> {
    let mut raw_value: Value = match serde_json::from_slice(raw) {
        Ok(v) => v,
        Err(_) => {
            tracing::warn!(method = "unknown", outcome = "parse_error");
            return Err(Some(Box::new(RpcResponse::err(
                Value::Null,
                ERR_PARSE,
                "Parse error",
                None,
            ))));
        }
    };

    let Value::Object(mut obj) = raw_value else {
        zeroize_json_value(&mut raw_value);
        tracing::warn!(method = "unknown", outcome = "invalid_request");
        return Err(Some(Box::new(RpcResponse::err(
            Value::Null,
            ERR_INVALID_REQUEST,
            "Invalid Request",
            None,
        ))));
    };

    let id = match obj.remove("id") {
        None => None,
        Some(v @ (Value::Null | Value::String(_) | Value::Number(_))) => Some(v),
        Some(mut bad_id) => {
            zeroize_json_value(&mut bad_id);
            zeroize_json_map(&mut obj);
            tracing::warn!(method = "unknown", outcome = "invalid_request");
            return Err(Some(Box::new(RpcResponse::err(
                Value::Null,
                ERR_INVALID_REQUEST,
                "Invalid Request",
                None,
            ))));
        }
    };

    let jsonrpc_ok = matches!(
        obj.remove("jsonrpc"),
        Some(Value::String(ref ver)) if ver == JSONRPC_VERSION
    );
    let method = match obj.remove("method") {
        Some(Value::String(mut m)) => {
            if !m.is_empty() && m.len() <= MAX_METHOD_BYTES && !m.chars().any(char::is_control) {
                Some(m)
            } else {
                m.zeroize();
                None
            }
        }
        Some(mut other) => {
            zeroize_json_value(&mut other);
            None
        }
        None => None,
    };

    let (true, Some(mut method)) = (jsonrpc_ok, method) else {
        zeroize_json_map(&mut obj);
        tracing::warn!(method = "unknown", outcome = "invalid_request");
        return Err(Some(Box::new(RpcResponse::err(
            id.unwrap_or(Value::Null),
            ERR_INVALID_REQUEST,
            "Invalid Request",
            None,
        ))));
    };

    let mut params = match obj.remove("params") {
        None => None,
        Some(v @ (Value::Object(_) | Value::Array(_))) => Some(v),
        Some(mut bad_params) => {
            let label = static_method_label(&method);
            zeroize_json_value(&mut bad_params);
            zeroize_json_map(&mut obj);
            method.zeroize();
            tracing::warn!(method = label, outcome = "invalid_request");
            return Err(id.map(|req_id| {
                Box::new(RpcResponse::err(
                    req_id,
                    ERR_INVALID_REQUEST,
                    "Invalid Request",
                    None,
                ))
            }));
        }
    };

    if !obj.is_empty() {
        let label = static_method_label(&method);
        zeroize_json_map(&mut obj);
        if let Some(ref mut p) = params {
            zeroize_json_value(p);
        }
        method.zeroize();
        tracing::warn!(method = label, outcome = "invalid_request");
        return Err(Some(Box::new(RpcResponse::err(
            id.unwrap_or(Value::Null),
            ERR_INVALID_REQUEST,
            "Invalid Request",
            None,
        ))));
    }

    Ok(RpcRequest { id, method, params })
}

/// Strictly validated parameters for `tools/call`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ToolsCallParams {
    pub(crate) name: String,
    #[serde(default = "default_empty_object")]
    pub(crate) arguments: Value,
}

/// Strictly validated optional parameters for `initialize`.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct InitializeParams {
    #[serde(default)]
    pub(crate) protocol_version: Option<String>,
    #[serde(default)]
    pub(crate) capabilities: Option<Map<String, Value>>,
    #[serde(default)]
    pub(crate) client_info: Option<Map<String, Value>>,
}

fn default_empty_object() -> Value {
    json!({})
}

/// Builds a successful MCP `CallToolResult` JSON payload.
pub(crate) fn tool_text_result(text: String) -> Value {
    json!({
        "content": [
            {
                "type": "text",
                "text": text
            }
        ],
        "isError": false
    })
}
