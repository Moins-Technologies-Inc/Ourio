//! Session productivity tools for Ourio:
//! - Modifier-click `file:line:col` source navigation with safe editor argv construction.
//! - Opt-in bounded asciicast v2 terminal recording and deterministic replay.
//! - Scrollback export to PlainText, Markdown, and strictly escaped HTML with a
//!   mandatory secret-redaction confirmation gate.

mod editor_launch;
pub mod error;
pub mod export;
mod persist;
pub mod recording;
pub mod replay;
mod sanitize;
pub mod source_nav;

pub use error::{RecordingLimitKind, SessionToolError};
pub use export::{
    ExportFormat, ExportOutput, ExportRequest, RedactionDecision, SecretFinding,
    SecretKind, export_scrollback, export_scrollback_to_file, scan_secrets,
};
pub use recording::{
    RECORDING_FORMAT_VERSION, Recording, RecordingConfig, RecordingEvent,
    RecordingEventKind, RecordingHeader, RecordingLimits, SessionRecorder,
};
pub use replay::{MAX_REPLAY_SPEED, MIN_REPLAY_SPEED, ReplayFrame, ReplayPlayer};
pub use source_nav::{
    EditorLaunchSpec, EditorTemplate, LocationArgStyle, ResolvedSourceTarget, SourceSpan,
    build_editor_launch, parse_source_span, resolve_source_target,
};
