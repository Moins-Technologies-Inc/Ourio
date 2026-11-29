//! JSON-RPC 2.0 frame dispatch, capability authorization, and parameter validation.

use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::auth::CapabilityScope;
use crate::backend::{FocusPaneParams, FocusWorkspaceParams, RunCommandParams, SendInputParams};
use crate::error::AutomationError;
use crate::protocol::{
    ERR_INTERNAL, ERR_INVALID_PARAMS, ERR_METHOD_NOT_FOUND, ERR_UNAUTHORIZED, RpcMethod,
    RpcResponse, parse_rpc_request,
};
use crate::server::ServerContext;

/// Outcome of dispatching a single JSON-RPC 2.0 frame.
pub(crate) struct DispatchOutcome {
    /// Optional response frame (`None` for JSON-RPC 2.0 Notifications).
    pub(crate) response: Option<RpcResponse>,
    /// `true` if the frame presented a valid capability token.
    pub(crate) authenticated: bool,
}

pub(crate) fn dispatch_frame(raw: &[u8], ctx: &ServerContext) -> DispatchOutcome {
    let req = match parse_rpc_request(raw) {
        Ok(parsed) => parsed,
        Err(response) => {
            return DispatchOutcome {
                response,
                authenticated: false,
            };
        }
    };

    let is_notification = req.is_notification();
    let id = req.id.clone().unwrap_or(Value::Null);

    let Some(granted_scope) = ctx.tokens.authenticate(req.presented_token()) else {
        let method_label = RpcMethod::parse(&req.method).map_or("unknown", RpcMethod::as_str);
        tracing::warn!(
            method = method_label,
            scope = "none",
            outcome = "unauthorized"
        );
        return DispatchOutcome {
            response: (!is_notification)
                .then(|| RpcResponse::err(id, ERR_UNAUTHORIZED, "Unauthorized")),
            authenticated: false,
        };
    };

    let Some(method) = RpcMethod::parse(&req.method) else {
        tracing::warn!(
            method = "unknown",
            scope = granted_scope.as_str(),
            outcome = "method_not_found"
        );
        return DispatchOutcome {
            response: (!is_notification)
                .then(|| RpcResponse::err(id, ERR_METHOD_NOT_FOUND, "Method not found")),
            authenticated: true,
        };
    };

    let required_scope = method.required_scope();
    if (required_scope == CapabilityScope::Control && !ctx.allow_control)
        || !granted_scope.allows(required_scope)
    {
        tracing::warn!(
            method = method.as_str(),
            scope = granted_scope.as_str(),
            outcome = "unauthorized"
        );
        return DispatchOutcome {
            response: (!is_notification)
                .then(|| RpcResponse::err(id, ERR_UNAUTHORIZED, "Unauthorized")),
            authenticated: true,
        };
    }

    let response = execute_method(method, req.params, id, granted_scope, ctx);
    DispatchOutcome {
        response: (!is_notification).then_some(response),
        authenticated: true,
    }
}

fn execute_method(
    method: RpcMethod,
    params: Option<Value>,
    id: Value,
    scope: CapabilityScope,
    ctx: &ServerContext,
) -> RpcResponse {
    let result = match method {
        RpcMethod::Status => {
            if validate_empty_params(params).is_err() {
                return invalid_params(method, scope, id);
            }
            ctx.backend
                .status(ctx.allow_control)
                .and_then(|v| to_json_value(&v))
        }
        RpcMethod::ListWindows => {
            if validate_empty_params(params).is_err() {
                return invalid_params(method, scope, id);
            }
            ctx.backend.list_windows().and_then(|v| to_json_value(&v))
        }
        RpcMethod::ListWorkspaces => {
            if validate_empty_params(params).is_err() {
                return invalid_params(method, scope, id);
            }
            ctx.backend
                .list_workspaces()
                .and_then(|v| to_json_value(&v))
        }
        RpcMethod::ListSessions => {
            if validate_empty_params(params).is_err() {
                return invalid_params(method, scope, id);
            }
            ctx.backend.list_sessions().and_then(|v| to_json_value(&v))
        }
        RpcMethod::ListTabs => {
            if validate_empty_params(params).is_err() {
                return invalid_params(method, scope, id);
            }
            ctx.backend.list_tabs().and_then(|v| to_json_value(&v))
        }
        RpcMethod::ListPanes => {
            if validate_empty_params(params).is_err() {
                return invalid_params(method, scope, id);
            }
            ctx.backend.list_panes().and_then(|v| to_json_value(&v))
        }
        RpcMethod::FocusWorkspace => match parse_params::<FocusWorkspaceParams>(params)
            .and_then(|p| p.validate().map(|()| p))
        {
            Ok(p) => ctx
                .backend
                .focus_workspace(&p.workspace_id)
                .map(|()| json!({"ok": true})),
            Err(()) => return invalid_params(method, scope, id),
        },
        RpcMethod::FocusPane => {
            match parse_params::<FocusPaneParams>(params).and_then(|p| p.validate().map(|()| p)) {
                Ok(p) => ctx
                    .backend
                    .focus_pane(&p.pane_id)
                    .map(|()| json!({"ok": true})),
                Err(()) => return invalid_params(method, scope, id),
            }
        }
        RpcMethod::SendInput => {
            match parse_params::<SendInputParams>(params).and_then(|p| p.validate().map(|()| p)) {
                Ok(p) => ctx
                    .backend
                    .send_input(&p.pane_id, &p.data)
                    .map(|()| json!({"ok": true})),
                Err(()) => return invalid_params(method, scope, id),
            }
        }
        RpcMethod::RunCommand => {
            match parse_params::<RunCommandParams>(params).and_then(|p| p.validate().map(|()| p)) {
                Ok(p) => ctx
                    .backend
                    .run_command(&p.pane_id, &p.command)
                    .map(|()| json!({"ok": true})),
                Err(()) => return invalid_params(method, scope, id),
            }
        }
    };

    match result {
        Ok(value) => {
            tracing::info!(
                method = method.as_str(),
                scope = scope.as_str(),
                outcome = "ok"
            );
            RpcResponse::ok(id, value)
        }
        Err(AutomationError::NotFound(_)) => {
            tracing::warn!(
                method = method.as_str(),
                scope = scope.as_str(),
                outcome = "not_found"
            );
            RpcResponse::err(id, ERR_INVALID_PARAMS, "Resource not found")
        }
        Err(_) => {
            tracing::warn!(
                method = method.as_str(),
                scope = scope.as_str(),
                outcome = "backend_error"
            );
            RpcResponse::err(id, ERR_INTERNAL, "Internal error")
        }
    }
}

fn invalid_params(method: RpcMethod, scope: CapabilityScope, id: Value) -> RpcResponse {
    tracing::warn!(
        method = method.as_str(),
        scope = scope.as_str(),
        outcome = "invalid_params"
    );
    RpcResponse::err(id, ERR_INVALID_PARAMS, "Invalid params")
}

fn validate_empty_params(params: Option<Value>) -> Result<(), ()> {
    match params {
        None => Ok(()),
        Some(Value::Object(map)) if map.is_empty() => Ok(()),
        Some(Value::Array(arr)) if arr.is_empty() => Ok(()),
        Some(_) => Err(()),
    }
}

fn parse_params<T: DeserializeOwned>(params: Option<Value>) -> Result<T, ()> {
    let value = params.ok_or(())?;
    serde_json::from_value(value).map_err(|_| ())
}

fn to_json_value<T: serde::Serialize>(value: &T) -> Result<Value, AutomationError> {
    serde_json::to_value(value)
        .map_err(|err| AutomationError::Backend(format!("serialization failed: {err}")))
}
