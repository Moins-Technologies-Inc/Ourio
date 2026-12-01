//! Visual layout editor for Zellij KDL layouts and Ourio workspaces.
//!
//! Provides four core building blocks:
//! - [`LayoutDocument`] and [`LayoutEditor`]: typed authoring model for tabs, split trees,
//!   floating panes, templates, defaults, and bounded undo/redo history.
//! - [`validate_document`]: live structural and safety validator.
//! - [`parse_kdl`] and [`export_kdl`]: Zellij KDL parser and deterministic round-trip exporter
//!   preserving untouched top-level comments.
//! - [`preview_save`] and [`save_layout_atomic`]: preview-first atomic `0600` symlink-safe
//!   persistence requiring explicit [`OverwritePolicy::Confirmed`] to replace existing files.

pub mod editor;
pub mod error;
pub mod kdl;
pub mod model;
pub mod persistence;
pub mod validation;

pub use editor::{DEFAULT_MAX_HISTORY, LayoutEditor};
pub use error::{
    DEFAULT_MAX_DEPTH, DEFAULT_MAX_FLOATING_PANES_PER_TAB, DEFAULT_MAX_NODES, DEFAULT_MAX_TABS,
    LayoutError, ValidationCode, ValidationIssue, ValidationLimits, ValidationReport,
};
pub use kdl::{export_kdl, parse_kdl, parse_kdl_with_limits};
pub use model::{
    FloatingPane, LayoutDocument, PaneDimension, PaneNode, PaneSize, PaneTemplate, SplitDirection,
    TabNode, TabTemplate, TemplateElement, next_node_id,
};
pub use persistence::{
    OverwritePolicy, SaveOutcome, SavePreview, preview_save, save_layout_atomic,
};
pub use validation::{validate_document, validate_document_with_limits};
