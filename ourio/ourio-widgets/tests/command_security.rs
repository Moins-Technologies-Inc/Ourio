//! Integration tests for allowlisted command validation, bounded I/O, and timeouts.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use ourio_widgets::{
    AllowedCommand, CommandAllowlist, CommandLimits, CommandRejectReason, CommandRunner,
    WidgetError,
};
use tempfile::{TempDir, tempdir};

struct TestStubs {
    _dir: TempDir,
    playerctl: String,
    hang: String,
    noisy: String,
    fail: String,
}

fn make_executable(dir: &std::path::Path, name: &str, body: &str) -> String {
    use std::io::Write;
    let tmp_path = dir.join(format!(".{name}.tmp"));
    let final_path = dir.join(name);
    {
        let mut file = fs::File::create(&tmp_path).expect("create temp executable");
        file.write_all(body.as_bytes())
            .expect("write fake executable");
        file.sync_all().expect("sync fake executable");
    }
    let mut perms = fs::metadata(&tmp_path).expect("metadata").permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&tmp_path, perms).expect("chmod +x");
    fs::rename(&tmp_path, &final_path).expect("rename fake executable");
    final_path.to_string_lossy().into_owned()
}

fn stubs() -> &'static TestStubs {
    static STUBS: OnceLock<TestStubs> = OnceLock::new();
    STUBS.get_or_init(|| {
        let dir = tempdir().expect("create tempdir");
        let playerctl = make_executable(dir.path(), "fake-playerctl", "#!/bin/sh\necho Playing\n");
        let hang = make_executable(dir.path(), "fake-hang", "#!/bin/sh\nexec sleep 30\n");
        let noisy = make_executable(
            dir.path(),
            "fake-noisy",
            "#!/bin/sh\nhead -c 4096 /dev/zero | tr '\\0' 'A'\n",
        );
        let fail = make_executable(dir.path(), "fake-fail", "#!/bin/sh\nexit 42\n");
        TestStubs {
            _dir: dir,
            playerctl,
            hang,
            noisy,
            fail,
        }
    })
}

#[test]
fn rejects_shell_wrappers_even_when_added_to_allowlist() {
    let shells = [
        "sh",
        "bash",
        "dash",
        "fish",
        "zsh",
        "python",
        "python3",
        "perl",
        "/bin/sh",
        "/usr/bin/bash",
        "/usr/bin/fish",
        "/usr/bin/env",
    ];
    let allowlist = CommandAllowlist::from_programs(shells);

    for shell in shells {
        let err = AllowedCommand::new(&allowlist, shell, ["-c", "echo pwn"])
            .expect_err("shell wrapper must always be rejected");
        assert!(
            matches!(
                err,
                WidgetError::CommandRejected {
                    reason: CommandRejectReason::ShellWrapper
                }
            ),
            "expected ShellWrapper for {shell}, got {err:?}"
        );
    }
}

#[test]
fn rejects_non_allowlisted_relative_traversal_and_control_chars() {
    let allowlist = CommandAllowlist::default().with_allowed_program("/srv/test/bin/playerctl");

    assert!(matches!(
        AllowedCommand::new(&allowlist, "", Vec::<&str>::new()),
        Err(WidgetError::CommandRejected {
            reason: CommandRejectReason::EmptyProgram
        })
    ));

    assert!(matches!(
        AllowedCommand::new(&allowlist, "curl", ["https://example.invalid"]),
        Err(WidgetError::CommandRejected {
            reason: CommandRejectReason::NotAllowlisted
        })
    ));

    assert!(matches!(
        AllowedCommand::new(&allowlist, "./playerctl", ["status"]),
        Err(WidgetError::CommandRejected {
            reason: CommandRejectReason::RelativePath
        })
    ));

    assert!(matches!(
        AllowedCommand::new(&allowlist, "/srv/test/../bin/playerctl", ["status"]),
        Err(WidgetError::CommandRejected {
            reason: CommandRejectReason::PathTraversal
        })
    ));

    assert!(matches!(
        AllowedCommand::new(&allowlist, "playerctl\0", ["status"]),
        Err(WidgetError::CommandRejected {
            reason: CommandRejectReason::ControlCharacter
        })
    ));

    assert!(matches!(
        AllowedCommand::new(&allowlist, "playerctl", ["status\nnext"]),
        Err(WidgetError::CommandRejected {
            reason: CommandRejectReason::ArgControlCharacter
        })
    ));

    assert!(matches!(
        AllowedCommand::new(&allowlist, "playerctl", ["status\0arg"]),
        Err(WidgetError::CommandRejected {
            reason: CommandRejectReason::ArgControlCharacter
        })
    ));
}

#[test]
fn accepts_allowlisted_bare_name_and_absolute_path() {
    let allowlist = CommandAllowlist::default().with_allowed_program("/srv/test/bin/playerctl");

    let bare = AllowedCommand::new(&allowlist, "playerctl", ["status"])
        .expect("allowlisted bare program must be accepted");
    assert_eq!(bare.program(), "playerctl");
    assert_eq!(bare.args(), &["status".to_owned()]);

    let abs = AllowedCommand::new(&allowlist, "/srv/test/bin/playerctl", ["play-pause"])
        .expect("allowlisted absolute program must be accepted");
    assert_eq!(abs.program(), "/srv/test/bin/playerctl");
    assert_eq!(abs.args(), &["play-pause".to_owned()]);
}

#[test]
fn handles_duration_max_without_panicking() {
    let stub_str = stubs().playerctl.clone();

    let allowlist = CommandAllowlist::from_programs([stub_str.clone()]);
    let cmd = AllowedCommand::new(&allowlist, stub_str, ["status"]).expect("valid stub");
    let runner = CommandRunner::new(CommandLimits {
        timeout: Duration::MAX,
        max_output_bytes: 1024,
    });

    let output = runner
        .run(&cmd)
        .expect("Duration::MAX must not panic or fail");
    assert_eq!(output.exit_code, 0);
    assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "Playing");
}

#[test]
fn kills_and_reaps_hanging_child_on_timeout() {
    let stub_str = stubs().hang.clone();

    let allowlist = CommandAllowlist::from_programs([stub_str.clone()]);
    let cmd =
        AllowedCommand::new(&allowlist, stub_str.clone(), Vec::<&str>::new()).expect("valid stub");
    let runner = CommandRunner::new(CommandLimits {
        timeout: Duration::from_millis(120),
        max_output_bytes: 1024,
    });

    let started = Instant::now();
    let err = runner.run(&cmd).expect_err("hanging child must time out");
    let elapsed = started.elapsed();

    assert!(
        matches!(err, WidgetError::CommandTimedOut { ref program, .. } if program == &stub_str),
        "expected CommandTimedOut, got {err:?}"
    );
    assert!(
        elapsed < Duration::from_secs(3),
        "timeout must kill child promptly, took {elapsed:?}"
    );
}

#[test]
fn enforces_stdout_byte_cap() {
    let stub_str = stubs().noisy.clone();

    let allowlist = CommandAllowlist::from_programs([stub_str.clone()]);
    let cmd =
        AllowedCommand::new(&allowlist, stub_str.clone(), Vec::<&str>::new()).expect("valid stub");
    let runner = CommandRunner::new(CommandLimits {
        timeout: Duration::from_secs(5),
        max_output_bytes: 256,
    });

    let err = runner
        .run(&cmd)
        .expect_err("oversized stdout must fail with OutputTooLarge");
    assert!(
        matches!(
            err,
            WidgetError::OutputTooLarge {
                ref program,
                max_bytes: 256
            } if program == &stub_str
        ),
        "expected OutputTooLarge, got {err:?}"
    );
}

#[test]
fn reports_non_zero_exit_code() {
    let stub_str = stubs().fail.clone();

    let allowlist = CommandAllowlist::from_programs([stub_str.clone()]);
    let cmd =
        AllowedCommand::new(&allowlist, stub_str.clone(), Vec::<&str>::new()).expect("valid stub");
    let runner = CommandRunner::default();

    let err = runner.run(&cmd).expect_err("non-zero exit must fail");
    assert!(
        matches!(
            err,
            WidgetError::CommandFailed {
                ref program,
                exit_code: Some(42)
            } if program == &stub_str
        ),
        "expected CommandFailed(42), got {err:?}"
    );
}

#[test]
fn rejects_expanded_interpreters_and_versioned_stems() {
    let forbidden = [
        "awk",
        "gawk",
        "mawk",
        "nawk",
        "xargs",
        "busybox",
        "find",
        "lua",
        "php",
        "pwsh",
        "nu",
        "tclsh",
        "expect",
        "deno",
        "bun",
        "nohup",
        "nice",
        "timeout",
        "setsid",
        "stdbuf",
        "strace",
        "gdb",
        "python3.13",
        "perl5.38",
        "ruby3.3",
        "lua5.4",
        "php8.3",
        "gawk5",
        "/usr/bin/python3.13",
        "/usr/bin/awk",
    ];
    let allowlist = CommandAllowlist::from_programs(forbidden);

    for prog in forbidden {
        let err = AllowedCommand::new(&allowlist, prog, Vec::<&str>::new())
            .expect_err("forbidden wrapper or versioned interpreter must be rejected");
        assert!(
            matches!(
                err,
                WidgetError::CommandRejected {
                    reason: CommandRejectReason::ShellWrapper
                }
            ),
            "expected ShellWrapper for {prog}, got {err:?}"
        );
    }
}

#[test]
fn rejects_allowlisted_absolute_symlink_to_shell() {
    let dir = tempdir().expect("create tempdir");
    let link_path = dir.path().join("playerctl");
    std::os::unix::fs::symlink("/bin/sh", &link_path).expect("create symlink to /bin/sh");
    let link_str = link_path.to_string_lossy().into_owned();

    let allowlist = CommandAllowlist::from_programs([link_str.clone()]);
    let err = AllowedCommand::new(&allowlist, link_str, ["-c", "echo pwn"])
        .expect_err("symlink pointing to /bin/sh must be rejected");
    assert!(
        matches!(
            err,
            WidgetError::CommandRejected {
                reason: CommandRejectReason::ShellWrapper
            }
        ),
        "expected ShellWrapper for symlink to /bin/sh, got {err:?}"
    );
}

#[test]
fn rejects_allowlisted_bare_symlink_in_path_to_shell() {
    let dir = tempdir().expect("create tempdir");
    let link_path = dir.path().join("playerctl");
    std::os::unix::fs::symlink("/bin/sh", &link_path).expect("create bare symlink to /bin/sh");

    let allowlist = CommandAllowlist::default();
    let cmd = AllowedCommand::new(&allowlist, "playerctl", ["-c", "echo pwn"])
        .expect("bare allowlisted name passes static check");
    let err = CommandRunner::default()
        .run_with_path(&cmd, dir.path().as_os_str())
        .expect_err("bare symlink in PATH pointing to /bin/sh must be rejected before spawn");
    assert!(
        matches!(
            err,
            WidgetError::CommandRejected {
                reason: CommandRejectReason::ShellWrapper
            }
        ),
        "expected ShellWrapper for bare symlink in PATH, got {err:?}"
    );
}

#[test]
fn times_out_when_backgrounded_child_holds_stdout_open() {
    let dir = tempdir().expect("create tempdir");
    let bg_stub = make_executable(
        dir.path(),
        "fake-bg-stdout",
        "#!/bin/sh\nsleep 4 &\nexit 0\n",
    );
    let allowlist = CommandAllowlist::from_programs([bg_stub.clone()]);
    let cmd =
        AllowedCommand::new(&allowlist, bg_stub.clone(), Vec::<&str>::new()).expect("valid stub");
    let runner = CommandRunner::new(CommandLimits {
        timeout: Duration::from_millis(150),
        max_output_bytes: 1024,
    });

    let started = Instant::now();
    let err = runner
        .run(&cmd)
        .expect_err("backgrounded child holding stdout open must time out");
    let elapsed = started.elapsed();

    assert!(
        matches!(err, WidgetError::CommandTimedOut { ref program, .. } if program == &bg_stub),
        "expected CommandTimedOut, got {err:?}"
    );
    assert!(
        elapsed < Duration::from_secs(2),
        "pipe timeout must return within budget, took {elapsed:?}"
    );
}

#[test]
fn forces_c_utf8_locale_in_child_environment() {
    let dir = tempdir().expect("create tempdir");
    let locale_stub = make_executable(
        dir.path(),
        "fake-locale",
        "#!/bin/sh\nprintf '%s\\n' \"$LC_ALL\"\n",
    );
    let allowlist = CommandAllowlist::from_programs([locale_stub.clone()]);
    let cmd = AllowedCommand::new(&allowlist, locale_stub, Vec::<&str>::new()).expect("valid stub");
    let output = CommandRunner::default().run(&cmd).expect("run locale stub");
    assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "C.UTF-8");
}
