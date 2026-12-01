//! Command-line interface model, token resolution, and output formatting for `ourio-ctl`.

use std::fmt::{self, Write as _};
use std::fs;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

use clap::{Parser, Subcommand};
use serde::Serialize;
use serde_json::json;
use zeroize::{Zeroize, Zeroizing};

use crate::backend::{PaneInfo, ServerStatus, SessionInfo, TabInfo, WindowInfo, WorkspaceInfo};
use crate::client::{AutomationClient, ClientError};

/// Environment variable holding the automation Unix socket path.
pub const ENV_SOCKET: &str = "OURIO_AUTOMATION_SOCKET";

/// Environment variable holding the capability token directly.
pub const ENV_TOKEN: &str = "OURIO_AUTOMATION_TOKEN";

/// Environment variable holding a path to a file containing the capability token.
pub const ENV_TOKEN_FILE: &str = "OURIO_AUTOMATION_TOKEN_FILE";

/// Default CLI RPC timeout in milliseconds.
pub const DEFAULT_TIMEOUT_MS: u64 = 5_000;

/// Maximum allowed size in bytes for a capability token file (`--token-file` / `OURIO_AUTOMATION_TOKEN_FILE`).
pub const MAX_TOKEN_FILE_BYTES: usize = 4096;

/// Parsed CLI arguments for `ourio-ctl`.
///
/// Implements a custom [`fmt::Debug`] that redacts any inline capability token.
#[derive(Parser)]
#[command(
    name = "ourio-ctl",
    version,
    about = "Inspect and control a running Ourio instance over its opt-in automation socket"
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

    /// Emit machine-readable JSON output instead of human-readable text.
    #[arg(long)]
    pub json: bool,

    /// Per-RPC I/O timeout in milliseconds.
    #[arg(long, default_value_t = DEFAULT_TIMEOUT_MS, value_name = "MS")]
    pub timeout_ms: u64,

    /// Automation subcommand to execute.
    #[command(subcommand)]
    pub command: Command,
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
            .field("json", &self.json)
            .field("timeout_ms", &self.timeout_ms)
            .field("command", &self.command)
            .finish()
    }
}

/// Supported `ourio-ctl` subcommands.
#[derive(Subcommand)]
pub enum Command {
    /// Show server status and layout counts (`ourio.v1.status`).
    Status,
    /// List open windows (`ourio.v1.list_windows`).
    #[command(visible_alias = "list-windows")]
    Windows,
    /// List workspaces (`ourio.v1.list_workspaces`).
    #[command(visible_alias = "list-workspaces")]
    Workspaces,
    /// List multiplexer sessions (`ourio.v1.list_sessions`).
    #[command(visible_alias = "list-sessions")]
    Sessions,
    /// List tabs (`ourio.v1.list_tabs`).
    #[command(visible_alias = "list-tabs")]
    Tabs,
    /// List panes (`ourio.v1.list_panes`).
    #[command(visible_alias = "list-panes")]
    Panes,
    /// Focus a workspace by ID (`ourio.v1.focus_workspace`, requires `control` token).
    FocusWorkspace {
        /// Target workspace identifier.
        workspace_id: String,
    },
    /// Focus a pane by ID (`ourio.v1.focus_pane`, requires `control` token).
    FocusPane {
        /// Target pane identifier.
        pane_id: String,
    },
    /// Send raw input text to a pane (`ourio.v1.send_input`, requires `control` token).
    SendInput {
        /// Target pane identifier.
        pane_id: String,
        /// Input payload to send to the pane.
        data: String,
    },
    /// Execute a command in a pane (`ourio.v1.run_command`, requires `control` token).
    RunCommand {
        /// Target pane identifier.
        pane_id: String,
        /// Command line to run in the pane.
        command: String,
    },
}

impl Drop for Command {
    fn drop(&mut self) {
        match self {
            Self::SendInput { data, .. } => data.zeroize(),
            Self::RunCommand { command, .. } => command.zeroize(),
            Self::Status
            | Self::Windows
            | Self::Workspaces
            | Self::Sessions
            | Self::Tabs
            | Self::Panes
            | Self::FocusWorkspace { .. }
            | Self::FocusPane { .. } => {}
        }
    }
}

impl fmt::Debug for Command {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Status => f.write_str("Status"),
            Self::Windows => f.write_str("Windows"),
            Self::Workspaces => f.write_str("Workspaces"),
            Self::Sessions => f.write_str("Sessions"),
            Self::Tabs => f.write_str("Tabs"),
            Self::Panes => f.write_str("Panes"),
            Self::FocusWorkspace { workspace_id } => f
                .debug_struct("FocusWorkspace")
                .field("workspace_id", workspace_id)
                .finish(),
            Self::FocusPane { pane_id } => f
                .debug_struct("FocusPane")
                .field("pane_id", pane_id)
                .finish(),
            Self::SendInput { pane_id, .. } => f
                .debug_struct("SendInput")
                .field("pane_id", pane_id)
                .field("data", &"[REDACTED]")
                .finish(),
            Self::RunCommand { pane_id, .. } => f
                .debug_struct("RunCommand")
                .field("pane_id", pane_id)
                .field("command", &"[REDACTED]")
                .finish(),
        }
    }
}

/// Resolves the capability token using deterministic precedence:
/// `--token` > `--token-file` > `OURIO_AUTOMATION_TOKEN` > `OURIO_AUTOMATION_TOKEN_FILE`.
///
/// The returned token is stored in zeroized memory and trimmed of trailing CR/LF when read from a file.
///
/// ```
/// use ourio_automation::cli::resolve_token;
///
/// let tok = resolve_token(Some("abc"), None, Some("ignored"), None).unwrap();
/// assert_eq!(tok.as_str(), "abc");
/// ```
pub fn resolve_token(
    flag_token: Option<&str>,
    flag_token_file: Option<&Path>,
    env_token: Option<&str>,
    env_token_file: Option<&Path>,
) -> Result<Zeroizing<String>, ClientError> {
    if let Some(raw) = flag_token {
        return validate_non_empty_token(Zeroizing::new(raw.to_owned()));
    }
    if let Some(path) = flag_token_file {
        return read_token_file(path);
    }
    if let Some(raw) = env_token.filter(|v| !v.is_empty()) {
        return validate_non_empty_token(Zeroizing::new(raw.to_owned()));
    }
    if let Some(path) = env_token_file.filter(|p| !p.as_os_str().is_empty()) {
        return read_token_file(path);
    }
    Err(ClientError::InvalidConfig(format!(
        "missing automation token: pass --token, --token-file, {ENV_TOKEN}, or {ENV_TOKEN_FILE}"
    )))
}

/// Resolves the automation Unix domain socket path from `--socket` or `OURIO_AUTOMATION_SOCKET`.
pub fn resolve_socket_path(
    flag_socket: Option<&Path>,
    env_socket: Option<&Path>,
) -> Result<PathBuf, ClientError> {
    if let Some(path) = flag_socket {
        if path.as_os_str().is_empty() {
            return Err(ClientError::InvalidConfig(
                "automation socket path must not be empty".to_owned(),
            ));
        }
        return Ok(path.to_path_buf());
    }
    if let Some(path) = env_socket.filter(|p| !p.as_os_str().is_empty()) {
        return Ok(path.to_path_buf());
    }
    Err(ClientError::InvalidConfig(format!(
        "missing automation socket path: pass --socket or set {ENV_SOCKET}"
    )))
}

fn read_token_file(path: &Path) -> Result<Zeroizing<String>, ClientError> {
    if path.as_os_str().is_empty() {
        return Err(ClientError::InvalidConfig(
            "token file path must not be empty".to_owned(),
        ));
    }
    let file = fs::File::open(path)?;
    let limit = (MAX_TOKEN_FILE_BYTES as u64).saturating_add(1);
    let mut raw = Zeroizing::new(Vec::with_capacity(MAX_TOKEN_FILE_BYTES.saturating_add(1)));
    file.take(limit).read_to_end(&mut raw)?;
    if raw.len() > MAX_TOKEN_FILE_BYTES {
        return Err(ClientError::InvalidConfig(format!(
            "token file exceeded maximum size of {MAX_TOKEN_FILE_BYTES} bytes"
        )));
    }
    let bytes = std::mem::take(&mut *raw);
    let mut token = match String::from_utf8(bytes) {
        Ok(s) => Zeroizing::new(s),
        Err(err) => {
            let _zeroized = Zeroizing::new(err.into_bytes());
            return Err(ClientError::InvalidConfig(
                "token file is not valid UTF-8".to_owned(),
            ));
        }
    };
    let trimmed_len = token.trim_end_matches(['\r', '\n']).len();
    token.truncate(trimmed_len);
    validate_non_empty_token(token)
}

fn validate_non_empty_token(token: Zeroizing<String>) -> Result<Zeroizing<String>, ClientError> {
    if token.is_empty() {
        return Err(ClientError::InvalidConfig(
            "automation token must not be empty".to_owned(),
        ));
    }
    Ok(token)
}

/// Formats [`ServerStatus`] as either human-readable key-value lines or JSON.
pub fn format_status(status: &ServerStatus, json_output: bool) -> Result<String, ClientError> {
    if json_output {
        return to_pretty_json(status);
    }
    Ok(format!(
        "PID:              {}\n\
         Protocol:         {}\n\
         Control Enabled:  {}\n\
         Windows:          {}\n\
         Workspaces:       {}\n\
         Sessions:         {}\n\
         Tabs:             {}\n\
         Panes:            {}",
        status.pid,
        sanitize_human_field(&status.protocol_version),
        status.control_enabled,
        status.windows,
        status.workspaces,
        status.sessions,
        status.tabs,
        status.panes,
    ))
}

/// Formats a slice of [`WindowInfo`] as either tab-separated human output or JSON.
pub fn format_windows(windows: &[WindowInfo], json_output: bool) -> Result<String, ClientError> {
    if json_output {
        return to_pretty_json(windows);
    }
    if windows.is_empty() {
        return Ok("(no windows)".to_owned());
    }
    let mut out = String::from("ID\tFOCUSED\tTITLE");
    for win in windows {
        let _ = write!(
            &mut out,
            "\n{}\t{}\t{}",
            sanitize_human_field(&win.id),
            win.focused,
            sanitize_human_field(&win.title)
        );
    }
    Ok(out)
}

/// Formats a slice of [`WorkspaceInfo`] as either tab-separated human output or JSON.
pub fn format_workspaces(
    workspaces: &[WorkspaceInfo],
    json_output: bool,
) -> Result<String, ClientError> {
    if json_output {
        return to_pretty_json(workspaces);
    }
    if workspaces.is_empty() {
        return Ok("(no workspaces)".to_owned());
    }
    let mut out = String::from("ID\tWINDOW\tFOCUSED\tNAME");
    for ws in workspaces {
        let _ = write!(
            &mut out,
            "\n{}\t{}\t{}\t{}",
            sanitize_human_field(&ws.id),
            sanitize_human_field(&ws.window_id),
            ws.focused,
            sanitize_human_field(&ws.name)
        );
    }
    Ok(out)
}

/// Formats a slice of [`SessionInfo`] as either tab-separated human output or JSON.
pub fn format_sessions(sessions: &[SessionInfo], json_output: bool) -> Result<String, ClientError> {
    if json_output {
        return to_pretty_json(sessions);
    }
    if sessions.is_empty() {
        return Ok("(no sessions)".to_owned());
    }
    let mut out = String::from("ID\tWORKSPACE\tACTIVE\tNAME");
    for sess in sessions {
        let _ = write!(
            &mut out,
            "\n{}\t{}\t{}\t{}",
            sanitize_human_field(&sess.id),
            sanitize_human_field(&sess.workspace_id),
            sess.active,
            sanitize_human_field(&sess.name)
        );
    }
    Ok(out)
}

/// Formats a slice of [`TabInfo`] as either tab-separated human output or JSON.
pub fn format_tabs(tabs: &[TabInfo], json_output: bool) -> Result<String, ClientError> {
    if json_output {
        return to_pretty_json(tabs);
    }
    if tabs.is_empty() {
        return Ok("(no tabs)".to_owned());
    }
    let mut out = String::from("ID\tSESSION\tACTIVE\tTITLE");
    for tab in tabs {
        let _ = write!(
            &mut out,
            "\n{}\t{}\t{}\t{}",
            sanitize_human_field(&tab.id),
            sanitize_human_field(&tab.session_id),
            tab.active,
            sanitize_human_field(&tab.title)
        );
    }
    Ok(out)
}

/// Formats a slice of [`PaneInfo`] as either tab-separated human output or JSON.
pub fn format_panes(panes: &[PaneInfo], json_output: bool) -> Result<String, ClientError> {
    if json_output {
        return to_pretty_json(panes);
    }
    if panes.is_empty() {
        return Ok("(no panes)".to_owned());
    }
    let mut out = String::from("ID\tTAB\tFOCUSED\tTITLE");
    for pane in panes {
        let _ = write!(
            &mut out,
            "\n{}\t{}\t{}\t{}",
            sanitize_human_field(&pane.id),
            sanitize_human_field(&pane.tab_id),
            pane.focused,
            sanitize_human_field(&pane.title)
        );
    }
    Ok(out)
}

/// Formats a successful control action confirmation without echoing sensitive payloads.
pub fn format_action_ok(
    action: &str,
    target: &str,
    json_output: bool,
) -> Result<String, ClientError> {
    if json_output {
        return to_pretty_json(&json!({
            "ok": true,
            "action": action,
            "target": target,
        }));
    }
    Ok(format!(
        "ok: {} {}",
        sanitize_human_field(action),
        sanitize_human_field(target)
    ))
}

fn is_unsafe_terminal_char(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'
        )
}

fn sanitize_human_field(value: &str) -> String {
    value
        .chars()
        .map(|c| if is_unsafe_terminal_char(c) { ' ' } else { c })
        .collect()
}

/// Executes a parsed [`Command`] against `client` and returns the formatted output string.
pub async fn execute_command(
    client: &AutomationClient,
    command: &Command,
    json_output: bool,
) -> Result<String, ClientError> {
    match command {
        Command::Status => {
            let status = client.status().await?;
            format_status(&status, json_output)
        }
        Command::Windows => {
            let windows = client.list_windows().await?;
            format_windows(&windows, json_output)
        }
        Command::Workspaces => {
            let workspaces = client.list_workspaces().await?;
            format_workspaces(&workspaces, json_output)
        }
        Command::Sessions => {
            let sessions = client.list_sessions().await?;
            format_sessions(&sessions, json_output)
        }
        Command::Tabs => {
            let tabs = client.list_tabs().await?;
            format_tabs(&tabs, json_output)
        }
        Command::Panes => {
            let panes = client.list_panes().await?;
            format_panes(&panes, json_output)
        }
        Command::FocusWorkspace { workspace_id } => {
            client.focus_workspace(workspace_id).await?;
            format_action_ok("focus_workspace", workspace_id, json_output)
        }
        Command::FocusPane { pane_id } => {
            client.focus_pane(pane_id).await?;
            format_action_ok("focus_pane", pane_id, json_output)
        }
        Command::SendInput { pane_id, data } => {
            client.send_input(pane_id, data).await?;
            format_action_ok("send_input", pane_id, json_output)
        }
        Command::RunCommand { pane_id, command } => {
            client.run_command(pane_id, command).await?;
            format_action_ok("run_command", pane_id, json_output)
        }
    }
}

/// Builds an [`AutomationClient`] from parsed [`Cli`] arguments and environment fallbacks,
/// then executes the requested subcommand.
pub async fn run_cli(cli: &Cli) -> Result<String, ClientError> {
    if cli.timeout_ms == 0 {
        return Err(ClientError::InvalidConfig(
            "timeout_ms must be greater than 0".to_owned(),
        ));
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

    let client = AutomationClient::new(socket_path, token.as_str())
        .with_timeout(Duration::from_millis(cli.timeout_ms));

    execute_command(&client, &cli.command, cli.json).await
}

fn to_pretty_json<T: Serialize + ?Sized>(value: &T) -> Result<String, ClientError> {
    serde_json::to_string_pretty(value)
        .map_err(|err| ClientError::InvalidResponse(format!("JSON formatting failed: {err}")))
}
