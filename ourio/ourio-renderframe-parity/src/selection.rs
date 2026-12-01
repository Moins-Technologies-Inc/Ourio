//! Native mouse and keyboard selection across tiled and floating panes.
//!
//! Supports [`SelectionMode::Character`], [`SelectionMode::Word`],
//! [`SelectionMode::Line`], and [`SelectionMode::Block`], normalizes reverse drags,
//! clamps coordinates to pane content bounds, skips wide-character continuation cells,
//! and cleanly joins soft-wrapped lines. Selection text is never logged.
//!
//! # Examples
//!
//! ```
//! use ourio_renderframe::frame::{FrameEncoder, decode_frame};
//! use ourio_renderframe::records::{GeometryRecord, PANE_SELECTABLE, PaneRect, TypedRecord, WireCell};
//! use ourio_renderframe::surface::RenderSurface;
//! use ourio_renderframe_parity::selection::{SelectionEngine, SelectionMode};
//!
//! let mut enc = FrameEncoder::new(8, 2, 1);
//! enc.push_typed_record(TypedRecord::Geometry(GeometryRecord {
//!     panes: vec![PaneRect {
//!         x: 0, y: 0, cols: 8, rows: 2,
//!         top: 0, bottom: 0, left: 0, right: 0,
//!         flags: PANE_SELECTABLE,
//!     }],
//! }));
//! let cells: Vec<WireCell> = "hello".chars().map(|c| WireCell { ch: c as u32, ..WireCell::BLANK }).collect();
//! enc.push_row(0, 0, &cells);
//! let mut surface = RenderSurface::new(8, 2);
//! surface.apply(&decode_frame(&enc.finish()).unwrap()).unwrap();
//! let snap = surface.snapshot();
//!
//! let mut engine = SelectionEngine::new();
//! engine.start_at(&snap, 0, 0, SelectionMode::Word);
//! assert_eq!(engine.extract_text(&snap, None), "hello");
//! ```

use ourio_renderframe::records::{
    PANE_FLOATING, PANE_PLUGIN_UI, PANE_POPUP, PANE_SELECTABLE, PaneRect,
};
use ourio_renderframe::surface::{SurfaceCell, SurfaceSnapshot};

use crate::scrollback::{PaneScrollback, extract_cells_text, pane_content_bounds};

/// Selection granularity mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectionMode {
    /// Character-by-character linear stream selection.
    Character,
    /// Word-aligned linear selection (double-click).
    Word,
    /// Full-line linear selection (triple-click).
    Line,
    /// Rectangular column-block selection.
    Block,
}

/// 0-based pane-local grid coordinate (`(row, col)` ordering).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GridPoint {
    /// 0-based column inside the pane content area.
    pub col: u16,
    /// 0-based row inside the pane content area.
    pub row: u16,
}

impl Ord for GridPoint {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        (self.row, self.col).cmp(&(other.row, other.col))
    }
}

impl PartialOrd for GridPoint {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

/// Normalized, pane-clamped selection span.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NormalizedSelection {
    /// Index of the selected pane in `SurfaceSnapshot::panes()`.
    pub pane_index: usize,
    /// Target pane geometry rectangle.
    pub pane: PaneRect,
    /// Normalized start coordinate (inclusive, pane-local).
    pub start: GridPoint,
    /// Normalized end coordinate (inclusive, pane-local).
    pub end: GridPoint,
    /// Active selection mode.
    pub mode: SelectionMode,
}

/// Native mouse and keyboard selection state machine.
#[derive(Debug, Clone, Default)]
pub struct SelectionEngine {
    pane_index: Option<usize>,
    pane: Option<PaneRect>,
    anchor: Option<GridPoint>,
    focus: Option<GridPoint>,
    mode: Option<SelectionMode>,
    normalized: Option<NormalizedSelection>,
}

impl SelectionEngine {
    /// Create an idle selection engine with no active selection.
    pub fn new() -> Self {
        Self::default()
    }

    /// Begin a selection at viewport coordinates `(col, row)`, hit-testing selectable
    /// panes (`PANE_SELECTABLE`) in z-order (popup > plugin UI > floating > tiled).
    pub fn start_at(
        &mut self,
        snapshot: &SurfaceSnapshot<'_>,
        col: u16,
        row: u16,
        mode: SelectionMode,
    ) -> Option<&NormalizedSelection> {
        let (pane_index, pane) = hit_test_pane(snapshot.panes(), col, row)?;
        let local = clamp_viewport_to_pane(&pane, col, row)?;
        self.pane_index = Some(pane_index);
        self.pane = Some(pane);
        self.anchor = Some(local);
        self.focus = Some(local);
        self.mode = Some(mode);
        self.recompute(snapshot);
        self.normalized.as_ref()
    }

    /// Update the active selection endpoint to viewport coordinates `(col, row)`,
    /// clamped to the originating pane's content bounds.
    pub fn update_end(
        &mut self,
        snapshot: &SurfaceSnapshot<'_>,
        col: u16,
        row: u16,
    ) -> Option<&NormalizedSelection> {
        let pane = self.pane?;
        let local = clamp_viewport_to_pane(&pane, col, row)?;
        self.focus = Some(local);
        self.recompute(snapshot);
        self.normalized.as_ref()
    }

    /// Extend the active selection focus by signed keyboard deltas `(dcol, drow)`,
    /// clamping cleanly to the originating pane's bounds.
    pub fn extend_by(
        &mut self,
        snapshot: &SurfaceSnapshot<'_>,
        dcol: i32,
        drow: i32,
    ) -> Option<&NormalizedSelection> {
        let pane = self.pane?;
        let (_, _, cw, ch) = pane_content_bounds(&pane);
        if cw == 0 || ch == 0 {
            return None;
        }
        let current = self.focus?;
        let max_col = i32::from(cw.saturating_sub(1));
        let max_row = i32::from(ch.saturating_sub(1));
        let next_col = i32::from(current.col)
            .saturating_add(dcol)
            .clamp(0, max_col);
        let next_row = i32::from(current.row)
            .saturating_add(drow)
            .clamp(0, max_row);
        self.focus = Some(GridPoint {
            col: u16::try_from(next_col).unwrap_or(0),
            row: u16::try_from(next_row).unwrap_or(0),
        });
        self.recompute(snapshot);
        self.normalized.as_ref()
    }

    /// Return the current normalized selection, if any.
    pub const fn current(&self) -> Option<&NormalizedSelection> {
        self.normalized.as_ref()
    }

    /// Clear any active selection.
    pub fn clear(&mut self) {
        self.pane_index = None;
        self.pane = None;
        self.anchor = None;
        self.focus = None;
        self.mode = None;
        self.normalized = None;
    }

    /// Extract clean UTF-8 text for the current selection from `snapshot`.
    ///
    /// When `wrapped_rows` is supplied, `wrapped_rows[row] == true` suppresses the
    /// newline between `row` and `row + 1` in linear modes (`Character`, `Word`, `Line`).
    pub fn extract_text(
        &self,
        snapshot: &SurfaceSnapshot<'_>,
        wrapped_rows: Option<&[bool]>,
    ) -> String {
        let Some(sel) = self.normalized else {
            return String::new();
        };
        let (cx, cy, cw, ch) = pane_content_bounds(&sel.pane);
        if cw == 0 || ch == 0 {
            return String::new();
        }
        let last_col = cw.saturating_sub(1);
        let last_row = ch.saturating_sub(1);
        let start_row = sel.start.row.min(last_row);
        let end_row = sel.end.row.min(last_row);

        let mut out = String::new();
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

            let row_wrapped = sel.mode != SelectionMode::Block
                && wrapped_rows
                    .and_then(|flags| flags.get(usize::from(row)))
                    .copied()
                    .unwrap_or(false);

            let col_from = snap_to_wide_lead_snapshot(snapshot, &sel.pane, row, col_from);
            let mut row_cells = Vec::new();
            let abs_y = cy.saturating_add(row);
            for col in col_from..=col_to {
                let abs_x = cx.saturating_add(col);
                if let Some(cell) = snapshot.cell(abs_x, abs_y) {
                    row_cells.push(cell.clone());
                }
            }

            let trim_trailing =
                !row_wrapped && (sel.mode == SelectionMode::Block || col_to == last_col);
            out.push_str(&extract_cells_text(&row_cells, trim_trailing));

            if row < end_row && !row_wrapped {
                out.push('\n');
            }
        }
        out
    }

    fn recompute(&mut self, snapshot: &SurfaceSnapshot<'_>) {
        let (Some(pane_index), Some(pane), Some(anchor), Some(focus), Some(mode)) = (
            self.pane_index,
            self.pane,
            self.anchor,
            self.focus,
            self.mode,
        ) else {
            self.normalized = None;
            return;
        };
        let (_, _, cw, ch) = pane_content_bounds(&pane);
        if cw == 0 || ch == 0 {
            self.normalized = None;
            return;
        }
        let last_col = cw.saturating_sub(1);

        let (start, end) = match mode {
            SelectionMode::Block => {
                let mut start = GridPoint {
                    col: anchor.col.min(focus.col),
                    row: anchor.row.min(focus.row),
                };
                start.col =
                    snap_to_wide_lead_snapshot(snapshot, &pane, start.row, start.col);
                let end = GridPoint {
                    col: anchor.col.max(focus.col),
                    row: anchor.row.max(focus.row),
                };
                (start, end)
            }
            SelectionMode::Character => {
                let (mut s, e) = if anchor <= focus {
                    (anchor, focus)
                } else {
                    (focus, anchor)
                };
                s.col = snap_to_wide_lead_snapshot(snapshot, &pane, s.row, s.col);
                (s, e)
            }
            SelectionMode::Line => {
                let (s, e) = if anchor <= focus {
                    (anchor, focus)
                } else {
                    (focus, anchor)
                };
                (
                    GridPoint { col: 0, row: s.row },
                    GridPoint {
                        col: last_col,
                        row: e.row,
                    },
                )
            }
            SelectionMode::Word => {
                let (s, e) = if anchor <= focus {
                    (anchor, focus)
                } else {
                    (focus, anchor)
                };
                let (s_col, _) = word_bounds_at(snapshot, &pane, s.row, s.col);
                let (_, e_col) = word_bounds_at(snapshot, &pane, e.row, e.col);
                (
                    GridPoint {
                        col: s_col,
                        row: s.row,
                    },
                    GridPoint {
                        col: e_col,
                        row: e.row,
                    },
                )
            }
        };

        self.normalized = Some(NormalizedSelection {
            pane_index,
            pane,
            start,
            end,
            mode,
        });
    }
}

/// Extract clean UTF-8 text from a range of lines inside a [`PaneScrollback`].
///
/// Joins wrapped lines cleanly in linear modes and respects wide-char continuation cells.
///
/// # Examples
///
/// ```
/// use ourio_renderframe::surface::SurfaceCell;
/// use ourio_renderframe_parity::scrollback::{
///     PaneScrollback, ScrollbackLimits, ScrollbackLine,
/// };
/// use ourio_renderframe_parity::selection::{SelectionMode, extract_scrollback_text};
///
/// let mut sb = PaneScrollback::new(ScrollbackLimits::default()).unwrap();
/// sb.push_line(ScrollbackLine::from_cells(
///     vec![SurfaceCell { ch: 'a', ..SurfaceCell::blank() }, SurfaceCell { ch: 'b', ..SurfaceCell::blank() }],
///     true,
/// ));
/// sb.push_line(ScrollbackLine::from_cells(
///     vec![SurfaceCell { ch: 'c', ..SurfaceCell::blank() }],
///     false,
/// ));
/// assert_eq!(extract_scrollback_text(&sb, 0, 0, 1, 0, SelectionMode::Character), "abc");
/// ```
pub fn extract_scrollback_text(
    scrollback: &PaneScrollback,
    start_line: usize,
    start_col: usize,
    end_line: usize,
    end_col: usize,
    mode: SelectionMode,
) -> String {
    if scrollback.is_empty() {
        return String::new();
    }
    let max_line = scrollback.len().saturating_sub(1);
    let (s_line, s_col, e_line, e_col) = if (start_line, start_col) <= (end_line, end_col)
    {
        (
            start_line.min(max_line),
            start_col,
            end_line.min(max_line),
            end_col,
        )
    } else {
        (
            end_line.min(max_line),
            end_col,
            start_line.min(max_line),
            start_col,
        )
    };

    let mut out = String::new();
    for line_idx in s_line..=e_line {
        let Some(line) = scrollback.line(line_idx) else {
            continue;
        };
        let cells = line.cells();
        if !cells.is_empty() {
            let last = cells.len().saturating_sub(1);
            let (from, to) = match mode {
                SelectionMode::Block => {
                    (s_col.min(e_col).min(last), s_col.max(e_col).min(last))
                }
                SelectionMode::Line => (0, last),
                SelectionMode::Character | SelectionMode::Word => (
                    if line_idx == s_line {
                        s_col.min(last)
                    } else {
                        0
                    },
                    if line_idx == e_line {
                        e_col.min(last)
                    } else {
                        last
                    },
                ),
            };
            let from = snap_to_wide_lead_slice(cells, from);
            if let Some(slice) = cells.get(from..=to) {
                let trim =
                    !line.wrapped() && (mode == SelectionMode::Block || to == last);
                out.push_str(&extract_cells_text(slice, trim));
            }
        }
        if line_idx < e_line && (mode == SelectionMode::Block || !line.wrapped()) {
            out.push('\n');
        }
    }
    out
}

fn hit_test_pane(panes: &[PaneRect], col: u16, row: u16) -> Option<(usize, PaneRect)> {
    let mut best: Option<(u8, usize, PaneRect)> = None;
    for (idx, &pane) in panes.iter().enumerate() {
        if (pane.flags & PANE_SELECTABLE) == 0 {
            continue;
        }
        let (cx, cy, cw, ch) = pane_content_bounds(&pane);
        if cw == 0 || ch == 0 {
            continue;
        }
        let end_x = cx.saturating_add(cw);
        let end_y = cy.saturating_add(ch);
        if col >= cx && col < end_x && row >= cy && row < end_y {
            let prio = pane_hit_priority(pane.flags);
            let replace = match best {
                None => true,
                Some((best_prio, best_idx, _)) => {
                    prio > best_prio || (prio == best_prio && idx > best_idx)
                }
            };
            if replace {
                best = Some((prio, idx, pane));
            }
        }
    }
    best.map(|(_, idx, pane)| (idx, pane))
}

fn pane_hit_priority(flags: u8) -> u8 {
    if (flags & PANE_POPUP) != 0 {
        3
    } else if (flags & PANE_PLUGIN_UI) != 0 {
        2
    } else if (flags & PANE_FLOATING) != 0 {
        1
    } else {
        0
    }
}

fn clamp_viewport_to_pane(pane: &PaneRect, col: u16, row: u16) -> Option<GridPoint> {
    let (cx, cy, cw, ch) = pane_content_bounds(pane);
    if cw == 0 || ch == 0 {
        return None;
    }
    let local_col = col.saturating_sub(cx).min(cw.saturating_sub(1));
    let local_row = row.saturating_sub(cy).min(ch.saturating_sub(1));
    Some(GridPoint {
        col: local_col,
        row: local_row,
    })
}

fn snap_to_wide_lead_snapshot(
    snapshot: &SurfaceSnapshot<'_>,
    pane: &PaneRect,
    local_row: u16,
    local_col: u16,
) -> u16 {
    let (cx, cy, _, _) = pane_content_bounds(pane);
    let abs_y = cy.saturating_add(local_row);
    if local_col > 0
        && snapshot
            .cell(cx.saturating_add(local_col), abs_y)
            .is_some_and(|c| c.width == 0)
        && snapshot
            .cell(cx.saturating_add(local_col - 1), abs_y)
            .is_some_and(|c| c.width == 2)
    {
        local_col - 1
    } else {
        local_col
    }
}

fn snap_to_wide_lead_slice(cells: &[SurfaceCell], col: usize) -> usize {
    if col > 0
        && cells.get(col).is_some_and(|c| c.width == 0)
        && cells.get(col - 1).is_some_and(|c| c.width == 2)
    {
        col - 1
    } else {
        col
    }
}

fn is_word_cell_at(
    snapshot: &SurfaceSnapshot<'_>,
    pane: &PaneRect,
    local_row: u16,
    local_col: u16,
) -> bool {
    let (cx, cy, _, _) = pane_content_bounds(pane);
    let abs_y = cy.saturating_add(local_row);
    let resolved_col = snap_to_wide_lead_snapshot(snapshot, pane, local_row, local_col);
    let Some(cell) = snapshot.cell(cx.saturating_add(resolved_col), abs_y) else {
        return false;
    };
    if cell.width == 0 {
        return false;
    }
    if let Some(cluster) = cell.cluster.as_deref() {
        return cluster.chars().any(is_word_char);
    }
    is_word_char(cell.ch)
}

fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_' || ch == '-'
}

fn word_bounds_at(
    snapshot: &SurfaceSnapshot<'_>,
    pane: &PaneRect,
    local_row: u16,
    local_col: u16,
) -> (u16, u16) {
    let (cx, cy, cw, _) = pane_content_bounds(pane);
    if cw == 0 {
        return (0, 0);
    }
    let last_col = cw.saturating_sub(1);
    let col = local_col.min(last_col);
    let lead = snap_to_wide_lead_snapshot(snapshot, pane, local_row, col);
    let abs_y = cy.saturating_add(local_row);

    if !is_word_cell_at(snapshot, pane, local_row, lead) {
        let trail = if lead < col {
            col
        } else if snapshot
            .cell(cx.saturating_add(lead), abs_y)
            .is_some_and(|c| c.width == 2)
            && lead < last_col
            && snapshot
                .cell(cx.saturating_add(lead + 1), abs_y)
                .is_some_and(|c| c.width == 0)
        {
            lead + 1
        } else {
            lead
        };
        return (lead, trail);
    }

    let mut left = lead;
    while left > 0 {
        let prev = left - 1;
        if is_word_cell_at(snapshot, pane, local_row, prev) {
            left = prev;
        } else {
            break;
        }
    }

    let mut right = col;
    while right < last_col {
        let next = right + 1;
        if is_word_cell_at(snapshot, pane, local_row, next) {
            right = next;
        } else {
            break;
        }
    }

    (left, right)
}
