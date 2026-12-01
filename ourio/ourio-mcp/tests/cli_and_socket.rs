//! Integration tests for CLI flags and end-to-end SocketMcpBackend against AutomationServer.

use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;
use std::time::Duration;

use clap::Parser;
use ourio_automation::{
    AutomationConfig, AutomationServer, InMemoryBackend, PaneInfo, SessionInfo, TabInfo,
    WindowInfo, WorkspaceInfo,
};
use ourio_mcp::cli::{Cli, run_stdio};
use ourio_mcp::{
    ERR_CAPABILITY_DENIED, ERR_NOT_FOUND, ERR_UNSUPPORTED, McpCapabilities, McpError, McpServer,
    McpServerConfig, SocketMcpBackend,
};
use serde_json::{Value, json};
use tempfile::TempDir;

#[test]
fn cli_defaults_are_fail_closed_read_only() {
    let cli = Cli::try_parse_from(["ourio-mcp"]).unwrap();
    assert_eq!(cli.capabilities(), McpCapabilities::read_only());
    assert!(!cli.enable_control);
    assert!(!cli.enable_send_input);
    assert!(!cli.enable_run_command);
}

#[test]
fn cli_capability_flags_opt_in_independently() {
    let cli =
        Cli::try_parse_from(["ourio-mcp", "--enable-control", "--enable-run-command"]).unwrap();
    assert_eq!(
        cli.capabilities(),
        McpCapabilities {
            control: true,
            send_input: false,
            run_command: true,
        }
    );
}

#[test]
fn socket_backend_bridges_mcp_server_to_real_automation_server() {
    let dir = TempDir::new().unwrap();
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();

    let host_backend = Arc::new(InMemoryBackend::new());
    host_backend.seed(
        vec![WindowInfo {
            id: "win-1".to_owned(),
            title: "Ourio".to_owned(),
            focused: true,
        }],
        vec![WorkspaceInfo {
            id: "ws-1".to_owned(),
            name: "Main".to_owned(),
            window_id: "win-1".to_owned(),
            focused: false,
        }],
        vec![SessionInfo {
            id: "sess-1".to_owned(),
            name: "default".to_owned(),
            workspace_id: "ws-1".to_owned(),
            active: true,
        }],
        vec![TabInfo {
            id: "tab-1".to_owned(),
            title: "zsh".to_owned(),
            session_id: "sess-1".to_owned(),
            active: true,
        }],
        vec![PaneInfo {
            id: "pane-1".to_owned(),
            title: "shell".to_owned(),
            tab_id: "tab-1".to_owned(),
            focused: false,
        }],
    );

    let server_rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();

    let (socket_path, control_token, handle) = server_rt.block_on(async {
        let cfg = AutomationConfig {
            enabled: true,
            allow_control: true,
            runtime_dir: Some(dir.path().to_path_buf()),
            io_timeout: Duration::from_secs(2),
            ..AutomationConfig::default()
        };
        let server = AutomationServer::bind(cfg, host_backend.clone()).unwrap();
        let path = server.socket_path().to_path_buf();
        let token = server.tokens().control().unwrap().as_str().to_owned();
        let handle = server.spawn();
        (path, token, handle)
    });

    let socket_backend = Arc::new(
        SocketMcpBackend::new(&socket_path, &control_token, Duration::from_secs(2)).unwrap(),
    );
    let mut mcp = McpServer::new(
        socket_backend,
        McpServerConfig {
            capabilities: McpCapabilities::all(),
            ..McpServerConfig::default()
        },
    );

    let status_req = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": { "name": "ourio_status", "arguments": {} }
    });
    let status_resp =
        serde_json::to_value(mcp.handle_line(status_req.to_string().as_bytes()).unwrap()).unwrap();
    assert_eq!(status_resp["result"]["isError"], false);

    let switch_req = json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "tools/call",
        "params": { "name": "ourio_switch_workspace", "arguments": { "workspace_id": "ws-1" } }
    });
    let switch_resp =
        serde_json::to_value(mcp.handle_line(switch_req.to_string().as_bytes()).unwrap()).unwrap();
    assert_eq!(switch_resp["result"]["isError"], false);
    assert_eq!(host_backend.focused_workspace().as_deref(), Some("ws-1"));

    let cmd_req = json!({
        "jsonrpc": "2.0",
        "id": 3,
        "method": "tools/call",
        "params": { "name": "ourio_run_command", "arguments": { "pane_id": "pane-1", "command": "echo mcp" } }
    });
    let cmd_resp =
        serde_json::to_value(mcp.handle_line(cmd_req.to_string().as_bytes()).unwrap()).unwrap();
    assert_eq!(cmd_resp["result"]["isError"], false);
    assert_eq!(
        host_backend.recorded_commands(),
        vec![("pane-1".to_owned(), "echo mcp".to_owned())]
    );

    server_rt.block_on(handle.shutdown());
}

fn spawn_test_server_seeded() -> (
    TempDir,
    Arc<InMemoryBackend>,
    std::path::PathBuf,
    String,
    String,
    ourio_automation::AutomationHandle,
) {
    let dir = TempDir::new().unwrap();
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();

    let host_backend = Arc::new(InMemoryBackend::new());
    host_backend.seed(
        vec![WindowInfo {
            id: "win-1".to_owned(),
            title: "Ourio".to_owned(),
            focused: true,
        }],
        vec![WorkspaceInfo {
            id: "ws-1".to_owned(),
            name: "Main".to_owned(),
            window_id: "win-1".to_owned(),
            focused: false,
        }],
        vec![SessionInfo {
            id: "sess-1".to_owned(),
            name: "default".to_owned(),
            workspace_id: "ws-1".to_owned(),
            active: true,
        }],
        vec![TabInfo {
            id: "tab-1".to_owned(),
            title: "zsh".to_owned(),
            session_id: "sess-1".to_owned(),
            active: true,
        }],
        vec![PaneInfo {
            id: "pane-1".to_owned(),
            title: "shell".to_owned(),
            tab_id: "tab-1".to_owned(),
            focused: false,
        }],
    );

    let cfg = AutomationConfig {
        enabled: true,
        allow_control: true,
        runtime_dir: Some(dir.path().to_path_buf()),
        io_timeout: Duration::from_secs(2),
        ..AutomationConfig::default()
    };
    let server = AutomationServer::bind(cfg, host_backend.clone()).unwrap();
    let path = server.socket_path().to_path_buf();
    let observe_tok = server.tokens().observe().as_str().to_owned();
    let control_tok = server.tokens().control().unwrap().as_str().to_owned();
    let handle = server.spawn();
    (dir, host_backend, path, observe_tok, control_tok, handle)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn socket_backend_works_and_drops_inside_active_tokio_runtime() {
    let (_dir, host_backend, socket_path, _obs_tok, ctl_tok, handle) = spawn_test_server_seeded();

    let socket_backend =
        Arc::new(SocketMcpBackend::new(&socket_path, &ctl_tok, Duration::from_secs(2)).unwrap());
    let mut mcp = McpServer::new(
        socket_backend,
        McpServerConfig {
            capabilities: McpCapabilities::all(),
            ..McpServerConfig::default()
        },
    );

    let status_req = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": { "name": "ourio_status", "arguments": {} }
    });
    let status_resp =
        serde_json::to_value(mcp.handle_line(status_req.to_string().as_bytes()).unwrap()).unwrap();
    assert_eq!(status_resp["result"]["isError"], false);

    let switch_req = json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "tools/call",
        "params": { "name": "ourio_switch_workspace", "arguments": { "workspace_id": "ws-1" } }
    });
    let switch_resp =
        serde_json::to_value(mcp.handle_line(switch_req.to_string().as_bytes()).unwrap()).unwrap();
    assert_eq!(switch_resp["result"]["isError"], false);
    assert_eq!(host_backend.focused_workspace().as_deref(), Some("ws-1"));

    // Dropping McpServer and SocketMcpBackend inside an active Tokio runtime must never panic.
    drop(mcp);
    handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn socket_backend_status_masks_control_enabled_when_mcp_is_read_only() {
    let (_dir, _host_backend, socket_path, obs_tok, _ctl_tok, handle) = spawn_test_server_seeded();

    let socket_backend =
        Arc::new(SocketMcpBackend::new(&socket_path, &obs_tok, Duration::from_secs(2)).unwrap());
    let mut mcp = McpServer::new(socket_backend, McpServerConfig::default());

    let status_req = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": { "name": "ourio_status", "arguments": {} }
    });
    let status_resp =
        serde_json::to_value(mcp.handle_line(status_req.to_string().as_bytes()).unwrap()).unwrap();
    let text = status_resp["result"]["content"][0]["text"]
        .as_str()
        .unwrap();
    let status_json: Value = serde_json::from_str(text).unwrap();
    assert_eq!(status_json["control_enabled"], false);

    drop(mcp);
    handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn socket_backend_hides_extended_layout_tools_and_maps_unauthorized_and_not_found() {
    let (_dir, _host_backend, socket_path, obs_tok, ctl_tok, handle) = spawn_test_server_seeded();

    let obs_backend =
        Arc::new(SocketMcpBackend::new(&socket_path, &obs_tok, Duration::from_secs(2)).unwrap());
    let mut obs_mcp = McpServer::new(
        obs_backend,
        McpServerConfig {
            capabilities: McpCapabilities::all(),
            ..McpServerConfig::default()
        },
    );

    let list_req = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" });
    let list_resp = serde_json::to_value(
        obs_mcp
            .handle_line(list_req.to_string().as_bytes())
            .unwrap(),
    )
    .unwrap();
    let names: Vec<&str> = list_resp["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert!(!names.contains(&"ourio_open_workspace"));
    assert!(!names.contains(&"ourio_new_tab"));
    assert!(!names.contains(&"ourio_split_pane"));
    assert!(names.contains(&"ourio_switch_workspace"));

    // Calling unsupported extended layout tool fails closed with ERR_UNSUPPORTED.
    let open_ws = json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "tools/call",
        "params": { "name": "ourio_open_workspace", "arguments": { "name": "ops" } }
    });
    let open_resp =
        serde_json::to_value(obs_mcp.handle_line(open_ws.to_string().as_bytes()).unwrap()).unwrap();
    assert_eq!(open_resp["error"]["code"], ERR_UNSUPPORTED);

    // Unauthorized RPC maps to static capability label, never raw server text.
    let unauth_req = json!({
        "jsonrpc": "2.0",
        "id": 3,
        "method": "tools/call",
        "params": { "name": "ourio_switch_workspace", "arguments": { "workspace_id": "ws-1" } }
    });
    let unauth_resp = serde_json::to_value(
        obs_mcp
            .handle_line(unauth_req.to_string().as_bytes())
            .unwrap(),
    )
    .unwrap();
    assert_eq!(unauth_resp["error"]["code"], ERR_CAPABILITY_DENIED);
    assert_eq!(
        unauth_resp["error"]["data"]["required_capability"],
        "automation_control_token"
    );

    // Resource not found from server maps to ERR_NOT_FOUND.
    let ctl_backend =
        Arc::new(SocketMcpBackend::new(&socket_path, &ctl_tok, Duration::from_secs(2)).unwrap());
    let mut ctl_mcp = McpServer::new(
        ctl_backend,
        McpServerConfig {
            capabilities: McpCapabilities::all(),
            ..McpServerConfig::default()
        },
    );
    let nf_req = json!({
        "jsonrpc": "2.0",
        "id": 4,
        "method": "tools/call",
        "params": { "name": "ourio_switch_workspace", "arguments": { "workspace_id": "ws-missing" } }
    });
    let nf_resp =
        serde_json::to_value(ctl_mcp.handle_line(nf_req.to_string().as_bytes()).unwrap()).unwrap();
    assert_eq!(nf_resp["error"]["code"], ERR_NOT_FOUND);

    drop(obs_mcp);
    drop(ctl_mcp);
    handle.shutdown().await;
}

#[test]
fn socket_backend_and_cli_reject_out_of_range_timeout_and_max_frame_bytes() {
    let low_timeout = SocketMcpBackend::new(
        "/run/user/1000/ourio/ctl-1.sock",
        "placeholder-value",
        Duration::from_millis(9),
    );
    assert!(matches!(low_timeout, Err(McpError::InvalidConfig(_))));

    let high_timeout = SocketMcpBackend::new(
        "/run/user/1000/ourio/ctl-1.sock",
        "placeholder-value",
        Duration::from_secs(301),
    );
    assert!(matches!(high_timeout, Err(McpError::InvalidConfig(_))));

    let cli_low_timeout = Cli::try_parse_from(["ourio-mcp", "--timeout-ms", "5"]).unwrap();
    assert!(matches!(
        run_stdio(&cli_low_timeout),
        Err(McpError::InvalidConfig(_))
    ));

    let cli_high_timeout = Cli::try_parse_from(["ourio-mcp", "--timeout-ms", "300001"]).unwrap();
    assert!(matches!(
        run_stdio(&cli_high_timeout),
        Err(McpError::InvalidConfig(_))
    ));

    let cli_low_frame = Cli::try_parse_from(["ourio-mcp", "--max-frame-bytes", "512"]).unwrap();
    assert!(matches!(
        run_stdio(&cli_low_frame),
        Err(McpError::InvalidConfig(_))
    ));

    let cli_high_frame =
        Cli::try_parse_from(["ourio-mcp", "--max-frame-bytes", "2097152"]).unwrap();
    assert!(matches!(
        run_stdio(&cli_high_frame),
        Err(McpError::InvalidConfig(_))
    ));
}
