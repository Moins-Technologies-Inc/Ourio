//! Security, lifecycle, and JSON-RPC 2.0 protocol regression tests for `ourio-automation`.

use std::fs::Permissions;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::os::unix::net::UnixListener as StdUnixListener;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use ourio_automation::{
    AutomationConfig, AutomationError, AutomationServer, InMemoryBackend, PaneInfo, SessionInfo,
    TabInfo, WindowInfo, WorkspaceInfo,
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
        vec![
            WorkspaceInfo {
                id: "ws-1".to_owned(),
                name: "Dev".to_owned(),
                window_id: "win-1".to_owned(),
                focused: false,
            },
            WorkspaceInfo {
                id: "ws-bad\nid".to_owned(),
                name: "Bad".to_owned(),
                window_id: "win-1".to_owned(),
                focused: false,
            },
            WorkspaceInfo {
                id: "w".repeat(257),
                name: "Long".to_owned(),
                window_id: "win-1".to_owned(),
                focused: false,
            },
        ],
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
        vec![
            PaneInfo {
                id: "pane-1".to_owned(),
                title: "zsh".to_owned(),
                tab_id: "tab-1".to_owned(),
                focused: false,
            },
            PaneInfo {
                id: "pane\x1b1".to_owned(),
                title: "bad".to_owned(),
                tab_id: "tab-1".to_owned(),
                focused: false,
            },
            PaneInfo {
                id: "p".repeat(257),
                title: "long".to_owned(),
                tab_id: "tab-1".to_owned(),
                focused: false,
            },
        ],
    );
    Arc::new(backend)
}

fn private_tempdir() -> TempDir {
    let dir = TempDir::new().unwrap();
    std::fs::set_permissions(dir.path(), Permissions::from_mode(0o700)).unwrap();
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

// --- A-F1: runtime_dir validation (trailing slash, symlink ancestor, permissive mode) ---

#[tokio::test]
async fn af1_rejects_trailing_slash_on_runtime_dir() {
    let dir = private_tempdir();
    let with_slash = PathBuf::from(format!("{}/", dir.path().display()));
    let cfg = AutomationConfig {
        enabled: true,
        runtime_dir: Some(with_slash),
        io_timeout: Duration::from_secs(2),
        ..AutomationConfig::default()
    };
    let err = AutomationServer::bind(cfg, sample_backend()).unwrap_err();
    assert!(matches!(err, AutomationError::InvalidRuntimeDir(_)));
}

#[tokio::test]
async fn af1_rejects_symlink_ancestor_in_runtime_dir() {
    let base = TempDir::new().unwrap();
    let real_parent = base.path().join("real_parent");
    std::fs::create_dir(&real_parent).unwrap();
    std::fs::set_permissions(&real_parent, Permissions::from_mode(0o700)).unwrap();
    let child = real_parent.join("child");
    std::fs::create_dir(&child).unwrap();
    std::fs::set_permissions(&child, Permissions::from_mode(0o700)).unwrap();

    let link_parent = base.path().join("link_parent");
    symlink(&real_parent, &link_parent).unwrap();

    let cfg = AutomationConfig {
        enabled: true,
        runtime_dir: Some(link_parent.join("child")),
        io_timeout: Duration::from_secs(2),
        ..AutomationConfig::default()
    };
    let err = AutomationServer::bind(cfg, sample_backend()).unwrap_err();
    assert!(matches!(err, AutomationError::InvalidRuntimeDir(_)));
}

#[tokio::test]
async fn af1_rejects_world_or_group_accessible_runtime_dir() {
    for mode in [0o777, 0o775, 0o755, 0o750, 0o707] {
        let dir = private_tempdir();
        std::fs::set_permissions(dir.path(), Permissions::from_mode(mode)).unwrap();
        let err =
            AutomationServer::bind(enabled_config(&dir, false), sample_backend()).unwrap_err();
        assert!(
            matches!(err, AutomationError::InvalidRuntimeDir(_)),
            "expected InvalidRuntimeDir for mode {mode:o}, got {err:?}"
        );
    }
}

// --- A-F2 / B-F4: live socket protection & inode-checked SocketGuard ---

#[tokio::test]
async fn af2_bf4_refuses_to_unlink_live_listener_socket() {
    let dir = private_tempdir();
    let ourio_dir = dir.path().join("ourio");
    std::fs::create_dir(&ourio_dir).unwrap();
    std::fs::set_permissions(&ourio_dir, Permissions::from_mode(0o700)).unwrap();
    let sock_path = ourio_dir.join(format!("ctl-{}.sock", std::process::id()));

    let live_listener = StdUnixListener::bind(&sock_path).unwrap();
    std::fs::set_permissions(&sock_path, Permissions::from_mode(0o600)).unwrap();

    let err = AutomationServer::bind(enabled_config(&dir, false), sample_backend()).unwrap_err();
    assert!(
        matches!(
            err,
            AutomationError::InvalidRuntimeDir(_) | AutomationError::Io(_)
        ),
        "expected bind failure against live socket, got {err:?}"
    );
    // The original live listener must still be reachable on disk.
    assert!(sock_path.exists());
    let _client = std::os::unix::net::UnixStream::connect(&sock_path).unwrap();
    drop(live_listener);
}

#[tokio::test]
async fn af2_bf4_socket_guard_does_not_unlink_replaced_inode() {
    let dir = private_tempdir();
    let server = AutomationServer::bind(enabled_config(&dir, false), sample_backend()).unwrap();
    let sock_path = server.socket_path().to_path_buf();

    // Replace the socket file with a different Unix socket (new inode).
    std::fs::remove_file(&sock_path).unwrap();
    let replacement = StdUnixListener::bind(&sock_path).unwrap();

    drop(server);

    assert!(
        sock_path.exists(),
        "SocketGuard must not unlink a socket with a different inode"
    );
    drop(replacement);
}

// --- B-F1: JoinSet shutdown drains/aborts active connections ---

#[tokio::test]
async fn bf1_shutdown_aborts_active_connections_and_blocks_post_shutdown_rpc() {
    let dir = private_tempdir();
    let backend = sample_backend();
    let server = AutomationServer::bind(enabled_config(&dir, true), backend.clone()).unwrap();
    let path = server.socket_path().to_path_buf();
    let control_token = server.tokens().control().unwrap().as_str().to_owned();
    let handle = server.spawn();

    // Open and authenticate a persistent connection.
    let mut stream = UnixStream::connect(&path).await.unwrap();
    let auth_req = format!(
        "{}\n",
        json!({"jsonrpc": "2.0", "id": 1, "method": "ourio.v1.status", "token": control_token})
    );
    stream.write_all(auth_req.as_bytes()).await.unwrap();
    stream.flush().await.unwrap();
    let mut reader = BufReader::new(stream);
    let mut resp_line = String::new();
    let n = reader.read_line(&mut resp_line).await.unwrap();
    assert!(n > 0);

    // Shutdown the server while the connection is still open.
    handle.shutdown().await;

    // Attempt to send a mutating RPC on the previously open connection.
    let post_req = format!(
        "{}\n",
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "ourio.v1.focus_pane",
            "params": {"pane_id": "pane-1"},
            "token": control_token,
        })
    );
    let stream = reader.into_inner();
    let (read_half, mut write_half) = stream.into_split();
    let _ = write_half.write_all(post_req.as_bytes()).await;
    let _ = write_half.flush().await;

    let mut post_reader = BufReader::new(read_half);
    let mut post_line = String::new();
    let read_res = post_reader.read_line(&mut post_line).await;
    assert!(
        matches!(read_res, Ok(0) | Err(_)),
        "expected closed connection after shutdown, got {read_res:?} {post_line:?}"
    );
    assert!(
        backend.focused_pane().is_none(),
        "post-shutdown RPC must never execute"
    );
}

// --- A-F3 / B-F2: JSON-RPC 2.0 compliance (non-object, notifications, id types, params) ---

#[tokio::test]
async fn af3_bf2_non_object_and_batch_frames_return_invalid_request() {
    let dir = private_tempdir();
    let server = AutomationServer::bind(enabled_config(&dir, false), sample_backend()).unwrap();
    let path = server.socket_path().to_path_buf();
    let handle = server.spawn();

    for raw in [
        "null\n",
        "42\n",
        "\"hello\"\n",
        "true\n",
        "[]\n",
        "[{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ourio.v1.status\"}]\n",
    ] {
        let line = send_raw(&path, raw)
            .await
            .expect("must respond with -32600");
        let resp: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(resp["error"]["code"], -32600, "failed for raw={raw:?}");
        assert_eq!(resp["id"], Value::Null, "id must be null for raw={raw:?}");
    }

    handle.shutdown().await;
}

#[tokio::test]
async fn af3_bf2_notification_without_id_sends_no_response() {
    let dir = private_tempdir();
    let backend = sample_backend();
    let server = AutomationServer::bind(enabled_config(&dir, true), backend.clone()).unwrap();
    let path = server.socket_path().to_path_buf();
    let control_token = server.tokens().control().unwrap().as_str().to_owned();
    let handle = server.spawn();

    let mut stream = UnixStream::connect(&path).await.unwrap();
    // Send a notification (no "id" key), followed by a real request with id=99.
    let notif = format!(
        "{}\n",
        json!({
            "jsonrpc": "2.0",
            "method": "ourio.v1.focus_pane",
            "params": {"pane_id": "pane-1"},
            "token": control_token,
        })
    );
    let follow_up = format!(
        "{}\n",
        json!({
            "jsonrpc": "2.0",
            "id": 99,
            "method": "ourio.v1.status",
            "token": control_token,
        })
    );
    stream.write_all(notif.as_bytes()).await.unwrap();
    stream.write_all(follow_up.as_bytes()).await.unwrap();
    stream.flush().await.unwrap();

    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    let n = reader.read_line(&mut line).await.unwrap();
    assert!(n > 0);
    let resp: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(
        resp["id"], 99,
        "notification must not emit a response; first response must be id=99, got {resp}"
    );
    assert_eq!(backend.focused_pane().as_deref(), Some("pane-1"));

    handle.shutdown().await;
}

#[tokio::test]
async fn af3_bf2_rejects_invalid_id_types_and_scalar_and_unknown_params() {
    let dir = private_tempdir();
    let server = AutomationServer::bind(enabled_config(&dir, true), sample_backend()).unwrap();
    let path = server.socket_path().to_path_buf();
    let observe_token = server.tokens().observe().as_str().to_owned();
    let control_token = server.tokens().control().unwrap().as_str().to_owned();
    let handle = server.spawn();

    // Invalid id types: bool, array, object -> -32600 with id: null
    for bad_id in [json!(true), json!([1]), json!({"a": 1})] {
        let resp = rpc_call(
            &path,
            &json!({
                "jsonrpc": "2.0",
                "id": bad_id,
                "method": "ourio.v1.status",
                "token": observe_token,
            }),
        )
        .await;
        assert_eq!(resp["error"]["code"], -32600);
        assert_eq!(resp["id"], Value::Null);
    }

    // Scalar params -> -32600 or -32602
    let scalar_params = rpc_call(
        &path,
        &json!({
            "jsonrpc": "2.0",
            "id": 10,
            "method": "ourio.v1.status",
            "params": 42,
            "token": observe_token,
        }),
    )
    .await;
    let code = scalar_params["error"]["code"].as_i64().unwrap();
    assert!(
        code == -32600 || code == -32602,
        "expected -32600 or -32602 for scalar params, got {scalar_params}"
    );

    // Unexpected non-empty params on 0-arg method -> -32602
    let extra_status = rpc_call(
        &path,
        &json!({
            "jsonrpc": "2.0",
            "id": 11,
            "method": "ourio.v1.status",
            "params": {"unexpected": true},
            "token": observe_token,
        }),
    )
    .await;
    assert_eq!(extra_status["error"]["code"], -32602);

    // Unknown field on control method -> -32602 (deny_unknown_fields)
    let unknown_field = rpc_call(
        &path,
        &json!({
            "jsonrpc": "2.0",
            "id": 12,
            "method": "ourio.v1.focus_pane",
            "params": {"pane_id": "pane-1", "extra": "nope"},
            "token": control_token,
        }),
    )
    .await;
    assert_eq!(unknown_field["error"]["code"], -32602);

    handle.shutdown().await;
}

// --- B-F3 / B-F6: io_timeout bounds, unauth disconnect, blank-line DoS, incomplete EOF ---

#[tokio::test]
async fn bf3_rejects_zero_and_unbounded_io_timeout() {
    for bad_timeout in [Duration::ZERO, Duration::from_millis(1), Duration::MAX] {
        let dir = private_tempdir();
        let mut cfg = enabled_config(&dir, false);
        cfg.io_timeout = bad_timeout;
        let err = AutomationServer::bind(cfg, sample_backend()).unwrap_err();
        assert!(
            matches!(err, AutomationError::InvalidConfig(_)),
            "expected InvalidConfig for io_timeout={bad_timeout:?}, got {err:?}"
        );
    }
}

#[tokio::test]
async fn bf3_disconnects_immediately_after_unauthenticated_error() {
    let dir = private_tempdir();
    let server = AutomationServer::bind(enabled_config(&dir, false), sample_backend()).unwrap();
    let path = server.socket_path().to_path_buf();
    let observe_token = server.tokens().observe().as_str().to_owned();
    let handle = server.spawn();

    let mut stream = UnixStream::connect(&path).await.unwrap();
    let bad = format!(
        "{}\n",
        json!({"jsonrpc": "2.0", "id": 1, "method": "ourio.v1.status", "token": "wrong"})
    );
    stream.write_all(bad.as_bytes()).await.unwrap();
    stream.flush().await.unwrap();

    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    let n = reader.read_line(&mut line).await.unwrap();
    assert!(n > 0);
    let resp: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(resp["error"]["code"], -32001);

    // Second request on the same connection must fail with EOF because server disconnected.
    let mut stream = reader.into_inner();
    let good = format!(
        "{}\n",
        json!({"jsonrpc": "2.0", "id": 2, "method": "ourio.v1.status", "token": observe_token})
    );
    let _ = stream.write_all(good.as_bytes()).await;
    let _ = stream.flush().await;
    let mut reader2 = BufReader::new(stream);
    let mut line2 = String::new();
    let res2 = reader2.read_line(&mut line2).await;
    assert!(
        matches!(res2, Ok(0) | Err(_)),
        "expected disconnect after unauth error, got {res2:?} {line2:?}"
    );

    handle.shutdown().await;
}

#[tokio::test]
async fn bf3_unauthenticated_blank_lines_do_not_keep_connection_alive() {
    let dir = private_tempdir();
    let mut cfg = enabled_config(&dir, false);
    cfg.io_timeout = Duration::from_millis(120);
    let server = AutomationServer::bind(cfg, sample_backend()).unwrap();
    let path = server.socket_path().to_path_buf();
    let handle = server.spawn();

    let mut stream = UnixStream::connect(&path).await.unwrap();
    let mut closed = false;
    for _ in 0..8 {
        tokio::time::sleep(Duration::from_millis(50)).await;
        if stream.write_all(b"   \n").await.is_err() || stream.flush().await.is_err() {
            closed = true;
            break;
        }
    }
    if !closed {
        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        let res =
            tokio::time::timeout(Duration::from_millis(20), reader.read_line(&mut line)).await;
        closed = matches!(res, Ok(Ok(0)) | Ok(Err(_)));
    }
    assert!(
        closed,
        "unauthenticated connection must close despite periodic blank lines"
    );

    handle.shutdown().await;
}

#[tokio::test]
async fn bf6_incomplete_eof_without_newline_is_not_dispatched() {
    let dir = private_tempdir();
    let backend = sample_backend();
    let server = AutomationServer::bind(enabled_config(&dir, true), backend.clone()).unwrap();
    let path = server.socket_path().to_path_buf();
    let control_token = server.tokens().control().unwrap().as_str().to_owned();
    let handle = server.spawn();

    let mut stream = UnixStream::connect(&path).await.unwrap();
    let payload = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "ourio.v1.focus_pane",
        "params": {"pane_id": "pane-1"},
        "token": control_token,
    })
    .to_string(); // Intentionally NO trailing '\n'
    stream.write_all(payload.as_bytes()).await.unwrap();
    stream.shutdown().await.unwrap();

    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    let n = reader.read_line(&mut line).await.unwrap();
    assert_eq!(n, 0, "incomplete frame must not produce a response");
    assert!(
        backend.focused_pane().is_none(),
        "incomplete frame without newline must not be dispatched"
    );

    handle.shutdown().await;
}

// --- B-F5: control RPC parameter validation ---

#[tokio::test]
async fn bf5_rejects_invalid_control_rpc_parameters() {
    let dir = private_tempdir();
    let backend = sample_backend();
    let server = AutomationServer::bind(enabled_config(&dir, true), backend.clone()).unwrap();
    let path = server.socket_path().to_path_buf();
    let control_token = server.tokens().control().unwrap().as_str().to_owned();
    let handle = server.spawn();

    let long_id = "w".repeat(257);
    let long_pane = "p".repeat(257);
    let long_input = "a".repeat(16_385);
    let long_cmd = "c".repeat(4_097);

    let cases: Vec<(&str, Value)> = vec![
        ("ourio.v1.focus_workspace", json!({"workspace_id": ""})),
        (
            "ourio.v1.focus_workspace",
            json!({"workspace_id": "ws-bad\nid"}),
        ),
        ("ourio.v1.focus_workspace", json!({"workspace_id": long_id})),
        ("ourio.v1.focus_pane", json!({"pane_id": ""})),
        ("ourio.v1.focus_pane", json!({"pane_id": "pane\x1b1"})),
        ("ourio.v1.focus_pane", json!({"pane_id": long_pane})),
        (
            "ourio.v1.send_input",
            json!({"pane_id": "pane-1", "data": "abc\0def"}),
        ),
        (
            "ourio.v1.send_input",
            json!({"pane_id": "pane-1", "data": long_input}),
        ),
        (
            "ourio.v1.run_command",
            json!({"pane_id": "pane-1", "command": ""}),
        ),
        (
            "ourio.v1.run_command",
            json!({"pane_id": "pane-1", "command": long_cmd}),
        ),
        (
            "ourio.v1.run_command",
            json!({"pane_id": "pane-1", "command": "echo hi\nrm -rf /"}),
        ),
        (
            "ourio.v1.run_command",
            json!({"pane_id": "pane-1", "command": "echo hi\r"}),
        ),
        (
            "ourio.v1.run_command",
            json!({"pane_id": "pane-1", "command": "echo \x1b[31m"}),
        ),
        (
            "ourio.v1.run_command",
            json!({"pane_id": "pane-1", "command": "echo \0"}),
        ),
    ];

    for (idx, (method, params)) in cases.into_iter().enumerate() {
        let resp = rpc_call(
            &path,
            &json!({
                "jsonrpc": "2.0",
                "id": idx + 1,
                "method": method,
                "params": params,
                "token": control_token,
            }),
        )
        .await;
        assert_eq!(
            resp["error"]["code"], -32602,
            "case {idx} ({method}) must fail with -32602, got {resp}"
        );
    }

    assert!(backend.focused_workspace().is_none());
    assert!(backend.focused_pane().is_none());
    assert!(backend.recorded_inputs().is_empty());
    assert!(backend.recorded_commands().is_empty());

    handle.shutdown().await;
}

// --- DA1-F1 / DA1-F2 / DA1-F4: sync bind, params: null, ancestor sticky-bit ---

#[test]
fn da1_f1_sync_bind_succeeds_without_tokio_runtime_and_cleans_up_on_drop() {
    let dir = private_tempdir();
    let server = AutomationServer::bind(enabled_config(&dir, false), sample_backend())
        .expect("AutomationServer::bind must succeed outside a Tokio runtime");
    let sock_path = server.socket_path().to_path_buf();
    let meta = std::fs::symlink_metadata(&sock_path).unwrap();
    assert_eq!(meta.permissions().mode() & 0o777, 0o600);
    drop(server);
    assert!(
        !sock_path.exists(),
        "dropping unbound AutomationServer must remove its socket file"
    );
}

#[tokio::test]
async fn da1_f2_rejects_explicit_null_params_with_invalid_request() {
    let dir = private_tempdir();
    let server = AutomationServer::bind(enabled_config(&dir, false), sample_backend()).unwrap();
    let path = server.socket_path().to_path_buf();
    let observe_token = server.tokens().observe().as_str().to_owned();
    let handle = server.spawn();

    let resp = rpc_call(
        &path,
        &json!({
            "jsonrpc": "2.0",
            "id": 13,
            "method": "ourio.v1.status",
            "params": Value::Null,
            "token": observe_token,
        }),
    )
    .await;
    assert_eq!(
        resp["error"]["code"], -32600,
        "explicit params: null must return -32600 Invalid Request, got {resp}"
    );
    assert_eq!(resp["id"], 13);

    handle.shutdown().await;
}

#[test]
fn da1_f4_rejects_writable_ancestor_without_sticky_bit() {
    let base = private_tempdir();
    let ancestor = base.path().join("shared_parent");
    std::fs::create_dir(&ancestor).unwrap();
    let rt = ancestor.join("rt");
    std::fs::create_dir(&rt).unwrap();
    std::fs::set_permissions(&rt, Permissions::from_mode(0o700)).unwrap();

    for mode in [0o777, 0o770, 0o775] {
        std::fs::set_permissions(&ancestor, Permissions::from_mode(mode)).unwrap();
        let cfg = AutomationConfig {
            enabled: true,
            runtime_dir: Some(rt.clone()),
            io_timeout: Duration::from_secs(2),
            ..AutomationConfig::default()
        };
        let err = AutomationServer::bind(cfg, sample_backend()).unwrap_err();
        assert!(
            matches!(err, AutomationError::InvalidRuntimeDir(_)),
            "expected InvalidRuntimeDir for ancestor mode {mode:o}, got {err:?}"
        );
    }

    // With sticky bit set (e.g. /tmp-like 01777), bind must succeed.
    std::fs::set_permissions(&ancestor, Permissions::from_mode(0o1777)).unwrap();
    let cfg = AutomationConfig {
        enabled: true,
        runtime_dir: Some(rt),
        io_timeout: Duration::from_secs(2),
        ..AutomationConfig::default()
    };
    let server = AutomationServer::bind(cfg, sample_backend())
        .expect("sticky writable ancestor owned by user must be accepted");
    drop(server);
}
