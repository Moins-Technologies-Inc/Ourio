//! Typed error enums and fallback reasons for `ourio-renderframe`.

use thiserror::Error;

/// Errors produced while encoding or decoding protobuf3 IPC messages and framing.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum ProtoError {
    /// Input ended before a complete varint, fixed field, or length-delimited payload was read.
    #[error("unexpected end of protobuf input")]
    UnexpectedEof,
    /// Varint exceeded 10 bytes or overflowed `u64`.
    #[error("malformed protobuf varint")]
    MalformedVarint,
    /// Wire type value is not one of the valid protobuf3 wire types (`0`, `1`, `2`, `5`).
    #[error("invalid protobuf wire type: {0}")]
    InvalidWireType(u8),
    /// Field tag was zero or overflowed `u32`.
    #[error("invalid protobuf field tag: {0}")]
    InvalidFieldTag(u64),
    /// Nested message depth exceeded the recursion limit.
    #[error("protobuf recursion depth limit exceeded")]
    RecursionLimitExceeded,
    /// String field did not contain valid UTF-8.
    #[error("invalid UTF-8 in protobuf string field")]
    InvalidUtf8,
    /// Framed IPC message length exceeded the configured maximum.
    #[error("IPC frame length {len} exceeds maximum {max} bytes")]
    FrameTooLarge {
        /// Observed frame length in bytes.
        len: usize,
        /// Configured maximum frame length in bytes.
        max: usize,
    },
    /// Required `oneof` or message field was absent.
    #[error("missing required protobuf field: {0}")]
    MissingField(&'static str),
    /// Underlying I/O error message during framed read or write.
    #[error("framed I/O failure: {0}")]
    Io(String),
}

/// Errors produced while validating and decoding a binary `RenderFrame`.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum DecodeError {
    /// Buffer is shorter than the 48-byte `FrameHeader`.
    #[error("RenderFrame buffer shorter than 48-byte header")]
    TooShort,
    /// Wire version is outside the supported `2..=4` range.
    #[error("unsupported RenderFrame wire version: {0}")]
    UnsupportedVersion(u8),
    /// Section offset/length overflows or extends past the end of the frame buffer.
    #[error(
        "section `{section}` out of bounds (offset={offset}, len={len}, total={total})"
    )]
    SectionOutOfBounds {
        /// Logical section name (`rows`, `cells`, `graphics`, `sideband`).
        section: &'static str,
        /// Byte offset from the start of the frame.
        offset: usize,
        /// Byte length of the section.
        len: usize,
        /// Total frame buffer length.
        total: usize,
    },
    /// Section offset does not satisfy its required alignment.
    #[error("section `{section}` offset {offset} is not aligned to {align} bytes")]
    MisalignedSection {
        /// Logical section name.
        section: &'static str,
        /// Misaligned byte offset.
        offset: usize,
        /// Required alignment in bytes.
        align: usize,
    },
    /// Sections overlap or appear out of canonical order (`rows -> cells -> graphics -> sideband`).
    #[error(
        "section `{section}` offset {offset} overlaps previous section (minimum offset {min_offset})"
    )]
    OverlappingSections {
        /// Logical section name (`cells`, `graphics`, `sideband`).
        section: &'static str,
        /// Declared byte offset of the section.
        offset: usize,
        /// Minimum valid non-overlapping byte offset.
        min_offset: usize,
    },
    /// `cells_len` is not a multiple of `CELL_LEN` (20 bytes).
    #[error("cells section byte length {0} is not divisible by 20")]
    InvalidCellsLength(usize),
    /// Sum of `RowRecord::len` values does not match `cells_len / 20`.
    #[error("row record cell sum {row_cells} does not match cell count {declared_cells}")]
    CellCountMismatch {
        /// Sum of `len` across all `RowRecord` entries.
        row_cells: usize,
        /// Cell count derived from `cells_len / 20`.
        declared_cells: usize,
    },
    /// A `RowRecord` falls outside the frame's `(cols, rows)` bounds.
    #[error(
        "row record (y={y}, x0={x0}, len={len}) exceeds frame bounds ({cols}x{rows})"
    )]
    RowOutOfBounds {
        /// Row index.
        y: u16,
        /// Starting column.
        x0: u16,
        /// Run length in cells.
        len: u16,
        /// Frame width in columns.
        cols: u16,
        /// Frame height in rows.
        rows: u16,
    },
    /// A typed record in the `graphics` section failed validation.
    #[error("invalid typed record kind={kind}: {detail}")]
    InvalidRecord {
        /// Typed record kind byte (`0..=10`).
        kind: u8,
        /// Static description of the validation failure.
        detail: &'static str,
    },
    /// Checked integer arithmetic overflowed while validating frame geometry.
    #[error("arithmetic overflow while decoding RenderFrame")]
    ArithmeticOverflow,
}

/// Errors produced by synchronous Unix-socket IPC clients.
#[derive(Debug, Error)]
pub enum IpcError {
    /// Resolved Unix socket path exceeds Linux's 107-byte `sun_path` limit.
    #[error("Unix socket path length {len} bytes exceeds maximum {max} bytes")]
    SocketPathTooLong {
        /// Actual path length in bytes.
        len: usize,
        /// Maximum allowed length (`107`).
        max: usize,
    },
    /// Underlying standard library I/O error.
    #[error("Unix socket I/O error: {0}")]
    Io(#[from] std::io::Error),
    /// Protobuf3 wire or framing error.
    #[error("protobuf codec error: {0}")]
    Proto(#[from] ProtoError),
    /// Binary `RenderFrame` decode error.
    #[error("RenderFrame decode error: {0}")]
    Decode(#[from] DecodeError),
    /// Session or mirror connection closed before the requested operation completed.
    #[error("IPC session closed: {0}")]
    Closed(String),
}

/// Typed reason why an [`crate::resize::IntegrationSession`] fell back to Phase 1 side-channel mode.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum FallbackReason {
    /// Observed Zellij IPC contract version does not match the expected version.
    #[error("contract version mismatch (expected {expected}, observed {observed})")]
    ContractVersionMismatch {
        /// Expected contract version (`1`).
        expected: u32,
        /// Observed contract version.
        observed: u32,
    },
    /// Server emitted a `RenderFrame` wire version outside `2..=4`.
    #[error("unsupported RenderFrame wire version {version}")]
    UnsupportedWireVersion {
        /// Observed wire version byte.
        version: u8,
    },
    /// Initial handshake failed or server only emitted legacy ANSI `Render` frames.
    #[error("native RenderFrame handshake failed: {detail}")]
    HandshakeFailed {
        /// Concise diagnostic reason (never raw payload bytes).
        detail: String,
    },
}

/// Top-level crate error combining codec, decoder, and IPC errors.
#[derive(Debug, Error)]
pub enum RenderFrameError {
    /// Protobuf3 codec or framing error.
    #[error(transparent)]
    Proto(#[from] ProtoError),
    /// Binary `RenderFrame` validation/decode error.
    #[error(transparent)]
    Decode(#[from] DecodeError),
    /// Unix socket client error.
    #[error(transparent)]
    Ipc(#[from] IpcError),
}
