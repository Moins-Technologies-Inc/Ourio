//! Integration tests for capability gating, tool listing, execution, and strict argument validation.

use std::sync::Arc;

use ourio_automation::{
    InMemoryBackend, PaneInfo, SessionInfo, TabInfo, WindowInfo, WorkspaceInfo,
};
use ourio_mcp::{
    AutomationBackendAdapter, ERR_CAPABILITY_DENIED, ERR_INVALID_PARAMS, ERR_UNSUPPORTED,
    InMemoryMcpBackend, McpCapabilities, McpServer, McpServerConfig,
};
use serde_json::{Value, json};

const READ_ONLY_TOOLS: &[&str] = &[
    "ourio_status",
    "ourio_list_windows",
    "ourio_list_workspaces",
    "ourio_list_sessions",
    "ourio_list_tabs",
    "ourio_list_panes",
];

const CONTROL_TOOLS: &[&str] = &[
    "ourio_open_workspace",
    "ourio_switch_workspace",
    "ourio_new_tab",
    "ourio_split_pane",
    "ourio_focus_pane",
    "ourio_send_input",
    "ourio_run_command",
];

fn seeded_backend() -> Arc<InMemoryMcpBackend> {
    let backend = InMemoryMcpBackend::new();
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

fn call_one(server: &mut McpServer<InMemoryMcpBackend>, req: Value) -> Value {
    let line = req.to_string();
    let resp = server.handle_line(line.as_bytes()).unwrap();
    serde_json::to_value(resp).unwrap()
}

fn listed_tool_names(server: &mut McpServer<InMemoryMcpBackend>) -> Vec<String> {
    let resp = call_one(
        server,
        json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}),
    );
    resp["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn default_launch_exposes_only_read_only_tools_and_denies_all_control_tools() {
    let mut server = McpServer::new(seeded_backend(), McpServerConfig::default());
    let names = listed_tool_names(&mut server);
    assert_eq!(names.len(), READ_ONLY_TOOLS.len());
    for tool in READ_ONLY_TOOLS {
        assert!(names.iter().any(|n| n == tool), "missing {tool}");
    }
    for tool in CONTROL_TOOLS {
        assert!(
            !names.iter().any(|n| n == tool),
            "unexpected control {tool}"
        );
    }

    let denied_calls = [
        ("ourio_open_workspace", json!({"name": "ops"})),
        ("ourio_switch_workspace", json!({"workspace_id": "ws-1"})),
        ("ourio_new_tab", json!({"session_id": "sess-1"})),
        (
            "ourio_split_pane",
            json!({"pane_id": "pane-1", "direction": "vertical"}),
        ),
        ("ourio_focus_pane", json!({"pane_id": "pane-1"})),
        (
            "ourio_send_input",
            json!({"pane_id": "pane-1", "data": "ls\n"}),
        ),
        (
            "ourio_run_command",
            json!({"pane_id": "pane-1", "command": "pwd"}),
        ),
    ];

    for (idx, (tool, args)) in denied_calls.iter().enumerate() {
        let resp = call_one(
            &mut server,
            json!({
                "jsonrpc": "2.0",
                "id": idx + 10,
                "method": "tools/call",
                "params": { "name": tool, "arguments": args }
            }),
        );
        assert_eq!(
            resp["error"]["code"], ERR_CAPABILITY_DENIED,
            "tool {tool} must be denied by default"
        );
        assert_eq!(resp["error"]["data"]["error"], "capability_denied");
        assert_eq!(resp["error"]["data"]["tool"], *tool);
    }
}

#[test]
fn enable_control_exposes_layout_tools_but_keeps_send_input_and_run_command_denied() {
    let cfg = McpServerConfig {
        capabilities: McpCapabilities {
            control: true,
            send_input: false,
            run_command: false,
        },
        ..McpServerConfig::default()
    };
    let mut server = McpServer::new(seeded_backend(), cfg);
    let names = listed_tool_names(&mut server);
    assert!(names.contains(&"ourio_open_workspace".to_owned()));
    assert!(names.contains(&"ourio_switch_workspace".to_owned()));
    assert!(names.contains(&"ourio_new_tab".to_owned()));
    assert!(names.contains(&"ourio_split_pane".to_owned()));
    assert!(names.contains(&"ourio_focus_pane".to_owned()));
    assert!(!names.contains(&"ourio_send_input".to_owned()));
    assert!(!names.contains(&"ourio_run_command".to_owned()));

    let send_resp = call_one(
        &mut server,
        json!({
            "jsonrpc": "2.0",
            "id": 20,
            "method": "tools/call",
            "params": {
                "name": "ourio_send_input",
                "arguments": { "pane_id": "pane-1", "data": "hi" }
            }
        }),
    );
    assert_eq!(send_resp["error"]["code"], ERR_CAPABILITY_DENIED);

    let run_resp = call_one(
        &mut server,
        json!({
            "jsonrpc": "2.0",
            "id": 21,
            "method": "tools/call",
            "params": {
                "name": "ourio_run_command",
                "arguments": { "pane_id": "pane-1", "command": "echo hi" }
            }
        }),
    );
    assert_eq!(run_resp["error"]["code"], ERR_CAPABILITY_DENIED);
}

#[test]
fn all_read_only_tools_return_structured_mcp_content() {
    let mut server = McpServer::new(seeded_backend(), McpServerConfig::default());
    for (idx, tool) in READ_ONLY_TOOLS.iter().enumerate() {
        let resp = call_one(
            &mut server,
            json!({
                "jsonrpc": "2.0",
                "id": idx + 1,
                "method": "tools/call",
                "params": { "name": tool, "arguments": {} }
            }),
        );
        assert_eq!(resp["result"]["isError"], false, "tool {tool} failed");
        let text = resp["result"]["content"][0]["text"].as_str().unwrap();
        let parsed: Value = serde_json::from_str(text).unwrap();
        assert!(parsed.is_object() || parsed.is_array());
    }
}

#[test]
fn all_control_tools_execute_when_capabilities_opted_in() {
    let backend = seeded_backend();
    let cfg = McpServerConfig {
        capabilities: McpCapabilities::all(),
        ..McpServerConfig::default()
    };
    let mut server = McpServer::new(backend.clone(), cfg);

    let calls = [
        (
            "ourio_open_workspace",
            json!({"name": "Ops", "window_id": "win-1"}),
        ),
        ("ourio_switch_workspace", json!({"workspace_id": "ws-1"})),
        (
            "ourio_new_tab",
            json!({"session_id": "sess-1", "title": "Logs"}),
        ),
        (
            "ourio_split_pane",
            json!({"pane_id": "pane-1", "direction": "horizontal"}),
        ),
        ("ourio_focus_pane", json!({"pane_id": "pane-1"})),
        (
            "ourio_send_input",
            json!({"pane_id": "pane-1", "data": "echo ok\n"}),
        ),
        (
            "ourio_run_command",
            json!({"pane_id": "pane-1", "command": "uname -a"}),
        ),
    ];

    for (idx, (tool, args)) in calls.iter().enumerate() {
        let resp = call_one(
            &mut server,
            json!({
                "jsonrpc": "2.0",
                "id": idx + 100,
                "method": "tools/call",
                "params": { "name": tool, "arguments": args }
            }),
        );
        assert_eq!(
            resp["result"]["isError"], false,
            "tool {tool} failed: {resp}"
        );
    }

    assert_eq!(backend.focused_workspace().as_deref(), Some("ws-1"));
    assert_eq!(backend.focused_pane().as_deref(), Some("pane-1"));
    assert_eq!(
        backend.recorded_inputs(),
        vec![("pane-1".to_owned(), "echo ok\n".to_owned())]
    );
    assert_eq!(
        backend.recorded_commands(),
        vec![("pane-1".to_owned(), "uname -a".to_owned())]
    );
}

#[test]
fn strict_schema_validation_rejects_unknown_fields_wrong_types_control_chars_nuls_and_overlong() {
    let cfg = McpServerConfig {
        capabilities: McpCapabilities::all(),
        ..McpServerConfig::default()
    };
    let mut server = McpServer::new(seeded_backend(), cfg);

    let overlong_id = "x".repeat(300);
    let overlong_input = "a".repeat(20_000);
    let overlong_cmd = "b".repeat(5_000);

    let invalid_cases = [
        // Unknown field on read-only tool
        ("ourio_status", json!({"extra": 1})),
        // Wrong type
        ("ourio_focus_pane", json!({"pane_id": 123})),
        // Unknown field on control tool
        (
            "ourio_focus_pane",
            json!({"pane_id": "pane-1", "force": true}),
        ),
        // Invalid enum value
        (
            "ourio_split_pane",
            json!({"pane_id": "pane-1", "direction": "diagonal"}),
        ),
        // Control char in identifier
        ("ourio_switch_workspace", json!({"workspace_id": "ws\n1"})),
        // Overlong identifier
        ("ourio_focus_pane", json!({"pane_id": overlong_id})),
        // NUL byte in send_input
        (
            "ourio_send_input",
            json!({"pane_id": "pane-1", "data": "abc\0def"}),
        ),
        // Overlong send_input
        (
            "ourio_send_input",
            json!({"pane_id": "pane-1", "data": overlong_input}),
        ),
        // Newline / ESC / NUL in run_command
        (
            "ourio_run_command",
            json!({"pane_id": "pane-1", "command": "ls\nrm -rf /"}),
        ),
        (
            "ourio_run_command",
            json!({"pane_id": "pane-1", "command": "echo \u{001b}[31m"}),
        ),
        // Overlong run_command
        (
            "ourio_run_command",
            json!({"pane_id": "pane-1", "command": overlong_cmd}),
        ),
    ];

    for (idx, (tool, args)) in invalid_cases.iter().enumerate() {
        let resp = call_one(
            &mut server,
            json!({
                "jsonrpc": "2.0",
                "id": idx + 200,
                "method": "tools/call",
                "params": { "name": tool, "arguments": args }
            }),
        );
        assert_eq!(
            resp["error"]["code"], ERR_INVALID_PARAMS,
            "case {idx} ({tool}) should fail validation: {resp}"
        );
    }
}

#[test]
fn automation_backend_adapter_hides_and_rejects_extended_layout_tools() {
    let adapter = Arc::new(AutomationBackendAdapter::new(Arc::new(
        InMemoryBackend::new(),
    )));
    let cfg = McpServerConfig {
        capabilities: McpCapabilities::all(),
        ..McpServerConfig::default()
    };
    let mut server = McpServer::new(adapter, cfg);

    let list_req = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"});
    let list_resp =
        serde_json::to_value(server.handle_line(list_req.to_string().as_bytes()).unwrap()).unwrap();
    let names: Vec<&str> = list_resp["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(names.len(), 10);
    assert!(!names.contains(&"ourio_open_workspace"));
    assert!(!names.contains(&"ourio_new_tab"));
    assert!(!names.contains(&"ourio_split_pane"));

    for (idx, (tool, args)) in [
        ("ourio_open_workspace", json!({"name": "ops"})),
        ("ourio_new_tab", json!({"session_id": "sess-1"})),
        (
            "ourio_split_pane",
            json!({"pane_id": "pane-1", "direction": "vertical"}),
        ),
    ]
    .iter()
    .enumerate()
    {
        let req = json!({
            "jsonrpc": "2.0",
            "id": idx + 10,
            "method": "tools/call",
            "params": { "name": tool, "arguments": args }
        });
        let resp =
            serde_json::to_value(server.handle_line(req.to_string().as_bytes()).unwrap()).unwrap();
        assert_eq!(
            resp["error"]["code"], ERR_UNSUPPORTED,
            "unsupported tool {tool} must fail closed: {resp}"
        );
    }
}
