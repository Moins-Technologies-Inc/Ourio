//! TDD tests for OUR-037 Slice C: renderer-agnostic `SettingsPanelState`
//! in `ourio-host` (OD-C1 / E649, OD-C2 / E650, OD-S5 A).

#![allow(clippy::expect_used, clippy::indexing_slicing)]

use ourio_a11y_keymap::a11y::{
    A11yTreeBuilder, FocusTarget, WindowState, validate_full_tree_update,
};
use ourio_host::OurioHostRuntime;
use ourio_host::settings_panel::{
    PanelInputMode, PanelKey, PanelOutcome, SECTIONS, SettingsPanelState,
};
use ourio_settings_adapter::{
    ApplyScope, OurioSettings, SecurityImpact, SettingEditOp, SettingsError,
    SidebarPosition, parse_settings_toml,
};
use ourio_stack::EffectiveStackMode;

fn open_default_panel() -> SettingsPanelState {
    let mut panel = SettingsPanelState::new(&OurioSettings::default());
    assert!(!panel.is_open());
    panel.open(&OurioSettings::default());
    assert!(panel.is_open());
    assert_eq!(panel.mode(), PanelInputMode::Browse);
    panel
}

#[test]
fn sections_cover_all_8_sections_and_52_keys() {
    assert_eq!(SECTIONS.len(), 8);
    let mut panel = open_default_panel();
    let mut total = 0usize;
    for (idx, section) in SECTIONS.iter().enumerate() {
        assert_eq!(panel.active_section_index(), idx);
        let rows = panel.visible_rows();
        assert!(!rows.is_empty(), "section {} should have keys", section.id);
        total += rows.len();
        let outcome = panel.handle_key(PanelKey::Tab);
        assert_eq!(outcome, PanelOutcome::Consumed);
    }
    assert_eq!(total, 52);
    assert_eq!(panel.active_section_index(), 0);
}

#[test]
fn browse_navigation_and_filter_mode_have_no_key_collisions() {
    let mut panel = open_default_panel();
    // Move to UI section (index 1)
    assert_eq!(panel.handle_key(PanelKey::Tab), PanelOutcome::Consumed);
    assert_eq!(panel.active_section_index(), 1);
    assert_eq!(panel.selected_row_index(), 0);

    // Move down with j and Down, up with k and Up
    assert_eq!(
        panel.handle_key(PanelKey::Char('j')),
        PanelOutcome::Consumed
    );
    assert_eq!(panel.selected_row_index(), 1);
    assert_eq!(panel.handle_key(PanelKey::Down), PanelOutcome::Consumed);
    assert_eq!(panel.selected_row_index(), 2);
    assert_eq!(
        panel.handle_key(PanelKey::Char('k')),
        PanelOutcome::Consumed
    );
    assert_eq!(panel.selected_row_index(), 1);
    assert_eq!(panel.handle_key(PanelKey::Up), PanelOutcome::Consumed);
    assert_eq!(panel.selected_row_index(), 0);

    // Enter FilterInput via '/'
    assert_eq!(
        panel.handle_key(PanelKey::Char('/')),
        PanelOutcome::Consumed
    );
    assert_eq!(panel.mode(), PanelInputMode::FilterInput);

    // Typing j, k, r, /, o inside FilterInput must append to filter_query, NOT navigate/close
    for ch in ['j', 'k', 'r', '/', 'o'] {
        assert_eq!(panel.handle_key(PanelKey::Char(ch)), PanelOutcome::Consumed);
    }
    assert_eq!(panel.filter_query(), "jkr/o");
    assert!(panel.is_open());

    // Backspace removes chars; Enter exits FilterInput back to Browse
    for _ in 0..5 {
        assert_eq!(
            panel.handle_key(PanelKey::Backspace),
            PanelOutcome::Consumed
        );
    }
    assert_eq!(panel.filter_query(), "");
    assert_eq!(
        panel.handle_ime_commit("sidebar_width"),
        PanelOutcome::Consumed
    );
    assert_eq!(panel.filter_query(), "sidebar_width");
    assert_eq!(panel.handle_key(PanelKey::Enter), PanelOutcome::Consumed);
    assert_eq!(panel.mode(), PanelInputMode::Browse);

    let rows = panel.visible_rows();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].key, "terminal.ourio.ui.sidebar_width_px");
    assert_eq!(rows[0].apply_scope, ApplyScope::Live);
}

#[test]
fn inline_edit_validates_stages_and_commits_non_elevated_without_confirmation() {
    let mut panel = open_default_panel();
    // Filter to sidebar_width_px
    assert_eq!(
        panel.handle_key(PanelKey::Char('/')),
        PanelOutcome::Consumed
    );
    assert_eq!(
        panel.handle_ime_commit("sidebar_width_px"),
        PanelOutcome::Consumed
    );
    assert_eq!(panel.handle_key(PanelKey::Enter), PanelOutcome::Consumed);

    // Enter InlineValueEdit
    assert_eq!(panel.handle_key(PanelKey::Enter), PanelOutcome::Consumed);
    assert_eq!(panel.mode(), PanelInputMode::InlineValueEdit);

    // Clear default "220" and enter out-of-range "999" -> rejected with error, stays in InlineValueEdit
    for _ in 0..4 {
        let _ = panel.handle_key(PanelKey::Backspace);
    }
    for ch in ['9', '9', '9'] {
        assert_eq!(panel.handle_key(PanelKey::Char(ch)), PanelOutcome::Consumed);
    }
    assert_eq!(panel.handle_key(PanelKey::Enter), PanelOutcome::Consumed);
    assert_eq!(panel.mode(), PanelInputMode::InlineValueEdit);
    assert!(panel.error_message().is_some());
    assert!(panel.staged_ops().is_empty());

    // Fix to "320" -> stages op and returns to Browse
    for _ in 0..3 {
        let _ = panel.handle_key(PanelKey::Backspace);
    }
    for ch in ['3', '2', '0'] {
        assert_eq!(panel.handle_key(PanelKey::Char(ch)), PanelOutcome::Consumed);
    }
    assert_eq!(panel.handle_key(PanelKey::Enter), PanelOutcome::Consumed);
    assert_eq!(panel.mode(), PanelInputMode::Browse);
    assert!(panel.error_message().is_none());
    assert_eq!(panel.staged_ops().len(), 1);
    assert!(panel.visible_rows()[0].is_dirty);

    // Ctrl+S on non-elevated key emits CommitRequested { confirm_elevated: false } directly
    let outcome = panel.handle_key(PanelKey::CtrlS);
    assert_eq!(
        outcome,
        PanelOutcome::CommitRequested {
            ops: vec![SettingEditOp::Set {
                key: "terminal.ourio.ui.sidebar_width_px".to_owned(),
                raw_value: "320".to_owned(),
            }],
            confirm_elevated: false,
        }
    );
}

#[test]
fn bool_toggle_enum_cycle_and_unset_stage_correctly() {
    let mut panel = open_default_panel();
    // Filter to sidebar_position (enum: left, right, hidden)
    let _ = panel.handle_key(PanelKey::Char('/'));
    let _ = panel.handle_ime_commit("ui.sidebar_position");
    let _ = panel.handle_key(PanelKey::Enter);

    assert_eq!(panel.visible_rows()[0].display_value, "left");
    assert_eq!(
        panel.handle_key(PanelKey::Char(' ')),
        PanelOutcome::Consumed
    );
    assert_eq!(panel.visible_rows()[0].display_value, "right");
    assert_eq!(panel.handle_key(PanelKey::Enter), PanelOutcome::Consumed);
    assert_eq!(panel.visible_rows()[0].display_value, "hidden");

    // 'r' stages Unset
    assert_eq!(
        panel.handle_key(PanelKey::Char('r')),
        PanelOutcome::Consumed
    );
    assert_eq!(
        panel.staged_ops().get("terminal.ourio.ui.sidebar_position"),
        Some(&SettingEditOp::Unset {
            key: "terminal.ourio.ui.sidebar_position".to_owned(),
        })
    );
}

#[test]
fn elevated_key_and_security_notice_require_confirm_elevated_modal() {
    // 1. Elevated key: zellij.osc52_read -> true
    let mut panel = open_default_panel();
    let _ = panel.handle_key(PanelKey::Char('/'));
    let _ = panel.handle_ime_commit("osc52_read");
    let _ = panel.handle_key(PanelKey::Enter);

    assert_eq!(
        panel.visible_rows()[0].security_impact,
        SecurityImpact::Elevated
    );
    assert_eq!(
        panel.handle_key(PanelKey::Char(' ')),
        PanelOutcome::Consumed
    );

    // Ctrl+S must NOT immediately commit; must enter ConfirmElevated
    assert_eq!(panel.handle_key(PanelKey::CtrlS), PanelOutcome::Consumed);
    assert_eq!(panel.mode(), PanelInputMode::ConfirmElevated);
    let prompt = panel.pending_confirm().expect("confirm prompt");
    assert!(
        prompt
            .keys
            .iter()
            .any(|k| k == "terminal.ourio.zellij.osc52_read")
    );

    // 'n' cancels confirmation back to Browse without losing staged edits
    assert_eq!(
        panel.handle_key(PanelKey::Char('n')),
        PanelOutcome::Consumed
    );
    assert_eq!(panel.mode(), PanelInputMode::Browse);
    assert_eq!(panel.staged_ops().len(), 1);

    // Trigger Ctrl+S again and confirm with 'y' -> CommitRequested { confirm_elevated: true }
    assert_eq!(panel.handle_key(PanelKey::CtrlS), PanelOutcome::Consumed);
    assert_eq!(panel.mode(), PanelInputMode::ConfirmElevated);
    let outcome = panel.handle_key(PanelKey::Char('y'));
    assert_eq!(
        outcome,
        PanelOutcome::CommitRequested {
            ops: vec![SettingEditOp::Set {
                key: "terminal.ourio.zellij.osc52_read".to_owned(),
                raw_value: "true".to_owned(),
            }],
            confirm_elevated: true,
        }
    );

    // 2. SecurityNotice key: atuin.update_check -> true (OD-S5 A)
    let mut panel2 = open_default_panel();
    let _ = panel2.handle_key(PanelKey::Char('/'));
    let _ = panel2.handle_ime_commit("atuin.update_check");
    let _ = panel2.handle_key(PanelKey::Enter);
    assert_eq!(
        panel2.handle_key(PanelKey::Char(' ')),
        PanelOutcome::Consumed
    );
    assert_eq!(panel2.handle_key(PanelKey::CtrlS), PanelOutcome::Consumed);
    assert_eq!(panel2.mode(), PanelInputMode::ConfirmElevated);
    let prompt2 = panel2.pending_confirm().expect("security notice prompt");
    assert!(!prompt2.notices.is_empty());
}

#[test]
fn atuin_sync_token_is_read_only_redacted_and_never_editable() {
    let mut settings = OurioSettings::default();
    settings.terminal.ourio.atuin.sync_token = Some("super-secret-value-999".to_owned());
    let mut panel = SettingsPanelState::new(&settings);
    panel.open(&settings);

    let _ = panel.handle_key(PanelKey::Char('/'));
    let _ = panel.handle_ime_commit("sync_token");
    let _ = panel.handle_key(PanelKey::Enter);

    let rows = panel.visible_rows();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].key, "terminal.ourio.atuin.sync_token");
    assert!(rows[0].is_read_only);
    assert!(rows[0].is_sensitive);
    assert_eq!(rows[0].display_value, "<redacted>");
    assert!(!rows[0].display_value.contains("super-secret-value-999"));

    // Enter, Space, and 'r' must all refuse editing and stage nothing
    for key in [PanelKey::Enter, PanelKey::Char(' '), PanelKey::Char('r')] {
        assert_eq!(panel.handle_key(key), PanelOutcome::Consumed);
        assert_eq!(panel.mode(), PanelInputMode::Browse);
        assert!(panel.staged_ops().is_empty());
        assert!(panel.error_message().is_some());
    }
}

#[test]
fn od_c1_external_reload_refreshes_clean_and_preserves_dirty_drafts_with_banner() {
    let mut panel = open_default_panel();
    let _ = panel.handle_key(PanelKey::Char('/'));
    let _ = panel.handle_ime_commit("ui.sidebar_width_px");
    let _ = panel.handle_key(PanelKey::Enter);
    assert_eq!(panel.visible_rows()[0].display_value, "220");

    // Clean panel: external reload updates baseline silently with no banner
    let mut external1 = OurioSettings::default();
    external1.terminal.ourio.ui.sidebar_width_px = 280;
    panel.on_external_reload(&external1);
    assert_eq!(panel.visible_rows()[0].display_value, "280");
    assert!(panel.external_change_banner().is_none());

    // Now stage a local edit (dirty panel)
    assert_eq!(panel.handle_key(PanelKey::Enter), PanelOutcome::Consumed);
    for _ in 0..4 {
        let _ = panel.handle_key(PanelKey::Backspace);
    }
    let _ = panel.handle_ime_commit("360");
    assert_eq!(panel.handle_key(PanelKey::Enter), PanelOutcome::Consumed);
    assert_eq!(panel.staged_ops().len(), 1);
    assert_eq!(panel.visible_rows()[0].display_value, "360");

    // External reload while dirty: staged draft MUST be preserved and banner shown
    let mut external2 = OurioSettings::default();
    external2.terminal.ourio.ui.sidebar_width_px = 400;
    external2.terminal.ourio.ui.sidebar_position = SidebarPosition::Right;
    panel.on_external_reload(&external2);
    assert_eq!(panel.staged_ops().len(), 1);
    assert_eq!(panel.visible_rows()[0].display_value, "360");
    assert!(panel.external_change_banner().is_some());
}

#[test]
fn open_rio_config_closes_panel_first_and_plain_mode_is_inert() {
    let mut panel = open_default_panel();
    let outcome = panel.handle_key(PanelKey::Char('o'));
    assert_eq!(outcome, PanelOutcome::OpenRioConfigEditor);
    assert!(!panel.is_open());

    // Host runtime in Plain mode never opens panel
    let mut plain = OurioHostRuntime::from_stack_mode(EffectiveStackMode::Plain);
    assert!(!plain.toggle_settings_panel());
    assert!(!plain.is_settings_panel_open());
    assert!(plain.settings_panel().is_none());
    assert!(!plain.has_visual_overlay());

    // Host runtime in Active mode toggles panel and reflects in has_visual_overlay
    let mut active = OurioHostRuntime::from_stack_mode(EffectiveStackMode::FullStack);
    assert!(active.toggle_settings_panel());
    assert!(active.is_settings_panel_open());
    assert!(active.has_visual_overlay());
    assert!(!active.toggle_settings_panel());
    assert!(!active.is_settings_panel_open());
    assert!(!active.has_visual_overlay());
}

#[test]
fn commit_error_preserves_staged_edits_and_redacts_message() {
    let mut panel = open_default_panel();
    let _ = panel.handle_key(PanelKey::Char('/'));
    let _ = panel.handle_ime_commit("ui.overview_grid");
    let _ = panel.handle_key(PanelKey::Enter);
    let _ = panel.handle_key(PanelKey::Char(' '));
    assert_eq!(panel.staged_ops().len(), 1);

    panel.on_commit_failed(&SettingsError::UnsafePath);
    assert_eq!(panel.staged_ops().len(), 1);
    assert!(panel.error_message().is_some());
    assert!(panel.is_open());
}

#[test]
fn commit_error_banner_redacts_unknown_key_and_parse_error_sentinels() {
    let mut panel = open_default_panel();

    // 1. UnknownKey carrying a secret sentinel must never leak to error_message or a11y status_banner.
    panel.on_commit_failed(&SettingsError::UnknownKey(
        "SECRET_UNKNOWN_KEY_SENTINEL".to_owned(),
    ));
    let err_msg = panel.error_message().expect("unknown key error message");
    assert!(!err_msg.contains("SECRET_UNKNOWN_KEY_SENTINEL"));
    let a11y_unknown = panel.to_a11y_node().expect("open panel a11y node");
    let banner_unknown = a11y_unknown
        .status_banner
        .as_deref()
        .expect("unknown key status_banner");
    assert!(!banner_unknown.contains("SECRET_UNKNOWN_KEY_SENTINEL"));

    // 2. Parse error on invalid TOML containing a raw secret must never echo the secret value.
    let parse_err = parse_settings_toml(
        "[terminal.ourio.ui]\nsidebar_width_px = \"RAW_TOML_SECRET_VALUE\"\n",
    )
    .expect_err("invalid TOML must produce SettingsError::Parse");
    assert!(matches!(parse_err, SettingsError::Parse(_)));

    panel.on_commit_failed(&parse_err);
    let parse_msg = panel.error_message().expect("parse error message");
    assert!(!parse_msg.contains("RAW_TOML_SECRET_VALUE"));
    let a11y_parse = panel.to_a11y_node().expect("open panel a11y node");
    let banner_parse = a11y_parse
        .status_banner
        .as_deref()
        .expect("parse error status_banner");
    assert!(!banner_parse.contains("RAW_TOML_SECRET_VALUE"));
}

#[test]
fn unset_atuin_sync_token_is_still_redacted_never_unset() {
    let settings = OurioSettings::default();
    assert!(settings.terminal.ourio.atuin.sync_token.is_none());

    let mut panel = SettingsPanelState::new(&settings);
    panel.open(&settings);

    let _ = panel.handle_key(PanelKey::Char('/'));
    let _ = panel.handle_ime_commit("sync_token");
    let _ = panel.handle_key(PanelKey::Enter);

    let rows = panel.visible_rows();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].key, "terminal.ourio.atuin.sync_token");
    assert_eq!(rows[0].display_value, "<redacted>");
    assert_ne!(rows[0].display_value, "<unset>");
    assert_eq!(rows[0].default_display, "<redacted>");

    let a11y = panel.to_a11y_node().expect("open panel a11y node");
    assert_eq!(a11y.items.len(), 1);
    assert_eq!(a11y.items[0].value, "<redacted>");
}

#[test]
fn escape_unwinds_inline_edit_filter_confirm_and_browse_in_order() {
    let mut panel = open_default_panel();

    // Stage a valid edit first so we can verify Esc in sub-modes preserves staged edits.
    let _ = panel.handle_key(PanelKey::Char('/'));
    let _ = panel.handle_ime_commit("ui.overview_grid");
    let _ = panel.handle_key(PanelKey::Enter);
    assert_eq!(
        panel.handle_key(PanelKey::Char(' ')),
        PanelOutcome::Consumed
    );
    assert_eq!(panel.staged_ops().len(), 1);

    // 1. FilterInput -> Browse via Escape
    assert_eq!(
        panel.handle_key(PanelKey::Char('/')),
        PanelOutcome::Consumed
    );
    assert_eq!(panel.mode(), PanelInputMode::FilterInput);
    for _ in 0..20 {
        let _ = panel.handle_key(PanelKey::Backspace);
    }
    let _ = panel.handle_ime_commit("ui.sidebar_width_px");
    assert_eq!(panel.handle_key(PanelKey::Escape), PanelOutcome::Consumed);
    assert!(panel.is_open());
    assert_eq!(panel.mode(), PanelInputMode::Browse);
    assert_eq!(panel.staged_ops().len(), 1);

    // 2. InlineValueEdit -> Browse via Escape (clears inline_buffer & error_message, preserves staged edits)
    assert_eq!(panel.handle_key(PanelKey::Enter), PanelOutcome::Consumed);
    assert_eq!(panel.mode(), PanelInputMode::InlineValueEdit);
    for _ in 0..4 {
        let _ = panel.handle_key(PanelKey::Backspace);
    }
    let _ = panel.handle_ime_commit("999");
    assert_eq!(panel.handle_key(PanelKey::Enter), PanelOutcome::Consumed);
    assert_eq!(panel.mode(), PanelInputMode::InlineValueEdit);
    assert!(panel.error_message().is_some());
    assert!(!panel.inline_buffer().is_empty());

    assert_eq!(panel.handle_key(PanelKey::Escape), PanelOutcome::Consumed);
    assert!(panel.is_open());
    assert_eq!(panel.mode(), PanelInputMode::Browse);
    assert!(panel.inline_buffer().is_empty());
    assert!(panel.inline_key().is_none());
    assert!(panel.error_message().is_none());
    assert_eq!(panel.staged_ops().len(), 1);

    // 3. ConfirmElevated -> Browse via Escape (preserves staged edits)
    let _ = panel.handle_key(PanelKey::Char('/'));
    for _ in 0..24 {
        let _ = panel.handle_key(PanelKey::Backspace);
    }
    let _ = panel.handle_ime_commit("osc52_read");
    let _ = panel.handle_key(PanelKey::Enter);
    let _ = panel.handle_key(PanelKey::Char(' '));
    assert_eq!(panel.staged_ops().len(), 2);

    assert_eq!(panel.handle_key(PanelKey::CtrlS), PanelOutcome::Consumed);
    assert_eq!(panel.mode(), PanelInputMode::ConfirmElevated);
    assert!(panel.pending_confirm().is_some());

    assert_eq!(panel.handle_key(PanelKey::Escape), PanelOutcome::Consumed);
    assert!(panel.is_open());
    assert_eq!(panel.mode(), PanelInputMode::Browse);
    assert!(panel.pending_confirm().is_none());
    assert_eq!(panel.staged_ops().len(), 2);

    // 4. Browse -> Closed via Escape
    assert_eq!(panel.handle_key(PanelKey::Escape), PanelOutcome::Closed);
    assert!(!panel.is_open());
    assert!(panel.staged_ops().is_empty());
}

#[test]
fn backtab_wraps_from_first_section_to_last_and_decrements() {
    let mut panel = open_default_panel();
    assert_eq!(panel.active_section_index(), 0);

    assert_eq!(panel.handle_key(PanelKey::BackTab), PanelOutcome::Consumed);
    assert_eq!(panel.active_section_index(), 7);
    assert_eq!(panel.selected_row_index(), 0);

    assert_eq!(panel.handle_key(PanelKey::BackTab), PanelOutcome::Consumed);
    assert_eq!(panel.active_section_index(), 6);
    assert_eq!(panel.selected_row_index(), 0);
}

#[test]
fn to_a11y_node_reflects_closed_open_confirm_banner_redaction_and_validates() {
    let mut settings = OurioSettings::default();
    settings.terminal.ourio.atuin.sync_token = Some("A11Y_SECRET_TOKEN".to_owned());
    let mut panel = SettingsPanelState::new(&settings);

    // Closed panel returns None.
    assert!(panel.to_a11y_node().is_none());

    // Open panel returns Some(SettingsDialogNode) with 8 tabs and visible items.
    panel.open(&settings);
    let open_node = panel.to_a11y_node().expect("open panel a11y node");
    assert!(open_node.is_open);
    assert_eq!(open_node.sections.len(), 8);
    assert!(open_node.sections[0].is_selected);
    assert!(!open_node.items.is_empty());
    assert!(open_node.confirm_prompt.is_none());
    assert!(open_node.status_banner.is_none());

    let update = A11yTreeBuilder::new().build_full_update(&WindowState {
        id: 1,
        title: "Ourio".to_owned(),
        workspaces: Vec::new(),
        controls: Vec::new(),
        history_palette: None,
        settings_panel: Some(open_node),
        focus: FocusTarget::SettingsItem(0),
    });
    validate_full_tree_update(&update)
        .expect("open settings panel a11y tree must validate");

    // Filter to sync_token: sensitive value is redacted in a11y projection.
    let _ = panel.handle_key(PanelKey::Char('/'));
    let _ = panel.handle_ime_commit("sync_token");
    let _ = panel.handle_key(PanelKey::Enter);
    let secret_node = panel.to_a11y_node().expect("filtered a11y node");
    assert_eq!(secret_node.items.len(), 1);
    assert_eq!(secret_node.items[0].value, "<redacted>");
    assert!(secret_node.items[0].is_sensitive);
    assert!(secret_node.items[0].is_read_only);
    assert!(!format!("{secret_node:?}").contains("A11Y_SECRET_TOKEN"));

    // Trigger ConfirmElevated and verify confirm_prompt + status_banner validate.
    let _ = panel.handle_key(PanelKey::Char('/'));
    for _ in 0..12 {
        let _ = panel.handle_key(PanelKey::Backspace);
    }
    let _ = panel.handle_ime_commit("osc52_read");
    let _ = panel.handle_key(PanelKey::Enter);
    let _ = panel.handle_key(PanelKey::Char(' '));
    assert_eq!(panel.handle_key(PanelKey::CtrlS), PanelOutcome::Consumed);
    assert_eq!(panel.mode(), PanelInputMode::ConfirmElevated);

    // Also trigger external reload banner while dirty so status_banner is populated.
    panel.on_external_reload(&settings);
    let confirm_node = panel.to_a11y_node().expect("confirm a11y node");
    assert!(confirm_node.confirm_prompt.is_some());
    assert!(confirm_node.status_banner.is_some());

    let confirm_update = A11yTreeBuilder::new().build_full_update(&WindowState {
        id: 1,
        title: "Ourio".to_owned(),
        workspaces: Vec::new(),
        controls: Vec::new(),
        history_palette: None,
        settings_panel: Some(confirm_node),
        focus: FocusTarget::SettingsConfirmDialog,
    });
    validate_full_tree_update(&confirm_update)
        .expect("confirm settings panel a11y tree must validate");
}
