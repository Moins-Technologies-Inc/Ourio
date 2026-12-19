//! Integration tests for `ourio-hermes`.

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

/// Serializes tests that write and immediately `exec` temporary shell scripts
/// so concurrent `fork()`/`execve()` in other test threads cannot trigger
/// Linux `ETXTBSY` ("Text file busy").
static STUB_TEST_LOCK: Mutex<()> = Mutex::new(());

/// Atomically creates an executable stub script via write-chmod-rename so
/// concurrent test threads cannot observe a partially written file or ETXTBSY.
fn write_executable_stub(path: &Path, contents: &str) {
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, contents).expect("write temp stub");
    fs::set_permissions(&tmp, fs::Permissions::from_mode(0o755))
        .expect("chmod temp stub");
    fs::rename(&tmp, path).expect("rename stub");
}

use ourio_hermes::{
    BreadcrumbResolver, HermesRecoveryError, ResumeCommand, ResumeMode, SessionId,
    SessionSerializationPolicy, ZellijResurrectionRegistrar,
};
use tempfile::tempdir;

#[test]
fn continue_command_builds_expected_argv_and_shell_string() {
    let cmd = ResumeCommand::hermes(ResumeMode::Continue, Path::new("/srv/test/project"))
        .expect("valid continue command");
    assert_eq!(
        cmd.argv(),
        vec![
            "hermes".to_owned(),
            "-c".to_owned(),
            "--in".to_owned(),
            "/srv/test/project".to_owned(),
        ]
    );
    assert_eq!(
        cmd.to_shell_command(),
        "'hermes' '-c' '--in' '/srv/test/project'"
    );
}

#[test]
fn resume_session_command_builds_expected_argv_and_quotes_spaces() {
    let sid = SessionId::new("ses_2026_alpha-01.test").expect("valid session id");
    let cmd = ResumeCommand::hermes(
        ResumeMode::ResumeSession(sid),
        Path::new("/srv/test/my project"),
    )
    .expect("valid resume command");
    assert_eq!(
        cmd.argv(),
        vec![
            "hermes".to_owned(),
            "--resume".to_owned(),
            "ses_2026_alpha-01.test".to_owned(),
            "--in".to_owned(),
            "/srv/test/my project".to_owned(),
        ]
    );
    assert_eq!(
        cmd.to_shell_command(),
        "'hermes' '--resume' 'ses_2026_alpha-01.test' '--in' '/srv/test/my project'"
    );
}

#[test]
fn rejects_invalid_session_ids() {
    let bad_ids = [
        "",
        "-flag",
        ".hidden",
        "ses;rm -rf /",
        "ses$(whoami)",
        "ses`id`",
        "ses\0null",
        "ses\nnewline",
        "ses with space",
        "../escape",
    ];
    for raw in bad_ids {
        let err =
            SessionId::new(raw).expect_err(&format!("expected rejection for {raw:?}"));
        assert!(
            matches!(err, HermesRecoveryError::InvalidSessionId { .. }),
            "unexpected error for {raw:?}: {err:?}"
        );
    }
    let too_long = "a".repeat(129);
    assert!(matches!(
        SessionId::new(&too_long),
        Err(HermesRecoveryError::InvalidSessionId { .. })
    ));
}

#[test]
fn rejects_relative_traversal_control_and_metachar_cwds() {
    let bad_cwds = [
        "relative/path",
        "/srv/test/../etc",
        "/srv/test/dir\0null",
        "/srv/test/dir\nnewline",
        "/srv/test/dir\rcr",
        "/srv/test/dir;id",
        "/srv/test/dir|cat",
        "/srv/test/dir&bg",
        "/srv/test/$(whoami)",
        "/srv/test/`id`",
        "/srv/test/dir>out",
        "/srv/test/dir<in",
    ];
    for raw in bad_cwds {
        let err = ResumeCommand::hermes(ResumeMode::Continue, Path::new(raw))
            .expect_err(&format!("expected rejection for {raw:?}"));
        assert!(
            matches!(err, HermesRecoveryError::InvalidCwd { .. }),
            "unexpected error for {raw:?}: {err:?}"
        );
    }
}

#[test]
fn registrar_invokes_zellij_set_resurrect_command_via_argv() {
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

    let sid = SessionId::new("ses_abc_123").expect("valid id");
    let cmd = ResumeCommand::hermes(
        ResumeMode::ResumeSession(sid),
        Path::new("/srv/test/repo"),
    )
    .expect("valid cmd");

    let registrar = ZellijResurrectionRegistrar::new(&stub)
        .with_session_name("dev-session")
        .expect("valid session name")
        .with_pane_id("terminal_7")
        .expect("valid pane id");

    registrar.register(&cmd).expect("register succeeds");

    let recorded: Vec<String> = fs::read_to_string(&log_path)
        .expect("read log")
        .lines()
        .map(ToOwned::to_owned)
        .collect();
    assert_eq!(
        recorded,
        vec![
            "--session=dev-session",
            "action",
            "set-resurrect-command",
            "--pane-id=terminal_7",
            "--cwd=/srv/test/repo",
            "--",
            "hermes",
            "--resume",
            "ses_abc_123",
            "--in",
            "/srv/test/repo",
        ]
    );

    registrar.clear().expect("clear succeeds");
    let clear_recorded: Vec<String> = fs::read_to_string(&log_path)
        .expect("read log")
        .lines()
        .map(ToOwned::to_owned)
        .collect();
    assert_eq!(
        clear_recorded,
        vec![
            "--session=dev-session",
            "action",
            "set-resurrect-command",
            "--pane-id=terminal_7",
            "--clear",
        ]
    );
}

#[test]
fn registrar_surfaces_nonzero_exit_and_timeout() {
    let _lock = STUB_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tempdir().expect("tempdir");

    let failing_stub = dir.path().join("fail-zellij");
    write_executable_stub(
        &failing_stub,
        "#!/bin/sh\necho 'no such pane' >&2\nexit 2\n",
    );

    let cmd = ResumeCommand::hermes(ResumeMode::Continue, Path::new("/srv/test/repo"))
        .expect("cmd");
    let err = ZellijResurrectionRegistrar::new(&failing_stub)
        .register(&cmd)
        .expect_err("must fail");
    match err {
        HermesRecoveryError::RegistrarFailed { exit_code, stderr } => {
            assert_eq!(exit_code, Some(2));
            assert!(stderr.contains("no such pane"));
        }
        other => panic!("expected RegistrarFailed, got {other:?}"),
    }

    let hanging_stub = dir.path().join("hang-zellij");
    write_executable_stub(&hanging_stub, "#!/bin/sh\nexec sleep 10\n");

    let err = ZellijResurrectionRegistrar::new(&hanging_stub)
        .with_timeout(Duration::from_millis(100))
        .register(&cmd)
        .expect_err("must time out");
    assert!(matches!(err, HermesRecoveryError::RegistrarTimedOut { .. }));
}

#[test]
fn breadcrumb_resolver_reads_valid_json_and_handles_missing() {
    let dir = tempdir().expect("tempdir");
    let ts_dir = dir.path().join("terminal-sessions");
    fs::create_dir_all(&ts_dir).expect("mkdir");

    let resolver = BreadcrumbResolver::new(dir.path());
    assert!(
        resolver
            .resolve_for_pane("terminal_9", SystemTime::now())
            .expect("missing is Ok(None)")
            .is_none()
    );

    let bc_path = ts_dir.join("zellij_pane_id-terminal_9");
    fs::write(
        &bc_path,
        r#"{"session_id":"ses_bc_42","cwd":"/srv/test/app"}"#,
    )
    .expect("write breadcrumb");

    let bc = resolver
        .resolve_for_pane("terminal_9", SystemTime::now())
        .expect("resolve")
        .expect("some breadcrumb");
    assert_eq!(bc.session_id.as_str(), "ses_bc_42");
    assert_eq!(bc.cwd.as_deref(), Some(Path::new("/srv/test/app")));

    // Numeric pane ID without prefix (real Hermes filename without .json)
    let bc_zero = ts_dir.join("zellij_pane_id-0");
    let now = SystemTime::now();
    let now_secs = now
        .duration_since(SystemTime::UNIX_EPOCH)
        .expect("after epoch")
        .as_secs_f64();
    fs::write(
        &bc_zero,
        format!(r#"{{"session_id":"ses_zero","cwd":"/srv/test/zero","ts":{now_secs}}}"#),
    )
    .expect("write breadcrumb 0");
    let bc0 = resolver
        .resolve_for_pane("0", now)
        .expect("resolve 0")
        .expect("some breadcrumb 0");
    assert_eq!(bc0.session_id.as_str(), "ses_zero");
    assert_eq!(bc0.cwd.as_deref(), Some(Path::new("/srv/test/zero")));
}

#[test]
fn breadcrumb_resolver_refuses_symlinks_oversized_and_stale() {
    let dir = tempdir().expect("tempdir");
    let ts_dir = dir.path().join("terminal-sessions");
    fs::create_dir_all(&ts_dir).expect("mkdir");

    // Direct symlink target refused via O_NOFOLLOW
    let target = dir.path().join("outside");
    fs::write(&target, r#"{"session_id":"ses_ok","cwd":"/srv/test"}"#)
        .expect("write target");
    symlink(&target, ts_dir.join("zellij_pane_id-1")).expect("symlink file");

    let resolver = BreadcrumbResolver::new(dir.path());
    let err = resolver
        .resolve_for_pane("1", SystemTime::now())
        .expect_err("symlink file must be rejected");
    assert!(
        matches!(err, HermesRecoveryError::SymlinkRejected { .. }),
        "got {err:?}"
    );

    // Oversized file (> 16 KiB) refused
    let big_path = ts_dir.join("zellij_pane_id-2");
    let big_payload = format!(
        r#"{{"session_id":"ses_big","pad":"{}"}}"#,
        "x".repeat(20_000)
    );
    fs::write(&big_path, big_payload).expect("write big");
    let err = resolver
        .resolve_for_pane("2", SystemTime::now())
        .expect_err("oversized must be rejected");
    assert!(
        matches!(err, HermesRecoveryError::BreadcrumbTooLarge { .. }),
        "got {err:?}"
    );

    // Stale breadcrumb (> 30 days) refused using injected `now`
    let stale_path = ts_dir.join("zellij_pane_id-3");
    fs::write(&stale_path, r#"{"session_id":"ses_old","cwd":"/srv/test"}"#)
        .expect("write stale");
    let future_now = SystemTime::now() + Duration::from_secs(31 * 24 * 60 * 60);
    let err = resolver
        .resolve_for_pane("3", future_now)
        .expect_err("stale must be rejected");
    assert!(
        matches!(err, HermesRecoveryError::BreadcrumbStale { .. }),
        "got {err:?}"
    );

    // Ancestor symlink refused
    let real_parent = dir.path().join("real-ts");
    fs::create_dir_all(&real_parent).expect("mkdir real");
    fs::write(
        real_parent.join("zellij_pane_id-4"),
        r#"{"session_id":"ses_anc","cwd":"/srv/test"}"#,
    )
    .expect("write anc");
    let fake_home = dir.path().join("fake-home");
    fs::create_dir_all(&fake_home).expect("mkdir fake-home");
    symlink(&real_parent, fake_home.join("terminal-sessions")).expect("symlink ancestor");

    let anc_resolver = BreadcrumbResolver::new(&fake_home);
    let err = anc_resolver
        .resolve_for_pane("4", SystemTime::now())
        .expect_err("ancestor symlink must be rejected");
    assert!(
        matches!(err, HermesRecoveryError::SymlinkRejected { .. }),
        "got {err:?}"
    );
}

#[test]
fn serialization_policy_generates_clean_kdl_and_cli_flags() {
    let policy = SessionSerializationPolicy::for_alt_screen_agents();
    let kdl = policy.to_kdl();
    assert!(kdl.contains("session_serialization true"));
    assert!(kdl.contains("serialize_pane_viewport false"));

    let flags = policy.cli_flags();
    assert_eq!(
        flags,
        vec![
            "--session-serialization".to_owned(),
            "true".to_owned(),
            "--serialize-pane-viewport".to_owned(),
            "false".to_owned(),
        ]
    );

    let with_interval = policy
        .with_serialization_interval_secs(10)
        .expect("valid interval");
    assert!(with_interval.to_kdl().contains("serialization_interval 10"));
    assert_eq!(
        with_interval.cli_flags(),
        vec![
            "--session-serialization".to_owned(),
            "true".to_owned(),
            "--serialize-pane-viewport".to_owned(),
            "false".to_owned(),
            "--serialization-interval".to_owned(),
            "10".to_owned(),
        ]
    );
    assert!(policy.with_serialization_interval_secs(0).is_err());
}

#[test]
fn rejects_invalid_binary_pane_id_session_name_and_malformed_breadcrumbs() {
    for bad_bin in [
        "",
        "-hermes",
        "hermes;id",
        "hermes\0",
        "my hermes",
        "/srv/../bin/hermes",
    ] {
        assert!(matches!(
            ResumeCommand::new(bad_bin, ResumeMode::Continue, Path::new("/srv/test")),
            Err(HermesRecoveryError::InvalidBinary { .. })
        ));
    }

    let reg = ZellijResurrectionRegistrar::new("zellij");
    for bad_pane in ["", "plugin_1", "terminal_", "terminal_abc", "../1", "1;id"] {
        assert!(matches!(
            reg.clone().with_pane_id(bad_pane),
            Err(HermesRecoveryError::InvalidPaneId { .. })
        ));
    }
    for bad_sess in ["", ".", "..", "-bad", "a/b", "a\nb"] {
        assert!(matches!(
            reg.clone().with_session_name(bad_sess),
            Err(HermesRecoveryError::InvalidSessionName { .. })
        ));
    }

    let dir = tempdir().expect("tempdir");
    let ts_dir = dir.path().join("terminal-sessions");
    fs::create_dir_all(&ts_dir).expect("mkdir");
    fs::write(ts_dir.join("zellij_pane_id-10"), "not valid json{")
        .expect("write malformed");
    fs::write(
        ts_dir.join("zellij_pane_id-11"),
        r#"{"session_id":"ses_ok","cwd":"../escape"}"#,
    )
    .expect("write bad cwd");
    fs::create_dir_all(ts_dir.join("zellij_pane_id-12")).expect("mkdir non-regular");

    let resolver = BreadcrumbResolver::new(dir.path());
    assert!(matches!(
        resolver.resolve_for_pane("10", SystemTime::now()),
        Err(HermesRecoveryError::BreadcrumbMalformed { .. })
    ));
    assert!(matches!(
        resolver.resolve_for_pane("11", SystemTime::now()),
        Err(HermesRecoveryError::InvalidCwd { .. })
    ));
    assert!(matches!(
        resolver.resolve_for_pane("12", SystemTime::now()),
        Err(HermesRecoveryError::BreadcrumbNotRegularFile { .. })
    ));
}

#[test]
fn registrar_handles_duration_max_and_duration_zero_without_panic() {
    let _lock = STUB_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tempdir().expect("tempdir");
    let ok_stub = dir.path().join("ok-zellij");
    write_executable_stub(&ok_stub, "#!/bin/sh\nexit 0\n");

    let cmd = ResumeCommand::hermes(ResumeMode::Continue, Path::new("/srv/test/repo"))
        .expect("cmd");

    // F1: Duration::MAX must not panic on Instant arithmetic
    ZellijResurrectionRegistrar::new(&ok_stub)
        .with_timeout(Duration::MAX)
        .register(&cmd)
        .expect("Duration::MAX should succeed without panic");

    // F1: Duration::ZERO must time out cleanly without panic
    let hang_stub = dir.path().join("hang-zero-zellij");
    write_executable_stub(&hang_stub, "#!/bin/sh\nexec sleep 10\n");

    let err = ZellijResurrectionRegistrar::new(&hang_stub)
        .with_timeout(Duration::ZERO)
        .register(&cmd)
        .expect_err("Duration::ZERO must time out");
    assert!(
        matches!(
            err,
            HermesRecoveryError::RegistrarTimedOut { timeout_ms: 0 }
        ),
        "expected RegistrarTimedOut {{ timeout_ms: 0 }}, got {err:?}"
    );
}

#[test]
fn registrar_drains_large_stderr_without_deadlock() {
    let _lock = STUB_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tempdir().expect("tempdir");
    let cmd = ResumeCommand::hermes(ResumeMode::Continue, Path::new("/srv/test/repo"))
        .expect("cmd");

    // F4: 128 KiB to stderr + exit 2 must not deadlock and must cap captured stderr <= 4096
    let loud_fail = dir.path().join("loud-fail-zellij");
    write_executable_stub(
        &loud_fail,
        "#!/bin/sh\ndd if=/dev/zero bs=1024 count=128 2>/dev/null | tr '\\0' 'E' >&2\nexit 2\n",
    );

    let err = ZellijResurrectionRegistrar::new(&loud_fail)
        .with_timeout(Duration::from_secs(3))
        .register(&cmd)
        .expect_err("loud fail must return RegistrarFailed");
    match err {
        HermesRecoveryError::RegistrarFailed { exit_code, stderr } => {
            assert_eq!(exit_code, Some(2));
            assert!(
                stderr.len() <= 4096,
                "stderr must be capped at 4096 bytes, got {}",
                stderr.len()
            );
            assert!(!stderr.is_empty());
        }
        other => panic!("expected RegistrarFailed, got {other:?}"),
    }

    // F4: 128 KiB to stderr + exit 0 must not deadlock and must return Ok(())
    let loud_ok = dir.path().join("loud-ok-zellij");
    write_executable_stub(
        &loud_ok,
        "#!/bin/sh\ndd if=/dev/zero bs=1024 count=128 2>/dev/null | tr '\\0' 'W' >&2\nexit 0\n",
    );

    ZellijResurrectionRegistrar::new(&loud_ok)
        .with_timeout(Duration::from_secs(3))
        .register(&cmd)
        .expect("loud ok must succeed without deadlock");
}

#[test]
fn breadcrumb_resolver_rejects_trailing_slash_ancestor_symlinks_and_bad_homes() {
    let dir = tempdir().expect("tempdir");

    // Real home with valid breadcrumb
    let real_home = dir.path().join("real-home");
    let real_ts = real_home.join("terminal-sessions");
    fs::create_dir_all(&real_ts).expect("mkdir real_ts");
    fs::write(
        real_ts.join("zellij_pane_id-5"),
        r#"{"session_id":"ses_link","cwd":"/srv/test"}"#,
    )
    .expect("write bc");

    // F2: symlinked hermes_home WITH trailing '/'
    let link_home = dir.path().join("link-home");
    symlink(&real_home, &link_home).expect("symlink home");
    let link_with_slash = PathBuf::from(format!("{}/", link_home.display()));
    let err = BreadcrumbResolver::new(&link_with_slash)
        .resolve_for_pane("5", SystemTime::now())
        .expect_err("symlinked hermes_home with trailing '/' must be rejected");
    assert!(
        matches!(err, HermesRecoveryError::SymlinkRejected { .. }),
        "got {err:?}"
    );

    // F2: symlinked ancestor directory ABOVE hermes_home
    let real_parent = dir.path().join("real-parent");
    let nested_ts = real_parent.join("nested-home").join("terminal-sessions");
    fs::create_dir_all(&nested_ts).expect("mkdir nested_ts");
    fs::write(
        nested_ts.join("zellij_pane_id-6"),
        r#"{"session_id":"ses_nested","cwd":"/srv/test"}"#,
    )
    .expect("write nested bc");
    let link_parent = dir.path().join("link-parent");
    symlink(&real_parent, &link_parent).expect("symlink parent");
    let err = BreadcrumbResolver::new(link_parent.join("nested-home"))
        .resolve_for_pane("6", SystemTime::now())
        .expect_err("symlinked ancestor above hermes_home must be rejected");
    assert!(
        matches!(err, HermesRecoveryError::SymlinkRejected { .. }),
        "got {err:?}"
    );

    // F2: relative, '..', and '.' hermes_home paths rejected
    for bad_home in [
        Path::new("relative/hermes"),
        Path::new("/srv/test/../hermes"),
        Path::new("/srv/test/./hermes"),
        Path::new("/srv/test/."),
    ] {
        let err = BreadcrumbResolver::new(bad_home)
            .resolve_for_pane("5", SystemTime::now())
            .expect_err(&format!("expected rejection for bad home {bad_home:?}"));
        assert!(
            matches!(err, HermesRecoveryError::InvalidHermesHome { .. }),
            "expected InvalidHermesHome for {bad_home:?}, got {err:?}"
        );
    }
}

#[test]
fn breadcrumb_resolver_enforces_json_ts_staleness_with_fresh_mtime() {
    let dir = tempdir().expect("tempdir");
    let ts_dir = dir.path().join("terminal-sessions");
    fs::create_dir_all(&ts_dir).expect("mkdir");

    let now = SystemTime::now();
    let old_ts = now
        .duration_since(SystemTime::UNIX_EPOCH)
        .expect("after epoch")
        .as_secs_f64()
        - (31.0 * 24.0 * 60.0 * 60.0);

    // File has fresh mtime (just written) but stale JSON `ts`
    fs::write(
        ts_dir.join("zellij_pane_id-77"),
        format!(r#"{{"session_id":"ses_stale_ts","cwd":"/srv/test","ts":{old_ts}}}"#),
    )
    .expect("write stale ts");

    let resolver = BreadcrumbResolver::new(dir.path());
    let err = resolver
        .resolve_for_pane("77", now)
        .expect_err("stale JSON ts must be rejected even when mtime is fresh");
    assert!(
        matches!(err, HermesRecoveryError::BreadcrumbStale { .. }),
        "got {err:?}"
    );
}

#[test]
fn rejects_strict_invalid_binaries_and_zellij_binary() {
    // F5: strict validate_binary
    for bad_bin in [
        ".",
        "..",
        "./evil/hermes",
        "sub/hermes",
        "/",
        "/srv/test/",
        "/srv/./hermes",
        "/srv/../bin/hermes",
    ] {
        let err =
            ResumeCommand::new(bad_bin, ResumeMode::Continue, Path::new("/srv/test"))
                .expect_err(&format!("expected InvalidBinary for {bad_bin:?}"));
        assert!(
            matches!(err, HermesRecoveryError::InvalidBinary { .. }),
            "unexpected error for {bad_bin:?}: {err:?}"
        );
    }

    // Valid forms remain accepted
    assert!(
        ResumeCommand::new("hermes", ResumeMode::Continue, Path::new("/srv/test"))
            .is_ok()
    );
    assert!(
        ResumeCommand::new(
            "/usr/local/bin/hermes",
            ResumeMode::Continue,
            Path::new("/srv/test")
        )
        .is_ok()
    );

    // F6: registrar validates zellij_binary (both try_new and register/clear)
    let cmd = ResumeCommand::hermes(ResumeMode::Continue, Path::new("/srv/test/repo"))
        .expect("cmd");
    for bad_zellij in ["", "-zellij", "zellij\0", "./evil/zellij", "/srv/test/"] {
        assert!(matches!(
            ZellijResurrectionRegistrar::try_new(bad_zellij),
            Err(HermesRecoveryError::InvalidBinary { .. })
        ));
        let err = ZellijResurrectionRegistrar::new(bad_zellij)
            .register(&cmd)
            .expect_err(&format!("expected InvalidBinary for {bad_zellij:?}"));
        assert!(
            matches!(err, HermesRecoveryError::InvalidBinary { .. }),
            "unexpected error for {bad_zellij:?}: {err:?}"
        );
    }
}

#[test]
fn breadcrumb_resolver_refuses_fifo_and_unix_socket_without_hanging() {
    use std::os::unix::net::UnixListener;
    use std::process::Command;
    use std::sync::mpsc;
    use std::thread;

    // A short root: the socket path below must fit the 108 bytes of
    // `sun_path`, however long `TMPDIR` or the checkout path is.
    let dir = tempfile::Builder::new()
        .prefix("oh")
        .tempdir_in("/tmp")
        .expect("short tempdir in /tmp");
    let ts_dir = dir.path().join("terminal-sessions");
    fs::create_dir_all(&ts_dir).expect("mkdir");

    // Real FIFO at zellij_pane_id-20: must return BreadcrumbNotRegularFile promptly without blocking.
    let fifo_path = ts_dir.join("zellij_pane_id-20");
    let mkfifo_status = Command::new("/usr/bin/mkfifo")
        .arg(&fifo_path)
        .status()
        .expect("run /usr/bin/mkfifo");
    assert!(mkfifo_status.success(), "mkfifo failed: {mkfifo_status}");

    let home_for_fifo = dir.path().to_path_buf();
    let (tx, rx) = mpsc::channel();
    let handle = thread::spawn(move || {
        let resolver = BreadcrumbResolver::new(&home_for_fifo);
        let res = resolver.resolve_for_pane("20", SystemTime::now());
        let _ = tx.send(res);
    });
    let fifo_res = rx
        .recv_timeout(Duration::from_secs(2))
        .expect("resolve_for_pane on FIFO hung for > 2s");
    handle.join().expect("fifo thread panicked");
    assert!(
        matches!(
            fifo_res,
            Err(HermesRecoveryError::BreadcrumbNotRegularFile { .. })
        ),
        "expected BreadcrumbNotRegularFile for FIFO, got {fifo_res:?}"
    );

    // Real Unix domain socket at zellij_pane_id-21: must return BreadcrumbNotRegularFile.
    let sock_path = ts_dir.join("zellij_pane_id-21");
    let _listener = UnixListener::bind(&sock_path).expect("bind unix socket");
    let resolver = BreadcrumbResolver::new(dir.path());
    let sock_res = resolver.resolve_for_pane("21", SystemTime::now());
    assert!(
        matches!(
            sock_res,
            Err(HermesRecoveryError::BreadcrumbNotRegularFile { .. })
        ),
        "expected BreadcrumbNotRegularFile for Unix socket, got {sock_res:?}"
    );
}
