//! Deterministic exportable settings schema metadata (`Terminal > Ourio > ...`).

mod core_sections;
mod integration_sections;

use serde::{Deserialize, Serialize};

/// Section breadcrumb for stack settings.
pub const BREADCRUMB_STACK: &str = "Terminal > Ourio > Stack";
/// Section breadcrumb for UI settings.
pub const BREADCRUMB_UI: &str = "Terminal > Ourio > UI";
/// Section breadcrumb for Zellij multiplexer settings.
pub const BREADCRUMB_ZELLIJ: &str = "Terminal > Ourio > Zellij (multiplexer)";
/// Section breadcrumb for Atuin history settings.
pub const BREADCRUMB_ATUIN: &str = "Terminal > Ourio > Atuin";
/// Section breadcrumb for automation settings.
pub const BREADCRUMB_AUTOMATION: &str = "Terminal > Ourio > Automation";
/// Section breadcrumb for OuroWarden integration settings.
pub const BREADCRUMB_OUROWARDEN: &str = "Terminal > Ourio > OuroWarden";
/// Section breadcrumb for session recording settings.
pub const BREADCRUMB_RECORDING: &str = "Terminal > Ourio > Recording";
/// Section breadcrumb for URI link handling settings.
pub const BREADCRUMB_LINKS: &str = "Terminal > Ourio > Links";

/// Declared value type for a setting in the exported schema.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ValueType {
    /// Boolean flag.
    Bool,
    /// Signed/unsigned integer value.
    Integer,
    /// UTF-8 string value.
    String,
    /// Optional UTF-8 string value.
    OptionalString,
    /// List of UTF-8 string identifiers.
    StringList,
    /// Enumerated set of allowed string variants.
    Enum(Vec<String>),
}

/// Validation constraint advertised by the schema.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Constraint {
    /// No additional range or pattern constraint beyond the value type.
    None,
    /// Inclusive integer bounds.
    IntRange {
        /// Minimum allowed value (inclusive).
        min: i64,
        /// Maximum allowed value (inclusive).
        max: i64,
    },
    /// Restricted set of allowed string variants.
    OneOf(Vec<String>),
    /// Safe layout/identifier pattern (ASCII alphanumeric start, `[A-Za-z0-9._-]`, no `..`).
    IdentifierPattern,
}

/// Security impact classification for a setting change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SecurityImpact {
    /// No direct security boundary change.
    None,
    /// Minor trust or surface-area adjustment.
    Low,
    /// Elevated trust or control capability (for example clipboard read or control IPC).
    Elevated,
}

/// When a changed setting takes effect in a running Ourio.
///
/// # Examples
///
/// ```
/// use ourio_settings_adapter::{ApplyScope, descriptor_for};
///
/// let live = descriptor_for("terminal.ourio.ui.sidebar_width_px").expect("known key");
/// assert_eq!(live.apply_scope, ApplyScope::Live);
/// assert!(!live.requires_restart);
///
/// let session = descriptor_for("terminal.ourio.stack.mode").expect("known key");
/// assert_eq!(session.apply_scope, ApplyScope::NextSession);
/// assert!(session.requires_restart);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ApplyScope {
    /// Applied to running windows as soon as the settings file is reloaded.
    Live,
    /// Applied to windows opened after the change.
    NextWindow,
    /// Applied the next time Ourio (or the multiplexer session) starts.
    NextSession,
}

/// Exportable typed value representation used by schema, `explain`, and `preview`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SettingValue {
    /// Boolean value.
    Bool(bool),
    /// Integer value.
    Integer(i64),
    /// String value.
    String(String),
    /// Optional string value.
    OptionalString(Option<String>),
    /// List of strings.
    StringList(Vec<String>),
    /// Redacted placeholder for sensitive settings (never holds plaintext).
    Redacted,
}

/// Metadata descriptor for a single registered setting key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SettingDescriptor {
    /// Canonical dot-separated setting key path.
    pub key: String,
    /// Section breadcrumb (for example `Terminal > Ourio > Zellij (multiplexer)`).
    pub breadcrumb: String,
    /// Declared value type.
    pub value_type: ValueType,
    /// Built-in default value.
    pub default_value: SettingValue,
    /// Additional value constraint.
    pub constraint: Constraint,
    /// Human-readable setting description.
    pub description: String,
    /// Whether the setting holds secret/credential material and must be redacted on export.
    pub sensitive: bool,
    /// Whether changing this setting requires restarting Ourio or the multiplexer session
    /// (derived: `apply_scope != ApplyScope::Live`).
    pub requires_restart: bool,
    /// When a change to this setting takes effect.
    pub apply_scope: ApplyScope,
    /// Security impact classification when modifying this setting.
    pub security_impact: SecurityImpact,
}

/// Complete deterministic settings schema exported by the adapter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SettingsSchema {
    /// Schema format version.
    pub version: String,
    /// Deterministically sorted list of all registered setting descriptors.
    pub settings: Vec<SettingDescriptor>,
}

pub(super) struct DescSpec {
    pub(super) key: &'static str,
    pub(super) breadcrumb: &'static str,
    pub(super) value_type: ValueType,
    pub(super) default_value: SettingValue,
    pub(super) constraint: Constraint,
    pub(super) description: &'static str,
    pub(super) sensitive: bool,
    pub(super) apply_scope: ApplyScope,
    pub(super) security_impact: SecurityImpact,
}

impl From<DescSpec> for SettingDescriptor {
    fn from(spec: DescSpec) -> Self {
        Self {
            key: spec.key.to_owned(),
            breadcrumb: spec.breadcrumb.to_owned(),
            value_type: spec.value_type,
            default_value: spec.default_value,
            constraint: spec.constraint,
            description: spec.description.to_owned(),
            sensitive: spec.sensitive,
            requires_restart: spec.apply_scope != ApplyScope::Live,
            apply_scope: spec.apply_scope,
            security_impact: spec.security_impact,
        }
    }
}

pub(super) fn enum_vec(variants: &[&str]) -> Vec<String> {
    variants.iter().map(|s| (*s).to_owned()).collect()
}

/// Returns the complete deterministic [`SettingsSchema`] for `Terminal > Ourio > ...`.
///
/// Entries are sorted lexicographically by [`SettingDescriptor::key`].
///
/// # Examples
///
/// ```
/// use ourio_settings_adapter::schema;
///
/// let s = schema();
/// assert!(s.settings.iter().any(|d| d.key == "terminal.ourio.zellij.default_layout"));
/// ```
#[must_use]
pub fn schema() -> SettingsSchema {
    let mut raw = core_sections::descriptors();
    raw.extend(integration_sections::descriptors());
    let mut settings: Vec<SettingDescriptor> =
        raw.into_iter().map(SettingDescriptor::from).collect();
    settings.sort_by(|a, b| a.key.cmp(&b.key));
    SettingsSchema {
        version: "1".to_owned(),
        settings,
    }
}

/// Looks up the [`SettingDescriptor`] for a canonical key path.
///
/// # Examples
///
/// ```
/// use ourio_settings_adapter::descriptor_for;
///
/// let desc = descriptor_for("terminal.ourio.stack.mode").expect("known key");
/// assert_eq!(desc.breadcrumb, "Terminal > Ourio > Stack");
/// assert!(descriptor_for("terminal.ourio.unknown").is_none());
/// ```
#[must_use]
pub fn descriptor_for(key: &str) -> Option<SettingDescriptor> {
    schema().settings.into_iter().find(|d| d.key == key)
}
