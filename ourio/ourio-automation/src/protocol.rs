//! JSON-RPC 2.0 wire types, error codes, request validation, and method routing.

use serde::Serialize;
use serde_json::Value;
use zeroize::Zeroizing;

use crate::auth::CapabilityScope;

/// JSON-RPC 2.0 protocol version string.
pub const JSONRPC_VERSION: &str = "2.0";

/// Ourio automation RPC namespace version.
pub const PROTOCOL_VERSION: &str = "ourio.v1";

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

/// Application-specific Unauthorized error code.
pub const ERR_UNAUTHORIZED: i32 = -32001;

/// Validated incoming JSON-RPC 2.0 request or notification frame.
///
/// Intentionally does not implement `Debug` so tokens and parameters cannot be logged.
pub(crate) struct RpcRequest {
    /// `None` denotes a JSON-RPC 2.0 Notification (no `"id"` member);
    /// `Some(val)` denotes a Request whose `"id"` is `null`, string, or number.
    pub(crate) id: Option<Value>,
    pub(crate) method: String,
    pub(crate) params: Option<Value>,
    pub(crate) token: Option<Zeroizing<String>>,
}

impl RpcRequest {
    /// Returns the presented capability token, if any.
    pub(crate) fn presented_token(&self) -> Option<&str> {
        self.token.as_deref().map(String::as_str)
    }

    /// Returns `true` if this frame is a JSON-RPC 2.0 Notification (omitted `"id"`).
    pub(crate) const fn is_notification(&self) -> bool {
        self.id.is_none()
    }
}

/// Parses and validates a raw JSON-RPC 2.0 frame according to JSON-RPC 2.0 §4–§5.
///
/// Returns `Ok(RpcRequest)` on a structurally valid request/notification, or
/// `Err(Option<RpcResponse>)` when the frame is malformed (`None` only when a
/// structurally invalid notification must not receive a response).
pub(crate) fn parse_rpc_request(raw: &[u8]) -> Result<RpcRequest, Option<RpcResponse>> {
    let raw_value: Value = match serde_json::from_slice(raw) {
        Ok(v) => v,
        Err(_) => {
            tracing::warn!(method = "unknown", scope = "none", outcome = "parse_error");
            return Err(Some(RpcResponse::err(
                Value::Null,
                ERR_PARSE,
                "Parse error",
            )));
        }
    };

    let Value::Object(mut obj) = raw_value else {
        tracing::warn!(
            method = "unknown",
            scope = "none",
            outcome = "invalid_request"
        );
        return Err(Some(RpcResponse::err(
            Value::Null,
            ERR_INVALID_REQUEST,
            "Invalid Request",
        )));
    };

    let id = match obj.remove("id") {
        None => None,
        Some(v @ (Value::Null | Value::String(_) | Value::Number(_))) => Some(v),
        Some(_) => {
            tracing::warn!(
                method = "unknown",
                scope = "none",
                outcome = "invalid_request"
            );
            return Err(Some(RpcResponse::err(
                Value::Null,
                ERR_INVALID_REQUEST,
                "Invalid Request",
            )));
        }
    };

    let jsonrpc_ok = matches!(
        obj.remove("jsonrpc"),
        Some(Value::String(ref ver)) if ver == JSONRPC_VERSION
    );
    let method = match obj.remove("method") {
        Some(Value::String(m)) if !m.is_empty() => Some(m),
        _ => None,
    };

    let (true, Some(method)) = (jsonrpc_ok, method) else {
        tracing::warn!(
            method = "unknown",
            scope = "none",
            outcome = "invalid_request"
        );
        return Err(Some(RpcResponse::err(
            id.unwrap_or(Value::Null),
            ERR_INVALID_REQUEST,
            "Invalid Request",
        )));
    };

    let mut params = match obj.remove("params") {
        None => None,
        Some(v @ (Value::Object(_) | Value::Array(_))) => Some(v),
        Some(_) => {
            tracing::warn!(
                method = "unknown",
                scope = "none",
                outcome = "invalid_request"
            );
            return Err(
                id.map(|req_id| RpcResponse::err(req_id, ERR_INVALID_REQUEST, "Invalid Request"))
            );
        }
    };

    let top_token = match obj.remove("token") {
        Some(Value::String(tok)) => Some(Zeroizing::new(tok)),
        _ => None,
    };

    let token = if top_token.is_some() {
        top_token
    } else if let Some(Value::Object(ref mut map)) = params {
        match map.get("token") {
            Some(Value::String(_)) => match map.remove("token") {
                Some(Value::String(tok)) => Some(Zeroizing::new(tok)),
                _ => None,
            },
            _ => None,
        }
    } else {
        None
    };

    Ok(RpcRequest {
        id,
        method,
        params,
        token,
    })
}

/// Outgoing JSON-RPC 2.0 response frame.
#[derive(Debug, Serialize)]
pub(crate) struct RpcResponse {
    jsonrpc: &'static str,
    id: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<RpcError>,
}

/// JSON-RPC 2.0 error object.
#[derive(Debug, Serialize)]
pub(crate) struct RpcError {
    code: i32,
    message: String,
}

impl RpcResponse {
    pub(crate) fn ok(id: Value, result: Value) -> Self {
        Self {
            jsonrpc: JSONRPC_VERSION,
            id,
            result: Some(result),
            error: None,
        }
    }

    pub(crate) fn err(id: Value, code: i32, message: impl Into<String>) -> Self {
        Self {
            jsonrpc: JSONRPC_VERSION,
            id,
            result: None,
            error: Some(RpcError {
                code,
                message: message.into(),
            }),
        }
    }
}

/// Supported versioned `ourio.v1.*` RPC methods.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RpcMethod {
    Status,
    ListWindows,
    ListWorkspaces,
    ListSessions,
    ListTabs,
    ListPanes,
    FocusWorkspace,
    FocusPane,
    SendInput,
    RunCommand,
}

impl RpcMethod {
    pub(crate) fn parse(name: &str) -> Option<Self> {
        match name {
            "ourio.v1.status" => Some(Self::Status),
            "ourio.v1.list_windows" => Some(Self::ListWindows),
            "ourio.v1.list_workspaces" => Some(Self::ListWorkspaces),
            "ourio.v1.list_sessions" => Some(Self::ListSessions),
            "ourio.v1.list_tabs" => Some(Self::ListTabs),
            "ourio.v1.list_panes" => Some(Self::ListPanes),
            "ourio.v1.focus_workspace" => Some(Self::FocusWorkspace),
            "ourio.v1.focus_pane" => Some(Self::FocusPane),
            "ourio.v1.send_input" => Some(Self::SendInput),
            "ourio.v1.run_command" => Some(Self::RunCommand),
            _ => None,
        }
    }

    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Status => "ourio.v1.status",
            Self::ListWindows => "ourio.v1.list_windows",
            Self::ListWorkspaces => "ourio.v1.list_workspaces",
            Self::ListSessions => "ourio.v1.list_sessions",
            Self::ListTabs => "ourio.v1.list_tabs",
            Self::ListPanes => "ourio.v1.list_panes",
            Self::FocusWorkspace => "ourio.v1.focus_workspace",
            Self::FocusPane => "ourio.v1.focus_pane",
            Self::SendInput => "ourio.v1.send_input",
            Self::RunCommand => "ourio.v1.run_command",
        }
    }

    pub(crate) const fn required_scope(self) -> CapabilityScope {
        match self {
            Self::Status
            | Self::ListWindows
            | Self::ListWorkspaces
            | Self::ListSessions
            | Self::ListTabs
            | Self::ListPanes => CapabilityScope::Observe,
            Self::FocusWorkspace | Self::FocusPane | Self::SendInput | Self::RunCommand => {
                CapabilityScope::Control
            }
        }
    }
}
