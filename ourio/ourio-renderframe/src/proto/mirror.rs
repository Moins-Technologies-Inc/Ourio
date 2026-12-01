//! Protobuf3 encoders and decoders for `PaneMirrorViewerMessage` and `PaneMirrorSourceMessage`.

use crate::error::ProtoError;

use super::{
    MirrorAttach, MirrorCloseReason, MirrorInput, PaneId, PaneMirrorSourceMessage,
    PaneMirrorViewerMessage, Size, WIRE_LEN, WIRE_VARINT, WireReader, decode_size,
    encode_bool_field, encode_bytes_field, encode_key, encode_message_field, encode_size,
    encode_u32_field, encode_u64_field, encode_varint, expect_wire,
};

fn encode_pane_id(pane_id: PaneId, out: &mut Vec<u8>) {
    match pane_id {
        PaneId::Terminal(id) => {
            encode_key(1, WIRE_VARINT, out);
            encode_varint(u64::from(id), out);
        }
        PaneId::Plugin(id) => {
            encode_key(2, WIRE_VARINT, out);
            encode_varint(u64::from(id), out);
        }
    }
}

fn decode_pane_id(mut reader: WireReader<'_>) -> Result<PaneId, ProtoError> {
    let mut result = None;
    while !reader.is_eof() {
        let (tag, wire) = reader.read_key()?;
        match tag {
            1 => {
                expect_wire(wire, WIRE_VARINT)?;
                result = Some(PaneId::Terminal(reader.read_varint()? as u32));
            }
            2 => {
                expect_wire(wire, WIRE_VARINT)?;
                result = Some(PaneId::Plugin(reader.read_varint()? as u32));
            }
            _ => reader.skip_field(wire)?,
        }
    }
    result.ok_or(ProtoError::MissingField("pane_id"))
}

/// Encode a [`PaneMirrorViewerMessage`] into protobuf3 wire bytes (appended to `out`).
///
/// # Example
///
/// ```
/// use ourio_renderframe::proto::{PaneMirrorViewerMessage, encode_pane_mirror_viewer};
///
/// let mut out = Vec::new();
/// encode_pane_mirror_viewer(&PaneMirrorViewerMessage::FrameAck { seq: 1 }, &mut out);
/// assert!(!out.is_empty());
/// ```
pub fn encode_pane_mirror_viewer(msg: &PaneMirrorViewerMessage, out: &mut Vec<u8>) {
    let mut inner = Vec::new();
    match msg {
        PaneMirrorViewerMessage::Attach(attach) => {
            encode_u32_field(1, attach.version, &mut inner);
            for cap in &attach.capabilities {
                encode_key(2, WIRE_LEN, &mut inner);
                encode_varint(cap.len() as u64, &mut inner);
                inner.extend_from_slice(cap.as_bytes());
            }
            let mut pane_buf = Vec::new();
            encode_pane_id(attach.target_pane_id, &mut pane_buf);
            encode_message_field(3, &pane_buf, &mut inner);
            let mut size_buf = Vec::new();
            encode_size(attach.viewer_size, &mut size_buf);
            encode_message_field(4, &size_buf, &mut inner);
            encode_bool_field(5, attach.focused, &mut inner);
            encode_bool_field(6, attach.resize_allowed, &mut inner);
            encode_bool_field(7, attach.view_only, &mut inner);
            for sess in &attach.viewer_sessions {
                encode_key(8, WIRE_LEN, &mut inner);
                encode_varint(sess.len() as u64, &mut inner);
                inner.extend_from_slice(sess.as_bytes());
            }
            encode_message_field(1, &inner, out);
        }
        PaneMirrorViewerMessage::Input(input) => {
            match input {
                MirrorInput::RawKey(raw) => encode_message_field(1, raw, &mut inner),
                MirrorInput::Bytes(b) => encode_message_field(2, b, &mut inner),
                MirrorInput::Paste(p) => encode_message_field(3, p, &mut inner),
                MirrorInput::RawMouse(m) => encode_message_field(4, m, &mut inner),
            }
            encode_message_field(2, &inner, out);
        }
        PaneMirrorViewerMessage::Resize {
            size,
            focused,
            resize_allowed,
        } => {
            let mut size_buf = Vec::new();
            encode_size(*size, &mut size_buf);
            encode_message_field(1, &size_buf, &mut inner);
            encode_bool_field(2, *focused, &mut inner);
            encode_bool_field(3, *resize_allowed, &mut inner);
            encode_message_field(3, &inner, out);
        }
        PaneMirrorViewerMessage::FrameAck { seq } => {
            encode_u64_field(1, *seq, &mut inner);
            encode_message_field(4, &inner, out);
        }
        PaneMirrorViewerMessage::Detach => {
            encode_message_field(5, &inner, out);
        }
        PaneMirrorViewerMessage::Park => {
            encode_message_field(6, &inner, out);
        }
        PaneMirrorViewerMessage::Unpark { resize_allowed } => {
            encode_bool_field(1, *resize_allowed, &mut inner);
            encode_message_field(7, &inner, out);
        }
    }
}

/// Decode a protobuf3-encoded [`PaneMirrorViewerMessage`].
///
/// # Example
///
/// ```
/// use ourio_renderframe::proto::{
///     PaneMirrorViewerMessage, decode_pane_mirror_viewer, encode_pane_mirror_viewer,
/// };
///
/// let msg = PaneMirrorViewerMessage::Park;
/// let mut buf = Vec::new();
/// encode_pane_mirror_viewer(&msg, &mut buf);
/// assert_eq!(decode_pane_mirror_viewer(&buf).unwrap(), msg);
/// ```
pub fn decode_pane_mirror_viewer(
    bytes: &[u8],
) -> Result<PaneMirrorViewerMessage, ProtoError> {
    let mut reader = WireReader::new(bytes, 0)?;
    let mut result = None;
    while !reader.is_eof() {
        let (tag, wire) = reader.read_key()?;
        match tag {
            1 => {
                expect_wire(wire, WIRE_LEN)?;
                let sub_bytes = reader.read_bytes()?;
                let mut sub = reader.child(sub_bytes)?;
                let mut version = 0u32;
                let mut capabilities = Vec::new();
                let mut target_pane_id = None;
                let mut viewer_size = Size::default();
                let mut focused = false;
                let mut resize_allowed = false;
                let mut view_only = false;
                let mut viewer_sessions = Vec::new();
                while !sub.is_eof() {
                    let (t, w) = sub.read_key()?;
                    match t {
                        1 => {
                            expect_wire(w, WIRE_VARINT)?;
                            version = sub.read_varint()? as u32;
                        }
                        2 => {
                            expect_wire(w, WIRE_LEN)?;
                            capabilities.push(sub.read_string()?);
                        }
                        3 => {
                            expect_wire(w, WIRE_LEN)?;
                            let p = sub.read_bytes()?;
                            target_pane_id = Some(decode_pane_id(sub.child(p)?)?);
                        }
                        4 => {
                            expect_wire(w, WIRE_LEN)?;
                            let s = sub.read_bytes()?;
                            viewer_size = decode_size(sub.child(s)?)?;
                        }
                        5 => {
                            expect_wire(w, WIRE_VARINT)?;
                            focused = sub.read_varint()? != 0;
                        }
                        6 => {
                            expect_wire(w, WIRE_VARINT)?;
                            resize_allowed = sub.read_varint()? != 0;
                        }
                        7 => {
                            expect_wire(w, WIRE_VARINT)?;
                            view_only = sub.read_varint()? != 0;
                        }
                        8 => {
                            expect_wire(w, WIRE_LEN)?;
                            viewer_sessions.push(sub.read_string()?);
                        }
                        _ => sub.skip_field(w)?,
                    }
                }
                result = Some(PaneMirrorViewerMessage::Attach(MirrorAttach {
                    version,
                    capabilities,
                    target_pane_id: target_pane_id
                        .ok_or(ProtoError::MissingField("target_pane_id"))?,
                    viewer_size,
                    focused,
                    resize_allowed,
                    view_only,
                    viewer_sessions,
                }));
            }
            2 => {
                expect_wire(wire, WIRE_LEN)?;
                let sub_bytes = reader.read_bytes()?;
                let mut sub = reader.child(sub_bytes)?;
                let mut input = None;
                while !sub.is_eof() {
                    let (t, w) = sub.read_key()?;
                    match t {
                        1 => {
                            expect_wire(w, WIRE_LEN)?;
                            input = Some(MirrorInput::RawKey(sub.read_bytes()?.to_vec()));
                        }
                        2 => {
                            expect_wire(w, WIRE_LEN)?;
                            input = Some(MirrorInput::Bytes(sub.read_bytes()?.to_vec()));
                        }
                        3 => {
                            expect_wire(w, WIRE_LEN)?;
                            input = Some(MirrorInput::Paste(sub.read_bytes()?.to_vec()));
                        }
                        4 => {
                            expect_wire(w, WIRE_LEN)?;
                            input =
                                Some(MirrorInput::RawMouse(sub.read_bytes()?.to_vec()));
                        }
                        _ => sub.skip_field(w)?,
                    }
                }
                result = Some(PaneMirrorViewerMessage::Input(
                    input.ok_or(ProtoError::MissingField("input"))?,
                ));
            }
            3 => {
                expect_wire(wire, WIRE_LEN)?;
                let sub_bytes = reader.read_bytes()?;
                let mut sub = reader.child(sub_bytes)?;
                let mut size = Size::default();
                let mut focused = false;
                let mut resize_allowed = false;
                while !sub.is_eof() {
                    let (t, w) = sub.read_key()?;
                    match t {
                        1 => {
                            expect_wire(w, WIRE_LEN)?;
                            let s = sub.read_bytes()?;
                            size = decode_size(sub.child(s)?)?;
                        }
                        2 => {
                            expect_wire(w, WIRE_VARINT)?;
                            focused = sub.read_varint()? != 0;
                        }
                        3 => {
                            expect_wire(w, WIRE_VARINT)?;
                            resize_allowed = sub.read_varint()? != 0;
                        }
                        _ => sub.skip_field(w)?,
                    }
                }
                result = Some(PaneMirrorViewerMessage::Resize {
                    size,
                    focused,
                    resize_allowed,
                });
            }
            4 => {
                expect_wire(wire, WIRE_LEN)?;
                let sub_bytes = reader.read_bytes()?;
                let mut sub = reader.child(sub_bytes)?;
                let mut seq = 0u64;
                while !sub.is_eof() {
                    let (t, w) = sub.read_key()?;
                    if t == 1 {
                        expect_wire(w, WIRE_VARINT)?;
                        seq = sub.read_varint()?;
                    } else {
                        sub.skip_field(w)?;
                    }
                }
                result = Some(PaneMirrorViewerMessage::FrameAck { seq });
            }
            5 => {
                expect_wire(wire, WIRE_LEN)?;
                let _ = reader.read_bytes()?;
                result = Some(PaneMirrorViewerMessage::Detach);
            }
            6 => {
                expect_wire(wire, WIRE_LEN)?;
                let _ = reader.read_bytes()?;
                result = Some(PaneMirrorViewerMessage::Park);
            }
            7 => {
                expect_wire(wire, WIRE_LEN)?;
                let sub_bytes = reader.read_bytes()?;
                let mut sub = reader.child(sub_bytes)?;
                let mut resize_allowed = false;
                while !sub.is_eof() {
                    let (t, w) = sub.read_key()?;
                    if t == 1 {
                        expect_wire(w, WIRE_VARINT)?;
                        resize_allowed = sub.read_varint()? != 0;
                    } else {
                        sub.skip_field(w)?;
                    }
                }
                result = Some(PaneMirrorViewerMessage::Unpark { resize_allowed });
            }
            _ => reader.skip_field(wire)?,
        }
    }
    result.ok_or(ProtoError::MissingField("pane_mirror_viewer_message"))
}

/// Encode a [`PaneMirrorSourceMessage`] into protobuf3 wire bytes (appended to `out`).
///
/// # Example
///
/// ```
/// use ourio_renderframe::proto::{PaneMirrorSourceMessage, Size, encode_pane_mirror_source};
///
/// let msg = PaneMirrorSourceMessage::PinState {
///     pinned: true,
///     pane_size: Size { cols: 80, rows: 24 },
/// };
/// let mut out = Vec::new();
/// encode_pane_mirror_source(&msg, &mut out);
/// assert!(!out.is_empty());
/// ```
pub fn encode_pane_mirror_source(msg: &PaneMirrorSourceMessage, out: &mut Vec<u8>) {
    let mut inner = Vec::new();
    match msg {
        PaneMirrorSourceMessage::Attached {
            version,
            capabilities,
            pane_size,
        } => {
            encode_u32_field(1, *version, &mut inner);
            for cap in capabilities {
                encode_key(2, WIRE_LEN, &mut inner);
                encode_varint(cap.len() as u64, &mut inner);
                inner.extend_from_slice(cap.as_bytes());
            }
            let mut size_buf = Vec::new();
            encode_size(*pane_size, &mut size_buf);
            encode_message_field(3, &size_buf, &mut inner);
            encode_message_field(1, &inner, out);
        }
        PaneMirrorSourceMessage::Frame {
            frame,
            alternate_screen,
        } => {
            encode_bytes_field(1, frame, &mut inner);
            encode_bool_field(2, *alternate_screen, &mut inner);
            encode_message_field(2, &inner, out);
        }
        PaneMirrorSourceMessage::Closed { reason, detail } => {
            let reason_val = *reason as i32;
            if reason_val != 0 {
                encode_key(1, WIRE_VARINT, &mut inner);
                encode_varint(reason_val as u64, &mut inner);
            }
            encode_bytes_field(2, detail.as_bytes(), &mut inner);
            encode_message_field(3, &inner, out);
        }
        PaneMirrorSourceMessage::PinState { pinned, pane_size } => {
            encode_bool_field(1, *pinned, &mut inner);
            let mut size_buf = Vec::new();
            encode_size(*pane_size, &mut size_buf);
            encode_message_field(2, &size_buf, &mut inner);
            encode_message_field(4, &inner, out);
        }
        PaneMirrorSourceMessage::Unknown { tag } => {
            encode_message_field(*tag, &inner, out);
        }
    }
}

/// Decode a protobuf3-encoded [`PaneMirrorSourceMessage`].
///
/// # Example
///
/// ```
/// use ourio_renderframe::proto::{
///     PaneMirrorSourceMessage, Size, decode_pane_mirror_source, encode_pane_mirror_source,
/// };
///
/// let msg = PaneMirrorSourceMessage::PinState {
///     pinned: false,
///     pane_size: Size { cols: 80, rows: 24 },
/// };
/// let mut buf = Vec::new();
/// encode_pane_mirror_source(&msg, &mut buf);
/// assert_eq!(decode_pane_mirror_source(&buf).unwrap(), msg);
/// ```
pub fn decode_pane_mirror_source(
    bytes: &[u8],
) -> Result<PaneMirrorSourceMessage, ProtoError> {
    let mut reader = WireReader::new(bytes, 0)?;
    let mut result = None;
    while !reader.is_eof() {
        let (tag, wire) = reader.read_key()?;
        match tag {
            1 => {
                expect_wire(wire, WIRE_LEN)?;
                let sub_bytes = reader.read_bytes()?;
                let mut sub = reader.child(sub_bytes)?;
                let mut version = 0u32;
                let mut capabilities = Vec::new();
                let mut pane_size = Size::default();
                while !sub.is_eof() {
                    let (t, w) = sub.read_key()?;
                    match t {
                        1 => {
                            expect_wire(w, WIRE_VARINT)?;
                            version = sub.read_varint()? as u32;
                        }
                        2 => {
                            expect_wire(w, WIRE_LEN)?;
                            capabilities.push(sub.read_string()?);
                        }
                        3 => {
                            expect_wire(w, WIRE_LEN)?;
                            let s = sub.read_bytes()?;
                            pane_size = decode_size(sub.child(s)?)?;
                        }
                        _ => sub.skip_field(w)?,
                    }
                }
                result = Some(PaneMirrorSourceMessage::Attached {
                    version,
                    capabilities,
                    pane_size,
                });
            }
            2 => {
                expect_wire(wire, WIRE_LEN)?;
                let sub_bytes = reader.read_bytes()?;
                let mut sub = reader.child(sub_bytes)?;
                let mut frame = Vec::new();
                let mut alternate_screen = false;
                while !sub.is_eof() {
                    let (t, w) = sub.read_key()?;
                    match t {
                        1 => {
                            expect_wire(w, WIRE_LEN)?;
                            frame = sub.read_bytes()?.to_vec();
                        }
                        2 => {
                            expect_wire(w, WIRE_VARINT)?;
                            alternate_screen = sub.read_varint()? != 0;
                        }
                        _ => sub.skip_field(w)?,
                    }
                }
                result = Some(PaneMirrorSourceMessage::Frame {
                    frame,
                    alternate_screen,
                });
            }
            3 => {
                expect_wire(wire, WIRE_LEN)?;
                let sub_bytes = reader.read_bytes()?;
                let mut sub = reader.child(sub_bytes)?;
                let mut reason = MirrorCloseReason::Unspecified;
                let mut detail = String::new();
                while !sub.is_eof() {
                    let (t, w) = sub.read_key()?;
                    match t {
                        1 => {
                            expect_wire(w, WIRE_VARINT)?;
                            reason =
                                MirrorCloseReason::from_i32(sub.read_varint()? as i32);
                        }
                        2 => {
                            expect_wire(w, WIRE_LEN)?;
                            detail = sub.read_string()?;
                        }
                        _ => sub.skip_field(w)?,
                    }
                }
                result = Some(PaneMirrorSourceMessage::Closed { reason, detail });
            }
            4 => {
                expect_wire(wire, WIRE_LEN)?;
                let sub_bytes = reader.read_bytes()?;
                let mut sub = reader.child(sub_bytes)?;
                let mut pinned = false;
                let mut pane_size = Size::default();
                while !sub.is_eof() {
                    let (t, w) = sub.read_key()?;
                    match t {
                        1 => {
                            expect_wire(w, WIRE_VARINT)?;
                            pinned = sub.read_varint()? != 0;
                        }
                        2 => {
                            expect_wire(w, WIRE_LEN)?;
                            let s = sub.read_bytes()?;
                            pane_size = decode_size(sub.child(s)?)?;
                        }
                        _ => sub.skip_field(w)?,
                    }
                }
                result = Some(PaneMirrorSourceMessage::PinState { pinned, pane_size });
            }
            other => {
                reader.skip_field(wire)?;
                if result.is_none() {
                    result = Some(PaneMirrorSourceMessage::Unknown { tag: other });
                }
            }
        }
    }
    result.ok_or(ProtoError::MissingField("pane_mirror_source_message"))
}
