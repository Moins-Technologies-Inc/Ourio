//! CLI golden output tests (human & JSON), token resolution, and end-to-end `ourio-ctl` tests.

use std::os::unix::fs::PermissionsExt;
use std::process::Command as StdCommand;
use std::sync::Arc;
use std::time::Duration;

use ourio_automation::cli::{
    Command, execute_command, format_action_ok, format_panes, format_sessions, format_status,
    format_tabs, format_windows, format_workspaces, resolve_socket_path, resolve_token,
};
use ourio_automation::{
    AutomationClient, AutomationConfig, AutomationServer, ClientError, InMemoryBackend, PaneInfo,
    ServerStatus, SessionInfo, TabInfo, WindowInfo, WorkspaceInfo,
};
use serde_json::Value;
use tempfile::TempDir;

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

#[test]
fn golden_human_and_json_status_output() {
    let status = ServerStatus {
        pid: 4242,
        protocol_version: "ourio.v1".to_owned(),
        control_enabled: true,
        windows: 1,
        workspaces: 2,
        sessions: 3,
        tabs: 4,
        panes: 5,
    };

    let human = format_status(&status, false).unwrap();
    let expected_human = "\
PID:              4242
Protocol:         ourio.v1
Control Enabled:  true
Windows:          1
Workspaces:       2
Sessions:         3
Tabs:             4
Panes:            5";
    assert_eq!(human, expected_human);

    let json_out = format_status(&status, true).unwrap();
    let parsed: Value = serde_json::from_str(&json_out).unwrap();
    assert_eq!(parsed["pid"], 4242);
    assert_eq!(parsed["protocol_version"], "ourio.v1");
    assert_eq!(parsed["control_enabled"], true);
    assert_eq!(parsed["panes"], 5);
}

#[test]
fn golden_human_and_json_collection_outputs() {
    let windows = vec![WindowInfo {
        id: "win-1".to_owned(),
        title: "Main".to_owned(),
        focused: true,
    }];
    assert_eq!(
        format_windows(&windows, false).unwrap(),
        "ID\tFOCUSED\tTITLE\nwin-1\ttrue\tMain"
    );
    assert_eq!(format_windows(&[], false).unwrap(), "(no windows)");

    let workspaces = vec![WorkspaceInfo {
        id: "ws-1".to_owned(),
        name: "Dev".to_owned(),
        window_id: "win-1".to_owned(),
        focused: false,
    }];
    assert_eq!(
        format_workspaces(&workspaces, false).unwrap(),
        "ID\tWINDOW\tFOCUSED\tNAME\nws-1\twin-1\tfalse\tDev"
    );

    let sessions = vec![SessionInfo {
        id: "sess-1".to_owned(),
        name: "main".to_owned(),
        workspace_id: "ws-1".to_owned(),
        active: true,
    }];
    assert_eq!(
        format_sessions(&sessions, false).unwrap(),
        "ID\tWORKSPACE\tACTIVE\tNAME\nsess-1\tws-1\ttrue\tmain"
    );

    let tabs = vec![TabInfo {
        id: "tab-1".to_owned(),
        title: "Shell".to_owned(),
        session_id: "sess-1".to_owned(),
        active: true,
    }];
    assert_eq!(
        format_tabs(&tabs, false).unwrap(),
        "ID\tSESSION\tACTIVE\tTITLE\ntab-1\tsess-1\ttrue\tShell"
    );

    let panes = vec![PaneInfo {
        id: "pane-1".to_owned(),
        title: "zsh".to_owned(),
        tab_id: "tab-1".to_owned(),
        focused: true,
    }];
    assert_eq!(
        format_panes(&panes, false).unwrap(),
        "ID\tTAB\tFOCUSED\tTITLE\npane-1\ttab-1\ttrue\tzsh"
    );

    let json_panes = format_panes(&panes, true).unwrap();
    let parsed: Value = serde_json::from_str(&json_panes).unwrap();
    assert_eq!(parsed[0]["id"], "pane-1");
    assert_eq!(parsed[0]["focused"], true);

    assert_eq!(
        format_action_ok("focus_pane", "pane-1", false).unwrap(),
        "ok: focus_pane pane-1"
    );
    let action_json: Value =
        serde_json::from_str(&format_action_ok("focus_pane", "pane-1", true).unwrap()).unwrap();
    assert_eq!(action_json["ok"], true);
    assert_eq!(action_json["action"], "focus_pane");
    assert_eq!(action_json["target"], "pane-1");
}

#[test]
fn token_resolution_supports_flag_file_and_env_precedence() {
    let dir = private_tempdir();
    let tok_file = dir.path().join("token.txt");
    std::fs::write(&tok_file, "file-token-abc\n").unwrap();

    // Direct flag wins.
    let t = resolve_token(
        Some("flag-token"),
        Some(&tok_file),
        Some("env-token"),
        Some(&tok_file),
    )
    .unwrap();
    assert_eq!(t.as_str(), "flag-token");

    // Flag file wins over env.
    let t = resolve_token(None, Some(&tok_file), Some("env-token"), None).unwrap();
    assert_eq!(t.as_str(), "file-token-abc");

    // Env token wins over env file.
    let t = resolve_token(None, None, Some("env-token"), Some(&tok_file)).unwrap();
    assert_eq!(t.as_str(), "env-token");

    // Env file fallback.
    let t = resolve_token(None, None, None, Some(&tok_file)).unwrap();
    assert_eq!(t.as_str(), "file-token-abc");

    // Missing everywhere fails cleanly.
    assert!(resolve_token(None, None, None, None).is_err());
}

#[tokio::test]
async fn execute_command_runs_observe_and_control_against_live_server() {
    let dir = private_tempdir();
    let backend = sample_backend();
    let server = AutomationServer::bind(enabled_config(&dir, true), backend.clone()).unwrap();
    let path = server.socket_path().to_path_buf();
    let control_token = server.tokens().control().unwrap().as_str().to_owned();
    let handle = server.spawn();

    let client = AutomationClient::new(&path, control_token);

    let ws_json = execute_command(&client, &Command::Workspaces, true)
        .await
        .unwrap();
    let parsed: Value = serde_json::from_str(&ws_json).unwrap();
    assert_eq!(parsed.as_array().unwrap().len(), 2);

    let focus_out = execute_command(
        &client,
        &Command::FocusWorkspace {
            workspace_id: "ws-1".to_owned(),
        },
        false,
    )
    .await
    .unwrap();
    assert_eq!(focus_out, "ok: focus_workspace ws-1");
    assert_eq!(backend.focused_workspace().as_deref(), Some("ws-1"));

    let run_out = execute_command(
        &client,
        &Command::RunCommand {
            pane_id: "pane-1".to_owned(),
            command: "echo ok".to_owned(),
        },
        true,
    )
    .await
    .unwrap();
    let run_parsed: Value = serde_json::from_str(&run_out).unwrap();
    assert_eq!(run_parsed["ok"], true);
    assert_eq!(run_parsed["action"], "run_command");
    assert_eq!(run_parsed["target"], "pane-1");

    handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ourio_ctl_binary_end_to_end_json_and_token_file() {
    let dir = private_tempdir();
    let backend = sample_backend();
    let server = AutomationServer::bind(enabled_config(&dir, true), backend.clone()).unwrap();
    let sock_path = server.socket_path().to_path_buf();
    let observe_token = server.tokens().observe().as_str().to_owned();
    let control_token = server.tokens().control().unwrap().as_str().to_owned();
    let handle = server.spawn();

    let token_file = dir.path().join("control.tok");
    std::fs::write(&token_file, format!("{control_token}\n")).unwrap();

    let bin = env!("CARGO_BIN_EXE_ourio-ctl");

    // 1. Observe via env token with --json.
    let out = StdCommand::new(bin)
        .arg("--socket")
        .arg(&sock_path)
        .arg("--json")
        .arg("panes")
        .env("OURIO_AUTOMATION_TOKEN", &observe_token)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let panes: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(panes[0]["id"], "pane-1");

    // 2. Control via --token-file with human output.
    let out2 = StdCommand::new(bin)
        .arg("--socket")
        .arg(&sock_path)
        .arg("--token-file")
        .arg(&token_file)
        .arg("focus-pane")
        .arg("pane-1")
        .output()
        .unwrap();
    assert!(
        out2.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out2.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&out2.stdout).trim(),
        "ok: focus_pane pane-1"
    );
    assert_eq!(backend.focused_pane().as_deref(), Some("pane-1"));

    // 3. Unauthorized control with observe token fails cleanly and does not leak token.
    let out3 = StdCommand::new(bin)
        .arg("--socket")
        .arg(&sock_path)
        .arg("focus-pane")
        .arg("pane-1")
        .env("OURIO_AUTOMATION_TOKEN", &observe_token)
        .output()
        .unwrap();
    assert!(!out3.status.success());
    let stderr = String::from_utf8_lossy(&out3.stderr);
    assert!(
        !stderr.contains(&observe_token),
        "stderr leaked token: {stderr}"
    );

    // 4. Socket via env + send-input via --token flag.
    let out4 = StdCommand::new(bin)
        .arg("--token")
        .arg(&control_token)
        .arg("send-input")
        .arg("pane-1")
        .arg("ls\n")
        .env("OURIO_AUTOMATION_SOCKET", &sock_path)
        .output()
        .unwrap();
    assert!(
        out4.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out4.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&out4.stdout).trim(),
        "ok: send_input pane-1"
    );
    assert_eq!(
        backend.recorded_inputs(),
        vec![("pane-1".to_owned(), "ls\n".to_owned())]
    );

    handle.shutdown().await;
}

#[test]
fn f2_explicit_empty_socket_flag_fails_closed_without_env_fallback() {
    let err = resolve_socket_path(
        Some(std::path::Path::new("")),
        Some(std::path::Path::new("/run/user/1000/ourio/ctl-1.sock")),
    )
    .unwrap_err();
    assert!(
        matches!(err, ClientError::InvalidConfig(_)),
        "explicit empty --socket must fail closed with InvalidConfig, got: {err:?}"
    );
}

#[test]
fn f4_token_file_rejects_oversized_and_invalid_utf8_and_trims_crlf() {
    let dir = private_tempdir();

    // 4097 bytes exceeds MAX_TOKEN_FILE_BYTES (4096) -> InvalidConfig.
    let big_file = dir.path().join("big.tok");
    std::fs::write(&big_file, "a".repeat(4097)).unwrap();
    let err = resolve_token(None, Some(&big_file), None, None).unwrap_err();
    assert!(
        matches!(err, ClientError::InvalidConfig(_)),
        "expected InvalidConfig for >4096 byte token file, got: {err:?}"
    );

    // Exactly 4096 bytes succeeds.
    let exact_file = dir.path().join("exact.tok");
    let exact_tok = "b".repeat(4096);
    std::fs::write(&exact_file, &exact_tok).unwrap();
    let got = resolve_token(None, Some(&exact_file), None, None).unwrap();
    assert_eq!(got.as_str(), exact_tok);

    // Invalid UTF-8 -> InvalidConfig.
    let bad_utf8 = dir.path().join("bad.tok");
    std::fs::write(&bad_utf8, [0xff, 0xfe, 0x00, 0x80]).unwrap();
    let err = resolve_token(None, Some(&bad_utf8), None, None).unwrap_err();
    assert!(
        matches!(err, ClientError::InvalidConfig(_)),
        "expected InvalidConfig for invalid UTF-8 token file, got: {err:?}"
    );

    // Trailing CRLF trimmed in place.
    let crlf_file = dir.path().join("crlf.tok");
    std::fs::write(&crlf_file, "my-secret-token\r\n\r\n").unwrap();
    let got = resolve_token(None, Some(&crlf_file), None, None).unwrap();
    assert_eq!(got.as_str(), "my-secret-token");
}

#[test]
fn f5_human_mode_sanitizes_control_and_bidi_chars_while_json_is_lossless() {
    let nasty_title = "top\tcol\nrow\rcr\x1b[31mred\u{009B}c1\u{202E}bidi";
    let windows = vec![WindowInfo {
        id: "win\t1\n2".to_owned(),
        title: nasty_title.to_owned(),
        focused: true,
    }];

    let human = format_windows(&windows, false).unwrap();
    let lines: Vec<&str> = human.lines().collect();
    assert_eq!(
        lines.len(),
        2,
        "human TSV must have exactly 2 lines: {human:?}"
    );
    let cols: Vec<&str> = lines[1].split('\t').collect();
    assert_eq!(
        cols.len(),
        3,
        "human TSV row must have exactly 3 columns: {human:?}"
    );
    for col in cols {
        assert!(
            !col.chars().any(|c| c.is_control() || c == '\u{202E}'),
            "sanitized TSV field still contained control or bidi char: {col:?}"
        );
    }

    // JSON output must remain completely lossless.
    let json_out = format_windows(&windows, true).unwrap();
    let parsed: Value = serde_json::from_str(&json_out).unwrap();
    assert_eq!(parsed[0]["id"], "win\t1\n2");
    assert_eq!(parsed[0]["title"], nasty_title);

    // Action ok human output also sanitizes control and bidi characters.
    let action_human =
        format_action_ok("focus_pane", "pane-1\n\x1b[31m\u{202E}evil", false).unwrap();
    assert!(
        !action_human
            .chars()
            .any(|c| c.is_control() || c == '\u{202E}'),
        "format_action_ok leaked control or bidi char: {action_human:?}"
    );
    let action_json: Value = serde_json::from_str(
        &format_action_ok("focus_pane", "pane-1\n\x1b[31m\u{202E}evil", true).unwrap(),
    )
    .unwrap();
    assert_eq!(action_json["target"], "pane-1\n\x1b[31m\u{202E}evil");
}
