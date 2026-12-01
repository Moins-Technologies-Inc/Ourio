//! Wayland/Hyprland Quake dropdown state machine and Linux OuroSearch runner provider for Ourio.
//!
//! This standalone MIT crate provides two synchronous, deterministic Linux foundations:
//! 1. **Quake dropdown geometry & state machine** ([`QuakeConfig`], [`MonitorGeometry`],
//!    [`QuakeLayout`], [`QuakeController`]) targeting Wayland `zwlr_layer_shell_v1` and
//!    Hyprland special workspaces with zero macOS code paths.
//! 2. **Linux OuroSearch runner provider** ([`OuroSearchProvider`], [`RunnerPrivacyConfig`])
//!    with deterministic fuzzy/prefix ranking over Ourio workspaces, Zellij sessions, tabs,
//!    and opt-in recent commands, strict Atuin/incognito/secret privacy filters, sanitized
//!    display text, and JSON IPC envelopes.
//!
//! # Examples
//!
//! ```
//! use ourio_runner::{
//!     ExclusiveInsets, MonitorGeometry, OuroSearchProvider, QuakeConfig, QuakeController,
//!     RunnerPrivacyConfig,
//! };
//!
//! let mut quake = QuakeController::new(QuakeConfig::default()).unwrap();
//! let monitors = vec![MonitorGeometry {
//!     id: "DP-1".to_owned(),
//!     x: 0,
//!     y: 0,
//!     width_px: 1920,
//!     height_px: 1080,
//!     scale_factor_millis: 1000,
//!     exclusive_insets: ExclusiveInsets::default(),
//!     focused: true,
//!     primary: true,
//! }];
//! assert_eq!(quake.toggle(&monitors, None, None).unwrap().len(), 2);
//!
//! let provider = OuroSearchProvider::new(RunnerPrivacyConfig::default());
//! assert!(provider.search("core", 5).is_empty());
//! ```

pub mod error;
pub mod privacy;
pub mod quake;
pub mod sanitize;
pub mod search;

pub use crate::error::{JsonErrorCategory, RunnerError};
pub use crate::privacy::{RunnerPrivacyConfig, looks_like_secret_command};
pub use crate::quake::{
    CompositorHint, DEFAULT_QUAKE_NAMESPACE, ExclusiveInsets, HyprlandDispatchSpec,
    KeyboardInteractivity, LayerShellConfigureSpec, LayerShellLayer, MonitorGeometry, QuakeAction,
    QuakeAnchor, QuakeConfig, QuakeController, QuakeLayout, QuakeVisibility,
};
pub use crate::sanitize::{
    MAX_COMMAND_CHARS, MAX_SUBTITLE_CHARS, MAX_TITLE_CHARS, sanitize_command_payload,
    sanitize_display_text, sanitize_subtitle, sanitize_title,
};
pub use crate::search::{
    MAX_IPC_REQUEST_BYTES, MAX_RUNNER_RESULTS, OuroSearchProvider, RecentCommandRecord,
    RunnerActivation, RunnerIndexSnapshot, RunnerQueryRequest, RunnerQueryResponse, RunnerResult,
    RunnerResultKind, TabRecord, WorkspaceRecord, ZellijSessionRecord,
};
