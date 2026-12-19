//! `ourio-hermes watch` against a real interactive bash on its own
//! pseudo-terminal, a fake `zellij` and a stand-in for Hermes that writes the
//! terminal's breadcrumb (plan `OUR-041`, section 1.5 A).

mod common;

use std::fs::{self, File};
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::{Child, Command};
use std::thread::sleep;
use std::time::Duration;

use common::{PtyShell, Sandbox, helper_path, send_signal, wait_exit, wait_for};

const SESSION: &str = "restored-session";
const PANE: &str = "3";
const LONG: Duration = Duration::from_secs(15);

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| (*s).to_owned()).collect()
}

fn save() -> Vec<String> {
    strings(&["--session", SESSION, "action", "save-session"])
}

fn set_command(cwd: &Path, tail: &[&str]) -> Vec<String> {
    let cwd = cwd.to_str().expect("utf-8");
    let helper = helper_path();
    let mut call = strings(&[
        "--session",
        SESSION,
        "action",
        "set-resurrect-command",
        "--pane-id",
        PANE,
        "--cwd",
        cwd,
        "--",
        &helper,
        "resume",
    ]);
    call.extend(strings(tail));
    call
}

fn register(session: &str, cwd: &Path, profile: &str) -> Vec<String> {
    let dir = cwd.to_str().expect("utf-8");
    set_command(
        cwd,
        &["--session", session, "--cwd", dir, "--profile", profile],
    )
}

fn shell_only(cwd: &Path) -> Vec<String> {
    set_command(
        cwd,
        &["--shell-only", "--cwd", cwd.to_str().expect("utf-8")],
    )
}

fn clear() -> Vec<String> {
    strings(&[
        "--session",
        SESSION,
        "action",
        "set-resurrect-command",
        "--pane-id",
        PANE,
        "--clear",
    ])
}

/// Starts the watcher for the test shell the way the hook will: detached
/// from the terminal. Its two output streams go to files so the test can show
/// that it wrote nothing.
fn watch(
    sandbox: &Sandbox,
    shell_pid: u32,
    grace_ms: u32,
    configure: impl FnOnce(&mut Command),
) -> Child {
    watch_from(sandbox.helper(), sandbox, shell_pid, grace_ms, configure)
}

/// The same from a prepared command (the helper, or `env` in front of it).
fn watch_from(
    mut cmd: Command,
    sandbox: &Sandbox,
    shell_pid: u32,
    grace_ms: u32,
    configure: impl FnOnce(&mut Command),
) -> Child {
    cmd.env("ZELLIJ_SESSION_NAME", SESSION)
        .env("ZELLIJ_PANE_ID", PANE)
        .env("OURIO_HERMES_CLEAR_GRACE_MS", grace_ms.to_string())
        .args(["watch", "--shell-pid", &shell_pid.to_string()])
        .stdout(File::create(sandbox.fake_file("watch.stdout")).expect("stdout file"))
        .stderr(File::create(sandbox.fake_file("watch.stderr")).expect("stderr file"));
    configure(&mut cmd);
    cmd.spawn().expect("start watcher")
}

fn restored(cmd: &mut Command) {
    cmd.env("OURIO_HERMES_PANE_ROOT", format!("{SESSION}:{PANE}"));
}

fn wait_calls(sandbox: &Sandbox, expected: &[Vec<String>]) {
    let found = wait_for(LONG, || {
        let calls = sandbox.zellij_calls();
        (calls.len() >= expected.len()).then_some(calls)
    });
    assert_eq!(
        found.unwrap_or_else(|| sandbox.zellij_calls()),
        expected,
        "calls made to zellij"
    );
}

/// The calls stay exactly `expected` for `during`.
fn calls_stay(sandbox: &Sandbox, expected: &[Vec<String>], during: Duration) {
    sleep(during);
    assert_eq!(
        sandbox.zellij_calls(),
        expected,
        "no further call to zellij"
    );
}

fn assert_silent(sandbox: &Sandbox) {
    assert_eq!(sandbox.log("watch.stdout"), "", "nothing on stdout");
    assert_eq!(sandbox.log("watch.stderr"), "", "nothing on stderr");
}

fn stop(mut watcher: Child, shell: &mut PtyShell) {
    shell.kill();
    let status = wait_exit(&mut watcher, LONG).expect("the watcher ends with its shell");
    assert_eq!(status.code(), Some(0), "exit 0 when the shell ends");
}

#[test]
fn an_unseeded_plain_pane_saves_once_and_ends_with_its_shell() {
    let sandbox = Sandbox::new();
    let mut shell = PtyShell::start(&sandbox);
    let mut watcher = watch(&sandbox, shell.pid, 500, |_| {});
    wait_calls(&sandbox, &[save()]);
    calls_stay(&sandbox, &[save()], Duration::from_millis(2500));

    shell.line("exit");
    let status = wait_exit(&mut watcher, LONG).expect("watcher ends");
    assert_eq!(status.code(), Some(0));
    assert_eq!(sandbox.zellij_calls(), [save()]);
    assert_silent(&sandbox);
}

#[test]
fn a_hermes_job_is_registered_followed_and_cleared_after_a_deliberate_quit() {
    let sandbox = Sandbox::new();
    let dir = sandbox.work("my project");
    let mut shell = PtyShell::start(&sandbox);
    let watcher = watch(&sandbox, shell.pid, 500, |_| {});
    wait_calls(&sandbox, &[save()]);

    shell.line(&format!("cd '{}'", dir.display()));
    shell.line("hermes-agent-fake ses_first");
    let mut expected = vec![save(), register("ses_first", &dir, "default"), save()];
    wait_calls(&sandbox, &expected);

    // The id changes inside the running Hermes (criterion 3).
    shell.line("id ses_second");
    expected.extend([register("ses_second", &dir, "default"), save()]);
    wait_calls(&sandbox, &expected);

    // A deliberate quit: after the grace period the registration is cleared.
    shell.line("q");
    expected.extend([clear(), save()]);
    wait_calls(&sandbox, &expected);
    calls_stay(&sandbox, &expected, Duration::from_millis(2500));

    stop(watcher, &mut shell);
    assert_eq!(sandbox.zellij_calls(), expected);
    assert_silent(&sandbox);
}

#[test]
fn a_quit_shortly_before_a_shutdown_clears_nothing() {
    let sandbox = Sandbox::new();
    let dir = sandbox.work("proj");
    let mut shell = PtyShell::start(&sandbox);
    let watcher = watch(&sandbox, shell.pid, 6000, |_| {});
    wait_calls(&sandbox, &[save()]);
    shell.line(&format!("cd '{}'", dir.display()));
    shell.line("hermes-agent-fake ses_kept");
    let expected = [save(), register("ses_kept", &dir, "default"), save()];
    wait_calls(&sandbox, &expected);

    shell.line("q");
    sleep(Duration::from_millis(2500)); // the quit is seen; the grace period runs
    stop(watcher, &mut shell);
    calls_stay(&sandbox, &expected, Duration::from_millis(500));
}

#[test]
fn a_new_foreground_job_cancels_the_grace_period() {
    let sandbox = Sandbox::new();
    let dir = sandbox.work("proj");
    let mut shell = PtyShell::start(&sandbox);
    let watcher = watch(&sandbox, shell.pid, 5000, |_| {});
    wait_calls(&sandbox, &[save()]);
    shell.line(&format!("cd '{}'", dir.display()));
    shell.line("hermes-agent-fake ses_again");
    let mut expected = vec![save(), register("ses_again", &dir, "default"), save()];
    wait_calls(&sandbox, &expected);

    shell.line("q");
    sleep(Duration::from_millis(1500));
    shell.line("sleep 8");
    // Without the cancellation the clear would come about 5 s after the quit.
    calls_stay(&sandbox, &expected, Duration::from_millis(6500));

    // The second job ends too; now the quit is final.
    expected.extend([clear(), save()]);
    wait_calls(&sandbox, &expected);
    stop(watcher, &mut shell);
}

#[test]
fn a_suspended_job_is_not_a_quit() {
    let sandbox = Sandbox::new();
    let dir = sandbox.work("proj");
    let mut shell = PtyShell::start(&sandbox);
    let watcher = watch(&sandbox, shell.pid, 500, |_| {});
    wait_calls(&sandbox, &[save()]);
    shell.line(&format!("cd '{}'", dir.display()));
    shell.line("hermes-agent-fake ses_paused");
    let mut expected = vec![save(), register("ses_paused", &dir, "default"), save()];
    wait_calls(&sandbox, &expected);

    shell.suspend_key();
    calls_stay(&sandbox, &expected, Duration::from_secs(4));

    shell.line("fg");
    sleep(Duration::from_millis(1500));
    shell.line("q");
    expected.extend([clear(), save()]);
    wait_calls(&sandbox, &expected);
    stop(watcher, &mut shell);
}

#[test]
fn a_marker_for_another_pane_stops_the_watcher_and_its_own_marker_does_not() {
    let sandbox = Sandbox::new();
    let mut shell = PtyShell::start(&sandbox);
    let mut foreign = watch(&sandbox, shell.pid, 500, |cmd| {
        cmd.env("OURIO_HERMES_WATCH", "another-session:9");
    });
    let status = wait_exit(&mut foreign, LONG).expect("ends at once");
    assert_ne!(status.code(), Some(0));
    assert!(sandbox.zellij_calls().is_empty());
    assert_silent(&sandbox);

    let own = watch(&sandbox, shell.pid, 500, |cmd| {
        cmd.env("OURIO_HERMES_WATCH", format!("{SESSION}:{PANE}"));
    });
    wait_calls(&sandbox, &[save()]);
    stop(own, &mut shell);
}

#[test]
fn sigterm_and_sighup_end_the_watcher_at_once_and_clear_nothing() {
    for (name, number) in [("TERM", 15), ("HUP", 1)] {
        let sandbox = Sandbox::new();
        let dir = sandbox.work("proj");
        let mut shell = PtyShell::start(&sandbox);
        // The contract for the hook: the watcher is started with both
        // signals at their default disposition. The test sets that itself,
        // so a runner started under `nohup` (SIGHUP ignored, and inherited)
        // tests the same thing.
        let as_the_hook_does = sandbox.helper_with_signals("default", &["HUP", "TERM"]);
        let mut watcher = watch_from(as_the_hook_does, &sandbox, shell.pid, 500, |_| {});
        wait_calls(&sandbox, &[save()]);
        shell.line(&format!("cd '{}'", dir.display()));
        shell.line("hermes-agent-fake ses_signal");
        let expected = [save(), register("ses_signal", &dir, "default"), save()];
        wait_calls(&sandbox, &expected);

        send_signal(watcher.id(), name);
        let status = wait_exit(&mut watcher, LONG).expect("the watcher dies");
        assert_eq!(
            status.signal(),
            Some(number),
            "default action for SIG{name}"
        );
        calls_stay(&sandbox, &expected, Duration::from_millis(1500));
        assert_silent(&sandbox);
    }
}

#[test]
fn a_watcher_started_with_sighup_ignored_ends_with_its_shell_and_clears_nothing() {
    // What the contract for the hook rules out, pinned as it is: "ignore" is
    // inherited through `exec` and the helper cannot set it back without
    // `unsafe` code. Such a watcher outlives the hang-up, does nothing on
    // it, and still ends when its shell does.
    let sandbox = Sandbox::new();
    let mut shell = PtyShell::start(&sandbox);
    let ignoring = sandbox.helper_with_signals("ignore", &["HUP"]);
    let mut watcher = watch_from(ignoring, &sandbox, shell.pid, 500, |_| {});
    wait_calls(&sandbox, &[save()]);

    send_signal(watcher.id(), "HUP");
    calls_stay(&sandbox, &[save()], Duration::from_millis(1500));
    assert!(
        watcher.try_wait().expect("look at the watcher").is_none(),
        "SIGHUP is ignored, as inherited"
    );
    stop(watcher, &mut shell);
    assert_eq!(sandbox.zellij_calls(), [save()], "nothing was cleared");
    assert_silent(&sandbox);
}

#[test]
fn a_seeded_restored_pane_registers_its_seed_first_then_follows_hermes() {
    let sandbox = Sandbox::new();
    let seed_dir = sandbox.work("seed dir");
    let dir = sandbox.work("proj");
    let mut shell = PtyShell::start(&sandbox);
    shell.line(&format!("cd '{}'", dir.display()));
    let watcher = watch(&sandbox, shell.pid, 500, |cmd| {
        restored(cmd);
        cmd.args(["--seed-session", "ses_seed", "--seed-cwd"])
            .arg(&seed_dir)
            .args(["--seed-profile", "work"]);
    });
    // The seed is registered before the first save (K4).
    let mut expected = vec![register("ses_seed", &seed_dir, "work"), save()];
    wait_calls(&sandbox, &expected);

    shell.line("hermes-agent-fake ses_resumed");
    expected.extend([register("ses_resumed", &dir, "default"), save()]);
    wait_calls(&sandbox, &expected);

    // A deliberate quit in a helper-rooted pane: the shell-only form, never a clear.
    shell.line("q");
    expected.extend([shell_only(&dir), save()]);
    wait_calls(&sandbox, &expected);
    calls_stay(&sandbox, &expected, Duration::from_millis(2500));
    stop(watcher, &mut shell);
    assert_silent(&sandbox);
}

#[test]
fn in_a_restored_pane_a_job_without_a_breadcrumb_keeps_the_seed() {
    let sandbox = Sandbox::new();
    let seed_dir = sandbox.work("seed");
    let mut shell = PtyShell::start(&sandbox);
    let watcher = watch(&sandbox, shell.pid, 500, |cmd| {
        restored(cmd);
        cmd.args(["--seed-session", "ses_seed", "--seed-cwd"])
            .arg(&seed_dir)
            .args(["--seed-profile", "default"]);
    });
    let expected = [register("ses_seed", &seed_dir, "default"), save()];
    wait_calls(&sandbox, &expected);

    // The job that printed the notice: it ends without any breadcrumb.
    shell.line("sleep 3");
    calls_stay(&sandbox, &expected, Duration::from_secs(7));
    stop(watcher, &mut shell);
}

#[test]
fn an_unseeded_restored_pane_registers_the_shell_only_form_and_follows_the_directory() {
    let sandbox = Sandbox::new();
    let first = sandbox.work("first");
    let second = sandbox.work("second dir");
    let mut shell = PtyShell::start(&sandbox);
    shell.line(&format!("cd '{}'", first.display()));
    sleep(Duration::from_millis(500));
    let watcher = watch(&sandbox, shell.pid, 500, restored);
    let mut expected = vec![shell_only(&first), save()];
    wait_calls(&sandbox, &expected);

    shell.line(&format!("cd '{}'", second.display()));
    expected.extend([shell_only(&second), save()]);
    wait_calls(&sandbox, &expected);
    calls_stay(&sandbox, &expected, Duration::from_millis(2500));
    stop(watcher, &mut shell);
}

#[test]
fn a_stale_breadcrumb_on_a_reused_terminal_is_never_registered() {
    let sandbox = Sandbox::new();
    let mut shell = PtyShell::start(&sandbox);
    let sessions = sandbox.hermes_home().join("terminal-sessions");
    fs::create_dir_all(&sessions).expect("sessions dir");
    fs::write(
        sessions.join(shell.key()),
        r#"{"session_id":"ses_stale","cwd":"/srv/test/stale","ts":1}"#,
    )
    .expect("stale breadcrumb");

    let watcher = watch(&sandbox, shell.pid, 500, |_| {});
    wait_calls(&sandbox, &[save()]);
    shell.line("sleep 4");
    calls_stay(&sandbox, &[save()], Duration::from_secs(7));
    stop(watcher, &mut shell);
}

#[test]
fn a_profile_session_is_registered_with_its_profile() {
    let sandbox = Sandbox::new();
    let dir = sandbox.work("proj");
    let mut shell = PtyShell::start(&sandbox);
    let watcher = watch(&sandbox, shell.pid, 500, |_| {});
    wait_calls(&sandbox, &[save()]);
    shell.line(&format!("cd '{}'", dir.display()));
    shell.line("hermes-agent-fake ses_profile work");
    wait_calls(
        &sandbox,
        &[save(), register("ses_profile", &dir, "work"), save()],
    );
    stop(watcher, &mut shell);
}

#[test]
fn the_default_home_is_the_root_even_under_a_directory_called_profiles() {
    // Without `HERMES_HOME` the home is `<HOME>/.hermes`, and Hermes uses it
    // as the root whatever its path looks like. Mapped by the shape of the
    // path it would be the profile `.hermes` of the directory above, which
    // is no profile name, and its breadcrumb would never be found.
    let sandbox = Sandbox::new();
    let user_home = fs::canonicalize(sandbox.path())
        .expect("sandbox root")
        .join("profiles");
    let hermes_home = user_home.join(".hermes");
    fs::create_dir_all(&hermes_home).expect("default Hermes home");
    let dir = sandbox.work("proj");
    let mut shell = PtyShell::start(&sandbox);
    let watcher = watch(&sandbox, shell.pid, 500, |cmd| {
        cmd.env_remove("HERMES_HOME").env("HOME", &user_home);
    });
    wait_calls(&sandbox, &[save()]);
    shell.line(&format!("cd '{}'", dir.display()));
    shell.line(&format!(
        "HERMES_HOME='{}' hermes-agent-fake ses_default_home",
        hermes_home.display()
    ));
    wait_calls(
        &sandbox,
        &[
            save(),
            register("ses_default_home", &dir, "default"),
            save(),
        ],
    );
    stop(watcher, &mut shell);
}

#[test]
fn the_retry_setting_of_the_environment_reaches_the_watcher() {
    // Zellij fails every call. The save at the start is tried once and then
    // repeated as often as the environment says (default: twice).
    for (setting, attempts) in [(Some("0"), 1), (None, 3), (Some("4"), 5)] {
        let sandbox = Sandbox::new();
        sandbox.touch("zellij.fail", "");
        let mut shell = PtyShell::start(&sandbox);
        let watcher = watch(&sandbox, shell.pid, 500, |cmd| {
            cmd.env("OURIO_HERMES_RETRY_PAUSE_MS", "0");
            if let Some(count) = setting {
                cmd.env("OURIO_HERMES_RETRY_COUNT", count);
            }
        });
        let expected = vec![save(); attempts];
        wait_calls(&sandbox, &expected);
        calls_stay(&sandbox, &expected, Duration::from_millis(1500));
        stop(watcher, &mut shell);
    }
}

#[test]
fn disabled_recovery_or_a_shell_that_is_gone_ends_the_watcher_with_status_0() {
    let sandbox = Sandbox::new();
    let mut shell = PtyShell::start(&sandbox);
    let mut disabled = watch(&sandbox, shell.pid, 500, |cmd| {
        cmd.env("OURIO_HERMES_DISABLE", "1");
    });
    let status = wait_exit(&mut disabled, LONG).expect("ends at once");
    assert_eq!(status.code(), Some(0));
    assert!(sandbox.zellij_calls().is_empty());

    let pid = shell.pid;
    shell.kill();
    sleep(Duration::from_millis(500));
    let mut late = watch(&sandbox, pid, 500, |_| {});
    let status = wait_exit(&mut late, LONG).expect("ends at once");
    assert_eq!(status.code(), Some(0));
    assert!(sandbox.zellij_calls().is_empty());
    assert_silent(&sandbox);
}

#[test]
fn outside_a_zellij_pane_the_watcher_refuses_to_run() {
    let sandbox = Sandbox::new();
    let shell = PtyShell::start(&sandbox);
    for missing in ["ZELLIJ_SESSION_NAME", "ZELLIJ_PANE_ID"] {
        let mut watcher = watch(&sandbox, shell.pid, 500, |cmd| {
            cmd.env_remove(missing);
        });
        let status = wait_exit(&mut watcher, LONG).expect("ends at once");
        assert_ne!(status.code(), Some(0), "{missing} missing");
        assert!(sandbox.zellij_calls().is_empty());
        assert_silent(&sandbox);
    }
}
