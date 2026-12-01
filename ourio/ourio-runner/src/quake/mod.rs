//! Wayland/Hyprland Quake dropdown geometry engine and deterministic state machine.
//!
//! Computes exact monitor-bounded pixel geometry for Wayland `zwlr_layer_shell_v1`
//! surfaces and Hyprland special-workspace dropdowns without any macOS-specific paths.

pub mod controller;
pub mod layout;

pub use crate::quake::controller::{
    HyprlandDispatchSpec, KeyboardInteractivity, LayerShellConfigureSpec, LayerShellLayer,
    QuakeAction, QuakeController, QuakeVisibility,
};
pub use crate::quake::layout::{
    CompositorHint, DEFAULT_QUAKE_NAMESPACE, ExclusiveInsets, MonitorGeometry, QuakeAnchor,
    QuakeConfig, QuakeLayout,
};
