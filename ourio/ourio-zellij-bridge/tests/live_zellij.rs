//! Live stock `/usr/bin/zellij` (`v0.46.1`) integration test using an isolated
//! short `ZELLIJ_SOCKET_DIR` under `/tmp` with RAII cleanup.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use ourio_zellij_bridge::{
    BackoffPolicy, BridgeError, BridgeHealth, BridgeRecoveryController, DisconnectReason,
    FocusDirection, RecoveryOption, SplitDirection, ZellijBridgeClient,
};
use serde_json::json;

static SOCKET_DIR_SEQ: AtomicU64 = AtomicU64::new(0);

/// Isolated short `ZELLIJ_SOCKET_DIR` and XDG directories under a `0700`
/// temporary directory under `/tmp` (Unix domain sockets have a ~108-byte
/// `sun_path` limit) with RAII `Drop` cleanup that kills the disposable
/// session and removes the root directory.
struct IsolatedZellijSession {
    zellij_bin: PathBuf,
    root_dir: PathBuf,
    socket_dir: PathBuf,
    session_name: String,
}

impl IsolatedZellijSession {
    fn start(zellij_bin: &Path) -> Self {
        let pid = std::process::id();
        let seq = SOCKET_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
        let root_dir = PathBuf::from(format!("/tmp/ozb-{pid}-{seq}"));
        let _ = fs::remove_dir_all(&root_dir);
        fs::create_dir_all(&root_dir).expect("create isolated root dir");
        fs::set_permissions(&root_dir, fs::Permissions::from_mode(0o700))
            .expect("chmod 0700 isolated root");

        let socket_dir = root_dir.join("s");
        let cache_dir = root_dir.join("cache");
        let data_dir = root_dir.join("data");
        let config_dir = root_dir.join("config");
        let runtime_dir = root_dir.join("runtime");
        for dir in [
            &socket_dir,
            &cache_dir,
            &data_dir,
            &config_dir,
            &runtime_dir,
        ] {
            fs::create_dir_all(dir).expect("create isolated subdir");
            fs::set_permissions(dir, fs::Permissions::from_mode(0o700))
                .expect("chmod 0700 isolated subdir");
        }

        let zellij_config_dir = config_dir.join("zellij");
        fs::create_dir_all(&zellij_config_dir).expect("create config/zellij");
        let config_path = zellij_config_dir.join("config.kdl");
        fs::write(
            &config_path,
            "show_startup_tips false\nshow_release_notes false\nsession_serialization false\n",
        )
        .expect("write isolated config.kdl");

        let session_name = format!("ozb-live-{pid}-{seq}");
        let mut start_cmd = Command::new(zellij_bin);
        start_cmd.arg("--config").arg(&config_path).args([
            "attach",
            "--create-background",
            &session_name,
        ]);
        Self::apply_isolated_env(&mut start_cmd, &root_dir, &socket_dir);
        let status = start_cmd
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .status()
            .expect("spawn zellij attach --create-background");
        assert!(
            status.success(),
            "failed to create disposable detached zellij session: {status}"
        );

        let guard = Self {
            zellij_bin: zellij_bin.to_path_buf(),
            root_dir,
            socket_dir,
            session_name,
        };

        // Wait until the background session appears in `list-sessions` AND
        // its initial tab layout has finished initializing.
        let client = guard.client();
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            if client.probe_session(&guard.session_name).unwrap_or(false) {
                let mut ready_cmd = Command::new(&guard.zellij_bin);
                ready_cmd.args([
                    &format!("--session={}", guard.session_name),
                    "action",
                    "query-tab-names",
                ]);
                Self::apply_isolated_env(&mut ready_cmd, &guard.root_dir, &guard.socket_dir);
                let ready = ready_cmd
                    .stdin(Stdio::null())
                    .stderr(Stdio::null())
                    .output()
                    .map(|o| o.status.success() && !o.stdout.is_empty())
                    .unwrap_or(false);
                if ready {
                    return guard;
                }
            }
            thread::sleep(Duration::from_millis(50));
        }
        panic!(
            "disposable zellij session `{}` did not become ready in time",
            guard.session_name
        );
    }

    fn apply_isolated_env(cmd: &mut Command, root_dir: &Path, socket_dir: &Path) {
        cmd.env("ZELLIJ_SOCKET_DIR", socket_dir)
            .env("XDG_CACHE_HOME", root_dir.join("cache"))
            .env("XDG_DATA_HOME", root_dir.join("data"))
            .env("XDG_CONFIG_HOME", root_dir.join("config"))
            .env("XDG_RUNTIME_DIR", root_dir.join("runtime"));
    }

    fn client(&self) -> ZellijBridgeClient {
        ZellijBridgeClient::try_new(&self.zellij_bin)
            .expect("valid zellij bin")
            .with_socket_dir(&self.socket_dir)
            .expect("valid socket dir")
            .with_xdg_base_dir(&self.root_dir)
            .expect("valid xdg base dir")
            .with_timeout(Duration::from_secs(5))
    }

    fn kill_session(&self) {
        let mut cmd = Command::new(&self.zellij_bin);
        cmd.args(["kill-session", &self.session_name]);
        Self::apply_isolated_env(&mut cmd, &self.root_dir, &self.socket_dir);
        let _ = cmd
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

impl Drop for IsolatedZellijSession {
    fn drop(&mut self) {
        self.kill_session();
        let mut cmd = Command::new(&self.zellij_bin);
        cmd.args(["delete-session", "--force", &self.session_name]);
        Self::apply_isolated_env(&mut cmd, &self.root_dir, &self.socket_dir);
        let _ = cmd
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        let _ = fs::remove_dir_all(&self.root_dir);
    }
}

#[test]
fn live_zellij_actions_and_kill_disconnect_recovery() {
    let zellij_bin = Path::new("/usr/bin/zellij");
    assert!(
        zellij_bin.exists(),
        "expected stock /usr/bin/zellij on workstation"
    );

    let live = IsolatedZellijSession::start(zellij_bin);
    let client = live.client();

    // 1. list-sessions --no-formatting sees ONLY our isolated session.
    let sessions = client.list_sessions().expect("list_sessions");
    assert_eq!(
        sessions.len(),
        1,
        "expected isolated list_sessions to see only `{}`: got {sessions:?}",
        live.session_name
    );
    assert_eq!(sessions[0].name, live.session_name);
    assert!(!sessions[0].is_exited);

    // 2. Real action and pipe commands against the live disposable session.
    let created_tab = client
        .new_tab(
            &live.session_name,
            Some("bridge-tab"),
            Some(Path::new("/tmp")),
        )
        .expect("new_tab");
    let tab_id = created_tab.expect("zellij 0.46.1 new-tab should return created tab ID");

    client
        .rename_tab(&live.session_name, "renamed-tab", Some(tab_id))
        .expect("rename_tab");

    client
        .go_to_tab(&live.session_name, 1)
        .expect("go_to_tab 1");

    client
        .go_to_tab_by_id(&live.session_name, tab_id)
        .expect("go_to_tab_by_id");

    client
        .go_to_tab_name(&live.session_name, "renamed-tab", false)
        .expect("go_to_tab_name");

    let _pipe_out = client
        .send_pipe(&live.session_name, "ping", json!({ "seq": 1 }))
        .expect("send_pipe");

    let created_pane = client
        .new_pane(
            &live.session_name,
            Some(SplitDirection::Right),
            Some("worker-pane"),
            Some(Path::new("/tmp")),
        )
        .expect("new_pane");
    assert!(
        created_pane
            .as_deref()
            .is_some_and(|id| id.starts_with("terminal_")),
        "zellij 0.46.1 new-pane should return terminal_<id>, got {created_pane:?}"
    );

    // In a headless `--create-background` session with no attached TTY client,
    // stock Zellij 0.46.1 rejects `move-focus` with exit code 2 ("No connected
    // clients to move focus for"). Verify our client surfaces that cleanly.
    let focus_err = client
        .move_focus(&live.session_name, FocusDirection::Left)
        .expect_err("move_focus without attached client should return CommandFailed");
    assert!(
        matches!(
            focus_err,
            BridgeError::CommandFailed { ref stderr, .. }
                if stderr.to_ascii_lowercase().contains("no connected clients")
        ),
        "unexpected move_focus error: {focus_err:?}"
    );

    client
        .close_pane(&live.session_name, created_pane.as_deref())
        .expect("close_pane");

    client
        .close_tab(&live.session_name, Some(tab_id))
        .expect("close_tab");

    // 3. Recovery controller starts healthy while session is alive.
    let mut recovery = BridgeRecoveryController::new(&live.session_name, BackoffPolicy::default())
        .expect("recovery controller");
    let healthy_plan = recovery.probe_and_update(&client);
    assert_eq!(healthy_plan.health, BridgeHealth::Connected);

    // 4. Kill the Zellij session server and verify disconnect detection.
    live.kill_session();
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut detected = None;
    while Instant::now() < deadline {
        let plan = recovery.probe_and_update(&client);
        if !matches!(plan.health, BridgeHealth::Connected) {
            detected = Some(plan);
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }

    let plan = detected.expect("expected kill_session to trigger disconnect detection");
    assert!(
        matches!(
            plan.health,
            BridgeHealth::Degraded {
                last_reason: DisconnectReason::SessionNotFound | DisconnectReason::ServerExited,
                ..
            } | BridgeHealth::Disconnected {
                last_reason: DisconnectReason::SessionNotFound | DisconnectReason::ServerExited,
                ..
            }
        ),
        "unexpected health after kill: {:?}",
        plan.health
    );
    assert_eq!(
        plan.fallback,
        RecoveryOption::PlainShellFallback {
            cli_flag: "--plain"
        }
    );

    // Subsequent action against the killed session must map to SessionDisconnected.
    let action_err = client
        .go_to_tab(&live.session_name, 1)
        .expect_err("go_to_tab on killed session must fail");
    assert!(
        matches!(
            action_err,
            BridgeError::SessionDisconnected { ref session, .. } if session == &live.session_name
        ),
        "expected SessionDisconnected after kill_session, got {action_err:?}"
    );
}
