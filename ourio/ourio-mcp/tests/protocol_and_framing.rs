//! Integration tests for MCP stdio JSON-RPC 2.0 framing, lifecycle, and error handling.

use std::io::Cursor;
use std::sync::Arc;

use ourio_mcp::{
    ERR_INVALID_PARAMS, ERR_INVALID_REQUEST, ERR_METHOD_NOT_FOUND, ERR_PARSE, InMemoryMcpBackend,
    MCP_PROTOCOL_VERSION, MIN_MAX_FRAME_BYTES, McpCapabilities, McpServer, McpServerConfig,
};
use serde_json::{Value, json};

fn run_lines(config: McpServerConfig, lines: &[&str]) -> Vec<Value> {
    let backend = Arc::new(InMemoryMcpBackend::new());
    let mut server = McpServer::new(backend, config);
    let mut input = String::new();
    for line in lines {
        input.push_str(line);
        input.push('\n');
    }
    let mut reader = Cursor::new(input.into_bytes());
    let mut output = Vec::new();
    server.serve(&mut reader, &mut output).unwrap();
    let text = String::from_utf8(output).unwrap();
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

#[test]
fn initialize_returns_protocol_version_and_tools_capability() {
    let req = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": MCP_PROTOCOL_VERSION,
            "capabilities": {},
            "clientInfo": { "name": "test-client", "version": "0.1.0" }
        }
    });
    let responses = run_lines(McpServerConfig::default(), &[&req.to_string()]);
    assert_eq!(responses.len(), 1);
    let resp = &responses[0];
    assert_eq!(resp["jsonrpc"], "2.0");
    assert_eq!(resp["id"], 1);
    assert_eq!(resp["result"]["protocolVersion"], MCP_PROTOCOL_VERSION);
    assert_eq!(resp["result"]["serverInfo"]["name"], "ourio-mcp");
    assert!(resp["result"]["capabilities"]["tools"].is_object());
}

#[test]
fn notifications_initialized_emits_no_response() {
    let init = json!({
        "jsonrpc": "2.0",
        "id": "init-1",
        "method": "initialize",
        "params": {}
    });
    let notif = json!({
        "jsonrpc": "2.0",
        "method": "notifications/initialized"
    });
    let ping = json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "ping"
    });
    let responses = run_lines(
        McpServerConfig::default(),
        &[&init.to_string(), &notif.to_string(), &ping.to_string()],
    );
    assert_eq!(responses.len(), 2);
    assert_eq!(responses[0]["id"], "init-1");
    assert_eq!(responses[1]["id"], 2);
    assert_eq!(responses[1]["result"], json!({}));
}

#[test]
fn ping_returns_empty_object() {
    let req = json!({"jsonrpc": "2.0", "id": 42, "method": "ping"});
    let responses = run_lines(McpServerConfig::default(), &[&req.to_string()]);
    assert_eq!(responses.len(), 1);
    assert_eq!(responses[0]["id"], 42);
    assert_eq!(responses[0]["result"], json!({}));
}

#[test]
fn malformed_json_returns_parse_error() {
    let responses = run_lines(McpServerConfig::default(), &["{not valid json"]);
    assert_eq!(responses.len(), 1);
    assert_eq!(responses[0]["id"], Value::Null);
    assert_eq!(responses[0]["error"]["code"], ERR_PARSE);
}

#[test]
fn invalid_jsonrpc_version_or_non_object_returns_invalid_request() {
    let bad_ver = json!({"jsonrpc": "1.0", "id": 7, "method": "ping"});
    let responses = run_lines(McpServerConfig::default(), &[&bad_ver.to_string(), "[]"]);
    assert_eq!(responses.len(), 2);
    assert_eq!(responses[0]["id"], 7);
    assert_eq!(responses[0]["error"]["code"], ERR_INVALID_REQUEST);
    assert_eq!(responses[1]["id"], Value::Null);
    assert_eq!(responses[1]["error"]["code"], ERR_INVALID_REQUEST);
}

#[test]
fn unknown_method_returns_method_not_found() {
    let req = json!({"jsonrpc": "2.0", "id": 9, "method": "resources/list"});
    let responses = run_lines(McpServerConfig::default(), &[&req.to_string()]);
    assert_eq!(responses.len(), 1);
    assert_eq!(responses[0]["id"], 9);
    assert_eq!(responses[0]["error"]["code"], ERR_METHOD_NOT_FOUND);
}

#[test]
fn unknown_notification_is_silently_ignored() {
    let notif = json!({"jsonrpc": "2.0", "method": "notifications/unknown"});
    let responses = run_lines(McpServerConfig::default(), &[&notif.to_string()]);
    assert!(responses.is_empty());
}

#[test]
fn oversized_frame_is_rejected_and_server_recovers_for_next_line() {
    let config = McpServerConfig {
        capabilities: McpCapabilities::read_only(),
        max_frame_bytes: MIN_MAX_FRAME_BYTES,
    };
    let big_payload = "a".repeat(MIN_MAX_FRAME_BYTES + 256);
    let oversized =
        format!(r#"{{"jsonrpc":"2.0","id":1,"method":"ping","params":{{"pad":"{big_payload}"}}}}"#);
    let follow_up = json!({"jsonrpc": "2.0", "id": 2, "method": "ping"}).to_string();

    let responses = run_lines(config, &[&oversized, &follow_up]);
    assert_eq!(responses.len(), 2);
    assert_eq!(responses[0]["error"]["code"], ERR_INVALID_REQUEST);
    assert_eq!(responses[1]["id"], 2);
    assert_eq!(responses[1]["result"], json!({}));
}

#[test]
fn tools_call_rejects_unknown_params_fields() {
    let req = json!({
        "jsonrpc": "2.0",
        "id": 10,
        "method": "tools/call",
        "params": {
            "name": "ourio_status",
            "arguments": {},
            "unexpected": true
        }
    });
    let responses = run_lines(McpServerConfig::default(), &[&req.to_string()]);
    assert_eq!(responses.len(), 1);
    assert_eq!(responses[0]["error"]["code"], ERR_INVALID_PARAMS);
}

#[test]
fn incomplete_eof_frame_without_newline_is_not_dispatched() {
    let backend = Arc::new(InMemoryMcpBackend::new());
    let mut server = McpServer::new(backend, McpServerConfig::default());
    let mut reader = Cursor::new(br#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#.to_vec());
    let mut output = Vec::new();
    server.serve(&mut reader, &mut output).unwrap();
    assert!(
        output.is_empty(),
        "truncated frame without trailing newline must not be dispatched"
    );
}

#[test]
fn max_frame_bytes_boundary_agrees_between_serve_and_handle_line() {
    let config = McpServerConfig {
        capabilities: McpCapabilities::read_only(),
        max_frame_bytes: MIN_MAX_FRAME_BYTES,
    };
    let base = r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#;
    let exact_pad = " ".repeat(MIN_MAX_FRAME_BYTES - base.len());
    let exact = format!("{base}{exact_pad}");
    assert_eq!(exact.len(), MIN_MAX_FRAME_BYTES);
    let over = format!("{exact} ");
    assert_eq!(over.len(), MIN_MAX_FRAME_BYTES + 1);

    // handle_line accepts exact, rejects exact + 1
    let mut srv = McpServer::new(Arc::new(InMemoryMcpBackend::new()), config);
    let ok_line = serde_json::to_value(srv.handle_line(exact.as_bytes()).unwrap()).unwrap();
    assert_eq!(ok_line["result"], json!({}));
    let err_line = serde_json::to_value(srv.handle_line(over.as_bytes()).unwrap()).unwrap();
    assert_eq!(err_line["error"]["code"], ERR_INVALID_REQUEST);

    // serve with LF and CRLF accepts exact, rejects exact + 1
    for ending in ["\n", "\r\n"] {
        let mut srv = McpServer::new(Arc::new(InMemoryMcpBackend::new()), config);
        let input = format!("{exact}{ending}{over}{ending}");
        let mut reader = Cursor::new(input.into_bytes());
        let mut output = Vec::new();
        srv.serve(&mut reader, &mut output).unwrap();
        let text = String::from_utf8(output).unwrap();
        let resps: Vec<Value> = text
            .lines()
            .filter(|l| !l.trim().is_empty())
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(resps.len(), 2, "ending={ending:?}");
        assert_eq!(
            resps[0]["result"],
            json!({}),
            "exact frame failed for {ending:?}"
        );
        assert_eq!(
            resps[1]["error"]["code"], ERR_INVALID_REQUEST,
            "over-limit frame not rejected for {ending:?}"
        );
    }
}

#[test]
fn strict_envelope_and_method_params_validation() {
    let cases = [
        // Unknown top-level JSON-RPC envelope field
        (
            json!({"jsonrpc": "2.0", "id": 1, "method": "ping", "extra": true}),
            ERR_INVALID_REQUEST,
        ),
        // Unknown field in initialize params
        (
            json!({"jsonrpc": "2.0", "id": 2, "method": "initialize", "params": {"protocolVersion": MCP_PROTOCOL_VERSION, "extra": 1}}),
            ERR_INVALID_PARAMS,
        ),
        // Non-object capabilities in initialize
        (
            json!({"jsonrpc": "2.0", "id": 3, "method": "initialize", "params": {"capabilities": []}}),
            ERR_INVALID_PARAMS,
        ),
        // Non-object clientInfo in initialize
        (
            json!({"jsonrpc": "2.0", "id": 4, "method": "initialize", "params": {"clientInfo": "bad"}}),
            ERR_INVALID_PARAMS,
        ),
        // Non-empty params on ping
        (
            json!({"jsonrpc": "2.0", "id": 5, "method": "ping", "params": {"extra": 1}}),
            ERR_INVALID_PARAMS,
        ),
        // Array params on ping
        (
            json!({"jsonrpc": "2.0", "id": 6, "method": "ping", "params": []}),
            ERR_INVALID_PARAMS,
        ),
        // notifications/initialized with an id must be rejected
        (
            json!({"jsonrpc": "2.0", "id": 7, "method": "notifications/initialized"}),
            ERR_INVALID_REQUEST,
        ),
        // Non-empty cursor in tools/list
        (
            json!({"jsonrpc": "2.0", "id": 8, "method": "tools/list", "params": {"cursor": "page-2"}}),
            ERR_INVALID_PARAMS,
        ),
    ];

    for (req, expected_code) in cases {
        let responses = run_lines(McpServerConfig::default(), &[&req.to_string()]);
        assert_eq!(responses.len(), 1, "req={req}");
        assert_eq!(
            responses[0]["error"]["code"], expected_code,
            "req={req}, resp={}",
            responses[0]
        );
    }
}

#[test]
fn server_exposes_is_initialized_state_and_rejects_invalid_initialized_notification() {
    let backend = Arc::new(InMemoryMcpBackend::new());
    let mut server = McpServer::new(backend, McpServerConfig::default());
    assert!(!server.is_initialized());

    // Notification with non-empty params must not initialize the server.
    let bad_notif = json!({
        "jsonrpc": "2.0",
        "method": "notifications/initialized",
        "params": { "unexpected": true }
    });
    assert!(
        server
            .handle_line(bad_notif.to_string().as_bytes())
            .is_none()
    );
    assert!(!server.is_initialized());

    // Request with id on notifications/initialized must fail and not initialize.
    let bad_req = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "notifications/initialized"
    });
    let resp =
        serde_json::to_value(server.handle_line(bad_req.to_string().as_bytes()).unwrap()).unwrap();
    assert_eq!(resp["error"]["code"], ERR_INVALID_REQUEST);
    assert!(!server.is_initialized());

    // Valid notification initializes the server.
    let good_notif = json!({
        "jsonrpc": "2.0",
        "method": "notifications/initialized"
    });
    assert!(
        server
            .handle_line(good_notif.to_string().as_bytes())
            .is_none()
    );
    assert!(server.is_initialized());
}
