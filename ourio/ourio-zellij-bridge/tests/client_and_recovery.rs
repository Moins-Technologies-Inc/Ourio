//! Integration tests for `ZellijBridgeClient` argv building, input validation,
//! timeout handling, and `BridgeRecoveryController` backoff/fallback logic.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::time::Duration;

use ourio_zellij_bridge::{
    BRIDGE_PIPE_NAME, BRIDGE_SCHEMA_V1, BackoffPolicy, BridgeError, BridgeHealth,
    BridgeRecoveryController, DisconnectReason, FocusDirection, RecoveryOption, SplitDirection,
    ZellijBridgeClient, parse_list_sessions_output,
};
use serde_json::json;
use tempfile::TempDir;

fn write_stub_script(dir: &Path, name: &str, body: &str) -> std::path::PathBuf {
    let path = dir.join(name);
    fs::write(&path, body).expect("write stub script");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod 0755");
    path
}

#[test]
fn builds_validated_action_and_pipe_args() {
    let new_tab = ZellijBridgeClient::build_new_tab_args(
        "work-1",
        Some("build"),
        Some(Path::new("/tmp/proj")),
    )
    .expect("new_tab args");
    assert_eq!(
        new_tab,
        vec![
            "--session=work-1",
            "action",
            "new-tab",
            "--name",
            "build",
            "--cwd",
            "/tmp/proj",
        ]
    );

    let go_tab = ZellijBridgeClient::build_go_to_tab_args("work-1", 2).expect("go_to_tab args");
    assert_eq!(go_tab, vec!["--session=work-1", "action", "go-to-tab", "2"]);

    let go_tab_id =
        ZellijBridgeClient::build_go_to_tab_by_id_args("work-1", 7).expect("go_to_tab_by_id args");
    assert_eq!(
        go_tab_id,
        vec!["--session=work-1", "action", "go-to-tab-by-id", "7"]
    );

    let go_name = ZellijBridgeClient::build_go_to_tab_name_args("work-1", "logs", true)
        .expect("go_to_tab_name args");
    assert_eq!(
        go_name,
        vec![
            "--session=work-1",
            "action",
            "go-to-tab-name",
            "--create",
            "logs"
        ]
    );

    let rename = ZellijBridgeClient::build_rename_tab_args("work-1", "editor", Some(4))
        .expect("rename_tab args");
    assert_eq!(
        rename,
        vec![
            "--session=work-1",
            "action",
            "rename-tab",
            "--tab-id",
            "4",
            "editor"
        ]
    );

    let close_tab =
        ZellijBridgeClient::build_close_tab_args("work-1", Some(4)).expect("close_tab args");
    assert_eq!(
        close_tab,
        vec!["--session=work-1", "action", "close-tab", "--tab-id", "4"]
    );

    let new_pane = ZellijBridgeClient::build_new_pane_args(
        "work-1",
        Some(SplitDirection::Right),
        Some("runner"),
        Some(Path::new("/tmp")),
    )
    .expect("new_pane args");
    assert_eq!(
        new_pane,
        vec![
            "--session=work-1",
            "action",
            "new-pane",
            "--direction",
            "right",
            "--name",
            "runner",
            "--cwd",
            "/tmp",
        ]
    );

    let focus = ZellijBridgeClient::build_move_focus_args("work-1", FocusDirection::Left)
        .expect("move_focus args");
    assert_eq!(
        focus,
        vec!["--session=work-1", "action", "move-focus", "left"]
    );

    let close_pane = ZellijBridgeClient::build_close_pane_args("work-1", Some("terminal_7"))
        .expect("close_pane args");
    assert_eq!(
        close_pane,
        vec![
            "--session=work-1",
            "action",
            "close-pane",
            "--pane-id",
            "terminal_7"
        ]
    );

    let list = ZellijBridgeClient::build_list_sessions_args();
    assert_eq!(list, vec!["list-sessions", "--no-formatting"]);

    let pipe = ZellijBridgeClient::build_pipe_args("work-1", "ping", json!({ "seq": 1 }))
        .expect("pipe args");
    assert_eq!(pipe[0], "--session=work-1");
    assert_eq!(pipe[1], "pipe");
    assert_eq!(pipe[2], "--name");
    assert_eq!(pipe[3], BRIDGE_PIPE_NAME);
    assert_eq!(pipe[4], "--");
    let payload: serde_json::Value =
        serde_json::from_str(pipe[5].to_str().expect("utf8")).expect("json");
    assert_eq!(payload["schema"], BRIDGE_SCHEMA_V1);
    assert_eq!(payload["op"], "ping");
}

#[test]
fn rejects_unsafe_session_tab_pane_and_binary_inputs() {
    assert!(matches!(
        ZellijBridgeClient::build_go_to_tab_args("-evil", 1),
        Err(BridgeError::InvalidSessionName { .. })
    ));
    assert!(matches!(
        ZellijBridgeClient::build_go_to_tab_args("bad\0name", 1),
        Err(BridgeError::InvalidSessionName { .. })
    ));
    assert!(matches!(
        ZellijBridgeClient::build_go_to_tab_args(&"a".repeat(129), 1),
        Err(BridgeError::InvalidSessionName { .. })
    ));
    assert!(matches!(
        ZellijBridgeClient::build_go_to_tab_args("work-1", 0),
        Err(BridgeError::InvalidTabIndex { index: 0 })
    ));
    assert!(matches!(
        ZellijBridgeClient::build_rename_tab_args("work-1", "--flag", None),
        Err(BridgeError::InvalidTabName { .. })
    ));
    assert!(matches!(
        ZellijBridgeClient::build_rename_tab_args("work-1", "bad\nname", None),
        Err(BridgeError::InvalidTabName { .. })
    ));
    assert!(matches!(
        ZellijBridgeClient::build_close_pane_args("work-1", Some("rm -rf /")),
        Err(BridgeError::InvalidPaneId { .. })
    ));
    assert!(matches!(
        ZellijBridgeClient::try_new("../zellij"),
        Err(BridgeError::InvalidBinary { .. })
    ));
}

#[test]
fn parses_list_sessions_no_formatting_output() {
    let raw = "\
alpha [Created 5s ago]
beta [Created 2m 10s ago] (current)
gamma [Created 1h ago] (EXITED - attach to resurrect)
";
    let sessions = parse_list_sessions_output(raw);
    assert_eq!(sessions.len(), 3);
    assert_eq!(sessions[0].name, "alpha");
    assert!(!sessions[0].is_current);
    assert!(!sessions[0].is_exited);
    assert_eq!(sessions[1].name, "beta");
    assert!(sessions[1].is_current);
    assert!(!sessions[1].is_exited);
    assert_eq!(sessions[2].name, "gamma");
    assert!(!sessions[2].is_current);
    assert!(sessions[2].is_exited);
}

#[test]
fn stub_binary_timeout_kills_child_and_triggers_recovery() {
    let tmp = TempDir::new().expect("tempdir");
    let stub = write_stub_script(tmp.path(), "slow-zellij", "#!/bin/sh\nsleep 30\n");
    let client = ZellijBridgeClient::try_new(&stub)
        .expect("valid stub")
        .with_timeout(Duration::from_millis(120));

    let err = client
        .list_sessions()
        .expect_err("slow stub should time out");
    assert!(matches!(err, BridgeError::CommandTimedOut { .. }));

    let mut recovery =
        BridgeRecoveryController::new("work-1", BackoffPolicy::default()).expect("controller");
    let plan = recovery.record_error(&err);
    assert!(matches!(
        plan.health,
        BridgeHealth::Degraded {
            consecutive_failures: 1,
            last_reason: DisconnectReason::TimedOut
        }
    ));
    assert!(matches!(
        plan.recommended,
        RecoveryOption::ReconnectSession {
            ref session,
            attempt: 1,
            ..
        } if session == "work-1"
    ));
    assert_eq!(
        plan.fallback,
        RecoveryOption::PlainShellFallback {
            cli_flag: "--plain"
        }
    );
}

#[test]
fn recovery_escalates_to_plain_shell_fallback_after_max_attempts() {
    let policy = BackoffPolicy {
        initial: Duration::from_millis(100),
        max: Duration::from_millis(400),
        max_attempts: 2,
    };
    let mut recovery = BridgeRecoveryController::new("work-1", policy).expect("controller");

    let plan1 = recovery.record_failure(DisconnectReason::ServerExited);
    assert!(plan1.can_retry_probe);
    assert!(matches!(
        plan1.recommended,
        RecoveryOption::ReconnectSession {
            backoff,
            attempt: 1,
            max_attempts: 2,
            ..
        } if backoff == Duration::from_millis(100)
    ));

    let plan2 = recovery.record_failure(DisconnectReason::ServerExited);
    assert!(!plan2.can_retry_probe);
    assert!(matches!(
        plan2.health,
        BridgeHealth::Disconnected {
            consecutive_failures: 2,
            last_reason: DisconnectReason::ServerExited
        }
    ));
    assert_eq!(
        plan2.recommended,
        RecoveryOption::PlainShellFallback {
            cli_flag: "--plain"
        }
    );

    recovery.record_success();
    assert_eq!(*recovery.health(), BridgeHealth::Connected);
}

#[test]
fn stub_binary_server_crash_detected_by_probe_and_update() {
    let tmp = TempDir::new().expect("tempdir");
    let stub = write_stub_script(
        tmp.path(),
        "crashed-zellij",
        "#!/bin/sh\necho 'other-session [Created 1s ago]'\n",
    );
    let client = ZellijBridgeClient::try_new(&stub)
        .expect("valid stub")
        .with_socket_dir(tmp.path())
        .expect("valid socket dir");

    let mut recovery = BridgeRecoveryController::new("gone-session", BackoffPolicy::default())
        .expect("controller");
    let plan = recovery.probe_and_update(&client);
    assert!(matches!(
        plan.health,
        BridgeHealth::Degraded {
            consecutive_failures: 1,
            last_reason: DisconnectReason::SessionNotFound
        }
    ));
}

#[test]
fn background_grandchild_holding_stdout_does_not_bypass_timeout() {
    let tmp = TempDir::new().expect("tempdir");
    let pid_file = tmp.path().join("bg.pid");
    let stub = write_stub_script(
        tmp.path(),
        "bg-stdout-zellij",
        &format!(
            "#!/bin/sh\nsleep 3 &\necho $! > '{}'\necho 'alpha [Created 1s ago]'\nexit 0\n",
            pid_file.display()
        ),
    );
    let client = ZellijBridgeClient::try_new(&stub)
        .expect("valid stub")
        .with_timeout(Duration::from_millis(150));

    let started = std::time::Instant::now();
    let _res = client.list_sessions();
    let elapsed = started.elapsed();
    assert!(
        elapsed < Duration::from_millis(1000),
        "child backgrounding sleep holding stdout bypassed timeout: elapsed={elapsed:?}"
    );
}

#[test]
fn timed_out_child_kills_grandchild_process_group() {
    let tmp = TempDir::new().expect("tempdir");
    let pid_file = tmp.path().join("grandchild.pid");
    let stub = write_stub_script(
        tmp.path(),
        "pgid-zellij",
        &format!(
            "#!/bin/sh\nsleep 4 &\necho $! > '{}'\nwait\n",
            pid_file.display()
        ),
    );
    let client = ZellijBridgeClient::try_new(&stub)
        .expect("valid stub")
        .with_timeout(Duration::from_millis(200));

    let err = client
        .list_sessions()
        .expect_err("stub waiting on grandchild should time out");
    assert!(matches!(err, BridgeError::CommandTimedOut { .. }));

    let grandchild_pid: u32 = fs::read_to_string(&pid_file)
        .expect("grandchild pid file written")
        .trim()
        .parse()
        .expect("valid pid");
    let proc_dir = std::path::PathBuf::from(format!("/proc/{grandchild_pid}"));
    let wait_deadline = std::time::Instant::now() + Duration::from_millis(500);
    while proc_dir.exists() && std::time::Instant::now() < wait_deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(
        !proc_dir.exists(),
        "grandchild process {grandchild_pid} survived parent timeout"
    );
}

#[test]
fn maps_real_zellij_disconnect_stderr_to_session_disconnected() {
    let tmp = TempDir::new().expect("tempdir");
    let cases = [
        ("no-active", "Error: No active session named work-1"),
        ("sess-not-found", "Session \"work-1\" not found"),
        ("failed-connect", "Failed to connect to socket"),
    ];
    for (name, msg) in cases {
        let stub = write_stub_script(
            tmp.path(),
            name,
            &format!("#!/bin/sh\necho '{msg}' >&2\nexit 1\n"),
        );
        let client = ZellijBridgeClient::try_new(&stub).expect("valid stub");
        let err = client
            .go_to_tab("work-1", 1)
            .expect_err("disconnected session must return error");
        assert!(
            matches!(
                err,
                BridgeError::SessionDisconnected { ref session, .. } if session == "work-1"
            ),
            "case `{name}` expected SessionDisconnected, got {err:?}"
        );
    }
}
