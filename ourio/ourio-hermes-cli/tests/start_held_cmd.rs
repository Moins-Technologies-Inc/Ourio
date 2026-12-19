//! `ourio-hermes start-held`: after a restore, send one Enter to each held
//! pane that holds this helper's own `resume` command, and to nothing else
//! (plan `OUR-041`, section 1.5 D, decision OD-41-7).

mod common;

use std::time::{Duration, Instant};

use common::{Sandbox, helper_path, run, text};

const SESSION: &str = "restored-session";

/// One entry of `zellij action list-panes -a -j` (Zellij 0.46.1), reduced to
/// the fields the real output has around the ones that matter.
fn pane(id: u32, plugin: bool, held: bool, command: Option<&str>) -> String {
    let command = match command {
        Some(text) => format!("\"{text}\""),
        None => "null".to_owned(),
    };
    format!(
        r#"{{"id": {id}, "is_plugin": {plugin}, "is_focused": false, "title": "t",
            "exited": false, "exit_status": null, "is_held": {held},
            "cursor_coordinates_in_pane": null, "terminal_command": {command},
            "plugin_url": null, "attention": {{"status": "Idle", "since_ms": 0}},
            "tab_id": 0, "tab_position": 0, "tab_name": "Tab #1"}}"#
    )
}

fn listing(panes: &[String]) -> String {
    format!("[{}]", panes.join(","))
}

fn start_held(sandbox: &Sandbox) -> std::process::Output {
    let mut cmd = sandbox.helper();
    cmd.args(["start-held", "--session", SESSION]);
    run(&mut cmd)
}

fn list_call() -> Vec<String> {
    ["--session", SESSION, "action", "list-panes", "-a", "-j"]
        .map(str::to_owned)
        .to_vec()
}

fn enter_call(pane_id: u32) -> Vec<String> {
    vec![
        "--session".to_owned(),
        SESSION.to_owned(),
        "action".to_owned(),
        "send-keys".to_owned(),
        "-p".to_owned(),
        format!("terminal_{pane_id}"),
        "Enter".to_owned(),
    ]
}

fn enters(sandbox: &Sandbox) -> Vec<Vec<String>> {
    sandbox
        .zellij_calls()
        .into_iter()
        .filter(|call| call.iter().any(|arg| arg == "send-keys"))
        .collect()
}

#[test]
fn only_held_panes_with_the_helpers_own_resume_command_get_one_enter() {
    let helper = helper_path();
    let sandbox = Sandbox::new();
    let resume =
        format!("{helper} resume --session ses_a --cwd /srv/test/a --profile default");
    let shell_only = format!("{helper} resume --shell-only --cwd /srv/test/b");
    let bare = format!("{helper} resume");
    let other_program =
        "/usr/bin/ourio-hermes-other resume --session ses_x --cwd / --profile default";
    let longer_name =
        format!("{helper}-old resume --session ses_y --cwd / --profile default");
    let other_command = format!("{helper} resumex --session ses_z");
    let watch = format!("{helper} watch --shell-pid 1");
    let wrapped = format!("sh -c {helper} resume");
    sandbox.touch(
        "panes.json",
        &listing(&[
            pane(0, true, false, None),
            pane(1, false, false, None),
            pane(2, false, true, Some("/usr/bin/sleep 600")),
            pane(5, false, true, Some(&resume)),
            pane(7, false, true, Some(&shell_only)),
            pane(8, false, false, Some(&resume)),
            pane(9, false, true, Some(other_program)),
            pane(10, false, true, Some(&longer_name)),
            pane(11, false, true, Some(&other_command)),
            pane(12, false, true, Some(&watch)),
            pane(13, false, true, Some(&wrapped)),
            pane(14, true, true, Some(&resume)),
            pane(15, false, true, Some(&bare)),
            pane(16, false, true, None),
        ]),
    );
    let out = start_held(&sandbox);

    assert!(out.status.success());
    assert_eq!(text(&out.stdout), "");
    assert_eq!(text(&out.stderr), "");
    assert_eq!(
        enters(&sandbox),
        vec![enter_call(5), enter_call(7), enter_call(15)]
    );
    let calls = sandbox.zellij_calls();
    assert_eq!(calls.first(), Some(&list_call()));
    assert_eq!(
        calls.iter().filter(|call| **call == list_call()).count(),
        2,
        "two listings that agree are enough"
    );
}

#[test]
fn it_waits_until_the_session_answers() {
    let helper = helper_path();
    let sandbox = Sandbox::new();
    let resume = format!("{helper} resume --shell-only --cwd /srv/test");
    sandbox.touch("panes.1.fail", "");
    sandbox.touch("panes.2.fail", "");
    sandbox.touch("panes.3.fail", "");
    sandbox.touch(
        "panes.json",
        &listing(&[pane(4, false, true, Some(&resume))]),
    );
    let out = start_held(&sandbox);

    assert!(out.status.success());
    assert_eq!(enters(&sandbox), vec![enter_call(4)]);
}

#[test]
fn it_lists_again_until_two_listings_agree() {
    let helper = helper_path();
    let sandbox = Sandbox::new();
    let resume = format!("{helper} resume --shell-only --cwd /srv/test");
    let one = listing(&[pane(4, false, true, Some(&resume))]);
    let two = listing(&[
        pane(4, false, true, Some(&resume)),
        pane(6, false, true, Some(&resume)),
    ]);
    // A field that is not about held panes may differ between listings.
    let two_again = two.replace("\"since_ms\": 0", "\"since_ms\": 42");
    sandbox.touch("panes.1.json", &one);
    sandbox.touch("panes.2.json", &two);
    sandbox.touch("panes.3.json", &two_again);
    sandbox.touch("panes.json", &two);
    let out = start_held(&sandbox);

    assert!(out.status.success());
    assert_eq!(enters(&sandbox), vec![enter_call(4), enter_call(6)]);
    assert_eq!(sandbox.log("panes.count").trim(), "3");
}

#[test]
fn a_session_that_never_answers_ends_quietly_after_ten_seconds() {
    let sandbox = Sandbox::new();
    let started = Instant::now();
    let out = start_held(&sandbox);
    let took = started.elapsed();

    assert!(out.status.success(), "exit 0 always");
    assert!(
        took >= Duration::from_secs(9) && took < Duration::from_secs(20),
        "waits at most 10 s for the session, took {took:?}"
    );
    assert!(enters(&sandbox).is_empty());
    assert_eq!(text(&out.stdout), "");
    assert_eq!(text(&out.stderr), "");
}

#[test]
fn failures_are_never_an_error_status() {
    // Output that is not the expected JSON.
    let sandbox = Sandbox::new();
    sandbox.touch("panes.json", "Session not found {");
    let out = start_held(&sandbox);
    assert!(out.status.success());
    assert!(enters(&sandbox).is_empty());

    // JSON of another shape.
    let sandbox = Sandbox::new();
    sandbox.touch("panes.json", r#"{"panes": "none"}"#);
    let out = start_held(&sandbox);
    assert!(out.status.success());
    assert!(enters(&sandbox).is_empty());

    // An invalid session name never reaches Zellij.
    for name in ["", "-flag", "a/b", "bad\u{7}name"] {
        let sandbox = Sandbox::new();
        let mut cmd = sandbox.helper();
        cmd.args(["start-held", "--session", name]);
        let out = run(&mut cmd);
        assert!(out.status.success(), "{name:?}");
        assert!(sandbox.zellij_calls().is_empty(), "{name:?}");
    }

    // No arguments at all, and no `zellij` on the path.
    let sandbox = Sandbox::new();
    let mut cmd = sandbox.helper();
    cmd.arg("start-held");
    assert!(run(&mut cmd).status.success());
    let sandbox = Sandbox::new();
    let mut cmd = sandbox.helper();
    cmd.env("PATH", sandbox.path().join("empty")).args([
        "start-held",
        "--session",
        SESSION,
    ]);
    let started = Instant::now();
    assert!(run(&mut cmd).status.success());
    assert!(started.elapsed() < Duration::from_secs(20));
}

#[test]
fn a_failing_enter_does_not_stop_the_others() {
    let helper = helper_path();
    let sandbox = Sandbox::new();
    let resume = format!("{helper} resume --shell-only --cwd /srv/test");
    sandbox.install(
        "zellij",
        r#"#!/bin/sh
{ printf 'CALL'; for a in "$@"; do printf '\t%s' "$a"; done; printf '\n'; } >> "$FAKE_DIR/zellij.log"
case " $* " in
  *" list-panes "*) cat "$FAKE_DIR/panes.json" ;;
  *" terminal_4 "*) echo "ZELLIJ_STDERR_SENTINEL" >&2; exit 1 ;;
esac
exit 0
"#,
    );
    sandbox.touch(
        "panes.json",
        &listing(&[
            pane(4, false, true, Some(&resume)),
            pane(6, false, true, Some(&resume)),
        ]),
    );
    let out = start_held(&sandbox);
    assert!(out.status.success());
    assert_eq!(text(&out.stderr), "");
    assert_eq!(enters(&sandbox), vec![enter_call(4), enter_call(6)]);
}

#[test]
fn an_enter_is_never_repeated_whatever_the_retry_setting() {
    // Sending Enter is not idempotent: a second one would be typed into
    // whatever the pane runs by then. Only the watcher's register, clear and
    // save calls are repeated.
    let helper = helper_path();
    let sandbox = Sandbox::new();
    let resume = format!("{helper} resume --shell-only --cwd /srv/test");
    sandbox.install(
        "zellij",
        r#"#!/bin/sh
{ printf 'CALL'; for a in "$@"; do printf '\t%s' "$a"; done; printf '\n'; } >> "$FAKE_DIR/zellij.log"
case " $* " in
  *" list-panes "*) cat "$FAKE_DIR/panes.json" ;;
  *" send-keys "*) exit 1 ;;
esac
exit 0
"#,
    );
    sandbox.touch(
        "panes.json",
        &listing(&[
            pane(4, false, true, Some(&resume)),
            pane(6, false, true, Some(&resume)),
        ]),
    );
    let mut cmd = sandbox.helper();
    cmd.env("OURIO_HERMES_RETRY_COUNT", "5")
        .env("OURIO_HERMES_RETRY_PAUSE_MS", "0")
        .args(["start-held", "--session", SESSION]);
    assert!(run(&mut cmd).status.success());
    assert_eq!(
        enters(&sandbox),
        vec![enter_call(4), enter_call(6)],
        "one Enter per pane, although every one of them failed"
    );
}
