//! OUR-037 Slice A: `SettingsStore` loading, layering and reload outcomes.

mod common;

use common::ScratchConfig;
use ourio_settings_adapter::{
    ApplyScope, ConfigLayer, LayerKind, OurioSettings, SettingValue, SettingsError,
    SettingsStore, SidebarPosition, StackMode, explain, parse_patch_toml, resolve_layers,
};

const STACK_MODE: &str = "terminal.ourio.stack.mode";

fn user_layers(chain: &[ourio_settings_adapter::LayerContribution]) -> usize {
    chain.iter().filter(|c| c.layer == LayerKind::User).count()
}

#[test]
fn neither_file_resolves_to_builtin_defaults() {
    let cfg = ScratchConfig::new("none");
    let store = SettingsStore::new(cfg.ourio_dir());
    let layers = store
        .load_layers(None)
        .expect("missing directory is not an error");
    assert!(layers.is_empty());
    let exp = explain(&layers, STACK_MODE).expect("known key");
    assert_eq!(exp.winning_layer, LayerKind::BuiltinDefault);

    let loaded = store.load().expect("load defaults");
    assert_eq!(loaded.settings, OurioSettings::default());
    assert!(!loaded.file_present);
    assert!(loaded.changed.is_empty());
}

#[test]
fn fresh_install_after_first_launch_explains_stack_toml_as_user_layer() {
    let cfg = ScratchConfig::new("fresh");
    cfg.write("stack.toml", b"[stack]\nmode = \"default\"\n");
    let store = SettingsStore::new(cfg.ourio_dir());
    let layers = store.load_layers(None).expect("layers");
    let exp = explain(&layers, STACK_MODE).expect("known key");
    assert_eq!(exp.winning_layer, LayerKind::User);
    assert_eq!(
        exp.effective_value,
        SettingValue::String("default".to_owned())
    );
    assert_eq!(user_layers(&exp.overridden_chain), 1);
    assert_eq!(exp.overridden_chain[1].source, "stack.toml");
}

#[test]
fn stack_toml_plain_applies_when_settings_toml_is_absent_or_silent_on_mode() {
    let cfg = ScratchConfig::new("stackplain");
    cfg.write("stack.toml", b"[stack]\nmode = \"plain\"\n");
    let store = SettingsStore::new(cfg.ourio_dir());
    assert_eq!(
        store
            .load()
            .expect("load")
            .settings
            .terminal
            .ourio
            .stack
            .mode,
        StackMode::Plain
    );

    cfg.write(
        "settings.toml",
        b"[terminal.ourio.ui]\nsidebar_width_px = 300\n",
    );
    let loaded = store.load().expect("load with silent settings.toml");
    assert_eq!(loaded.settings.terminal.ourio.stack.mode, StackMode::Plain);
    assert_eq!(loaded.settings.terminal.ourio.ui.sidebar_width_px, 300);
    assert!(loaded.file_present);
}

#[test]
fn settings_toml_mode_wins_over_stack_toml_and_chain_stays_single_tier() {
    let cfg = ScratchConfig::new("both");
    cfg.write("stack.toml", b"[stack]\nmode = \"plain\"\n");
    cfg.write(
        "settings.toml",
        b"[terminal.ourio.stack]\nmode = \"default\"\n",
    );
    let store = SettingsStore::new(cfg.ourio_dir());
    let layers = store.load_layers(None).expect("layers");
    assert_eq!(
        resolve_layers(&layers).terminal.ourio.stack.mode,
        StackMode::Default
    );
    let exp = explain(&layers, STACK_MODE).expect("known key");
    assert_eq!(exp.winning_layer, LayerKind::User);
    assert_eq!(user_layers(&exp.overridden_chain), 1);
    assert_eq!(exp.overridden_chain[1].source, "settings.toml");
    assert_eq!(
        layers.iter().filter(|l| l.kind == LayerKind::User).count(),
        1,
        "at most one user layer when settings.toml sets the mode"
    );

    // The reverse: settings.toml says plain, stack.toml says default.
    cfg.write("stack.toml", b"[stack]\nmode = \"default\"\n");
    cfg.write(
        "settings.toml",
        b"[terminal.ourio.stack]\nmode = \"plain\"\n",
    );
    assert_eq!(
        store
            .load()
            .expect("load")
            .settings
            .terminal
            .ourio
            .stack
            .mode,
        StackMode::Plain
    );
}

#[test]
fn cli_override_layer_wins_over_both_files() {
    let cfg = ScratchConfig::new("cli");
    cfg.write(
        "settings.toml",
        b"[terminal.ourio.ui]\nsidebar_width_px = 300\n",
    );
    let store = SettingsStore::new(cfg.ourio_dir());
    let patch =
        parse_patch_toml("[terminal.ourio.ui]\nsidebar_width_px = 500\n").expect("patch");
    let layers = store
        .load_layers(Some(ConfigLayer::new(LayerKind::CliOverride, "cli", patch)))
        .expect("layers");
    assert_eq!(
        resolve_layers(&layers).terminal.ourio.ui.sidebar_width_px,
        500
    );
}

#[test]
fn malformed_stack_toml_is_ignored_without_failing_the_load() {
    let cfg = ScratchConfig::new("badstack");
    cfg.write("stack.toml", b"[stack\nmode = ");
    cfg.write(
        "settings.toml",
        b"[terminal.ourio.ui]\nsidebar_width_px = 300\n",
    );
    let store = SettingsStore::new(cfg.ourio_dir());
    let loaded = store
        .load()
        .expect("malformed stack.toml keeps existing recovery");
    assert_eq!(
        loaded.settings.terminal.ourio.stack.mode,
        StackMode::Default
    );
    assert_eq!(loaded.settings.terminal.ourio.ui.sidebar_width_px, 300);
    assert!(store.stack_fallback_layer().expect("no error").is_none());
}

#[test]
fn stack_toml_is_never_rewritten_or_deleted() {
    let cfg = ScratchConfig::new("untouched");
    let body = b"# my comment\n[stack]\nmode = \"plain\"\n";
    let stack = cfg.write("stack.toml", body);
    cfg.write(
        "settings.toml",
        b"[terminal.ourio.stack]\nmode = \"default\"\n",
    );
    let before = std::fs::metadata(&stack)
        .expect("meta")
        .modified()
        .expect("mtime");
    let store = SettingsStore::new(cfg.ourio_dir());
    let _ = store.load().expect("load");
    let _ = store.reload(&OurioSettings::default()).expect("reload");
    assert_eq!(std::fs::read(&stack).expect("read back"), body);
    assert_eq!(
        std::fs::metadata(&stack)
            .expect("meta")
            .modified()
            .expect("mtime"),
        before
    );
    let mut names: Vec<String> = std::fs::read_dir(cfg.ourio_dir())
        .expect("list")
        .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(
        names,
        vec!["settings.toml", "stack.toml"],
        "no file is created"
    );
}

#[test]
fn reload_reports_changes_scopes_and_restart_keys() {
    let cfg = ScratchConfig::new("reload");
    cfg.write(
        "settings.toml",
        b"[terminal.ourio.ui]\nsidebar_position = \"right\"\nsidebar_width_px = 400\n\n[terminal.ourio.zellij]\ndefault_layout = \"dev\"\n",
    );
    let store = SettingsStore::new(cfg.ourio_dir());
    let outcome = store
        .reload(&OurioSettings::default())
        .expect("valid reload");
    assert_eq!(
        outcome.settings.terminal.ourio.ui.sidebar_position,
        SidebarPosition::Right
    );
    let keys: Vec<&str> = outcome.changed.iter().map(|c| c.key.as_str()).collect();
    assert_eq!(
        keys,
        vec![
            "terminal.ourio.ui.sidebar_position",
            "terminal.ourio.ui.sidebar_width_px",
            "terminal.ourio.zellij.default_layout"
        ]
    );
    assert_eq!(outcome.changed[0].apply_scope, ApplyScope::Live);
    assert_eq!(
        outcome.restart_required_keys,
        vec!["terminal.ourio.zellij.default_layout".to_owned()]
    );
    assert!(outcome.file_present);
}

#[test]
fn deleted_file_reload_reverts_to_defaults() {
    let cfg = ScratchConfig::new("deleted");
    let path = cfg.write(
        "settings.toml",
        b"[terminal.ourio.ui]\nsidebar_width_px = 400\n",
    );
    let store = SettingsStore::new(cfg.ourio_dir());
    let first = store.load().expect("load");
    assert_eq!(first.settings.terminal.ourio.ui.sidebar_width_px, 400);

    std::fs::remove_file(&path).expect("delete settings.toml");
    let outcome = store
        .reload(&first.settings)
        .expect("missing file is not an error");
    assert_eq!(outcome.settings, OurioSettings::default());
    assert!(!outcome.file_present);
    assert_eq!(outcome.changed.len(), 1);
    assert_eq!(outcome.changed[0].key, "terminal.ourio.ui.sidebar_width_px");
}

#[test]
fn invalid_content_is_an_error_so_the_caller_keeps_previous_settings() {
    let cfg = ScratchConfig::new("invalid");
    let store = SettingsStore::new(cfg.ourio_dir());
    let previous = OurioSettings::default();

    cfg.write("settings.toml", b"[terminal.ourio.ui\nsidebar_width_px = ");
    let err = store.reload(&previous).expect_err("truncated TOML");
    assert!(matches!(err, SettingsError::FileParse { .. }), "{err:?}");
    assert_eq!(err.code(), "settings_parse");

    cfg.write("settings.toml", b"[terminal.ourio.ui]\nno_such_key = 1\n");
    let err = store.reload(&previous).expect_err("unknown key");
    assert!(
        matches!(err, SettingsError::FileParse { line: 2, .. }),
        "{err:?}"
    );

    cfg.write(
        "settings.toml",
        b"[terminal.ourio.ui]\nsidebar_width_px = 9999\n",
    );
    let err = store.reload(&previous).expect_err("out of range");
    assert_eq!(err.code(), "ui_sidebar_width_out_of_range");

    // A later valid save recovers.
    cfg.write(
        "settings.toml",
        b"[terminal.ourio.ui]\nsidebar_width_px = 320\n",
    );
    let outcome = store.reload(&previous).expect("recovered");
    assert_eq!(outcome.settings.terminal.ourio.ui.sidebar_width_px, 320);
}

#[test]
fn plain_escape_hatch_false_loads_with_a_warning() {
    let cfg = ScratchConfig::new("hatch");
    cfg.write(
        "settings.toml",
        b"[terminal.ourio.stack]\nplain_escape_hatch = false\n",
    );
    let store = SettingsStore::new(cfg.ourio_dir());
    let loaded = store.load().expect("E616: validates");
    assert!(
        loaded
            .diagnostics
            .iter()
            .any(|d| d.code == "stack_plain_escape_hatch_ignored")
    );
    assert_eq!(
        loaded.settings.terminal.ourio.stack.mode,
        StackMode::Default
    );
}

#[test]
fn elevated_keys_moved_off_default_are_reported_by_name() {
    let cfg = ScratchConfig::new("elevated");
    cfg.write(
        "settings.toml",
        b"[terminal.ourio.zellij]\nosc52_read = true\ntrust_osc7 = false\n\n[terminal.ourio.atuin]\nsecrets_filter = false\n",
    );
    let store = SettingsStore::new(cfg.ourio_dir());
    let first = store.load().expect("load");
    assert_eq!(
        first.elevated_off_default_keys,
        vec![
            "terminal.ourio.atuin.secrets_filter".to_owned(),
            "terminal.ourio.zellij.osc52_read".to_owned(),
        ],
        "trust_osc7 changed too but is not an elevated key"
    );

    // Unchanged elevated keys are not reported again.
    let again = store.reload(&first.settings).expect("reload");
    assert!(again.elevated_off_default_keys.is_empty());

    // An elevated key returning to its safe default is a change, not a report.
    cfg.write(
        "settings.toml",
        b"[terminal.ourio.atuin]\nsecrets_filter = false\n",
    );
    let back = store.reload(&first.settings).expect("reload");
    assert_eq!(back.changed.len(), 2);
    assert!(back.elevated_off_default_keys.is_empty());
}
