//! Typed error definitions for `ourio-mcp`.

use ourio_automation::{AutomationError, ClientError};
use thiserror::Error;

/// Errors returned by `ourio-mcp` server, backend, and configuration operations.
///
/// # Examples
///
/// ```
/// use ourio_mcp::McpError;
///
/// let err = McpError::CapabilityDenied {
///     tool: "ourio_send_input".to_owned(),
///     required: "send_input".to_owned(),
/// };
/// assert!(err.to_string().contains("ourio_send_input"));
/// ```
#[derive(Debug, Error)]
pub enum McpError {
    /// Requested tool requires a capability that was not opted into.
    #[error("capability denied for tool '{tool}': requires '{required}'")]
    CapabilityDenied {
        /// MCP tool name that was denied.
        tool: String,
        /// Capability flag required to invoke the tool.
        required: String,
    },

    /// Tool arguments or request parameters failed strict schema validation.
    #[error("invalid arguments: {0}")]
    InvalidArguments(String),

    /// Target window, workspace, session, tab, or pane was not found.
    #[error("resource not found: {0}")]
    NotFound(String),

    /// Backend does not support the requested operation.
    #[error("unsupported operation: {0}")]
    UnsupportedOperation(String),

    /// Server or CLI configuration is invalid or incomplete.
    #[error("invalid configuration: {0}")]
    InvalidConfig(String),

    /// Underlying automation backend or RPC transport failed.
    #[error("backend error: {0}")]
    Backend(String),

    /// Standard I/O failure while reading or writing stdio JSON-RPC frames.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

impl From<AutomationError> for McpError {
    fn from(err: AutomationError) -> Self {
        match err {
            AutomationError::NotFound(msg) => Self::NotFound(msg),
            AutomationError::InvalidConfig(msg) | AutomationError::InvalidRuntimeDir(msg) => {
                Self::InvalidConfig(msg)
            }
            AutomationError::Io(io_err) => Self::Io(io_err),
            other => Self::Backend(other.to_string()),
        }
    }
}

impl From<ClientError> for McpError {
    fn from(err: ClientError) -> Self {
        match err {
            ClientError::Unauthorized { .. } => Self::CapabilityDenied {
                tool: "automation_rpc".to_owned(),
                required: "automation_control_token".to_owned(),
            },
            ClientError::InvalidParams { message } => {
                if message == "Resource not found" {
                    Self::NotFound(message)
                } else {
                    Self::InvalidArguments(message)
                }
            }
            ClientError::MethodNotFound { message } => Self::UnsupportedOperation(message),
            ClientError::InvalidConfig(msg) => Self::InvalidConfig(msg),
            ClientError::Io(io_err) => Self::Io(io_err),
            other => Self::Backend(other.to_string()),
        }
    }
}
