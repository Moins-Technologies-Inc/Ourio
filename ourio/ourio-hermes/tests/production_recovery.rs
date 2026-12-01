//! Kill/resurrect matrix integration tests for `OUR-M4-2`:
//! - Production Hermes Agent recovery via Zellij v0.46.1 `set-resurrect-command`
//! - Alt-screen detection/classification (Hermes vs generic TUI vs normal shell)
//! - Alt-screen `serialize_pane_viewport false` resurrection hygiene
//! - Structured `ResurrectionStatus` & `RecoveryBanner` sanitization
//! - One-click `RecoveryAction::FreshShell` recovery

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

use ourio_hermes::{
    AltScreenClassifier, AltScreenTracker, BannerSeverity, HermesRecoveryError,
    HermesRecoveryLifecycle, PaneObservation, PaneWorkloadKind, RecoveryAction,
    RecoveryBanner, RecoveryFailureReason, ResurrectionStatus, SanitizedProgram,
    SessionSerializationPolicy, ValidatedBinary, ValidatedCwd,
    ZellijResurrectionRegistrar, ZellijResurrectionSubcommand, sanitize_banner_text,
};
use tempfile::tempdir;

static STUB_TEST_LOCK: Mutex<()> = Mutex::new(());

fn write_executable_stub(path: &Path, contents: &str) {
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, contents).expect("write temp stub");
    fs::set_permissions(&tmp, fs::Permissions::from_mode(0o755))
        .expect("chmod temp stub");
    fs::rename(&tmp, path).expect("rename stub");
}

#[test]
fn zellij_v0_46_registrar_uses_set_resurrect_command_strictly_via_argv() {
    let _lock = STUB_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tempdir().expect("tempdir");
    let log_path = dir.path().join("argv.log");
    let stub = dir.path().join("fake-zellij-46");
    write_executable_stub(
        &stub,
        &format!(
            "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"{}\"\n",
            log_path.display()
        ),
    );

    let registrar = ZellijResurrectionRegistrar::for_zellij_v0_46(&stub)
        .expect("valid v0.46 registrar")
        .with_session_name("prod-sess")
        .expect("valid session")
        .with_pane_id("terminal_3")
        .expect("valid pane id");
    assert_eq!(
        registrar.subcommand(),
        ZellijResurrectionSubcommand::SetResurrectCommand
    );

    let argv = vec!["/bin/zsh".to_owned(), "-l".to_owned()];
    registrar
        .register_argv(Path::new("/srv/test/my repo"), &argv)
        .expect("register_argv succeeds");

    let recorded: Vec<String> = fs::read_to_string(&log_path)
        .expect("read log")
        .lines()
        .map(ToOwned::to_owned)
        .collect();
    assert_eq!(
        recorded,
        vec![
            "--session=prod-sess",
            "action",
            "set-resurrect-command",
            "--pane-id=terminal_3",
            "--cwd=/srv/test/my repo",
            "--",
            "/bin/zsh",
            "-l",
        ]
    );

    registrar.clear().expect("clear succeeds");
    let cleared: Vec<String> = fs::read_to_string(&log_path)
        .expect("read log")
        .lines()
        .map(ToOwned::to_owned)
        .collect();
    assert_eq!(
        cleared,
        vec![
            "--session=prod-sess",
            "action",
            "set-resurrect-command",
            "--pane-id=terminal_3",
            "--clear",
        ]
    );
}

#[test]
fn classifier_distinguishes_hermes_generic_alt_screen_tuis_and_normal_shells() {
    let classifier = AltScreenClassifier::default();

    let hermes_obs = PaneObservation::new(
        "terminal_1",
        vec![
            "/usr/local/bin/hermes".to_owned(),
            "--resume".to_owned(),
            "ses_1".to_owned(),
        ],
        true,
        Some("/srv/test/app".into()),
    );
    assert_eq!(
        classifier.classify(&hermes_obs),
        PaneWorkloadKind::HermesAgent
    );

    for tui in ["vim", "/usr/bin/nvim", "htop", "btop", "less"] {
        let obs = PaneObservation::new(
            "terminal_2",
            vec![tui.to_owned()],
            false,
            Some("/srv/test/app".into()),
        );
        match classifier.classify(&obs) {
            PaneWorkloadKind::GenericAltScreenTui { program } => {
                assert!(!program.is_empty());
            }
            other => panic!("expected GenericAltScreenTui for {tui}, got {other:?}"),
        }
    }

    // Unknown program with active alt-screen buffer is still classified as GenericAltScreenTui
    let unknown_alt = PaneObservation::new(
        "terminal_3",
        vec!["custom-dashboard".to_owned()],
        true,
        Some("/srv/test/app".into()),
    );
    assert_eq!(
        classifier.classify(&unknown_alt),
        PaneWorkloadKind::GenericAltScreenTui {
            program: SanitizedProgram::new("custom-dashboard").expect("valid program")
        }
    );

    // Normal shell with inactive alt-screen
    for shell in ["/bin/bash", "zsh", "fish"] {
        let obs = PaneObservation::new(
            "terminal_4",
            vec![shell.to_owned()],
            false,
            Some("/srv/test/app".into()),
        );
        assert_eq!(classifier.classify(&obs), PaneWorkloadKind::NormalShell);
    }
}

#[test]
fn alt_screen_tracker_tracks_decset_and_decrst_across_chunk_boundaries() {
    let mut tracker = AltScreenTracker::default();
    assert!(!tracker.is_active());

    // Split "\x1b[?1049h" across two PTY read chunks
    assert!(!tracker.feed(b"normal output \x1b[?10"));
    assert!(tracker.feed(b"49hTUI frame"));
    assert!(tracker.is_active());

    // Split "\x1b[?1049l" across two chunks
    assert!(tracker.feed(b"closing \x1b[?104"));
    assert!(!tracker.feed(b"9lback to shell"));
    assert!(!tracker.is_active());

    // Also recognizes legacy 47h / 47l
    assert!(tracker.feed(b"\x1b[?47h"));
    assert!(!tracker.feed(b"\x1b[?47l"));
}

#[test]
fn alt_screen_hygiene_enforces_serialize_pane_viewport_false() {
    let hermes_policy =
        SessionSerializationPolicy::for_pane_workload(&PaneWorkloadKind::HermesAgent);
    assert!(hermes_policy.enforces_viewport_suppression());
    assert!(
        hermes_policy
            .to_kdl()
            .contains("serialize_pane_viewport false")
    );
    assert!(
        hermes_policy
            .verify_for_workload(&PaneWorkloadKind::HermesAgent)
            .is_ok()
    );

    let tui_kind = PaneWorkloadKind::GenericAltScreenTui {
        program: SanitizedProgram::new("btop").expect("valid program"),
    };
    let tui_policy = SessionSerializationPolicy::for_pane_workload(&tui_kind);
    assert!(tui_policy.enforces_viewport_suppression());
    assert!(
        tui_policy
            .to_kdl()
            .contains("serialize_pane_viewport false")
    );
    assert!(tui_policy.verify_for_workload(&tui_kind).is_ok());

    let shell_policy =
        SessionSerializationPolicy::for_pane_workload(&PaneWorkloadKind::NormalShell);
    assert!(!shell_policy.enforces_viewport_suppression());
    assert!(
        shell_policy
            .to_kdl()
            .contains("serialize_pane_viewport true")
    );
    assert!(
        shell_policy
            .verify_for_workload(&PaneWorkloadKind::NormalShell)
            .is_ok()
    );

    // Applying a viewport-serializing policy to an alt-screen or Hermes pane is rejected
    assert!(matches!(
        shell_policy.verify_for_workload(&PaneWorkloadKind::HermesAgent),
        Err(HermesRecoveryError::ViewportHygieneViolation { .. })
    ));
    assert!(matches!(
        shell_policy.verify_for_workload(&tui_kind),
        Err(HermesRecoveryError::ViewportHygieneViolation { .. })
    ));
}

#[test]
fn lifecycle_matrix_hermes_valid_resume_registers_v0_46_command_and_suppresses_viewport()
{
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
        ts_dir.join("zellij_pane_id-terminal_11"),
        format!(
            r#"{{"session_id":"ses_prod_001","cwd":"{}","ts":{now_secs}}}"#,
            workspace_dir.display()
        ),
    )
    .expect("write breadcrumb");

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
            .expect("lifecycle")
            .with_session_name("work")
            .expect("session");

    let obs = PaneObservation::new(
        "terminal_11",
        vec!["hermes".to_owned()],
        true,
        Some(workspace_dir.clone()),
    );
    let outcome = lifecycle.reconcile_pane(&obs, now);

    assert_eq!(outcome.workload, PaneWorkloadKind::HermesAgent);
    assert!(outcome.policy.enforces_viewport_suppression());
    assert!(
        outcome
            .policy
            .to_kdl()
            .contains("serialize_pane_viewport false")
    );
    match outcome.status {
        ResurrectionStatus::Resumed { session_id, cwd } => {
            assert_eq!(session_id.as_str(), "ses_prod_001");
            assert_eq!(cwd.as_path(), workspace_dir.as_path());
        }
        other => panic!("expected Resumed, got {other:?}"),
    }

    let recorded: Vec<String> = fs::read_to_string(&log_path)
        .expect("read log")
        .lines()
        .map(ToOwned::to_owned)
        .collect();
    assert_eq!(
        recorded,
        vec![
            "--session=work",
            "action",
            "set-resurrect-command",
            "--pane-id=terminal_11",
            &format!("--cwd={}", workspace_dir.display()),
            "--",
            "hermes",
            "--resume",
            "ses_prod_001",
            "--in",
            &workspace_dir.display().to_string(),
        ]
    );
}

#[test]
fn lifecycle_matrix_expired_missing_and_invalid_cwd_surface_degraded_banner_with_fresh_shell()
 {
    let _lock = STUB_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tempdir().expect("tempdir");
    let hermes_home = dir.path().join("hermes-home");
    let ts_dir = hermes_home.join("terminal-sessions");
    let workspace_dir = dir.path().join("workspace");
    let fallback_dir = dir.path().join("fallback");
    fs::create_dir_all(&ts_dir).expect("mkdir ts");
    fs::create_dir_all(&workspace_dir).expect("mkdir workspace");
    fs::create_dir_all(&fallback_dir).expect("mkdir fallback");

    let log_path = dir.path().join("zellij-clear.log");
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

    // 1. Missing session ID AND no live CWD degrades with MissingSessionId
    let missing_obs =
        PaneObservation::new("terminal_20", vec!["hermes".to_owned()], true, None);
    let missing_outcome = lifecycle.reconcile_pane(&missing_obs, SystemTime::now());
    assert!(missing_outcome.policy.enforces_viewport_suppression());
    match &missing_outcome.status {
        ResurrectionStatus::Degraded { reason, banner } => {
            assert_eq!(*reason, RecoveryFailureReason::MissingSessionId);
            assert_eq!(
                banner.primary_action(),
                &RecoveryAction::fresh_shell("/bin/sh", &fallback_dir)
                    .expect("valid action")
            );
            assert!(banner.secondary_actions().is_empty());
        }
        other => panic!("expected Degraded(MissingSessionId), got {other:?}"),
    }

    // 2. Expired session ID (stale JSON ts)
    let now = SystemTime::now();
    let stale_ts = now
        .duration_since(SystemTime::UNIX_EPOCH)
        .expect("epoch")
        .as_secs_f64()
        - (40.0 * 24.0 * 60.0 * 60.0);
    fs::write(
        ts_dir.join("zellij_pane_id-terminal_21"),
        format!(
            r#"{{"session_id":"ses_expired","cwd":"{}","ts":{stale_ts}}}"#,
            workspace_dir.display()
        ),
    )
    .expect("write expired");
    let expired_obs = PaneObservation::new(
        "terminal_21",
        vec!["hermes".to_owned()],
        true,
        Some(workspace_dir.clone()),
    );
    let expired_outcome = lifecycle.reconcile_pane(&expired_obs, now);
    match &expired_outcome.status {
        ResurrectionStatus::Degraded { reason, banner } => {
            assert!(matches!(
                reason,
                RecoveryFailureReason::ExpiredSessionId { .. }
            ));
            assert!(matches!(
                banner.primary_action(),
                RecoveryAction::FreshShell { .. }
            ));
            assert!(banner.secondary_actions().contains(
                &RecoveryAction::retry_continue(&workspace_dir).expect("retry")
            ));
        }
        other => panic!("expected Degraded(ExpiredSessionId), got {other:?}"),
    }

    // 3. Non-existent CWD falls back to validated fallback_dir in FreshShell action
    let vanished_cwd = dir.path().join("deleted-project");
    fs::write(
        ts_dir.join("zellij_pane_id-terminal_22"),
        format!(
            r#"{{"session_id":"ses_vanished","cwd":"{}"}}"#,
            vanished_cwd.display()
        ),
    )
    .expect("write vanished");
    let vanished_obs = PaneObservation::new(
        "terminal_22",
        vec!["hermes".to_owned()],
        true,
        Some(vanished_cwd),
    );
    let vanished_outcome = lifecycle.reconcile_pane(&vanished_obs, now);
    match &vanished_outcome.status {
        ResurrectionStatus::Degraded { reason, banner } => {
            assert!(matches!(reason, RecoveryFailureReason::InvalidCwd { .. }));
            assert_eq!(
                banner.primary_action(),
                &RecoveryAction::fresh_shell("/bin/sh", &fallback_dir)
                    .expect("valid action")
            );
            assert!(banner.secondary_actions().is_empty());
        }
        other => panic!("expected Degraded(InvalidCwd), got {other:?}"),
    }

    // 4. Symlink breadcrumb rejected into UnsafeBreadcrumbPath degraded banner
    let outside = dir.path().join("outside-bc");
    fs::write(&outside, r#"{"session_id":"ses_sym","cwd":"/srv/test"}"#)
        .expect("write outside");
    symlink(&outside, ts_dir.join("zellij_pane_id-terminal_23")).expect("symlink");
    let sym_obs = PaneObservation::new(
        "terminal_23",
        vec!["hermes".to_owned()],
        true,
        Some(workspace_dir.clone()),
    );
    let sym_outcome = lifecycle.reconcile_pane(&sym_obs, now);
    assert!(matches!(
        sym_outcome.status,
        ResurrectionStatus::Degraded {
            reason: RecoveryFailureReason::UnsafeBreadcrumbPath { .. },
            ..
        }
    ));
}

#[test]
fn lifecycle_matrix_generic_alt_screen_tui_suppresses_viewport_without_hermes_resume() {
    let _lock = STUB_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tempdir().expect("tempdir");
    let hermes_home = dir.path().join("hermes-home");
    let fallback_dir = dir.path().join("fallback");
    fs::create_dir_all(&fallback_dir).expect("mkdir fallback");
    let stub = dir.path().join("fake-zellij");
    write_executable_stub(&stub, "#!/bin/sh\nexit 0\n");

    let lifecycle =
        HermesRecoveryLifecycle::new(&hermes_home, &stub, "/bin/sh", &fallback_dir)
            .expect("lifecycle");

    let vim_obs = PaneObservation::new(
        "terminal_30",
        vec!["/usr/bin/vim".to_owned(), "README.md".to_owned()],
        true,
        Some(fallback_dir.clone()),
    );
    let outcome = lifecycle.reconcile_pane(&vim_obs, SystemTime::now());
    assert!(outcome.policy.enforces_viewport_suppression());
    assert!(
        outcome
            .policy
            .to_kdl()
            .contains("serialize_pane_viewport false")
    );
    assert!(outcome.registered_command.is_none());
    assert_eq!(
        outcome.status,
        ResurrectionStatus::ViewportSuppressed {
            program: SanitizedProgram::new("vim").expect("valid program"),
            cwd: Some(ValidatedCwd::new(&fallback_dir).expect("valid cwd")),
        }
    );
}

#[test]
fn banner_sanitizes_ansi_escapes_control_chars_and_renders_fresh_shell_action() {
    let hostile = "\x1b[31mERROR\x1b[0m \x1b]0;pwned-title\x07session\r\n\0failed\x08!";
    let clean = sanitize_banner_text(hostile, 128);
    assert!(!clean.contains('\x1b'));
    assert!(!clean.contains('\x07'));
    assert!(!clean.contains('\r'));
    assert!(!clean.contains('\0'));
    assert!(!clean.contains('\x08'));
    assert!(clean.contains("ERROR"));
    assert!(clean.contains("session"));
    assert!(clean.contains("failed!"));

    let action = RecoveryAction::fresh_shell("/bin/sh", Path::new("/srv/test/fallback"))
        .expect("valid fresh shell");
    let banner = RecoveryBanner::for_failure(
        RecoveryFailureReason::CommandExitFailure {
            exit_code: Some(1),
            detail: hostile.into(),
        },
        action,
        None,
    )
    .expect("valid banner");
    assert_eq!(banner.severity(), BannerSeverity::Error);
    let rendered = banner.render_plain_text();
    assert!(!rendered.contains('\x1b'));
    assert!(!rendered.contains('\r'));
    assert!(rendered.contains("Fresh Shell"));
}

#[test]
fn evaluate_exit_and_one_click_fresh_shell_recovery_clears_and_registers_clean_shell() {
    let _lock = STUB_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tempdir().expect("tempdir");
    let hermes_home = dir.path().join("hermes-home");
    let fallback_dir = dir.path().join("fallback");
    fs::create_dir_all(&fallback_dir).expect("mkdir fallback");

    let log_path = dir.path().join("recovery-calls.log");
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
            .expect("lifecycle")
            .with_registrar_timeout(Duration::from_secs(2));

    // Simulate a resurrected Hermes process exiting with expired session error
    let degraded = lifecycle.evaluate_resurrection_exit(
        "terminal_40",
        Some(1),
        "\x1b[31msession not found or expired: ses_old_99\x1b[0m",
        Some(&fallback_dir),
    );
    let fresh_action = match degraded {
        ResurrectionStatus::Degraded { reason, banner } => {
            assert!(matches!(
                reason,
                RecoveryFailureReason::CommandExitFailure {
                    exit_code: Some(1),
                    ..
                }
            ));
            assert!(!banner.render_plain_text().contains('\x1b'));
            banner.primary_action().clone()
        }
        other => panic!("expected Degraded, got {other:?}"),
    };

    // Execute one-click FreshShell recovery
    let recovered = lifecycle
        .recover_with_fresh_shell("terminal_40", &fresh_action)
        .expect("fresh shell recovery succeeds");
    assert_eq!(
        recovered,
        ResurrectionStatus::FreshShellRecovered {
            shell: ValidatedBinary::new("/bin/sh").expect("valid shell"),
            cwd: ValidatedCwd::new(&fallback_dir).expect("valid cwd"),
        }
    );

    let calls = fs::read_to_string(&log_path).expect("read calls log");
    assert!(calls.contains("set-resurrect-command --pane-id=terminal_40 --clear"));
    assert!(calls.contains(&format!(
        "set-resurrect-command --pane-id=terminal_40 --cwd={} -- /bin/sh",
        fallback_dir.display()
    )));
}

#[test]
fn lifecycle_matrix_registrar_failure_and_timeout_surface_actionable_banners() {
    let _lock = STUB_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tempdir().expect("tempdir");
    let hermes_home = dir.path().join("hermes-home");
    let ts_dir = hermes_home.join("terminal-sessions");
    let workspace_dir = dir.path().join("workspace");
    fs::create_dir_all(&ts_dir).expect("mkdir ts");
    fs::create_dir_all(&workspace_dir).expect("mkdir workspace");
    fs::write(
        ts_dir.join("zellij_pane_id-terminal_50"),
        format!(
            r#"{{"session_id":"ses_reg_fail","cwd":"{}"}}"#,
            workspace_dir.display()
        ),
    )
    .expect("write breadcrumb");

    let fail_stub = dir.path().join("fail-zellij");
    write_executable_stub(
        &fail_stub,
        "#!/bin/sh\necho '\x1b[31mpane missing\x1b[0m' >&2\nexit 3\n",
    );
    let fail_lifecycle =
        HermesRecoveryLifecycle::new(&hermes_home, &fail_stub, "/bin/sh", &workspace_dir)
            .expect("fail lifecycle");
    let obs = PaneObservation::new(
        "terminal_50",
        vec!["hermes".to_owned()],
        true,
        Some(workspace_dir.clone()),
    );
    let fail_outcome = fail_lifecycle.reconcile_pane(&obs, SystemTime::now());
    match fail_outcome.status {
        ResurrectionStatus::Degraded { reason, banner } => {
            assert!(matches!(
                reason,
                RecoveryFailureReason::CommandExitFailure {
                    exit_code: Some(3),
                    ..
                }
            ));
            assert!(!banner.render_plain_text().contains('\x1b'));
            assert!(matches!(
                banner.primary_action(),
                RecoveryAction::FreshShell { .. }
            ));
        }
        other => panic!("expected Degraded(CommandExitFailure), got {other:?}"),
    }

    let hang_stub = dir.path().join("hang-zellij");
    write_executable_stub(&hang_stub, "#!/bin/sh\nexec sleep 10\n");
    let hang_lifecycle =
        HermesRecoveryLifecycle::new(&hermes_home, &hang_stub, "/bin/sh", &workspace_dir)
            .expect("hang lifecycle")
            .with_registrar_timeout(Duration::from_millis(80));
    let timeout_outcome = hang_lifecycle.reconcile_pane(&obs, SystemTime::now());
    assert!(matches!(
        timeout_outcome.status,
        ResurrectionStatus::Degraded {
            reason: RecoveryFailureReason::TimedOut { .. },
            ..
        }
    ));
}

#[test]
fn register_argv_and_fresh_shell_recovery_reject_invalid_inputs() {
    let reg =
        ZellijResurrectionRegistrar::for_zellij_v0_46("zellij").expect("valid registrar");
    assert!(matches!(
        reg.register_argv(Path::new("/srv/test"), &[]),
        Err(HermesRecoveryError::InvalidArgv { .. })
    ));
    assert!(matches!(
        reg.register_argv(Path::new("/srv/test"), &["-evil".to_owned()]),
        Err(HermesRecoveryError::InvalidBinary { .. })
    ));
    assert!(matches!(
        reg.register_argv(
            Path::new("/srv/test"),
            &["/bin/sh".to_owned(), "bad\0arg".to_owned()],
        ),
        Err(HermesRecoveryError::InvalidArgv { .. })
    ));
    assert!(matches!(
        reg.register_argv(Path::new("relative/dir"), &["/bin/sh".to_owned()]),
        Err(HermesRecoveryError::InvalidCwd { .. })
    ));

    let dir = tempdir().expect("tempdir");
    let lifecycle = HermesRecoveryLifecycle::new(
        dir.path().join("hermes-home"),
        "zellij",
        "/bin/sh",
        dir.path(),
    )
    .expect("lifecycle");
    assert!(matches!(
        lifecycle.recover_with_fresh_shell("terminal_1", &RecoveryAction::Dismiss),
        Err(HermesRecoveryError::InvalidAction { .. })
    ));
    assert!(matches!(
        lifecycle.recover_with_fresh_shell(
            "terminal_1",
            &RecoveryAction::retry_continue(dir.path()).expect("valid retry"),
        ),
        Err(HermesRecoveryError::InvalidAction { .. })
    ));
}

#[test]
fn normal_shell_reconcile_and_status_serde_roundtrip_validate_session_id() {
    let dir = tempdir().expect("tempdir");
    let lifecycle = HermesRecoveryLifecycle::new(
        dir.path().join("hermes-home"),
        "zellij",
        "/bin/sh",
        dir.path(),
    )
    .expect("lifecycle");

    let shell_obs = PaneObservation::new(
        "terminal_60",
        vec!["/bin/zsh".to_owned()],
        false,
        Some(dir.path().to_path_buf()),
    );
    let outcome = lifecycle.reconcile_pane(&shell_obs, SystemTime::now());
    assert_eq!(outcome.workload, PaneWorkloadKind::NormalShell);
    assert!(!outcome.policy.enforces_viewport_suppression());
    assert_eq!(
        outcome.status,
        ResurrectionStatus::NormalShellRestored {
            cwd: Some(ValidatedCwd::new(dir.path()).expect("valid cwd")),
        }
    );

    let json = serde_json::to_string(&outcome.status).expect("serialize status");
    let roundtrip: ResurrectionStatus =
        serde_json::from_str(&json).expect("deserialize status");
    assert_eq!(roundtrip, outcome.status);

    // Untrusted JSON with shell-injection session_id must fail SessionId deserialization
    let malicious_json = r#"{"Resumed":{"session_id":"ses;rm -rf /","cwd":"/srv/test"}}"#;
    assert!(serde_json::from_str::<ResurrectionStatus>(malicious_json).is_err());
}
