//! Linux AccessKit accessibility tree builder and Ourio/Zellij KDL keymap conflict detector.
//!
//! This crate is a standalone MIT library for Ourio (`OUR-M8-6`). It uses upstream
//! `accesskit` (`MIT OR Apache-2.0`, `default-features = false`), `thiserror`, and `tracing`,
//! and implements KDL parsing and keymap normalization in pure safe Rust (`#![forbid(unsafe_code)]`).
//!
//! # Example
//!
//! ```
//! use ourio_a11y_keymap::a11y::{
//!     A11yTreeBuilder, FocusTarget, PaneNode, TabNode, WindowState, WorkspaceNode,
//! };
//! use ourio_a11y_keymap::kdl_parser::parse_zellij_keybinds;
//! use ourio_a11y_keymap::keymap::{BindingScope, KeyChord, OurioBinding, detect_conflicts};
//!
//! let state = WindowState {
//!     id: 1,
//!     title: "Ourio".into(),
//!     workspaces: vec![WorkspaceNode {
//!         id: 10,
//!         name: "Main".into(),
//!         is_selected: true,
//!         tabs: vec![TabNode {
//!             id: 100,
//!             title: "Shell".into(),
//!             is_selected: true,
//!             panes: vec![PaneNode {
//!                 id: 1000,
//!                 title: "bash".into(),
//!                 visible_text: "ready".into(),
//!             }],
//!         }],
//!     }],
//!     controls: Vec::new(),
//!     history_palette: None,
//!     settings_panel: None,
//!     focus: FocusTarget::Pane(1000),
//! };
//!
//! let builder = A11yTreeBuilder::new();
//! let update = builder.build_full_update(&state);
//! assert!(!update.nodes.is_empty());
//!
//! let zellij = parse_zellij_keybinds(r#"keybinds { normal { bind "Ctrl p" { SwitchToMode "Pane"; } } }"#);
//! assert!(zellij.is_ok());
//! if let Ok(cfg) = zellij {
//!     if let Ok(chord) = KeyChord::parse_ourio("Ctrl+P") {
//!         let conflicts = detect_conflicts(
//!             &[OurioBinding {
//!                 chord,
//!                 action: "OpenCommandPalette".into(),
//!                 scope: BindingScope::Global,
//!             }],
//!             &cfg,
//!         );
//!         assert!(!conflicts.is_empty());
//!     }
//! }
//! ```

pub mod a11y;
pub mod kdl_parser;
pub mod keymap;
