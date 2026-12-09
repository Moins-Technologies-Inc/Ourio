//! Sugarloaf modal overlay painter for the in-terminal Ourio live settings panel
//! (`OUR-037` Slice C, `OD-C2` / `E650`).
//!
//! Zero work when the panel is closed or in `--plain` mode. Paint budget: `< 1 ms`.

use ourio_host::ourio_settings_adapter::{ApplyScope, SecurityImpact};
use ourio_host::settings_panel::{PanelInputMode, SECTIONS};
use rio_backend::sugarloaf::text::DrawOpts;
use rio_backend::sugarloaf::Sugarloaf;

use crate::ourio::render::OverlayPanelLayout;
use crate::ourio::OurioFrontendHost;

const PANEL_BG: [f32; 4] = [0.09, 0.10, 0.14, 0.97];
const PANEL_BORDER: [f32; 4] = [0.32, 0.56, 0.95, 0.90];
const TAB_ACTIVE_BG: [f32; 4] = [0.20, 0.36, 0.62, 0.95];
const TAB_IDLE_BG: [f32; 4] = [0.14, 0.16, 0.21, 0.90];
const ROW_SELECTED_BG: [f32; 4] = [0.18, 0.30, 0.50, 0.90];
const FILTER_BG: [f32; 4] = [0.13, 0.15, 0.20, 0.95];
const BANNER_WARN_BG: [f32; 4] = [0.36, 0.24, 0.08, 0.95];
const BANNER_ERR_BG: [f32; 4] = [0.42, 0.12, 0.14, 0.95];
const BANNER_OK_BG: [f32; 4] = [0.11, 0.32, 0.20, 0.95];
const CONFIRM_BG: [f32; 4] = [0.12, 0.10, 0.16, 0.98];
const CONFIRM_BORDER: [f32; 4] = [0.92, 0.62, 0.20, 0.95];

const TEXT_PRIMARY: [u8; 4] = [238, 241, 247, 255];
const TEXT_MUTED: [u8; 4] = [164, 174, 190, 255];
const TEXT_ACCENT: [u8; 4] = [132, 190, 255, 255];
const TEXT_WARN: [u8; 4] = [255, 206, 118, 255];

const PANEL_DEPTH: f32 = 0.07;
const PANEL_ORDER: u8 = 22;
const ROW_HEIGHT: f32 = 26.0;

/// Compute centered logical panel geometry for the live settings panel.
#[must_use]
pub fn settings_panel_layout(logical_w: f32, logical_h: f32) -> OverlayPanelLayout {
    let width = (logical_w * 0.76)
        .clamp(520.0, 960.0)
        .min((logical_w - 16.0).max(240.0));
    let height = (logical_h * 0.78)
        .clamp(320.0, 680.0)
        .min((logical_h - 16.0).max(200.0));
    let x = ((logical_w - width) * 0.5).max(8.0);
    let y = ((logical_h - height) * 0.5).max(8.0);
    let chrome_h = 152.0;
    let usable_rows_h = (height - chrome_h).max(ROW_HEIGHT);
    let max_visible_rows = (usable_rows_h / ROW_HEIGHT).floor().max(1.0) as usize;
    OverlayPanelLayout {
        x,
        y,
        width,
        height,
        max_visible_rows,
    }
}

/// Outer modal bounding rect registered in `active_modal_rects` to occlude
/// underlying terminal text runs while the settings panel is open.
#[must_use]
pub fn settings_panel_modal_rect(logical_w: f32, logical_h: f32) -> (f32, f32, f32, f32) {
    let layout = settings_panel_layout(logical_w, logical_h);
    (
        layout.x - 1.0,
        layout.y - 1.0,
        layout.width + 2.0,
        layout.height + 2.0,
    )
}

/// Paint the in-terminal live settings modal overlay onto `sugarloaf`.
///
/// Strict no-op when `host.is_plain()` or when the panel is closed.
pub fn paint_settings_panel(
    sugarloaf: &mut Sugarloaf,
    host: &OurioFrontendHost,
    logical_w: f32,
    logical_h: f32,
) {
    if host.is_plain() {
        return;
    }
    let Some(panel) = host.runtime().settings_panel() else {
        return;
    };
    if !panel.is_open() {
        return;
    }

    let span = tracing::debug_span!("ourio_settings_panel_paint");
    let _entered = span.enter();

    let layout = settings_panel_layout(logical_w, logical_h);
    let x = layout.x;
    let y = layout.y;
    let w = layout.width;
    let h = layout.height;

    // Outer border + dark modal backdrop
    sugarloaf.rounded_rect(
        None,
        x - 1.0,
        y - 1.0,
        w + 2.0,
        h + 2.0,
        PANEL_BORDER,
        PANEL_DEPTH,
        8.0,
        PANEL_ORDER,
    );
    sugarloaf.rounded_rect(
        None,
        x,
        y,
        w,
        h,
        PANEL_BG,
        PANEL_DEPTH,
        7.0,
        PANEL_ORDER + 1,
    );

    // Header bar
    let staged_count = panel.staged_ops().len();
    let mode_label = match panel.mode() {
        PanelInputMode::Browse => "BROWSE",
        PanelInputMode::FilterInput => "FILTER",
        PanelInputMode::InlineValueEdit => "EDIT",
        PanelInputMode::ConfirmElevated => "CONFIRM",
    };
    let header = if staged_count > 0 {
        format!("Ourio Settings  [{mode_label}]  ({staged_count} staged)")
    } else {
        format!("Ourio Settings  [{mode_label}]")
    };
    let title_opts = DrawOpts {
        font_size: 14.0,
        color: TEXT_PRIMARY,
        bold: true,
        ..DrawOpts::default()
    };
    sugarloaf
        .text_mut()
        .draw(x + 14.0, y + 12.0, &header, &title_opts);

    // Section tab strip (8 sections)
    let tab_y = y + 36.0;
    let tab_gap = 4.0;
    let tab_w = ((w - 28.0 - tab_gap * 7.0) / 8.0).max(40.0);
    let tab_opts = DrawOpts {
        font_size: 11.0,
        color: TEXT_PRIMARY,
        ..DrawOpts::default()
    };
    for (idx, sec) in SECTIONS.iter().enumerate() {
        let tx = x + 14.0 + (idx as f32) * (tab_w + tab_gap);
        let bg = if idx == panel.active_section_index() && panel.filter_query().is_empty()
        {
            TAB_ACTIVE_BG
        } else {
            TAB_IDLE_BG
        };
        sugarloaf.rounded_rect(
            None,
            tx,
            tab_y,
            tab_w,
            22.0,
            bg,
            PANEL_DEPTH,
            4.0,
            PANEL_ORDER + 2,
        );
        sugarloaf
            .text_mut()
            .draw(tx + 6.0, tab_y + 5.0, sec.label, &tab_opts);
    }

    // Filter bar
    let filter_y = y + 66.0;
    sugarloaf.rounded_rect(
        None,
        x + 14.0,
        filter_y,
        (w - 28.0).max(40.0),
        24.0,
        FILTER_BG,
        PANEL_DEPTH,
        4.0,
        PANEL_ORDER + 2,
    );
    let filter_text = if panel.mode() == PanelInputMode::FilterInput {
        format!("Filter: {}_", panel.filter_query())
    } else if !panel.filter_query().is_empty() {
        format!("Filter: {}  ('/' edit)", panel.filter_query())
    } else {
        "Press '/' to filter all 52 settings...".to_owned()
    };
    let filter_opts = DrawOpts {
        font_size: 12.0,
        color: if panel.mode() == PanelInputMode::FilterInput {
            TEXT_ACCENT
        } else {
            TEXT_MUTED
        },
        ..DrawOpts::default()
    };
    sugarloaf
        .text_mut()
        .draw(x + 22.0, filter_y + 5.0, &filter_text, &filter_opts);

    // Scrollable key list
    let rows = panel.visible_rows();
    let max_rows = layout.max_visible_rows;
    let selected = panel.selected_row_index();
    let start = if selected >= max_rows {
        selected + 1 - max_rows
    } else {
        0
    };
    let list_y = y + 98.0;
    let row_opts = DrawOpts {
        font_size: 12.0,
        color: TEXT_PRIMARY,
        ..DrawOpts::default()
    };
    let badge_opts = DrawOpts {
        font_size: 11.0,
        color: TEXT_WARN,
        ..DrawOpts::default()
    };

    for (vis_idx, row) in rows.iter().skip(start).take(max_rows).enumerate() {
        let ry = list_y + (vis_idx as f32) * ROW_HEIGHT;
        if row.is_selected {
            sugarloaf.rounded_rect(
                None,
                x + 12.0,
                ry - 2.0,
                (w - 24.0).max(20.0),
                ROW_HEIGHT - 2.0,
                ROW_SELECTED_BG,
                PANEL_DEPTH,
                4.0,
                PANEL_ORDER + 2,
            );
        }
        let dirty_mark = if row.is_dirty { "* " } else { "  " };
        let value_text = if panel.mode() == PanelInputMode::InlineValueEdit
            && panel.inline_key() == Some(row.key.as_str())
        {
            format!("[{}_]", panel.inline_buffer())
        } else {
            row.display_value.clone()
        };
        let scope_tag = match row.apply_scope {
            ApplyScope::Live => "Live",
            ApplyScope::NextWindow => "NextWin",
            ApplyScope::NextSession => "NextSes",
        };
        let sec_tag = if row.is_read_only {
            " [RO]"
        } else if row.security_impact == SecurityImpact::Elevated {
            " [ELEV]"
        } else {
            ""
        };
        let line = format!("{dirty_mark}{} = {}", row.short_key, value_text);
        sugarloaf
            .text_mut()
            .draw(x + 16.0, ry + 4.0, &line, &row_opts);

        let badge = format!("[{scope_tag}]{sec_tag}");
        let badge_x = (x + w - 130.0).max(x + 240.0);
        sugarloaf
            .text_mut()
            .draw(badge_x, ry + 4.0, &badge, &badge_opts);
    }

    // Status / error / external-reload banner above footer
    let banner_y = y + h - 48.0;
    if let Some((bg, msg)) = panel
        .error_message()
        .map(|m| (BANNER_ERR_BG, m))
        .or_else(|| panel.external_change_banner().map(|m| (BANNER_WARN_BG, m)))
        .or_else(|| panel.status_message().map(|m| (BANNER_OK_BG, m)))
    {
        sugarloaf.rounded_rect(
            None,
            x + 14.0,
            banner_y,
            (w - 28.0).max(40.0),
            20.0,
            bg,
            PANEL_DEPTH,
            4.0,
            PANEL_ORDER + 3,
        );
        let msg_opts = DrawOpts {
            font_size: 11.0,
            color: TEXT_PRIMARY,
            ..DrawOpts::default()
        };
        sugarloaf
            .text_mut()
            .draw(x + 20.0, banner_y + 4.0, msg, &msg_opts);
    }

    // Footer keybind hints
    let footer_opts = DrawOpts {
        font_size: 11.0,
        color: TEXT_MUTED,
        ..DrawOpts::default()
    };
    sugarloaf.text_mut().draw(
        x + 14.0,
        y + h - 22.0,
        "Tab:Section  Up/Down:Move  Enter:Edit  /:Filter  r:Reset  Ctrl+S:Save  o:Rio config  Esc:Close",
        &footer_opts,
    );

    // Elevated confirmation overlay
    if panel.mode() == PanelInputMode::ConfirmElevated {
        if let Some(prompt) = panel.pending_confirm() {
            let cw = (w * 0.82).clamp(320.0, 620.0);
            let ch = 150.0_f32.min(h - 40.0).max(100.0);
            let cx = x + (w - cw) * 0.5;
            let cy = y + (h - ch) * 0.5;
            sugarloaf.rounded_rect(
                None,
                cx - 1.0,
                cy - 1.0,
                cw + 2.0,
                ch + 2.0,
                CONFIRM_BORDER,
                PANEL_DEPTH,
                8.0,
                PANEL_ORDER + 4,
            );
            sugarloaf.rounded_rect(
                None,
                cx,
                cy,
                cw,
                ch,
                CONFIRM_BG,
                PANEL_DEPTH,
                7.0,
                PANEL_ORDER + 5,
            );
            let warn_title = DrawOpts {
                font_size: 13.0,
                color: TEXT_WARN,
                bold: true,
                ..DrawOpts::default()
            };
            sugarloaf.text_mut().draw(
                cx + 14.0,
                cy + 14.0,
                "Confirm Elevated Security Settings Change",
                &warn_title,
            );
            let keys_summary = if !prompt.keys.is_empty() {
                format!("Elevated keys: {}", prompt.keys.join(", "))
            } else {
                format!("Security notices: {}", prompt.notices.len())
            };
            sugarloaf
                .text_mut()
                .draw(cx + 14.0, cy + 44.0, &keys_summary, &row_opts);
            sugarloaf.text_mut().draw(
                cx + 14.0,
                cy + ch - 28.0,
                "Press [y] or [Enter] to save, [n] or [Esc] to cancel.",
                &warn_title,
            );
        }
    }
}
