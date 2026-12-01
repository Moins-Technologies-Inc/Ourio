//! Deterministic cross-pane search across tiled, floating, popup, plugin, and
//! scrollback panes with bounded match caps and wrap-around navigation.
//!
//! Search queries and matched text are never logged to `tracing`.
//!
//! # Examples
//!
//! ```
//! use ourio_renderframe::frame::{FrameEncoder, decode_frame};
//! use ourio_renderframe::records::{GeometryRecord, PANE_SELECTABLE, PaneRect, TypedRecord, WireCell};
//! use ourio_renderframe::surface::RenderSurface;
//! use ourio_renderframe_parity::scrollback::{ScrollbackLimits, ScrollbackStore};
//! use ourio_renderframe_parity::search::{CrossPaneSearcher, SearchOptions};
//!
//! let mut enc = FrameEncoder::new(10, 1, 1);
//! enc.push_typed_record(TypedRecord::Geometry(GeometryRecord {
//!     panes: vec![PaneRect {
//!         x: 0, y: 0, cols: 10, rows: 1,
//!         top: 0, bottom: 0, left: 0, right: 0,
//!         flags: PANE_SELECTABLE,
//!     }],
//! }));
//! let cells: Vec<WireCell> = "find me".chars().map(|c| WireCell { ch: c as u32, ..WireCell::BLANK }).collect();
//! enc.push_row(0, 0, &cells);
//! let mut surface = RenderSurface::new(10, 1);
//! surface.apply(&decode_frame(&enc.finish()).unwrap()).unwrap();
//!
//! let store = ScrollbackStore::new(ScrollbackLimits::default()).unwrap();
//! let mut searcher = CrossPaneSearcher::new();
//! assert_eq!(searcher.search(&surface.snapshot(), &store, "ME", SearchOptions::default()), 1);
//! assert_eq!(searcher.current().unwrap().col_start, 5);
//! ```

use ourio_renderframe::records::{PANE_FLOATING, PANE_PLUGIN_UI, PANE_POPUP, PaneRect};
use ourio_renderframe::surface::{SurfaceCell, SurfaceSnapshot};

use crate::scrollback::{ScrollbackStore, pane_content_bounds};

/// Default upper bound on matches returned by [`CrossPaneSearcher::search`].
pub const DEFAULT_MAX_SEARCH_MATCHES: usize = 1024;

/// Z-layer classification of a pane for deterministic search ordering.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum PaneLayer {
    /// Modal popup overlay (highest search priority).
    Popup,
    /// WASM plugin UI pane.
    PluginUi,
    /// Floating pane overlay.
    Floating,
    /// Standard tiled pane.
    Tiled,
}

impl PaneLayer {
    /// Classify a [`PaneRect`]'s flags into a [`PaneLayer`].
    pub const fn from_flags(flags: u8) -> Self {
        if (flags & PANE_POPUP) != 0 {
            Self::Popup
        } else if (flags & PANE_PLUGIN_UI) != 0 {
            Self::PluginUi
        } else if (flags & PANE_FLOATING) != 0 {
            Self::Floating
        } else {
            Self::Tiled
        }
    }
}

/// Identifies whether a match lives in a pane's visible viewport or scrollback.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaneTarget {
    /// Match in the pane's live visible viewport.
    Visible {
        /// Index of the pane in `SurfaceSnapshot::panes()`.
        pane_index: usize,
        /// Z-layer of the pane.
        layer: PaneLayer,
    },
    /// Match in the pane's retained [`crate::scrollback::PaneScrollback`].
    Scrollback {
        /// Index of the pane.
        pane_index: usize,
        /// Z-layer of the pane.
        layer: PaneLayer,
    },
}

/// Configuration options for [`CrossPaneSearcher::search`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SearchOptions {
    /// When `false`, performs case-insensitive Unicode matching.
    pub case_sensitive: bool,
    /// Maximum number of matches collected before stopping.
    pub max_matches: usize,
    /// Whether to search retained per-pane scrollback in addition to visible rows.
    pub include_scrollback: bool,
}

impl Default for SearchOptions {
    fn default() -> Self {
        Self {
            case_sensitive: false,
            max_matches: DEFAULT_MAX_SEARCH_MATCHES,
            include_scrollback: true,
        }
    }
}

/// Single deterministic search hit span.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SearchMatch {
    /// Pane and storage region containing the match.
    pub target: PaneTarget,
    /// 0-based pane-local row (for `Visible`) or 0-based scrollback line index.
    pub line_index: usize,
    /// 0-based inclusive starting display column.
    pub col_start: usize,
    /// 0-based exclusive ending display column.
    pub col_end: usize,
}

/// Cross-pane searcher with deterministic z-layer / pane / recency ordering and
/// next/prev jump cursor.
#[derive(Debug, Clone, Default)]
pub struct CrossPaneSearcher {
    matches: Vec<SearchMatch>,
    cursor: Option<usize>,
    truncated: bool,
}

impl CrossPaneSearcher {
    /// Create an empty cross-pane searcher.
    pub fn new() -> Self {
        Self::default()
    }

    /// Execute a bounded search across all visible panes and (optionally) scrollback.
    ///
    /// Panes are ordered deterministically by `(PaneLayer, pane_index)` (Popup ->
    /// PluginUi -> Floating -> Tiled). Within each pane, visible rows precede
    /// scrollback lines, and scrollback lines are scanned newest-first for recency.
    /// Returns the number of collected matches.
    pub fn search(
        &mut self,
        snapshot: &SurfaceSnapshot<'_>,
        scrollbacks: &ScrollbackStore,
        query: &str,
        options: SearchOptions,
    ) -> usize {
        self.clear();
        if query.is_empty() || options.max_matches == 0 {
            return 0;
        }

        let needle = if options.case_sensitive {
            query.to_owned()
        } else {
            query.to_lowercase()
        };

        let mut ordered_panes: Vec<(PaneLayer, usize, PaneRect)> = snapshot
            .panes()
            .iter()
            .enumerate()
            .map(|(idx, &pane)| (PaneLayer::from_flags(pane.flags), idx, pane))
            .collect();
        ordered_panes.sort_by_key(|&(layer, idx, _)| (layer, idx));

        for &(layer, pane_index, pane) in &ordered_panes {
            if self.truncated {
                break;
            }
            self.search_visible_pane(
                snapshot, pane_index, layer, &pane, &needle, options,
            );
            if self.truncated || !options.include_scrollback {
                continue;
            }
            if let Ok(pane_u16) = u16::try_from(pane_index)
                && let Some(sb) = scrollbacks.pane(pane_u16)
            {
                self.search_scrollback(pane_index, layer, sb, &needle, options);
            }
        }

        if !self.matches.is_empty() {
            self.cursor = Some(0);
        }

        tracing::debug!(
            panes_scanned = ordered_panes.len(),
            matches = self.matches.len(),
            truncated = self.truncated,
            "completed cross-pane search"
        );
        self.matches.len()
    }

    /// Slice of all matches from the last search in deterministic order.
    pub fn matches(&self) -> &[SearchMatch] {
        &self.matches
    }

    /// Currently focused match under the navigation cursor.
    pub fn current(&self) -> Option<&SearchMatch> {
        let idx = self.cursor?;
        self.matches.get(idx)
    }

    /// Current 0-based cursor index into [`Self::matches`].
    pub const fn current_index(&self) -> Option<usize> {
        self.cursor
    }

    /// Advance the cursor to the next match (wrapping around to `0`).
    pub fn next_match(&mut self) -> Option<&SearchMatch> {
        if self.matches.is_empty() {
            return None;
        }
        let next = match self.cursor {
            Some(idx) => (idx + 1) % self.matches.len(),
            None => 0,
        };
        self.cursor = Some(next);
        self.matches.get(next)
    }

    /// Move the cursor to the previous match (wrapping around to `len - 1`).
    pub fn prev_match(&mut self) -> Option<&SearchMatch> {
        if self.matches.is_empty() {
            return None;
        }
        let prev = match self.cursor {
            Some(0) | None => self.matches.len().saturating_sub(1),
            Some(idx) => idx.saturating_sub(1),
        };
        self.cursor = Some(prev);
        self.matches.get(prev)
    }

    /// Whether the last search hit `SearchOptions::max_matches` and stopped early.
    pub const fn is_truncated(&self) -> bool {
        self.truncated
    }

    /// Clear all stored matches and reset the cursor.
    pub fn clear(&mut self) {
        self.matches.clear();
        self.cursor = None;
        self.truncated = false;
    }

    fn search_visible_pane(
        &mut self,
        snapshot: &SurfaceSnapshot<'_>,
        pane_index: usize,
        layer: PaneLayer,
        pane: &PaneRect,
        needle: &str,
        options: SearchOptions,
    ) {
        let (cx, cy, cw, ch) = pane_content_bounds(pane);
        if cw == 0 || ch == 0 {
            return;
        }
        let mut row_cells = Vec::with_capacity(usize::from(cw));
        for row in 0..ch {
            row_cells.clear();
            let abs_y = cy.saturating_add(row);
            for col in 0..cw {
                let abs_x = cx.saturating_add(col);
                if let Some(cell) = snapshot.cell(abs_x, abs_y) {
                    row_cells.push(cell.clone());
                }
            }
            self.scan_row_cells(
                PaneTarget::Visible { pane_index, layer },
                usize::from(row),
                &row_cells,
                needle,
                options,
            );
            if self.truncated {
                return;
            }
        }
    }

    fn search_scrollback(
        &mut self,
        pane_index: usize,
        layer: PaneLayer,
        sb: &crate::scrollback::PaneScrollback,
        needle: &str,
        options: SearchOptions,
    ) {
        // Scan newest-first so more recent scrollback lines appear earlier.
        for line_idx in (0..sb.len()).rev() {
            let Some(line) = sb.line(line_idx) else {
                continue;
            };
            self.scan_row_cells(
                PaneTarget::Scrollback { pane_index, layer },
                line_idx,
                line.cells(),
                needle,
                options,
            );
            if self.truncated {
                return;
            }
        }
    }

    fn scan_row_cells(
        &mut self,
        target: PaneTarget,
        line_index: usize,
        cells: &[SurfaceCell],
        needle: &str,
        options: SearchOptions,
    ) {
        // Build searchable string while tracking (byte_start, byte_end, col_start, col_end) per cell.
        let mut haystack = String::new();
        let mut spans: Vec<(usize, usize, usize, usize)> = Vec::new();

        for (col_idx, cell) in cells.iter().enumerate() {
            if cell.width == 0 {
                continue;
            }
            let raw_text = cell.cluster.as_deref();
            let piece = match (raw_text, options.case_sensitive) {
                (Some(s), true) => s.to_owned(),
                (Some(s), false) => s.to_lowercase(),
                (None, true) => cell.ch.to_string(),
                (None, false) => cell.ch.to_lowercase().to_string(),
            };
            let byte_start = haystack.len();
            haystack.push_str(&piece);
            let byte_end = haystack.len();
            let width = usize::from(cell.width.max(1));
            spans.push((byte_start, byte_end, col_idx, col_idx.saturating_add(width)));
        }

        let mut search_from = 0usize;
        while let Some(slice) = haystack.get(search_from..) {
            let Some(rel_pos) = slice.find(needle) else {
                break;
            };
            let abs_start = search_from.saturating_add(rel_pos);
            let abs_end = abs_start.saturating_add(needle.len());

            if let Some((col_start, col_end)) =
                map_byte_span_to_cols(&spans, abs_start, abs_end)
            {
                if self.matches.len() >= options.max_matches {
                    self.truncated = true;
                    return;
                }
                self.matches.push(SearchMatch {
                    target,
                    line_index,
                    col_start,
                    col_end,
                });
                // Advance past this match without overlapping.
                search_from = abs_end.max(abs_start.saturating_add(1));
            } else {
                // Step by one UTF-8 scalar on rejected mid-cell grapheme/case-fold hits.
                let step = haystack
                    .get(abs_start..)
                    .and_then(|s| s.chars().next())
                    .map_or(1, char::len_utf8);
                search_from = abs_start.saturating_add(step);
            }

            if search_from >= haystack.len() {
                break;
            }
        }
    }
}

fn map_byte_span_to_cols(
    spans: &[(usize, usize, usize, usize)],
    byte_start: usize,
    byte_end: usize,
) -> Option<(usize, usize)> {
    let mut col_start: Option<usize> = None;
    let mut col_end: Option<usize> = None;

    for &(b_start, b_end, c_start, c_end) in spans {
        if col_start.is_none() && b_start == byte_start {
            col_start = Some(c_start);
        }
        if col_start.is_some() && b_end == byte_end {
            col_end = Some(c_end);
            break;
        }
    }

    Some((col_start?, col_end?))
}
