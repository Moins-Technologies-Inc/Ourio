//! Synchronous stdio JSON-RPC 2.0 MCP server implementation.

use std::fmt;
use std::io::{BufRead, Write};
use std::sync::Arc;

use serde::Deserialize;
use serde_json::{Value, json};

use crate::backend::McpBackend;
use crate::capabilities::McpCapabilities;
use crate::error::McpError;
use crate::protocol::{
    DEFAULT_MAX_FRAME_BYTES, ERR_BACKEND, ERR_CAPABILITY_DENIED, ERR_INVALID_PARAMS,
    ERR_INVALID_REQUEST, ERR_METHOD_NOT_FOUND, ERR_NOT_FOUND, ERR_UNSUPPORTED, FrameRead,
    InitializeParams, MAX_MAX_FRAME_BYTES, MCP_PROTOCOL_VERSION, MIN_MAX_FRAME_BYTES, RpcRequest,
    RpcResponse, ToolsCallParams, parse_rpc_request, read_bounded_line, tool_text_result,
    zeroize_json_value,
};
use crate::tools::{ToolName, dispatch_tool, list_permitted_tools};

/// Configuration for [`McpServer`].
///
/// Defaults to fail-closed read-only capabilities and a 64 KiB maximum frame size.
///
/// # Examples
///
/// ```
/// use ourio_mcp::{DEFAULT_MAX_FRAME_BYTES, McpCapabilities, McpServerConfig};
///
/// let cfg = McpServerConfig::default();
/// assert_eq!(cfg.capabilities, McpCapabilities::read_only());
/// assert_eq!(cfg.max_frame_bytes, DEFAULT_MAX_FRAME_BYTES);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct McpServerConfig {
    /// Explicit opt-in capability gates (read-only by default).
    pub capabilities: McpCapabilities,
    /// Maximum allowed incoming JSON-RPC line length in bytes.
    pub max_frame_bytes: usize,
}

impl Default for McpServerConfig {
    fn default() -> Self {
        Self {
            capabilities: McpCapabilities::read_only(),
            max_frame_bytes: DEFAULT_MAX_FRAME_BYTES,
        }
    }
}

impl McpServerConfig {
    /// Returns the effective maximum frame size clamped to
    /// `[MIN_MAX_FRAME_BYTES, MAX_MAX_FRAME_BYTES]`.
    #[must_use]
    pub fn effective_max_frame_bytes(&self) -> usize {
        self.max_frame_bytes
            .clamp(MIN_MAX_FRAME_BYTES, MAX_MAX_FRAME_BYTES)
    }
}

/// Synchronous stdio JSON-RPC 2.0 MCP server backed by an [`McpBackend`].
///
/// # Examples
///
/// ```
/// use ourio_mcp::{InMemoryMcpBackend, McpServer, McpServerConfig};
/// use std::sync::Arc;
///
/// let backend = Arc::new(InMemoryMcpBackend::new());
/// let mut server = McpServer::new(backend, McpServerConfig::default());
/// let resp = server
///     .handle_line(br#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#)
///     .unwrap();
/// let value = serde_json::to_value(resp).unwrap();
/// assert_eq!(value["id"], 1);
/// ```
pub struct McpServer<B> {
    backend: Arc<B>,
    config: McpServerConfig,
    initialized: bool,
}

impl<B> fmt::Debug for McpServer<B> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("McpServer")
            .field("config", &self.config)
            .field("initialized", &self.initialized)
            .finish()
    }
}

impl<B: McpBackend> McpServer<B> {
    /// Creates a new [`McpServer`] with the given `backend` and `config`.
    #[must_use]
    pub const fn new(backend: Arc<B>, config: McpServerConfig) -> Self {
        Self {
            backend,
            config,
            initialized: false,
        }
    }

    /// Returns the active [`McpCapabilities`] of this server.
    #[must_use]
    pub const fn capabilities(&self) -> McpCapabilities {
        self.config.capabilities
    }

    /// Returns `true` if the MCP session has completed `initialize` or received a valid
    /// `notifications/initialized` notification.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_mcp::{InMemoryMcpBackend, McpServer, McpServerConfig};
    /// use std::sync::Arc;
    ///
    /// let mut server = McpServer::new(Arc::new(InMemoryMcpBackend::new()), McpServerConfig::default());
    /// assert!(!server.is_initialized());
    /// let _ = server.handle_line(br#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#);
    /// assert!(server.is_initialized());
    /// ```
    #[must_use]
    pub const fn is_initialized(&self) -> bool {
        self.initialized
    }

    /// Processes newline-delimited JSON-RPC 2.0 requests from `reader` and writes responses
    /// to `writer` until EOF.
    ///
    /// Enforces `config.effective_max_frame_bytes()` on every line without unbounded allocation.
    ///
    /// # Errors
    ///
    /// Returns [`McpError::Io`] if reading from `reader` or writing to `writer` fails, or
    /// [`McpError::Backend`] if JSON serialization of an outgoing response fails.
    pub fn serve<R: BufRead, W: Write>(
        &mut self,
        reader: &mut R,
        writer: &mut W,
    ) -> Result<(), McpError> {
        let max_bytes = self.config.effective_max_frame_bytes();
        loop {
            match read_bounded_line(reader, max_bytes)? {
                FrameRead::Eof => return Ok(()),
                FrameRead::IncompleteEof => {
                    tracing::warn!(
                        method = "unknown",
                        outcome = "incomplete_eof",
                        "discarded truncated MCP stdio frame without trailing newline"
                    );
                    return Ok(());
                }
                FrameRead::Oversized => {
                    tracing::warn!(
                        method = "unknown",
                        outcome = "frame_too_large",
                        max_bytes,
                        "rejected oversized MCP stdio frame"
                    );
                    let resp = RpcResponse::err(
                        Value::Null,
                        ERR_INVALID_REQUEST,
                        format!(
                            "Invalid Request: frame exceeded maximum size of {max_bytes} bytes"
                        ),
                        Some(json!({ "error": "frame_too_large", "max_bytes": max_bytes })),
                    );
                    write_response(writer, &resp)?;
                }
                FrameRead::Frame(raw) => {
                    if raw.iter().all(u8::is_ascii_whitespace) {
                        continue;
                    }
                    if let Some(resp) = self.handle_line(&raw) {
                        write_response(writer, &resp)?;
                    }
                }
            }
        }
    }

    /// Handles a single raw JSON-RPC 2.0 frame and returns `Some(RpcResponse)` for requests
    /// or `None` for notifications.
    pub fn handle_line(&mut self, raw: &[u8]) -> Option<RpcResponse> {
        let max_bytes = self.config.effective_max_frame_bytes();
        let trimmed = raw.strip_suffix(b"\n").unwrap_or(raw);
        let trimmed = trimmed.strip_suffix(b"\r").unwrap_or(trimmed);
        if trimmed.len() > max_bytes {
            tracing::warn!(
                method = "unknown",
                outcome = "frame_too_large",
                max_bytes,
                "rejected oversized MCP frame"
            );
            return Some(RpcResponse::err(
                Value::Null,
                ERR_INVALID_REQUEST,
                format!("Invalid Request: frame exceeded maximum size of {max_bytes} bytes"),
                Some(json!({ "error": "frame_too_large", "max_bytes": max_bytes })),
            ));
        }

        let req = match parse_rpc_request(trimmed) {
            Ok(req) => req,
            Err(resp) => return resp.map(|r| *r),
        };

        self.dispatch_request(req)
    }

    fn dispatch_request(&mut self, mut req: RpcRequest) -> Option<RpcResponse> {
        match req.method.as_str() {
            "notifications/initialized" => {
                if let Some(id) = req.id.take() {
                    tracing::warn!(
                        method = "notifications/initialized",
                        outcome = "invalid_request"
                    );
                    return Some(RpcResponse::err(
                        id,
                        ERR_INVALID_REQUEST,
                        "Invalid Request: notifications/initialized must not include an id",
                        None,
                    ));
                }
                if !is_empty_params(req.params.as_ref()) {
                    tracing::warn!(
                        method = "notifications/initialized",
                        outcome = "invalid_params"
                    );
                    return None;
                }
                self.initialized = true;
                tracing::info!(
                    method = "notifications/initialized",
                    outcome = "ok",
                    "MCP session initialized"
                );
                None
            }
            "initialize" => {
                let id = req.id.take()?;
                let params = req.params.take();
                Some(self.handle_initialize(id, params))
            }
            "ping" => {
                let id = req.id.take()?;
                if !is_empty_params(req.params.as_ref()) {
                    tracing::warn!(method = "ping", outcome = "invalid_params");
                    return Some(RpcResponse::err(
                        id,
                        ERR_INVALID_PARAMS,
                        "Invalid params: ping does not accept parameters",
                        None,
                    ));
                }
                tracing::debug!(method = "ping", outcome = "ok");
                Some(RpcResponse::ok(id, json!({})))
            }
            "tools/list" => {
                let id = req.id.take()?;
                let params = req.params.take();
                Some(self.handle_tools_list(id, params))
            }
            "tools/call" => {
                let id = req.id.take()?;
                let params = req.params.take();
                Some(self.handle_tools_call(id, params))
            }
            _ => {
                if req.id.is_none() {
                    tracing::debug!(method = "unknown", outcome = "ignored_notification");
                    return None;
                }
                let id = req.id.take()?;
                tracing::warn!(method = "unknown", outcome = "method_not_found");
                Some(RpcResponse::err(
                    id,
                    ERR_METHOD_NOT_FOUND,
                    "Method not found",
                    None,
                ))
            }
        }
    }

    fn handle_initialize(&mut self, id: Value, params: Option<Value>) -> RpcResponse {
        if let Some(mut p) = params {
            if !p.is_object() {
                zeroize_json_value(&mut p);
                tracing::warn!(method = "initialize", outcome = "invalid_params");
                return RpcResponse::err(
                    id,
                    ERR_INVALID_PARAMS,
                    "Invalid params: initialize params must be an object",
                    None,
                );
            }
            let parsed = InitializeParams::deserialize(&p);
            zeroize_json_value(&mut p);
            let Ok(init) = parsed else {
                tracing::warn!(method = "initialize", outcome = "invalid_params");
                return RpcResponse::err(id, ERR_INVALID_PARAMS, "Invalid initialize params", None);
            };
            if let Some(ref ver) = init.protocol_version
                && (ver.is_empty() || ver.len() > 64 || ver.chars().any(char::is_control))
            {
                tracing::warn!(method = "initialize", outcome = "invalid_params");
                return RpcResponse::err(id, ERR_INVALID_PARAMS, "Invalid protocolVersion", None);
            }
            let _ = (&init.capabilities, &init.client_info);
        }

        self.initialized = true;
        tracing::info!(
            method = "initialize",
            control_enabled = self.config.capabilities.control,
            send_input_enabled = self.config.capabilities.send_input,
            run_command_enabled = self.config.capabilities.run_command,
            outcome = "ok"
        );
        RpcResponse::ok(
            id,
            json!({
                "protocolVersion": MCP_PROTOCOL_VERSION,
                "capabilities": {
                    "tools": {
                        "listChanged": false
                    }
                },
                "serverInfo": {
                    "name": "ourio-mcp",
                    "version": env!("CARGO_PKG_VERSION")
                }
            }),
        )
    }

    fn handle_tools_list(&self, id: Value, params: Option<Value>) -> RpcResponse {
        if let Some(mut p) = params {
            let valid = if let Some(obj) = p.as_object() {
                obj.keys().all(|k| k == "cursor")
                    && obj.get("cursor").is_none_or(|v| match v {
                        Value::Null => true,
                        Value::String(s) => s.is_empty(),
                        _ => false,
                    })
            } else {
                false
            };
            zeroize_json_value(&mut p);
            if !valid {
                tracing::warn!(method = "tools/list", outcome = "invalid_params");
                return RpcResponse::err(
                    id,
                    ERR_INVALID_PARAMS,
                    "Invalid params: tools/list accepts only an empty object or null/empty cursor",
                    None,
                );
            }
        }

        let tools = list_permitted_tools(
            self.config.capabilities,
            self.backend.supports_extended_layout(),
        );
        tracing::info!(
            method = "tools/list",
            tool_count = tools.len(),
            outcome = "ok"
        );
        RpcResponse::ok(id, json!({ "tools": tools }))
    }

    fn handle_tools_call(&self, id: Value, params: Option<Value>) -> RpcResponse {
        let Some(mut raw_params) = params else {
            tracing::warn!(method = "tools/call", outcome = "invalid_params");
            return RpcResponse::err(
                id,
                ERR_INVALID_PARAMS,
                "Invalid params: tools/call requires params object",
                None,
            );
        };

        let parsed = ToolsCallParams::deserialize(&raw_params);
        zeroize_json_value(&mut raw_params);
        let Ok(mut call_params) = parsed else {
            tracing::warn!(method = "tools/call", outcome = "invalid_params");
            return RpcResponse::err(
                id,
                ERR_INVALID_PARAMS,
                "Invalid params: expected { name, arguments? } with no unknown fields",
                None,
            );
        };

        let Some(tool) = ToolName::parse(&call_params.name) else {
            zeroize_json_value(&mut call_params.arguments);
            tracing::warn!(method = "tools/call", outcome = "unknown_tool");
            return RpcResponse::err(
                id,
                ERR_INVALID_PARAMS,
                "Unknown tool",
                Some(json!({ "error": "unknown_tool" })),
            );
        };

        let tool_name = tool.as_str();
        let required = tool.required_capability();
        if !self.config.capabilities.allows(required) {
            zeroize_json_value(&mut call_params.arguments);
            tracing::warn!(
                method = "tools/call",
                tool = tool_name,
                required_capability = required.as_str(),
                outcome = "capability_denied"
            );
            return RpcResponse::err(
                id,
                ERR_CAPABILITY_DENIED,
                format!(
                    "Capability denied: tool '{tool_name}' requires '{}' opt-in",
                    required.as_str()
                ),
                Some(json!({
                    "error": "capability_denied",
                    "tool": tool_name,
                    "required_capability": required.as_str()
                })),
            );
        }

        match dispatch_tool(
            self.backend.as_ref(),
            self.config.capabilities,
            tool,
            call_params.arguments,
        ) {
            Ok(serialized) => {
                tracing::info!(
                    method = "tools/call",
                    tool = tool_name,
                    capability = required.as_str(),
                    outcome = "ok"
                );
                RpcResponse::ok(id, tool_text_result(serialized))
            }
            Err(err) => map_tool_error(id, tool_name, err),
        }
    }
}

fn is_empty_params(params: Option<&Value>) -> bool {
    match params {
        None => true,
        Some(Value::Object(map)) => map.is_empty(),
        Some(_) => false,
    }
}

fn map_tool_error(id: Value, tool_name: &'static str, err: McpError) -> RpcResponse {
    match err {
        McpError::CapabilityDenied { required, .. } => {
            tracing::warn!(
                method = "tools/call",
                tool = tool_name,
                outcome = "capability_denied"
            );
            RpcResponse::err(
                id,
                ERR_CAPABILITY_DENIED,
                format!("Capability denied for tool '{tool_name}'"),
                Some(json!({
                    "error": "capability_denied",
                    "tool": tool_name,
                    "required_capability": required
                })),
            )
        }
        McpError::InvalidArguments(reason) => {
            tracing::warn!(
                method = "tools/call",
                tool = tool_name,
                outcome = "invalid_arguments"
            );
            RpcResponse::err(
                id,
                ERR_INVALID_PARAMS,
                format!("Invalid arguments for tool '{tool_name}': {reason}"),
                Some(json!({
                    "error": "invalid_arguments",
                    "tool": tool_name,
                    "reason": reason
                })),
            )
        }
        McpError::NotFound(resource) => {
            tracing::warn!(
                method = "tools/call",
                tool = tool_name,
                outcome = "not_found"
            );
            RpcResponse::err(
                id,
                ERR_NOT_FOUND,
                format!("Resource not found: {resource}"),
                Some(json!({ "error": "not_found", "tool": tool_name })),
            )
        }
        McpError::UnsupportedOperation(reason) => {
            tracing::warn!(
                method = "tools/call",
                tool = tool_name,
                outcome = "unsupported"
            );
            RpcResponse::err(
                id,
                ERR_UNSUPPORTED,
                reason,
                Some(json!({ "error": "unsupported_operation", "tool": tool_name })),
            )
        }
        McpError::InvalidConfig(reason) => {
            tracing::warn!(
                method = "tools/call",
                tool = tool_name,
                outcome = "invalid_config"
            );
            RpcResponse::err(
                id,
                ERR_BACKEND,
                format!("Configuration error: {reason}"),
                Some(json!({ "error": "invalid_config", "tool": tool_name })),
            )
        }
        McpError::Backend(_) | McpError::Io(_) => {
            tracing::error!(
                method = "tools/call",
                tool = tool_name,
                outcome = "backend_error"
            );
            RpcResponse::err(
                id,
                ERR_BACKEND,
                format!("Backend operation failed for tool '{tool_name}'"),
                Some(json!({ "error": "backend_error", "tool": tool_name })),
            )
        }
    }
}

fn write_response<W: Write>(writer: &mut W, response: &RpcResponse) -> Result<(), McpError> {
    serde_json::to_writer(&mut *writer, response)
        .map_err(|err| McpError::Backend(format!("failed to encode MCP response: {err}")))?;
    writer.write_all(b"\n")?;
    writer.flush()?;
    Ok(())
}
