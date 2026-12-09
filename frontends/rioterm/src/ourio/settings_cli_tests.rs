//! Unit and grammar tests for `ourio settings` CLI (OUR-037 Slice B).

use std::os::unix::fs::{symlink, PermissionsExt};

use clap::Parser;
use ourio_host::ourio_settings_adapter::SettingsStore;

use crate::cli::Cli;
use crate::ourio::settings_cli::{
    execute, OurioSubcommand, SettingsArgs, SettingsCommand,
};
use crate::ourio::test_support::ScratchConfig;

fn run_cli(store: &SettingsStore, args: &[&str]) -> (i32, String, String) {
    let mut argv = vec!["ourio", "settings"];
    argv.extend_from_slice(args);
    let cli = Cli::try_parse_from(argv).expect("parse ourio settings");
    let Some(OurioSubcommand::Settings(settings_args)) = cli.subcommand else {
        panic!("expected OurioSubcommand::Settings");
    };
    let mut out = Vec::new();
    let mut err = Vec::new();
    let code = execute(store, settings_args, &mut out, &mut err);
    (
        code,
        String::from_utf8(out).expect("utf8 stdout"),
        String::from_utf8(err).expect("utf8 stderr"),
    )
}

#[test]
fn cli_grammar_preserves_rio_launch_and_rejects_plain_with_settings() {
    // `-e settings` must remain a Rio launch executing `settings`.
    let e_settings =
        Cli::try_parse_from(["ourio", "-e", "settings"]).expect("-e settings");
    assert!(e_settings.subcommand.is_none());
    assert_eq!(
        e_settings.window_options.terminal_options.command,
        vec!["settings"]
    );

    // `-e sh -c settings` must remain a Rio launch.
    let e_sh = Cli::try_parse_from(["ourio", "-e", "sh", "-c", "settings"])
        .expect("-e sh -c settings");
    assert!(e_sh.subcommand.is_none());
    assert_eq!(
        e_sh.window_options.terminal_options.command,
        vec!["sh", "-c", "settings"]
    );

    // `--working-dir /tmp` must remain a Rio launch.
    let wd =
        Cli::try_parse_from(["ourio", "--working-dir", "/tmp"]).expect("--working-dir");
    assert!(wd.subcommand.is_none());
    assert_eq!(
        wd.window_options.terminal_options.working_dir.as_deref(),
        Some("/tmp")
    );

    // `ourio --plain settings` and `ourio --plain settings get ...` must be rejected
    // by clap with exit code 2.
    let err = Cli::try_parse_from(["ourio", "--plain", "settings"])
        .expect_err("--plain settings must fail");
    assert_eq!(err.exit_code(), 2);
    let err_full = Cli::try_parse_from([
        "ourio",
        "--plain",
        "settings",
        "get",
        "terminal.ourio.ui.sidebar_width_px",
    ])
    .expect_err("--plain settings get must fail");
    assert_eq!(err_full.exit_code(), 2);

    // `ourio settings get ...` parses into SettingsArgs.
    let parsed = Cli::try_parse_from([
        "ourio",
        "settings",
        "get",
        "terminal.ourio.ui.sidebar_width_px",
    ])
    .expect("settings get");
    assert_eq!(
        parsed.subcommand,
        Some(OurioSubcommand::Settings(SettingsArgs {
            command: Some(SettingsCommand::Get {
                key: "terminal.ourio.ui.sidebar_width_px".to_owned(),
                json: false,
            })
        }))
    );

    // `ourio settings tui` parses into SettingsCommand::Tui.
    let parsed_tui =
        Cli::try_parse_from(["ourio", "settings", "tui"]).expect("settings tui");
    assert_eq!(
        parsed_tui.subcommand,
        Some(OurioSubcommand::Settings(SettingsArgs {
            command: Some(SettingsCommand::Tui)
        }))
    );

    // Bare `ourio settings` parses into SettingsArgs { command: None }.
    let parsed_bare = Cli::try_parse_from(["ourio", "settings"]).expect("bare settings");
    assert_eq!(
        parsed_bare.subcommand,
        Some(OurioSubcommand::Settings(SettingsArgs { command: None }))
    );

    // `ourio --plain settings tui` must be rejected by clap with exit code 2.
    let err_plain_tui = Cli::try_parse_from(["ourio", "--plain", "settings", "tui"])
        .expect_err("--plain settings tui must fail");
    assert_eq!(err_plain_tui.exit_code(), 2);

    // Non-interactive `execute()` on `tui` and bare `settings` exits 2.
    let tmp = ScratchConfig::new("cli-tui-non-tty");
    let store = SettingsStore::new(tmp.root().join("ourio"));
    let (tui_code, _tui_out, tui_err) = run_cli(&store, &["tui"]);
    assert_eq!(tui_code, 2);
    assert!(tui_err.contains("settings_tui_requires_tty"));
    let (bare_code, _bare_out, bare_err) = run_cli(&store, &[]);
    assert_eq!(bare_code, 2);
    assert!(bare_err.contains("Usage: ourio settings"));
}

#[test]
fn all_six_subcommands_text_and_json_work_and_exit_zero() {
    let tmp = ScratchConfig::new("cli-six");
    let store = SettingsStore::new(tmp.root().join("ourio"));

    // get default
    let (code, out, err) =
        run_cli(&store, &["get", "terminal.ourio.ui.sidebar_width_px"]);
    assert_eq!(code, 0, "stderr: {err}");
    assert_eq!(out.trim(), "220");

    // set
    let (code, out, err) = run_cli(
        &store,
        &["set", "terminal.ourio.ui.sidebar_width_px", "320", "--json"],
    );
    assert_eq!(code, 0, "stderr: {err}");
    let val: serde_json::Value = serde_json::from_str(&out).expect("json");
    assert_eq!(val["wrote"], true);

    // get json
    let (code, out, err) = run_cli(
        &store,
        &["get", "terminal.ourio.ui.sidebar_width_px", "--json"],
    );
    assert_eq!(code, 0, "stderr: {err}");
    let val: serde_json::Value = serde_json::from_str(&out).expect("json");
    assert_eq!(val["value"], 320);

    // explain json
    let (code, out, err) = run_cli(
        &store,
        &["explain", "terminal.ourio.ui.sidebar_width_px", "--json"],
    );
    assert_eq!(code, 0, "stderr: {err}");
    let val: serde_json::Value = serde_json::from_str(&out).expect("json");
    assert_eq!(val["winning_layer"], "user");

    // validate
    let (code, out, err) = run_cli(&store, &["validate", "--json"]);
    assert_eq!(code, 0, "stderr: {err}");
    let val: serde_json::Value = serde_json::from_str(&out).expect("json");
    assert_eq!(val["valid"], true);

    // list --section ui --json
    let (code, out, err) = run_cli(&store, &["list", "--section", "ui", "--json"]);
    assert_eq!(code, 0, "stderr: {err}");
    let val: serde_json::Value = serde_json::from_str(&out).expect("json");
    assert_eq!(val.as_array().expect("array").len(), 10);

    // unset
    let (code, _out, err) =
        run_cli(&store, &["unset", "terminal.ourio.ui.sidebar_width_px"]);
    assert_eq!(code, 0, "stderr: {err}");
    let (code, out, _) = run_cli(&store, &["get", "terminal.ourio.ui.sidebar_width_px"]);
    assert_eq!(code, 0);
    assert_eq!(out.trim(), "220");
}

#[test]
fn exit_code_matrix_and_redaction_across_subcommands() {
    let tmp = ScratchConfig::new("cli-codes");
    let ourio = tmp.root().join("ourio");
    let store = SettingsStore::new(&ourio);

    // Exit 2: unknown key
    let (code, _, _) = run_cli(&store, &["get", "terminal.ourio.ui.nope"]);
    assert_eq!(code, 2);

    // Exit 2: forbidden sync_token
    let (code, _, err) = run_cli(
        &store,
        &[
            "set",
            "terminal.ourio.atuin.sync_token",
            "secret-abc-123",
            "--confirm-elevated",
        ],
    );
    assert_eq!(code, 2);
    assert!(!err.contains("secret-abc-123"));

    // Exit 2: unconfirmed elevated key
    let (code, _, _) =
        run_cli(&store, &["set", "terminal.ourio.zellij.osc52_read", "true"]);
    assert_eq!(code, 2);

    // Exit 0 with --confirm-elevated and SecurityNotice on stderr
    let (code, _, err) = run_cli(
        &store,
        &[
            "set",
            "terminal.ourio.zellij.osc52_read",
            "true",
            "--confirm-elevated",
        ],
    );
    assert_eq!(code, 0, "stderr: {err}");
    assert!(err.contains("zellij_osc52_read_elevated"), "stderr: {err}");

    // Personal home path redaction in get/explain/list text and --json
    let personal_shell = ["/", "home", "/alice/bin/fish"].concat();
    let (code, _, err) = run_cli(
        &store,
        &["set", "terminal.ourio.stack.shell", &personal_shell],
    );
    assert_eq!(code, 0, "stderr: {err}");

    for args in [
        &["get", "terminal.ourio.stack.shell"][..],
        &["get", "terminal.ourio.stack.shell", "--json"],
        &["explain", "terminal.ourio.stack.shell"],
        &["explain", "terminal.ourio.stack.shell", "--json"],
        &["list", "--section", "stack"],
        &["list", "--section", "stack", "--json"],
    ] {
        let (code, out, err) = run_cli(&store, args);
        assert_eq!(code, 0, "args {args:?} stderr: {err}");
        assert!(
            !out.contains("alice"),
            "leaked home user in {args:?}: {out}"
        );
        assert!(
            out.contains("~/bin/fish"),
            "missing redacted path in {args:?}: {out}"
        );
    }

    // Raw TOML parse error redaction on validate
    std::fs::write(
        store.path(),
        "[terminal.ourio.ui]\nsidebar_width_px = \"SECRET_VAL\"\n",
    )
    .expect("write bad toml");
    let (code, out, err) = run_cli(&store, &["validate", "--json"]);
    assert_eq!(code, 2);
    assert!(!out.contains("SECRET_VAL"), "leaked parse snippet: {out}");
    assert!(!err.contains("SECRET_VAL"), "leaked parse snippet: {err}");

    // Exit 1: symlinked directory
    let real_dir = tmp.root().join("real");
    let link_dir = tmp.root().join("link");
    std::fs::create_dir(&real_dir).expect("mkdir");
    std::fs::set_permissions(&real_dir, std::fs::Permissions::from_mode(0o700))
        .expect("chmod");
    symlink(&real_dir, &link_dir).expect("symlink");
    let (code, _, _) = run_cli(
        &SettingsStore::new(&link_dir),
        &["get", "terminal.ourio.ui.sidebar_width_px"],
    );
    assert_eq!(code, 1);
}

#[test]
fn unknown_key_with_personal_path_and_secret_is_never_echoed() {
    let tmp = ScratchConfig::new("cli-unknown-redact");
    let store = SettingsStore::new(tmp.root().join("ourio"));
    let bad_key = ["/", "home", "/alice/SECRET_UNKNOWN_KEY"].concat();

    let cases: [&[&str]; 8] = [
        &["get", &bad_key],
        &["get", &bad_key, "--json"],
        &["explain", &bad_key],
        &["explain", &bad_key, "--json"],
        &["set", &bad_key, "123"],
        &["set", &bad_key, "123", "--json"],
        &["unset", &bad_key],
        &["unset", &bad_key, "--json"],
    ];

    for args in cases {
        let (code, out, err) = run_cli(&store, args);
        assert_eq!(code, 2, "args {args:?}: out={out:?} err={err:?}");
        assert!(
            !out.contains("SECRET_UNKNOWN_KEY"),
            "stdout leaked unknown key in {args:?}: {out}"
        );
        assert!(
            !err.contains("SECRET_UNKNOWN_KEY"),
            "stderr leaked unknown key in {args:?}: {err}"
        );
        assert!(
            !out.contains("alice"),
            "stdout leaked home path in {args:?}: {out}"
        );
        assert!(
            !err.contains("alice"),
            "stderr leaked home path in {args:?}: {err}"
        );
    }
}
