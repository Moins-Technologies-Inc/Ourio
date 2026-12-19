//! `ourio-hermes run-resume`: the foreground job the shell hook starts in a
//! restored Hermes tab (plan `OUR-041`, section 1.5 B and decision OD-41-13).

mod common;

use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use common::{Sandbox, notice_for, run, text};

const SESSION: &str = "20261219_101500_ab12cd";

fn run_resume(sandbox: &Sandbox, profile: &str) -> (Command, std::path::PathBuf) {
    let dir = sandbox.work("my project");
    let mut cmd = sandbox.helper();
    cmd.current_dir(&dir)
        .args(["run-resume", "--session", SESSION, "--cwd"])
        .arg(&dir)
        .args(["--profile", profile]);
    (cmd, dir)
}

fn check_call(profile: &str) -> Vec<String> {
    [
        "-p",
        profile,
        "sessions",
        "export",
        "/dev/null",
        "--session-id",
        SESSION,
    ]
    .map(str::to_owned)
    .to_vec()
}

fn resume_call(profile: &str, dir: &std::path::Path) -> Vec<String> {
    vec![
        "-p".to_owned(),
        profile.to_owned(),
        "--resume".to_owned(),
        SESSION.to_owned(),
        "--in".to_owned(),
        dir.display().to_string(),
    ]
}

fn assert_no_conversation(out: &std::process::Output) {
    for stream in [&out.stdout, &out.stderr] {
        assert!(
            !text(stream).contains("CONVERSATION_SENTINEL"),
            "output of the session check must be discarded"
        );
    }
}

#[test]
fn a_passing_check_replaces_the_helper_with_hermes() {
    let sandbox = Sandbox::new();
    sandbox.install_hermes();
    let (mut cmd, dir) = run_resume(&sandbox, "work");
    cmd.env("OURIO_HERMES_RESUME_SESSION", "leftover")
        .env("OURIO_HERMES_RESUME_CWD", "/leftover")
        .env("OURIO_HERMES_RESUME_PROFILE", "leftover");
    let child = cmd
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn");
    let helper_pid = child.id();
    let out = child.wait_with_output().expect("wait");

    assert!(out.status.success());
    assert_eq!(
        sandbox.calls("hermes.log"),
        vec![check_call("work"), resume_call("work", &dir)]
    );
    let log = sandbox.log("hermes.log");
    // The helper's own standard input is a file here (see the fixture), so a
    // check that inherited it would show that file instead.
    assert!(
        log.contains("\nstdin=/dev/null\n"),
        "check runs with null input: {log}"
    );
    assert!(
        log.contains(&format!(
            "\nresume_stdin={}\n",
            sandbox.helper_stdin().display()
        )),
        "Hermes itself gets the pane's input, which the fixture can tell \
         from the null device: {log}"
    );
    assert!(
        log.contains("\ncheck_process=gone\n"),
        "the finished check was reaped before Hermes started: {log}"
    );
    assert!(
        log.contains(&format!("pid={helper_pid}\n")),
        "hermes replaced the helper process: {log}"
    );
    assert!(
        !log.contains("OURIO_HERMES_RESUME"),
        "no resume variable may reach Hermes: {log}"
    );
    assert_no_conversation(&out);
    assert_eq!(text(&out.stderr), "");
}

#[test]
fn the_default_profile_is_named_explicitly() {
    let sandbox = Sandbox::new();
    sandbox.install_hermes();
    let (mut cmd, dir) = run_resume(&sandbox, "default");
    let out = run(&mut cmd);
    assert!(out.status.success());
    assert_eq!(
        sandbox.calls("hermes.log"),
        vec![check_call("default"), resume_call("default", &dir)]
    );
}

#[test]
fn an_unknown_or_empty_session_gives_the_notice_and_no_resume() {
    let sandbox = Sandbox::new();
    sandbox.install_hermes();
    sandbox.touch("hermes.check", "1");
    let (mut cmd, dir) = run_resume(&sandbox, "work");
    let out = run(&mut cmd);

    assert!(out.status.success(), "exit 0 after the notice");
    assert_eq!(sandbox.calls("hermes.log"), vec![check_call("work")]);
    assert_eq!(text(&out.stderr), format!("{}\n", notice_for(&dir)));
    assert_eq!(text(&out.stdout), "");
    assert_no_conversation(&out);
}

#[test]
fn any_other_check_status_resumes_anyway() {
    for status in ["2", "127"] {
        let sandbox = Sandbox::new();
        sandbox.install_hermes();
        sandbox.touch("hermes.check", status);
        let (mut cmd, dir) = run_resume(&sandbox, "work");
        let out = run(&mut cmd);
        assert!(out.status.success());
        assert_eq!(
            sandbox.calls("hermes.log"),
            vec![check_call("work"), resume_call("work", &dir)],
            "check status {status}"
        );
        assert_eq!(text(&out.stderr), "");
    }
}

#[test]
fn a_check_that_hangs_is_stopped_after_ten_seconds_and_hermes_resumes() {
    let sandbox = Sandbox::new();
    sandbox.install_hermes();
    sandbox.touch("hermes.hang", "");
    let (mut cmd, dir) = run_resume(&sandbox, "work");
    let started = Instant::now();
    let out = run(&mut cmd);
    let took = started.elapsed();

    assert!(out.status.success());
    assert!(
        took >= Duration::from_secs(9) && took < Duration::from_secs(25),
        "the limit is 10 s, took {took:?}"
    );
    assert_eq!(
        sandbox.calls("hermes.log"),
        vec![check_call("work"), resume_call("work", &dir)]
    );
    assert_no_conversation(&out);

    // The hung check was killed and reaped before Hermes started: when the
    // resume call looked, the process was gone, not running and not a zombie.
    let log = sandbox.log("hermes.log");
    assert!(
        log.contains("\ncheck_process=gone\n"),
        "the hung session check must not outlive the time limit: {log}"
    );
    let check_pid = std::fs::read_to_string(sandbox.fake_file("hermes.check.pid"))
        .expect("the check recorded its pid");
    assert!(
        !std::path::Path::new("/proc")
            .join(check_pid.trim())
            .exists(),
        "no process is left of the hung check"
    );
    assert!(
        log.contains("\nstdin=/dev/null\n"),
        "the hung check had null input too: {log}"
    );
}

#[test]
fn the_session_check_is_never_repeated_whatever_the_retry_setting() {
    // Only the watcher's register, clear and save calls are idempotent and
    // repeated. A check that fails is one answer, not a reason to ask again.
    let sandbox = Sandbox::new();
    sandbox.install_hermes();
    sandbox.touch("hermes.check", "2");
    let (mut cmd, dir) = run_resume(&sandbox, "work");
    cmd.env("OURIO_HERMES_RETRY_COUNT", "5")
        .env("OURIO_HERMES_RETRY_PAUSE_MS", "0");
    let out = run(&mut cmd);
    assert!(out.status.success());
    assert_eq!(
        sandbox.calls("hermes.log"),
        vec![check_call("work"), resume_call("work", &dir)],
        "one check, one resume"
    );
}

#[test]
fn a_missing_hermes_gives_the_notice() {
    let sandbox = Sandbox::new();
    let (mut cmd, dir) = run_resume(&sandbox, "work");
    // A directory called `hermes` and a file without the execute bit are not Hermes.
    std::fs::create_dir_all(sandbox.path().join("otherbin").join("hermes")).expect("dir");
    std::fs::create_dir_all(sandbox.path().join("noexec")).expect("dir");
    std::fs::write(sandbox.path().join("noexec").join("hermes"), "#!/bin/sh\n")
        .expect("file");
    cmd.env(
        "PATH",
        format!(
            "{}:{}:{}",
            sandbox.path().join("otherbin").display(),
            sandbox.path().join("noexec").display(),
            sandbox.bin().display()
        ),
    );
    let out = run(&mut cmd);

    assert!(out.status.success());
    assert_eq!(text(&out.stderr), format!("{}\n", notice_for(&dir)));
    assert!(sandbox.calls("hermes.log").is_empty());
}

#[test]
fn invalid_arguments_give_the_notice_and_start_nothing() {
    let cases: [[&str; 3]; 4] = [
        ["-rf", "/srv/test", "default"],
        ["ses_ok", "relative", "default"],
        ["ses_ok", "/srv/../etc", "default"],
        ["ses_ok", "/srv/test", "Not A Profile"],
    ];
    for [session, cwd, profile] in cases {
        let sandbox = Sandbox::new();
        sandbox.install_hermes();
        let here = sandbox.work("here");
        let mut cmd = sandbox.helper();
        cmd.current_dir(&here).args([
            "run-resume",
            "--session",
            session,
            "--cwd",
            cwd,
            "--profile",
            profile,
        ]);
        let out = run(&mut cmd);
        assert!(out.status.success(), "{session} {cwd} {profile}");
        assert_eq!(text(&out.stderr), format!("{}\n", notice_for(&here)));
        assert!(sandbox.calls("hermes.log").is_empty());
    }
}

#[test]
fn a_leftover_target_pid_that_is_not_the_calling_shell_starts_nothing() {
    // K14: the resume variables are meant for one shell only. If they leak
    // into another shell, the helper must not resume there.
    let sandbox = Sandbox::new();
    sandbox.install_hermes();
    let (mut cmd, _dir) = run_resume(&sandbox, "work");
    cmd.env("OURIO_HERMES_RESUME_PID", "1");
    let out = run(&mut cmd);
    assert!(out.status.success());
    assert!(sandbox.calls("hermes.log").is_empty(), "nothing is started");
    assert_eq!(text(&out.stderr), "", "and nothing is printed");

    // The same variable naming the calling process is the designed case.
    let sandbox = Sandbox::new();
    sandbox.install_hermes();
    let (mut cmd, dir) = run_resume(&sandbox, "work");
    cmd.env("OURIO_HERMES_RESUME_PID", std::process::id().to_string());
    let out = run(&mut cmd);
    assert!(out.status.success());
    assert_eq!(
        sandbox.calls("hermes.log"),
        vec![check_call("work"), resume_call("work", &dir)]
    );
}
