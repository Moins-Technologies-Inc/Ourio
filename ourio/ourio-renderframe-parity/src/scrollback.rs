//! Bounded per-pane native scrollback ring buffer with grapheme cluster fidelity.
//!
//! Enforces both a maximum line count (`max_lines`) and a maximum memory budget
//! (`max_bytes`), evicting the oldest lines whenever either cap would be exceeded.
//! Terminal scrollback contents are never emitted to `tracing`.
//!
//! # Examples
//!
//! ```
//! use ourio_renderframe::surface::SurfaceCell;
//! use ourio_renderframe_parity::scrollback::{
//!     PaneScrollback, ScrollbackLimits, ScrollbackLine,
//! };
//!
//! let mut sb = PaneScrollback::new(ScrollbackLimits::default()).unwrap();
//! let cells = vec![SurfaceCell { ch: 'A', ..SurfaceCell::blank() }];
//! assert!(sb.push_line(ScrollbackLine::from_cells(cells, false)));
//! assert_eq!(sb.len(), 1);
//! assert_eq!(sb.line(0).unwrap().plain_text(), "A");
//! ```

use std::collections::{BTreeMap, VecDeque};
use std::mem::size_of;

use ourio_renderframe::frame::DecodedFrame;
use ourio_renderframe::records::{PaneRect, ScrollRecord, TypedRecord};
use ourio_renderframe::surface::{SurfaceCell, SurfaceSnapshot};

use crate::error::ParityError;

/// Default maximum retained scrollback lines per pane (`10_000`).
pub const DEFAULT_MAX_SCROLLBACK_LINES: usize = 10_000;
/// Default maximum retained scrollback memory per pane (`16 MiB`).
pub const DEFAULT_MAX_SCROLLBACK_BYTES: usize = 16 * 1024 * 1024;

/// Configurable per-pane scrollback capacity limits.
///
/// # Examples
///
/// ```
/// use ourio_renderframe_parity::scrollback::ScrollbackLimits;
///
/// let limits = ScrollbackLimits::default();
/// assert!(limits.max_lines > 0);
/// assert!(limits.max_bytes > 0);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScrollbackLimits {
    /// Maximum number of retained lines per pane.
    pub max_lines: usize,
    /// Maximum estimated memory usage in bytes per pane.
    pub max_bytes: usize,
}

impl Default for ScrollbackLimits {
    fn default() -> Self {
        Self {
            max_lines: DEFAULT_MAX_SCROLLBACK_LINES,
            max_bytes: DEFAULT_MAX_SCROLLBACK_BYTES,
        }
    }
}

/// A single retained scrollback row preserving resolved `ClusterRecord` graphemes.
///
/// # Examples
///
/// ```
/// use ourio_renderframe::surface::SurfaceCell;
/// use ourio_renderframe_parity::scrollback::ScrollbackLine;
///
/// let line = ScrollbackLine::from_cells(
///     vec![SurfaceCell { ch: 'H', ..SurfaceCell::blank() }],
///     false,
/// );
/// assert_eq!(line.plain_text(), "H");
/// assert!(!line.wrapped());
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScrollbackLine {
    cells: Vec<SurfaceCell>,
    wrapped: bool,
    approx_bytes: usize,
}

impl ScrollbackLine {
    /// Construct a scrollback line from resolved [`SurfaceCell`]s.
    pub fn from_cells(cells: Vec<SurfaceCell>, wrapped: bool) -> Self {
        let approx_bytes = estimate_line_bytes(&cells);
        Self {
            cells,
            wrapped,
            approx_bytes,
        }
    }

    /// Extract a single pane-local row from a [`SurfaceSnapshot`].
    ///
    /// Returns `None` if `local_row` lies outside the pane's content height.
    pub fn from_snapshot_row(
        snapshot: &SurfaceSnapshot<'_>,
        pane: &PaneRect,
        local_row: u16,
        wrapped: bool,
    ) -> Option<Self> {
        let (cx, cy, cw, ch) = pane_content_bounds(pane);
        if local_row >= ch || cw == 0 {
            return None;
        }
        let abs_y = cy.checked_add(local_row)?;
        let mut cells = Vec::with_capacity(usize::from(cw));
        for col_offset in 0..cw {
            let abs_x = cx.checked_add(col_offset)?;
            let cell = snapshot
                .cell(abs_x, abs_y)
                .cloned()
                .unwrap_or_else(SurfaceCell::blank);
            cells.push(cell);
        }
        Some(Self::from_cells(cells, wrapped))
    }

    /// Borrow the retained cells in this line.
    pub fn cells(&self) -> &[SurfaceCell] {
        &self.cells
    }

    /// Whether this line soft-wraps onto the immediately following line.
    pub const fn wrapped(&self) -> bool {
        self.wrapped
    }

    /// Approximate memory footprint in bytes accounted against `max_bytes`.
    pub const fn approx_bytes(&self) -> usize {
        self.approx_bytes
    }

    /// Extract clean UTF-8 text from this line.
    ///
    /// Skips wide-character continuation cells (`width == 0`), preserves grapheme
    /// cluster strings, and trims trailing spaces on non-wrapped lines.
    pub fn plain_text(&self) -> String {
        extract_cells_text(&self.cells, !self.wrapped)
    }
}

/// Per-pane bounded ring buffer enforcing both `max_lines` and `max_bytes`.
///
/// # Examples
///
/// ```
/// use ourio_renderframe::surface::SurfaceCell;
/// use ourio_renderframe_parity::scrollback::{
///     PaneScrollback, ScrollbackLimits, ScrollbackLine,
/// };
///
/// let mut sb = PaneScrollback::new(ScrollbackLimits {
///     max_lines: 2,
///     max_bytes: 64 * 1024,
/// }).unwrap();
/// for ch in ['1', '2', '3'] {
///     sb.push_line(ScrollbackLine::from_cells(
///         vec![SurfaceCell { ch, ..SurfaceCell::blank() }],
///         false,
///     ));
/// }
/// assert_eq!(sb.len(), 2);
/// assert_eq!(sb.evicted_lines(), 1);
/// assert_eq!(sb.line(0).unwrap().plain_text(), "2");
/// ```
#[derive(Debug, Clone)]
pub struct PaneScrollback {
    limits: ScrollbackLimits,
    lines: VecDeque<ScrollbackLine>,
    total_bytes: usize,
    evicted_lines: u64,
}

impl PaneScrollback {
    /// Create a new bounded scrollback buffer.
    ///
    /// # Errors
    ///
    /// Returns [`ParityError::InvalidLimit`] if `max_lines` or `max_bytes` is zero.
    pub fn new(limits: ScrollbackLimits) -> Result<Self, ParityError> {
        if limits.max_lines == 0 || limits.max_bytes == 0 {
            return Err(ParityError::InvalidLimit {
                reason: "scrollback max_lines and max_bytes must be non-zero",
            });
        }
        Ok(Self {
            limits,
            lines: VecDeque::new(),
            total_bytes: 0,
            evicted_lines: 0,
        })
    }

    /// Push a line into the ring buffer, evicting oldest lines as needed.
    ///
    /// Returns `false` if the single line's footprint alone exceeds `max_bytes`,
    /// leaving existing invariants intact.
    pub fn push_line(&mut self, line: ScrollbackLine) -> bool {
        let line_bytes = line.approx_bytes();
        if line_bytes > self.limits.max_bytes {
            return false;
        }

        while self.lines.len() >= self.limits.max_lines
            || self.total_bytes.saturating_add(line_bytes) > self.limits.max_bytes
        {
            let Some(oldest) = self.lines.pop_front() else {
                break;
            };
            self.total_bytes = self.total_bytes.saturating_sub(oldest.approx_bytes());
            self.evicted_lines = self.evicted_lines.saturating_add(1);
        }

        self.total_bytes = self.total_bytes.saturating_add(line_bytes);
        self.lines.push_back(line);
        true
    }

    /// Ingest evicted top rows for `pane_index` described by a [`ScrollRecord`].
    ///
    /// Only positive scroll deltas (`entry.lines > 0`) push lines into scrollback.
    /// Multiple entries for the same pane advance a cumulative row cursor so rows
    /// are not duplicated. Returns the number of lines ingested.
    pub fn ingest_scroll_record(
        &mut self,
        snapshot: &SurfaceSnapshot<'_>,
        pane_index: u16,
        scroll: &ScrollRecord,
    ) -> usize {
        let Some(pane) = snapshot.panes().get(usize::from(pane_index)) else {
            return 0;
        };
        let mut total_ingested = 0usize;
        let mut row_cursor = 0u16;
        for entry in &scroll.entries {
            if entry.pane == pane_index && entry.lines > 0 {
                let rows = u16::try_from(entry.lines).unwrap_or(0);
                total_ingested = total_ingested.saturating_add(
                    self.ingest_evicted_rows_from(snapshot, pane, row_cursor, rows, &[]),
                );
                row_cursor = row_cursor.saturating_add(rows);
            }
        }
        if total_ingested > 0 {
            tracing::debug!(
                pane_index,
                ingested = total_ingested,
                retained_lines = self.lines.len(),
                retained_bytes = self.total_bytes,
                "ingested scrollback rows"
            );
        }
        total_ingested
    }

    /// Ingest up to `row_count` top rows from `pane` in `snapshot`.
    pub fn ingest_evicted_rows(
        &mut self,
        snapshot: &SurfaceSnapshot<'_>,
        pane: &PaneRect,
        row_count: u16,
        wrapped_flags: &[bool],
    ) -> usize {
        self.ingest_evicted_rows_from(snapshot, pane, 0, row_count, wrapped_flags)
    }

    /// Ingest up to `row_count` rows from `pane` starting at pane-local `start_row`.
    pub fn ingest_evicted_rows_from(
        &mut self,
        snapshot: &SurfaceSnapshot<'_>,
        pane: &PaneRect,
        start_row: u16,
        row_count: u16,
        wrapped_flags: &[bool],
    ) -> usize {
        let (_, _, _, content_rows) = pane_content_bounds(pane);
        if start_row >= content_rows || row_count == 0 {
            return 0;
        }
        let end_row = start_row.saturating_add(row_count).min(content_rows);
        let mut ingested = 0usize;
        for row_idx in start_row..end_row {
            let flag_idx = usize::from(row_idx.saturating_sub(start_row));
            let wrapped = wrapped_flags.get(flag_idx).copied().unwrap_or(false);
            if let Some(line) =
                ScrollbackLine::from_snapshot_row(snapshot, pane, row_idx, wrapped)
                && self.push_line(line)
            {
                ingested = ingested.saturating_add(1);
            }
        }
        ingested
    }

    /// Number of currently retained lines.
    pub fn len(&self) -> usize {
        self.lines.len()
    }

    /// Whether no lines are currently retained.
    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    /// Current estimated memory footprint in bytes.
    pub const fn total_bytes(&self) -> usize {
        self.total_bytes
    }

    /// Total number of lines evicted due to line or byte limits.
    pub const fn evicted_lines(&self) -> u64 {
        self.evicted_lines
    }

    /// Configured capacity limits.
    pub const fn limits(&self) -> ScrollbackLimits {
        self.limits
    }

    /// Fetch a retained line by index (`0` = oldest, `len() - 1` = newest).
    pub fn line(&self, index: usize) -> Option<&ScrollbackLine> {
        self.lines.get(index)
    }

    /// Iterate over retained lines from oldest to newest.
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = &ScrollbackLine> {
        self.lines.iter()
    }

    /// Drop all retained lines and reset byte usage (preserving `evicted_lines`).
    pub fn clear(&mut self) {
        self.lines.clear();
        self.total_bytes = 0;
    }
}

/// Per-pane scrollback registry keyed by pane index.
///
/// # Examples
///
/// ```
/// use ourio_renderframe_parity::scrollback::{ScrollbackLimits, ScrollbackStore};
///
/// let mut store = ScrollbackStore::new(ScrollbackLimits::default()).unwrap();
/// assert_eq!(store.pane_mut(0).len(), 0);
/// ```
#[derive(Debug, Clone)]
pub struct ScrollbackStore {
    limits: ScrollbackLimits,
    panes: BTreeMap<u16, PaneScrollback>,
}

impl ScrollbackStore {
    /// Create a new per-pane scrollback store with validated default limits.
    ///
    /// # Errors
    ///
    /// Returns [`ParityError::InvalidLimit`] if `limits` has zero lines or zero bytes.
    pub fn new(limits: ScrollbackLimits) -> Result<Self, ParityError> {
        // Validate once so lazy per-pane creation never fails.
        let _ = PaneScrollback::new(limits)?;
        Ok(Self {
            limits,
            panes: BTreeMap::new(),
        })
    }

    /// Borrow a pane's scrollback buffer, if it exists.
    pub fn pane(&self, pane_index: u16) -> Option<&PaneScrollback> {
        self.panes.get(&pane_index)
    }

    /// Borrow or lazily create a pane's scrollback buffer.
    pub fn pane_mut(&mut self, pane_index: u16) -> &mut PaneScrollback {
        let limits = self.limits;
        self.panes
            .entry(pane_index)
            .or_insert_with(|| PaneScrollback {
                limits,
                lines: VecDeque::new(),
                total_bytes: 0,
                evicted_lines: 0,
            })
    }

    /// Remove scrollback state for a closed pane.
    pub fn remove_pane(&mut self, pane_index: u16) -> bool {
        self.panes.remove(&pane_index).is_some()
    }

    /// Remove scrollback buffers for all pane indices `>= pane_count`.
    pub fn prune_panes_from(&mut self, pane_count: usize) {
        self.panes
            .retain(|&pane_idx, _| usize::from(pane_idx) < pane_count);
    }

    /// Ingest evicted top rows from a **pre-`apply`** [`SurfaceSnapshot`] by scanning
    /// `TypedRecord::Scroll` records in `frame` with a per-pane cumulative row cursor.
    ///
    /// Call this BEFORE `RenderSurface::apply(frame)` so rows shifted off the top by
    /// `ShiftRecord` or overwritten by `RowRecord` are captured intact.
    pub fn ingest_frame_scrolls(
        &mut self,
        pre_apply_snapshot: &SurfaceSnapshot<'_>,
        frame: &DecodedFrame<'_>,
    ) -> usize {
        let mut total = 0usize;
        let mut row_cursors: BTreeMap<u16, u16> = BTreeMap::new();
        for rec in &frame.typed_records {
            let TypedRecord::Scroll(scroll_rec) = rec else {
                continue;
            };
            for entry in &scroll_rec.entries {
                if entry.lines <= 0 {
                    continue;
                }
                let Some(pane) = pre_apply_snapshot.panes().get(usize::from(entry.pane))
                else {
                    continue;
                };
                let rows = u16::try_from(entry.lines).unwrap_or(0);
                let start_row = row_cursors.get(&entry.pane).copied().unwrap_or(0);
                let sb = self.pane_mut(entry.pane);
                total = total.saturating_add(sb.ingest_evicted_rows_from(
                    pre_apply_snapshot,
                    pane,
                    start_row,
                    rows,
                    &[],
                ));
                row_cursors.insert(entry.pane, start_row.saturating_add(rows));
            }
        }
        if total > 0 {
            tracing::debug!(
                ingested_lines = total,
                "ingested pre-apply frame scroll deltas"
            );
        }
        total
    }

    /// Ingest all pending `ScrollEntry` deltas from `snapshot.scrolls()`, advancing a
    /// per-pane cumulative row cursor across multiple entries.
    pub fn ingest_snapshot_scrolls(&mut self, snapshot: &SurfaceSnapshot<'_>) -> usize {
        let mut total = 0usize;
        let mut row_cursors: BTreeMap<u16, u16> = BTreeMap::new();
        for entry in snapshot.scrolls() {
            if entry.lines <= 0 {
                continue;
            }
            let Some(pane) = snapshot.panes().get(usize::from(entry.pane)) else {
                continue;
            };
            let rows = u16::try_from(entry.lines).unwrap_or(0);
            let start_row = row_cursors.get(&entry.pane).copied().unwrap_or(0);
            let sb = self.pane_mut(entry.pane);
            total = total.saturating_add(sb.ingest_evicted_rows_from(
                snapshot,
                pane,
                start_row,
                rows,
                &[],
            ));
            row_cursors.insert(entry.pane, start_row.saturating_add(rows));
        }
        if total > 0 {
            tracing::debug!(ingested_lines = total, "ingested snapshot scroll deltas");
        }
        total
    }

    /// Iterate over all `(pane_index, &PaneScrollback)` pairs in deterministic order.
    pub fn iter(&self) -> impl Iterator<Item = (u16, &PaneScrollback)> {
        self.panes.iter().map(|(&id, sb)| (id, sb))
    }
}

/// Compute `(content_x, content_y, content_cols, content_rows)` inside a [`PaneRect`],
/// subtracting frame borders when `pane.framed()` is set.
pub(crate) fn pane_content_bounds(pane: &PaneRect) -> (u16, u16, u16, u16) {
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

/// Extract clean UTF-8 text from a slice of [`SurfaceCell`]s, skipping wide-char
/// continuation cells (`width == 0`) and preserving resolved grapheme clusters.
pub(crate) fn extract_cells_text(cells: &[SurfaceCell], trim_trailing: bool) -> String {
    let mut out = String::with_capacity(cells.len());
    for cell in cells {
        if cell.width == 0 {
            continue;
        }
        if let Some(cluster) = cell.cluster.as_deref() {
            out.push_str(cluster);
        } else {
            out.push(cell.ch);
        }
    }
    if trim_trailing {
        let trimmed_len = out.trim_end_matches(' ').len();
        out.truncate(trimmed_len);
    }
    out
}

fn estimate_line_bytes(cells: &[SurfaceCell]) -> usize {
    let base = size_of::<ScrollbackLine>()
        .saturating_add(cells.len().saturating_mul(size_of::<SurfaceCell>()));
    let heap = cells.iter().fold(0usize, |acc, cell| {
        let c = cell.cluster.as_ref().map_or(0, String::len);
        let l = cell.link_uri.as_ref().map_or(0, String::len);
        acc.saturating_add(c).saturating_add(l)
    });
    base.saturating_add(heap)
}
