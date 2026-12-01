//! Automatic Zellij/OuroTheme synchronization and deterministic GPU pane transition animations.
//!
//! This crate is a standalone MIT library for Ourio (`OUR-M8-5`). It provides:
//! - 24-bit color and palette primitives ([`palette::Rgb8`], [`palette::OurioThemePalette`]),
//! - public `OuroTheme` JSON and TOML design-token import ([`ouro_theme`]),
//! - Zellij KDL `themes { ... }` generation (lossless over Zellij's 11-slot
//!   [`zellij::ZellijThemeRecord`]), atomic `0600` symlink-safe theme file writes, and live
//!   session synchronization ([`zellij`]), and
//! - a deterministic 120Hz+ GPU pane transition animation state machine with instant
//!   reduced-motion completion and a strict zero-wakeup idle contract ([`animation`]).
//!
//! # Example
//!
//! ```
//! use ourio_theme_sync::animation::{
//!     AnimationConfig, PaneRect, PaneTransitionEngine, PaneTransitionSpec, ReducedMotionState,
//!     TransitionKind,
//! };
//! use ourio_theme_sync::palette::OurioThemePalette;
//! use ourio_theme_sync::zellij::render_zellij_theme_kdl;
//!
//! let palette = OurioThemePalette::moinstech_dark();
//! let kdl = render_zellij_theme_kdl(&palette);
//! assert!(kdl.is_ok());
//!
//! let config = AnimationConfig {
//!     reduced_motion: ReducedMotionState {
//!         config_reduced_motion: true,
//!         desktop_reduced_motion: false,
//!     },
//!     ..AnimationConfig::default()
//! };
//! if let Ok(mut engine) = PaneTransitionEngine::new(config) {
//!     let target = PaneRect { x: 0.0, y: 0.0, width: 800.0, height: 600.0 };
//!     if let Ok(state) = engine.start_transition(PaneTransitionSpec {
//!         pane_id: 1,
//!         kind: TransitionKind::Focus,
//!         from_rect: PaneRect { x: 0.0, y: 0.0, width: 400.0, height: 600.0 },
//!         to_rect: target,
//!         from_opacity: 0.5,
//!         to_opacity: 1.0,
//!         duration_ms: Some(160),
//!         easing: None,
//!     }) {
//!         assert!(state.settled);
//!         assert!(!engine.needs_redraw());
//!     }
//! }
//! ```

pub mod animation;
pub mod error;
pub mod ouro_theme;
pub mod palette;
pub mod zellij;
