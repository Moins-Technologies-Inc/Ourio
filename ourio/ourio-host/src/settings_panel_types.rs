//! Public types and error formatting for [`crate::settings_panel::SettingsPanelState`].

use ourio_settings_adapter::{
    ApplyScope, BREADCRUMB_ATUIN, BREADCRUMB_AUTOMATION, BREADCRUMB_LINKS,
    BREADCRUMB_OUROWARDEN, BREADCRUMB_RECORDING, BREADCRUMB_STACK, BREADCRUMB_UI,
    BREADCRUMB_ZELLIJ, Constraint, DiagnosticSeverity, SecurityImpact, SettingDescriptor,
    SettingEditOp, SettingsError, ValidationDiagnostic, ValueType,
    format_setting_value_text, is_forbidden_file_setting, redact_personal_paths,
    sanitize_parse_error,
};

pub(crate) const READ_ONLY_CREDENTIAL_MSG: &str = "Read-only: credentials cannot be stored in settings.toml; use Secret Service / Bitwarden.";
pub(crate) const EXTERNAL_RELOAD_DIRTY_BANNER: &str =
    "External settings.toml change detected; staged edits preserved";

/// Metadata for one of the 8 top-level Ourio settings sections.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SectionTab {
    /// Short lowercase section identifier (for example `"ui"`).
    pub id: &'static str,
    /// Human-readable tab label (for example `"UI"`).
    pub label: &'static str,
    /// Exact schema breadcrumb string for matching descriptors.
    pub breadcrumb: &'static str,
}

/// All 8 settings sections in canonical display order.
pub const SECTIONS: [SectionTab; 8] = [
    SectionTab {
        id: "stack",
        label: "Stack",
        breadcrumb: BREADCRUMB_STACK,
    },
    SectionTab {
        id: "ui",
        label: "UI",
        breadcrumb: BREADCRUMB_UI,
    },
    SectionTab {
        id: "zellij",
        label: "Zellij",
        breadcrumb: BREADCRUMB_ZELLIJ,
    },
    SectionTab {
        id: "atuin",
        label: "Atuin",
        breadcrumb: BREADCRUMB_ATUIN,
    },
    SectionTab {
        id: "automation",
        label: "Automation",
        breadcrumb: BREADCRUMB_AUTOMATION,
    },
    SectionTab {
        id: "ourowarden",
        label: "OuroWarden",
        breadcrumb: BREADCRUMB_OUROWARDEN,
    },
    SectionTab {
        id: "recording",
        label: "Recording",
        breadcrumb: BREADCRUMB_RECORDING,
    },
    SectionTab {
        id: "links",
        label: "Links",
        breadcrumb: BREADCRUMB_LINKS,
    },
];

/// Explicit modal input mode of [`crate::settings_panel::SettingsPanelState`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanelInputMode {
    /// Navigating sections and keys (`Tab`, `Up`/`Down`/`j`/`k`, `/`, `Enter`, `r`, `Ctrl+S`, `o`, `Esc`).
    Browse,
    /// Editing the live filter query (`/` to enter; `Enter`/`Esc` to return to `Browse`).
    FilterInput,
    /// Editing a non-boolean/non-enum value inline (`Enter` validates/stages, `Esc` cancels).
    InlineValueEdit,
    /// Explicit confirmation modal before committing elevated or `SecurityNotice` changes (`OD-S5 A`).
    ConfirmElevated,
}

/// Renderer-agnostic logical key input routed into [`crate::settings_panel::SettingsPanelState`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanelKey {
    /// Advance to the next section tab (`Tab`).
    Tab,
    /// Move to the previous section tab (`Shift+Tab`).
    BackTab,
    /// Move selection up one row.
    Up,
    /// Move selection down one row.
    Down,
    /// Jump selection up by a page.
    PageUp,
    /// Jump selection down by a page.
    PageDown,
    /// Jump selection to the first visible row.
    Home,
    /// Jump selection to the last visible row.
    End,
    /// Confirm / toggle / cycle / open inline editor (`Enter`).
    Enter,
    /// Cancel inline edit / confirmation or close panel (`Esc`).
    Escape,
    /// Delete character in text modes, or stage unset in `Browse`.
    Backspace,
    /// Commit staged edits (`Ctrl+S`).
    CtrlS,
    /// Printable character input.
    Char(char),
}

/// Confirmation details displayed when [`PanelInputMode::ConfirmElevated`] is active.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ElevatedConfirmPrompt {
    /// Elevated setting keys moving off their safe defaults.
    pub keys: Vec<String>,
    /// Newly introduced `SecurityNotice` diagnostics (for example `atuin.update_check = true`).
    pub notices: Vec<ValidationDiagnostic>,
}

/// Immutable view of a single visible setting row for rendering and accessibility.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingsRowView {
    /// Canonical key path (for example `terminal.ourio.ui.sidebar_width_px`).
    pub key: String,
    /// Short key suffix after `terminal.ourio.` (for example `ui.sidebar_width_px`).
    pub short_key: String,
    /// Human-readable section label.
    pub section_label: &'static str,
    /// Human-readable setting description.
    pub description: String,
    /// Effective display value (with staged edit applied, sensitive values redacted).
    pub display_value: String,
    /// Built-in default value text (redacted if sensitive).
    pub default_display: String,
    /// When changes to this setting take effect.
    pub apply_scope: ApplyScope,
    /// Security impact classification.
    pub security_impact: SecurityImpact,
    /// Whether this setting holds sensitive material.
    pub is_sensitive: bool,
    /// Whether this setting is read-only in the panel (`atuin.sync_token`).
    pub is_read_only: bool,
    /// Whether this setting currently has a staged edit.
    pub is_dirty: bool,
    /// Whether this row is currently selected.
    pub is_selected: bool,
}

/// Rich metadata and plain-English explanation for the currently selected setting row.
///
/// Returned by [`crate::settings_panel::SettingsPanelState::selected_detail`].
/// Sensitive values and personal home paths are always redacted.
///
/// # Examples
///
/// ```
/// use ourio_host::settings_panel::SettingsPanelState;
/// use ourio_settings_adapter::OurioSettings;
///
/// let settings = OurioSettings::default();
/// let mut panel = SettingsPanelState::new(&settings);
/// panel.open(&settings);
/// let detail = panel.selected_detail().expect("selected setting detail");
/// assert!(detail.full_key.starts_with("terminal.ourio."));
/// assert!(!detail.description.is_empty());
/// assert!(!detail.allowed_values.is_empty());
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PanelSettingDetail {
    /// Canonical dot-separated setting key (for example `terminal.ourio.ui.sidebar_width_px`).
    pub full_key: String,
    /// Human-readable section label (for example `"UI"`).
    pub section_label: &'static str,
    /// Plain-English description from [`SettingDescriptor::description`].
    pub description: String,
    /// Effective display value (`"<redacted>"` for sensitive or read-only credential keys).
    pub current_value: String,
    /// Built-in default value text (`"<redacted>"` for sensitive or read-only credential keys).
    pub default_value: String,
    /// Human-readable summary of allowed values or constraints.
    pub allowed_values: String,
    /// Plain-English explanation of when changes take effect.
    pub apply_scope_text: &'static str,
    /// Optional security or read-only storage note.
    pub security_note: Option<&'static str>,
    /// Whether this setting currently has a staged edit.
    pub is_dirty: bool,
    /// Optional summary of the staged edit (redacted for sensitive keys and home paths).
    pub staged_summary: Option<String>,
}

/// Outcome returned from [`crate::settings_panel::SettingsPanelState::handle_key`]
/// or [`crate::settings_panel::SettingsPanelState::handle_ime_commit`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PanelOutcome {
    /// Panel is closed; caller should not consume the event.
    Ignored,
    /// Event was handled inside the panel.
    Consumed,
    /// User requested saving staged edits through `SettingsStore::apply_batch`.
    CommitRequested {
        /// Ordered batch of staged edits.
        ops: Vec<SettingEditOp>,
        /// `true` once the user has explicitly confirmed `ConfirmElevated`.
        confirm_elevated: bool,
    },
    /// Panel has already closed; caller should open Rio's `config.toml` editor.
    OpenRioConfigEditor,
    /// Panel was closed (discarding any unsaved staged edits).
    Closed,
}

pub(crate) fn section_label_for_breadcrumb(breadcrumb: &str) -> &'static str {
    SECTIONS
        .iter()
        .find(|s| s.breadcrumb == breadcrumb)
        .map_or("Other", |s| s.label)
}

pub(crate) const fn apply_scope_text(scope: ApplyScope) -> &'static str {
    match scope {
        ApplyScope::Live => "Applies immediately to running windows",
        ApplyScope::NextWindow => "Applies to newly opened windows",
        ApplyScope::NextSession => "Applies on next Ourio session",
    }
}

pub(crate) fn format_allowed_values(
    desc: &SettingDescriptor,
    is_read_only: bool,
) -> String {
    if is_read_only {
        return "read-only (never stored in settings.toml)".to_owned();
    }
    match (&desc.constraint, &desc.value_type) {
        (Constraint::IntRange { min, max }, _) => format!("{min}..{max}"),
        (Constraint::OneOf(variants), _) if !variants.is_empty() => variants.join(" | "),
        (_, ValueType::Enum(variants)) if !variants.is_empty() => variants.join(" | "),
        (_, ValueType::Bool) => "true | false".to_owned(),
        (_, ValueType::StringList) => "comma-separated list".to_owned(),
        (Constraint::IdentifierPattern, ValueType::OptionalString) => {
            "identifier [A-Za-z0-9._-] (unset to clear)".to_owned()
        }
        (Constraint::IdentifierPattern, _) => "identifier [A-Za-z0-9._-]".to_owned(),
        (_, ValueType::Integer) => "integer".to_owned(),
        (_, ValueType::OptionalString) => "non-empty string (unset to clear)".to_owned(),
        (_, ValueType::String) | (_, ValueType::Enum(_)) => "string".to_owned(),
    }
}

pub(crate) const fn security_note_for(
    desc: &SettingDescriptor,
    is_read_only: bool,
) -> Option<&'static str> {
    if is_read_only {
        Some("Never stored in settings.toml; configure via your shell/keyring.")
    } else if matches!(desc.security_impact, SecurityImpact::Elevated) {
        Some(
            "Elevated security impact — requires explicit confirmation to change off safe default.",
        )
    } else {
        None
    }
}

pub(crate) fn format_staged_summary(
    desc: &SettingDescriptor,
    is_read_only: bool,
    op: &SettingEditOp,
) -> String {
    match op {
        SettingEditOp::Set { raw_value, .. } => {
            if desc.sensitive || is_read_only {
                "staged: <redacted>".to_owned()
            } else if matches!(desc.value_type, ValueType::StringList)
                && raw_value.is_empty()
            {
                "staged: []".to_owned()
            } else {
                format!("staged: {}", redact_personal_paths(raw_value))
            }
        }
        SettingEditOp::Unset { .. } => "staged: unset (revert to default)".to_owned(),
    }
}

pub(crate) fn build_setting_detail(
    desc: &SettingDescriptor,
    current_value: String,
    staged_op: Option<&SettingEditOp>,
) -> PanelSettingDetail {
    let is_read_only = is_forbidden_file_setting(&desc.key);
    let default_value = if desc.sensitive || is_read_only {
        "<redacted>".to_owned()
    } else {
        format_setting_value_text(&desc.default_value)
    };
    let is_dirty = staged_op.is_some();
    let staged_summary =
        staged_op.map(|op| format_staged_summary(desc, is_read_only, op));

    PanelSettingDetail {
        full_key: desc.key.clone(),
        section_label: section_label_for_breadcrumb(&desc.breadcrumb),
        description: desc.description.clone(),
        current_value,
        default_value,
        allowed_values: format_allowed_values(desc, is_read_only),
        apply_scope_text: apply_scope_text(desc.apply_scope),
        security_note: security_note_for(desc, is_read_only),
        is_dirty,
        staged_summary,
    }
}

pub(crate) fn format_panel_error(err: &SettingsError) -> String {
    match err {
        SettingsError::CredentialStorageForbidden => READ_ONLY_CREDENTIAL_MSG.to_owned(),
        SettingsError::UnsafePath => {
            "Refusing symlinked or non-regular Ourio settings path.".to_owned()
        }
        SettingsError::OwnerOrMode => {
            "Refusing Ourio settings path: wrong owner, or directory writable by others."
                .to_owned()
        }
        SettingsError::TooLarge => {
            "Ourio settings file exceeds 256 KiB size limit.".to_owned()
        }
        SettingsError::InvalidValue { key, reason } => format!("{key}: {reason}"),
        SettingsError::Validation(diags) => {
            let chosen = diags
                .iter()
                .find(|d| d.severity == DiagnosticSeverity::Error)
                .or_else(|| diags.first());
            if let Some(diag) = chosen {
                format!("{}: {} ({})", diag.key, diag.code, diag.message)
            } else {
                "Settings validation failed.".to_owned()
            }
        }
        _ => sanitize_parse_error(err),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validation_error_prioritizes_blocking_error_over_leading_warning_or_notice() {
        let err = SettingsError::Validation(vec![
            ValidationDiagnostic::warning(
                "redundant_flag",
                "terminal.ourio.ui.animations",
                "non-blocking warning",
            ),
            ValidationDiagnostic::security_notice(
                "elevated_notice",
                "terminal.ourio.atuin.update_check",
                "non-blocking notice",
            ),
            ValidationDiagnostic::error(
                "invalid_range",
                "terminal.ourio.ui.sidebar_width_px",
                "blocking error",
            ),
        ]);
        let msg = format_panel_error(&err);
        assert!(msg.contains("terminal.ourio.ui.sidebar_width_px"));
        assert!(msg.contains("invalid_range"));
        assert!(msg.contains("blocking error"));
        assert!(!msg.contains("non-blocking warning"));

        // Falls back to first diagnostic when no Error-severity entry exists.
        let warn_only = SettingsError::Validation(vec![ValidationDiagnostic::warning(
            "redundant_flag",
            "terminal.ourio.ui.animations",
            "non-blocking warning",
        )]);
        assert!(format_panel_error(&warn_only).contains("redundant_flag"));

        // Empty diagnostic list produces generic fallback.
        assert_eq!(
            format_panel_error(&SettingsError::Validation(Vec::new())),
            "Settings validation failed."
        );
    }
}
