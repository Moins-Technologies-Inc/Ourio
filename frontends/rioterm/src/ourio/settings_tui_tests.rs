//! Unit and `TestBackend` rendering tests for `ourio settings tui`
//! (Moins-Technologies-Inc/Ourio#116).

use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyEventState, KeyModifiers};
use ourio_host::ourio_settings_adapter::OurioSettings;
use ourio_host::settings_panel::{PanelKey, SettingsPanelState};
use ratatui::backend::TestBackend;
use ratatui::Terminal;

use crate::ourio::settings_tui::{
    handle_tui_key, map_crossterm_key, process_tui_key_event, TuiAction,
};
use crate::ourio::settings_tui_render::{layout_kind, render, TuiLayoutKind};

fn key_event(code: KeyCode, modifiers: KeyModifiers, kind: KeyEventKind) -> KeyEvent {
    KeyEvent {
        code,
        modifiers,
        kind,
        state: KeyEventState::NONE,
    }
}

fn press(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
    key_event(code, modifiers, KeyEventKind::Press)
}

fn render_to_string(
    width: u16,
    height: u16,
    panel: &mut SettingsPanelState,
    tui_notice: Option<&str>,
) -> String {
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).expect("create TestBackend terminal");
    let palette = crate::ourio::theme_tokens::OverlayPalette::moinstech();
    terminal
        .draw(|frame| render(frame, panel, tui_notice, &palette))
        .expect("render settings tui");
    let buf = terminal.backend().buffer();
    let mut out = String::new();
    for y in 0..buf.area.height {
        for x in 0..buf.area.width {
            out.push_str(buf[(x, y)].symbol());
        }
        out.push('\n');
    }
    out
}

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
fn wide_and_narrow_layouts_render_details_defaults_and_allowed_values() {
    assert_eq!(layout_kind(120), TuiLayoutKind::Wide);
    assert_eq!(layout_kind(90), TuiLayoutKind::Wide);
    assert_eq!(layout_kind(89), TuiLayoutKind::Narrow);
    assert_eq!(layout_kind(80), TuiLayoutKind::Narrow);

    let mut panel = open_filtered_panel("ui.sidebar_width_px");

    let wide = render_to_string(120, 36, &mut panel, None);
    assert!(
        wide.contains("Setting Details"),
        "wide missing details header:\n{wide}"
    );
    assert!(
        wide.contains("terminal.ourio.ui.sidebar_width_px"),
        "wide missing full key:\n{wide}"
    );
    assert!(
        wide.contains("120..640"),
        "wide missing allowed range:\n{wide}"
    );
    assert!(wide.contains("220"), "wide missing default:\n{wide}");
    assert!(
        wide.contains("Applies immediately to running windows"),
        "wide missing apply scope:\n{wide}"
    );
    assert!(
        wide.contains("Staged Changes"),
        "wide missing staged changes box:\n{wide}"
    );

    let narrow = render_to_string(80, 24, &mut panel, None);
    assert!(
        narrow.contains("Setting Details"),
        "narrow missing details header:\n{narrow}"
    );
    assert!(
        narrow.contains("ui.sidebar_width_px"),
        "narrow missing key:\n{narrow}"
    );
    assert!(
        narrow.contains("120..640"),
        "narrow missing allowed range:\n{narrow}"
    );
}

#[test]
fn staged_edits_and_confirm_elevated_modal_render_in_buffer() {
    let mut panel = open_filtered_panel("ui.sidebar_width_px");
    let _ = panel.handle_key(PanelKey::Enter);
    for _ in 0..3 {
        let _ = panel.handle_key(PanelKey::Backspace);
    }
    let _ = panel.handle_ime_commit("360");
    let _ = panel.handle_key(PanelKey::Enter);

    let staged_buf = render_to_string(120, 36, &mut panel, None);
    assert!(
        staged_buf.contains("* ui.sidebar_width_px"),
        "missing dirty marker:\n{staged_buf}"
    );
    assert!(
        staged_buf.contains("Staged Changes (1)"),
        "missing staged count:\n{staged_buf}"
    );
    assert!(
        staged_buf.contains("360"),
        "missing staged value:\n{staged_buf}"
    );

    // Stage an elevated key and trigger Ctrl+S to open ConfirmElevated modal
    let mut elev = open_filtered_panel("zellij.osc52_read");
    let _ = elev.handle_key(PanelKey::Enter);
    let _ = elev.handle_key(PanelKey::CtrlS);
    let modal_buf = render_to_string(120, 36, &mut elev, None);
    assert!(
        modal_buf.contains("Confirm Elevated"),
        "missing ConfirmElevated modal:\n{modal_buf}"
    );
    assert!(
        modal_buf.contains("osc52_read"),
        "missing elevated key in modal:\n{modal_buf}"
    );
    assert!(
        modal_buf.contains("[y]") && modal_buf.contains("[Esc]"),
        "missing confirmation hints:\n{modal_buf}"
    );
}

#[test]
fn sensitive_read_only_key_renders_redacted_and_read_only_note() {
    let mut panel = open_filtered_panel("atuin.sync_token");
    let rendered = render_to_string(120, 36, &mut panel, None);
    assert!(
        rendered.contains("<redacted>"),
        "sensitive key must render <redacted>:\n{rendered}"
    );
    assert!(
        rendered.contains("read-only (never stored in settings.toml)"),
        "missing read-only allowed text:\n{rendered}"
    );
    assert!(
        rendered.contains("Never stored in settings.toml"),
        "missing security note:\n{rendered}"
    );
}

#[test]
fn crossterm_key_mapping_and_tui_actions_handle_all_controls_safely() {
    assert_eq!(
        map_crossterm_key(press(KeyCode::Tab, KeyModifiers::NONE)),
        Some(PanelKey::Tab)
    );
    assert_eq!(
        map_crossterm_key(press(KeyCode::BackTab, KeyModifiers::SHIFT)),
        Some(PanelKey::BackTab)
    );
    assert_eq!(
        map_crossterm_key(press(KeyCode::Tab, KeyModifiers::SHIFT)),
        Some(PanelKey::BackTab)
    );
    assert_eq!(
        map_crossterm_key(press(KeyCode::Char('s'), KeyModifiers::CONTROL)),
        Some(PanelKey::CtrlS)
    );
    assert_eq!(
        map_crossterm_key(press(KeyCode::Up, KeyModifiers::NONE)),
        Some(PanelKey::Up)
    );
    assert_eq!(
        map_crossterm_key(press(KeyCode::Down, KeyModifiers::NONE)),
        Some(PanelKey::Down)
    );
    assert_eq!(
        map_crossterm_key(press(KeyCode::Enter, KeyModifiers::NONE)),
        Some(PanelKey::Enter)
    );
    assert_eq!(
        map_crossterm_key(press(KeyCode::Esc, KeyModifiers::NONE)),
        Some(PanelKey::Escape)
    );
    assert_eq!(
        map_crossterm_key(KeyEvent {
            code: KeyCode::Char('a'),
            modifiers: KeyModifiers::NONE,
            kind: KeyEventKind::Release,
            state: KeyEventState::NONE,
        }),
        None
    );

    let settings = OurioSettings::default();
    let mut panel = SettingsPanelState::new(&settings);
    panel.open(&settings);

    // 'o' in Browse mode must show a non-blocking status message and stay open
    let action_o =
        handle_tui_key(&mut panel, press(KeyCode::Char('o'), KeyModifiers::NONE));
    assert!(matches!(action_o, TuiAction::StatusMessage(_)));
    assert!(panel.is_open());

    // '/' enters filter mode where 'q' is typed, not quit
    let _ = handle_tui_key(&mut panel, press(KeyCode::Char('/'), KeyModifiers::NONE));
    let action_q_filter =
        handle_tui_key(&mut panel, press(KeyCode::Char('q'), KeyModifiers::NONE));
    assert!(matches!(action_q_filter, TuiAction::Continue));
    assert_eq!(panel.filter_query(), "q");

    // Exit filter mode; 'q' in Browse mode quits cleanly
    let _ = handle_tui_key(&mut panel, press(KeyCode::Esc, KeyModifiers::NONE));
    let action_q =
        handle_tui_key(&mut panel, press(KeyCode::Char('q'), KeyModifiers::NONE));
    assert!(matches!(action_q, TuiAction::Quit));

    // Ctrl+C always quits cleanly
    panel.open(&settings);
    let action_cc =
        handle_tui_key(&mut panel, press(KeyCode::Char('c'), KeyModifiers::CONTROL));
    assert!(matches!(action_cc, TuiAction::Quit));
}

#[test]
fn repeat_keys_navigate_and_edit_while_release_keys_are_ignored_and_preserve_notice() {
    assert_eq!(
        map_crossterm_key(key_event(
            KeyCode::Down,
            KeyModifiers::NONE,
            KeyEventKind::Repeat
        )),
        Some(PanelKey::Down)
    );
    assert_eq!(
        map_crossterm_key(key_event(
            KeyCode::Backspace,
            KeyModifiers::NONE,
            KeyEventKind::Repeat
        )),
        Some(PanelKey::Backspace)
    );
    assert_eq!(
        map_crossterm_key(key_event(
            KeyCode::Down,
            KeyModifiers::NONE,
            KeyEventKind::Release
        )),
        None
    );

    let settings = OurioSettings::default();
    let mut panel = SettingsPanelState::new(&settings);
    panel.open(&settings);
    let mut notice: Option<&'static str> = None;

    // Press 'o' sets the TUI notice
    let action_o = process_tui_key_event(
        &mut panel,
        &mut notice,
        press(KeyCode::Char('o'), KeyModifiers::NONE),
    );
    assert!(matches!(action_o, TuiAction::StatusMessage(_)));
    assert!(notice.is_some(), "pressing 'o' must set tui_notice");

    // KeyEventKind::Release must be ignored and must NOT clear tui_notice or move selection
    let release_o = process_tui_key_event(
        &mut panel,
        &mut notice,
        key_event(
            KeyCode::Char('o'),
            KeyModifiers::NONE,
            KeyEventKind::Release,
        ),
    );
    assert_eq!(release_o, TuiAction::Continue);
    assert!(
        notice.is_some(),
        "KeyEventKind::Release must not clear tui_notice"
    );
    let release_down = process_tui_key_event(
        &mut panel,
        &mut notice,
        key_event(KeyCode::Down, KeyModifiers::NONE, KeyEventKind::Release),
    );
    assert_eq!(release_down, TuiAction::Continue);
    assert_eq!(panel.selected_row_index(), 0);
    assert!(
        notice.is_some(),
        "KeyEventKind::Release Down must not clear tui_notice"
    );

    // KeyEventKind::Repeat navigates and clears the prior notice
    let repeat_down = process_tui_key_event(
        &mut panel,
        &mut notice,
        key_event(KeyCode::Down, KeyModifiers::NONE, KeyEventKind::Repeat),
    );
    assert_eq!(repeat_down, TuiAction::Continue);
    assert_eq!(panel.selected_row_index(), 1);
    assert!(
        notice.is_none(),
        "KeyEventKind::Repeat must clear prior tui_notice"
    );

    // KeyEventKind::Repeat also works for editing in FilterInput mode
    let _ = handle_tui_key(&mut panel, press(KeyCode::Char('/'), KeyModifiers::NONE));
    let _ = handle_tui_key(
        &mut panel,
        key_event(KeyCode::Char('u'), KeyModifiers::NONE, KeyEventKind::Repeat),
    );
    let _ = handle_tui_key(
        &mut panel,
        key_event(KeyCode::Char('i'), KeyModifiers::NONE, KeyEventKind::Repeat),
    );
    assert_eq!(panel.filter_query(), "ui");
    let _ = handle_tui_key(
        &mut panel,
        key_event(KeyCode::Backspace, KeyModifiers::NONE, KeyEventKind::Repeat),
    );
    assert_eq!(panel.filter_query(), "u");
}

#[test]
fn staged_changes_box_redacts_personal_home_paths_and_formats_empty_string_list() {
    // Stage a synthetic personal home path on stack.shell
    let mut shell_panel = open_filtered_panel("stack.shell");
    let _ = shell_panel.handle_key(PanelKey::Enter);
    let synthetic_shell = ["/", "home", "/alice/bin/fish"].concat();
    let _ = shell_panel.handle_ime_commit(&synthetic_shell);
    let _ = shell_panel.handle_key(PanelKey::Enter);

    let shell_buf = render_to_string(120, 36, &mut shell_panel, None);
    assert!(
        shell_buf.contains("Staged Changes (1)"),
        "missing Staged Changes box:\n{shell_buf}"
    );
    assert!(
        shell_buf.contains("set stack.shell = ~/bin/fish"),
        "Staged Changes box must redact home path to ~/bin/fish:\n{shell_buf}"
    );
    assert!(
        !shell_buf.contains("alice"),
        "Staged Changes box leaked synthetic username:\n{shell_buf}"
    );

    // Stage an empty StringList on ui.enabled_widgets
    let mut widgets_panel = open_filtered_panel("ui.enabled_widgets");
    let _ = widgets_panel.handle_key(PanelKey::Enter);
    let buf_len = widgets_panel.inline_buffer().chars().count();
    for _ in 0..buf_len {
        let _ = widgets_panel.handle_key(PanelKey::Backspace);
    }
    let _ = widgets_panel.handle_key(PanelKey::Enter);

    let widgets_buf = render_to_string(120, 36, &mut widgets_panel, None);
    assert!(
        widgets_buf.contains("set ui.enabled_widgets = []"),
        "Staged Changes box must format empty StringList as []:\n{widgets_buf}"
    );
}
