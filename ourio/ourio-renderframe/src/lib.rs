//! Native Zellij `contract_version_1` `RenderFrame` IPC and `PaneMirror` client for Ourio.
//!
//! Provides:
//! - Zero-dependency protobuf3 wire codec and bounded `u32` LE framing ([`proto`]).
//! - Strictly bounds-checked binary `RenderFrame` (`WIRE_VERSION` `2..=4`) decoder
//!   ([`frame`] and [`records`]).
//! - Reusable flat cell [`surface::RenderSurface`] and read-only [`surface::SurfaceSnapshot`]
//!   for `sugarloaf` consumption.
//! - Native window/pane [`resize::ResizeCoordinator`] and [`resize::IntegrationSession`]
//!   side-channel fallback.
//! - Synchronous Unix-socket [`client::RenderFrameClient`] and off-screen
//!   [`mirror::PaneMirrorClient`].
//!
//! # Example
//!
//! ```
//! use ourio_renderframe::frame::{FrameEncoder, decode_frame};
//! use ourio_renderframe::records::WireCell;
//! use ourio_renderframe::surface::RenderSurface;
//!
//! let mut enc = FrameEncoder::new(4, 1, 1);
//! enc.push_row(0, 0, &[WireCell { ch: 'R' as u32, ..WireCell::BLANK }]);
//! let bytes = enc.finish();
//! let decoded = decode_frame(&bytes).unwrap();
//! let mut surface = RenderSurface::new(4, 1);
//! surface.apply(&decoded).unwrap();
//! assert_eq!(surface.snapshot().cell(0, 0).unwrap().ch, 'R');
//! ```

pub mod client;
pub mod error;
pub mod frame;
pub mod mirror;
pub mod proto;
pub mod records;
pub mod resize;
pub mod surface;

pub use client::{
    CONTRACT_VERSION, ClientConfig, MAX_UNIX_SUN_PATH_BYTES, RenderFrameClient,
    RenderFrameWriter,
};
pub use error::{DecodeError, FallbackReason, IpcError, ProtoError, RenderFrameError};
pub use frame::{
    CELL_LEN, DecodedFrame, FLAG_CLEAR, FLAG_FULL_REPAINT, FrameEncoder, FrameHeader,
    HEADER_LEN, OLDEST_WIRE_VERSION, ROW_RECORD_LEN, RowRecord, WIRE_VERSION,
    decode_frame,
};
pub use mirror::{
    MAX_UNEXPECTED_ENVELOPES, MIRROR_CAPABILITIES, MirrorConfig, PANE_MIRROR_VERSION,
    PaneMirrorClient,
};
pub use proto::{
    CliAssets, ClientToServerMsg, DEFAULT_MAX_IPC_FRAME_BYTES, ExitReason, MirrorAttach,
    MirrorCloseReason, MirrorInput, PaneId, PaneMirrorSourceMessage,
    PaneMirrorViewerMessage, PaneReference, ServerToClientMsg, Size,
};
pub use records::{
    ClusterEntry, ClusterRecord, CursorShape, CursorState, GeometryRecord,
    GraphicsMedium, GraphicsRecord, LinkEntry, LinkRecord, PaneRect, ScrollEntry,
    ScrollRecord, ShiftEntry, ShiftRecord, TypedRecord, WireCell, WireColor,
};
pub use resize::{
    FallbackDecision, IntegrationMode, IntegrationSession, PendingResize,
    ResizeCoordinator, ResizeOutcome,
};
pub use surface::{
    GraphicsPlacement, GraphicsResidency, MAX_UNACKED_FRAMES, RenderSurface, SurfaceCell,
    SurfaceSnapshot,
};
