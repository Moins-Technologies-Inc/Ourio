//! Reusable flat cell surface buffer, delta applier, ack pacing tracker, and read-only
//! [`SurfaceSnapshot`] for `sugarloaf` consumption.
//!
//! # Example
//!
//! ```
//! use ourio_renderframe::frame::{FrameEncoder, decode_frame};
//! use ourio_renderframe::records::WireCell;
//! use ourio_renderframe::surface::RenderSurface;
//!
//! let mut surface = RenderSurface::new(4, 2);
//! let mut enc = FrameEncoder::new(4, 2, 1);
//! enc.push_row(0, 0, &[WireCell { ch: 'X' as u32, ..WireCell::BLANK }]);
//! let bytes = enc.finish();
//! let decoded = decode_frame(&bytes).unwrap();
//! surface.apply(&decoded).unwrap();
//! assert_eq!(surface.snapshot().cell(0, 0).unwrap().ch, 'X');
//! ```

use std::collections::{BTreeMap, HashMap};

use crate::error::DecodeError;
use crate::frame::DecodedFrame;
use crate::records::{
    ClusterRecord, CursorState, GraphicsMedium, GraphicsRecord, LINK_NONE, PaneRect,
    ScrollEntry, ShiftEntry, TypedRecord, WireCell, WireColor,
};

/// Maximum number of unacknowledged frames before pacing requires a `RenderFrameAck`.
///
/// Zellij `v0.46.1` permits at most 1 in-flight frame per direct `RenderFrame` client.
pub const MAX_UNACKED_FRAMES: usize = 1;

/// Stateful resident image registered via [`GraphicsRecord::Residency`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphicsResidency {
    /// Unique image identifier.
    pub id: u64,
    /// Pixel width.
    pub width: u32,
    /// Pixel height.
    pub height: u32,
    /// Pixel format (`0` = RGBA8).
    pub format: u32,
    /// Inline or shared-memory medium.
    pub medium: GraphicsMedium,
    /// Uncompressed pixel byte length.
    pub byte_len: u32,
    /// Inline pixels or shared file path bytes.
    pub data: Vec<u8>,
}

/// Stateful live image placement registered via [`GraphicsRecord::Placement`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GraphicsPlacement {
    /// Resident image identifier.
    pub image_id: u64,
    /// Placement identifier.
    pub placement_id: u64,
    /// Target cell column.
    pub cell_x: u32,
    /// Target cell row.
    pub cell_y: u32,
    /// Sub-cell X pixel offset.
    pub offset_x: u32,
    /// Sub-cell Y pixel offset.
    pub offset_y: u32,
    /// Source crop X.
    pub source_x: u32,
    /// Source crop Y.
    pub source_y: u32,
    /// Source crop width.
    pub source_w: u32,
    /// Source crop height.
    pub source_h: u32,
    /// Z-index layer.
    pub z: i32,
}

/// Resolved cell stored inside [`RenderSurface`] for rendering by `sugarloaf`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SurfaceCell {
    /// Base Unicode character (or `' '` when backed by a grapheme cluster).
    pub ch: char,
    /// Optional resolved UTF-8 grapheme cluster text when `WireCell::ch >= CLUSTER_CH_BASE`.
    pub cluster: Option<String>,
    /// Foreground color.
    pub fg: WireColor,
    /// Background color.
    pub bg: WireColor,
    /// Underline color.
    pub underline_color: WireColor,
    /// Attribute and underline bitmask.
    pub attrs: u16,
    /// Cell display width (`0`, `1`, or `2`).
    pub width: u8,
    /// Raw hyperlink ID (`0` = none).
    pub link_id: u8,
    /// Resolved OSC-8 hyperlink URI, if present.
    pub link_uri: Option<String>,
}

impl SurfaceCell {
    /// Create a blank default cell.
    pub fn blank() -> Self {
        Self {
            ch: ' ',
            cluster: None,
            fg: WireColor::Default,
            bg: WireColor::Default,
            underline_color: WireColor::Default,
            attrs: 0,
            width: 1,
            link_id: LINK_NONE,
            link_uri: None,
        }
    }

    fn reset_blank(&mut self) {
        self.ch = ' ';
        self.cluster = None;
        self.fg = WireColor::Default;
        self.bg = WireColor::Default;
        self.underline_color = WireColor::Default;
        self.attrs = 0;
        self.width = 1;
        self.link_id = LINK_NONE;
        self.link_uri = None;
    }

    fn overwrite_from_wire(
        &mut self,
        wire: &WireCell,
        clusters: &[&ClusterRecord],
        links: &HashMap<u8, String>,
    ) {
        if let Some(cid) = wire.cluster_id() {
            self.ch = ' ';
            self.cluster = clusters
                .iter()
                .find_map(|rec| rec.get(cid))
                .map(str::to_owned);
        } else {
            self.ch = wire.character();
            self.cluster = None;
        }
        self.fg = WireColor::decode(wire.fg);
        self.bg = WireColor::decode(wire.bg);
        self.underline_color = WireColor::decode(wire.underline_color);
        self.attrs = wire.attrs;
        self.width = wire.width;
        self.link_id = wire.link;
        self.link_uri = if wire.link == LINK_NONE {
            None
        } else {
            links.get(&wire.link).cloned()
        };
    }
}

impl Default for SurfaceCell {
    fn default() -> Self {
        Self::blank()
    }
}

/// Read-only view over a [`RenderSurface`] for consumption by `sugarloaf`.
#[derive(Debug, Clone, Copy)]
pub struct SurfaceSnapshot<'a> {
    cols: u16,
    rows: u16,
    cells: &'a [SurfaceCell],
    panes: &'a [PaneRect],
    resident_images: &'a BTreeMap<u64, GraphicsResidency>,
    live_placements: &'a BTreeMap<(u64, u64), GraphicsPlacement>,
    graphics: &'a [GraphicsRecord],
    scrolls: &'a [ScrollEntry],
    cursor: CursorState,
    last_seq: Option<u64>,
}

impl<'a> SurfaceSnapshot<'a> {
    /// Viewport width in columns.
    pub const fn cols(&self) -> u16 {
        self.cols
    }

    /// Viewport height in rows.
    pub const fn rows(&self) -> u16 {
        self.rows
    }

    /// Flat row-major slice of all surface cells (`len == cols * rows`).
    pub const fn cells(&self) -> &'a [SurfaceCell] {
        self.cells
    }

    /// Look up a cell at `(x, y)` without panicking.
    pub fn cell(&self, x: u16, y: u16) -> Option<&'a SurfaceCell> {
        if x >= self.cols || y >= self.rows {
            return None;
        }
        let idx = usize::from(y)
            .checked_mul(usize::from(self.cols))?
            .checked_add(usize::from(x))?;
        self.cells.get(idx)
    }

    /// Latest pane geometry rectangles.
    pub const fn panes(&self) -> &'a [PaneRect] {
        self.panes
    }

    /// Stateful resident images currently retained by the surface.
    pub const fn resident_images(&self) -> &'a BTreeMap<u64, GraphicsResidency> {
        self.resident_images
    }

    /// Stateful live graphics placements currently active on the surface.
    pub const fn live_placements(&self) -> &'a BTreeMap<(u64, u64), GraphicsPlacement> {
        self.live_placements
    }

    /// Pending graphics records accumulated since the last [`RenderSurface::take_graphics_events`].
    pub const fn graphics(&self) -> &'a [GraphicsRecord] {
        self.graphics
    }

    /// Pending scroll deltas accumulated since the last [`RenderSurface::take_scroll_deltas`].
    pub const fn scrolls(&self) -> &'a [ScrollEntry] {
        self.scrolls
    }

    /// Latest cursor state.
    pub const fn cursor(&self) -> CursorState {
        self.cursor
    }

    /// Most recently applied `RenderFrame` sequence number.
    pub const fn last_seq(&self) -> Option<u64> {
        self.last_seq
    }
}

/// Reusable terminal grid buffer that applies incremental `RenderFrame` deltas in place.
#[derive(Debug, Clone)]
pub struct RenderSurface {
    cols: u16,
    rows: u16,
    cells: Vec<SurfaceCell>,
    panes: Vec<PaneRect>,
    links: HashMap<u8, String>,
    resident_images: BTreeMap<u64, GraphicsResidency>,
    live_placements: BTreeMap<(u64, u64), GraphicsPlacement>,
    graphics_events: Vec<GraphicsRecord>,
    scroll_deltas: Vec<ScrollEntry>,
    cursor: CursorState,
    last_seq: Option<u64>,
    last_acked_seq: Option<u64>,
    unacked_frames: usize,
}

impl RenderSurface {
    /// Allocate a reusable surface with dimensions `(cols, rows)`.
    pub fn new(cols: u16, rows: u16) -> Self {
        let total = usize::from(cols).saturating_mul(usize::from(rows));
        Self {
            cols,
            rows,
            cells: vec![SurfaceCell::blank(); total],
            panes: Vec::new(),
            links: HashMap::new(),
            resident_images: BTreeMap::new(),
            live_placements: BTreeMap::new(),
            graphics_events: Vec::new(),
            scroll_deltas: Vec::new(),
            cursor: CursorState::default(),
            last_seq: None,
            last_acked_seq: None,
            unacked_frames: 0,
        }
    }

    /// Current allocated capacity of the flat cell buffer.
    pub fn buffer_capacity(&self) -> usize {
        self.cells.capacity()
    }

    /// Most recently applied `RenderFrame` sequence number.
    pub const fn last_seq(&self) -> Option<u64> {
        self.last_seq
    }

    /// Sequence number awaiting acknowledgment (`Some(last)` when `last_seq > last_acked_seq`).
    pub fn pending_ack_seq(&self) -> Option<u64> {
        let last = self.last_seq?;
        match self.last_acked_seq {
            Some(acked) if last <= acked => None,
            _ => Some(last),
        }
    }

    /// Number of applied frames awaiting a `RenderFrameAck`.
    pub const fn unacked_frames(&self) -> usize {
        self.unacked_frames
    }

    /// Returns `true` when `unacked_frames >= MAX_UNACKED_FRAMES` (`>= 1`).
    pub const fn needs_ack(&self) -> bool {
        self.unacked_frames >= MAX_UNACKED_FRAMES
    }

    /// Record that `seq` has been acknowledged to the server.
    ///
    /// Duplicate or stale acknowledgments (`seq <= last_acked_seq`) are ignored.
    pub fn ack_frame(&mut self, seq: u64) {
        if let Some(prev) = self.last_acked_seq
            && seq <= prev
        {
            return;
        }
        self.last_acked_seq = Some(seq);
        if self.last_seq.is_some_and(|last| seq >= last) {
            self.unacked_frames = 0;
        } else {
            self.unacked_frames = self.unacked_frames.saturating_sub(1);
        }
    }

    /// Stateful resident images currently retained by the surface.
    pub const fn resident_images(&self) -> &BTreeMap<u64, GraphicsResidency> {
        &self.resident_images
    }

    /// Stateful live graphics placements currently active on the surface.
    pub const fn live_placements(&self) -> &BTreeMap<(u64, u64), GraphicsPlacement> {
        &self.live_placements
    }

    /// Drain all graphics records accumulated across `apply()` calls since the last drain.
    pub fn take_graphics_events(&mut self) -> Vec<GraphicsRecord> {
        std::mem::take(&mut self.graphics_events)
    }

    /// Drain all scroll deltas accumulated across `apply()` calls since the last drain.
    pub fn take_scroll_deltas(&mut self) -> Vec<ScrollEntry> {
        std::mem::take(&mut self.scroll_deltas)
    }

    /// Borrow a read-only [`SurfaceSnapshot`] for `sugarloaf` rendering.
    pub fn snapshot(&self) -> SurfaceSnapshot<'_> {
        SurfaceSnapshot {
            cols: self.cols,
            rows: self.rows,
            cells: &self.cells,
            panes: &self.panes,
            resident_images: &self.resident_images,
            live_placements: &self.live_placements,
            graphics: &self.graphics_events,
            scrolls: &self.scroll_deltas,
            cursor: self.cursor,
            last_seq: self.last_seq,
        }
    }

    /// Apply a validated [`DecodedFrame`] to the surface in place.
    ///
    /// Reuses the existing `Vec<SurfaceCell>` allocation whenever `(cols, rows)` match.
    pub fn apply(&mut self, frame: &DecodedFrame<'_>) -> Result<(), DecodeError> {
        let target_cols = frame.header.cols;
        let target_rows = frame.header.rows;
        let target_len = usize::from(target_cols)
            .checked_mul(usize::from(target_rows))
            .ok_or(DecodeError::ArithmeticOverflow)?;

        let resized = target_cols != self.cols || target_rows != self.rows;
        if resized {
            self.cols = target_cols;
            self.rows = target_rows;
            self.cells.clear();
            self.cells.resize_with(target_len, SurfaceCell::blank);
            self.panes.clear();
            self.links.clear();
        } else if frame.header.clear() || frame.header.full_repaint() {
            for cell in &mut self.cells {
                cell.reset_blank();
            }
            self.links.clear();
        }

        if frame.header.clear() {
            self.resident_images.clear();
            self.live_placements.clear();
        }

        // Collect typed records for this frame without wiping accumulated event queues
        let mut cluster_records: Vec<&ClusterRecord> = Vec::new();
        let mut shifts: Vec<ShiftEntry> = Vec::new();

        for rec in &frame.typed_records {
            match rec {
                TypedRecord::Graphics(g) => {
                    self.apply_graphics_state(g);
                    self.graphics_events.push(g.clone());
                }
                TypedRecord::Geometry(geo) => {
                    self.panes.clear();
                    self.panes.extend_from_slice(&geo.panes);
                }
                TypedRecord::Links(link_rec) => {
                    for entry in &link_rec.entries {
                        self.links.insert(entry.id, entry.uri.clone());
                    }
                }
                TypedRecord::Scroll(scroll_rec) => {
                    self.scroll_deltas.extend_from_slice(&scroll_rec.entries);
                }
                TypedRecord::Clusters(cluster_rec) => {
                    cluster_records.push(cluster_rec);
                }
                TypedRecord::Shifts(shift_rec) => {
                    shifts.extend_from_slice(&shift_rec.entries);
                }
            }
        }

        // Apply row shifts before blitting updated RowRecords
        for shift in &shifts {
            self.apply_shift(shift);
        }

        // Blit RowRecords into the flat buffer
        let cols_usize = usize::from(self.cols);
        let mut cell_cursor = 0usize;
        for row_rec in &frame.rows {
            let run_len = usize::from(row_rec.len);
            let row_start = usize::from(row_rec.y)
                .checked_mul(cols_usize)
                .and_then(|r| r.checked_add(usize::from(row_rec.x0)))
                .ok_or(DecodeError::ArithmeticOverflow)?;
            for offset in 0..run_len {
                let wire = frame.cells.get(cell_cursor).ok_or(DecodeError::TooShort)?;
                if let Some(dst) = self.cells.get_mut(row_start + offset) {
                    dst.overwrite_from_wire(wire, &cluster_records, &self.links);
                }
                cell_cursor += 1;
            }
        }

        self.cursor = frame.header.cursor;
        self.last_seq = Some(frame.header.seq);
        self.unacked_frames = self.unacked_frames.saturating_add(1);
        Ok(())
    }

    fn apply_graphics_state(&mut self, record: &GraphicsRecord) {
        match record {
            GraphicsRecord::Residency {
                id,
                width,
                height,
                format,
                medium,
                byte_len,
                data,
            } => {
                self.resident_images.insert(
                    *id,
                    GraphicsResidency {
                        id: *id,
                        width: *width,
                        height: *height,
                        format: *format,
                        medium: *medium,
                        byte_len: *byte_len,
                        data: data.clone(),
                    },
                );
            }
            GraphicsRecord::Placement {
                image_id,
                placement_id,
                cell_x,
                cell_y,
                offset_x,
                offset_y,
                source_x,
                source_y,
                source_w,
                source_h,
                z,
            } => {
                self.live_placements.insert(
                    (*image_id, *placement_id),
                    GraphicsPlacement {
                        image_id: *image_id,
                        placement_id: *placement_id,
                        cell_x: *cell_x,
                        cell_y: *cell_y,
                        offset_x: *offset_x,
                        offset_y: *offset_y,
                        source_x: *source_x,
                        source_y: *source_y,
                        source_w: *source_w,
                        source_h: *source_h,
                        z: *z,
                    },
                );
            }
            GraphicsRecord::DeleteImage { id } => {
                self.resident_images.remove(id);
                self.live_placements.retain(|&(img_id, _), _| img_id != *id);
            }
            GraphicsRecord::DeletePlacement {
                image_id,
                placement_id,
            } => {
                self.live_placements.remove(&(*image_id, *placement_id));
            }
            GraphicsRecord::Clear => {
                self.live_placements.clear();
            }
            GraphicsRecord::SixelChunk { .. } => {}
        }
    }

    fn apply_shift(&mut self, shift: &ShiftEntry) {
        let cols = usize::from(self.cols);
        let rows = usize::from(self.rows);
        if !shift.fits(cols, rows) {
            return;
        }
        let x = usize::from(shift.x);
        let y = usize::from(shift.y);
        let width = usize::from(shift.cols);
        let height = usize::from(shift.rows);
        let lines = usize::from(shift.lines);

        for row in y..(y + height) {
            let dst_start = row * cols + x;
            if row + lines < y + height {
                let src_start = (row + lines) * cols + x;
                for col_offset in 0..width {
                    let src_val = self.cells.get(src_start + col_offset).cloned();
                    if let (Some(val), Some(dst)) =
                        (src_val, self.cells.get_mut(dst_start + col_offset))
                    {
                        *dst = val;
                    }
                }
            } else {
                for col_offset in 0..width {
                    if let Some(dst) = self.cells.get_mut(dst_start + col_offset) {
                        dst.reset_blank();
                    }
                }
            }
        }
    }
}
