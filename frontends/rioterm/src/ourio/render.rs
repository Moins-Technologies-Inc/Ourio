//! `Sugarloaf` overlay painter for Ourio `RenderFrame` draw lists, workspace
//! switcher sidebar, fuzzy workspace overview, and scoped history search palette.

use ourio_host::{DrawTextRun, SidebarDock, SidebarMode, SugarloafDrawList};
use rio_backend::sugarloaf::text::DrawOpts;
use rio_backend::sugarloaf::Sugarloaf;

use crate::layout::ContextDimension;
use crate::ourio::settings_notice::fit_notice;
use crate::ourio::OurioFrontendHost;

const SIDEBAR_BG: [f32; 4] = [0.09, 0.10, 0.13, 0.94];
const SIDEBAR_ACTIVE_BG: [f32; 4] = [0.20, 0.34, 0.56, 0.90];
const PALETTE_BG: [f32; 4] = [0.10, 0.11, 0.15, 0.96];
const PALETTE_BORDER: [f32; 4] = [0.32, 0.56, 0.95, 0.85];
const OVERLAY_TEXT: [u8; 4] = [235, 238, 244, 255];
const OVERLAY_MUTED_TEXT: [u8; 4] = [164, 174, 190, 255];
const OVERLAY_DEPTH: f32 = 0.08;
const OVERLAY_ORDER: u8 = 18;
const SIDEBAR_COMPACT_WIDTH: f32 = 52.0;
const DEFAULT_CELL_W: f32 = 8.0;
const DEFAULT_CELL_H: f32 = 16.0;
const DEFAULT_FONT_SIZE: f32 = 13.0;

/// Resolved centered overlay panel geometry in logical pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OverlayPanelLayout {
    /// Panel logical X origin.
    pub x: f32,
    /// Panel logical Y origin.
    pub y: f32,
    /// Panel logical width.
    pub width: f32,
    /// Panel logical height.
    pub height: f32,
    /// Maximum number of item rows that fit inside the panel.
    pub max_visible_rows: usize,
}

/// Derive logical `(cell_w, cell_h, font_size)` from Rio's [`ContextDimension`]
/// and `scale_factor`.
#[must_use]
pub fn logical_cell_metrics(
    dim: &ContextDimension,
    scale_factor: f32,
) -> (f32, f32, f32) {
    let safe_scale = if scale_factor > 0.0 {
        scale_factor
    } else {
        1.0
    };
    let cell_w = if dim.cell.cell_width > 0 {
        dim.cell.cell_width as f32 / safe_scale
    } else {
        DEFAULT_CELL_W
    };
    let cell_h = if dim.cell.cell_height > 0 {
        dim.cell.cell_height as f32 / safe_scale
    } else {
        DEFAULT_CELL_H
    };
    let font_size = if dim.font_size > 0.0 {
        dim.font_size
    } else {
        DEFAULT_FONT_SIZE
    };
    (cell_w, cell_h, font_size)
}

/// Build `Sugarloaf` [`DrawOpts`] preserving bold and italic flags from a
/// [`DrawTextRun`].
#[must_use]
pub fn draw_opts_for_run(run: &DrawTextRun) -> DrawOpts {
    DrawOpts {
        font_size: run.font_size,
        color: run.color,
        bold: run.bold,
        italic: run.italic,
        ..DrawOpts::default()
    }
}

/// Compute centered logical panel geometry for the workspace fuzzy overview.
#[must_use]
pub fn overview_panel_layout(logical_w: f32, logical_h: f32) -> OverlayPanelLayout {
    let width = (logical_w * 0.62).clamp(340.0, 720.0);
    let height = (logical_h * 0.55).clamp(200.0, 440.0);
    let x = ((logical_w - width) * 0.5).max(8.0);
    let y = (logical_h * 0.12).max(16.0);
    let usable_rows_h = (height - 52.0).max(0.0);
    let max_visible_rows = (usable_rows_h / 28.0).floor() as usize;
    OverlayPanelLayout {
        x,
        y,
        width,
        height,
        max_visible_rows,
    }
}

/// Return `true` when overview row `idx` should be highlighted as the keyboard
/// selection target (falling back to `is_active` when no selection is present).
#[must_use]
pub const fn is_overview_row_selected(
    idx: usize,
    selected_idx: Option<usize>,
    is_active: bool,
) -> bool {
    match selected_idx {
        Some(sel) => sel == idx,
        None => is_active,
    }
}

/// Return `true` if a text run bounding box `(run_x, run_y, run_w, run_h)`
/// intersects any active modal backdrop rectangle `(mx, my, mw, mh)`.
#[must_use]
pub fn is_run_occluded_by_modals(
    run_x: f32,
    run_y: f32,
    run_w: f32,
    run_h: f32,
    modal_rects: &[(f32, f32, f32, f32)],
) -> bool {
    if run_w <= 0.0 || run_h <= 0.0 {
        return false;
    }
    let rx2 = run_x + run_w;
    let ry2 = run_y + run_h;
    modal_rects.iter().any(|&(mx, my, mw, mh)| {
        if mw <= 0.0 || mh <= 0.0 {
            return false;
        }
        let mx2 = mx + mw;
        let my2 = my + mh;
        run_x < mx2 && rx2 > mx && run_y < my2 && ry2 > my
    })
}

fn history_palette_rect(logical_w: f32, logical_h: f32) -> (f32, f32, f32, f32) {
    let panel_w = (logical_w * 0.6).clamp(320.0, 680.0);
    let panel_h = (logical_h * 0.45).clamp(180.0, 360.0);
    let x = ((logical_w - panel_w) * 0.5).max(8.0);
    let y = (logical_h * 0.14).max(16.0);
    (x, y, panel_w, panel_h)
}

/// Rectangle `(x, y, width, height)` of the open workspace sidebar, or `None`
/// while it is hidden. `width_px` is `ui.sidebar_width_px`; `dock` is
/// `ui.sidebar_position`.
pub fn sidebar_rect(
    mode: SidebarMode,
    dock: SidebarDock,
    width_px: u16,
    logical_w: f32,
    logical_h: f32,
) -> Option<(f32, f32, f32, f32)> {
    let width = match mode {
        SidebarMode::Hidden => return None,
        SidebarMode::Compact => SIDEBAR_COMPACT_WIDTH,
        SidebarMode::Expanded => f32::from(width_px),
    };
    let x = match dock {
        SidebarDock::Left => 0.0,
        SidebarDock::Right => (logical_w - width).max(0.0),
    };
    Some((x, 0.0, width, logical_h))
}

/// Assumed advance of one banner character at the banner's 12 px font.
const NOTICE_CHAR_W: f32 = 7.5;
/// Horizontal padding inside the banner, both sides together.
const NOTICE_PAD_W: f32 = 20.0;

/// Number of banner characters that fit a window `logical_w` wide.
pub fn settings_notice_capacity(logical_w: f32) -> usize {
    let usable = (logical_w - 16.0 - NOTICE_PAD_W).max(0.0);
    (usable / NOTICE_CHAR_W).floor() as usize
}

/// Rectangle of the one-line settings notice banner (bottom edge), sized for
/// `text_chars` characters and never wider than the window.
pub fn settings_notice_rect(
    text_chars: usize,
    logical_w: f32,
    logical_h: f32,
) -> (f32, f32, f32, f32) {
    let wanted = text_chars as f32 * NOTICE_CHAR_W + NOTICE_PAD_W;
    let width = wanted.min((logical_w - 16.0).max(0.0));
    let height = 28.0_f32.min(logical_h);
    let x = ((logical_w - width) * 0.5).max(0.0);
    let y = (logical_h - height - 8.0).max(0.0);
    (x, y, width, height)
}

fn active_modal_rects(
    host: &OurioFrontendHost,
    logical_w: f32,
    logical_h: f32,
) -> Vec<(f32, f32, f32, f32)> {
    let mut rects = Vec::new();
    let Some(ws) = host.runtime().workspace() else {
        return rects;
    };
    if let Some(rect) = sidebar_rect(
        ws.sidebar_mode(),
        ws.sidebar_dock(),
        ws.sidebar_width_px(),
        logical_w,
        logical_h,
    ) {
        rects.push(rect);
    }
    if ws.is_overview_open() {
        let layout = overview_panel_layout(logical_w, logical_h);
        rects.push((
            layout.x - 1.0,
            layout.y - 1.0,
            layout.width + 2.0,
            layout.height + 2.0,
        ));
    }
    if ws.is_history_palette_open() {
        let (x, y, w, h) = history_palette_rect(logical_w, logical_h);
        rects.push((x - 1.0, y - 1.0, w + 2.0, h + 2.0));
    }
    if host.is_settings_panel_open() {
        rects.push(crate::ourio::render_settings::settings_panel_modal_rect(
            logical_w, logical_h,
        ));
    }
    if let Some(notice) = host.settings_notice() {
        let shown = fit_notice(notice, settings_notice_capacity(logical_w));
        rects.push(settings_notice_rect(
            shown.chars().count(),
            logical_w,
            logical_h,
        ));
    }
    rects
}

#[cfg(test)]
pub(crate) fn active_modal_rects_for_test(
    host: &OurioFrontendHost,
    logical_w: f32,
    logical_h: f32,
) -> Vec<(f32, f32, f32, f32)> {
    active_modal_rects(host, logical_w, logical_h)
}

/// Paint Ourio's active `RenderFrame` surface and/or workspace/overview/history
/// overlays onto `sugarloaf`.
///
/// Strict no-op when `host.is_plain()` or when no Ourio overlay is active.
pub fn paint_ourio_overlay(
    sugarloaf: &mut Sugarloaf,
    host: &OurioFrontendHost,
    window_size: (f32, f32),
    scale_factor: f32,
    dim: ContextDimension,
) {
    if host.is_plain() || !host.runtime().has_visual_overlay() {
        return;
    }

    let safe_scale = if scale_factor > 0.0 {
        scale_factor
    } else {
        1.0
    };
    let logical_w = window_size.0 / safe_scale;
    let logical_h = window_size.1 / safe_scale;
    let (cell_w, cell_h, font_size) = logical_cell_metrics(&dim, safe_scale);

    let modal_rects = active_modal_rects(host, logical_w, logical_h);

    if let Some(draw_list) = host
        .runtime()
        .build_overlay_draw_list(cell_w, cell_h, font_size)
    {
        paint_renderframe_draw_list(sugarloaf, &draw_list, cell_w, cell_h, &modal_rects);
    }

    paint_workspace_sidebar(sugarloaf, host, logical_w, logical_h);
    paint_workspace_overview(sugarloaf, host, logical_w, logical_h);
    paint_history_palette(sugarloaf, host, logical_w, logical_h);
    crate::ourio::render_settings::paint_settings_panel(
        sugarloaf, host, logical_w, logical_h,
    );
    paint_settings_notice(sugarloaf, host, logical_w, logical_h);
}

fn paint_settings_notice(
    sugarloaf: &mut Sugarloaf,
    host: &OurioFrontendHost,
    logical_w: f32,
    logical_h: f32,
) {
    let Some(notice) = host.settings_notice() else {
        return;
    };
    // A window too narrow for the line keeps its start and the elevated count.
    let shown = fit_notice(notice, settings_notice_capacity(logical_w));
    let (x, y, width, height) =
        settings_notice_rect(shown.chars().count(), logical_w, logical_h);
    sugarloaf.rounded_rect(
        None,
        x,
        y,
        width,
        height,
        PALETTE_BG,
        OVERLAY_DEPTH,
        4.0,
        OVERLAY_ORDER,
    );
    let opts = DrawOpts {
        font_size: 12.0,
        color: OVERLAY_TEXT,
        ..DrawOpts::default()
    };
    sugarloaf.text_mut().draw(x + 10.0, y + 7.0, &shown, &opts);
}

fn paint_renderframe_draw_list(
    sugarloaf: &mut Sugarloaf,
    draw_list: &SugarloafDrawList,
    cell_w: f32,
    cell_h: f32,
    modal_rects: &[(f32, f32, f32, f32)],
) {
    for rect in &draw_list.bg_rects {
        sugarloaf.rect(
            None,
            rect.x,
            rect.y,
            rect.width,
            rect.height,
            rect.color,
            rect.depth,
            rect.order,
        );
    }

    for rect in &draw_list.selection_rects {
        sugarloaf.rect(
            None,
            rect.x,
            rect.y,
            rect.width,
            rect.height,
            rect.color,
            rect.depth,
            rect.order,
        );
    }

    for rect in &draw_list.search_rects {
        sugarloaf.rect(
            None,
            rect.x,
            rect.y,
            rect.width,
            rect.height,
            rect.color,
            rect.depth,
            rect.order,
        );
    }

    for run in &draw_list.text_runs {
        let run_w = (run.text.chars().count().max(1) as f32) * cell_w;
        if is_run_occluded_by_modals(run.x, run.y, run_w, cell_h, modal_rects) {
            continue;
        }
        let opts = draw_opts_for_run(run);
        sugarloaf.text_mut().draw(run.x, run.y, &run.text, &opts);
    }

    for border in &draw_list.pane_borders {
        if border.corner_radius > 0.0 {
            sugarloaf.rounded_rect(
                None,
                border.x,
                border.y,
                border.width,
                border.height,
                border.color,
                border.depth,
                border.corner_radius,
                border.order,
            );
        } else {
            sugarloaf.rect(
                None,
                border.x,
                border.y,
                border.width,
                border.height,
                border.color,
                border.depth,
                border.order,
            );
        }
    }

    if let Some(cursor) = draw_list.cursor {
        if cursor.visible {
            sugarloaf.rect(
                None,
                cursor.x,
                cursor.y,
                cursor.width,
                cursor.height,
                cursor.color,
                0.06,
                10,
            );
        }
    }
}

fn paint_workspace_sidebar(
    sugarloaf: &mut Sugarloaf,
    host: &OurioFrontendHost,
    logical_w: f32,
    logical_h: f32,
) {
    let Some(ws) = host.runtime().workspace() else {
        return;
    };
    let Some((x, _, width, _)) = sidebar_rect(
        ws.sidebar_mode(),
        ws.sidebar_dock(),
        ws.sidebar_width_px(),
        logical_w,
        logical_h,
    ) else {
        return;
    };

    sugarloaf.rect(
        None,
        x,
        0.0,
        width,
        logical_h,
        SIDEBAR_BG,
        OVERLAY_DEPTH,
        OVERLAY_ORDER,
    );

    let title_opts = DrawOpts {
        font_size: 12.0,
        color: OVERLAY_MUTED_TEXT,
        ..DrawOpts::default()
    };
    let header = if ws.sidebar_mode() == SidebarMode::Compact {
        "WS"
    } else {
        "Workspaces"
    };
    sugarloaf
        .text_mut()
        .draw(x + 10.0, 12.0, header, &title_opts);

    let item_opts = DrawOpts {
        font_size: 13.0,
        color: OVERLAY_TEXT,
        ..DrawOpts::default()
    };
    for (idx, entry) in ws.sidebar_entries().iter().enumerate() {
        let y = 38.0 + (idx as f32) * 28.0;
        if y + 24.0 > logical_h {
            break;
        }
        if entry.is_active {
            sugarloaf.rounded_rect(
                None,
                x + 6.0,
                y - 3.0,
                (width - 12.0).max(8.0),
                24.0,
                SIDEBAR_ACTIVE_BG,
                OVERLAY_DEPTH,
                4.0,
                OVERLAY_ORDER,
            );
        }
        sugarloaf
            .text_mut()
            .draw(x + 12.0, y, &entry.label, &item_opts);
    }
}

fn paint_workspace_overview(
    sugarloaf: &mut Sugarloaf,
    host: &OurioFrontendHost,
    logical_w: f32,
    logical_h: f32,
) {
    let Some(ws) = host.runtime().workspace() else {
        return;
    };
    if !ws.is_overview_open() {
        return;
    }

    let layout = overview_panel_layout(logical_w, logical_h);
    sugarloaf.rounded_rect(
        None,
        layout.x - 1.0,
        layout.y - 1.0,
        layout.width + 2.0,
        layout.height + 2.0,
        PALETTE_BORDER,
        OVERLAY_DEPTH,
        8.0,
        OVERLAY_ORDER,
    );
    sugarloaf.rounded_rect(
        None,
        layout.x,
        layout.y,
        layout.width,
        layout.height,
        PALETTE_BG,
        OVERLAY_DEPTH,
        7.0,
        OVERLAY_ORDER + 1,
    );

    let header_opts = DrawOpts {
        font_size: 13.0,
        color: OVERLAY_TEXT,
        bold: true,
        ..DrawOpts::default()
    };
    let query = ws.overview_filter_query();
    let header_text = if query.is_empty() {
        "Workspace Overview (type to filter)..."
    } else {
        query
    };
    sugarloaf.text_mut().draw(
        layout.x + 14.0,
        layout.y + 14.0,
        header_text,
        &header_opts,
    );

    let item_opts = DrawOpts {
        font_size: 13.0,
        color: OVERLAY_TEXT,
        ..DrawOpts::default()
    };
    let selected_idx = ws.overview_selected_index();
    for (idx, item) in ws
        .overview_items()
        .iter()
        .take(layout.max_visible_rows)
        .enumerate()
    {
        let row_y = layout.y + 44.0 + (idx as f32) * 28.0;
        if is_overview_row_selected(idx, selected_idx, item.is_active) {
            sugarloaf.rounded_rect(
                None,
                layout.x + 10.0,
                row_y - 3.0,
                (layout.width - 20.0).max(8.0),
                24.0,
                SIDEBAR_ACTIVE_BG,
                OVERLAY_DEPTH,
                4.0,
                OVERLAY_ORDER + 2,
            );
        }
        sugarloaf
            .text_mut()
            .draw(layout.x + 16.0, row_y, &item.label, &item_opts);
    }
}

fn paint_history_palette(
    sugarloaf: &mut Sugarloaf,
    host: &OurioFrontendHost,
    logical_w: f32,
    logical_h: f32,
) {
    let Some(ws) = host.runtime().workspace() else {
        return;
    };
    if !ws.is_history_palette_open() {
        return;
    }

    let (x, y, panel_w, panel_h) = history_palette_rect(logical_w, logical_h);

    sugarloaf.rounded_rect(
        None,
        x - 1.0,
        y - 1.0,
        panel_w + 2.0,
        panel_h + 2.0,
        PALETTE_BORDER,
        OVERLAY_DEPTH,
        8.0,
        OVERLAY_ORDER,
    );
    sugarloaf.rounded_rect(
        None,
        x,
        y,
        panel_w,
        panel_h,
        PALETTE_BG,
        OVERLAY_DEPTH,
        7.0,
        OVERLAY_ORDER + 1,
    );

    let header_opts = DrawOpts {
        font_size: 13.0,
        color: OVERLAY_TEXT,
        ..DrawOpts::default()
    };
    let query_display = if ws.history_ui().query().is_empty() {
        "History Search (scoped)..."
    } else {
        ws.history_ui().query()
    };
    sugarloaf
        .text_mut()
        .draw(x + 14.0, y + 14.0, query_display, &header_opts);
}

#[cfg(test)]
#[path = "render_tests.rs"]
mod tests;
