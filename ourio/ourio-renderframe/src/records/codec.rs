//! Binary encoders and bounds-checked decoders for `graphics`-section typed records (`0..=10`).

use crate::error::DecodeError;

use super::{
    ClusterEntry, ClusterRecord, GeometryRecord, GraphicsMedium, GraphicsRecord,
    LINK_NONE, LinkEntry, LinkRecord, MAX_CLUSTER_ENTRY_LEN, MAX_CLUSTER_RECORD_LEN,
    MAX_LINK_URI_LEN, PaneRect, ScrollEntry, ScrollRecord, ShiftEntry, ShiftRecord,
    TypedRecord,
};

const RECORD_HEADER_LEN: usize = 8;
const GEOMETRY_HEADER_LEN: usize = 8;
const GEOMETRY_ENTRY_LEN: usize = 16;
const LINKS_HEADER_LEN: usize = 8;
const LINK_ENTRY_HEADER_LEN: usize = 4;
const SCROLL_HEADER_LEN: usize = 8;
const SCROLL_ENTRY_LEN: usize = 4;
const CLUSTERS_HEADER_LEN: usize = 8;
const CLUSTER_ENTRY_HEADER_LEN: usize = 6;
const SHIFT_HEADER_LEN: usize = 8;
const SHIFT_ENTRY_LEN: usize = 10;

/// Decode all 4-byte-padded typed records from a `RenderFrame` `graphics` section.
///
/// Validates wire-version gating (`ScrollRecord` requires `version >= 3`, `ClusterRecord`
/// requires `version >= 4`), all offsets, UTF-8 strings, URI/cluster length caps, unique
/// sorted cluster IDs, and `PaneRect` bounds against `(frame_cols, frame_rows)`.
pub fn decode_typed_records(
    section: &[u8],
    version: u8,
    frame_cols: u16,
    frame_rows: u16,
) -> Result<Vec<TypedRecord>, DecodeError> {
    let mut records = Vec::new();
    let mut at = 0usize;

    while at < section.len() {
        let hdr_end = at
            .checked_add(RECORD_HEADER_LEN)
            .ok_or(DecodeError::ArithmeticOverflow)?;
        let hdr = section.get(at..hdr_end).ok_or(DecodeError::InvalidRecord {
            kind: 0xff,
            detail: "truncated typed record header",
        })?;
        let kind = *hdr.first().ok_or(DecodeError::TooShort)?;
        let medium = *hdr.get(1).ok_or(DecodeError::TooShort)?;
        let payload_len = take_u32(hdr, 4).ok_or(DecodeError::TooShort)? as usize;

        let payload_end = hdr_end
            .checked_add(payload_len)
            .ok_or(DecodeError::ArithmeticOverflow)?;
        let payload =
            section
                .get(hdr_end..payload_end)
                .ok_or(DecodeError::InvalidRecord {
                    kind,
                    detail: "truncated typed record payload",
                })?;

        let record = match kind {
            0..=5 => {
                TypedRecord::Graphics(decode_graphics_record(kind, medium, payload)?)
            }
            6 => TypedRecord::Geometry(decode_geometry_record(
                payload, frame_cols, frame_rows,
            )?),
            7 => TypedRecord::Links(decode_link_record(payload)?),
            8 => {
                if version < 3 {
                    return Err(DecodeError::InvalidRecord {
                        kind: 8,
                        detail: "scroll record requires wire version >= 3",
                    });
                }
                TypedRecord::Scroll(decode_scroll_record(payload)?)
            }
            9 => {
                if version < 4 {
                    return Err(DecodeError::InvalidRecord {
                        kind: 9,
                        detail: "cluster record requires wire version >= 4",
                    });
                }
                TypedRecord::Clusters(decode_cluster_record(payload)?)
            }
            10 => {
                TypedRecord::Shifts(decode_shift_record(payload, frame_cols, frame_rows)?)
            }
            _ => {
                return Err(DecodeError::InvalidRecord {
                    kind,
                    detail: "unknown typed record kind",
                });
            }
        };
        records.push(record);

        let padded = (payload_len
            .checked_add(3)
            .ok_or(DecodeError::ArithmeticOverflow)?)
            & !3;
        at = hdr_end
            .checked_add(padded)
            .ok_or(DecodeError::ArithmeticOverflow)?;
        if at > section.len() {
            return Err(DecodeError::InvalidRecord {
                kind,
                detail: "typed record padding exceeds graphics section",
            });
        }
    }

    Ok(records)
}

/// Encode a single [`TypedRecord`] with its 8-byte header and 4-byte trailing padding.
pub fn encode_typed_record(record: &TypedRecord, out: &mut Vec<u8>) {
    let mut payload = Vec::new();
    let (kind, medium): (u8, u8) = match record {
        TypedRecord::Graphics(g) => match g {
            GraphicsRecord::Residency {
                id,
                width,
                height,
                format,
                medium,
                byte_len,
                data,
            } => {
                payload.extend_from_slice(&id.to_le_bytes());
                payload.extend_from_slice(&width.to_le_bytes());
                payload.extend_from_slice(&height.to_le_bytes());
                payload.extend_from_slice(&format.to_le_bytes());
                payload.extend_from_slice(&byte_len.to_le_bytes());
                payload.extend_from_slice(&(data.len() as u32).to_le_bytes());
                payload.extend_from_slice(&0u32.to_le_bytes());
                payload.extend_from_slice(data);
                (0, medium.to_wire())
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
                payload.extend_from_slice(&image_id.to_le_bytes());
                payload.extend_from_slice(&placement_id.to_le_bytes());
                for v in [
                    *cell_x, *cell_y, *offset_x, *offset_y, *source_x, *source_y,
                    *source_w, *source_h,
                ] {
                    payload.extend_from_slice(&v.to_le_bytes());
                }
                payload.extend_from_slice(&z.to_le_bytes());
                payload.extend_from_slice(&0u32.to_le_bytes());
                (1, 0)
            }
            GraphicsRecord::DeleteImage { id } => {
                payload.extend_from_slice(&id.to_le_bytes());
                (2, 0)
            }
            GraphicsRecord::DeletePlacement {
                image_id,
                placement_id,
            } => {
                payload.extend_from_slice(&image_id.to_le_bytes());
                payload.extend_from_slice(&placement_id.to_le_bytes());
                (3, 0)
            }
            GraphicsRecord::Clear => (4, 0),
            GraphicsRecord::SixelChunk {
                cell_x,
                cell_y,
                pixel_x,
                pixel_y,
                pixel_w,
                pixel_h,
                payload: raw,
            } => {
                for v in [
                    *cell_x,
                    *cell_y,
                    *pixel_x,
                    *pixel_y,
                    *pixel_w,
                    *pixel_h,
                    raw.len() as u32,
                    0u32,
                ] {
                    payload.extend_from_slice(&v.to_le_bytes());
                }
                payload.extend_from_slice(raw);
                (5, 0)
            }
        },
        TypedRecord::Geometry(geo) => {
            payload.extend_from_slice(&(geo.panes.len() as u16).to_le_bytes());
            payload.extend_from_slice(&(GEOMETRY_ENTRY_LEN as u16).to_le_bytes());
            payload.extend_from_slice(&0u32.to_le_bytes());
            for p in &geo.panes {
                payload.extend_from_slice(&p.x.to_le_bytes());
                payload.extend_from_slice(&p.y.to_le_bytes());
                payload.extend_from_slice(&p.cols.to_le_bytes());
                payload.extend_from_slice(&p.rows.to_le_bytes());
                payload.extend_from_slice(&[
                    p.top, p.bottom, p.left, p.right, p.flags, 0, 0, 0,
                ]);
            }
            (6, 0)
        }
        TypedRecord::Links(links) => {
            payload.extend_from_slice(&(links.entries.len() as u16).to_le_bytes());
            payload.extend_from_slice(&(LINK_ENTRY_HEADER_LEN as u16).to_le_bytes());
            payload.extend_from_slice(&0u32.to_le_bytes());
            for e in &links.entries {
                payload.push(e.id);
                payload.push(0);
                payload.extend_from_slice(&(e.uri.len() as u16).to_le_bytes());
                payload.extend_from_slice(e.uri.as_bytes());
            }
            (7, 0)
        }
        TypedRecord::Scroll(scroll) => {
            payload.extend_from_slice(&(scroll.entries.len() as u16).to_le_bytes());
            payload.extend_from_slice(&(SCROLL_ENTRY_LEN as u16).to_le_bytes());
            payload.extend_from_slice(&0u32.to_le_bytes());
            for e in &scroll.entries {
                payload.extend_from_slice(&e.pane.to_le_bytes());
                payload.extend_from_slice(&e.lines.to_le_bytes());
            }
            (8, 0)
        }
        TypedRecord::Clusters(clusters) => {
            payload.extend_from_slice(&(clusters.entries.len() as u16).to_le_bytes());
            payload.extend_from_slice(&(CLUSTER_ENTRY_HEADER_LEN as u16).to_le_bytes());
            payload.extend_from_slice(&0u32.to_le_bytes());
            for e in &clusters.entries {
                payload.extend_from_slice(&e.id.to_le_bytes());
                payload.extend_from_slice(&0u16.to_le_bytes());
                payload.extend_from_slice(&(e.text.len() as u16).to_le_bytes());
                payload.extend_from_slice(e.text.as_bytes());
            }
            (9, 0)
        }
        TypedRecord::Shifts(shifts) => {
            payload.extend_from_slice(&(shifts.entries.len() as u16).to_le_bytes());
            payload.extend_from_slice(&(SHIFT_ENTRY_LEN as u16).to_le_bytes());
            payload.extend_from_slice(&0u32.to_le_bytes());
            for e in &shifts.entries {
                payload.extend_from_slice(&e.x.to_le_bytes());
                payload.extend_from_slice(&e.y.to_le_bytes());
                payload.extend_from_slice(&e.cols.to_le_bytes());
                payload.extend_from_slice(&e.rows.to_le_bytes());
                payload.extend_from_slice(&e.lines.to_le_bytes());
            }
            (10, 0)
        }
    };

    out.push(kind);
    out.push(medium);
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(&payload);
    let pad = (4 - (payload.len() % 4)) % 4;
    for _ in 0..pad {
        out.push(0);
    }
}

fn decode_graphics_record(
    kind: u8,
    medium: u8,
    payload: &[u8],
) -> Result<GraphicsRecord, DecodeError> {
    let invalid = |detail: &'static str| DecodeError::InvalidRecord { kind, detail };
    match kind {
        0 => {
            let data_len = take_u32(payload, 24)
                .ok_or_else(|| invalid("truncated residency"))?
                as usize;
            let data_end = 32usize
                .checked_add(data_len)
                .ok_or(DecodeError::ArithmeticOverflow)?;
            let data = payload
                .get(32..data_end)
                .ok_or_else(|| invalid("residency data out of bounds"))?
                .to_vec();
            let med = GraphicsMedium::from_wire(medium)
                .ok_or_else(|| invalid("invalid medium"))?;
            Ok(GraphicsRecord::Residency {
                id: take_u64(payload, 0).ok_or_else(|| invalid("truncated residency"))?,
                width: take_u32(payload, 8)
                    .ok_or_else(|| invalid("truncated residency"))?,
                height: take_u32(payload, 12)
                    .ok_or_else(|| invalid("truncated residency"))?,
                format: take_u32(payload, 16)
                    .ok_or_else(|| invalid("truncated residency"))?,
                medium: med,
                byte_len: take_u32(payload, 20)
                    .ok_or_else(|| invalid("truncated residency"))?,
                data,
            })
        }
        1 => {
            if payload.len() < 56 {
                return Err(invalid("truncated placement"));
            }
            Ok(GraphicsRecord::Placement {
                image_id: take_u64(payload, 0)
                    .ok_or_else(|| invalid("truncated placement"))?,
                placement_id: take_u64(payload, 8)
                    .ok_or_else(|| invalid("truncated placement"))?,
                cell_x: take_u32(payload, 16)
                    .ok_or_else(|| invalid("truncated placement"))?,
                cell_y: take_u32(payload, 20)
                    .ok_or_else(|| invalid("truncated placement"))?,
                offset_x: take_u32(payload, 24)
                    .ok_or_else(|| invalid("truncated placement"))?,
                offset_y: take_u32(payload, 28)
                    .ok_or_else(|| invalid("truncated placement"))?,
                source_x: take_u32(payload, 32)
                    .ok_or_else(|| invalid("truncated placement"))?,
                source_y: take_u32(payload, 36)
                    .ok_or_else(|| invalid("truncated placement"))?,
                source_w: take_u32(payload, 40)
                    .ok_or_else(|| invalid("truncated placement"))?,
                source_h: take_u32(payload, 44)
                    .ok_or_else(|| invalid("truncated placement"))?,
                z: take_i32(payload, 48).ok_or_else(|| invalid("truncated placement"))?,
            })
        }
        2 => Ok(GraphicsRecord::DeleteImage {
            id: take_u64(payload, 0).ok_or_else(|| invalid("truncated delete image"))?,
        }),
        3 => Ok(GraphicsRecord::DeletePlacement {
            image_id: take_u64(payload, 0)
                .ok_or_else(|| invalid("truncated delete placement"))?,
            placement_id: take_u64(payload, 8)
                .ok_or_else(|| invalid("truncated delete placement"))?,
        }),
        4 => Ok(GraphicsRecord::Clear),
        5 => {
            let raw_len = take_u32(payload, 24)
                .ok_or_else(|| invalid("truncated sixel chunk"))?
                as usize;
            let raw_end = 32usize
                .checked_add(raw_len)
                .ok_or(DecodeError::ArithmeticOverflow)?;
            let raw = payload
                .get(32..raw_end)
                .ok_or_else(|| invalid("sixel payload out of bounds"))?
                .to_vec();
            Ok(GraphicsRecord::SixelChunk {
                cell_x: take_u32(payload, 0)
                    .ok_or_else(|| invalid("truncated sixel chunk"))?,
                cell_y: take_u32(payload, 4)
                    .ok_or_else(|| invalid("truncated sixel chunk"))?,
                pixel_x: take_u32(payload, 8)
                    .ok_or_else(|| invalid("truncated sixel chunk"))?,
                pixel_y: take_u32(payload, 12)
                    .ok_or_else(|| invalid("truncated sixel chunk"))?,
                pixel_w: take_u32(payload, 16)
                    .ok_or_else(|| invalid("truncated sixel chunk"))?,
                pixel_h: take_u32(payload, 20)
                    .ok_or_else(|| invalid("truncated sixel chunk"))?,
                payload: raw,
            })
        }
        _ => Err(invalid("unknown graphics kind")),
    }
}

fn decode_geometry_record(
    payload: &[u8],
    frame_cols: u16,
    frame_rows: u16,
) -> Result<GeometryRecord, DecodeError> {
    let invalid = |detail: &'static str| DecodeError::InvalidRecord { kind: 6, detail };
    let header = payload
        .get(..GEOMETRY_HEADER_LEN)
        .ok_or_else(|| invalid("truncated geometry header"))?;
    let count =
        take_u16(header, 0).ok_or_else(|| invalid("truncated geometry header"))? as usize;
    let entry_len =
        take_u16(header, 2).ok_or_else(|| invalid("truncated geometry header"))? as usize;
    if entry_len < GEOMETRY_ENTRY_LEN {
        return Err(invalid("geometry entry_len < 16"));
    }
    let entries = payload
        .get(GEOMETRY_HEADER_LEN..)
        .ok_or_else(|| invalid("truncated geometry entries"))?;
    let mut panes = Vec::with_capacity(count.min(256));
    for idx in 0..count {
        let start = idx
            .checked_mul(entry_len)
            .ok_or(DecodeError::ArithmeticOverflow)?;
        let end = start
            .checked_add(entry_len)
            .ok_or(DecodeError::ArithmeticOverflow)?;
        let raw = entries
            .get(start..end)
            .ok_or_else(|| invalid("geometry entry out of bounds"))?;
        let rect = PaneRect {
            x: take_u16(raw, 0).ok_or_else(|| invalid("truncated pane rect"))?,
            y: take_u16(raw, 2).ok_or_else(|| invalid("truncated pane rect"))?,
            cols: take_u16(raw, 4).ok_or_else(|| invalid("truncated pane rect"))?,
            rows: take_u16(raw, 6).ok_or_else(|| invalid("truncated pane rect"))?,
            top: *raw.get(8).ok_or_else(|| invalid("truncated pane rect"))?,
            bottom: *raw.get(9).ok_or_else(|| invalid("truncated pane rect"))?,
            left: *raw.get(10).ok_or_else(|| invalid("truncated pane rect"))?,
            right: *raw.get(11).ok_or_else(|| invalid("truncated pane rect"))?,
            flags: *raw.get(12).ok_or_else(|| invalid("truncated pane rect"))?,
        };
        if !rect.fits_in(frame_cols, frame_rows) {
            return Err(invalid("pane rect exceeds frame bounds"));
        }
        panes.push(rect);
    }
    Ok(GeometryRecord { panes })
}

fn decode_link_record(payload: &[u8]) -> Result<LinkRecord, DecodeError> {
    let invalid = |detail: &'static str| DecodeError::InvalidRecord { kind: 7, detail };
    let header = payload
        .get(..LINKS_HEADER_LEN)
        .ok_or_else(|| invalid("truncated link header"))?;
    let count =
        take_u16(header, 0).ok_or_else(|| invalid("truncated link header"))? as usize;
    let entry_hdr_len =
        take_u16(header, 2).ok_or_else(|| invalid("truncated link header"))? as usize;
    if entry_hdr_len < LINK_ENTRY_HEADER_LEN {
        return Err(invalid("link entry_hdr_len < 4"));
    }
    let mut at = LINKS_HEADER_LEN;
    let mut entries = Vec::with_capacity(count.min(256));
    for _ in 0..count {
        let hdr_end = at
            .checked_add(entry_hdr_len)
            .ok_or(DecodeError::ArithmeticOverflow)?;
        let eh = payload
            .get(at..hdr_end)
            .ok_or_else(|| invalid("truncated link entry header"))?;
        let id = *eh.first().ok_or_else(|| invalid("truncated link entry"))?;
        if id == LINK_NONE {
            return Err(invalid("link id cannot be LINK_NONE (0)"));
        }
        let uri_len =
            take_u16(eh, 2).ok_or_else(|| invalid("truncated link entry"))? as usize;
        if uri_len > MAX_LINK_URI_LEN {
            return Err(invalid("link URI exceeds MAX_LINK_URI_LEN"));
        }
        at = hdr_end;
        let uri_end = at
            .checked_add(uri_len)
            .ok_or(DecodeError::ArithmeticOverflow)?;
        let uri_bytes = payload
            .get(at..uri_end)
            .ok_or_else(|| invalid("link URI out of bounds"))?;
        let uri = std::str::from_utf8(uri_bytes)
            .map(str::to_owned)
            .map_err(|_| invalid("link URI is not valid UTF-8"))?;
        at = uri_end;
        entries.push(LinkEntry { id, uri });
    }
    Ok(LinkRecord { entries })
}

fn decode_scroll_record(payload: &[u8]) -> Result<ScrollRecord, DecodeError> {
    let invalid = |detail: &'static str| DecodeError::InvalidRecord { kind: 8, detail };
    let header = payload
        .get(..SCROLL_HEADER_LEN)
        .ok_or_else(|| invalid("truncated scroll header"))?;
    let count =
        take_u16(header, 0).ok_or_else(|| invalid("truncated scroll header"))? as usize;
    let entry_len =
        take_u16(header, 2).ok_or_else(|| invalid("truncated scroll header"))? as usize;
    if entry_len < SCROLL_ENTRY_LEN {
        return Err(invalid("scroll entry_len < 4"));
    }
    let entries_buf = payload
        .get(SCROLL_HEADER_LEN..)
        .ok_or_else(|| invalid("truncated scroll entries"))?;
    let mut entries = Vec::with_capacity(count.min(256));
    for idx in 0..count {
        let start = idx
            .checked_mul(entry_len)
            .ok_or(DecodeError::ArithmeticOverflow)?;
        let end = start
            .checked_add(entry_len)
            .ok_or(DecodeError::ArithmeticOverflow)?;
        let raw = entries_buf
            .get(start..end)
            .ok_or_else(|| invalid("scroll entry out of bounds"))?;
        entries.push(ScrollEntry {
            pane: take_u16(raw, 0).ok_or_else(|| invalid("truncated scroll entry"))?,
            lines: take_i16(raw, 2).ok_or_else(|| invalid("truncated scroll entry"))?,
        });
    }
    Ok(ScrollRecord { entries })
}

fn decode_cluster_record(payload: &[u8]) -> Result<ClusterRecord, DecodeError> {
    let invalid = |detail: &'static str| DecodeError::InvalidRecord { kind: 9, detail };
    if payload.len() > MAX_CLUSTER_RECORD_LEN {
        return Err(invalid("cluster record exceeds MAX_CLUSTER_RECORD_LEN"));
    }
    let header = payload
        .get(..CLUSTERS_HEADER_LEN)
        .ok_or_else(|| invalid("truncated cluster header"))?;
    let count =
        take_u16(header, 0).ok_or_else(|| invalid("truncated cluster header"))? as usize;
    let entry_hdr_len =
        take_u16(header, 2).ok_or_else(|| invalid("truncated cluster header"))? as usize;
    if entry_hdr_len < CLUSTER_ENTRY_HEADER_LEN {
        return Err(invalid("cluster entry_hdr_len < 6"));
    }
    let mut at = CLUSTERS_HEADER_LEN;
    let mut entries = Vec::with_capacity(count.min(4096));
    for _ in 0..count {
        let hdr_end = at
            .checked_add(entry_hdr_len)
            .ok_or(DecodeError::ArithmeticOverflow)?;
        let eh = payload
            .get(at..hdr_end)
            .ok_or_else(|| invalid("truncated cluster entry header"))?;
        let id = take_u16(eh, 0).ok_or_else(|| invalid("truncated cluster entry"))?;
        let text_len =
            take_u16(eh, 4).ok_or_else(|| invalid("truncated cluster entry"))? as usize;
        if text_len == 0 || text_len > MAX_CLUSTER_ENTRY_LEN {
            return Err(invalid("cluster entry length out of bounds"));
        }
        at = hdr_end;
        let text_end = at
            .checked_add(text_len)
            .ok_or(DecodeError::ArithmeticOverflow)?;
        let text_bytes = payload
            .get(at..text_end)
            .ok_or_else(|| invalid("cluster entry text out of bounds"))?;
        let text = std::str::from_utf8(text_bytes)
            .map(str::to_owned)
            .map_err(|_| invalid("cluster text is not valid UTF-8"))?;
        at = text_end;
        entries.push(ClusterEntry { id, text });
    }
    entries.sort_unstable_by_key(|entry| entry.id);
    let mut prev_id: Option<u16> = None;
    for entry in &entries {
        if prev_id == Some(entry.id) {
            return Err(invalid("duplicate cluster id"));
        }
        prev_id = Some(entry.id);
    }
    Ok(ClusterRecord { entries })
}

fn decode_shift_record(
    payload: &[u8],
    frame_cols: u16,
    frame_rows: u16,
) -> Result<ShiftRecord, DecodeError> {
    let invalid = |detail: &'static str| DecodeError::InvalidRecord { kind: 10, detail };
    let header = payload
        .get(..SHIFT_HEADER_LEN)
        .ok_or_else(|| invalid("truncated shift header"))?;
    let count =
        take_u16(header, 0).ok_or_else(|| invalid("truncated shift header"))? as usize;
    let entry_len =
        take_u16(header, 2).ok_or_else(|| invalid("truncated shift header"))? as usize;
    if entry_len < SHIFT_ENTRY_LEN {
        return Err(invalid("shift entry_len < 10"));
    }
    let entries_buf = payload
        .get(SHIFT_HEADER_LEN..)
        .ok_or_else(|| invalid("truncated shift entries"))?;
    let mut entries = Vec::with_capacity(count.min(256));
    for idx in 0..count {
        let start = idx
            .checked_mul(entry_len)
            .ok_or(DecodeError::ArithmeticOverflow)?;
        let end = start
            .checked_add(entry_len)
            .ok_or(DecodeError::ArithmeticOverflow)?;
        let raw = entries_buf
            .get(start..end)
            .ok_or_else(|| invalid("shift entry out of bounds"))?;
        let entry = ShiftEntry {
            x: take_u16(raw, 0).ok_or_else(|| invalid("truncated shift entry"))?,
            y: take_u16(raw, 2).ok_or_else(|| invalid("truncated shift entry"))?,
            cols: take_u16(raw, 4).ok_or_else(|| invalid("truncated shift entry"))?,
            rows: take_u16(raw, 6).ok_or_else(|| invalid("truncated shift entry"))?,
            lines: take_u16(raw, 8).ok_or_else(|| invalid("truncated shift entry"))?,
        };
        if !entry.fits(usize::from(frame_cols), usize::from(frame_rows)) {
            return Err(invalid("shift entry exceeds frame bounds"));
        }
        entries.push(entry);
    }
    Ok(ShiftRecord { entries })
}

pub(crate) fn take_u16(buf: &[u8], offset: usize) -> Option<u16> {
    let end = offset.checked_add(2)?;
    let slice = buf.get(offset..end)?;
    let arr: [u8; 2] = slice.try_into().ok()?;
    Some(u16::from_le_bytes(arr))
}

fn take_i16(buf: &[u8], offset: usize) -> Option<i16> {
    let end = offset.checked_add(2)?;
    let slice = buf.get(offset..end)?;
    let arr: [u8; 2] = slice.try_into().ok()?;
    Some(i16::from_le_bytes(arr))
}

pub(crate) fn take_u32(buf: &[u8], offset: usize) -> Option<u32> {
    let end = offset.checked_add(4)?;
    let slice = buf.get(offset..end)?;
    let arr: [u8; 4] = slice.try_into().ok()?;
    Some(u32::from_le_bytes(arr))
}

fn take_i32(buf: &[u8], offset: usize) -> Option<i32> {
    let end = offset.checked_add(4)?;
    let slice = buf.get(offset..end)?;
    let arr: [u8; 4] = slice.try_into().ok()?;
    Some(i32::from_le_bytes(arr))
}

pub(crate) fn take_u64(buf: &[u8], offset: usize) -> Option<u64> {
    let end = offset.checked_add(8)?;
    let slice = buf.get(offset..end)?;
    let arr: [u8; 8] = slice.try_into().ok()?;
    Some(u64::from_le_bytes(arr))
}
