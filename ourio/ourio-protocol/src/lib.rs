//! Terminal protocol capability negotiation and untrusted escape-sequence trust boundaries.
//!
//! `ourio-protocol` enforces strict validation and capability intersection on untrusted
//! PTY escape sequences (`OSC 7`, `OSC 52`, `OSC 133`, `OSC 7501`, Kitty graphics `APC G`,
//! and bounded `DCS`/`CSI` passthrough) without ever logging raw untrusted payload bytes.
//!
//! # Examples
//!
//! ```
//! use ourio_protocol::{ProtocolCapabilities, ProtocolGate, TrustPolicy};
//!
//! let local = TrustPolicy::default().with_local_hostname("workstation");
//! let remote = ProtocolCapabilities::default();
//! let mut gate = ProtocolGate::new(&local, &remote);
//!
//! let cwd = gate.validate_osc7(b"file://localhost/tmp").unwrap();
//! assert_eq!(cwd.as_path().to_str(), Some("/tmp"));
//! ```

mod capability;
mod error;
mod gate;
mod kitty;
mod osc133;
mod osc52;
mod osc7;
mod osc7501;
mod passthrough;
mod rate_limit;

pub use crate::capability::{
    ProtocolCapabilities, ProtocolLimits, TrustPolicy, negotiate,
};
pub use crate::error::{DropReason, ProtocolError, ProtocolKind};
pub use crate::gate::ProtocolGate;
pub use crate::kitty::{KittyAction, KittyGraphicsCommand, KittyTransmissionMedium};
pub use crate::osc7::ValidatedCwd;
pub use crate::osc52::{ClipboardTarget, Osc52Action};
pub use crate::osc133::ShellIntegrationEvent;
pub use crate::osc7501::{SessionActivity, SessionActivityState};
pub use crate::passthrough::{ValidatedCsi, ValidatedDcs};
pub use crate::rate_limit::DropStats;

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
