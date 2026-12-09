//! Tests of the Ourio overlay painting helpers (moved out of `render.rs`).

use super::*;

#[test]
fn draw_opts_for_run_preserves_bold_and_italic_flags() {
    let run = DrawTextRun {
        x: 10.0,
        y: 20.0,
        text: "styled".to_owned(),
        color: [200, 210, 220, 255],
        font_size: 15.0,
        bold: true,
        italic: true,
    };
    let opts = draw_opts_for_run(&run);
    assert_eq!(opts.font_size, 15.0);
    assert_eq!(opts.color, [200, 210, 220, 255]);
    assert!(opts.bold);
    assert!(opts.italic);
}

#[test]
fn logical_cell_metrics_derives_scaled_dimensions_from_context() {
    let mut dim = ContextDimension::default();
    dim.cell.cell_width = 18;
    dim.cell.cell_height = 36;
    dim.font_size = 14.5;

    let (cw, ch, fs) = logical_cell_metrics(&dim, 2.0);
    assert_eq!(cw, 9.0);
    assert_eq!(ch, 18.0);
    assert_eq!(fs, 14.5);
}

#[test]
fn overview_panel_layout_computes_centered_bounds_and_visible_rows() {
    let layout = overview_panel_layout(1000.0, 600.0);
    assert_eq!(layout.width, 620.0);
    assert_eq!(layout.height, 330.0);
    assert_eq!(layout.x, 190.0);
    assert!(layout.max_visible_rows >= 8);
}

#[test]
fn overview_selection_highlight_prefers_selected_index_over_active_flag() {
    assert!(!is_overview_row_selected(0, Some(1), true));
    assert!(is_overview_row_selected(1, Some(1), false));
    assert!(is_overview_row_selected(0, None, true));
    assert!(!is_overview_row_selected(1, None, false));
}

#[test]
fn modal_occlusion_clips_intersecting_text_runs_and_preserves_disjoint_runs() {
    let modals = [(200.0, 100.0, 400.0, 250.0)];
    // Inside modal
    assert!(is_run_occluded_by_modals(220.0, 120.0, 40.0, 16.0, &modals));
    // Partially overlapping left edge of modal
    assert!(is_run_occluded_by_modals(180.0, 120.0, 40.0, 16.0, &modals));
    // Touching edge only (strictly to the left) -> not occluded
    assert!(!is_run_occluded_by_modals(
        160.0, 120.0, 40.0, 16.0, &modals
    ));
    // Completely above modal
    assert!(!is_run_occluded_by_modals(250.0, 40.0, 80.0, 16.0, &modals));
    // Empty modal list -> never occluded
    assert!(!is_run_occluded_by_modals(220.0, 120.0, 40.0, 16.0, &[]));
}

#[test]
fn sidebar_rect_follows_dock_side_width_and_mode() {
    use ourio_host::SidebarDock;

    // ui.sidebar_position = "left": anchored at x = 0 with the set width.
    assert_eq!(
        sidebar_rect(SidebarMode::Expanded, SidebarDock::Left, 220, 1000.0, 600.0),
        Some((0.0, 0.0, 220.0, 600.0))
    );
    // ui.sidebar_width_px replaces the former hardcoded width (220, now the default).
    assert_eq!(
        sidebar_rect(SidebarMode::Expanded, SidebarDock::Left, 640, 1000.0, 600.0),
        Some((0.0, 0.0, 640.0, 600.0))
    );
    // ui.sidebar_position = "right": x = logical_w - width.
    assert_eq!(
        sidebar_rect(
            SidebarMode::Expanded,
            SidebarDock::Right,
            300,
            1000.0,
            600.0
        ),
        Some((700.0, 0.0, 300.0, 600.0))
    );
    assert_eq!(
        sidebar_rect(SidebarMode::Compact, SidebarDock::Right, 300, 1000.0, 600.0),
        Some((948.0, 0.0, 52.0, 600.0))
    );
    // A window narrower than the sidebar never yields a negative origin.
    assert_eq!(
        sidebar_rect(SidebarMode::Expanded, SidebarDock::Right, 640, 400.0, 300.0),
        Some((0.0, 0.0, 640.0, 300.0))
    );
    // Hidden paints and occludes nothing, whatever the dock.
    for dock in [SidebarDock::Left, SidebarDock::Right] {
        assert_eq!(
            sidebar_rect(SidebarMode::Hidden, dock, 220, 1000.0, 600.0),
            None
        );
    }
}

#[test]
fn modal_rects_use_the_live_sidebar_settings_and_the_notice_banner() {
    use ourio_host::ourio_settings_adapter::{OurioSettings, SidebarPosition};
    use ourio_stack::EffectiveStackMode;

    let mut host = OurioFrontendHost::new(EffectiveStackMode::FullStack);
    assert!(active_modal_rects(&host, 1000.0, 600.0).is_empty());

    let mut settings = OurioSettings::default();
    settings.terminal.ourio.ui.sidebar_position = SidebarPosition::Right;
    settings.terminal.ourio.ui.sidebar_width_px = 320;
    let _ = host.runtime_mut().apply_settings_update(settings);
    assert!(
        active_modal_rects(&host, 1000.0, 600.0).is_empty(),
        "changing settings never opens the sidebar"
    );

    assert!(host.toggle_switcher());
    assert_eq!(
        active_modal_rects(&host, 1000.0, 600.0),
        vec![(680.0, 0.0, 320.0, 600.0)]
    );

    host.runtime_mut()
        .set_settings_notice(Some("notice".to_owned()));
    let rects = active_modal_rects(&host, 1000.0, 600.0);
    assert_eq!(rects.len(), 2);
    assert_eq!(rects[1], settings_notice_rect(6, 1000.0, 600.0));
    let (x, y, w, h) = settings_notice_rect(6, 1000.0, 600.0);
    assert!(x >= 0.0 && y >= 0.0 && x + w <= 1000.0 && y + h <= 600.0);
    assert_eq!(w, 6.0 * 7.5 + 20.0, "sized for the text");
}

#[test]
fn notice_banner_is_sized_for_its_text_and_never_wider_than_the_window() {
    use crate::ourio::settings_notice::NOTICE_MAX_CHARS;

    assert_eq!(settings_notice_capacity(1000.0), 128);
    assert_eq!(settings_notice_capacity(36.0), 0);
    assert_eq!(settings_notice_capacity(0.0), 0);

    // The longest line fits a window of 1536 logical pixels...
    let wide = NOTICE_MAX_CHARS as f32 * 7.5 + 36.0;
    assert_eq!(settings_notice_capacity(wide), NOTICE_MAX_CHARS);
    let (x, _, w, _) = settings_notice_rect(NOTICE_MAX_CHARS, wide, 600.0);
    assert_eq!((x, w), (8.0, wide - 16.0));

    // ...and in a narrower one the banner stops at the window edge.
    let (x, y, w, h) = settings_notice_rect(NOTICE_MAX_CHARS, 800.0, 600.0);
    assert_eq!((x, w), (8.0, 784.0));
    assert_eq!((y, h), (564.0, 28.0));
    let (x, _, w, _) = settings_notice_rect(10, 800.0, 600.0);
    assert_eq!(w, 95.0);
    assert_eq!(x, (800.0 - 95.0) * 0.5);
    assert_eq!(settings_notice_rect(10, 8.0, 10.0), (4.0, 0.0, 0.0, 10.0));
}

#[test]
fn a_narrow_window_keeps_the_start_of_the_line_and_the_elevated_count() {
    use ourio_stack::EffectiveStackMode;

    let line = "Ourio settings reload rejected: terminal.ourio.ui.sidebar_width_px ui_sidebar_width_out_of_range (kept previous settings); 2 elevated key(s) off safe defaults.";
    let mut host = OurioFrontendHost::new(EffectiveStackMode::FullStack);
    host.runtime_mut()
        .set_settings_notice(Some(line.to_owned()));

    // Wide enough: the rectangle is sized for the whole line.
    let wide = active_modal_rects(&host, 1600.0, 600.0);
    assert_eq!(
        wide,
        vec![settings_notice_rect(line.chars().count(), 1600.0, 600.0)]
    );

    // 800 px hold 101 characters: the banner is sized for the fitted line.
    assert_eq!(settings_notice_capacity(800.0), 101);
    let shown = fit_notice(line, 101);
    assert_eq!(shown.chars().count(), 101);
    assert!(
        shown.starts_with("Ourio settings reload rejected: terminal.ourio.ui.sidebar_")
    );
    assert!(shown.ends_with("…; 2 elevated key(s) off safe defaults."));
    assert_eq!(
        active_modal_rects(&host, 800.0, 600.0),
        vec![settings_notice_rect(101, 800.0, 600.0)]
    );
}
