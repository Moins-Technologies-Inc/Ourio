//! OUR-037 Slice A, fix round 1 (S1, E615): serde-derived structs also
//! deserialize from arrays (positional fields). No positional form is accepted
//! anywhere in `settings.toml`, and a `sync_token` reached through one never
//! loads and never leaks.

mod common;

use common::{FAKE_TOKEN, ScratchConfig, assert_no_token};
use ourio_settings_adapter::{
    OurioSettings, SettingsError, SettingsStore, parse_patch_toml, sanitize_parse_error,
};

/// Loads `body` through every read entry point and returns the `load` error.
fn rejected(body: &str) -> SettingsError {
    let cfg = ScratchConfig::new("positional");
    cfg.write("settings.toml", body.as_bytes());
    let store = SettingsStore::new(cfg.ourio_dir());
    let load = store.load();
    let reload = store.reload(&OurioSettings::default());
    let layers = store.load_layers(None);
    assert!(
        load.is_err(),
        "load must reject: {}",
        body.replace(FAKE_TOKEN, "<token>")
    );
    assert!(reload.is_err(), "reload must reject");
    assert!(layers.is_err(), "load_layers must reject");
    for err in [
        reload.expect_err("checked"),
        layers.map(|_| ()).expect_err("checked"),
    ] {
        assert_no_token(&err);
        assert!(!sanitize_parse_error(&err).contains("CANARY"));
    }
    let err = load.expect_err("checked");
    assert_no_token(&err);
    assert!(!sanitize_parse_error(&err).contains("CANARY"));
    err
}

fn assert_parse_error(body: &str) {
    let err = rejected(body);
    assert!(
        matches!(err, SettingsError::FileParse { .. }),
        "expected a parse error, got {err:?}"
    );
    assert_eq!(err.code(), "settings_parse");
}

#[test]
fn sync_token_reached_through_an_array_spelling_is_forbidden() {
    for body in [
        format!("terminal = [ {{ atuin = {{ sync_token = \"{FAKE_TOKEN}\" }} }} ]\n"),
        format!(
            "[terminal]\nourio = [ {{}}, {{}}, {{}}, {{ sync_token = \"{FAKE_TOKEN}\" }} ]\n"
        ),
        format!(
            "terminal = [ [ {{}}, {{}}, {{}}, {{ sync_token = \"{FAKE_TOKEN}\" }} ] ]\n"
        ),
        format!("[[terminal]]\n[terminal.ourio.atuin]\nsync_token = \"{FAKE_TOKEN}\"\n"),
    ] {
        let err = rejected(&body);
        assert_eq!(
            err.code(),
            "atuin_sync_token_file_forbidden",
            "a file naming sync_token is refused as a credential file"
        );
        match &err {
            SettingsError::Validation(diags) => {
                assert_eq!(diags.len(), 1);
                assert_eq!(diags[0].key, "terminal.ourio.atuin.sync_token");
            }
            other => panic!("expected Validation, got {other:?}"),
        }
    }
}

#[test]
fn fully_positional_atuin_section_with_a_token_is_a_parse_error() {
    // 13 fields in declaration order; the last one is sync_token.
    assert_parse_error(&format!(
        "[terminal.ourio]\natuin = [true, true, false, false, true, true, \"workspace\", true, false, false, \"https://sync.invalid\", \"sqlite\", \"{FAKE_TOKEN}\"]\n"
    ));
    assert_parse_error(&format!(
        "terminal = [ [ {{}}, {{}}, {{}}, [true, true, false, false, true, true, \"workspace\", true, false, false, \"https://sync.invalid\", \"sqlite\", \"{FAKE_TOKEN}\"] ] ]\n"
    ));
}

#[test]
fn positional_form_of_another_section_is_a_parse_error() {
    assert_parse_error("[terminal.ourio]\nui = [\"right\", 500]\n");
    assert_parse_error(
        "[terminal.ourio]\nzellij = [\"managed\", \"dev\", true, true, \"native\", true, true, true]\n",
    );
    assert_parse_error("[terminal.ourio]\nlinks = [false, true, 256]\n");
}

#[test]
fn every_section_and_both_namespaces_refuse_an_array() {
    for section in [
        "stack",
        "ui",
        "zellij",
        "atuin",
        "automation",
        "ourowarden",
        "recording",
        "links",
    ] {
        assert_parse_error(&format!("[terminal.ourio]\n{section} = []\n"));
        assert_parse_error(&format!("[terminal.ourio]\n{section} = [{{}}]\n"));
        assert_parse_error(&format!("[[terminal.ourio.{section}]]\n"));
    }
    assert_parse_error("terminal = []\n");
    assert_parse_error("terminal = [{}]\n");
    assert_parse_error("[terminal]\nourio = []\n");
    assert_parse_error("[terminal]\nourio = [{}]\n");
    assert_parse_error("[[terminal]]\n[terminal.ourio.ui]\nsidebar_width_px = 300\n");
    assert_parse_error(
        "[[terminal.ourio]]\n[terminal.ourio.ui]\nsidebar_width_px = 300\n",
    );
}

#[test]
fn parse_patch_toml_refuses_positional_forms_too() {
    for body in [
        "terminal = [ { ui = { sidebar_width_px = 300 } } ]\n",
        "[terminal.ourio]\nui = [\"right\", 500]\n",
        "[terminal.ourio]\nrecording = [true]\n",
    ] {
        assert!(parse_patch_toml(body).is_err(), "{body}");
    }
}

#[test]
fn table_forms_still_load() {
    let cfg = ScratchConfig::new("tables");
    cfg.write(
        "settings.toml",
        b"terminal = { ourio = { ui = { sidebar_width_px = 300 } } }\n",
    );
    let loaded = SettingsStore::new(cfg.ourio_dir())
        .load()
        .expect("inline tables load");
    assert_eq!(loaded.settings.terminal.ourio.ui.sidebar_width_px, 300);

    cfg.write(
        "settings.toml",
        b"[terminal.ourio.ui]\nenabled_widgets = [\"clock\"]\n",
    );
    // An array is still the value of a list-typed key.
    let result = SettingsStore::new(cfg.ourio_dir()).load();
    assert!(
        !matches!(result, Err(SettingsError::FileParse { .. })),
        "a list value is not a positional form: {result:?}"
    );
}
