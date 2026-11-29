//! Shared MIT widget backend adapter for Ourio and OuroGreet.
//!
//! Connects to pre-existing Ouro infrastructure (`OuroControlCenter`, `OuroSystem` CORE-012,
//! `Module1` CORE-008) when available, cleanly falls back to allowlisted `argv` commands on
//! non-Ouro systems, and enforces lock-screen access policies before dispatching any mutation.
//!
//! # Examples
//!
//! ```
//! use ourio_widgets::{
//!     AdaptiveWidgetHub, BackendKind, CommandFallbackBackend, OuroInfraEndpoint, OuroInfraProbe,
//!     WidgetAccessPolicy, WidgetAction, WidgetError,
//! };
//!
//! struct NoOuroProbe;
//! impl OuroInfraProbe for NoOuroProbe {
//!     fn probe(&self) -> Option<OuroInfraEndpoint> {
//!         None
//!     }
//! }
//!
//! let hub = AdaptiveWidgetHub::resolve(
//!     WidgetAccessPolicy::Locked,
//!     &NoOuroProbe,
//!     |_| unreachable!(),
//!     Box::new(CommandFallbackBackend::default()),
//! );
//! assert_eq!(hub.active_backend_kind(), BackendKind::CommandFallback);
//! assert!(matches!(
//!     hub.dispatch(&WidgetAction::BluetoothSetPower { enabled: false }),
//!     Err(WidgetError::UnlockRequired { .. })
//! ));
//! ```

pub mod backend;
pub mod command;
pub mod error;
pub mod model;
pub mod parser;
pub mod policy;

pub use backend::{
    AdaptiveWidgetHub, CommandFallbackBackend, FallbackPrograms, OuroInfraEndpoint, OuroInfraProbe,
    SystemOuroInfraProbe, WidgetBackend,
};
pub use command::{
    AllowedCommand, CommandAllowlist, CommandLimits, CommandOutput, CommandRunner,
    DEFAULT_ALLOWED_PROGRAMS,
};
pub use error::{CommandRejectReason, ParseErrorKind, WidgetError};
pub use model::{
    AudioState, BackendKind, BatteryState, BluetoothDevice, BluetoothState, CustomWidgetState,
    MediaState, NetworkKind, NetworkState, PlaybackStatus, PowerStatus, WidgetAction, WidgetKind,
    WidgetSnapshot,
};
pub use parser::{
    parse_bluetoothctl_devices, parse_nmcli_status, parse_playerctl_metadata, parse_upower_battery,
    parse_wpctl_volume,
};
pub use policy::{WidgetAccessPolicy, authorize_action};
