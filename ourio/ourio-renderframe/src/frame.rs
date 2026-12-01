//! Binary `RenderFrame` (`WIRE_VERSION` `2..=4`) validator, decoder, and encoder.
//!
//! # Example
//!
//! ```
//! use ourio_renderframe::frame::{FrameEncoder, decode_frame};
//! use ourio_renderframe::records::WireCell;
//!
//! let mut enc = FrameEncoder::new(8, 2, 1);
//! enc.push_row(0, 0, &[WireCell::BLANK]);
//! let bytes = enc.finish();
//! let frame = decode_frame(&bytes).unwrap();
//! assert_eq!(frame.header.seq, 1);
//! assert_eq!(frame.cells.len(), 1);
//! ```

use std::collections::BTreeSet;

use crate::error::DecodeError;
use crate::records::{
    CLUSTER_CH_BASE, CURSOR_BLINKING, CursorShape, CursorState, TypedRecord, WireCell,
    decode_typed_records, encode_typed_record, take_u16, take_u32, take_u64,
};

/// Oldest supported binary `RenderFrame` wire version (`2`).
pub const OLDEST_WIRE_VERSION: u8 = 2;
/// Latest supported binary `RenderFrame` wire version (`4` in Zellij `v0.46.1`).
pub const WIRE_VERSION: u8 = 4;
/// Fixed byte length of `FrameHeader` (`48`).
pub const HEADER_LEN: usize = 48;
/// Fixed byte length of `RowRecord` (`8`).
pub const ROW_RECORD_LEN: usize = 8;
/// Fixed byte length of `WireCell` (`20`).
pub const CELL_LEN: usize = 20;

/// Header flag bit: full viewport repaint.
pub const FLAG_FULL_REPAINT: u8 = 1 << 0;
/// Header flag bit: clear surface to blank before applying rows.
pub const FLAG_CLEAR: u8 = 1 << 1;

/// Decoded 48-byte `FrameHeader`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameHeader {
    /// Wire format version (`2..=4`).
    pub version: u8,
    /// Bitmask of `FLAG_FULL_REPAINT` and `FLAG_CLEAR`.
    pub flags: u8,
    /// Viewport width in columns.
    pub cols: u16,
    /// Viewport height in rows.
    pub rows: u16,
    /// Monotonic frame sequence number (echoed in `RenderFrameAck`).
    pub seq: u64,
    /// Cursor position, shape, blink, and visibility.
    pub cursor: CursorState,
    /// Number of 8-byte `RowRecord` entries starting at offset `48`.
    pub row_record_count: u32,
    /// 4-byte-aligned byte offset of the `WireCell` array.
    pub cells_offset: u32,
    /// Byte length of the `WireCell` array (`% 20 == 0`).
    pub cells_len: u32,
    /// 4-byte-aligned byte offset of the typed record stream.
    pub graphics_offset: u32,
    /// Byte length of the typed record stream.
    pub graphics_len: u32,
    /// Byte offset of raw ANSI/OSC sideband bytes.
    pub sideband_offset: u32,
    /// Byte length of raw ANSI/OSC sideband bytes.
    pub sideband_len: u32,
}

impl FrameHeader {
    /// Whether `FLAG_FULL_REPAINT` is set.
    pub const fn full_repaint(&self) -> bool {
        (self.flags & FLAG_FULL_REPAINT) != 0
    }

    /// Whether `FLAG_CLEAR` is set.
    pub const fn clear(&self) -> bool {
        (self.flags & FLAG_CLEAR) != 0
    }
}

/// 8-byte row run descriptor pointing into the `cells` section.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RowRecord {
    /// 0-based row index (`< FrameHeader::rows`).
    pub y: u16,
    /// 0-based starting column (`x0 + len <= FrameHeader::cols`).
    pub x0: u16,
    /// Number of contiguous [`WireCell`]s in this run.
    pub len: u16,
}

/// Validated, decoded `RenderFrame` borrowing the raw sideband slice from the input buffer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedFrame<'a> {
    /// Validated 48-byte header.
    pub header: FrameHeader,
    /// Validated row run descriptors.
    pub rows: Vec<RowRecord>,
    /// Decoded `WireCell` entries (length equals the sum of `RowRecord::len`).
    pub cells: Vec<WireCell>,
    /// Decoded typed records (`kind = 0..=10`) from the `graphics` section.
    pub typed_records: Vec<TypedRecord>,
    /// Raw ANSI/OSC sideband slice.
    pub sideband: &'a [u8],
}

/// Validate and decode a binary `RenderFrame` payload (`WIRE_VERSION` `2..=4`).
///
/// Enforces checked arithmetic, section alignment (`cells_offset % 4 == 0`,
/// `graphics_offset % 4 == 0`, `cells_len % 20 == 0`), row-run bounds, exact cell-count
/// parity, and strict validation of all typed records (`0..=10`).
pub fn decode_frame(buffer: &[u8]) -> Result<DecodedFrame<'_>, DecodeError> {
    if buffer.len() < HEADER_LEN {
        return Err(DecodeError::TooShort);
    }

    let version = *buffer.first().ok_or(DecodeError::TooShort)?;
    if !(OLDEST_WIRE_VERSION..=WIRE_VERSION).contains(&version) {
        return Err(DecodeError::UnsupportedVersion(version));
    }

    let flags = *buffer.get(1).ok_or(DecodeError::TooShort)?;
    let cols = take_u16(buffer, 2).ok_or(DecodeError::TooShort)?;
    let rows = take_u16(buffer, 4).ok_or(DecodeError::TooShort)?;
    let seq = take_u64(buffer, 6).ok_or(DecodeError::TooShort)?;
    let cursor_x = take_u16(buffer, 14).ok_or(DecodeError::TooShort)?;
    let cursor_y = take_u16(buffer, 16).ok_or(DecodeError::TooShort)?;
    let cursor_shape_raw = *buffer.get(18).ok_or(DecodeError::TooShort)?;
    let cursor_visible = *buffer.get(19).ok_or(DecodeError::TooShort)? != 0;
    let row_record_count = take_u32(buffer, 20).ok_or(DecodeError::TooShort)?;
    let cells_offset = take_u32(buffer, 24).ok_or(DecodeError::TooShort)?;
    let cells_len = take_u32(buffer, 28).ok_or(DecodeError::TooShort)?;
    let graphics_offset = take_u32(buffer, 32).ok_or(DecodeError::TooShort)?;
    let graphics_len = take_u32(buffer, 36).ok_or(DecodeError::TooShort)?;
    let sideband_offset = take_u32(buffer, 40).ok_or(DecodeError::TooShort)?;
    let sideband_len = take_u32(buffer, 44).ok_or(DecodeError::TooShort)?;

    let header = FrameHeader {
        version,
        flags,
        cols,
        rows,
        seq,
        cursor: CursorState {
            x: cursor_x,
            y: cursor_y,
            shape: CursorShape::from_wire(cursor_shape_raw),
            blinking: (cursor_shape_raw & CURSOR_BLINKING) != 0,
            visible: cursor_visible,
        },
        row_record_count,
        cells_offset,
        cells_len,
        graphics_offset,
        graphics_len,
        sideband_offset,
        sideband_len,
    };

    // Validate row records section
    let row_count = row_record_count as usize;
    let rows_byte_len = row_count
        .checked_mul(ROW_RECORD_LEN)
        .ok_or(DecodeError::ArithmeticOverflow)?;
    let rows_slice = checked_section(buffer, "rows", HEADER_LEN, rows_byte_len)?;
    let rows_end = HEADER_LEN
        .checked_add(rows_byte_len)
        .ok_or(DecodeError::ArithmeticOverflow)?;

    // Validate cells section ordering, alignment, and bounds
    let c_off = cells_offset as usize;
    let c_len = cells_len as usize;
    if c_off < rows_end {
        return Err(DecodeError::OverlappingSections {
            section: "cells",
            offset: c_off,
            min_offset: rows_end,
        });
    }
    if !c_off.is_multiple_of(4) {
        return Err(DecodeError::MisalignedSection {
            section: "cells",
            offset: c_off,
            align: 4,
        });
    }
    if !c_len.is_multiple_of(CELL_LEN) {
        return Err(DecodeError::InvalidCellsLength(c_len));
    }
    let cells_slice = checked_section(buffer, "cells", c_off, c_len)?;
    let cells_end = c_off
        .checked_add(c_len)
        .ok_or(DecodeError::ArithmeticOverflow)?;
    let declared_cells = c_len / CELL_LEN;

    // Validate graphics section ordering, alignment, and bounds
    let g_off = graphics_offset as usize;
    let g_len = graphics_len as usize;
    if g_off < cells_end {
        return Err(DecodeError::OverlappingSections {
            section: "graphics",
            offset: g_off,
            min_offset: cells_end,
        });
    }
    if !g_off.is_multiple_of(4) {
        return Err(DecodeError::MisalignedSection {
            section: "graphics",
            offset: g_off,
            align: 4,
        });
    }
    let graphics_slice = checked_section(buffer, "graphics", g_off, g_len)?;
    let graphics_end = g_off
        .checked_add(g_len)
        .ok_or(DecodeError::ArithmeticOverflow)?;

    // Validate sideband section ordering and bounds
    let s_off = sideband_offset as usize;
    let s_len = sideband_len as usize;
    if s_off < graphics_end {
        return Err(DecodeError::OverlappingSections {
            section: "sideband",
            offset: s_off,
            min_offset: graphics_end,
        });
    }
    let sideband = checked_section(buffer, "sideband", s_off, s_len)?;

    // Decode & bounds-check row records
    let mut decoded_rows = Vec::with_capacity(row_count.min(4096));
    let mut row_cells_sum = 0usize;
    for idx in 0..row_count {
        let base = idx
            .checked_mul(ROW_RECORD_LEN)
            .ok_or(DecodeError::ArithmeticOverflow)?;
        let y = take_u16(rows_slice, base).ok_or(DecodeError::TooShort)?;
        let x0 = take_u16(rows_slice, base + 2).ok_or(DecodeError::TooShort)?;
        let len = take_u16(rows_slice, base + 4).ok_or(DecodeError::TooShort)?;
        let end_x = u32::from(x0) + u32::from(len);
        if y >= rows || end_x > u32::from(cols) {
            return Err(DecodeError::RowOutOfBounds {
                y,
                x0,
                len,
                cols,
                rows,
            });
        }
        row_cells_sum = row_cells_sum
            .checked_add(usize::from(len))
            .ok_or(DecodeError::ArithmeticOverflow)?;
        decoded_rows.push(RowRecord { y, x0, len });
    }

    if row_cells_sum != declared_cells {
        return Err(DecodeError::CellCountMismatch {
            row_cells: row_cells_sum,
            declared_cells,
        });
    }

    // Decode cells
    let mut cells = Vec::with_capacity(declared_cells);
    for idx in 0..declared_cells {
        let base = idx
            .checked_mul(CELL_LEN)
            .ok_or(DecodeError::ArithmeticOverflow)?;
        let cell_bytes = cells_slice
            .get(base..base + CELL_LEN)
            .ok_or(DecodeError::TooShort)?;
        let cell = WireCell::decode(cell_bytes).ok_or(DecodeError::TooShort)?;
        cells.push(cell);
    }

    // Decode typed records in graphics section
    let typed_records = decode_typed_records(graphics_slice, header.version, cols, rows)?;

    // Validate cross-record cluster ID uniqueness and cell cluster references
    let mut cluster_ids = BTreeSet::new();
    for rec in &typed_records {
        if let TypedRecord::Clusters(cluster_rec) = rec {
            for entry in &cluster_rec.entries {
                if !cluster_ids.insert(entry.id) {
                    return Err(DecodeError::InvalidRecord {
                        kind: 9,
                        detail: "duplicate cluster id across frame records",
                    });
                }
            }
        }
    }
    for cell in &cells {
        if cell.ch >= CLUSTER_CH_BASE {
            if header.version < 4 {
                return Err(DecodeError::InvalidRecord {
                    kind: 9,
                    detail: "cluster cell reference requires wire version >= 4",
                });
            }
            let Some(cid) = cell.cluster_id() else {
                return Err(DecodeError::InvalidRecord {
                    kind: 9,
                    detail: "cluster cell id exceeds u16::MAX",
                });
            };
            if !cluster_ids.contains(&cid) {
                return Err(DecodeError::InvalidRecord {
                    kind: 9,
                    detail: "dangling cluster cell reference",
                });
            }
        }
    }

    tracing::trace!(
        version = header.version,
        seq = header.seq,
        cols = header.cols,
        rows = header.rows,
        row_records = decoded_rows.len(),
        cells = cells.len(),
        typed_records = typed_records.len(),
        sideband_len = sideband.len(),
        "decoded RenderFrame"
    );

    Ok(DecodedFrame {
        header,
        rows: decoded_rows,
        cells,
        typed_records,
        sideband,
    })
}

fn checked_section<'a>(
    buffer: &'a [u8],
    section: &'static str,
    offset: usize,
    len: usize,
) -> Result<&'a [u8], DecodeError> {
    let end = offset
        .checked_add(len)
        .ok_or(DecodeError::ArithmeticOverflow)?;
    buffer
        .get(offset..end)
        .ok_or(DecodeError::SectionOutOfBounds {
            section,
            offset,
            len,
            total: buffer.len(),
        })
}

/// Builder for valid binary `RenderFrame` payloads (useful for tests, fixtures, and loopback).
#[derive(Debug, Clone)]
pub struct FrameEncoder {
    version: u8,
    flags: u8,
    cols: u16,
    rows: u16,
    seq: u64,
    cursor: CursorState,
    row_records: Vec<RowRecord>,
    cells: Vec<WireCell>,
    typed_records: Vec<TypedRecord>,
    sideband: Vec<u8>,
}

impl FrameEncoder {
    /// Create a new `WIRE_VERSION = 4` encoder for a `(cols, rows)` frame.
    pub fn new(cols: u16, rows: u16, seq: u64) -> Self {
        Self {
            version: WIRE_VERSION,
            flags: 0,
            cols,
            rows,
            seq,
            cursor: CursorState::default(),
            row_records: Vec::new(),
            cells: Vec::new(),
            typed_records: Vec::new(),
            sideband: Vec::new(),
        }
    }

    /// Override the wire version byte (e.g. to emit version `2`, `3`, or `4`).
    pub fn set_version(&mut self, version: u8) {
        self.version = version;
    }

    /// Set the `FrameHeader::flags` bitmask (`FLAG_FULL_REPAINT`, `FLAG_CLEAR`).
    pub fn set_flags(&mut self, flags: u8) {
        self.flags = flags;
    }

    /// Set the cursor state written into `FrameHeader`.
    pub fn set_cursor(&mut self, cursor: CursorState) {
        self.cursor = cursor;
    }

    /// Append a row run and its associated [`WireCell`] slice.
    pub fn push_row(&mut self, y: u16, x0: u16, run: &[WireCell]) {
        self.row_records.push(RowRecord {
            y,
            x0,
            len: run.len() as u16,
        });
        self.cells.extend_from_slice(run);
    }

    /// Append a typed record to the `graphics` section.
    pub fn push_typed_record(&mut self, record: TypedRecord) {
        self.typed_records.push(record);
    }

    /// Set raw sideband bytes appended at the end of the frame.
    pub fn set_sideband(&mut self, bytes: &[u8]) {
        self.sideband.clear();
        self.sideband.extend_from_slice(bytes);
    }

    /// Serialize the complete binary `RenderFrame`.
    pub fn finish(&self) -> Vec<u8> {
        let mut rows_bytes = Vec::with_capacity(self.row_records.len() * ROW_RECORD_LEN);
        for r in &self.row_records {
            rows_bytes.extend_from_slice(&r.y.to_le_bytes());
            rows_bytes.extend_from_slice(&r.x0.to_le_bytes());
            rows_bytes.extend_from_slice(&r.len.to_le_bytes());
            rows_bytes.extend_from_slice(&0u16.to_le_bytes());
        }

        let mut cells_bytes = Vec::with_capacity(self.cells.len() * CELL_LEN);
        for c in &self.cells {
            c.encode(&mut cells_bytes);
        }

        let mut graphics_bytes = Vec::new();
        for rec in &self.typed_records {
            encode_typed_record(rec, &mut graphics_bytes);
        }

        let cells_offset = HEADER_LEN + rows_bytes.len();
        let graphics_offset = cells_offset + cells_bytes.len();
        let sideband_offset = graphics_offset + graphics_bytes.len();

        let mut out = Vec::with_capacity(sideband_offset + self.sideband.len());
        out.push(self.version);
        out.push(self.flags);
        out.extend_from_slice(&self.cols.to_le_bytes());
        out.extend_from_slice(&self.rows.to_le_bytes());
        out.extend_from_slice(&self.seq.to_le_bytes());
        out.extend_from_slice(&self.cursor.x.to_le_bytes());
        out.extend_from_slice(&self.cursor.y.to_le_bytes());
        let shape_byte = self.cursor.shape.to_wire()
            | if self.cursor.blinking {
                CURSOR_BLINKING
            } else {
                0
            };
        out.push(shape_byte);
        out.push(u8::from(self.cursor.visible));
        out.extend_from_slice(&(self.row_records.len() as u32).to_le_bytes());
        out.extend_from_slice(&(cells_offset as u32).to_le_bytes());
        out.extend_from_slice(&(cells_bytes.len() as u32).to_le_bytes());
        out.extend_from_slice(&(graphics_offset as u32).to_le_bytes());
        out.extend_from_slice(&(graphics_bytes.len() as u32).to_le_bytes());
        out.extend_from_slice(&(sideband_offset as u32).to_le_bytes());
        out.extend_from_slice(&(self.sideband.len() as u32).to_le_bytes());

        out.extend_from_slice(&rows_bytes);
        out.extend_from_slice(&cells_bytes);
        out.extend_from_slice(&graphics_bytes);
        out.extend_from_slice(&self.sideband);
        out
    }
}
