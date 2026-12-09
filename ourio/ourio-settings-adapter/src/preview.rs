//! Non-mutating `preview` diff computation and deterministic TOML rendering.

use serde::{Deserialize, Serialize};

use crate::error::{SettingsError, ValidationDiagnostic};
use crate::extract::{extract_setting_value, setting_values_equal};
use crate::model::{OurioSettings, OurioSettingsPatch, parse_patch_toml};
use crate::redact::redact_personal_paths;
use crate::schema::{ApplyScope, SecurityImpact, SettingValue, schema};
use crate::validate::validate;

/// A single setting difference produced by [`preview`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SettingChange {
    /// Canonical setting key path.
    pub key: String,
    /// Previous value before applying the proposed patch (redacted if sensitive).
    pub old_value: SettingValue,
    /// New value after applying the proposed patch (redacted if sensitive).
    pub new_value: SettingValue,
    /// Whether applying this change requires restarting Ourio or the multiplexer.
    pub requires_restart: bool,
    /// When this change takes effect in a running Ourio.
    pub apply_scope: ApplyScope,
    /// Security impact classification of this change.
    pub security_impact: SecurityImpact,
}

/// Output of a validated, non-mutating [`preview`] operation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreviewResult {
    /// Deterministically sorted list of effective setting changes.
    pub changes: Vec<SettingChange>,
    /// Non-blocking validation warnings and security notices.
    pub diagnostics: Vec<ValidationDiagnostic>,
    /// Deterministic TOML preview of the merged configuration (sensitive fields stripped
    /// and personal home paths redacted).
    pub rendered_toml: String,
}

/// Validates and previews `proposed` changes against `current` without mutating
/// `current` or writing to disk.
///
/// Sensitive settings are redacted in [`PreviewResult::changes`] and stripped from
/// [`PreviewResult::rendered_toml`]. Personal home paths are redacted in both
/// [`PreviewResult::changes`] and [`PreviewResult::rendered_toml`].
///
/// # Errors
///
/// Returns [`SettingsError::Validation`] if the merged configuration violates any
/// validation rule, or [`SettingsError::Render`] if TOML serialization fails.
///
/// # Examples
///
/// ```
/// use ourio_settings_adapter::{OurioSettings, parse_patch_toml, preview};
///
/// let current = OurioSettings::default();
/// let patch = parse_patch_toml("[terminal.ourio.ui]\nsidebar_width_px = 300\n")
///     .expect("valid patch");
/// let res = preview(&current, &patch).expect("valid preview");
/// assert_eq!(res.changes.len(), 1);
/// assert_eq!(res.changes[0].key, "terminal.ourio.ui.sidebar_width_px");
/// ```
pub fn preview(
    current: &OurioSettings,
    proposed: &OurioSettingsPatch,
) -> Result<PreviewResult, SettingsError> {
    let mut merged = current.clone();
    merged.apply_patch(proposed);

    let diagnostics = validate(&merged)?;

    let changes = diff_settings(current, &merged);

    // Strip sensitive fields and redact personal home paths before rendering preview TOML.
    let mut safe_merged = merged;
    redact_settings_for_render(&mut safe_merged);
    let rendered_toml = toml::to_string_pretty(&safe_merged)?;

    tracing::debug!(
        change_count = changes.len(),
        diagnostic_count = diagnostics.len(),
        "computed non-mutating ourio settings preview"
    );

    Ok(PreviewResult {
        changes,
        diagnostics,
        rendered_toml,
    })
}

/// Lists every key whose value differs between `old` and `new`, sorted by key.
///
/// Sensitive values are redacted exactly as in [`preview`]. Neither argument
/// is validated or modified.
///
/// # Examples
///
/// ```
/// use ourio_settings_adapter::{ApplyScope, OurioSettings, diff_settings};
///
/// let old = OurioSettings::default();
/// let mut new = old.clone();
/// new.terminal.ourio.ui.overview_grid = false;
/// let changes = diff_settings(&old, &new);
/// assert_eq!(changes.len(), 1);
/// assert_eq!(changes[0].key, "terminal.ourio.ui.overview_grid");
/// assert_eq!(changes[0].apply_scope, ApplyScope::Live);
/// ```
#[must_use]
pub fn diff_settings(old: &OurioSettings, new: &OurioSettings) -> Vec<SettingChange> {
    let mut changes = Vec::new();
    for descriptor in schema().settings {
        if !setting_values_equal(old, new, &descriptor.key) {
            let old_value = extract_setting_value(old, &descriptor.key)
                .unwrap_or_else(|| descriptor.default_value.clone());
            let new_value = extract_setting_value(new, &descriptor.key)
                .unwrap_or_else(|| descriptor.default_value.clone());

            changes.push(SettingChange {
                key: descriptor.key,
                old_value,
                new_value,
                requires_restart: descriptor.requires_restart,
                apply_scope: descriptor.apply_scope,
                security_impact: descriptor.security_impact,
            });
        }
    }
    changes
}

/// Lists the keys with an elevated security impact whose value in `settings`
/// is not the safe built-in default, sorted by key. Key names only.
///
/// # Examples
///
/// ```
/// use ourio_settings_adapter::{OurioSettings, elevated_keys_off_default};
///
/// let mut settings = OurioSettings::default();
/// assert!(elevated_keys_off_default(&settings).is_empty());
///
/// settings.terminal.ourio.zellij.osc52_read = true;
/// settings.terminal.ourio.ui.sidebar_width_px = 300; // not an elevated key
/// assert_eq!(
///     elevated_keys_off_default(&settings),
///     vec!["terminal.ourio.zellij.osc52_read".to_owned()]
/// );
/// ```
#[must_use]
pub fn elevated_keys_off_default(settings: &OurioSettings) -> Vec<String> {
    diff_settings(&OurioSettings::default(), settings)
        .into_iter()
        .filter(|change| change.security_impact == SecurityImpact::Elevated)
        .map(|change| change.key)
        .collect()
}

pub(crate) fn render_redacted_toml(
    settings: &OurioSettings,
) -> Result<String, SettingsError> {
    let mut safe_merged = settings.clone();
    redact_settings_for_render(&mut safe_merged);
    Ok(toml::to_string_pretty(&safe_merged)?)
}

fn redact_settings_for_render(settings: &mut OurioSettings) {
    let cfg = &mut settings.terminal.ourio;
    cfg.atuin.sync_token = None;
    cfg.atuin.sync_address = cfg.atuin.sync_address.as_deref().map(redact_personal_paths);
    cfg.stack.shell = cfg.stack.shell.as_deref().map(redact_personal_paths);
    cfg.zellij.default_layout = redact_personal_paths(&cfg.zellij.default_layout);
    cfg.ui.enabled_widgets = cfg
        .ui
        .enabled_widgets
        .iter()
        .map(|w| redact_personal_paths(w))
        .collect();
}

/// Strictly parses `patch_toml` and runs [`preview`] against `current` without
/// mutating `current` or writing to disk.
///
/// # Errors
///
/// Returns [`SettingsError::Parse`], [`SettingsError::Validation`], or
/// [`SettingsError::Render`].
///
/// # Examples
///
/// ```
/// use ourio_settings_adapter::{OurioSettings, preview_toml};
///
/// let current = OurioSettings::default();
/// let res = preview_toml(&current, "[terminal.ourio.ui]\nsidebar_width_px = 320\n")
///     .expect("valid preview");
/// assert_eq!(res.changes.len(), 1);
/// ```
pub fn preview_toml(
    current: &OurioSettings,
    patch_toml: &str,
) -> Result<PreviewResult, SettingsError> {
    let patch = parse_patch_toml(patch_toml)?;
    preview(current, &patch)
}
