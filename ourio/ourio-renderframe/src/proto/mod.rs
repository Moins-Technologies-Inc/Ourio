//! Zero-dependency protobuf3 wire codec and bounded length-prefixed framing
//! for Zellij `v0.46.1` `contract_version_1` IPC and `PaneMirror` messages.
//!
//! # Example
//!
//! ```
//! use ourio_renderframe::proto::{
//!     ClientToServerMsg, decode_client_to_server, encode_client_to_server,
//! };
//!
//! let msg = ClientToServerMsg::RenderFrameAck { seq: 42 };
//! let mut buf = Vec::new();
//! encode_client_to_server(&msg, &mut buf);
//! assert_eq!(decode_client_to_server(&buf).unwrap(), msg);
//! ```

mod ipc;
mod mirror;

use std::io::{Read, Write};

use crate::error::ProtoError;

pub use ipc::{
    decode_client_to_server, decode_server_to_client, encode_client_to_server,
    encode_pane_mirror_envelope, encode_server_to_client,
};
pub use mirror::{
    decode_pane_mirror_source, decode_pane_mirror_viewer, encode_pane_mirror_source,
    encode_pane_mirror_viewer,
};

/// Default maximum IPC frame payload size (16 MiB).
pub const DEFAULT_MAX_IPC_FRAME_BYTES: usize = 16 * 1024 * 1024;

/// Maximum nested protobuf3 message recursion depth.
pub const MAX_PROTO_DEPTH: usize = 16;

pub(crate) const WIRE_VARINT: u8 = 0;
pub(crate) const WIRE_FIXED64: u8 = 1;
pub(crate) const WIRE_LEN: u8 = 2;
pub(crate) const WIRE_FIXED32: u8 = 5;

/// Terminal dimensions in character cells (`Size` protobuf message).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Size {
    /// Number of columns.
    pub cols: u32,
    /// Number of rows.
    pub rows: u32,
}

/// Zellij pane identifier (`PaneId` protobuf `oneof`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PaneId {
    /// Terminal pane identifier (`tag = 1`).
    Terminal(u32),
    /// Plugin pane identifier (`tag = 2`).
    Plugin(u32),
}

/// Reference to a pane used in `AttachClientMsg` (`PaneReference`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PaneReference {
    /// Numeric pane identifier.
    pub pane_id: u32,
    /// Whether this pane is a plugin pane.
    pub is_plugin: bool,
}

/// Minimal `CliAssets` sub-message carrying the initial terminal window size (`tag = 6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CliAssets {
    /// Optional initial terminal window size.
    pub terminal_window_size: Option<Size>,
}

/// Reason a Zellij server exited a client connection (`ExitReason`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(i32)]
pub enum ExitReason {
    /// Unspecified exit reason (`0`).
    #[default]
    Unspecified = 0,
    /// Normal exit (`1`).
    Normal = 1,
    /// Normal detach (`2`).
    NormalDetached = 2,
    /// Force-detached by server (`3`).
    ForceDetached = 3,
    /// Client could not attach (`4`).
    CannotAttach = 4,
    /// Connection disconnected (`5`).
    Disconnect = 5,
    /// Web clients forbidden (`6`).
    WebClientsForbidden = 6,
    /// Server reported an error (`7`).
    Error = 7,
    /// Custom exit status (`8`).
    CustomExitStatus = 8,
    /// Kicked by host (`9`).
    KickedByHost = 9,
}

impl ExitReason {
    /// Convert a raw protobuf enum integer into an [`ExitReason`].
    pub fn from_i32(value: i32) -> Self {
        match value {
            1 => Self::Normal,
            2 => Self::NormalDetached,
            3 => Self::ForceDetached,
            4 => Self::CannotAttach,
            5 => Self::Disconnect,
            6 => Self::WebClientsForbidden,
            7 => Self::Error,
            8 => Self::CustomExitStatus,
            9 => Self::KickedByHost,
            _ => Self::Unspecified,
        }
    }
}

/// Reason a `PaneMirror` stream was closed by the server (`MirrorCloseReason`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(i32)]
pub enum MirrorCloseReason {
    /// Unspecified close reason (`0`).
    #[default]
    Unspecified = 0,
    /// Target pane was closed (`1`).
    PaneClosed = 1,
    /// Zellij session is ending (`2`).
    SessionEnding = 2,
    /// Mirror request was rejected (`3`).
    Rejected = 3,
    /// `PaneMirror` protocol version mismatch (`4`).
    VersionMismatch = 4,
    /// Target pane was not found (`5`).
    PaneNotFound = 5,
    /// Target pane contains the viewer (`6`).
    ContainsViewer = 6,
}

impl MirrorCloseReason {
    /// Convert a raw protobuf enum integer into a [`MirrorCloseReason`].
    pub fn from_i32(value: i32) -> Self {
        match value {
            1 => Self::PaneClosed,
            2 => Self::SessionEnding,
            3 => Self::Rejected,
            4 => Self::VersionMismatch,
            5 => Self::PaneNotFound,
            6 => Self::ContainsViewer,
            _ => Self::Unspecified,
        }
    }
}

/// Subset of `ClientToServerMsg` variants required for native `RenderFrame` and `PaneMirror` IPC.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClientToServerMsg {
    /// Notify the server of a terminal window resize (`tag = 6`).
    TerminalResize {
        /// New viewport size.
        new_size: Option<Size>,
    },
    /// First client connected to a newly created session (`tag = 7`).
    FirstClientConnected {
        /// Initial CLI assets.
        cli_assets: CliAssets,
        /// Whether this client is a web client.
        is_web_client: bool,
    },
    /// Attach to an existing session (`tag = 8`).
    AttachClient {
        /// Initial CLI assets.
        cli_assets: CliAssets,
        /// Optional tab position to focus on attach.
        tab_position_to_focus: Option<u32>,
        /// Optional pane to focus on attach.
        pane_to_focus: Option<PaneReference>,
        /// Whether this client is a web client.
        is_web_client: bool,
    },
    /// Graceful client disconnect (`tag = 11`).
    ClientExited,
    /// Advertise Kitty graphics protocol capability (`tag = 23`).
    KittyGraphicsSupport {
        /// Whether Kitty graphics are supported.
        supported: bool,
        /// Whether local shared-memory media is supported.
        local_media: bool,
    },
    /// Advertise Sixel graphics support (`tag = 24`).
    SixelSupport {
        /// Whether Sixel is supported.
        supported: bool,
    },
    /// Advertise Kitty zlib compression support (`tag = 28`).
    KittyZlibSupport {
        /// Whether Kitty zlib compression is supported.
        supported: bool,
    },
    /// Opt in to binary `RenderFrame` streaming (`tag = 29`).
    StructuredRenderSupport {
        /// Whether structured `RenderFrame` messages are supported.
        supported: bool,
        /// Whether `ShiftRecord` row-shift deltas are supported.
        row_shifts: bool,
    },
    /// Acknowledge receipt of a `RenderFrame` sequence number (`tag = 30`).
    RenderFrameAck {
        /// Sequence number from `FrameHeader::seq`.
        seq: u64,
    },
    /// Envelope carrying an encoded [`PaneMirrorViewerMessage`] (`tag = 35`).
    PaneMirror {
        /// Protobuf-encoded `PaneMirrorViewerMessage` bytes.
        payload: Vec<u8>,
    },
}

/// Subset of `ServerToClientMsg` variants handled by the native `RenderFrame` client.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServerToClientMsg {
    /// Legacy ANSI terminal output (`tag = 1`).
    Render {
        /// Raw ANSI render string.
        content: String,
    },
    /// Server instructs client to exit (`tag = 3`).
    Exit {
        /// Exit reason enum.
        exit_reason: ExitReason,
        /// Optional exit payload string.
        payload: Option<String>,
    },
    /// Server acknowledged connection (`tag = 4`).
    Connected,
    /// Structured binary `RenderFrame` payload (`tag = 20`).
    RenderFrame {
        /// Raw `structured_render` binary payload.
        frame: Vec<u8>,
    },
    /// Envelope carrying an encoded [`PaneMirrorSourceMessage`] (`tag = 26`).
    PaneMirror {
        /// Protobuf-encoded `PaneMirrorSourceMessage` bytes.
        payload: Vec<u8>,
    },
    /// Non-frame control message ignored by the native client.
    Unknown {
        /// Outer protobuf field tag.
        tag: u32,
    },
}

/// Parameters for `PaneMirrorViewerMessage::Attach` (`MirrorAttachMsg`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MirrorAttach {
    /// Mirror protocol version (`PANE_MIRROR_VERSION = 1`).
    pub version: u32,
    /// Advertised viewer capability strings.
    pub capabilities: Vec<String>,
    /// Target pane identifier on the server.
    pub target_pane_id: PaneId,
    /// Viewer viewport size.
    pub viewer_size: Size,
    /// Whether the viewer pane is currently focused.
    pub focused: bool,
    /// Whether this viewer is permitted to resize the source pane.
    pub resize_allowed: bool,
    /// Whether this viewer is read-only.
    pub view_only: bool,
    /// Viewer session names for cycle detection.
    pub viewer_sessions: Vec<String>,
}

/// Input payload forwarded over `PaneMirror` (`MirrorInputMsg`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MirrorInput {
    /// Raw encoded `MirrorKeyInput` message bytes (`tag = 1`).
    RawKey(Vec<u8>),
    /// Raw UTF-8 / terminal input bytes (`tag = 2`).
    Bytes(Vec<u8>),
    /// Bracketed paste payload bytes (`tag = 3`).
    Paste(Vec<u8>),
    /// Raw encoded `MouseEvent` message bytes (`tag = 4`).
    RawMouse(Vec<u8>),
}

/// Viewer-to-source `PaneMirror` protocol message (`PaneMirrorViewerMessage`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaneMirrorViewerMessage {
    /// Attach to a target pane (`tag = 1`).
    Attach(MirrorAttach),
    /// Send input to the mirrored pane (`tag = 2`).
    Input(MirrorInput),
    /// Notify the source of a viewer resize or focus change (`tag = 3`).
    Resize {
        /// New viewer size.
        size: Size,
        /// Whether viewer is focused.
        focused: bool,
        /// Whether resize is allowed.
        resize_allowed: bool,
    },
    /// Acknowledge a mirrored `RenderFrame` sequence (`tag = 4`).
    FrameAck {
        /// Sequence number from `FrameHeader::seq`.
        seq: u64,
    },
    /// Gracefully detach from the mirrored pane (`tag = 5`).
    Detach,
    /// Park the mirror viewer while hidden (`tag = 6`).
    Park,
    /// Unpark the mirror viewer (`tag = 7`).
    Unpark {
        /// Whether resize is allowed after unparking.
        resize_allowed: bool,
    },
}

/// Source-to-viewer `PaneMirror` protocol message (`PaneMirrorSourceMessage`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaneMirrorSourceMessage {
    /// Mirror handshake succeeded (`tag = 1`).
    Attached {
        /// Negotiated protocol version.
        version: u32,
        /// Source capability strings.
        capabilities: Vec<String>,
        /// Current source pane dimensions.
        pane_size: Size,
    },
    /// Live structured `RenderFrame` for the mirrored pane (`tag = 2`).
    Frame {
        /// Raw `structured_render` binary payload.
        frame: Vec<u8>,
        /// Whether the pane is currently in alternate screen mode.
        alternate_screen: bool,
    },
    /// Mirror stream closed by source (`tag = 3`).
    Closed {
        /// Typed close reason.
        reason: MirrorCloseReason,
        /// Optional human-readable detail.
        detail: String,
    },
    /// Source pin state update (`tag = 4`).
    PinState {
        /// Whether the mirrored pane is pinned.
        pinned: bool,
        /// Current pane dimensions.
        pane_size: Size,
    },
    /// Unknown forward-compatible `PaneMirrorSourceMessage` variant.
    Unknown {
        /// Outer protobuf field tag.
        tag: u32,
    },
}

pub(crate) fn encode_varint(mut value: u64, out: &mut Vec<u8>) {
    loop {
        let byte = (value & 0x7f) as u8;
        value >>= 7;
        if value == 0 {
            out.push(byte);
            break;
        }
        out.push(byte | 0x80);
    }
}

pub(crate) fn encode_key(tag: u32, wire_type: u8, out: &mut Vec<u8>) {
    encode_varint((u64::from(tag) << 3) | u64::from(wire_type), out);
}

pub(crate) fn encode_bool_field(tag: u32, value: bool, out: &mut Vec<u8>) {
    if value {
        encode_key(tag, WIRE_VARINT, out);
        out.push(1);
    }
}

pub(crate) fn encode_u32_field(tag: u32, value: u32, out: &mut Vec<u8>) {
    if value != 0 {
        encode_key(tag, WIRE_VARINT, out);
        encode_varint(u64::from(value), out);
    }
}

pub(crate) fn encode_opt_u32_field(tag: u32, value: Option<u32>, out: &mut Vec<u8>) {
    if let Some(v) = value {
        encode_key(tag, WIRE_VARINT, out);
        encode_varint(u64::from(v), out);
    }
}

pub(crate) fn encode_u64_field(tag: u32, value: u64, out: &mut Vec<u8>) {
    if value != 0 {
        encode_key(tag, WIRE_VARINT, out);
        encode_varint(value, out);
    }
}

pub(crate) fn encode_bytes_field(tag: u32, bytes: &[u8], out: &mut Vec<u8>) {
    if !bytes.is_empty() {
        encode_key(tag, WIRE_LEN, out);
        encode_varint(bytes.len() as u64, out);
        out.extend_from_slice(bytes);
    }
}

pub(crate) fn encode_message_field(tag: u32, payload: &[u8], out: &mut Vec<u8>) {
    encode_key(tag, WIRE_LEN, out);
    encode_varint(payload.len() as u64, out);
    out.extend_from_slice(payload);
}

pub(crate) struct WireReader<'a> {
    buf: &'a [u8],
    pos: usize,
    depth: usize,
}

impl<'a> WireReader<'a> {
    pub(crate) fn new(buf: &'a [u8], depth: usize) -> Result<Self, ProtoError> {
        if depth > MAX_PROTO_DEPTH {
            return Err(ProtoError::RecursionLimitExceeded);
        }
        Ok(Self { buf, pos: 0, depth })
    }

    pub(crate) fn is_eof(&self) -> bool {
        self.pos >= self.buf.len()
    }

    pub(crate) fn read_varint(&mut self) -> Result<u64, ProtoError> {
        let mut result = 0u64;
        let mut shift = 0u32;
        for _ in 0..10 {
            let byte = *self.buf.get(self.pos).ok_or(ProtoError::UnexpectedEof)?;
            self.pos += 1;
            let low = u64::from(byte & 0x7f);
            if shift == 63 && low > 1 {
                return Err(ProtoError::MalformedVarint);
            }
            result |= low << shift;
            if byte & 0x80 == 0 {
                return Ok(result);
            }
            shift += 7;
        }
        Err(ProtoError::MalformedVarint)
    }

    pub(crate) fn read_key(&mut self) -> Result<(u32, u8), ProtoError> {
        let raw = self.read_varint()?;
        let wire_type = (raw & 0x07) as u8;
        let tag_u64 = raw >> 3;
        if tag_u64 == 0 {
            return Err(ProtoError::InvalidFieldTag(tag_u64));
        }
        let tag =
            u32::try_from(tag_u64).map_err(|_| ProtoError::InvalidFieldTag(tag_u64))?;
        match wire_type {
            WIRE_VARINT | WIRE_FIXED64 | WIRE_LEN | WIRE_FIXED32 => Ok((tag, wire_type)),
            other => Err(ProtoError::InvalidWireType(other)),
        }
    }

    pub(crate) fn read_bytes(&mut self) -> Result<&'a [u8], ProtoError> {
        let len_u64 = self.read_varint()?;
        let len = usize::try_from(len_u64).map_err(|_| ProtoError::UnexpectedEof)?;
        let end = self.pos.checked_add(len).ok_or(ProtoError::UnexpectedEof)?;
        let slice = self
            .buf
            .get(self.pos..end)
            .ok_or(ProtoError::UnexpectedEof)?;
        self.pos = end;
        Ok(slice)
    }

    pub(crate) fn read_string(&mut self) -> Result<String, ProtoError> {
        let bytes = self.read_bytes()?;
        std::str::from_utf8(bytes)
            .map(str::to_owned)
            .map_err(|_| ProtoError::InvalidUtf8)
    }

    pub(crate) fn skip_field(&mut self, wire_type: u8) -> Result<(), ProtoError> {
        match wire_type {
            WIRE_VARINT => {
                let _ = self.read_varint()?;
                Ok(())
            }
            WIRE_FIXED64 => {
                let end = self.pos.checked_add(8).ok_or(ProtoError::UnexpectedEof)?;
                if end > self.buf.len() {
                    return Err(ProtoError::UnexpectedEof);
                }
                self.pos = end;
                Ok(())
            }
            WIRE_LEN => {
                let _ = self.read_bytes()?;
                Ok(())
            }
            WIRE_FIXED32 => {
                let end = self.pos.checked_add(4).ok_or(ProtoError::UnexpectedEof)?;
                if end > self.buf.len() {
                    return Err(ProtoError::UnexpectedEof);
                }
                self.pos = end;
                Ok(())
            }
            other => Err(ProtoError::InvalidWireType(other)),
        }
    }

    pub(crate) fn child(&self, slice: &'a [u8]) -> Result<WireReader<'a>, ProtoError> {
        WireReader::new(slice, self.depth + 1)
    }
}

pub(crate) fn expect_wire(actual: u8, expected: u8) -> Result<(), ProtoError> {
    if actual == expected {
        Ok(())
    } else {
        Err(ProtoError::InvalidWireType(actual))
    }
}

pub(crate) fn encode_size(size: Size, out: &mut Vec<u8>) {
    encode_u32_field(1, size.cols, out);
    encode_u32_field(2, size.rows, out);
}

pub(crate) fn decode_size(mut reader: WireReader<'_>) -> Result<Size, ProtoError> {
    let mut size = Size::default();
    while !reader.is_eof() {
        let (tag, wire) = reader.read_key()?;
        match tag {
            1 => {
                expect_wire(wire, WIRE_VARINT)?;
                size.cols = reader.read_varint()? as u32;
            }
            2 => {
                expect_wire(wire, WIRE_VARINT)?;
                size.rows = reader.read_varint()? as u32;
            }
            _ => reader.skip_field(wire)?,
        }
    }
    Ok(size)
}

/// Write a `u32` little-endian length-prefixed protobuf payload to `writer`.
///
/// # Example
///
/// ```
/// use ourio_renderframe::proto::{DEFAULT_MAX_IPC_FRAME_BYTES, write_framed_message};
///
/// let mut wire = Vec::new();
/// write_framed_message(&mut wire, b"hi", DEFAULT_MAX_IPC_FRAME_BYTES).unwrap();
/// assert_eq!(wire, [2, 0, 0, 0, b'h', b'i']);
/// ```
pub fn write_framed_message<W: Write>(
    writer: &mut W,
    payload: &[u8],
    max_frame_bytes: usize,
) -> Result<(), ProtoError> {
    if payload.len() > max_frame_bytes {
        return Err(ProtoError::FrameTooLarge {
            len: payload.len(),
            max: max_frame_bytes,
        });
    }
    let len_u32 =
        u32::try_from(payload.len()).map_err(|_| ProtoError::FrameTooLarge {
            len: payload.len(),
            max: max_frame_bytes,
        })?;
    writer
        .write_all(&len_u32.to_le_bytes())
        .map_err(|e| ProtoError::Io(e.to_string()))?;
    writer
        .write_all(payload)
        .map_err(|e| ProtoError::Io(e.to_string()))?;
    writer.flush().map_err(|e| ProtoError::Io(e.to_string()))
}

/// Read a `u32` little-endian length-prefixed protobuf payload into a reusable `buf`.
///
/// # Example
///
/// ```
/// use std::io::Cursor;
/// use ourio_renderframe::proto::{DEFAULT_MAX_IPC_FRAME_BYTES, read_framed_message};
///
/// let mut cursor = Cursor::new(vec![2, 0, 0, 0, b'o', b'k']);
/// let mut buf = Vec::new();
/// read_framed_message(&mut cursor, &mut buf, DEFAULT_MAX_IPC_FRAME_BYTES).unwrap();
/// assert_eq!(buf, b"ok");
/// ```
pub fn read_framed_message<R: Read>(
    reader: &mut R,
    buf: &mut Vec<u8>,
    max_frame_bytes: usize,
) -> Result<(), ProtoError> {
    let mut header = [0u8; 4];
    reader
        .read_exact(&mut header)
        .map_err(|e| ProtoError::Io(e.to_string()))?;
    let len = u32::from_le_bytes(header) as usize;
    if len > max_frame_bytes {
        return Err(ProtoError::FrameTooLarge {
            len,
            max: max_frame_bytes,
        });
    }
    buf.clear();
    buf.resize(len, 0);
    reader
        .read_exact(buf)
        .map_err(|e| ProtoError::Io(e.to_string()))
}
