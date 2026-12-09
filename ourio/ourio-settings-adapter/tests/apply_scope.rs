//! OUR-037 Slice A: `ApplyScope` for all 52 keys, and the E616 warning.

use ourio_settings_adapter::{
    ApplyScope, DiagnosticSeverity, OurioSettings, diff_settings, schema, validate,
    validate_toml,
};

const NEXT_WINDOW: &[&str] = &["stack.shell", "ui.quake_dropdown"];

const NEXT_SESSION: &[&str] = &[
    "stack.mode",
    "stack.plain_escape_hatch",
    "stack.migrate_existing",
    "zellij.mode",
    "zellij.default_layout",
    "zellij.serialize_pane_viewport",
    "zellij.offscreen_client_non_clamping",
    "zellij.render_mode",
    "zellij.native_plugin_bridge",
    "atuin.enabled",
    "atuin.auto_sync",
    "atuin.update_check",
    "atuin.disable_up_arrow",
    "atuin.output_enabled",
    "atuin.threads_enabled",
    "atuin.query_backend",
    // Q6: stored only until it is wired with a confirmation path.
    "atuin.secrets_filter",
    "automation.enabled",
    "automation.allow_control",
    "automation.max_frame_bytes",
    "automation.max_connections",
    "ourowarden.ipc_enabled",
];

fn expected_scope(key: &str) -> ApplyScope {
    let short = key.strip_prefix("terminal.ourio.").unwrap_or(key);
    if NEXT_WINDOW.contains(&short) {
        ApplyScope::NextWindow
    } else if NEXT_SESSION.contains(&short) {
        ApplyScope::NextSession
    } else {
        ApplyScope::Live
    }
}

#[test]
fn every_one_of_the_52_keys_has_the_planned_apply_scope() {
    let exported = schema();
    assert_eq!(exported.settings.len(), 52, "plan table lists 52 keys");
    let mut live = 0usize;
    for descriptor in &exported.settings {
        assert_eq!(
            descriptor.apply_scope,
            expected_scope(&descriptor.key),
            "apply scope of {}",
            descriptor.key
        );
        assert_eq!(
            descriptor.requires_restart,
            descriptor.apply_scope != ApplyScope::Live,
            "requires_restart must be derived from apply_scope for {}",
            descriptor.key
        );
        if descriptor.apply_scope == ApplyScope::Live {
            live += 1;
        }
    }
    assert_eq!(live, 52 - NEXT_WINDOW.len() - NEXT_SESSION.len());
    for short in NEXT_WINDOW.iter().chain(NEXT_SESSION) {
        let key = format!("terminal.ourio.{short}");
        assert!(
            exported.settings.iter().any(|d| d.key == key),
            "expected key {key} is in the schema"
        );
    }
}

#[test]
fn diff_settings_reports_scope_per_changed_key() {
    let old = OurioSettings::default();
    let mut new = old.clone();
    new.terminal.ourio.ui.sidebar_width_px = 300;
    new.terminal.ourio.atuin.auto_sync = false;
    new.terminal.ourio.atuin.disable_up_arrow = false;

    let changes = diff_settings(&old, &new);
    let keys: Vec<&str> = changes.iter().map(|c| c.key.as_str()).collect();
    assert_eq!(
        keys,
        vec![
            "terminal.ourio.atuin.disable_up_arrow",
            "terminal.ourio.ui.sidebar_width_px"
        ]
    );
    assert_eq!(changes[0].apply_scope, ApplyScope::NextSession);
    assert!(changes[0].requires_restart);
    assert_eq!(changes[1].apply_scope, ApplyScope::Live);
    assert!(!changes[1].requires_restart);
    assert!(diff_settings(&old, &old).is_empty());
}

#[test]
fn plain_escape_hatch_false_validates_with_a_warning_only() {
    let (settings, diagnostics) =
        validate_toml("[terminal.ourio.stack]\nplain_escape_hatch = false\n")
            .expect("E616: the value false must still validate");
    assert!(!settings.terminal.ourio.stack.plain_escape_hatch);
    let warning = diagnostics
        .iter()
        .find(|d| d.code == "stack_plain_escape_hatch_ignored")
        .expect("E616 warning present");
    assert_eq!(warning.severity, DiagnosticSeverity::Warning);
    assert_eq!(warning.key, "terminal.ourio.stack.plain_escape_hatch");
    assert!(warning.message.contains("--plain"));
}

#[test]
fn plain_escape_hatch_true_raises_no_warning() {
    let diagnostics = validate(&OurioSettings::default()).expect("defaults validate");
    assert!(
        diagnostics
            .iter()
            .all(|d| d.code != "stack_plain_escape_hatch_ignored")
    );
}

#[test]
fn elevated_keys_off_default_reports_the_current_state_by_name() {
    use ourio_settings_adapter::elevated_keys_off_default;

    let mut settings = OurioSettings::default();
    assert!(elevated_keys_off_default(&settings).is_empty());

    settings.terminal.ourio.zellij.osc52_read = true;
    settings.terminal.ourio.atuin.secrets_filter = false;
    settings.terminal.ourio.ui.sidebar_width_px = 300;
    settings.terminal.ourio.zellij.trust_osc7 = false;
    assert_eq!(
        elevated_keys_off_default(&settings),
        vec![
            "terminal.ourio.atuin.secrets_filter".to_owned(),
            "terminal.ourio.zellij.osc52_read".to_owned(),
        ],
        "only elevated keys, sorted, names only"
    );

    settings.terminal.ourio.zellij.osc52_read = false;
    assert_eq!(
        elevated_keys_off_default(&settings),
        vec!["terminal.ourio.atuin.secrets_filter".to_owned()]
    );
}

#[test]
fn secrets_filter_is_stored_for_the_next_session_and_still_elevated() {
    use ourio_settings_adapter::{SecurityImpact, descriptor_for};

    let descriptor =
        descriptor_for("terminal.ourio.atuin.secrets_filter").expect("known key");
    assert_eq!(descriptor.apply_scope, ApplyScope::NextSession);
    assert!(descriptor.requires_restart);
    assert_eq!(descriptor.security_impact, SecurityImpact::Elevated);
}

#[test]
fn the_default_sidebar_width_is_220_in_the_model_and_the_schema() {
    use ourio_settings_adapter::{SettingValue, descriptor_for};

    assert_eq!(
        OurioSettings::default().terminal.ourio.ui.sidebar_width_px,
        220
    );
    let descriptor =
        descriptor_for("terminal.ourio.ui.sidebar_width_px").expect("known key");
    assert_eq!(descriptor.default_value, SettingValue::Integer(220));
    assert!(validate(&OurioSettings::default()).is_ok());
}
