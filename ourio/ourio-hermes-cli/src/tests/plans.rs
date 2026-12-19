//! Unit tests for the `start-held` filter and for the plan `resume` makes
//! before it replaces itself with the shell.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::cli::ResumeArgs;
use crate::env::Env;
use crate::resume::{Plan, plan};
use crate::start_held::{TerminalPane, held_own_panes, is_own_resume, terminal_panes};

const HELPER: &str = "/usr/bin/ourio-hermes";

#[test]
fn only_the_helpers_own_path_followed_by_resume_matches() {
    for own in [
        "/usr/bin/ourio-hermes resume",
        "/usr/bin/ourio-hermes resume --shell-only --cwd /srv/x",
        "/usr/bin/ourio-hermes resume --session s --cwd /srv/x y --profile default",
    ] {
        assert!(is_own_resume(own, HELPER), "{own:?}");
    }
    for other in [
        "",
        "/usr/bin/ourio-hermes",
        "/usr/bin/ourio-hermes ",
        "/usr/bin/ourio-hermes resumex",
        "/usr/bin/ourio-hermes resume-all",
        "/usr/bin/ourio-hermes  resume",
        "/usr/bin/ourio-hermes watch --shell-pid 1",
        "/usr/bin/ourio-hermes run-resume --session s --cwd / --profile default",
        "/usr/bin/ourio-hermes-old resume",
        "/usr/local/bin/ourio-hermes resume",
        "ourio-hermes resume",
        " /usr/bin/ourio-hermes resume",
        "sh -c /usr/bin/ourio-hermes resume",
        "/usr/bin/hermes --resume ses_1",
    ] {
        assert!(!is_own_resume(other, HELPER), "{other:?}");
    }
    // A helper path with a space is still matched as one prefix.
    assert!(is_own_resume(
        "/opt/my tools/ourio-hermes resume --shell-only",
        "/opt/my tools/ourio-hermes"
    ));
}

/// Two entries copied from `zellij action list-panes -a -j` of Zellij 0.46.1
/// (a plain pane and a held command pane), plus a plugin.
const REAL_LISTING: &str = r#"[
  {"id": 2, "is_plugin": true, "is_focused": false, "is_fullscreen": false, "is_floating": false,
   "is_suppressed": false, "is_collapsed": false, "title": "tab-bar", "exited": false,
   "exit_status": null, "is_held": false, "pane_x": 0, "pane_content_x": 0, "pane_y": 0,
   "pane_content_y": 0, "pane_rows": 1, "pane_content_rows": 1, "pane_columns": 50,
   "pane_content_columns": 50, "cursor_coordinates_in_pane": null, "terminal_command": null,
   "plugin_url": "tab-bar", "is_selectable": false, "index_in_pane_group": {},
   "default_fg": null, "default_bg": null, "nested_session_name": null,
   "attention": {"status": "Idle", "source": null, "text": "", "since_ms": 0, "seen": false},
   "command_state": {"phase": "Unknown", "running": null, "last": null, "cwd": null},
   "program_status": [], "tab_id": 0, "tab_position": 0, "tab_name": "Tab #1"},
  {"id": 0, "is_plugin": false, "is_focused": true, "is_fullscreen": false, "is_floating": false,
   "is_suppressed": false, "is_collapsed": false, "title": "Pane #1", "exited": false,
   "exit_status": null, "is_held": false, "pane_x": 0, "pane_content_x": 0, "pane_y": 1,
   "pane_content_y": 2, "pane_rows": 48, "pane_content_rows": 47, "pane_columns": 25,
   "pane_content_columns": 24, "cursor_coordinates_in_pane": [8, 1], "terminal_command": null,
   "plugin_url": null, "is_selectable": true, "index_in_pane_group": {}, "default_fg": null,
   "default_bg": null, "nested_session_name": null,
   "attention": {"status": "Idle", "source": null, "text": "", "since_ms": 0, "seen": false},
   "command_state": {"phase": "Unknown", "running": null, "last": null, "cwd": null},
   "program_status": [], "tab_id": 0, "tab_position": 0, "tab_name": "Tab #1",
   "pane_command": "/bin/sh", "pane_cwd": "/srv/test"},
  {"id": 1, "is_plugin": false, "is_focused": false, "is_fullscreen": false, "is_floating": false,
   "is_suppressed": false, "is_collapsed": false, "title": "/usr/bin/ourio-hermes resume",
   "exited": false, "exit_status": null, "is_held": true, "pane_x": 25, "pane_content_x": 25,
   "pane_y": 1, "pane_content_y": 2, "pane_rows": 48, "pane_content_rows": 47,
   "pane_columns": 25, "pane_content_columns": 25, "cursor_coordinates_in_pane": null,
   "terminal_command": "/usr/bin/ourio-hermes resume --session ses_1 --cwd /srv/test --profile default",
   "plugin_url": null, "is_selectable": true, "index_in_pane_group": {}, "default_fg": null,
   "default_bg": null, "nested_session_name": null,
   "attention": {"status": "Idle", "source": null, "text": "", "since_ms": 0, "seen": false},
   "command_state": {"phase": "Unknown", "running": null, "last": null, "cwd": null},
   "program_status": [], "tab_id": 0, "tab_position": 0, "tab_name": "Tab #1"}
]"#;

#[test]
fn the_pane_list_is_reduced_to_terminal_panes() {
    let panes = terminal_panes(REAL_LISTING.as_bytes()).expect("the 0.46.1 shape parses");
    assert_eq!(
        panes,
        vec![
            TerminalPane { id: 0, held: false, command: None },
            TerminalPane {
                id: 1,
                held: true,
                command: Some(
                    "/usr/bin/ourio-hermes resume --session ses_1 --cwd /srv/test --profile default"
                        .to_owned()
                ),
            },
        ]
    );
    assert_eq!(held_own_panes(&panes, HELPER), vec![1]);
    assert_eq!(
        held_own_panes(&panes, "/usr/bin/another-helper"),
        Vec::<u64>::new()
    );

    // A pane of ours that already runs (not held) is left alone.
    let running = vec![TerminalPane {
        id: 9,
        held: false,
        command: panes.get(1).and_then(|p| p.command.clone()),
    }];
    assert!(held_own_panes(&running, HELPER).is_empty());
}

#[test]
fn output_that_is_not_a_pane_list_is_refused() {
    for bad in [
        "",
        "Session 'x' not found.",
        "{}",
        r#"{"panes": []}"#,
        r#"["a string"]"#,
        r#"[{"id": "one", "is_plugin": false, "is_held": true}]"#,
        r#"[{"is_plugin": false, "is_held": true, "terminal_command": "x"}]"#,
        r#"[{"id": 1, "is_held": true}]"#,
    ] {
        assert!(terminal_panes(bad.as_bytes()).is_none(), "{bad:?}");
    }
    assert_eq!(terminal_panes(b"[]"), Some(Vec::new()));
    // A missing or odd `is_held` or command means "not held, no command".
    let lenient =
        terminal_panes(br#"[{"id": 3, "is_plugin": false, "terminal_command": 5}]"#)
            .expect("parses");
    assert_eq!(
        lenient,
        vec![TerminalPane {
            id: 3,
            held: false,
            command: None
        }]
    );
}

// ---- resume ----

const HOME: &str = "/srv/home";
const DIR: &str = "/srv/my project";

fn env(pairs: &[(&str, &str)]) -> Env {
    let mut map: HashMap<String, String> = [
        ("HOME", HOME),
        ("ZELLIJ_SESSION_NAME", "restored"),
        ("ZELLIJ_PANE_ID", "4"),
    ]
    .iter()
    .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
    .collect();
    for (key, value) in pairs {
        map.insert((*key).to_owned(), (*value).to_owned());
    }
    Env::from_map(map)
}

fn full_args() -> ResumeArgs {
    ResumeArgs {
        session: Some("ses_1".to_owned()),
        cwd: Some(DIR.to_owned()),
        profile: Some("work".to_owned()),
        shell_only: false,
        notice: false,
    }
}

/// Everything exists except what a test names as missing.
fn planned(args: Option<&ResumeArgs>, env: &Env, missing: &[&str]) -> Plan {
    plan(args, env, &|path: &Path| {
        !missing.iter().any(|m| Path::new(m) == path)
    })
}

fn assert_plain(plan: &Plan, dir: &str, program: &str, notice: bool) {
    assert_eq!(plan.dir, PathBuf::from(dir));
    assert_eq!(plan.program, PathBuf::from(program));
    assert!(plan.args.is_empty(), "a plain shell has no arguments");
    assert!(plan.export.is_none(), "no resume variable");
    assert_eq!(plan.notice, notice);
    assert_eq!(plan.pane_root.as_deref(), Some("restored:4"));
}

#[test]
fn bash_resumes_through_its_first_prompt() {
    let plan = planned(Some(&full_args()), &env(&[("SHELL", "/usr/bin/bash")]), &[]);
    assert_eq!(plan.program, PathBuf::from("/usr/bin/bash"));
    assert!(
        plan.args.is_empty(),
        "bash is interactive because the pane is a terminal"
    );
    let export = plan.export.expect("the resume values are exported");
    assert_eq!(export.session.as_str(), "ses_1");
    assert_eq!(export.cwd, PathBuf::from(DIR));
    assert_eq!(export.profile.as_str(), "work");
    assert_eq!(plan.dir, PathBuf::from(DIR));
    assert!(!plan.notice && plan.fallback.is_none());
    assert_eq!(plan.pane_root.as_deref(), Some("restored:4"));
}

#[test]
fn fish_resumes_through_its_function_only_when_the_hook_file_exists() {
    let hook = "/srv/hooks/fish/vendor_conf.d/ourio-hermes.fish";
    let with_hook = env(&[
        ("SHELL", "/usr/bin/fish"),
        ("OURIO_HERMES_HOOK_DIR", "/srv/hooks"),
    ]);
    let plan = planned(Some(&full_args()), &with_hook, &[]);
    assert_eq!(plan.program, PathBuf::from("/usr/bin/fish"));
    assert_eq!(plan.args, ["-C", "__ourio_hermes_resume"]);
    assert!(plan.export.is_some() && !plan.notice);

    let missing_file = planned(Some(&full_args()), &with_hook, &[hook]);
    assert_plain(&missing_file, DIR, "/usr/bin/fish", true);
    assert_eq!(
        missing_file.fallback.map(|r| r.as_str()),
        Some("hook_missing")
    );

    let no_dir = planned(Some(&full_args()), &env(&[("SHELL", "/usr/bin/fish")]), &[]);
    assert_plain(&no_dir, DIR, "/usr/bin/fish", true);
    let relative = env(&[
        ("SHELL", "/usr/bin/fish"),
        ("OURIO_HERMES_HOOK_DIR", "hooks"),
    ]);
    assert_plain(
        &planned(Some(&full_args()), &relative, &[]),
        DIR,
        "/usr/bin/fish",
        true,
    );
}

#[test]
fn every_fallback_is_a_plain_shell_with_the_reason_recorded() {
    let bash = env(&[("SHELL", "/usr/bin/bash")]);

    let gone = planned(Some(&full_args()), &bash, &[DIR]);
    assert_plain(&gone, HOME, "/usr/bin/bash", true);
    assert_eq!(gone.fallback.map(|r| r.as_str()), Some("directory_gone"));

    let bad_id = ResumeArgs {
        session: Some("a b".to_owned()),
        ..full_args()
    };
    let plan = planned(Some(&bad_id), &bash, &[]);
    assert_plain(&plan, DIR, "/usr/bin/bash", true);
    assert_eq!(plan.fallback.map(|r| r.as_str()), Some("invalid_session"));

    let bad_dir = ResumeArgs {
        cwd: Some("../x".to_owned()),
        ..full_args()
    };
    let plan = planned(Some(&bad_dir), &bash, &[]);
    assert_plain(&plan, HOME, "/usr/bin/bash", true);
    assert_eq!(plan.fallback.map(|r| r.as_str()), Some("invalid_directory"));

    let unparsed = planned(None, &bash, &[]);
    assert_plain(&unparsed, HOME, "/usr/bin/bash", true);
    assert_eq!(
        unparsed.fallback.map(|r| r.as_str()),
        Some("invalid_arguments")
    );

    let zsh = planned(Some(&full_args()), &env(&[("SHELL", "/usr/bin/zsh")]), &[]);
    assert_plain(&zsh, DIR, "/usr/bin/zsh", true);
    assert_eq!(zsh.fallback.map(|r| r.as_str()), Some("unsupported_shell"));

    for shell in [None, Some("bash"), Some("")] {
        let env = match shell {
            Some(value) => env(&[("SHELL", value)]),
            None => env(&[]),
        };
        let plan = planned(Some(&full_args()), &env, &[]);
        assert_plain(&plan, DIR, "/bin/sh", true);
    }

    // Home itself is gone: the root directory always exists.
    let homeless = planned(Some(&full_args()), &bash, &[DIR, HOME]);
    assert_plain(&homeless, "/", "/usr/bin/bash", true);
}

#[test]
fn disabled_recovery_and_shell_only_are_silent_unless_a_notice_is_asked_for() {
    let off = env(&[("SHELL", "/usr/bin/bash"), ("OURIO_HERMES_DISABLE", "1")]);
    let plan = planned(Some(&full_args()), &off, &[]);
    assert_plain(&plan, DIR, "/usr/bin/bash", false);

    let bash = env(&[
        ("SHELL", "/usr/bin/fish"),
        ("OURIO_HERMES_HOOK_DIR", "/srv/hooks"),
    ]);
    let shell_only = ResumeArgs {
        session: None,
        profile: None,
        shell_only: true,
        ..full_args()
    };
    let plan = planned(Some(&shell_only), &bash, &[]);
    assert_plain(&plan, DIR, "/usr/bin/fish", false);
    assert!(plan.fallback.is_none());

    let with_notice = ResumeArgs {
        notice: true,
        ..shell_only.clone()
    };
    assert_plain(
        &planned(Some(&with_notice), &bash, &[]),
        DIR,
        "/usr/bin/fish",
        true,
    );

    // A shell-only pane whose directory is gone opens in home, silently.
    assert_plain(
        &planned(Some(&shell_only), &bash, &[DIR]),
        HOME,
        "/usr/bin/fish",
        false,
    );

    // Session values given together with --shell-only are ignored.
    let both = ResumeArgs {
        shell_only: true,
        ..full_args()
    };
    assert_plain(
        &planned(Some(&both), &bash, &[]),
        DIR,
        "/usr/bin/fish",
        false,
    );
}

#[test]
fn outside_zellij_there_is_no_pane_root() {
    let outside = Env::from_map(
        [("HOME", HOME), ("SHELL", "/usr/bin/bash")]
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect(),
    );
    let plan = planned(Some(&full_args()), &outside, &[]);
    assert!(plan.pane_root.is_none());
    assert!(plan.export.is_some(), "the session still resumes");
}
