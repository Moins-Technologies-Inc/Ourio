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
pub mod builtin;
pub mod command;
pub mod config;
pub mod error;
pub mod model;
pub mod parser;
pub mod policy;
pub mod sanitize;
pub mod schema;

pub use backend::{
    AdaptiveWidgetHub, CommandFallbackBackend, FallbackPrograms, OuroInfraEndpoint, OuroInfraProbe,
    SystemOuroInfraProbe, WidgetBackend,
};
pub use builtin::{
    AudioSink, PanelRow, PowerProfile, RenderedWidgets, SidebarPanel, StatusBarSlot, VpnState,
    WidgetControl, WidgetExtraState, WidgetSeverity, execute_custom_widget, render_sidebar_panels,
    render_status_bar_slots, render_widgets,
};
pub use command::{
    AllowedCommand, CommandAllowlist, CommandLimits, CommandOutput, CommandRunner,
    DEFAULT_ALLOWED_PROGRAMS,
};
pub use config::{
    BUILTIN_WIDGET_IDS, CommandOverrides, CommandOverridesPatch, CustomWidgetConfig, PatchField,
    WidgetSlotConfig, WidgetSurface, WidgetThemeTokens, WidgetThemeTokensPatch, WidgetsConfig,
    WidgetsConfigPatch, parse_widgets_patch_toml, parse_widgets_toml, render_widgets_toml,
};
pub use error::{
    CommandRejectReason, ConfigDiagnostic, DiagnosticSeverity, ParseErrorKind, WidgetError,
};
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
pub use sanitize::{
    DEFAULT_MAX_CUSTOM_TEXT_CHARS, DEFAULT_MAX_LABEL_CHARS, DEFAULT_MAX_VALUE_CHARS,
    is_valid_theme_token, is_valid_widget_id, sanitize_display_text,
};
pub use schema::{
    ConfigLayerKind, WIDGETS_BREADCRUMB, WidgetConfigLayer, WidgetLayerContribution,
    WidgetPreviewResult, WidgetSchema, WidgetSettingChange, WidgetSettingDescriptor,
    WidgetSettingExplanation, explain_widget_setting, preview_widgets_config,
    resolve_widget_layers, validate_widgets_config, widget_descriptor_for, widget_schema,
};
