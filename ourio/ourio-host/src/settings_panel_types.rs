//! Public types and error formatting for [`crate::settings_panel::SettingsPanelState`].

use ourio_settings_adapter::{
    ApplyScope, BREADCRUMB_ATUIN, BREADCRUMB_AUTOMATION, BREADCRUMB_LINKS,
    BREADCRUMB_OUROWARDEN, BREADCRUMB_RECORDING, BREADCRUMB_STACK, BREADCRUMB_UI,
    BREADCRUMB_ZELLIJ, DiagnosticSeverity, SecurityImpact, SettingEditOp, SettingsError,
    ValidationDiagnostic, sanitize_parse_error,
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
