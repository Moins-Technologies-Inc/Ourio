//! Criterion 12 of plan `OUR-041`: sentinel values go through every path of
//! the helper with the log sink at its most verbose level. The log may name
//! events, pane ids, counts, modes and reasons, and nothing else: no session
//! id, directory, profile name, breadcrumb content, command line, process
//! name or text printed by Zellij or Hermes.

mod common;

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread::sleep;
use std::time::Duration;

use common::{
    PtyShell, Sandbox, helper_path, notice_for, run, text, wait_exit, wait_for,
};

const SESSION_NAME: &str = "restored-session";
const ID: &str = "SENTINELSESSION_7f3a";
const ID_2: &str = "SENTINELSESSION_second_91";
const PROFILE: &str = "sentinelprofile-55aa";
const LONG: Duration = Duration::from_secs(15);

fn logged(sandbox: &Sandbox, cmd: &mut Command) -> PathBuf {
    let log = sandbox.fake_file("helper.log");
    cmd.env("OURIO_HERMES_LOG", &log)
        .env("OURIO_HERMES_LOG_LEVEL", "trace")
        .env("ZELLIJ_SESSION_NAME", SESSION_NAME)
        .env("ZELLIJ_PANE_ID", "3");
    log
}

fn count_calls(sandbox: &Sandbox, needle: &str) -> usize {
    sandbox
        .zellij_calls()
        .iter()
        .filter(|call| call.iter().any(|arg| arg == needle))
        .count()
}

fn wait_count(sandbox: &Sandbox, needle: &str, at_least: usize) {
    let found = wait_for(LONG, || {
        (count_calls(sandbox, needle) >= at_least).then_some(())
    });
    assert!(
        found.is_some(),
        "expected {at_least} zellij calls with {needle}: {:?}",
        sandbox.zellij_calls()
    );
}

/// Everything that must never appear in a log line of this run.
fn forbidden(sandbox: &Sandbox, dir: &Path) -> Vec<String> {
    vec![
        "sentinel".to_owned(),
        ID.to_lowercase(),
        PROFILE.to_owned(),
        dir.display().to_string().to_lowercase(),
        sandbox.path().display().to_string().to_lowercase(),
        "hermes-agent-fake".to_owned(),
        helper_path().to_lowercase(),
        "conversation".to_owned(),
        "set-resurrect-command".to_owned(),
        SESSION_NAME.to_owned(),
        "/dev/pts".to_owned(),
        "tty-dev".to_owned(),
    ]
}

fn assert_clean(log_text: &str, forbidden: &[String]) {
    let lowered = log_text.to_lowercase();
    for word in forbidden {
        assert!(
            !lowered.contains(word.as_str()),
            "the log must not contain {word:?}:\n{log_text}"
        );
    }
}

fn assert_events(log_text: &str, events: &[&str]) {
    for event in events {
        assert!(
            log_text.contains(event),
            "the log sink is live and names the event {event}:\n{log_text}"
        );
    }
}

#[test]
fn the_watcher_logs_events_without_any_sentinel() {
    let sandbox = Sandbox::new();
    let dir = sandbox.work("SENTINELDIR_c2d9");
    let mut shell = PtyShell::start(&sandbox);
    let mut cmd = sandbox.helper();
    let log = logged(&sandbox, &mut cmd);
    cmd.env("OURIO_HERMES_CLEAR_GRACE_MS", "500")
        .args(["watch", "--shell-pid", &shell.pid.to_string()])
        .stdout(File::create(sandbox.fake_file("watch.stdout")).expect("file"))
        .stderr(File::create(sandbox.fake_file("watch.stderr")).expect("file"));
    let mut watcher = cmd.spawn().expect("start watcher");
    wait_count(&sandbox, "save-session", 1);

    // Registered, changed, cleared.
    shell.line(&format!("cd '{}'", dir.display()));
    shell.line(&format!("hermes-agent-fake {ID} {PROFILE}"));
    wait_count(&sandbox, "set-resurrect-command", 1);
    shell.line(&format!("id {ID_2}"));
    wait_count(&sandbox, "set-resurrect-command", 2);
    shell.line("q");
    wait_count(&sandbox, "--clear", 1);
    sleep(Duration::from_millis(1500));

    // A breadcrumb whose content is refused.
    let crumb = sandbox
        .hermes_home()
        .join("terminal-sessions")
        .join(shell.key());
    fs::create_dir_all(crumb.parent().expect("parent")).expect("sessions dir");
    shell.line("sleep 5");
    sleep(Duration::from_millis(1500));
    fs::write(
        &crumb,
        r#"{"session_id":"SENTINEL bad id","note":"SENTINELCRUMB_1b"}"#,
    )
    .expect("bad breadcrumb");
    sleep(Duration::from_secs(5));

    // A breadcrumb that is not JSON at all: the library's error for it
    // carries the path of the file, which must stay out of the log.
    shell.line("sleep 4");
    sleep(Duration::from_millis(1500));
    fs::write(&crumb, "{\"session_id\": SENTINELCRUMB_2c not json")
        .expect("malformed breadcrumb");
    sleep(Duration::from_secs(4));

    // Zellij fails and prints sentinels on both streams.
    sandbox.touch("zellij.fail", "");
    shell.line(&format!("hermes-agent-fake {ID} {PROFILE}"));
    wait_count(&sandbox, "set-resurrect-command", 4);
    sleep(Duration::from_secs(3));

    shell.kill();
    assert_eq!(
        wait_exit(&mut watcher, LONG).expect("watcher ends").code(),
        Some(0)
    );
    assert_eq!(sandbox.log("watch.stdout"), "");
    assert_eq!(sandbox.log("watch.stderr"), "");

    let log_text = fs::read_to_string(log).expect("the log sink was written");
    assert_events(
        &log_text,
        &[
            "resurrection_registered",
            "resurrection_cleared",
            "breadcrumb_rejected",
            "invalid_session",
            "malformed",
            "registration_failed",
            "foreground_changed",
            "pane_id",
            // The counters of plan section 7, at trace level.
            "register_timed",
            "register_ms=",
            "save_timed",
            "save_ms=",
            "watcher_wake_ups",
            "wake_ups=",
            "elapsed_ms=",
        ],
    );
    assert_clean(&log_text, &forbidden(&sandbox, &dir));
}

#[test]
fn a_seeded_watcher_and_a_refused_watcher_log_without_any_sentinel() {
    let sandbox = Sandbox::new();
    let dir = sandbox.work("SENTINELDIR_c2d9");
    let mut shell = PtyShell::start(&sandbox);
    let mut cmd = sandbox.helper();
    let log = logged(&sandbox, &mut cmd);
    cmd.env("OURIO_HERMES_PANE_ROOT", format!("{SESSION_NAME}:3"))
        .args(["watch", "--shell-pid", &shell.pid.to_string()])
        .args([
            "--seed-session",
            ID,
            "--seed-profile",
            PROFILE,
            "--seed-cwd",
        ])
        .arg(&dir);
    let mut watcher = cmd.spawn().expect("start watcher");
    wait_count(&sandbox, "save-session", 1);
    shell.kill();
    assert_eq!(wait_exit(&mut watcher, LONG).expect("ends").code(), Some(0));

    // A watcher that refuses to run says why, as a reason word only.
    let mut cmd = sandbox.helper();
    logged(&sandbox, &mut cmd);
    cmd.env("OURIO_HERMES_WATCH", "SENTINEL-other-session:9")
        .args(["watch", "--shell-pid", "1"])
        .args([
            "--seed-session",
            ID,
            "--seed-profile",
            PROFILE,
            "--seed-cwd",
        ])
        .arg(&dir);
    let out = run(&mut cmd);
    assert!(!out.status.success());
    assert_eq!(text(&out.stdout), "");
    assert_eq!(text(&out.stderr), "");

    let log_text = fs::read_to_string(log).expect("log");
    assert_events(&log_text, &["resurrection_registered", "watcher_failed"]);
    assert_clean(&log_text, &forbidden(&sandbox, &dir));
}

#[test]
fn resume_and_run_resume_log_and_print_without_any_sentinel() {
    let sandbox = Sandbox::new();
    sandbox.install_hermes();
    let bash = sandbox.install_shell("bash");
    let dir = sandbox.work("SENTINELDIR_c2d9");
    let never = forbidden(&sandbox, &dir);
    let mut log = PathBuf::new();

    // resume: the normal path, then every fallback with sentinel arguments.
    let variants: Vec<Vec<&str>> = vec![
        vec!["--session", ID, "--profile", PROFILE, "--cwd"],
        vec![
            "--session",
            "SENTINEL bad id",
            "--profile",
            PROFILE,
            "--cwd",
        ],
        vec![
            "--session",
            ID,
            "--profile",
            "SENTINEL_BAD_PROFILE",
            "--cwd",
        ],
        vec!["--shell-only", "--notice", "--cwd"],
        vec!["--sentinel-unknown-flag", "--cwd"],
    ];
    for (index, args) in variants.iter().enumerate() {
        let mut cmd = sandbox.helper();
        log = logged(&sandbox, &mut cmd);
        cmd.env("SHELL", &bash).arg("resume").args(args).arg(&dir);
        let out = run(&mut cmd);
        assert!(out.status.success());
        assert_eq!(text(&out.stdout), "", "variant {index}");
        // The only thing printed is the notice, which names the directory by design.
        let printed = text(&out.stderr);
        let without_notice = printed
            .replace(&format!("{}\n", notice_for(&dir)), "")
            .replace(&format!("{}\n", notice_for(&sandbox.home())), "");
        assert_eq!(without_notice, "", "variant {index}: {printed}");
    }

    // run-resume: check passes, check says "no such session", hermes missing.
    for (check, with_hermes) in [("0", true), ("1", true), ("0", false)] {
        sandbox.touch("hermes.check", check);
        let mut cmd = sandbox.helper();
        logged(&sandbox, &mut cmd);
        if !with_hermes {
            cmd.env("PATH", sandbox.path().join("empty"));
        }
        cmd.current_dir(&dir)
            .args(["run-resume", "--session", ID, "--profile", PROFILE, "--cwd"])
            .arg(&dir);
        let out = run(&mut cmd);
        assert!(out.status.success());
        let printed = format!("{}{}", text(&out.stdout), text(&out.stderr));
        let without_notice = printed.replace(&format!("{}\n", notice_for(&dir)), "");
        assert_eq!(without_notice, "", "check {check}: {printed}");
    }
    // The fake Hermes did print conversation sentinels during every check.
    assert!(
        sandbox
            .log("hermes.log")
            .contains("sessions\texport\t/dev/null")
    );

    let log_text = fs::read_to_string(log).expect("log");
    assert_events(
        &log_text,
        &["resume_fallback", "reason", "check_timed", "check_ms="],
    );
    assert_clean(&log_text, &never);
}

#[test]
fn start_held_logs_a_count_and_nothing_from_the_pane_list() {
    let sandbox = Sandbox::new();
    let dir = sandbox.work("SENTINELDIR_c2d9");
    let helper = helper_path();
    let panes = format!(
        r#"[{{"id": 4, "is_plugin": false, "is_held": true, "title": "SENTINEL_TITLE",
              "terminal_command": "{helper} resume --session {ID} --cwd {} --profile {PROFILE}"}},
            {{"id": 5, "is_plugin": false, "is_held": true,
              "terminal_command": "/usr/bin/SENTINEL_OTHER_COMMAND --flag"}}]"#,
        dir.display()
    );
    sandbox.touch("panes.json", &panes);
    let mut cmd = sandbox.helper();
    let log = logged(&sandbox, &mut cmd);
    cmd.args(["start-held", "--session", SESSION_NAME]);
    let out = run(&mut cmd);
    assert!(out.status.success());
    assert_eq!(text(&out.stdout), "");
    assert_eq!(text(&out.stderr), "");
    assert_eq!(count_calls(&sandbox, "send-keys"), 1);

    // A session that fails with sentinel text on both streams.
    let failing = Sandbox::new();
    failing.install(
        "zellij",
        "#!/bin/sh\necho ZELLIJ_STDOUT_SENTINEL\necho ZELLIJ_STDERR_SENTINEL >&2\nexit 0\n",
    );
    let mut cmd = failing.helper();
    let failing_log = logged(&failing, &mut cmd);
    cmd.args(["start-held", "--session", SESSION_NAME]);
    let out = run(&mut cmd);
    assert!(out.status.success());
    assert_eq!(text(&out.stderr), "");

    let log_text = fs::read_to_string(log).expect("log");
    assert_events(&log_text, &["held_panes_started", "count"]);
    assert_clean(&log_text, &forbidden(&sandbox, &dir));
    let failing_text = fs::read_to_string(failing_log).expect("log");
    assert_clean(&failing_text, &forbidden(&failing, &dir));
}

#[test]
fn the_log_sink_is_a_plain_file_named_by_an_absolute_path() {
    // Every run below hits a fallback, which is logged at warn level.
    let warned = |sandbox: &Sandbox, configure: &dyn Fn(&mut Command)| {
        let bash = sandbox.install_shell("bash");
        let mut cmd = sandbox.helper();
        cmd.env("SHELL", &bash).args([
            "resume",
            "--session",
            "not a valid id",
            "--cwd",
            "/",
        ]);
        configure(&mut cmd);
        assert!(run(&mut cmd).status.success());
    };

    // No sink: no file appears anywhere in the sandbox's working directory.
    let sandbox = Sandbox::new();
    warned(&sandbox, &|_| {});
    let mut entries: Vec<String> = fs::read_dir(sandbox.path())
        .expect("list")
        .map(|entry| {
            entry
                .expect("entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    entries.sort();
    assert_eq!(
        entries,
        ["bin", "fake", "hermes", "home", "tools", "work"],
        "only the sandbox's own directories"
    );

    // A relative path is not a sink.
    warned(&sandbox, &|cmd| {
        cmd.env("OURIO_HERMES_LOG", "relative.log");
    });
    assert!(!sandbox.path().join("relative.log").exists());
    assert!(!Path::new("/relative.log").exists());

    // A symbolic link is not a sink.
    let target = sandbox.fake_file("link-target.log");
    fs::write(&target, "").expect("target");
    let link = sandbox.fake_file("link.log");
    std::os::unix::fs::symlink(&target, &link).expect("symlink");
    warned(&sandbox, &|cmd| {
        cmd.env("OURIO_HERMES_LOG", &link);
    });
    assert_eq!(fs::read_to_string(&target).expect("target"), "");

    // The default level is info: the warning is written, to a private file.
    let log = sandbox.fake_file("plain.log");
    warned(&sandbox, &|cmd| {
        cmd.env("OURIO_HERMES_LOG", &log);
    });
    let text = fs::read_to_string(&log).expect("log");
    assert!(
        text.contains("resume_fallback") && text.contains("invalid_session"),
        "{text}"
    );
    assert!(!text.contains("not a valid id"));
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(
        fs::metadata(&log).expect("meta").permissions().mode() & 0o777,
        0o600
    );

    // At level error the warning is not written.
    let quiet = sandbox.fake_file("quiet.log");
    warned(&sandbox, &|cmd| {
        cmd.env("OURIO_HERMES_LOG", &quiet)
            .env("OURIO_HERMES_LOG_LEVEL", "error");
    });
    assert_eq!(fs::read_to_string(&quiet).expect("log"), "");
}
