//! Command-line interface for the `ourio-mcp` stdio MCP server binary.

use std::fmt;
use std::io::{self, BufReader};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use clap::Parser;
use ourio_automation::cli::{
    ENV_SOCKET, ENV_TOKEN, ENV_TOKEN_FILE, resolve_socket_path, resolve_token,
};
use ourio_automation::{MAX_IO_TIMEOUT, MIN_IO_TIMEOUT};
use zeroize::{Zeroize, Zeroizing};

use crate::capabilities::McpCapabilities;
use crate::error::McpError;
use crate::protocol::{DEFAULT_MAX_FRAME_BYTES, MAX_MAX_FRAME_BYTES, MIN_MAX_FRAME_BYTES};
use crate::server::{McpServer, McpServerConfig};
use crate::socket_backend::SocketMcpBackend;

/// Default per-RPC I/O timeout in milliseconds when talking to `ourio-automation`.
pub const DEFAULT_TIMEOUT_MS: u64 = 5_000;

/// Parsed CLI arguments for `ourio-mcp`.
///
/// All mutating capabilities default to `false` (fail-closed read-only mode).
/// Implements a custom [`fmt::Debug`] that redacts inline capability tokens and zeroizes
/// them on [`Drop`].
///
/// # Examples
///
/// ```
/// use clap::Parser;
/// use ourio_mcp::cli::Cli;
/// use ourio_mcp::McpCapabilities;
///
/// let cli = Cli::try_parse_from(["ourio-mcp"]).unwrap();
/// assert_eq!(cli.capabilities(), McpCapabilities::read_only());
/// ```
#[derive(Parser)]
#[command(
    name = "ourio-mcp",
    version,
    about = "Optional stdio JSON-RPC 2.0 MCP server adapter for Ourio automation"
)]
pub struct Cli {
    /// Path to the Ourio automation Unix domain socket (fallback: `OURIO_AUTOMATION_SOCKET`).
    #[arg(long, value_name = "PATH")]
    pub socket: Option<PathBuf>,

    /// Capability token value (fallback: `OURIO_AUTOMATION_TOKEN`).
    #[arg(long, value_name = "TOKEN", conflicts_with = "token_file")]
    pub token: Option<String>,

    /// Path to a file containing the capability token (fallback: `OURIO_AUTOMATION_TOKEN_FILE`).
    #[arg(long, value_name = "PATH", conflicts_with = "token")]
    pub token_file: Option<PathBuf>,

    /// Opt in to layout and navigation control tools (`open_workspace`, `switch_workspace`,
    /// `new_tab`, `split_pane`, `focus_pane`). Disabled by default.
    #[arg(long)]
    pub enable_control: bool,

    /// Opt in to `ourio_send_input` raw text injection. Disabled by default.
    #[arg(long)]
    pub enable_send_input: bool,

    /// Opt in to `ourio_run_command` command execution. Disabled by default.
    #[arg(long)]
    pub enable_run_command: bool,

    /// Per-RPC I/O timeout in milliseconds.
    #[arg(long, default_value_t = DEFAULT_TIMEOUT_MS, value_name = "MS")]
    pub timeout_ms: u64,

    /// Maximum incoming stdio JSON-RPC frame size in bytes.
    #[arg(long, default_value_t = DEFAULT_MAX_FRAME_BYTES, value_name = "BYTES")]
    pub max_frame_bytes: usize,
}

impl Cli {
    /// Converts the CLI opt-in flags into [`McpCapabilities`].
    ///
    /// # Examples
    ///
    /// ```
    /// use clap::Parser;
    /// use ourio_mcp::cli::Cli;
    ///
    /// let cli = Cli::try_parse_from(["ourio-mcp", "--enable-control"]).unwrap();
    /// assert!(cli.capabilities().control);
    /// assert!(!cli.capabilities().send_input);
    /// assert!(!cli.capabilities().run_command);
    /// ```
    #[must_use]
    pub const fn capabilities(&self) -> McpCapabilities {
        McpCapabilities {
            control: self.enable_control,
            send_input: self.enable_send_input,
            run_command: self.enable_run_command,
        }
    }
}

impl Drop for Cli {
    fn drop(&mut self) {
        if let Some(ref mut token) = self.token {
            token.zeroize();
        }
    }
}

impl fmt::Debug for Cli {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Cli")
            .field("socket", &self.socket)
            .field("token", &self.token.as_ref().map(|_| "[REDACTED]"))
            .field("token_file", &self.token_file)
            .field("enable_control", &self.enable_control)
            .field("enable_send_input", &self.enable_send_input)
            .field("enable_run_command", &self.enable_run_command)
            .field("timeout_ms", &self.timeout_ms)
            .field("max_frame_bytes", &self.max_frame_bytes)
            .finish()
    }
}

/// Resolves socket and token settings from [`Cli`] and environment variables, then runs
/// the synchronous MCP server loop over `stdin` / `stdout`.
///
/// # Errors
///
/// Returns [`McpError::InvalidConfig`] if `timeout_ms` is outside `[10 ms, 300 s]`,
/// `max_frame_bytes` is outside `[MIN_MAX_FRAME_BYTES, MAX_MAX_FRAME_BYTES]`, or the
/// socket path / capability token cannot be resolved. Returns [`McpError::Io`] or
/// [`McpError::Backend`] if stdio framing fails.
pub fn run_stdio(cli: &Cli) -> Result<(), McpError> {
    let io_timeout = Duration::from_millis(cli.timeout_ms);
    if !(MIN_IO_TIMEOUT..=MAX_IO_TIMEOUT).contains(&io_timeout) {
        return Err(McpError::InvalidConfig(format!(
            "timeout_ms must be between {} and {} ms",
            MIN_IO_TIMEOUT.as_millis(),
            MAX_IO_TIMEOUT.as_millis()
        )));
    }
    if !(MIN_MAX_FRAME_BYTES..=MAX_MAX_FRAME_BYTES).contains(&cli.max_frame_bytes) {
        return Err(McpError::InvalidConfig(format!(
            "max_frame_bytes must be between {MIN_MAX_FRAME_BYTES} and {MAX_MAX_FRAME_BYTES} bytes"
        )));
    }

    let env_socket = std::env::var_os(ENV_SOCKET).map(PathBuf::from);
    let socket_path = resolve_socket_path(cli.socket.as_deref(), env_socket.as_deref())?;

    let env_token = std::env::var(ENV_TOKEN).ok().map(Zeroizing::new);
    let env_token_file = std::env::var_os(ENV_TOKEN_FILE).map(PathBuf::from);
    let token = resolve_token(
        cli.token.as_deref(),
        cli.token_file.as_deref(),
        env_token.as_deref().map(String::as_str),
        env_token_file.as_deref(),
    )?;

    let backend = Arc::new(SocketMcpBackend::new(
        &socket_path,
        token.as_str(),
        io_timeout,
    )?);
    drop(token);

    let config = McpServerConfig {
        capabilities: cli.capabilities(),
        max_frame_bytes: cli.max_frame_bytes,
    };

    let mut server = McpServer::new(backend, config);
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut reader = BufReader::new(stdin.lock());
    let mut writer = stdout.lock();
    server.serve(&mut reader, &mut writer)
}
