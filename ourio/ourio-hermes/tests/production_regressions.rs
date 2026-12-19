//! Regression tests for round-1 review findings F1–F8 (`OUR-M4-2`).

mod isolated;

use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use ourio_hermes::{
    AltScreenTracker, HermesRecoveryError, HermesRecoveryLifecycle,
    MAX_BANNER_DETAIL_LEN, PaneObservation, PaneWorkloadKind, RecoveryAction,
    RecoveryBanner, RecoveryFailureReason, ResumeCommand, ResumeMode, ResurrectionStatus,
    SanitizedProgram, SessionSerializationPolicy, ZellijResurrectionRegistrar,
    sanitize_banner_text,
};
use tempfile::tempdir;

use isolated::PrivateEnv;

static STUB_TEST_LOCK: Mutex<()> = Mutex::new(());

fn write_executable_stub(path: &Path, contents: &str) {
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, contents).expect("write temp stub");
    fs::set_permissions(&tmp, fs::Permissions::from_mode(0o755))
        .expect("chmod temp stub");
    fs::rename(&tmp, path).expect("rename stub");
}

#[test]
fn f1_v0_46_registrar_and_lifecycle_use_set_resurrect_command() {
    let _lock = STUB_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tempdir().expect("tempdir");
    let log_path = dir.path().join("argv.log");
    let stub = dir.path().join("fake-zellij");
    write_executable_stub(
        &stub,
        &format!(
            "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"{}\"\n",
            log_path.display()
        ),
    );

    let registrar = ZellijResurrectionRegistrar::for_zellij_v0_46(&stub)
        .expect("valid v0.46 registrar")
        .with_pane_id("terminal_2")
        .expect("valid pane id");
    assert_eq!(registrar.subcommand().as_str(), "set-resurrect-command");

    registrar
        .register_argv(Path::new("/srv/test/repo"), &["/bin/sh".to_owned()])
        .expect("register_argv succeeds");
    let recorded: Vec<String> = fs::read_to_string(&log_path)
        .expect("read log")
        .lines()
        .map(ToOwned::to_owned)
        .collect();
    assert_eq!(
        recorded.get(1).map(String::as_str),
        Some("set-resurrect-command")
    );
}

#[test]
fn f2_deserialization_rejects_untrusted_cwd_binary_program_and_banner_bypasses() {
    // RecoveryAction::FreshShell with relative cwd or shell-injection binary must be rejected
    let bad_action_cwd =
        r#"{"FreshShell":{"shell":"/bin/sh","cwd":"relative/../escape"}}"#;
    assert!(
        serde_json::from_str::<RecoveryAction>(bad_action_cwd).is_err(),
        "must reject relative/traversal cwd in RecoveryAction::FreshShell"
    );
    let bad_action_bin = r#"{"FreshShell":{"shell":"/bin/sh;id","cwd":"/srv/test"}}"#;
    assert!(
        serde_json::from_str::<RecoveryAction>(bad_action_bin).is_err(),
        "must reject shell metacharacters in RecoveryAction::FreshShell binary"
    );
    let bad_retry_cwd = r#"{"RetryContinue":{"cwd":"/srv/test;rm -rf /"}}"#;
    assert!(
        serde_json::from_str::<RecoveryAction>(bad_retry_cwd).is_err(),
        "must reject metachar cwd in RecoveryAction::RetryContinue"
    );

    // ResurrectionStatus with invalid cwd or binary must be rejected
    let bad_continued = r#"{"Continued":{"cwd":"../escape"}}"#;
    assert!(
        serde_json::from_str::<ResurrectionStatus>(bad_continued).is_err(),
        "must reject traversal cwd in ResurrectionStatus::Continued"
    );
    let bad_fresh_recovered =
        r#"{"FreshShellRecovered":{"shell":"-evil","cwd":"/srv/test"}}"#;
    assert!(
        serde_json::from_str::<ResurrectionStatus>(bad_fresh_recovered).is_err(),
        "must reject leading-dash shell in ResurrectionStatus::FreshShellRecovered"
    );

    // PaneWorkloadKind with unsanitized program (path traversal / ANSI / control) must be rejected
    let bad_workload = r#"{"GenericAltScreenTui":{"program":"\u001b[31m../evil\n"}}"#;
    assert!(
        serde_json::from_str::<PaneWorkloadKind>(bad_workload).is_err(),
        "must reject unsanitized program in PaneWorkloadKind::GenericAltScreenTui"
    );

    // RecoveryBanner with non-FreshShell primary_action must be rejected
    let bad_banner_primary = r#"{
        "severity":"Error",
        "title":"ok",
        "summary":"ok",
        "reason":"MissingSessionId",
        "primary_action":"Dismiss",
        "secondary_actions":[]
    }"#;
    assert!(
        serde_json::from_str::<RecoveryBanner>(bad_banner_primary).is_err(),
        "must reject non-FreshShell primary_action in RecoveryBanner"
    );

    // RecoveryBanner deserialization must sanitize ANSI/control chars in title/summary/reason
    let hostile_banner = r#"{
        "severity":"Error",
        "title":"\u001b[31mEvil Title\u001b[0m",
        "summary":"\u001bP+q544e\u001b\\Summary\r\n",
        "reason":{"CommandExitFailure":{"exit_code":1,"detail":"\u001b[31mboom\u001b[0m"}},
        "primary_action":{"FreshShell":{"shell":"/bin/sh","cwd":"/srv/test"}},
        "secondary_actions":[]
    }"#;
    let parsed: RecoveryBanner =
        serde_json::from_str(hostile_banner).expect("valid banner should sanitize");
    assert!(!parsed.title().contains('\x1b'), "title must be sanitized");
    assert!(
        !parsed.summary().contains('\x1b'),
        "summary must be sanitized"
    );
    assert!(!parsed.summary().contains('\r'), "summary must strip CR");
    if let RecoveryFailureReason::CommandExitFailure { detail, .. } = parsed.reason() {
        assert!(!detail.contains('\x1b'), "reason detail must be sanitized");
    }

    // RecoveryBanner::for_failure must reject non-FreshShell primary action and invalid retry_cwd
    assert!(matches!(
        RecoveryBanner::for_failure(
            RecoveryFailureReason::MissingSessionId,
            RecoveryAction::Dismiss,
            None,
        ),
        Err(HermesRecoveryError::InvalidAction { .. })
    ));
    let valid_action =
        RecoveryAction::fresh_shell("/bin/sh", Path::new("/srv/test")).expect("valid");
    assert!(matches!(
        RecoveryBanner::for_failure(
            RecoveryFailureReason::MissingSessionId,
            valid_action,
            Some(Path::new("../escape")),
        ),
        Err(HermesRecoveryError::InvalidCwd { .. })
    ));
}

#[test]
fn f3_missing_breadcrumb_with_valid_live_cwd_falls_back_to_hermes_continue() {
    let _lock = STUB_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tempdir().expect("tempdir");
    let hermes_home = dir.path().join("hermes-home");
    let ts_dir = hermes_home.join("terminal-sessions");
    let workspace_dir = dir.path().join("workspace");
    let fallback_dir = dir.path().join("fallback");
    fs::create_dir_all(&ts_dir).expect("mkdir ts");
    fs::create_dir_all(&workspace_dir).expect("mkdir workspace");
    fs::create_dir_all(&fallback_dir).expect("mkdir fallback");

    let log_path = dir.path().join("zellij.log");
    let stub = dir.path().join("fake-zellij");
    write_executable_stub(
        &stub,
        &format!(
            "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"{}\"\n",
            log_path.display()
        ),
    );

    let lifecycle =
        HermesRecoveryLifecycle::new(&hermes_home, &stub, "/bin/sh", &fallback_dir)
            .expect("lifecycle");

    let obs = PaneObservation::new(
        "terminal_20",
        vec!["hermes".to_owned()],
        true,
        Some(workspace_dir.clone()),
    );
    let outcome = lifecycle.reconcile_pane(&obs, SystemTime::now());
    assert!(outcome.policy.enforces_viewport_suppression());
    match outcome.status {
        ResurrectionStatus::Continued { cwd } => {
            assert_eq!(cwd.as_path(), workspace_dir.as_path());
        }
        other => panic!("expected Continued, got {other:?}"),
    }
    let cmd = outcome
        .registered_command
        .expect("must register hermes -c command");
    assert_eq!(
        cmd.argv(),
        vec![
            "hermes".to_owned(),
            "-c".to_owned(),
            "--in".to_owned(),
            workspace_dir.display().to_string(),
        ]
    );
    let recorded: Vec<String> = fs::read_to_string(&log_path)
        .expect("read log")
        .lines()
        .map(ToOwned::to_owned)
        .collect();
    assert!(!recorded.iter().any(|arg| arg == "--clear"));
    assert!(recorded.iter().any(|arg| arg == "-c"));
}

#[test]
fn f4_sanitize_banner_text_strips_dcs_apc_pm_sos_c1_nf_and_bidi() {
    // DCS, APC, PM, SOS (7-bit)
    assert_eq!(sanitize_banner_text("A\x1bP+q544e\x1b\\B", 128), "AB");
    assert_eq!(sanitize_banner_text("A\x1b_Gpayload\x1b\\B", 128), "AB");
    assert_eq!(sanitize_banner_text("A\x1b^private\x1b\\B", 128), "AB");
    assert_eq!(sanitize_banner_text("A\x1bXsos-data\x1b\\B", 128), "AB");
    // C1 8-bit DCS/OSC/PM/APC with C1 ST (\u{9c}) and C1 CSI (\u{9b})
    assert_eq!(
        sanitize_banner_text(
            "A\u{90}dcs\u{9c}B\u{9d}osc\u{9c}C\u{9e}pm\x07D\u{9f}apc\u{9c}E",
            128
        ),
        "ABCDE"
    );
    assert_eq!(
        sanitize_banner_text("X\u{9b}31;1mred\u{9b}0mY", 128),
        "XredY"
    );
    // nF intermediate sequences (0x20..=0x2F* + 0x30..=0x7E)
    assert_eq!(
        sanitize_banner_text("hi\x1b(B\x1b#8\x1b%Gthere", 128),
        "hithere"
    );
    // Unicode Bidi format controls
    let bidi = "safe\u{202a}\u{202b}\u{202c}\u{202d}\u{202e}\u{2066}\u{2067}\u{2068}\u{2069}\u{200e}\u{200f}\u{061c}text";
    assert_eq!(sanitize_banner_text(bidi, 128), "safetext");
}

#[test]
fn f5_alt_screen_tracker_handles_compound_private_modes_across_chunk_splits() {
    let mut tracker = AltScreenTracker::default();

    // Compound enter: \x1b[?2004;1049h split byte-by-byte
    for byte in b"\x1b[?2004;1049h" {
        tracker.feed(std::slice::from_ref(byte));
    }
    assert!(
        tracker.is_active(),
        "expected compound 2004;1049h to activate"
    );

    // Compound exit: \x1b[?1049;2004l split across chunks
    assert!(tracker.feed(b"frame \x1b[?1049;20"));
    assert!(!tracker.feed(b"04l done"));
    assert!(
        !tracker.is_active(),
        "expected compound 1049;2004l to deactivate"
    );

    // Compound 1047;1048h
    assert!(tracker.feed(b"\x1b[?1047;1048h"));
    assert!(tracker.is_active());

    // Compound exit 2004;1047l
    assert!(!tracker.feed(b"\x1b[?2004;1047l"));
    assert!(!tracker.is_active());

    // Non-alt private mode must not activate
    assert!(!tracker.feed(b"\x1b[?2004;1000h"));
    assert!(!tracker.is_active());
}

#[test]
fn f6_recover_with_fresh_shell_falls_back_when_requested_cwd_missing_on_disk() {
    let _lock = STUB_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tempdir().expect("tempdir");
    let hermes_home = dir.path().join("hermes-home");
    let fallback_dir = dir.path().join("fallback");
    fs::create_dir_all(&fallback_dir).expect("mkdir fallback");
    let vanished_dir = dir.path().join("vanished-workspace");

    let log_path = dir.path().join("recovery.log");
    let stub = dir.path().join("fake-zellij");
    write_executable_stub(
        &stub,
        &format!(
            "#!/bin/sh\nprintf 'CALL:%s\\n' \"$*\" >> \"{}\"\n",
            log_path.display()
        ),
    );

    let lifecycle =
        HermesRecoveryLifecycle::new(&hermes_home, &stub, "/bin/sh", &fallback_dir)
            .expect("lifecycle");

    let action = RecoveryAction::fresh_shell("/bin/sh", &vanished_dir)
        .expect("syntactically valid action");
    let status = lifecycle
        .recover_with_fresh_shell("terminal_42", &action)
        .expect("fresh shell recovery should fall back to fallback_dir");

    match status {
        ResurrectionStatus::FreshShellRecovered { shell, cwd } => {
            assert_eq!(shell.as_str(), "/bin/sh");
            assert_eq!(cwd.as_path(), fallback_dir.as_path());
        }
        other => panic!("expected FreshShellRecovered, got {other:?}"),
    }

    let calls = fs::read_to_string(&log_path).expect("read log");
    assert!(calls.contains(&format!("--cwd={}", fallback_dir.display())));

    // R2-S2: when both requested cwd and fallback_cwd are missing on disk,
    // recover_with_fresh_shell must return Err(HermesRecoveryError::InvalidCwd).
    fs::remove_dir(&fallback_dir).expect("remove fallback dir");
    assert!(matches!(
        lifecycle.recover_with_fresh_shell("terminal_42", &action),
        Err(HermesRecoveryError::InvalidCwd { .. })
    ));
}

const ZELLIJ_BIN: &str = "/usr/bin/zellij";

/// Kills and deletes the test session when the test ends, also when it fails.
struct DisposableZellijSession {
    session_name: String,
}

impl Drop for DisposableZellijSession {
    fn drop(&mut self) {
        // The environment of this process is the private one (see `isolated`).
        for args in [
            vec!["kill-session", self.session_name.as_str()],
            vec!["delete-session", "--force", self.session_name.as_str()],
        ] {
            let _ = Command::new(ZELLIJ_BIN)
                .args(args)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
    }
}

/// Starts the real `zellij`. It runs in a child process whose home, cache,
/// configuration, data, state and socket directories are all private, so the
/// user's own Zellij cache and sessions are never touched.
#[test]
fn f7_real_zellij_v0_46_accepts_set_resurrect_command() {
    if !Path::new(ZELLIJ_BIN).exists() {
        // Written to the stream itself: the test harness captures what
        // `eprintln!` prints in a passing test, and a skip must be seen.
        let _ = std::io::stderr().lock().write_all(
            b"SKIPPED: zellij not installed \
              (f7_real_zellij_v0_46_accepts_set_resurrect_command did not run)\n",
        );
        return;
    }
    if let Some(private) = PrivateEnv::of_this_process() {
        f7_in_private_env(&private);
        return;
    }

    let private = PrivateEnv::create();
    let outcome = std::panic::catch_unwind(|| {
        private.rerun("f7_real_zellij_v0_46_accepts_set_resurrect_command")
    });
    // Whatever happened, no server of the private socket directory stays behind.
    for args in [
        ["kill-all-sessions", "--yes"].as_slice(),
        ["delete-all-sessions", "--yes", "--force"].as_slice(),
    ] {
        let _ = private
            .command(ZELLIJ_BIN)
            .args(args)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
    // The redirection is real: Zellij kept its cache below the private root.
    let private_cache = private.cache_home().join("zellij");
    assert!(
        private_cache.is_dir(),
        "zellij wrote its cache into the private cache home {}",
        private_cache.display()
    );
}

fn f7_in_private_env(private: &PrivateEnv) {
    let zellij_bin = Path::new(ZELLIJ_BIN);
    let _lock = STUB_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let socket_dir = private.socket_dir();
    let workspace_dir = private.root().join("w");
    fs::create_dir_all(private.zellij_config_dir()).expect("mkdir config_dir");
    fs::create_dir_all(&workspace_dir).expect("mkdir workspace_dir");

    let session_name = format!("oh{}", std::process::id());
    let _guard = DisposableZellijSession {
        session_name: session_name.clone(),
    };

    let start = Command::new(zellij_bin)
        .args(["attach", "-b", &session_name])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .expect("spawn zellij attach -b");
    assert!(
        start.status.success(),
        "zellij attach -b failed: {}",
        String::from_utf8_lossy(&start.stderr)
    );

    // Wait until session socket responds to list-sessions
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut ready = false;
    while Instant::now() < deadline {
        if let Ok(out) = Command::new(zellij_bin)
            .args(["list-sessions", "--no-formatting"])
            .stdin(Stdio::null())
            .output()
            && out.status.success()
            && String::from_utf8_lossy(&out.stdout).contains(&session_name)
        {
            ready = true;
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    assert!(ready, "disposable zellij session did not become ready");

    let registrar = ZellijResurrectionRegistrar::for_zellij_v0_46(zellij_bin)
        .expect("registrar")
        .with_socket_dir(&socket_dir)
        .expect("socket dir")
        .with_session_name(&session_name)
        .expect("session name")
        .with_pane_id("terminal_0")
        .expect("pane id")
        .with_timeout(Duration::from_secs(5));

    let cmd = ResumeCommand::hermes(ResumeMode::Continue, &workspace_dir)
        .expect("valid resume cmd");
    registrar
        .register(&cmd)
        .expect("real zellij 0.46.1 must accept set-resurrect-command");
    registrar
        .clear()
        .expect("real zellij 0.46.1 must accept set-resurrect-command --clear");
}

#[test]
fn f8_session_serialization_policy_merge_and_mixed_workloads_force_viewport_false() {
    let normal = SessionSerializationPolicy::for_normal_shell();
    let alt = SessionSerializationPolicy::for_alt_screen_agents();

    // Merging normal + alt in either order forces serialize_pane_viewport false
    assert!(normal.merge(alt).enforces_viewport_suppression());
    assert!(alt.merge(normal).enforces_viewport_suppression());
    assert!(!normal.merge(normal).enforces_viewport_suppression());

    // Merging intervals keeps the smaller (more frequent) interval
    let fast = normal
        .with_serialization_interval_secs(5)
        .expect("5s interval");
    let slow = alt
        .with_serialization_interval_secs(30)
        .expect("30s interval");
    let merged = fast.merge(slow);
    assert!(merged.enforces_viewport_suppression());
    assert!(merged.to_kdl().contains("serialization_interval 5"));

    // Mixed-pane session with NormalShell + HermesAgent forces viewport false
    let mixed_hermes = [
        PaneWorkloadKind::NormalShell,
        PaneWorkloadKind::HermesAgent,
        PaneWorkloadKind::NormalShell,
    ];
    let policy_hermes = SessionSerializationPolicy::for_session_workloads(&mixed_hermes);
    assert!(policy_hermes.enforces_viewport_suppression());
    assert!(
        policy_hermes
            .to_kdl()
            .contains("serialize_pane_viewport false")
    );

    // Mixed-pane session with NormalShell + GenericAltScreenTui forces viewport false
    let mixed_tui = [
        PaneWorkloadKind::NormalShell,
        PaneWorkloadKind::GenericAltScreenTui {
            program: SanitizedProgram::new("vim").expect("valid program"),
        },
    ];
    let policy_tui = SessionSerializationPolicy::for_session_workloads(&mixed_tui);
    assert!(policy_tui.enforces_viewport_suppression());

    // Shell-only or empty session preserves serialize_pane_viewport true
    let shells_only = [PaneWorkloadKind::NormalShell, PaneWorkloadKind::NormalShell];
    assert!(
        !SessionSerializationPolicy::for_session_workloads(&shells_only)
            .enforces_viewport_suppression()
    );
    let empty: [PaneWorkloadKind; 0] = [];
    assert!(
        !SessionSerializationPolicy::for_session_workloads(&empty)
            .enforces_viewport_suppression()
    );
}

#[test]
fn r2_f1_degraded_reason_matches_banner_sanitized_and_roundtrips_json_exactly() {
    let _lock = STUB_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tempdir().expect("tempdir");
    let hermes_home = dir.path().join("hermes-home");
    let ts_dir = hermes_home.join("terminal-sessions");
    let workspace_dir = dir.path().join("workspace");
    let fallback_dir = dir.path().join("fallback");
    fs::create_dir_all(&ts_dir).expect("mkdir ts");
    fs::create_dir_all(&workspace_dir).expect("mkdir workspace");
    fs::create_dir_all(&fallback_dir).expect("mkdir fallback");

    let now = SystemTime::now();
    let now_secs = now
        .duration_since(SystemTime::UNIX_EPOCH)
        .expect("epoch")
        .as_secs_f64();
    fs::write(
        ts_dir.join("zellij_pane_id-terminal_99"),
        format!(
            r#"{{"session_id":"ses_r2_f1","cwd":"{}","ts":{now_secs}}}"#,
            workspace_dir.display()
        ),
    )
    .expect("write breadcrumb");

    let long_tail = "x".repeat(270);
    let fail_stub = dir.path().join("fail-zellij");
    write_executable_stub(
        &fail_stub,
        &format!(
            "#!/bin/sh\nprintf '\\033]52;c;cHduZWQ=\\007\\033[31mpane missing\\033[0m\\r\\n%s' '{long_tail}' >&2\nexit 3\n"
        ),
    );

    let lifecycle =
        HermesRecoveryLifecycle::new(&hermes_home, &fail_stub, "/bin/sh", &fallback_dir)
            .expect("lifecycle");
    let obs = PaneObservation::new(
        "terminal_99",
        vec!["hermes".to_owned()],
        true,
        Some(workspace_dir),
    );
    let outcome = lifecycle.reconcile_pane(&obs, now);

    match &outcome.status {
        ResurrectionStatus::Degraded { reason, banner } => {
            assert_eq!(
                reason,
                banner.reason(),
                "Degraded.reason must equal banner.reason()"
            );
            match reason {
                RecoveryFailureReason::CommandExitFailure { exit_code, detail } => {
                    assert_eq!(*exit_code, Some(3));
                    assert!(!detail.contains('\x1b'), "detail must strip ESC");
                    assert!(!detail.contains('\x07'), "detail must strip BEL");
                    assert!(!detail.contains('\r'), "detail must strip CR");
                    assert!(!detail.contains('\n'), "detail must strip LF");
                    assert!(
                        !detail.contains("cHduZWQ="),
                        "detail must strip OSC 52 payload"
                    );
                    assert!(
                        detail.contains("pane missing"),
                        "detail must preserve diagnostic text"
                    );
                    assert!(
                        detail.chars().count() <= MAX_BANNER_DETAIL_LEN,
                        "detail len {} exceeded {}",
                        detail.chars().count(),
                        MAX_BANNER_DETAIL_LEN
                    );
                }
                other => panic!("expected CommandExitFailure, got {other:?}"),
            }
            assert!(
                banner.title().chars().count() <= MAX_BANNER_DETAIL_LEN,
                "banner title must be bounded"
            );
            assert!(
                banner.summary().chars().count() <= MAX_BANNER_DETAIL_LEN,
                "banner summary len {} exceeded {}",
                banner.summary().chars().count(),
                MAX_BANNER_DETAIL_LEN
            );
        }
        other => panic!("expected Degraded, got {other:?}"),
    }

    let json = serde_json::to_string(&outcome.status).expect("serialize status");
    let roundtrip: ResurrectionStatus =
        serde_json::from_str(&json).expect("deserialize status");
    assert_eq!(
        roundtrip, outcome.status,
        "ResurrectionStatus::Degraded must round-trip through serde_json with exact equality"
    );
}
