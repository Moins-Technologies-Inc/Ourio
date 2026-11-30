//! Live Unix-socket SDK integration tests and JSON-RPC error mapping tests for `ourio-automation`.

use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;
use std::time::Duration;

use ourio_automation::{
    AutomationClient, AutomationConfig, AutomationServer, ClientError, ERR_INTERNAL,
    ERR_INVALID_PARAMS, ERR_INVALID_REQUEST, ERR_METHOD_NOT_FOUND, ERR_PARSE, ERR_UNAUTHORIZED,
    InMemoryBackend, PaneInfo, SessionInfo, TabInfo, WindowInfo, WorkspaceInfo, current_euid,
};
use serde_json::json;
use tempfile::TempDir;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixListener;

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
                id: "ws-2".to_owned(),
                name: "Ops".to_owned(),
                window_id: "win-1".to_owned(),
                focused: true,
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
                id: "pane-2".to_owned(),
                title: "cargo".to_owned(),
                tab_id: "tab-1".to_owned(),
                focused: true,
            },
        ],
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

#[test]
fn error_code_mapping_covers_every_jsonrpc_code() {
    let cases = [
        (ERR_PARSE, "Parse error"),
        (ERR_INVALID_REQUEST, "Invalid Request"),
        (ERR_METHOD_NOT_FOUND, "Method not found"),
        (ERR_INVALID_PARAMS, "Invalid params"),
        (ERR_INTERNAL, "Internal error"),
        (ERR_UNAUTHORIZED, "Unauthorized"),
        (-32099, "Custom server error"),
    ];

    for (code, msg) in cases {
        let err = ClientError::from_rpc_error(code, msg);
        assert_eq!(err.rpc_code(), Some(code));
        assert!(err.to_string().contains(msg));
    }

    assert!(matches!(
        ClientError::from_rpc_error(ERR_PARSE, "bad json"),
        ClientError::ParseError { .. }
    ));
    assert!(matches!(
        ClientError::from_rpc_error(ERR_INVALID_REQUEST, "bad req"),
        ClientError::InvalidRequest { .. }
    ));
    assert!(matches!(
        ClientError::from_rpc_error(ERR_METHOD_NOT_FOUND, "no method"),
        ClientError::MethodNotFound { .. }
    ));
    assert!(matches!(
        ClientError::from_rpc_error(ERR_INVALID_PARAMS, "bad params"),
        ClientError::InvalidParams { .. }
    ));
    assert!(matches!(
        ClientError::from_rpc_error(ERR_INTERNAL, "boom"),
        ClientError::InternalError { .. }
    ));
    assert!(matches!(
        ClientError::from_rpc_error(ERR_UNAUTHORIZED, "denied"),
        ClientError::Unauthorized { .. }
    ));
    assert!(matches!(
        ClientError::from_rpc_error(-32099, "custom"),
        ClientError::Rpc { code: -32099, .. }
    ));
}

#[test]
fn client_debug_redacts_token() {
    let secret = "super-secret-capability-token-value-12345";
    let client = AutomationClient::new("/tmp/ourio-test.sock", secret);
    let rendered = format!("{client:?}");
    assert!(
        !rendered.contains(secret),
        "Debug output leaked token: {rendered}"
    );
    assert!(rendered.contains("[REDACTED]"));
}

#[tokio::test]
async fn sdk_observe_methods_return_typed_domain_models() {
    let dir = private_tempdir();
    let server = AutomationServer::bind(enabled_config(&dir, false), sample_backend()).unwrap();
    let path = server.socket_path().to_path_buf();
    let observe_token = server.tokens().observe().as_str().to_owned();
    let handle = server.spawn();

    let client = AutomationClient::new(&path, observe_token);

    let status = client.status().await.unwrap();
    assert_eq!(status.protocol_version, "ourio.v1");
    assert!(!status.control_enabled);
    assert_eq!(status.windows, 1);
    assert_eq!(status.workspaces, 2);
    assert_eq!(status.sessions, 1);
    assert_eq!(status.tabs, 1);
    assert_eq!(status.panes, 2);

    let windows = client.list_windows().await.unwrap();
    assert_eq!(windows.len(), 1);
    assert_eq!(windows[0].id, "win-1");

    let workspaces = client.list_workspaces().await.unwrap();
    assert_eq!(workspaces.len(), 2);
    assert_eq!(workspaces[0].id, "ws-1");
    assert_eq!(workspaces[1].id, "ws-2");

    let sessions = client.list_sessions().await.unwrap();
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0].id, "sess-1");

    let tabs = client.list_tabs().await.unwrap();
    assert_eq!(tabs.len(), 1);
    assert_eq!(tabs[0].id, "tab-1");

    let panes = client.list_panes().await.unwrap();
    assert_eq!(panes.len(), 2);
    assert_eq!(panes[0].id, "pane-1");
    assert_eq!(panes[1].id, "pane-2");

    handle.shutdown().await;
}

#[tokio::test]
async fn sdk_observe_token_gets_unauthorized_on_control_methods() {
    let dir = private_tempdir();
    let server = AutomationServer::bind(enabled_config(&dir, true), sample_backend()).unwrap();
    let path = server.socket_path().to_path_buf();
    let observe_token = server.tokens().observe().as_str().to_owned();
    let handle = server.spawn();

    let client = AutomationClient::new(&path, observe_token);

    let err = client.focus_workspace("ws-1").await.unwrap_err();
    assert!(matches!(err, ClientError::Unauthorized { .. }));
    assert_eq!(err.rpc_code(), Some(ERR_UNAUTHORIZED));

    let err = client.focus_pane("pane-1").await.unwrap_err();
    assert!(matches!(err, ClientError::Unauthorized { .. }));

    let err = client.send_input("pane-1", "ls\n").await.unwrap_err();
    assert!(matches!(err, ClientError::Unauthorized { .. }));

    let err = client.run_command("pane-1", "pwd").await.unwrap_err();
    assert!(matches!(err, ClientError::Unauthorized { .. }));

    handle.shutdown().await;
}

#[tokio::test]
async fn sdk_control_token_executes_mutating_operations() {
    let dir = private_tempdir();
    let backend = sample_backend();
    let server = AutomationServer::bind(enabled_config(&dir, true), backend.clone()).unwrap();
    let path = server.socket_path().to_path_buf();
    let control_token = server.tokens().control().unwrap().as_str().to_owned();
    let handle = server.spawn();

    let client = AutomationClient::new(&path, control_token);

    client.focus_workspace("ws-1").await.unwrap();
    client.focus_pane("pane-1").await.unwrap();
    client.send_input("pane-1", "echo hello\n").await.unwrap();
    client.run_command("pane-1", "uname -a").await.unwrap();

    assert_eq!(backend.focused_workspace().as_deref(), Some("ws-1"));
    assert_eq!(backend.focused_pane().as_deref(), Some("pane-1"));
    assert_eq!(
        backend.recorded_inputs(),
        vec![("pane-1".to_owned(), "echo hello\n".to_owned())]
    );
    assert_eq!(
        backend.recorded_commands(),
        vec![("pane-1".to_owned(), "uname -a".to_owned())]
    );

    // Nonexistent target maps to InvalidParams (-32602).
    let err = client.focus_pane("pane-missing").await.unwrap_err();
    assert!(matches!(err, ClientError::InvalidParams { .. }));
    assert_eq!(err.rpc_code(), Some(ERR_INVALID_PARAMS));

    handle.shutdown().await;
}

#[tokio::test]
async fn sdk_call_raw_maps_method_not_found_and_invalid_params() {
    let dir = private_tempdir();
    let server = AutomationServer::bind(enabled_config(&dir, true), sample_backend()).unwrap();
    let path = server.socket_path().to_path_buf();
    let control_token = server.tokens().control().unwrap().as_str().to_owned();
    let handle = server.spawn();

    let client = AutomationClient::new(&path, control_token);

    let err = client
        .call_raw("ourio.v1.does_not_exist", None)
        .await
        .unwrap_err();
    assert!(matches!(err, ClientError::MethodNotFound { .. }));
    assert_eq!(err.rpc_code(), Some(ERR_METHOD_NOT_FOUND));

    let err = client
        .call_raw("ourio.v1.focus_pane", Some(json!({"wrong_key": 1})))
        .await
        .unwrap_err();
    assert!(matches!(err, ClientError::InvalidParams { .. }));
    assert_eq!(err.rpc_code(), Some(ERR_INVALID_PARAMS));

    let bad_client = AutomationClient::new(&path, "wrong-token");
    let err = bad_client.status().await.unwrap_err();
    assert!(matches!(err, ClientError::Unauthorized { .. }));

    handle.shutdown().await;
}

#[tokio::test]
async fn sdk_rejects_mismatched_response_id_and_oversized_response() {
    let dir = private_tempdir();
    let sock_path = dir.path().join("mock.sock");
    let listener = UnixListener::bind(&sock_path).unwrap();
    std::fs::set_permissions(&sock_path, std::fs::Permissions::from_mode(0o600)).unwrap();

    let server_task = tokio::spawn(async move {
        // First connection: return a mismatched ID.
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut reader = BufReader::new(&mut stream);
        let mut line = String::new();
        let _ = reader.read_line(&mut line).await.unwrap();
        stream
            .write_all(b"{\"jsonrpc\":\"2.0\",\"id\":999999,\"result\":{}}\n")
            .await
            .unwrap();
        stream.flush().await.unwrap();

        // Second connection: return an oversized line.
        let (mut stream2, _) = listener.accept().await.unwrap();
        let mut reader2 = BufReader::new(&mut stream2);
        let mut line2 = String::new();
        let _ = reader2.read_line(&mut line2).await.unwrap();
        let big = format!(
            "{{\"jsonrpc\":\"2.0\",\"id\":2,\"result\":\"{}\"}}\n",
            "x".repeat(512)
        );
        stream2.write_all(big.as_bytes()).await.unwrap();
        stream2.flush().await.unwrap();
    });

    let client = AutomationClient::new(&sock_path, "tok")
        .with_max_frame_bytes(128)
        .with_timeout(Duration::from_secs(2));

    let err1 = client.status().await.unwrap_err();
    assert!(matches!(err1, ClientError::InvalidResponse(_)));

    let err2 = client.status().await.unwrap_err();
    assert!(matches!(err2, ClientError::FrameTooLarge { .. }));

    server_task.await.unwrap();
}

#[tokio::test]
async fn f1_result_null_is_accepted_as_json_null() {
    let dir = private_tempdir();
    let sock_path = dir.path().join("f1-null.sock");
    let listener = UnixListener::bind(&sock_path).unwrap();
    std::fs::set_permissions(&sock_path, std::fs::Permissions::from_mode(0o600)).unwrap();

    let server_task = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut reader = BufReader::new(&mut stream);
        let mut line = String::new();
        let _ = reader.read_line(&mut line).await.unwrap();
        stream
            .write_all(b"{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":null}\n")
            .await
            .unwrap();
        stream.flush().await.unwrap();
    });

    let client = AutomationClient::new(&sock_path, "tok").with_timeout(Duration::from_secs(2));
    let val = client.call_raw("ourio.v1.noop", None).await.unwrap();
    assert_eq!(val, serde_json::Value::Null);

    server_task.await.unwrap();
}

#[tokio::test]
async fn f1_rejects_both_result_and_error_and_missing_id() {
    let dir = private_tempdir();
    let sock_path = dir.path().join("f1-invalid.sock");
    let listener = UnixListener::bind(&sock_path).unwrap();
    std::fs::set_permissions(&sock_path, std::fs::Permissions::from_mode(0o600)).unwrap();

    let server_task = tokio::spawn(async move {
        // 1. Both result and error present.
        let (mut s1, _) = listener.accept().await.unwrap();
        let mut r1 = BufReader::new(&mut s1);
        let mut l1 = String::new();
        let _ = r1.read_line(&mut l1).await.unwrap();
        s1.write_all(
            b"{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{},\"error\":{\"code\":-32603,\"message\":\"boom\"}}\n",
        )
        .await
        .unwrap();
        s1.flush().await.unwrap();

        // 2. Missing id key.
        let (mut s2, _) = listener.accept().await.unwrap();
        let mut r2 = BufReader::new(&mut s2);
        let mut l2 = String::new();
        let _ = r2.read_line(&mut l2).await.unwrap();
        s2.write_all(b"{\"jsonrpc\":\"2.0\",\"result\":{}}\n")
            .await
            .unwrap();
        s2.flush().await.unwrap();
    });

    let client = AutomationClient::new(&sock_path, "tok").with_timeout(Duration::from_secs(2));

    let err1 = client.call_raw("ourio.v1.status", None).await.unwrap_err();
    assert!(
        matches!(err1, ClientError::InvalidResponse(_)),
        "expected InvalidResponse when both result and error are present, got: {err1:?}"
    );

    let err2 = client.call_raw("ourio.v1.status", None).await.unwrap_err();
    assert!(
        matches!(err2, ClientError::InvalidResponse(_)),
        "expected InvalidResponse when id is missing, got: {err2:?}"
    );

    server_task.await.unwrap();
}

#[tokio::test]
async fn f1_enforces_id_matching_on_error_responses() {
    let dir = private_tempdir();
    let sock_path = dir.path().join("f1-err-id.sock");
    let listener = UnixListener::bind(&sock_path).unwrap();
    std::fs::set_permissions(&sock_path, std::fs::Permissions::from_mode(0o600)).unwrap();

    let server_task = tokio::spawn(async move {
        let payloads: &[&[u8]] = &[
            // 1. Mismatched numeric id on error -> InvalidResponse
            b"{\"jsonrpc\":\"2.0\",\"id\":999,\"error\":{\"code\":-32001,\"message\":\"denied\"}}\n",
            // 2. Null id on ERR_UNAUTHORIZED -> InvalidResponse
            b"{\"jsonrpc\":\"2.0\",\"id\":null,\"error\":{\"code\":-32001,\"message\":\"denied\"}}\n",
            // 3. Null id on ERR_PARSE -> ParseError
            b"{\"jsonrpc\":\"2.0\",\"id\":null,\"error\":{\"code\":-32700,\"message\":\"bad json\"}}\n",
            // 4. Null id on ERR_INVALID_REQUEST -> InvalidRequest
            b"{\"jsonrpc\":\"2.0\",\"id\":null,\"error\":{\"code\":-32600,\"message\":\"bad req\"}}\n",
        ];
        for payload in payloads {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut reader = BufReader::new(&mut stream);
            let mut line = String::new();
            let _ = reader.read_line(&mut line).await.unwrap();
            stream.write_all(payload).await.unwrap();
            stream.flush().await.unwrap();
        }
    });

    let client = AutomationClient::new(&sock_path, "tok").with_timeout(Duration::from_secs(2));

    let err1 = client.call_raw("ourio.v1.status", None).await.unwrap_err();
    assert!(
        matches!(err1, ClientError::InvalidResponse(_)),
        "expected InvalidResponse for mismatched error id, got: {err1:?}"
    );

    let err2 = client.call_raw("ourio.v1.status", None).await.unwrap_err();
    assert!(
        matches!(err2, ClientError::InvalidResponse(_)),
        "expected InvalidResponse for null id on Unauthorized, got: {err2:?}"
    );

    let err3 = client.call_raw("ourio.v1.status", None).await.unwrap_err();
    assert!(
        matches!(err3, ClientError::ParseError { .. }),
        "expected ParseError for null id on ERR_PARSE, got: {err3:?}"
    );

    let err4 = client.call_raw("ourio.v1.status", None).await.unwrap_err();
    assert!(
        matches!(err4, ClientError::InvalidRequest { .. }),
        "expected InvalidRequest for null id on ERR_INVALID_REQUEST, got: {err4:?}"
    );

    server_task.await.unwrap();
}

#[tokio::test]
async fn f3_rejects_relative_parent_traversal_symlink_and_0666_sockets() {
    let dir = private_tempdir();

    // Relative path
    let rel_client = AutomationClient::new("relative.sock", "tok");
    let err = rel_client.status().await.unwrap_err();
    assert!(
        matches!(err, ClientError::InvalidConfig(_)),
        "expected InvalidConfig for relative socket path, got: {err:?}"
    );

    // Parent traversal (`..`)
    let traversal = dir.path().join("..").join("bad.sock");
    let trav_client = AutomationClient::new(&traversal, "tok");
    let err = trav_client.status().await.unwrap_err();
    assert!(
        matches!(err, ClientError::InvalidConfig(_)),
        "expected InvalidConfig for '..' socket path, got: {err:?}"
    );

    // Symlink to a real 0600 socket
    let real_sock = dir.path().join("real.sock");
    let _listener = UnixListener::bind(&real_sock).unwrap();
    std::fs::set_permissions(&real_sock, std::fs::Permissions::from_mode(0o600)).unwrap();
    let link_sock = dir.path().join("link.sock");
    std::os::unix::fs::symlink(&real_sock, &link_sock).unwrap();
    let sym_client =
        AutomationClient::new(&link_sock, "tok").with_timeout(Duration::from_millis(200));
    let err = sym_client.status().await.unwrap_err();
    assert!(
        matches!(err, ClientError::InvalidConfig(_)),
        "expected InvalidConfig for symlink socket, got: {err:?}"
    );

    // World-writable (0666) socket
    let open_sock = dir.path().join("open.sock");
    let _open_listener = UnixListener::bind(&open_sock).unwrap();
    std::fs::set_permissions(&open_sock, std::fs::Permissions::from_mode(0o666)).unwrap();
    let open_client =
        AutomationClient::new(&open_sock, "tok").with_timeout(Duration::from_millis(200));
    let err = open_client.status().await.unwrap_err();
    assert!(
        matches!(err, ClientError::InvalidConfig(_)),
        "expected InvalidConfig for 0666 socket, got: {err:?}"
    );
}

#[tokio::test]
async fn f3_rejects_mismatched_peer_uid_without_sending_bytes() {
    let dir = private_tempdir();
    let sock_path = dir.path().join("peer-uid.sock");
    let listener = UnixListener::bind(&sock_path).unwrap();
    std::fs::set_permissions(&sock_path, std::fs::Permissions::from_mode(0o600)).unwrap();

    let server_task = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut buf = Vec::new();
        let n = stream.read_to_end(&mut buf).await.unwrap();
        assert_eq!(
            n, 0,
            "client must close before writing request bytes on peer UID mismatch"
        );
        assert!(buf.is_empty());
    });

    let expected = current_euid().wrapping_add(1);
    let client = AutomationClient::new(&sock_path, "super-secret-token")
        .with_expected_uid_for_test(expected)
        .with_timeout(Duration::from_secs(2));

    let err = client.status().await.unwrap_err();
    assert!(
        matches!(
            err,
            ClientError::PeerUidMismatch {
                expected: exp,
                actual,
            } if exp == expected && actual == current_euid()
        ),
        "expected PeerUidMismatch, got: {err:?}"
    );

    server_task.await.unwrap();
}
