//! Typed settings schema and management adapter for Ourio, Zellij, and Atuin.
//!
//! Exposes the full `Terminal > Ourio > ...` settings hierarchy (including
//! `Terminal > Ourio > Zellij (multiplexer)` and Atuin OD-5 / Automation OD-8
//! policy defaults) with strict parsing, [`validate()`], layered [`explain()`], and
//! non-mutating [`preview()`] operations.
//!
//! # Examples
//!
//! ```
//! use ourio_settings_adapter::{OurioSettings, preview_toml, schema, validate};
//!
//! let exported = schema();
//! assert!(!exported.settings.is_empty());
//!
//! let current = OurioSettings::default();
//! assert!(validate(&current).is_ok());
//!
//! let diff = preview_toml(&current, "[terminal.ourio.ui]\nsidebar_width_px = 320\n")
//!     .expect("valid preview");
//! assert_eq!(diff.changes.len(), 1);
//! ```

pub mod error;
pub mod explain;
mod extract;
mod fs_guard;
mod fs_write;
pub mod model;
pub mod preview;
mod redact;
pub mod schema;
pub mod store;
mod store_write;
pub mod validate;
pub mod value_parse;

pub use crate::error::{DiagnosticSeverity, SettingsError, ValidationDiagnostic};
pub use crate::explain::{
    ConfigLayer, LayerContribution, LayerKind, SettingExplanation, explain,
    resolve_layers,
};
pub use crate::extract::extract_setting_value;
pub use crate::fs_guard::{GuardedRead, read_guarded};
pub use crate::model::{
    AtuinHistoryScope, AtuinQueryBackend, AtuinSettings, AtuinSettingsPatch,
    AutomationSettings, AutomationSettingsPatch, LinksSettings, LinksSettingsPatch,
    OurioNamespace, OurioNamespacePatch, OurioSettings, OurioSettingsPatch,
    OuroWardenSettings, OuroWardenSettingsPatch, PatchField, RecordingSettings,
    RecordingSettingsPatch, SidebarPosition, StackMode, StackSettings,
    StackSettingsPatch, TerminalNamespace, TerminalNamespacePatch, UiSettings,
    UiSettingsPatch, WidgetsPolicy, ZellijMode, ZellijRenderMode, ZellijSettings,
    ZellijSettingsPatch, parse_patch_toml, parse_settings_toml,
};
pub use crate::preview::{
    PreviewResult, SettingChange, diff_settings, elevated_keys_off_default, preview,
    preview_toml,
};
pub use crate::redact::{redact_personal_paths, sanitize_parse_error};
pub use crate::schema::{
    ApplyScope, BREADCRUMB_ATUIN, BREADCRUMB_AUTOMATION, BREADCRUMB_LINKS,
    BREADCRUMB_OUROWARDEN, BREADCRUMB_RECORDING, BREADCRUMB_STACK, BREADCRUMB_UI,
    BREADCRUMB_ZELLIJ, Constraint, SecurityImpact, SettingDescriptor, SettingValue,
    SettingsSchema, ValueType, descriptor_for, schema,
};
pub use crate::store::{
    MAX_SETTINGS_FILE_BYTES, ReloadOutcome, SETTINGS_FILE_NAME, STACK_FALLBACK_FILE_NAME,
    SettingsStore, WritableByOthers, is_forbidden_file_setting,
};
pub use crate::store_write::{
    InMemoryBatchPreview, SettingEditOp, WriteOutcome, preview_in_memory_ops,
};
pub use crate::validate::{validate, validate_toml};
pub use crate::value_parse::{
    format_setting_value_text, redact_setting_value, validate_raw_setting_value,
};
