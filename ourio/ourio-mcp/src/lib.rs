//! Optional stdio JSON-RPC 2.0 MCP server adapter for Ourio automation.
//!
//! `ourio-mcp` exposes Ourio's automation model over the Model Context Protocol (MCP)
//! using synchronous newline-delimited JSON-RPC 2.0 over stdio.
//!
//! By default, launch is fail-closed read-only: only observation tools (`ourio_status`,
//! `ourio_list_windows`, `ourio_list_workspaces`, `ourio_list_sessions`, `ourio_list_tabs`,
//! `ourio_list_panes`) are listed and callable. Mutating control, input injection, and
//! command execution tools require explicit opt-in via [`McpCapabilities`].
//!
//! # Examples
//!
//! ```
//! use ourio_mcp::{InMemoryMcpBackend, McpServer, McpServerConfig};
//! use std::sync::Arc;
//!
//! let backend = Arc::new(InMemoryMcpBackend::new());
//! let mut server = McpServer::new(backend, McpServerConfig::default());
//! let resp = server
//!     .handle_line(br#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#)
//!     .unwrap();
//! let json = serde_json::to_value(resp).unwrap();
//! assert_eq!(json["result"]["tools"].as_array().unwrap().len(), 6);
//! ```

mod backend;
mod capabilities;
pub mod cli;
mod error;
mod protocol;
mod server;
mod socket_backend;
mod tools;

pub use backend::{AutomationBackendAdapter, InMemoryMcpBackend, McpBackend, SplitDirection};
pub use capabilities::{McpCapabilities, ToolCapability};
pub use error::McpError;
pub use protocol::{
    DEFAULT_MAX_FRAME_BYTES, ERR_BACKEND, ERR_CAPABILITY_DENIED, ERR_INTERNAL, ERR_INVALID_PARAMS,
    ERR_INVALID_REQUEST, ERR_METHOD_NOT_FOUND, ERR_NOT_FOUND, ERR_PARSE, ERR_UNSUPPORTED,
    JSONRPC_VERSION, MAX_MAX_FRAME_BYTES, MCP_PROTOCOL_VERSION, MIN_MAX_FRAME_BYTES, RpcResponse,
};
pub use server::{McpServer, McpServerConfig};
pub use socket_backend::SocketMcpBackend;
pub use tools::{MAX_IDENTIFIER_BYTES, MAX_RUN_COMMAND_BYTES, MAX_SEND_INPUT_BYTES};
