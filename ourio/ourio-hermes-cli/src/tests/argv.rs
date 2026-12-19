//! Unit tests for every argument list the helper builds or accepts. Processes
//! are started by argv only; no shell command string exists anywhere.

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::Path;
use std::time::Duration;

use clap::Parser;

use crate::cli::{Cli, Command};
use crate::env::{Env, PaneTarget, clear_grace, recovery_disabled};
use crate::notice::notice_line;
use crate::run_resume::{check_args, find_in_path, resume_args};
use crate::spec::{ResumeSpec, resume_argv, shell_only_argv};
use crate::zellij::Zellij;

const HELPER: &str = "/usr/bin/ourio-hermes";

fn env(pairs: &[(&str, &str)]) -> Env {
    Env::from_map(
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect::<HashMap<_, _>>(),
    )
}

fn os(items: &[&str]) -> Vec<OsString> {
    items.iter().map(OsString::from).collect()
}

fn spec(session: &str, cwd: &str, profile: &str) -> ResumeSpec {
    ResumeSpec::parse(Some(session), Some(cwd), Some(profile)).expect("valid spec")
}

#[test]
fn the_registered_resume_command_is_the_persisted_format() {
    // Stored in Zellij's saved layouts: these exact lists must stay accepted.
    let full = resume_argv(HELPER, &spec("ses_1", "/srv/my dir", "work"));
    assert_eq!(
        full,
        [
            HELPER,
            "resume",
            "--session",
            "ses_1",
            "--cwd",
            "/srv/my dir",
            "--profile",
            "work"
        ]
    );
    let shell_only = shell_only_argv(HELPER, Path::new("/srv/my dir")).expect("utf-8");
    assert_eq!(
        shell_only,
        [HELPER, "resume", "--shell-only", "--cwd", "/srv/my dir"]
    );

    // What the watcher writes is what `resume` reads back.
    let parsed = Cli::try_parse_from(&full).expect("the full form parses");
    let Command::Resume(args) = parsed.command else {
        panic!("not the resume command");
    };
    assert_eq!(args.session.as_deref(), Some("ses_1"));
    assert_eq!(args.cwd.as_deref(), Some("/srv/my dir"));
    assert_eq!(args.profile.as_deref(), Some("work"));
    assert!(!args.shell_only && !args.notice);

    let parsed = Cli::try_parse_from(&shell_only).expect("the shell-only form parses");
    let Command::Resume(args) = parsed.command else {
        panic!("not the resume command");
    };
    assert!(args.shell_only && !args.notice);
    assert_eq!(args.cwd.as_deref(), Some("/srv/my dir"));
    assert!(args.session.is_none() && args.profile.is_none());
}

#[test]
fn the_other_commands_parse_as_specified() {
    let watch = Cli::try_parse_from([
        "ourio-hermes",
        "watch",
        "--shell-pid",
        "4711",
        "--seed-session",
        "ses_s",
        "--seed-cwd",
        "/srv/x y",
        "--seed-profile",
        "work",
    ])
    .expect("watch with seeds");
    let Command::Watch(args) = watch.command else {
        panic!("not watch");
    };
    assert_eq!(args.shell_pid, 4711);
    assert_eq!(args.seed_session.as_deref(), Some("ses_s"));
    assert_eq!(args.seed_cwd.as_deref(), Some("/srv/x y"));
    assert_eq!(args.seed_profile.as_deref(), Some("work"));

    let bare = Cli::try_parse_from(["ourio-hermes", "watch", "--shell-pid", "1"])
        .expect("watch");
    let Command::Watch(args) = bare.command else {
        panic!("not watch");
    };
    assert!(args.seed_session.is_none());
    assert!(
        Cli::try_parse_from(["ourio-hermes", "watch"]).is_err(),
        "the pid is required"
    );
    assert!(Cli::try_parse_from(["ourio-hermes", "watch", "--shell-pid", "-4"]).is_err());

    let run = Cli::try_parse_from([
        "ourio-hermes",
        "run-resume",
        "--session",
        "ses_r",
        "--cwd",
        "/srv/r",
        "--profile",
        "default",
    ])
    .expect("run-resume");
    assert!(matches!(run.command, Command::RunResume(_)));

    let held =
        Cli::try_parse_from(["ourio-hermes", "start-held", "--session", "my session"])
            .expect("start-held");
    let Command::StartHeld(args) = held.command else {
        panic!("not start-held");
    };
    assert_eq!(args.session, "my session");
    assert!(Cli::try_parse_from(["ourio-hermes", "bogus"]).is_err());
}

#[test]
fn resume_specs_are_validated_field_by_field() {
    let good = spec("20261219_101500_ab12cd", "/srv/it's (x) $y", "default");
    assert_eq!(good.session.as_str(), "20261219_101500_ab12cd");
    assert_eq!(good.cwd, Path::new("/srv/it's (x) $y"));
    assert!(good.profile.is_default());

    let parse = |s, c, p| ResumeSpec::parse(s, c, p).map_err(|reason| reason.as_str());
    assert_eq!(
        parse(None, Some("/srv"), Some("work")).err(),
        Some("invalid_session")
    );
    assert_eq!(
        parse(Some("-x"), Some("/srv"), Some("work")).err(),
        Some("invalid_session")
    );
    assert_eq!(
        parse(Some("a b"), Some("/srv"), Some("work")).err(),
        Some("invalid_session")
    );
    assert_eq!(
        parse(Some("ok"), None, Some("work")).err(),
        Some("invalid_directory")
    );
    assert_eq!(
        parse(Some("ok"), Some("srv"), Some("work")).err(),
        Some("invalid_directory")
    );
    assert_eq!(
        parse(Some("ok"), Some("/a/../b"), Some("work")).err(),
        Some("invalid_directory")
    );
    assert_eq!(
        parse(Some("ok"), Some("/a\tb"), Some("work")).err(),
        Some("invalid_directory")
    );
    assert_eq!(
        parse(Some("ok"), Some("/srv"), None).err(),
        Some("invalid_profile")
    );
    assert_eq!(
        parse(Some("ok"), Some("/srv"), Some("Work")).err(),
        Some("invalid_profile")
    );
}

#[test]
fn every_zellij_call_is_a_plain_argument_list() {
    let zellij = Zellij::new("my session");
    let argv = resume_argv(HELPER, &spec("ses_1", "/srv/my dir", "work"));
    assert_eq!(
        zellij.set_command_args("3", Path::new("/srv/my dir"), &argv),
        os(&[
            "--session",
            "my session",
            "action",
            "set-resurrect-command",
            "--pane-id",
            "3",
            "--cwd",
            "/srv/my dir",
            "--",
            HELPER,
            "resume",
            "--session",
            "ses_1",
            "--cwd",
            "/srv/my dir",
            "--profile",
            "work",
        ])
    );
    assert_eq!(
        zellij.clear_args("terminal_3"),
        os(&[
            "--session",
            "my session",
            "action",
            "set-resurrect-command",
            "--pane-id",
            "terminal_3",
            "--clear",
        ])
    );
    assert_eq!(
        zellij.save_args(),
        os(&["--session", "my session", "action", "save-session"])
    );
    assert_eq!(
        zellij.list_args(),
        os(&[
            "--session",
            "my session",
            "action",
            "list-panes",
            "-a",
            "-j"
        ])
    );
    assert_eq!(
        zellij.enter_args(12),
        os(&[
            "--session",
            "my session",
            "action",
            "send-keys",
            "-p",
            "terminal_12",
            "Enter"
        ])
    );
}

#[test]
fn hermes_is_called_with_the_profile_every_time() {
    let spec = spec("ses_1", "/srv/my dir", "work");
    assert_eq!(
        check_args(&spec),
        os(&[
            "-p",
            "work",
            "sessions",
            "export",
            "/dev/null",
            "--session-id",
            "ses_1"
        ])
    );
    assert_eq!(
        resume_args(&spec),
        os(&["-p", "work", "--resume", "ses_1", "--in", "/srv/my dir"])
    );
}

#[test]
fn hermes_is_looked_up_on_the_path_as_an_executable_file() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().expect("tempdir");
    let make = |sub: &str, mode: u32| {
        let bin = dir.path().join(sub);
        std::fs::create_dir_all(&bin).expect("dir");
        std::fs::write(bin.join("hermes"), "#!/bin/sh\n").expect("file");
        std::fs::set_permissions(
            bin.join("hermes"),
            std::fs::Permissions::from_mode(mode),
        )
        .expect("chmod");
        bin
    };
    let plain = make("plain", 0o644);
    let first = make("first", 0o755);
    let second = make("second", 0o755);
    std::fs::create_dir_all(dir.path().join("isdir").join("hermes")).expect("dir");

    let path = format!(
        "relative/bin::{}:{}:{}:{}",
        dir.path().join("isdir").display(),
        plain.display(),
        first.display(),
        second.display()
    );
    assert_eq!(
        find_in_path("hermes", Some(&path)),
        Some(first.join("hermes"))
    );
    assert_eq!(
        find_in_path("hermes", Some(&plain.display().to_string())),
        None
    );
    assert_eq!(find_in_path("hermes", Some("")), None);
    assert_eq!(find_in_path("hermes", None), None);
}

#[test]
fn the_grace_period_comes_from_the_environment_within_its_range() {
    let grace =
        |value: &str| clear_grace(&env(&[("OURIO_HERMES_CLEAR_GRACE_MS", value)]));
    assert_eq!(clear_grace(&env(&[])), Duration::from_millis(3000));
    assert_eq!(grace("500"), Duration::from_millis(500));
    assert_eq!(grace("30000"), Duration::from_millis(30000));
    assert_eq!(grace("1234"), Duration::from_millis(1234));
    for out_of_range in ["499", "30001", "0", "-5", "", "3s", "3000.0", " 3000"] {
        assert_eq!(
            grace(out_of_range),
            Duration::from_millis(3000),
            "{out_of_range:?}"
        );
    }
}

#[test]
fn recovery_is_disabled_only_by_the_value_one() {
    assert!(recovery_disabled(&env(&[("OURIO_HERMES_DISABLE", "1")])));
    for other in ["0", "", "true", "yes"] {
        assert!(
            !recovery_disabled(&env(&[("OURIO_HERMES_DISABLE", other)])),
            "{other:?}"
        );
    }
    assert!(!recovery_disabled(&env(&[])));
}

#[test]
fn the_pane_comes_from_the_zellij_variables_and_is_validated() {
    let target = PaneTarget::from_env(&env(&[
        ("ZELLIJ_SESSION_NAME", "my session"),
        ("ZELLIJ_PANE_ID", "7"),
    ]))
    .expect("valid pane");
    assert_eq!(target.session, "my session");
    assert_eq!(target.pane, "7");
    assert_eq!(target.marker(), "my session:7");

    let bad: [(&str, &str); 8] = [
        ("", "7"),
        ("-flag", "7"),
        ("a/b", "7"),
        ("a\u{7}b", "7"),
        ("ok", ""),
        ("ok", "seven"),
        ("ok", "7; rm"),
        ("ok", "plugin_2"),
    ];
    for (session, pane) in bad {
        let result = PaneTarget::from_env(&env(&[
            ("ZELLIJ_SESSION_NAME", session),
            ("ZELLIJ_PANE_ID", pane),
        ]));
        assert!(result.is_err(), "{session:?} {pane:?}");
    }
    assert!(PaneTarget::from_env(&env(&[("ZELLIJ_PANE_ID", "7")])).is_err());
    assert!(PaneTarget::from_env(&env(&[("ZELLIJ_SESSION_NAME", "s")])).is_err());
}

#[test]
fn the_notice_is_one_line_whatever_the_directory_holds() {
    assert_eq!(
        notice_line(Path::new("/srv/my dir")),
        "Hermes session could not resume; opened a shell in /srv/my dir."
    );
    let odd = notice_line(Path::new("/srv/a\nb\u{1b}[31mc"));
    assert_eq!(
        odd,
        "Hermes session could not resume; opened a shell in /srv/a?b?[31mc."
    );
    assert!(!odd.contains('\n') && !odd.contains('\u{1b}'));
}
