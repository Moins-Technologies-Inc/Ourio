//! Protobuf3 encoders and decoders for `ClientToServerMsg` and `ServerToClientMsg`.

use crate::error::ProtoError;

use super::{
    CliAssets, ClientToServerMsg, ExitReason, PaneReference, ServerToClientMsg, WIRE_LEN,
    WIRE_VARINT, WireReader, decode_size, encode_bool_field, encode_bytes_field,
    encode_key, encode_message_field, encode_opt_u32_field, encode_size,
    encode_u32_field, encode_u64_field, encode_varint, expect_wire,
};

fn encode_pane_reference(pref: PaneReference, out: &mut Vec<u8>) {
    encode_u32_field(1, pref.pane_id, out);
    encode_bool_field(2, pref.is_plugin, out);
}

fn decode_pane_reference(
    mut reader: WireReader<'_>,
) -> Result<PaneReference, ProtoError> {
    let mut pref = PaneReference {
        pane_id: 0,
        is_plugin: false,
    };
    while !reader.is_eof() {
        let (tag, wire) = reader.read_key()?;
        match tag {
            1 => {
                expect_wire(wire, WIRE_VARINT)?;
                pref.pane_id = reader.read_varint()? as u32;
            }
            2 => {
                expect_wire(wire, WIRE_VARINT)?;
                pref.is_plugin = reader.read_varint()? != 0;
            }
            _ => reader.skip_field(wire)?,
        }
    }
    Ok(pref)
}

fn encode_cli_assets(assets: CliAssets, out: &mut Vec<u8>) {
    if let Some(size) = assets.terminal_window_size {
        let mut inner = Vec::new();
        encode_size(size, &mut inner);
        encode_message_field(6, &inner, out);
    }
}

fn decode_cli_assets(mut reader: WireReader<'_>) -> Result<CliAssets, ProtoError> {
    let mut assets = CliAssets::default();
    while !reader.is_eof() {
        let (tag, wire) = reader.read_key()?;
        match tag {
            6 => {
                expect_wire(wire, WIRE_LEN)?;
                let sub = reader.read_bytes()?;
                assets.terminal_window_size = Some(decode_size(reader.child(sub)?)?);
            }
            _ => reader.skip_field(wire)?,
        }
    }
    Ok(assets)
}

/// Encode a `ClientToServerMsg::PaneMirror` envelope directly from a borrowed `payload`
/// slice without cloning `payload`.
///
/// # Example
///
/// ```
/// use ourio_renderframe::proto::{
///     ClientToServerMsg, decode_client_to_server, encode_pane_mirror_envelope,
/// };
///
/// let mut out = Vec::new();
/// encode_pane_mirror_envelope(b"hi", &mut out);
/// assert_eq!(
///     decode_client_to_server(&out).unwrap(),
///     ClientToServerMsg::PaneMirror { payload: b"hi".to_vec() }
/// );
/// ```
pub fn encode_pane_mirror_envelope(payload: &[u8], out: &mut Vec<u8>) {
    let mut inner = Vec::new();
    encode_bytes_field(1, payload, &mut inner);
    encode_message_field(35, &inner, out);
}

/// Encode a [`ClientToServerMsg`] into protobuf3 wire bytes (appended to `out`).
///
/// # Example
///
/// ```
/// use ourio_renderframe::proto::{ClientToServerMsg, encode_client_to_server};
///
/// let mut out = Vec::new();
/// encode_client_to_server(&ClientToServerMsg::ClientExited, &mut out);
/// assert!(!out.is_empty());
/// ```
pub fn encode_client_to_server(msg: &ClientToServerMsg, out: &mut Vec<u8>) {
    let mut inner = Vec::new();
    match msg {
        ClientToServerMsg::TerminalResize { new_size } => {
            if let Some(size) = new_size {
                let mut size_buf = Vec::new();
                encode_size(*size, &mut size_buf);
                encode_message_field(1, &size_buf, &mut inner);
            }
            encode_message_field(6, &inner, out);
        }
        ClientToServerMsg::FirstClientConnected {
            cli_assets,
            is_web_client,
        } => {
            let mut assets_buf = Vec::new();
            encode_cli_assets(*cli_assets, &mut assets_buf);
            encode_message_field(1, &assets_buf, &mut inner);
            encode_bool_field(2, *is_web_client, &mut inner);
            encode_message_field(7, &inner, out);
        }
        ClientToServerMsg::AttachClient {
            cli_assets,
            tab_position_to_focus,
            pane_to_focus,
            is_web_client,
        } => {
            let mut assets_buf = Vec::new();
            encode_cli_assets(*cli_assets, &mut assets_buf);
            encode_message_field(1, &assets_buf, &mut inner);
            encode_opt_u32_field(2, *tab_position_to_focus, &mut inner);
            if let Some(pref) = pane_to_focus {
                let mut pref_buf = Vec::new();
                encode_pane_reference(*pref, &mut pref_buf);
                encode_message_field(3, &pref_buf, &mut inner);
            }
            encode_bool_field(4, *is_web_client, &mut inner);
            encode_message_field(8, &inner, out);
        }
        ClientToServerMsg::ClientExited => {
            encode_message_field(11, &inner, out);
        }
        ClientToServerMsg::KittyGraphicsSupport {
            supported,
            local_media,
        } => {
            encode_bool_field(1, *supported, &mut inner);
            encode_bool_field(2, *local_media, &mut inner);
            encode_message_field(23, &inner, out);
        }
        ClientToServerMsg::SixelSupport { supported } => {
            encode_bool_field(1, *supported, &mut inner);
            encode_message_field(24, &inner, out);
        }
        ClientToServerMsg::KittyZlibSupport { supported } => {
            encode_bool_field(1, *supported, &mut inner);
            encode_message_field(28, &inner, out);
        }
        ClientToServerMsg::StructuredRenderSupport {
            supported,
            row_shifts,
        } => {
            encode_bool_field(1, *supported, &mut inner);
            encode_bool_field(2, *row_shifts, &mut inner);
            encode_message_field(29, &inner, out);
        }
        ClientToServerMsg::RenderFrameAck { seq } => {
            encode_u64_field(1, *seq, &mut inner);
            encode_message_field(30, &inner, out);
        }
        ClientToServerMsg::PaneMirror { payload } => {
            encode_pane_mirror_envelope(payload, out);
        }
    }
}

/// Decode a protobuf3-encoded [`ClientToServerMsg`].
///
/// # Example
///
/// ```
/// use ourio_renderframe::proto::{
///     ClientToServerMsg, decode_client_to_server, encode_client_to_server,
/// };
///
/// let msg = ClientToServerMsg::SixelSupport { supported: true };
/// let mut buf = Vec::new();
/// encode_client_to_server(&msg, &mut buf);
/// assert_eq!(decode_client_to_server(&buf).unwrap(), msg);
/// ```
pub fn decode_client_to_server(bytes: &[u8]) -> Result<ClientToServerMsg, ProtoError> {
    let mut reader = WireReader::new(bytes, 0)?;
    let mut result = None;
    while !reader.is_eof() {
        let (tag, wire) = reader.read_key()?;
        expect_wire(wire, WIRE_LEN)?;
        let sub_bytes = reader.read_bytes()?;
        let mut sub = reader.child(sub_bytes)?;
        result = Some(match tag {
            6 => {
                let mut new_size = None;
                while !sub.is_eof() {
                    let (t, w) = sub.read_key()?;
                    if t == 1 {
                        expect_wire(w, WIRE_LEN)?;
                        let s = sub.read_bytes()?;
                        new_size = Some(decode_size(sub.child(s)?)?);
                    } else {
                        sub.skip_field(w)?;
                    }
                }
                ClientToServerMsg::TerminalResize { new_size }
            }
            7 => {
                let mut cli_assets = CliAssets::default();
                let mut is_web_client = false;
                while !sub.is_eof() {
                    let (t, w) = sub.read_key()?;
                    match t {
                        1 => {
                            expect_wire(w, WIRE_LEN)?;
                            let a = sub.read_bytes()?;
                            cli_assets = decode_cli_assets(sub.child(a)?)?;
                        }
                        2 => {
                            expect_wire(w, WIRE_VARINT)?;
                            is_web_client = sub.read_varint()? != 0;
                        }
                        _ => sub.skip_field(w)?,
                    }
                }
                ClientToServerMsg::FirstClientConnected {
                    cli_assets,
                    is_web_client,
                }
            }
            8 => {
                let mut cli_assets = CliAssets::default();
                let mut tab_position_to_focus = None;
                let mut pane_to_focus = None;
                let mut is_web_client = false;
                while !sub.is_eof() {
                    let (t, w) = sub.read_key()?;
                    match t {
                        1 => {
                            expect_wire(w, WIRE_LEN)?;
                            let a = sub.read_bytes()?;
                            cli_assets = decode_cli_assets(sub.child(a)?)?;
                        }
                        2 => {
                            expect_wire(w, WIRE_VARINT)?;
                            tab_position_to_focus = Some(sub.read_varint()? as u32);
                        }
                        3 => {
                            expect_wire(w, WIRE_LEN)?;
                            let p = sub.read_bytes()?;
                            pane_to_focus = Some(decode_pane_reference(sub.child(p)?)?);
                        }
                        4 => {
                            expect_wire(w, WIRE_VARINT)?;
                            is_web_client = sub.read_varint()? != 0;
                        }
                        _ => sub.skip_field(w)?,
                    }
                }
                ClientToServerMsg::AttachClient {
                    cli_assets,
                    tab_position_to_focus,
                    pane_to_focus,
                    is_web_client,
                }
            }
            11 => ClientToServerMsg::ClientExited,
            23 => {
                let (mut supported, mut local_media) = (false, false);
                while !sub.is_eof() {
                    let (t, w) = sub.read_key()?;
                    match t {
                        1 => {
                            expect_wire(w, WIRE_VARINT)?;
                            supported = sub.read_varint()? != 0;
                        }
                        2 => {
                            expect_wire(w, WIRE_VARINT)?;
                            local_media = sub.read_varint()? != 0;
                        }
                        _ => sub.skip_field(w)?,
                    }
                }
                ClientToServerMsg::KittyGraphicsSupport {
                    supported,
                    local_media,
                }
            }
            24 => {
                let mut supported = false;
                while !sub.is_eof() {
                    let (t, w) = sub.read_key()?;
                    if t == 1 {
                        expect_wire(w, WIRE_VARINT)?;
                        supported = sub.read_varint()? != 0;
                    } else {
                        sub.skip_field(w)?;
                    }
                }
                ClientToServerMsg::SixelSupport { supported }
            }
            28 => {
                let mut supported = false;
                while !sub.is_eof() {
                    let (t, w) = sub.read_key()?;
                    if t == 1 {
                        expect_wire(w, WIRE_VARINT)?;
                        supported = sub.read_varint()? != 0;
                    } else {
                        sub.skip_field(w)?;
                    }
                }
                ClientToServerMsg::KittyZlibSupport { supported }
            }
            29 => {
                let (mut supported, mut row_shifts) = (false, false);
                while !sub.is_eof() {
                    let (t, w) = sub.read_key()?;
                    match t {
                        1 => {
                            expect_wire(w, WIRE_VARINT)?;
                            supported = sub.read_varint()? != 0;
                        }
                        2 => {
                            expect_wire(w, WIRE_VARINT)?;
                            row_shifts = sub.read_varint()? != 0;
                        }
                        _ => sub.skip_field(w)?,
                    }
                }
                ClientToServerMsg::StructuredRenderSupport {
                    supported,
                    row_shifts,
                }
            }
            30 => {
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
                ClientToServerMsg::RenderFrameAck { seq }
            }
            35 => {
                let mut payload = Vec::new();
                while !sub.is_eof() {
                    let (t, w) = sub.read_key()?;
                    if t == 1 {
                        expect_wire(w, WIRE_LEN)?;
                        payload = sub.read_bytes()?.to_vec();
                    } else {
                        sub.skip_field(w)?;
                    }
                }
                ClientToServerMsg::PaneMirror { payload }
            }
            _ => return Err(ProtoError::InvalidFieldTag(u64::from(tag))),
        });
    }
    result.ok_or(ProtoError::MissingField("client_to_server_msg"))
}

/// Encode a [`ServerToClientMsg`] into protobuf3 wire bytes (appended to `out`).
///
/// # Example
///
/// ```
/// use ourio_renderframe::proto::{ServerToClientMsg, encode_server_to_client};
///
/// let mut out = Vec::new();
/// encode_server_to_client(&ServerToClientMsg::Connected, &mut out);
/// assert!(!out.is_empty());
/// ```
pub fn encode_server_to_client(msg: &ServerToClientMsg, out: &mut Vec<u8>) {
    let mut inner = Vec::new();
    match msg {
        ServerToClientMsg::Render { content } => {
            encode_bytes_field(1, content.as_bytes(), &mut inner);
            encode_message_field(1, &inner, out);
        }
        ServerToClientMsg::Exit {
            exit_reason,
            payload,
        } => {
            let reason_val = *exit_reason as i32;
            if reason_val != 0 {
                encode_key(1, WIRE_VARINT, &mut inner);
                encode_varint(reason_val as u64, &mut inner);
            }
            if let Some(text) = payload {
                encode_key(2, WIRE_LEN, &mut inner);
                encode_varint(text.len() as u64, &mut inner);
                inner.extend_from_slice(text.as_bytes());
            }
            encode_message_field(3, &inner, out);
        }
        ServerToClientMsg::Connected => {
            encode_message_field(4, &inner, out);
        }
        ServerToClientMsg::RenderFrame { frame } => {
            encode_bytes_field(1, frame, &mut inner);
            encode_message_field(20, &inner, out);
        }
        ServerToClientMsg::PaneMirror { payload } => {
            encode_bytes_field(1, payload, &mut inner);
            encode_message_field(26, &inner, out);
        }
        ServerToClientMsg::Unknown { tag } => {
            encode_message_field(*tag, &inner, out);
        }
    }
}

/// Decode a protobuf3-encoded [`ServerToClientMsg`].
///
/// # Example
///
/// ```
/// use ourio_renderframe::proto::{
///     ServerToClientMsg, decode_server_to_client, encode_server_to_client,
/// };
///
/// let msg = ServerToClientMsg::Connected;
/// let mut buf = Vec::new();
/// encode_server_to_client(&msg, &mut buf);
/// assert_eq!(decode_server_to_client(&buf).unwrap(), msg);
/// ```
pub fn decode_server_to_client(bytes: &[u8]) -> Result<ServerToClientMsg, ProtoError> {
    let mut reader = WireReader::new(bytes, 0)?;
    let mut result = None;
    while !reader.is_eof() {
        let (tag, wire) = reader.read_key()?;
        match tag {
            1 => {
                expect_wire(wire, WIRE_LEN)?;
                let sub_bytes = reader.read_bytes()?;
                let mut sub = reader.child(sub_bytes)?;
                let mut content = String::new();
                while !sub.is_eof() {
                    let (t, w) = sub.read_key()?;
                    if t == 1 {
                        expect_wire(w, WIRE_LEN)?;
                        content = sub.read_string()?;
                    } else {
                        sub.skip_field(w)?;
                    }
                }
                result = Some(ServerToClientMsg::Render { content });
            }
            3 => {
                expect_wire(wire, WIRE_LEN)?;
                let sub_bytes = reader.read_bytes()?;
                let mut sub = reader.child(sub_bytes)?;
                let mut exit_reason = ExitReason::Unspecified;
                let mut payload = None;
                while !sub.is_eof() {
                    let (t, w) = sub.read_key()?;
                    match t {
                        1 => {
                            expect_wire(w, WIRE_VARINT)?;
                            exit_reason = ExitReason::from_i32(sub.read_varint()? as i32);
                        }
                        2 => {
                            expect_wire(w, WIRE_LEN)?;
                            payload = Some(sub.read_string()?);
                        }
                        _ => sub.skip_field(w)?,
                    }
                }
                result = Some(ServerToClientMsg::Exit {
                    exit_reason,
                    payload,
                });
            }
            4 => {
                expect_wire(wire, WIRE_LEN)?;
                let _ = reader.read_bytes()?;
                result = Some(ServerToClientMsg::Connected);
            }
            20 => {
                expect_wire(wire, WIRE_LEN)?;
                let sub_bytes = reader.read_bytes()?;
                let mut sub = reader.child(sub_bytes)?;
                let mut frame = Vec::new();
                while !sub.is_eof() {
                    let (t, w) = sub.read_key()?;
                    if t == 1 {
                        expect_wire(w, WIRE_LEN)?;
                        frame = sub.read_bytes()?.to_vec();
                    } else {
                        sub.skip_field(w)?;
                    }
                }
                result = Some(ServerToClientMsg::RenderFrame { frame });
            }
            26 => {
                expect_wire(wire, WIRE_LEN)?;
                let sub_bytes = reader.read_bytes()?;
                let mut sub = reader.child(sub_bytes)?;
                let mut payload = Vec::new();
                while !sub.is_eof() {
                    let (t, w) = sub.read_key()?;
                    if t == 1 {
                        expect_wire(w, WIRE_LEN)?;
                        payload = sub.read_bytes()?.to_vec();
                    } else {
                        sub.skip_field(w)?;
                    }
                }
                result = Some(ServerToClientMsg::PaneMirror { payload });
            }
            other => {
                reader.skip_field(wire)?;
                if result.is_none() {
                    result = Some(ServerToClientMsg::Unknown { tag: other });
                }
            }
        }
    }
    result.ok_or(ProtoError::MissingField("server_to_client_msg"))
}
