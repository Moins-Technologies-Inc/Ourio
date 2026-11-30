//! Integration tests for `ourio-automation`.

use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use ourio_automation::{
    AutomationConfig, AutomationError, AutomationServer, InMemoryBackend, PaneInfo, SessionInfo,
    TabInfo, WindowInfo, WorkspaceInfo, verify_peer_uid,
};
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;

fn sample_backend() -> Arc<InMemoryBackend> {
    let backend = InMemoryBackend::new();
    backend.seed(
        vec![WindowInfo {
            id: "win-1".to_owned(),
            title: "Main".to_owned(),
            focused: true,
        }],
        vec![WorkspaceInfo {
            id: "ws-1".to_owned(),
            name: "Dev".to_owned(),
            window_id: "win-1".to_owned(),
            focused: false,
        }],
        vec![SessionInfo {
            id: "sess-1".to_owned(),
            name: "main".to_owned(),
            workspace_id: "ws-1".to_owned(),
            active: true,
        }],
        vec![TabInfo {
            id: "tab-1".to_owned(),
            title: "Shell".to_owned(),
            session_id: "sess-1".to_owned(),
            active: true,
        }],
        vec![PaneInfo {
            id: "pane-1".to_owned(),
            title: "zsh".to_owned(),
            tab_id: "tab-1".to_owned(),
            focused: false,
        }],
    );
    Arc::new(backend)
}

fn private_tempdir() -> TempDir {
    let dir = TempDir::new().unwrap();
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    dir
}

fn enabled_config(dir: &TempDir, allow_control: bool) -> AutomationConfig {
    AutomationConfig {
        enabled: true,
        allow_control,
        runtime_dir: Some(dir.path().to_path_buf()),
        io_timeout: Duration::from_secs(2),
        ..AutomationConfig::default()
    }
}

async fn send_raw(socket_path: &std::path::Path, payload: &str) -> Option<String> {
    let mut stream = UnixStream::connect(socket_path).await.unwrap();
    stream.write_all(payload.as_bytes()).await.unwrap();
    stream.flush().await.unwrap();
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    let n = reader.read_line(&mut line).await.unwrap();
    if n == 0 { None } else { Some(line) }
}

async fn rpc_call(socket_path: &std::path::Path, req: &Value) -> Value {
    let mut payload = serde_json::to_string(req).unwrap();
    payload.push('\n');
    let line = send_raw(socket_path, &payload)
        .await
        .expect("server must return a JSON-RPC response line");
    serde_json::from_str(&line).unwrap()
}

#[tokio::test]
async fn disabled_by_default_refuses_bind_and_creates_nothing() {
    let dir = private_tempdir();
    let mut cfg = AutomationConfig::default();
    assert!(!cfg.enabled);
    assert!(!cfg.allow_control);
    cfg.runtime_dir = Some(dir.path().to_path_buf());

    let err = AutomationServer::bind(cfg, sample_backend()).unwrap_err();
    assert!(matches!(err, AutomationError::Disabled));
    assert!(!dir.path().join("ourio").exists());
}

#[tokio::test]
async fn socket_directory_0700_and_socket_file_0600() {
    let dir = private_tempdir();
    let server = AutomationServer::bind(enabled_config(&dir, false), sample_backend()).unwrap();
    let sock_path = server.socket_path().to_path_buf();
    let expected_name = format!("ctl-{}.sock", std::process::id());
    assert_eq!(
        sock_path.file_name().and_then(|s| s.to_str()),
        Some(expected_name.as_str())
    );

    let dir_meta = std::fs::symlink_metadata(dir.path().join("ourio")).unwrap();
    assert_eq!(dir_meta.permissions().mode() & 0o777, 0o700);
    assert_eq!(dir_meta.uid(), std::fs::metadata(dir.path()).unwrap().uid());

    let sock_meta = std::fs::symlink_metadata(&sock_path).unwrap();
    assert_eq!(sock_meta.permissions().mode() & 0o777, 0o600);
}

#[tokio::test]
async fn rejects_relative_dot_dotdot_and_symlink_runtime_dirs() {
    for bad in [
        PathBuf::from("relative/runtime"),
        PathBuf::from("/tmp/./ourio-test"),
        PathBuf::from("/tmp/../tmp"),
    ] {
        let cfg = AutomationConfig {
            enabled: true,
            runtime_dir: Some(bad),
            ..AutomationConfig::default()
        };
        let err = AutomationServer::bind(cfg, sample_backend()).unwrap_err();
        assert!(matches!(err, AutomationError::InvalidRuntimeDir(_)));
    }

    // Symlinked runtime_dir itself
    let base = TempDir::new().unwrap();
    let real_target = base.path().join("real");
    std::fs::create_dir(&real_target).unwrap();
    let link_dir = base.path().join("link");
    symlink(&real_target, &link_dir).unwrap();

    let cfg = AutomationConfig {
        enabled: true,
        runtime_dir: Some(link_dir),
        ..AutomationConfig::default()
    };
    let err = AutomationServer::bind(cfg, sample_backend()).unwrap_err();
    assert!(matches!(err, AutomationError::InvalidRuntimeDir(_)));

    // Symlinked <runtime_dir>/ourio subdir
    let base2 = private_tempdir();
    let decoy = base2.path().join("decoy");
    std::fs::create_dir(&decoy).unwrap();
    symlink(&decoy, base2.path().join("ourio")).unwrap();

    let err2 = AutomationServer::bind(enabled_config(&base2, false), sample_backend()).unwrap_err();
    assert!(matches!(err2, AutomationError::InvalidRuntimeDir(_)));
}

#[tokio::test]
async fn raii_drop_removes_socket_file() {
    let dir = private_tempdir();
    let server = AutomationServer::bind(enabled_config(&dir, false), sample_backend()).unwrap();
    let path = server.socket_path().to_path_buf();
    assert!(path.exists());
    drop(server);
    assert!(!path.exists());

    let server2 = AutomationServer::bind(enabled_config(&dir, false), sample_backend()).unwrap();
    let path2 = server2.socket_path().to_path_buf();
    let handle = server2.spawn();
    assert!(path2.exists());
    handle.shutdown().await;
    assert!(!path2.exists());
}

#[test]
fn peer_uid_verification_rejects_foreign_uid() {
    assert!(verify_peer_uid(1000, 1000).is_ok());
    let err = verify_peer_uid(1001, 1000).unwrap_err();
    assert!(matches!(
        err,
        AutomationError::PeerUidMismatch {
            expected: 1000,
            actual: 1001
        }
    ));
}

#[tokio::test]
async fn observe_scope_allows_read_rpcs_and_rejects_control_rpcs() {
    let dir = private_tempdir();
    let server = AutomationServer::bind(enabled_config(&dir, true), sample_backend()).unwrap();
    let path = server.socket_path().to_path_buf();
    let observe_token = server.tokens().observe().as_str().to_owned();
    let handle = server.spawn();

    for method in [
        "ourio.v1.status",
        "ourio.v1.list_windows",
        "ourio.v1.list_workspaces",
        "ourio.v1.list_sessions",
        "ourio.v1.list_tabs",
        "ourio.v1.list_panes",
    ] {
        let resp = rpc_call(
            &path,
            &json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": method,
                "token": observe_token,
            }),
        )
        .await;
        assert!(
            resp.get("result").is_some(),
            "expected result for {method}, got {resp}"
        );
        assert!(resp.get("error").is_none());
    }

    for (method, params) in [
        ("ourio.v1.focus_workspace", json!({"workspace_id": "ws-1"})),
        ("ourio.v1.focus_pane", json!({"pane_id": "pane-1"})),
        (
            "ourio.v1.send_input",
            json!({"pane_id": "pane-1", "data": "ls\n"}),
        ),
        (
            "ourio.v1.run_command",
            json!({"pane_id": "pane-1", "command": "pwd"}),
        ),
    ] {
        let resp = rpc_call(
            &path,
            &json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": method,
                "params": params,
                "token": observe_token,
            }),
        )
        .await;
        assert_eq!(
            resp["error"]["code"], -32001,
            "expected -32001 for {method}"
        );
    }

    handle.shutdown().await;
}

#[tokio::test]
async fn control_disabled_issues_no_token_and_rejects_control_rpcs() {
    let dir = private_tempdir();
    let server = AutomationServer::bind(enabled_config(&dir, false), sample_backend()).unwrap();
    assert!(server.tokens().control().is_none());
    let path = server.socket_path().to_path_buf();
    let observe_token = server.tokens().observe().as_str().to_owned();
    let handle = server.spawn();

    let resp = rpc_call(
        &path,
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "ourio.v1.focus_pane",
            "params": {"pane_id": "pane-1"},
            "token": observe_token,
        }),
    )
    .await;
    assert_eq!(resp["error"]["code"], -32001);

    handle.shutdown().await;
}

#[tokio::test]
async fn control_token_executes_mutating_rpcs() {
    let dir = private_tempdir();
    let backend = sample_backend();
    let server = AutomationServer::bind(enabled_config(&dir, true), backend.clone()).unwrap();
    let path = server.socket_path().to_path_buf();
    let observe_token = server.tokens().observe().as_str().to_owned();
    let control_token = server
        .tokens()
        .control()
        .expect("control token issued")
        .as_str()
        .to_owned();
    assert_ne!(observe_token, control_token);
    let handle = server.spawn();

    let r1 = rpc_call(
        &path,
        &json!({
            "jsonrpc": "2.0",
            "id": 10,
            "method": "ourio.v1.focus_workspace",
            "params": {"workspace_id": "ws-1"},
            "token": control_token,
        }),
    )
    .await;
    assert!(r1.get("result").is_some());

    let r2 = rpc_call(
        &path,
        &json!({
            "jsonrpc": "2.0",
            "id": 11,
            "method": "ourio.v1.focus_pane",
            "params": {"pane_id": "pane-1"},
            "token": control_token,
        }),
    )
    .await;
    assert!(r2.get("result").is_some());

    let r3 = rpc_call(
        &path,
        &json!({
            "jsonrpc": "2.0",
            "id": 12,
            "method": "ourio.v1.send_input",
            "params": {"pane_id": "pane-1", "data": "echo hi\n"},
            "token": control_token,
        }),
    )
    .await;
    assert!(r3.get("result").is_some());

    let r4 = rpc_call(
        &path,
        &json!({
            "jsonrpc": "2.0",
            "id": 13,
            "method": "ourio.v1.run_command",
            "params": {"pane_id": "pane-1", "command": "uname -a"},
            "token": control_token,
        }),
    )
    .await;
    assert!(r4.get("result").is_some());

    assert_eq!(backend.focused_workspace().as_deref(), Some("ws-1"));
    assert_eq!(backend.focused_pane().as_deref(), Some("pane-1"));
    assert_eq!(
        backend.recorded_inputs(),
        vec![("pane-1".to_owned(), "echo hi\n".to_owned())]
    );
    assert_eq!(
        backend.recorded_commands(),
        vec![("pane-1".to_owned(), "uname -a".to_owned())]
    );

    handle.shutdown().await;
}

#[tokio::test]
async fn missing_invalid_tokens_and_protocol_errors() {
    let dir = private_tempdir();
    let server = AutomationServer::bind(enabled_config(&dir, true), sample_backend()).unwrap();
    let path = server.socket_path().to_path_buf();
    let observe_token = server.tokens().observe().as_str().to_owned();
    let control_token = server.tokens().control().unwrap().as_str().to_owned();
    let handle = server.spawn();

    // Missing token -> -32001
    let missing = rpc_call(
        &path,
        &json!({"jsonrpc": "2.0", "id": 1, "method": "ourio.v1.status"}),
    )
    .await;
    assert_eq!(missing["error"]["code"], -32001);

    // Invalid token -> -32001
    let invalid = rpc_call(
        &path,
        &json!({"jsonrpc": "2.0", "id": 2, "method": "ourio.v1.status", "token": "bad-token"}),
    )
    .await;
    assert_eq!(invalid["error"]["code"], -32001);

    // Malformed JSON -> -32700
    let parse_line = send_raw(&path, "{not valid json\n").await.unwrap();
    let parse_resp: Value = serde_json::from_str(&parse_line).unwrap();
    assert_eq!(parse_resp["error"]["code"], -32700);

    // Invalid JSON-RPC version -> -32600
    let bad_ver = rpc_call(
        &path,
        &json!({"jsonrpc": "1.0", "id": 3, "method": "ourio.v1.status", "token": observe_token}),
    )
    .await;
    assert_eq!(bad_ver["error"]["code"], -32600);

    // Unknown method -> -32601
    let unknown = rpc_call(
        &path,
        &json!({"jsonrpc": "2.0", "id": 4, "method": "ourio.v1.does_not_exist", "token": observe_token}),
    )
    .await;
    assert_eq!(unknown["error"]["code"], -32601);

    // Invalid params -> -32602
    let bad_params = rpc_call(
        &path,
        &json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "ourio.v1.focus_pane",
            "params": {"wrong": 123},
            "token": control_token,
        }),
    )
    .await;
    assert_eq!(bad_params["error"]["code"], -32602);

    handle.shutdown().await;
}

#[tokio::test]
async fn oversized_frame_is_rejected() {
    let dir = private_tempdir();
    let mut cfg = enabled_config(&dir, false);
    cfg.max_frame_bytes = 128;
    let server = AutomationServer::bind(cfg, sample_backend()).unwrap();
    let path = server.socket_path().to_path_buf();
    let handle = server.spawn();

    let huge = format!(
        "{{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"{}\"}}\n",
        "a".repeat(256)
    );
    let resp_line = send_raw(&path, &huge).await.unwrap();
    let resp: Value = serde_json::from_str(&resp_line).unwrap();
    assert!(resp.get("error").is_some());
    assert_eq!(resp["error"]["code"], -32600);

    handle.shutdown().await;
}
