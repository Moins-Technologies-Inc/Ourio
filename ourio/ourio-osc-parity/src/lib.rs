//! Streaming OSC 7, OSC 133, OSC 7501, and Kitty graphics conformance parser and tracker.
//!
//! `ourio-osc-parity` validates and tracks PTY/Zellij escape sequences across arbitrary
//! byte chunk boundaries without storing raw command text or logging untrusted payloads.
//!
//! # Examples
//!
//! ```
//! use std::path::Path;
//! use ourio_osc_parity::{PaneId, ParityLimits, ParityTracker};
//!
//! let mut tracker = ParityTracker::new(ParityLimits::default());
//! let pane = PaneId::new("work", "shell", 1);
//! tracker.focus_pane(&pane);
//!
//! let outcomes = tracker.feed(&pane, b"\x1b]7;file://localhost/tmp/project\x07");
//! assert_eq!(outcomes.len(), 1);
//! assert_eq!(
//!     tracker.focused_cwd().map(|c| c.as_path()),
//!     Some(Path::new("/tmp/project"))
//! );
//! ```

mod error;
mod kitty;
mod kitty_shm;
mod limits;
mod osc133;
mod osc7;
mod osc7501;
mod stream;
mod tracker;

pub use crate::error::ParityError;
pub use crate::kitty::{
    KittyAction, KittyAssembler, KittyCompression, KittyHeader, KittyImage,
    KittyTransmission, decompress_zlib_bounded,
};
pub use crate::kitty_shm::validate_shm_path;
pub use crate::limits::{
    DEFAULT_MAX_CHUNK_BYTES, DEFAULT_MAX_IMAGE_BYTES, DEFAULT_MAX_IMAGES,
    DEFAULT_MAX_METADATA_PAIRS, DEFAULT_MAX_SEQUENCE_BYTES, DEFAULT_MAX_TOTAL_BYTES,
    MAX_DECOMPRESSED_BYTES, ParityLimits,
};
pub use crate::osc7::{ValidatedCwd, parse_osc7};
pub use crate::osc133::{CommandLifecycleState, CommandPhase, Osc133Event, parse_osc133};
pub use crate::osc7501::{
    AttentionBadge, Osc7501Update, ProgressState, aggregate_badges, parse_osc7501,
};
pub use crate::stream::{RawFrame, StreamParser};
pub use crate::tracker::{PaneId, PaneParityState, ParityEvent, ParityTracker};

/// Returns `true` if `c` is a Unicode control character or a directional/bidi
/// override/isolate control (Trojan Source / RLO spoofing vector).
pub(crate) fn is_forbidden_control_or_bidi(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{202A}'..='\u{202E}'
                | '\u{2066}'..='\u{2069}'
                | '\u{200E}'
                | '\u{200F}'
                | '\u{061C}'
        )
}
