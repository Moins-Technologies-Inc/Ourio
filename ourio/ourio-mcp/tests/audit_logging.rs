//! Tracing redaction audit test verifying zero tokens or sensitive payloads leak to logs.

use std::io::Write;
use std::sync::{Arc, Mutex};

use clap::Parser;
use ourio_automation::PaneInfo;
use ourio_mcp::cli::Cli;
use ourio_mcp::{InMemoryMcpBackend, McpCapabilities, McpServer, McpServerConfig};
use serde_json::json;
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

#[test]
fn tracing_logs_and_debug_never_leak_tokens_inputs_or_commands() {
    let secret_tok = "OURIO_SECRET_TOKEN_AUDIT_987654";
    let secret_input = "SUPER_SECRET_KEYSTROKE_PAYLOAD_42";
    let secret_cmd = "export TOP_SECRET_CMD_VALUE=xyz789";

    let cli = Cli::try_parse_from([
        "ourio-mcp",
        "--socket",
        "/srv/ourio/test.sock",
        "--token",
        secret_tok,
        "--enable-control",
        "--enable-send-input",
        "--enable-run-command",
    ])
    .unwrap();
    let cli_debug = format!("{cli:?}");
    assert!(
        !cli_debug.contains(secret_tok),
        "Cli Debug leaked token: {cli_debug}"
    );
    assert!(cli_debug.contains("[REDACTED]"));

    let buffer = SharedLogBuffer::default();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_ansi(false)
        .with_writer(buffer.clone())
        .finish();

    tracing::subscriber::with_default(subscriber, || {
        let backend = Arc::new(InMemoryMcpBackend::new());
        backend.seed(
            vec![],
            vec![],
            vec![],
            vec![],
            vec![PaneInfo {
                id: "pane-1".to_owned(),
                title: "zsh".to_owned(),
                tab_id: "tab-1".to_owned(),
                focused: true,
            }],
        );
        let cfg = McpServerConfig {
            capabilities: McpCapabilities::all(),
            ..McpServerConfig::default()
        };
        let mut server = McpServer::new(backend, cfg);

        let r1 = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {
                "name": "ourio_send_input",
                "arguments": { "pane_id": "pane-1", "data": secret_input }
            }
        });
        assert!(server.handle_line(r1.to_string().as_bytes()).is_some());

        let r2 = json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": "ourio_run_command",
                "arguments": { "pane_id": "pane-1", "command": secret_cmd }
            }
        });
        assert!(server.handle_line(r2.to_string().as_bytes()).is_some());

        // Also exercise validation failure path with secret in rejected payload.
        let r3 = json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {
                "name": "ourio_run_command",
                "arguments": { "pane_id": "pane-1", "command": format!("{secret_cmd}\n") }
            }
        });
        assert!(server.handle_line(r3.to_string().as_bytes()).is_some());
    });

    let logs = String::from_utf8(buffer.0.lock().unwrap().clone()).unwrap();
    assert!(
        logs.contains("ourio_send_input"),
        "expected audit log for ourio_send_input: {logs}"
    );
    assert!(
        logs.contains("ourio_run_command"),
        "expected audit log for ourio_run_command: {logs}"
    );
    assert!(
        !logs.contains(secret_tok),
        "token leaked into tracing logs: {logs}"
    );
    assert!(
        !logs.contains(secret_input),
        "send_input data leaked into tracing logs: {logs}"
    );
    assert!(
        !logs.contains(secret_cmd),
        "run_command string leaked into tracing logs: {logs}"
    );
}

#[test]
fn unknown_and_malformed_methods_never_leak_to_tracing_logs() {
    let secret_req_method = "SECRET_REQ_METHOD_MARKER_111";
    let secret_notif_method = "SECRET_NOTIF_METHOD_MARKER_222";
    let secret_ctrl_method = "bad\nSECRET_CTRL_METHOD_MARKER_333";
    let secret_long_method = format!("SECRET_LONG_METHOD_444_{}", "x".repeat(140));
    let secret_bad_params_method = "SECRET_BAD_PARAMS_METHOD_555";

    let buffer = SharedLogBuffer::default();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_ansi(false)
        .with_writer(buffer.clone())
        .finish();

    tracing::subscriber::with_default(subscriber, || {
        let backend = Arc::new(InMemoryMcpBackend::new());
        let mut server = McpServer::new(backend, McpServerConfig::default());

        let r1 = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": secret_req_method
        });
        let resp1 =
            serde_json::to_value(server.handle_line(r1.to_string().as_bytes()).unwrap()).unwrap();
        assert_eq!(resp1["error"]["code"], ourio_mcp::ERR_METHOD_NOT_FOUND);

        let r2 = json!({
            "jsonrpc": "2.0",
            "method": secret_notif_method
        });
        assert!(server.handle_line(r2.to_string().as_bytes()).is_none());

        let r3 = json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": secret_ctrl_method
        });
        let resp3 =
            serde_json::to_value(server.handle_line(r3.to_string().as_bytes()).unwrap()).unwrap();
        assert_eq!(resp3["error"]["code"], ourio_mcp::ERR_INVALID_REQUEST);

        let r4 = json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": secret_long_method
        });
        let resp4 =
            serde_json::to_value(server.handle_line(r4.to_string().as_bytes()).unwrap()).unwrap();
        assert_eq!(resp4["error"]["code"], ourio_mcp::ERR_INVALID_REQUEST);

        let r5 = json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": secret_bad_params_method,
            "params": 123
        });
        let resp5 =
            serde_json::to_value(server.handle_line(r5.to_string().as_bytes()).unwrap()).unwrap();
        assert_eq!(resp5["error"]["code"], ourio_mcp::ERR_INVALID_REQUEST);
    });

    let logs = String::from_utf8(buffer.0.lock().unwrap().clone()).unwrap();
    for marker in [
        secret_req_method,
        secret_notif_method,
        "SECRET_CTRL_METHOD_MARKER_333",
        "SECRET_LONG_METHOD_444",
        secret_bad_params_method,
    ] {
        assert!(
            !logs.contains(marker),
            "unvalidated method marker '{marker}' leaked into tracing logs: {logs}"
        );
    }
}
