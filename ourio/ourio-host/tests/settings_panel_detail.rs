//! TDD tests for `PanelSettingDetail` and `SettingsPanelState::selected_detail`
//! (Moins-Technologies-Inc/Ourio#116).

#![allow(clippy::expect_used, clippy::indexing_slicing)]

use ourio_host::settings_panel::{PanelKey, PanelSettingDetail, SettingsPanelState};
use ourio_settings_adapter::OurioSettings;

fn open_filtered_panel(query: &str) -> SettingsPanelState {
    let settings = OurioSettings::default();
    let mut panel = SettingsPanelState::new(&settings);
    panel.open(&settings);
    let _ = panel.handle_key(PanelKey::Char('/'));
    let _ = panel.handle_ime_commit(query);
    let _ = panel.handle_key(PanelKey::Enter);
    panel
}

#[test]
fn selected_detail_reports_key_section_description_default_allowed_and_scope() {
    let panel = open_filtered_panel("ui.sidebar_width_px");
    let detail: PanelSettingDetail = panel
        .selected_detail()
        .expect("detail for sidebar_width_px");

    assert_eq!(detail.full_key, "terminal.ourio.ui.sidebar_width_px");
    assert_eq!(detail.section_label, "UI");
    assert!(!detail.description.is_empty());
    assert_eq!(detail.current_value, "220");
    assert_eq!(detail.default_value, "220");
    assert_eq!(detail.allowed_values, "120..640");
    assert_eq!(
        detail.apply_scope_text,
        "Applies immediately to running windows"
    );
    assert_eq!(detail.security_note, None);
    assert!(!detail.is_dirty);
    assert_eq!(detail.staged_summary, None);
}

#[test]
fn selected_detail_formats_enum_bool_list_optional_and_scopes() {
    let pos = open_filtered_panel("ui.sidebar_position")
        .selected_detail()
        .expect("sidebar_position detail");
    assert_eq!(pos.default_value, "left");
    assert_eq!(pos.allowed_values, "left | right | hidden");
    assert_eq!(
        pos.apply_scope_text,
        "Applies immediately to running windows"
    );

    let overview = open_filtered_panel("ui.overview_grid")
        .selected_detail()
        .expect("overview_grid detail");
    assert_eq!(overview.allowed_values, "true | false");

    let widgets = open_filtered_panel("ui.enabled_widgets")
        .selected_detail()
        .expect("enabled_widgets detail");
    assert_eq!(widgets.allowed_values, "comma-separated list");

    let shell = open_filtered_panel("stack.shell")
        .selected_detail()
        .expect("stack.shell detail");
    assert_eq!(shell.default_value, "<unset>");
    assert_eq!(shell.allowed_values, "non-empty string (unset to clear)");
    assert_eq!(shell.apply_scope_text, "Applies to newly opened windows");

    let mode = open_filtered_panel("stack.mode")
        .selected_detail()
        .expect("stack.mode detail");
    assert_eq!(mode.apply_scope_text, "Applies on next Ourio session");

    let layout = open_filtered_panel("zellij.default_layout")
        .selected_detail()
        .expect("zellij.default_layout detail");
    assert_eq!(layout.full_key, "terminal.ourio.zellij.default_layout");
    assert_eq!(layout.allowed_values, "identifier [A-Za-z0-9._-]");
}

#[test]
fn selected_detail_redacts_sensitive_read_only_and_marks_elevated_security_note() {
    let token = open_filtered_panel("atuin.sync_token")
        .selected_detail()
        .expect("atuin.sync_token detail");
    assert_eq!(token.full_key, "terminal.ourio.atuin.sync_token");
    assert_eq!(token.current_value, "<redacted>");
    assert_eq!(token.default_value, "<redacted>");
    assert_eq!(
        token.allowed_values,
        "read-only (never stored in settings.toml)"
    );
    assert_eq!(
        token.security_note,
        Some("Never stored in settings.toml; configure via your shell/keyring.")
    );

    let osc52 = open_filtered_panel("zellij.osc52_read")
        .selected_detail()
        .expect("zellij.osc52_read detail");
    assert_eq!(
        osc52.security_note,
        Some(
            "Elevated security impact — requires explicit confirmation to change off safe default."
        )
    );
}

#[test]
fn selected_detail_tracks_staged_set_unset_redacts_home_paths_and_handles_empty() {
    let mut panel = open_filtered_panel("ui.sidebar_width_px");
    let _ = panel.handle_key(PanelKey::Enter);
    for _ in 0..3 {
        let _ = panel.handle_key(PanelKey::Backspace);
    }
    let _ = panel.handle_ime_commit("360");
    let _ = panel.handle_key(PanelKey::Enter);

    let staged = panel.selected_detail().expect("staged detail");
    assert!(staged.is_dirty);
    assert_eq!(staged.current_value, "360");
    assert_eq!(staged.staged_summary.as_deref(), Some("staged: 360"));

    // Stage unset (reset to default)
    let _ = panel.handle_key(PanelKey::Char('r'));
    let unset = panel.selected_detail().expect("unset detail");
    assert!(unset.is_dirty);
    assert_eq!(
        unset.staged_summary.as_deref(),
        Some("staged: unset (revert to default)")
    );

    // Stage an empty StringList -> staged: []
    let mut widgets_panel = open_filtered_panel("ui.enabled_widgets");
    let _ = widgets_panel.handle_key(PanelKey::Enter);
    let buf_len = widgets_panel.inline_buffer().chars().count();
    for _ in 0..buf_len {
        let _ = widgets_panel.handle_key(PanelKey::Backspace);
    }
    let _ = widgets_panel.handle_key(PanelKey::Enter);
    let widgets_detail = widgets_panel
        .selected_detail()
        .expect("empty string list detail");
    assert!(widgets_detail.is_dirty);
    assert_eq!(widgets_detail.current_value, "[]");
    assert_eq!(widgets_detail.staged_summary.as_deref(), Some("staged: []"));

    // Personal home path redaction in staged summary
    let mut shell_panel = open_filtered_panel("stack.shell");
    let _ = shell_panel.handle_key(PanelKey::Enter);
    let personal_shell = ["/", "home", "/alice/bin/fish"].concat();
    let _ = shell_panel.handle_ime_commit(&personal_shell);
    let _ = shell_panel.handle_key(PanelKey::Enter);
    let shell_detail = shell_panel.selected_detail().expect("shell detail");
    let summary = shell_detail.staged_summary.expect("staged summary");
    assert!(!summary.contains("alice"), "leaked username: {summary}");
    assert!(
        summary.contains("~/bin/fish"),
        "missing ~/bin/fish: {summary}"
    );

    // Empty filter result -> None
    let empty = open_filtered_panel("nonexistent_key_zzz_116");
    assert!(empty.selected_detail().is_none());
}

#[test]
fn selected_detail_returns_none_when_closed_and_tracks_nonzero_selected_row() {
    let settings = OurioSettings::default();
    let mut panel = SettingsPanelState::new(&settings);
    assert!(
        panel.selected_detail().is_none(),
        "newly created closed panel must return None for selected_detail"
    );

    panel.open(&settings);
    let rows = panel.visible_rows();
    assert!(rows.len() >= 3, "active section must have at least 3 rows");
    assert_ne!(rows[0].key, rows[2].key);

    let _ = panel.handle_key(PanelKey::Down);
    let _ = panel.handle_key(PanelKey::Down);
    assert_eq!(panel.selected_row_index(), 2);

    let detail = panel
        .selected_detail()
        .expect("detail for row 2 while open");
    assert_eq!(detail.full_key, rows[2].key);
    assert_ne!(detail.full_key, rows[0].key);

    panel.close();
    assert!(
        panel.selected_detail().is_none(),
        "closed panel must return None for selected_detail"
    );
}
