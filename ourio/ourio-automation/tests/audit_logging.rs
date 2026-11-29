//! Dedicated integration test verifying structured audit logs never leak secrets.

use std::io::Write;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ourio_automation::{
    AutomationConfig, AutomationServer, InMemoryBackend, PaneInfo, SessionInfo, TabInfo,
    WindowInfo, WorkspaceInfo,
};
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tracing_subscriber::fmt::MakeWriter;

#[derive(Clone, Default)]
struct SharedLogBuffer(Arc<Mutex<Vec<u8>>>);

struct BufferWriter(Arc<Mutex<Vec<u8>>>);

impl Write for BufferWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let mut guard = self.0.lock().unwrap();
        guard.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for SharedLogBuffer {
    type Writer = BufferWriter;

    fn make_writer(&'a self) -> Self::Writer {
        BufferWriter(self.0.clone())
    }
}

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

async fn rpc_call(socket_path: &std::path::Path, req: &Value) -> Value {
    let mut stream = UnixStream::connect(socket_path).await.unwrap();
    let mut payload = serde_json::to_string(req).unwrap();
    payload.push('\n');
    stream.write_all(payload.as_bytes()).await.unwrap();
    stream.flush().await.unwrap();
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    let n = reader.read_line(&mut line).await.unwrap();
    assert!(n > 0, "server must return a JSON-RPC response line");
    serde_json::from_str(&line).unwrap()
}

#[test]
fn audit_logs_never_contain_tokens_keystrokes_or_commands() {
    let buffer = SharedLogBuffer::default();
    let subscriber = tracing_subscriber::fmt()
        .with_ansi(false)
        .with_writer(buffer.clone())
        .finish();

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();

    let (observe_token, control_token, server_debug, tokens_debug) =
        tracing::subscriber::with_default(subscriber, || {
            rt.block_on(async {
                let dir = TempDir::new().unwrap();
                std::fs::set_permissions(
                    dir.path(),
                    std::os::unix::fs::PermissionsExt::from_mode(0o700),
                )
                .unwrap();
                let cfg = AutomationConfig {
                    enabled: true,
                    allow_control: true,
                    runtime_dir: Some(dir.path().to_path_buf()),
                    io_timeout: Duration::from_secs(2),
                    ..AutomationConfig::default()
                };
                let server = AutomationServer::bind(cfg, sample_backend()).unwrap();
                let path = server.socket_path().to_path_buf();
                let observe_token = server.tokens().observe().as_str().to_owned();
                let control_token = server.tokens().control().unwrap().as_str().to_owned();
                let server_debug = format!("{server:?}");
                let tokens_debug = format!("{:?}", server.tokens());
                let handle = server.spawn();

                let r1 = rpc_call(
                    &path,
                    &json!({"jsonrpc": "2.0", "id": 1, "method": "ourio.v1.status", "token": observe_token}),
                )
                .await;
                assert!(r1.get("result").is_some());

                let r2 = rpc_call(
                    &path,
                    &json!({"jsonrpc": "2.0", "id": 2, "method": "ourio.v1.status", "token": "WRONG_SECRET_TOKEN_XYZ"}),
                )
                .await;
                assert_eq!(r2["error"]["code"], -32001);

                let r3 = rpc_call(
                    &path,
                    &json!({
                        "jsonrpc": "2.0",
                        "id": 3,
                        "method": "ourio.v1.send_input",
                        "params": {"pane_id": "pane-1", "data": "SUPER_SECRET_KEYSTROKE_999"},
                        "token": control_token,
                    }),
                )
                .await;
                assert!(r3.get("result").is_some());

                let r4 = rpc_call(
                    &path,
                    &json!({
                        "jsonrpc": "2.0",
                        "id": 4,
                        "method": "ourio.v1.run_command",
                        "params": {"pane_id": "pane-1", "command": "export SECRET_CMD_TOKEN=abc123"},
                        "token": control_token,
                    }),
                )
                .await;
                assert!(r4.get("result").is_some());

                handle.shutdown().await;
                (observe_token, control_token, server_debug, tokens_debug)
            })
        });

    assert!(!server_debug.contains(&observe_token));
    assert!(!server_debug.contains(&control_token));
    assert!(!tokens_debug.contains(&observe_token));
    assert!(!tokens_debug.contains(&control_token));

    let logs = String::from_utf8(buffer.0.lock().unwrap().clone()).unwrap();
    assert!(
        logs.contains("ourio.v1.status"),
        "logs missing method: {logs}"
    );
    assert!(
        logs.contains("ourio.v1.send_input"),
        "logs missing send_input: {logs}"
    );
    assert!(
        logs.contains("ourio.v1.run_command"),
        "logs missing run_command: {logs}"
    );
    assert!(
        logs.contains("unauthorized"),
        "logs missing unauthorized outcome: {logs}"
    );

    assert!(
        !logs.contains(&observe_token),
        "observe token leaked in logs"
    );
    assert!(
        !logs.contains(&control_token),
        "control token leaked in logs"
    );
    assert!(
        !logs.contains("WRONG_SECRET_TOKEN_XYZ"),
        "presented token leaked in logs"
    );
    assert!(
        !logs.contains("SUPER_SECRET_KEYSTROKE_999"),
        "keystroke leaked in logs"
    );
    assert!(!logs.contains("SECRET_CMD_TOKEN"), "command leaked in logs");
}
