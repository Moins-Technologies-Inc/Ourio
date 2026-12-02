//! Renderer-agnostic `SugarloafDrawList` primitives and builder translating
//! `RenderSurface` snapshots, pane borders, selection highlights, cross-pane
//! search highlights, and validated graphics placements into draw commands.

use ourio_renderframe::records::{
    ATTR_BOLD, ATTR_DIM, ATTR_HIDDEN, ATTR_ITALIC, ATTR_REVERSE, CursorShape,
    PANE_FLOATING, PANE_FOCUSED, PANE_PLUGIN_UI, PANE_POPUP, PaneRect, WireColor,
};
use ourio_renderframe::resize::IntegrationMode;
use ourio_renderframe::surface::SurfaceSnapshot;
use ourio_renderframe_parity::{
    CompositeLayerKind, CrossPaneSearcher, GraphicsCompositor, NormalizedSelection,
    PaneTarget, SelectionEngine, SelectionMode,
};

const DEFAULT_FG_RGBA: [u8; 4] = [0xEA, 0xEC, 0xF0, 0xFF];
const DEFAULT_BG_RGBA: [f32; 4] = [0.09, 0.10, 0.12, 1.0];
const CURSOR_RGBA: [f32; 4] = [0.85, 0.90, 1.0, 0.90];
const SELECTION_RGBA: [f32; 4] = [0.24, 0.48, 0.86, 0.42];
const SEARCH_MATCH_RGBA: [f32; 4] = [0.85, 0.68, 0.22, 0.38];
const SEARCH_CURRENT_RGBA: [f32; 4] = [0.98, 0.56, 0.16, 0.62];
const BORDER_FOCUSED_RGBA: [f32; 4] = [0.32, 0.60, 0.98, 0.95];
const BORDER_FLOATING_RGBA: [f32; 4] = [0.68, 0.48, 0.96, 0.95];
const BORDER_POPUP_RGBA: [f32; 4] = [0.96, 0.72, 0.28, 0.95];
const BORDER_PLUGIN_RGBA: [f32; 4] = [0.24, 0.80, 0.68, 0.95];
const BORDER_TILED_RGBA: [f32; 4] = [0.28, 0.31, 0.37, 0.80];
const BORDER_THICKNESS: f32 = 2.0;

/// Renderer-agnostic filled or rounded rectangle for `Sugarloaf` painting.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DrawRect {
    /// Logical X coordinate.
    pub x: f32,
    /// Logical Y coordinate.
    pub y: f32,
    /// Logical width.
    pub width: f32,
    /// Logical height.
    pub height: f32,
    /// Normalized RGBA color (`0.0..=1.0`).
    pub color: [f32; 4],
    /// Z depth passed to `Sugarloaf`.
    pub depth: f32,
    /// Draw order layer passed to `Sugarloaf`.
    pub order: u8,
    /// Corner radius (`0.0` for sharp rects).
    pub corner_radius: f32,
}

/// Renderer-agnostic styled text run for `Sugarloaf::text_mut().draw(...)`.
#[derive(Debug, Clone, PartialEq)]
pub struct DrawTextRun {
    /// Logical X coordinate.
    pub x: f32,
    /// Logical Y coordinate.
    pub y: f32,
    /// UTF-8 text payload.
    pub text: String,
    /// 8-bit RGBA text color.
    pub color: [u8; 4],
    /// Font size in logical pixels.
    pub font_size: f32,
    /// Bold styling flag.
    pub bold: bool,
    /// Italic styling flag.
    pub italic: bool,
}

/// Renderer-agnostic cursor rectangle and shape descriptor.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DrawCursor {
    /// Logical X coordinate.
    pub x: f32,
    /// Logical Y coordinate.
    pub y: f32,
    /// Logical cursor width.
    pub width: f32,
    /// Logical cursor height.
    pub height: f32,
    /// Cursor glyph shape.
    pub shape: CursorShape,
    /// Normalized RGBA color.
    pub color: [f32; 4],
    /// Whether the cursor is visible.
    pub visible: bool,
}

/// Renderer-agnostic z-ordered graphics placement descriptor.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DrawGraphicsPlacement {
    /// Resident image identifier.
    pub image_id: u64,
    /// Placement identifier.
    pub placement_id: u64,
    /// Logical X coordinate.
    pub x: f32,
    /// Logical Y coordinate.
    pub y: f32,
    /// Logical width.
    pub width: f32,
    /// Logical height.
    pub height: f32,
    /// Z-index layer.
    pub z: i32,
}

/// Complete renderer-agnostic draw list consumed by `frontends/rioterm/src/ourio/render.rs`.
#[derive(Debug, Clone, PartialEq)]
pub struct SugarloafDrawList {
    /// Background cell and panel rectangles.
    pub bg_rects: Vec<DrawRect>,
    /// Hollow 4-edge pane border rectangles styled by focus/floating/popup/plugin flags.
    pub pane_borders: Vec<DrawRect>,
    /// Selection highlight rectangles.
    pub selection_rects: Vec<DrawRect>,
    /// Cross-pane search match rectangles.
    pub search_rects: Vec<DrawRect>,
    /// Coalesced text runs with foreground colors and style flags.
    pub text_runs: Vec<DrawTextRun>,
    /// Active cursor geometry, if visible.
    pub cursor: Option<DrawCursor>,
    /// Z-ordered graphics placements validated by [`GraphicsCompositor`].
    pub graphics: Vec<DrawGraphicsPlacement>,
    /// Integration transport mode active when this draw list was generated.
    pub active_mode: IntegrationMode,
}

/// Build a renderer-agnostic [`SugarloafDrawList`] from surface, compositor,
/// selection, and search state using logical cell metrics `(cell_w, cell_h, font_size)`.
#[expect(
    clippy::too_many_arguments,
    reason = "internal draw-list builder takes borrowed state slices and logical cell metrics directly"
)]
#[must_use]
pub(crate) fn build_draw_list_from_state(
    snap: &SurfaceSnapshot<'_>,
    graphics_compositor: &GraphicsCompositor,
    selection: &SelectionEngine,
    searcher: &CrossPaneSearcher,
    active_mode: IntegrationMode,
    cell_w: f32,
    cell_h: f32,
    font_size: f32,
) -> SugarloafDrawList {
    let cols = snap.cols();
    let rows = snap.rows();
    let cw = cell_w.max(1.0);
    let ch = cell_h.max(1.0);

    let mut bg_rects = Vec::new();
    let mut text_runs = Vec::new();

    for row in 0..rows {
        let y = f32::from(row) * ch;
        let mut active_run: Option<DrawTextRun> = None;

        for col in 0..cols {
            let Some(cell) = snap.cell(col, row) else {
                continue;
            };
            // Skip wide-character continuation cells so width==2 cells are not
            // double-painted or split with spurious NUL/space glyphs.
            if cell.width == 0 {
                continue;
            }

            let x = f32::from(col) * cw;
            let reverse = (cell.attrs & ATTR_REVERSE) != 0;
            let (fg_wire, bg_wire) = if reverse {
                (cell.bg, cell.fg)
            } else {
                (cell.fg, cell.bg)
            };

            if bg_wire != WireColor::Default || reverse {
                let bg_rgba = resolve_bg_rgba(bg_wire);
                bg_rects.push(DrawRect {
                    x,
                    y,
                    width: cw * f32::from(cell.width.max(1)),
                    height: ch,
                    color: bg_rgba,
                    depth: 0.0,
                    order: 2,
                    corner_radius: 0.0,
                });
            }

            let is_hidden = (cell.attrs & ATTR_HIDDEN) != 0;
            let is_blank = cell.cluster.is_none() && cell.ch == ' ';
            if is_hidden || is_blank {
                if let Some(run) = active_run.take() {
                    text_runs.push(run);
                }
                continue;
            }

            let fg_rgba = resolve_fg_rgba(fg_wire, (cell.attrs & ATTR_DIM) != 0);
            let bold = (cell.attrs & ATTR_BOLD) != 0;
            let italic = (cell.attrs & ATTR_ITALIC) != 0;

            let can_extend = active_run.as_ref().is_some_and(|run| {
                run.color == fg_rgba && run.bold == bold && run.italic == italic
            });
            if can_extend {
                if let Some(run) = active_run.as_mut() {
                    if let Some(cluster) = cell.cluster.as_deref() {
                        run.text.push_str(cluster);
                    } else {
                        run.text.push(cell.ch);
                    }
                }
            } else {
                if let Some(run) = active_run.take() {
                    text_runs.push(run);
                }
                let mut text = String::new();
                if let Some(cluster) = cell.cluster.as_deref() {
                    text.push_str(cluster);
                } else {
                    text.push(cell.ch);
                }
                active_run = Some(DrawTextRun {
                    x,
                    y,
                    text,
                    color: fg_rgba,
                    font_size,
                    bold,
                    italic,
                });
            }
        }

        if let Some(run) = active_run.take() {
            text_runs.push(run);
        }
    }

    let mut pane_borders = Vec::with_capacity(snap.panes().len().saturating_mul(4));
    for pane in snap.panes() {
        push_pane_border_edges(&mut pane_borders, *pane, cw, ch);
    }

    let selection_rects = selection
        .current()
        .map(|sel| build_selection_rects(sel, cw, ch))
        .unwrap_or_default();

    let search_rects = build_search_rects(snap.panes(), searcher, cw, ch);

    let cur = snap.cursor();
    let cursor = if cur.visible {
        let (width, height, y_offset) = match cur.shape {
            CursorShape::Beam => ((cw * 0.15).max(2.0), ch, 0.0),
            CursorShape::Underline => {
                (cw, (ch * 0.15).max(2.0), ch - (ch * 0.15).max(2.0))
            }
            CursorShape::Block | CursorShape::Default => (cw, ch, 0.0),
        };
        Some(DrawCursor {
            x: f32::from(cur.x) * cw,
            y: f32::from(cur.y) * ch + y_offset,
            width,
            height,
            shape: cur.shape,
            color: CURSOR_RGBA,
            visible: true,
        })
    } else {
        None
    };

    let graphics = build_graphics_placements(graphics_compositor, snap.panes(), cw, ch);

    SugarloafDrawList {
        bg_rects,
        pane_borders,
        selection_rects,
        search_rects,
        text_runs,
        cursor,
        graphics,
        active_mode,
    }
}

fn push_pane_border_edges(
    out: &mut Vec<DrawRect>,
    pane: PaneRect,
    cell_w: f32,
    cell_h: f32,
) {
    let color = if (pane.flags & PANE_POPUP) != 0 {
        BORDER_POPUP_RGBA
    } else if (pane.flags & PANE_PLUGIN_UI) != 0 {
        BORDER_PLUGIN_RGBA
    } else if (pane.flags & PANE_FLOATING) != 0 {
        BORDER_FLOATING_RGBA
    } else if (pane.flags & PANE_FOCUSED) != 0 {
        BORDER_FOCUSED_RGBA
    } else {
        BORDER_TILED_RGBA
    };

    let x = f32::from(pane.x) * cell_w;
    let y = f32::from(pane.y) * cell_h;
    let w = f32::from(pane.cols) * cell_w;
    let h = f32::from(pane.rows) * cell_h;
    if w <= 0.0 || h <= 0.0 {
        return;
    }

    let t = BORDER_THICKNESS.min(w).min(h);
    let make_edge = |ex: f32, ey: f32, ew: f32, eh: f32| DrawRect {
        x: ex,
        y: ey,
        width: ew,
        height: eh,
        color,
        depth: 0.05,
        order: 6,
        corner_radius: 0.0,
    };

    // Top, bottom, left, right thin border edges (never an opaque full-pane fill).
    out.push(make_edge(x, y, w, t));
    out.push(make_edge(x, y + (h - t).max(0.0), w, t));
    out.push(make_edge(x, y, t, h));
    out.push(make_edge(x + (w - t).max(0.0), y, t, h));
}

fn build_selection_rects(
    sel: &NormalizedSelection,
    cell_w: f32,
    cell_h: f32,
) -> Vec<DrawRect> {
    let (cx, cy, cw, ch) = pane_content_bounds(&sel.pane);
    if cw == 0 || ch == 0 {
        return Vec::new();
    }
    let last_col = cw.saturating_sub(1);
    let last_row = ch.saturating_sub(1);
    let start_row = sel.start.row.min(last_row);
    let end_row = sel.end.row.min(last_row);
    let mut rects = Vec::new();

    for row in start_row..=end_row {
        let (col_from, col_to) = match sel.mode {
            SelectionMode::Block => {
                (sel.start.col.min(last_col), sel.end.col.min(last_col))
            }
            SelectionMode::Line => (0, last_col),
            SelectionMode::Character | SelectionMode::Word => {
                let from = if row == start_row {
                    sel.start.col.min(last_col)
                } else {
                    0
                };
                let to = if row == end_row {
                    sel.end.col.min(last_col)
                } else {
                    last_col
                };
                (from, to)
            }
        };
        if col_to < col_from {
            continue;
        }
        let span_cols = col_to.saturating_sub(col_from).saturating_add(1);
        rects.push(DrawRect {
            x: f32::from(cx.saturating_add(col_from)) * cell_w,
            y: f32::from(cy.saturating_add(row)) * cell_h,
            width: f32::from(span_cols) * cell_w,
            height: cell_h,
            color: SELECTION_RGBA,
            depth: 0.02,
            order: 3,
            corner_radius: 0.0,
        });
    }
    rects
}

fn build_search_rects(
    panes: &[PaneRect],
    searcher: &CrossPaneSearcher,
    cell_w: f32,
    cell_h: f32,
) -> Vec<DrawRect> {
    let current_idx = searcher.current_index();
    let mut rects = Vec::new();

    for (idx, m) in searcher.matches().iter().enumerate() {
        let PaneTarget::Visible { pane_index, .. } = m.target else {
            continue;
        };
        let Some(pane) = panes.get(pane_index) else {
            continue;
        };
        if m.col_end <= m.col_start {
            continue;
        }
        let (cx, cy, cw, ch) = pane_content_bounds(pane);
        let Ok(row_u16) = u16::try_from(m.line_index) else {
            continue;
        };
        let Ok(col_start) = u16::try_from(m.col_start) else {
            continue;
        };
        let Ok(col_end) = u16::try_from(m.col_end) else {
            continue;
        };
        if row_u16 >= ch || col_start >= cw {
            continue;
        }
        let clamped_end = col_end.min(cw);
        let span = clamped_end.saturating_sub(col_start);
        if span == 0 {
            continue;
        }
        let color = if current_idx == Some(idx) {
            SEARCH_CURRENT_RGBA
        } else {
            SEARCH_MATCH_RGBA
        };
        rects.push(DrawRect {
            x: f32::from(cx.saturating_add(col_start)) * cell_w,
            y: f32::from(cy.saturating_add(row_u16)) * cell_h,
            width: f32::from(span) * cell_w,
            height: cell_h,
            color,
            depth: 0.03,
            order: 4,
            corner_radius: 0.0,
        });
    }
    rects
}

fn build_graphics_placements(
    compositor: &GraphicsCompositor,
    panes: &[PaneRect],
    cell_w: f32,
    cell_h: f32,
) -> Vec<DrawGraphicsPlacement> {
    let mut out = Vec::new();
    for layer in compositor.compose(panes) {
        let CompositeLayerKind::GraphicsPlacement {
            placement,
            image_width,
            image_height,
        } = layer.kind
        else {
            continue;
        };
        let raw_w = if placement.source_w == 0 {
            image_width
        } else {
            placement.source_w
        };
        let raw_h = if placement.source_h == 0 {
            image_height
        } else {
            placement.source_h
        };
        out.push(DrawGraphicsPlacement {
            image_id: placement.image_id,
            placement_id: placement.placement_id,
            x: placement.cell_x as f32 * cell_w + placement.offset_x as f32,
            y: placement.cell_y as f32 * cell_h + placement.offset_y as f32,
            width: (raw_w as f32).max(1.0),
            height: (raw_h as f32).max(1.0),
            z: placement.z,
        });
    }
    out.sort_by_key(|g| g.z);
    out
}

fn pane_content_bounds(pane: &PaneRect) -> (u16, u16, u16, u16) {
    if !pane.framed() {
        return (pane.x, pane.y, pane.cols, pane.rows);
    }
    let left = u16::from(pane.left);
    let right = u16::from(pane.right);
    let top = u16::from(pane.top);
    let bottom = u16::from(pane.bottom);
    let cx = pane.x.saturating_add(left);
    let cy = pane.y.saturating_add(top);
    let cw = pane.cols.saturating_sub(left.saturating_add(right));
    let ch = pane.rows.saturating_sub(top.saturating_add(bottom));
    (cx, cy, cw, ch)
}

fn resolve_fg_rgba(color: WireColor, dim: bool) -> [u8; 4] {
    let [r, g, b, a] = match color {
        WireColor::Default => DEFAULT_FG_RGBA,
        WireColor::Rgb(r, g, b) => [r, g, b, 0xFF],
        WireColor::Named(idx) | WireColor::Indexed(idx) => ansi_index_to_rgba_u8(idx),
    };
    if dim {
        [r / 2, g / 2, b / 2, a]
    } else {
        [r, g, b, a]
    }
}

fn resolve_bg_rgba(color: WireColor) -> [f32; 4] {
    match color {
        WireColor::Default => DEFAULT_BG_RGBA,
        WireColor::Rgb(r, g, b) => [
            f32::from(r) / 255.0,
            f32::from(g) / 255.0,
            f32::from(b) / 255.0,
            1.0,
        ],
        WireColor::Named(idx) | WireColor::Indexed(idx) => {
            let [r, g, b, _] = ansi_index_to_rgba_u8(idx);
            [
                f32::from(r) / 255.0,
                f32::from(g) / 255.0,
                f32::from(b) / 255.0,
                1.0,
            ]
        }
    }
}

const fn ansi_index_to_rgba_u8(idx: u8) -> [u8; 4] {
    match idx {
        0 => [0x1A, 0x1D, 0x24, 0xFF],
        1 => [0xE0, 0x6C, 0x75, 0xFF],
        2 => [0x98, 0xC3, 0x79, 0xFF],
        3 => [0xE5, 0xC0, 0x7B, 0xFF],
        4 => [0x61, 0xAF, 0xEF, 0xFF],
        5 => [0xC6, 0x78, 0xDD, 0xFF],
        6 => [0x56, 0xB6, 0xC2, 0xFF],
        7 => [0xDC, 0xDF, 0xE4, 0xFF],
        8..=15 => [0xA8, 0xB2, 0xC2, 0xFF],
        16..=231 => {
            let n = idx - 16;
            let r = (n / 36) * 51;
            let g = ((n / 6) % 6) * 51;
            let b = (n % 6) * 51;
            [r, g, b, 0xFF]
        }
        232..=255 => {
            let v = (idx - 232).saturating_mul(10).saturating_add(8);
            [v, v, v, 0xFF]
        }
    }
}
