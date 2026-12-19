//! `ourio-hermes resume`: what Zellij starts in a restored pane. It must
//! always end in a shell, export exactly the specified variables, and never
//! close the pane (plan `OUR-041`, sections 1.5 B and 5).

mod common;

use std::fs;
use std::path::Path;
use std::process::Command;

use common::{Sandbox, notice_for, run, text};

const RESUME_VARS: [&str; 4] = [
    "OURIO_HERMES_RESUME_SESSION",
    "OURIO_HERMES_RESUME_CWD",
    "OURIO_HERMES_RESUME_PROFILE",
    "OURIO_HERMES_RESUME_PID",
];

fn in_pane(cmd: &mut Command) -> &mut Command {
    cmd.env("ZELLIJ_SESSION_NAME", "restored-session")
        .env("ZELLIJ_PANE_ID", "3")
}

fn assert_no_resume_vars(sandbox: &Sandbox) {
    for var in RESUME_VARS {
        assert_eq!(
            sandbox.shell_value(var).as_deref(),
            Some("<unset>"),
            "{var} must not reach the shell"
        );
    }
}

fn assert_shell_only(sandbox: &Sandbox, dir: &Path) {
    assert_eq!(sandbox.shell_value("argc").as_deref(), Some("0"));
    assert_eq!(
        sandbox.shell_value("cwd"),
        Some(dir.display().to_string()),
        "working directory of the shell"
    );
    assert_no_resume_vars(sandbox);
}

#[test]
fn bash_gets_the_four_resume_variables_and_the_pane_root() {
    let sandbox = Sandbox::new();
    let bash = sandbox.install_shell("bash");
    let dir = sandbox.work("my project (old) $x");
    let mut cmd = sandbox.helper();
    in_pane(&mut cmd).env("SHELL", &bash).args([
        "resume",
        "--session",
        "20261219_101500_ab12cd",
        "--cwd",
        dir.to_str().expect("utf-8"),
        "--profile",
        "work",
    ]);
    let child = cmd
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("spawn");
    let helper_pid = child.id();
    let out = child.wait_with_output().expect("wait");

    assert!(out.status.success(), "stderr: {}", text(&out.stderr));
    assert_eq!(text(&out.stderr), "", "no notice on the normal path");
    assert_eq!(text(&out.stdout), "");
    assert_eq!(sandbox.shell_value("argc").as_deref(), Some("0"));
    assert_eq!(sandbox.shell_value("cwd"), Some(dir.display().to_string()));
    assert_eq!(
        sandbox
            .shell_value("OURIO_HERMES_RESUME_SESSION")
            .as_deref(),
        Some("20261219_101500_ab12cd")
    );
    assert_eq!(
        sandbox.shell_value("OURIO_HERMES_RESUME_CWD"),
        Some(dir.display().to_string())
    );
    assert_eq!(
        sandbox
            .shell_value("OURIO_HERMES_RESUME_PROFILE")
            .as_deref(),
        Some("work")
    );
    // The helper replaced itself: the shell has the helper's pid, and the
    // target-pid variable names exactly that process (K14).
    let pid = helper_pid.to_string();
    assert_eq!(sandbox.shell_value("pid").as_deref(), Some(pid.as_str()));
    assert_eq!(
        sandbox.shell_value("OURIO_HERMES_RESUME_PID").as_deref(),
        Some(pid.as_str())
    );
    assert_eq!(
        sandbox.shell_value("OURIO_HERMES_PANE_ROOT").as_deref(),
        Some("restored-session:3")
    );
}

#[test]
fn fish_runs_the_resume_function_when_the_hook_file_exists() {
    let sandbox = Sandbox::new();
    let fish = sandbox.install_shell("fish");
    let hooks = sandbox.path().join("hooks");
    let vendor = hooks.join("fish").join("vendor_conf.d");
    fs::create_dir_all(&vendor).expect("hook dir");
    fs::write(vendor.join("ourio-hermes.fish"), "# hook\n").expect("hook file");
    let dir = sandbox.work("proj");
    let mut cmd = sandbox.helper();
    in_pane(&mut cmd)
        .env("SHELL", &fish)
        .env("OURIO_HERMES_HOOK_DIR", &hooks)
        .args(["resume", "--session", "ses_fish", "--cwd"])
        .arg(&dir)
        .args(["--profile", "default"]);
    let out = run(&mut cmd);

    assert!(out.status.success());
    assert_eq!(text(&out.stderr), "");
    assert_eq!(sandbox.shell_value("argc").as_deref(), Some("2"));
    assert_eq!(sandbox.shell_value("arg1").as_deref(), Some("-C"));
    assert_eq!(
        sandbox.shell_value("arg2").as_deref(),
        Some("__ourio_hermes_resume")
    );
    assert_eq!(
        sandbox
            .shell_value("OURIO_HERMES_RESUME_SESSION")
            .as_deref(),
        Some("ses_fish")
    );
    assert_eq!(
        sandbox
            .shell_value("OURIO_HERMES_RESUME_PROFILE")
            .as_deref(),
        Some("default")
    );
}

#[test]
fn fish_without_the_hook_starts_plain_with_one_notice() {
    for hook_dir_set in [false, true] {
        let sandbox = Sandbox::new();
        let fish = sandbox.install_shell("fish");
        let dir = sandbox.work("proj");
        let mut cmd = sandbox.helper();
        in_pane(&mut cmd)
            .env("SHELL", &fish)
            .args(["resume", "--session", "ses_fish", "--cwd"])
            .arg(&dir)
            .args(["--profile", "default"]);
        if hook_dir_set {
            // The directory is named but holds no hook file.
            cmd.env("OURIO_HERMES_HOOK_DIR", sandbox.path().join("no-hooks"));
        }
        let out = run(&mut cmd);

        assert!(out.status.success());
        assert_eq!(text(&out.stderr), format!("{}\n", notice_for(&dir)));
        assert_shell_only(&sandbox, &dir);
        assert_eq!(
            sandbox.shell_value("OURIO_HERMES_PANE_ROOT").as_deref(),
            Some("restored-session:3")
        );
    }
}

#[test]
fn shell_only_exports_only_the_pane_root_and_erases_leftovers() {
    let sandbox = Sandbox::new();
    let bash = sandbox.install_shell("bash");
    let dir = sandbox.work("plain");
    let mut cmd = sandbox.helper();
    in_pane(&mut cmd)
        .env("SHELL", &bash)
        .env("OURIO_HERMES_RESUME_SESSION", "leftover")
        .env("OURIO_HERMES_RESUME_CWD", "/leftover")
        .env("OURIO_HERMES_RESUME_PROFILE", "leftover")
        .env("OURIO_HERMES_RESUME_PID", "1")
        .args(["resume", "--shell-only", "--cwd"])
        .arg(&dir);
    let out = run(&mut cmd);

    assert!(out.status.success());
    assert_eq!(text(&out.stderr), "", "no notice unless asked for");
    assert_shell_only(&sandbox, &dir);
    assert_eq!(
        sandbox.shell_value("OURIO_HERMES_PANE_ROOT").as_deref(),
        Some("restored-session:3")
    );
}

#[test]
fn shell_only_with_notice_prints_the_line_once() {
    let sandbox = Sandbox::new();
    let bash = sandbox.install_shell("bash");
    let dir = sandbox.work("plain");
    let mut cmd = sandbox.helper();
    in_pane(&mut cmd)
        .env("SHELL", &bash)
        .args(["resume", "--shell-only", "--notice", "--cwd"])
        .arg(&dir);
    let out = run(&mut cmd);

    assert!(out.status.success());
    assert_eq!(text(&out.stderr), format!("{}\n", notice_for(&dir)));
    assert_shell_only(&sandbox, &dir);
}

#[test]
fn a_deleted_directory_gives_a_shell_in_home_with_the_notice() {
    let sandbox = Sandbox::new();
    let bash = sandbox.install_shell("bash");
    let gone = sandbox.path().join("work").join("deleted");
    let mut cmd = sandbox.helper();
    in_pane(&mut cmd)
        .env("SHELL", &bash)
        .args(["resume", "--session", "ses_gone", "--cwd"])
        .arg(&gone)
        .args(["--profile", "default"]);
    let out = run(&mut cmd);

    assert!(out.status.success());
    assert_eq!(
        text(&out.stderr),
        format!("{}\n", notice_for(&sandbox.home()))
    );
    assert_shell_only(&sandbox, &sandbox.home());
    assert_eq!(
        sandbox.shell_value("OURIO_HERMES_PANE_ROOT").as_deref(),
        Some("restored-session:3")
    );
}

#[test]
fn invalid_arguments_from_an_edited_layout_still_give_a_shell() {
    let dir_owner = Sandbox::new();
    let good = dir_owner.work("proj");
    let good = good.to_str().expect("utf-8");
    let cases: Vec<(&str, Vec<&str>, bool)> = vec![
        (
            "flag as id",
            vec!["--session", "-rf", "--cwd", good, "--profile", "default"],
            true,
        ),
        (
            "bad id",
            vec!["--session", "a;b", "--cwd", good, "--profile", "default"],
            true,
        ),
        (
            "bad profile",
            vec!["--session", "ses_x", "--cwd", good, "--profile", "Bad Name"],
            true,
        ),
        (
            "no profile",
            vec!["--session", "ses_x", "--cwd", good],
            true,
        ),
        (
            "no session",
            vec!["--cwd", good, "--profile", "default"],
            true,
        ),
        (
            "unknown flag",
            vec![
                "--session",
                "ses_x",
                "--cwd",
                good,
                "--profile",
                "default",
                "--bogus",
            ],
            false,
        ),
        (
            "relative dir",
            vec![
                "--session",
                "ses_x",
                "--cwd",
                "relative/dir",
                "--profile",
                "default",
            ],
            false,
        ),
        (
            "parent dir",
            vec![
                "--session",
                "ses_x",
                "--cwd",
                "/srv/../etc",
                "--profile",
                "default",
            ],
            false,
        ),
        (
            "control char",
            vec![
                "--session",
                "ses_x",
                "--cwd",
                "/tmp/a\u{1b}[31m",
                "--profile",
                "default",
            ],
            false,
        ),
        ("no arguments", vec![], false),
        ("missing value", vec!["--session"], false),
    ];
    for (name, args, lands_in_dir) in cases {
        let sandbox = Sandbox::new();
        let bash = sandbox.install_shell("bash");
        let mut cmd = sandbox.helper();
        in_pane(&mut cmd)
            .env("SHELL", &bash)
            .arg("resume")
            .args(&args);
        let out = run(&mut cmd);

        assert!(out.status.success(), "{name}: exit status");
        let expected_dir = if lands_in_dir {
            Path::new(good).to_path_buf()
        } else {
            sandbox.home()
        };
        assert_eq!(
            text(&out.stderr),
            format!("{}\n", notice_for(&expected_dir)),
            "{name}: exactly one notice"
        );
        assert_eq!(text(&out.stdout), "", "{name}: nothing on stdout");
        assert_shell_only(&sandbox, &expected_dir);
    }
}

#[test]
fn an_unsupported_shell_is_started_plain_with_the_notice() {
    let sandbox = Sandbox::new();
    let zsh = sandbox.install_shell("zsh");
    let dir = sandbox.work("proj");
    let mut cmd = sandbox.helper();
    in_pane(&mut cmd)
        .env("SHELL", &zsh)
        .args(["resume", "--session", "ses_zsh", "--cwd"])
        .arg(&dir)
        .args(["--profile", "default"]);
    let out = run(&mut cmd);

    assert!(out.status.success());
    assert_eq!(text(&out.stderr), format!("{}\n", notice_for(&dir)));
    assert_shell_only(&sandbox, &dir);
    assert_eq!(
        sandbox.shell_value("OURIO_HERMES_PANE_ROOT").as_deref(),
        Some("restored-session:3")
    );
}

#[test]
fn disabled_recovery_gives_a_silent_shell_with_the_pane_root() {
    let sandbox = Sandbox::new();
    let bash = sandbox.install_shell("bash");
    let dir = sandbox.work("proj");
    let mut cmd = sandbox.helper();
    in_pane(&mut cmd)
        .env("SHELL", &bash)
        .env("OURIO_HERMES_DISABLE", "1")
        .args(["resume", "--session", "ses_off", "--cwd"])
        .arg(&dir)
        .args(["--profile", "default"]);
    let out = run(&mut cmd);

    assert!(out.status.success());
    assert_eq!(text(&out.stderr), "");
    assert_shell_only(&sandbox, &dir);
    assert_eq!(
        sandbox.shell_value("OURIO_HERMES_PANE_ROOT").as_deref(),
        Some("restored-session:3")
    );
}

#[test]
fn outside_zellij_no_pane_root_is_exported_and_a_stale_one_is_erased() {
    let sandbox = Sandbox::new();
    let bash = sandbox.install_shell("bash");
    let dir = sandbox.work("proj");
    let mut cmd = sandbox.helper();
    cmd.env("SHELL", &bash)
        .env("OURIO_HERMES_PANE_ROOT", "other-session:9")
        .args(["resume", "--shell-only", "--cwd"])
        .arg(&dir);
    let out = run(&mut cmd);

    assert!(out.status.success());
    assert_eq!(
        sandbox.shell_value("OURIO_HERMES_PANE_ROOT").as_deref(),
        Some("<unset>")
    );
}

#[test]
fn without_a_usable_shell_variable_the_pane_still_gets_a_shell() {
    for shell in [None, Some("relative-shell"), Some("/nonexistent/dir/bash")] {
        let sandbox = Sandbox::new();
        let dir = sandbox.work("proj");
        let mut cmd = sandbox.helper();
        in_pane(&mut cmd)
            .args(["resume", "--session", "ses_nosh", "--cwd"])
            .arg(&dir)
            .args(["--profile", "default"]);
        if let Some(shell) = shell {
            cmd.env("SHELL", shell);
        }
        // `/bin/sh` with a null standard input ends at once with status 0.
        let out = run(&mut cmd);
        assert!(out.status.success(), "{shell:?}: the fallback shell ran");
        assert_eq!(
            text(&out.stderr),
            format!("{}\n", notice_for(&dir)),
            "{shell:?}"
        );
    }
}

#[test]
fn the_persisted_resume_argument_list_is_accepted_as_written() {
    // This list is stored in Zellij's saved layouts. Later versions of the
    // helper must keep accepting exactly these two forms.
    let sandbox = Sandbox::new();
    let bash = sandbox.install_shell("bash");
    let dir = sandbox.work("pinned");
    let dir_text = dir.to_str().expect("utf-8");

    let full = [
        "resume",
        "--session",
        "20261219_101500_ab12cd",
        "--cwd",
        dir_text,
        "--profile",
        "default",
    ];
    let mut cmd = sandbox.helper();
    in_pane(&mut cmd).env("SHELL", &bash).args(full);
    let out = run(&mut cmd);
    assert!(out.status.success());
    assert_eq!(text(&out.stderr), "");
    assert_eq!(
        sandbox
            .shell_value("OURIO_HERMES_RESUME_SESSION")
            .as_deref(),
        Some("20261219_101500_ab12cd")
    );
    assert_eq!(
        sandbox
            .shell_value("OURIO_HERMES_RESUME_PROFILE")
            .as_deref(),
        Some("default")
    );
    assert_eq!(
        sandbox.shell_value("OURIO_HERMES_RESUME_CWD").as_deref(),
        Some(dir_text)
    );

    let shell_only = ["resume", "--shell-only", "--cwd", dir_text];
    let mut cmd = sandbox.helper();
    in_pane(&mut cmd).env("SHELL", &bash).args(shell_only);
    let out = run(&mut cmd);
    assert!(out.status.success());
    assert_eq!(text(&out.stderr), "");
    assert_shell_only(&sandbox, &dir);
}
