//! TDD tests for OUR-037 Slice C frontend integration (`panel_input.rs` and
//! `render_settings.rs`).

use super::*;
use crate::ourio::panel_input::HostKeyOutcome;
use crate::ourio::render_settings::settings_panel_layout;
use crate::ourio::startup::OurioStartup;
use crate::ourio::test_support::ScratchConfig;
use ourio_host::ourio_settings_adapter::{OurioSettings, SettingsStore};
use ourio_stack::EffectiveStackMode;
use rio_window::event::{ElementState, MouseButton as WinitMouseButton};
use rio_window::keyboard::{Key, KeyCode, ModifiersState, NamedKey, PhysicalKey};

fn host_with_temp_store() -> (OurioFrontendHost, ScratchConfig) {
    let scratch = ScratchConfig::new("panel-commit");
    let dir = scratch.create_ourio_dir();
    let store = SettingsStore::new(&dir);
    let startup = OurioStartup {
        mode: EffectiveStackMode::FullStack,
        settings: Some(OurioSettings::default()),
        store: Some(store),
        rejection: None,
        file_present: false,
        file_writable_by_others: Default::default(),
    };
    (OurioFrontendHost::from_startup(startup), scratch)
}

#[test]
fn ctrl_shift_comma_matches_logical_and_physical_key_and_is_noop_in_plain() {
    let ctrl_shift = ModifiersState::CONTROL | ModifiersState::SHIFT;

    // Plain mode ignores Ctrl+Shift+,
    let mut plain = OurioFrontendHost::new(EffectiveStackMode::Plain);
    assert_eq!(
        plain.handle_key(
            ElementState::Pressed,
            &Key::Character("<".into()),
            PhysicalKey::Code(KeyCode::Comma),
            ctrl_shift,
        ),
        HostKeyOutcome::Ignored
    );
    assert!(!plain.is_settings_panel_open());

    // Active mode opens on shifted '<' with Unidentified physical key
    let mut active = OurioFrontendHost::new(EffectiveStackMode::FullStack);
    assert_eq!(
        active.handle_key(
            ElementState::Pressed,
            &Key::Character("<".into()),
            PhysicalKey::Unidentified(rio_window::keyboard::NativeKeyCode::Unidentified),
            ctrl_shift,
        ),
        HostKeyOutcome::Consumed
    );
    assert!(active.is_settings_panel_open());

    // Closes on PhysicalKey::Code(KeyCode::Comma) even if layout emits non-comma logical key
    assert_eq!(
        active.handle_key(
            ElementState::Pressed,
            &Key::Character("?".into()),
            PhysicalKey::Code(KeyCode::Comma),
            ctrl_shift,
        ),
        HostKeyOutcome::Consumed
    );
    assert!(!active.is_settings_panel_open());
}

#[test]
fn od_c1_mouse_and_ime_are_gated_while_settings_panel_is_open() {
    let mut host = OurioFrontendHost::new(EffectiveStackMode::FullStack);
    assert!(!host.on_mouse_input(
        ElementState::Pressed,
        WinitMouseButton::Left,
        5,
        5,
        ModifiersState::empty(),
    ));
    assert!(!host.on_ime_commit("hello"));

    // Open panel
    assert!(host.toggle_settings_panel());
    assert!(host.is_settings_panel_open());

    // Mouse clicks are swallowed while open
    assert!(host.on_mouse_input(
        ElementState::Pressed,
        WinitMouseButton::Left,
        5,
        5,
        ModifiersState::empty(),
    ));

    // Enter FilterInput and route IME commit into filter query
    let _ = host.handle_key(
        ElementState::Pressed,
        &Key::Character("/".into()),
        PhysicalKey::Code(KeyCode::Slash),
        ModifiersState::empty(),
    );
    assert!(host.on_ime_commit("sidebar"));
    assert_eq!(
        host.runtime()
            .settings_panel()
            .expect("panel")
            .filter_query(),
        "sidebar"
    );
}

#[test]
fn pressing_o_closes_panel_and_returns_open_rio_config_editor() {
    let mut host = OurioFrontendHost::new(EffectiveStackMode::FullStack);
    assert!(host.toggle_settings_panel());
    assert!(host.is_settings_panel_open());

    let outcome = host.handle_key(
        ElementState::Pressed,
        &Key::Character("o".into()),
        PhysicalKey::Code(KeyCode::KeyO),
        ModifiersState::empty(),
    );
    assert_eq!(outcome, HostKeyOutcome::OpenRioConfigEditor);
    assert!(!host.is_settings_panel_open());
}

#[test]
fn ctrl_s_commits_through_settings_store_and_refreshes_live_settings() {
    let (mut host, scratch) = host_with_temp_store();
    assert!(host.toggle_settings_panel());

    // Filter to ui.overview_grid and toggle it to false
    let _ = host.handle_key(
        ElementState::Pressed,
        &Key::Character("/".into()),
        PhysicalKey::Code(KeyCode::Slash),
        ModifiersState::empty(),
    );
    assert!(host.on_ime_commit("ui.overview_grid"));
    let _ = host.handle_key(
        ElementState::Pressed,
        &Key::Named(NamedKey::Enter),
        PhysicalKey::Code(KeyCode::Enter),
        ModifiersState::empty(),
    );
    let _ = host.handle_key(
        ElementState::Pressed,
        &Key::Character(" ".into()),
        PhysicalKey::Code(KeyCode::Space),
        ModifiersState::empty(),
    );

    // Commit with Ctrl+S
    let outcome = host.handle_key(
        ElementState::Pressed,
        &Key::Character("s".into()),
        PhysicalKey::Code(KeyCode::KeyS),
        ModifiersState::CONTROL,
    );
    assert_eq!(outcome, HostKeyOutcome::Consumed);

    // Disk file written and live runtime updated immediately
    let written = std::fs::read_to_string(scratch.ourio_dir().join("settings.toml"))
        .expect("settings.toml written");
    assert!(written.contains("overview_grid = false"));
    assert!(
        !host
            .runtime()
            .settings()
            .expect("active settings")
            .terminal
            .ourio
            .ui
            .overview_grid
    );
    // Staged edits cleared and no false external-change banner
    let panel = host.runtime().settings_panel().expect("panel");
    assert!(panel.staged_ops().is_empty());
    assert!(panel.external_change_banner().is_none());
}

#[test]
fn render_settings_layout_and_modal_rect_respect_open_and_plain_state() {
    let layout = settings_panel_layout(1280.0, 800.0);
    assert!(layout.width >= 520.0 && layout.width <= 960.0);
    assert!(layout.height >= 320.0 && layout.height <= 680.0);
    assert!(layout.max_visible_rows >= 6);

    let mut host = OurioFrontendHost::new(EffectiveStackMode::FullStack);
    assert!(
        crate::ourio::render::active_modal_rects_for_test(&host, 1280.0, 800.0)
            .is_empty()
    );
    assert!(host.toggle_settings_panel());
    let rects = crate::ourio::render::active_modal_rects_for_test(&host, 1280.0, 800.0);
    assert_eq!(rects.len(), 1);

    let mut plain = OurioFrontendHost::new(EffectiveStackMode::Plain);
    assert!(!plain.toggle_settings_panel());
    assert!(
        crate::ourio::render::active_modal_rects_for_test(&plain, 1280.0, 800.0)
            .is_empty()
    );
}

#[test]
fn pointer_motion_touch_and_dropped_file_are_confined_while_settings_panel_is_open() {
    let plain = OurioFrontendHost::new(EffectiveStackMode::Plain);
    assert!(!plain.on_pointer_or_drop_event());
    assert!(!plain.is_settings_panel_open());

    let mut host = OurioFrontendHost::new(EffectiveStackMode::FullStack);
    assert!(!host.on_pointer_or_drop_event());
    assert!(!host.is_settings_panel_open());

    assert!(host.toggle_settings_panel());
    assert!(host.is_settings_panel_open());
    assert!(host.on_pointer_or_drop_event());

    // Closing via Escape releases pointer/touch/drop confinement.
    let outcome = host.handle_key(
        ElementState::Pressed,
        &Key::Named(NamedKey::Escape),
        PhysicalKey::Code(KeyCode::Escape),
        ModifiersState::empty(),
    );
    assert_eq!(outcome, HostKeyOutcome::Consumed);
    assert!(!host.is_settings_panel_open());
    assert!(!host.on_pointer_or_drop_event());
}

#[test]
fn render_settings_detail_card_never_overlaps_rows_and_wraps_cleanly() {
    use crate::ourio::render_settings::{detail_card_rect, wrap_detail_text};

    for (w, h) in [
        (800.0, 200.0),
        (800.0, 240.0),
        (800.0, 260.0),
        (800.0, 280.0),
        (800.0, 360.0),
        (640.0, 400.0),
        (800.0, 600.0),
        (1280.0, 720.0),
        (1280.0, 800.0),
        (1920.0, 1080.0),
    ] {
        let layout = settings_panel_layout(w, h);
        let filter_bottom = layout.y + 66.0 + 24.0;
        let list_bottom = layout.y + 98.0 + (layout.max_visible_rows as f32) * 26.0;
        let banner_y = layout.y + layout.height - 48.0;

        if let Some((dx, dy, dw, dh)) = detail_card_rect(&layout) {
            assert!(dx >= layout.x);
            assert!(dx + dw <= layout.x + layout.width);
            assert!(dh >= 40.0, "detail card below min height at {w}x{h}: {dh}");
            assert!(
                filter_bottom <= dy,
                "filter bar ({filter_bottom}) overlaps detail card ({dy}) at {w}x{h}"
            );
            assert!(
                list_bottom <= dy,
                "list rows ({list_bottom}) overlap detail card ({dy}) at {w}x{h}"
            );
            assert!(
                dy + dh <= banner_y,
                "detail card ({}) overlaps banner ({banner_y}) at {w}x{h}",
                dy + dh
            );
            if h >= 360.0 {
                assert!(dh >= 70.0, "detail card too short at {w}x{h}: {dh}");
            }
        } else {
            assert!(
                h < 240.0,
                "detail card must be shown when logical_h >= 240.0 (got None at {w}x{h})"
            );
        }
    }

    assert!(
        detail_card_rect(&settings_panel_layout(800.0, 200.0)).is_none(),
        "ultra-short window must omit detail card instead of overlapping list rows"
    );

    let wrapped = wrap_detail_text(
        "Controls the expanded width of the Ourio workspace switcher sidebar in logical pixels.",
        32,
        2,
    );
    assert_eq!(wrapped.len(), 2);
    for line in &wrapped {
        assert!(
            line.chars().count() <= 32,
            "line exceeded max_chars: {line:?}"
        );
    }
    assert!(
        wrapped[1].ends_with('…'),
        "truncated 2-line wrap must end with ellipsis: {wrapped:?}"
    );
}
