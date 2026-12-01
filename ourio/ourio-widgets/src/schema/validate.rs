//! Strict validation for `[terminal.ourio.widgets]` configuration.

use std::collections::BTreeSet;

use crate::command::{AllowedCommand, CommandAllowlist};
use crate::config::{
    BUILTIN_WIDGET_IDS, MAX_COMMAND_TIMEOUT_MS, MAX_CUSTOM_OUTPUT_BYTES, MAX_CUSTOM_REFRESH_SECS,
    MAX_CUSTOM_TIMEOUT_MS, MAX_CUSTOM_WIDGET_ARGS, MAX_CUSTOM_WIDGETS_LIMIT,
    MAX_FALLBACK_OUTPUT_BYTES, MIN_COMMAND_TIMEOUT_MS, MIN_CUSTOM_REFRESH_SECS, MIN_OUTPUT_BYTES,
    WidgetsConfig,
};
use crate::error::{ConfigDiagnostic, DiagnosticSeverity, WidgetError};
use crate::sanitize::{is_valid_theme_token, is_valid_widget_id, sanitize_display_text};

fn push_err(errors: &mut Vec<ConfigDiagnostic>, code: &str, key: &str, message: impl Into<String>) {
    errors.push(ConfigDiagnostic {
        code: code.to_owned(),
        key: key.to_owned(),
        severity: DiagnosticSeverity::Error,
        message: message.into(),
    });
}

fn push_warn(
    warnings: &mut Vec<ConfigDiagnostic>,
    code: &str,
    key: &str,
    message: impl Into<String>,
) {
    warnings.push(ConfigDiagnostic {
        code: code.to_owned(),
        key: key.to_owned(),
        severity: DiagnosticSeverity::Warning,
        message: message.into(),
    });
}

fn validate_theme_tokens(cfg: &WidgetsConfig, errors: &mut Vec<ConfigDiagnostic>) {
    let pairs = [
        (
            "terminal.ourio.widgets.theme.surface_bg",
            &cfg.theme.surface_bg,
        ),
        (
            "terminal.ourio.widgets.theme.surface_fg",
            &cfg.theme.surface_fg,
        ),
        ("terminal.ourio.widgets.theme.accent", &cfg.theme.accent),
        ("terminal.ourio.widgets.theme.warning", &cfg.theme.warning),
        ("terminal.ourio.widgets.theme.critical", &cfg.theme.critical),
        ("terminal.ourio.widgets.theme.muted", &cfg.theme.muted),
        ("terminal.ourio.widgets.theme.border", &cfg.theme.border),
    ];
    for (key, token) in pairs {
        if !is_valid_theme_token(token) {
            push_err(
                errors,
                "invalid_theme_token",
                key,
                "theme token must match [a-z][a-z0-9._-]* without '..'",
            );
        }
    }
}

fn validate_command_overrides(
    cfg: &WidgetsConfig,
    errors: &mut Vec<ConfigDiagnostic>,
    warnings: &mut Vec<ConfigDiagnostic>,
) -> CommandAllowlist {
    if !(MIN_COMMAND_TIMEOUT_MS..=MAX_COMMAND_TIMEOUT_MS).contains(&cfg.commands.timeout_ms) {
        push_err(
            errors,
            "invalid_command_timeout",
            "terminal.ourio.widgets.commands.timeout_ms",
            format!(
                "timeout_ms must be between {MIN_COMMAND_TIMEOUT_MS} and {MAX_COMMAND_TIMEOUT_MS}"
            ),
        );
    }
    if !(MIN_OUTPUT_BYTES..=MAX_FALLBACK_OUTPUT_BYTES).contains(&cfg.commands.max_output_bytes) {
        push_err(
            errors,
            "invalid_command_output_limit",
            "terminal.ourio.widgets.commands.max_output_bytes",
            format!(
                "max_output_bytes must be between {MIN_OUTPUT_BYTES} and {MAX_FALLBACK_OUTPUT_BYTES}"
            ),
        );
    }

    let named_overrides = [
        (
            "terminal.ourio.widgets.commands.playerctl",
            &cfg.commands.playerctl,
        ),
        ("terminal.ourio.widgets.commands.wpctl", &cfg.commands.wpctl),
        (
            "terminal.ourio.widgets.commands.bluetoothctl",
            &cfg.commands.bluetoothctl,
        ),
        ("terminal.ourio.widgets.commands.nmcli", &cfg.commands.nmcli),
        (
            "terminal.ourio.widgets.commands.upower",
            &cfg.commands.upower,
        ),
        (
            "terminal.ourio.widgets.commands.brightnessctl",
            &cfg.commands.brightnessctl,
        ),
    ];

    for (key, opt) in named_overrides {
        if let Some(program) = opt {
            let probe = CommandAllowlist::from_programs([program.as_str()]);
            if AllowedCommand::new(&probe, program.as_str(), std::iter::empty::<&str>()).is_err() {
                push_err(
                    errors,
                    "invalid_command_override",
                    key,
                    "command override must be a bare name or absolute path and never a shell wrapper",
                );
            } else {
                push_warn(
                    warnings,
                    "elevated_command_override",
                    key,
                    "command override replaces a default fallback executable; verify binary integrity",
                );
            }
        }
    }

    // Custom widgets only inherit explicitly configured extra_allowed_programs,
    // never DEFAULT_ALLOWED_PROGRAMS or built-in overrides.
    let mut custom_allowlist = CommandAllowlist::from_programs(std::iter::empty::<&str>());
    for extra in &cfg.commands.extra_allowed_programs {
        let probe = CommandAllowlist::from_programs([extra.as_str()]);
        if AllowedCommand::new(&probe, extra.as_str(), std::iter::empty::<&str>()).is_err() {
            push_err(
                errors,
                "invalid_extra_allowed_program",
                "terminal.ourio.widgets.commands.extra_allowed_programs",
                "extra allowed program must be a safe bare name or absolute path, never a shell wrapper",
            );
        } else {
            custom_allowlist = custom_allowlist.with_allowed_program(extra.clone());
        }
    }

    if !cfg.commands.extra_allowed_programs.is_empty() {
        push_warn(
            warnings,
            "extra_allowed_programs_configured",
            "terminal.ourio.widgets.commands.extra_allowed_programs",
            "extra_allowed_programs grants custom widgets permission to invoke listed executables",
        );
    }

    custom_allowlist
}

fn validate_custom_widgets(
    cfg: &WidgetsConfig,
    custom_allowlist: &CommandAllowlist,
    errors: &mut Vec<ConfigDiagnostic>,
    warnings: &mut Vec<ConfigDiagnostic>,
) -> BTreeSet<String> {
    if cfg.max_custom_widgets > MAX_CUSTOM_WIDGETS_LIMIT {
        push_err(
            errors,
            "max_custom_widgets_exceeded",
            "terminal.ourio.widgets.max_custom_widgets",
            format!("max_custom_widgets must not exceed {MAX_CUSTOM_WIDGETS_LIMIT}"),
        );
    }
    if cfg.custom_widgets.len() > cfg.max_custom_widgets {
        push_err(
            errors,
            "too_many_custom_widgets",
            "terminal.ourio.widgets.custom_widgets",
            format!(
                "custom_widgets count ({}) exceeds max_custom_widgets ({})",
                cfg.custom_widgets.len(),
                cfg.max_custom_widgets
            ),
        );
    }

    if !cfg.custom_widgets.is_empty() {
        push_warn(
            warnings,
            "custom_widgets_enabled",
            "terminal.ourio.widgets.custom_widgets",
            "custom command widgets execute external allowlisted binaries when the session is unlocked",
        );
    }

    let mut custom_ids = BTreeSet::new();
    for custom in &cfg.custom_widgets {
        if !is_valid_widget_id(&custom.id) {
            push_err(
                errors,
                "invalid_custom_widget_id",
                "terminal.ourio.widgets.custom_widgets",
                "custom widget id must match [A-Za-z0-9][A-Za-z0-9._-]* without '..'",
            );
        } else if BUILTIN_WIDGET_IDS.contains(&custom.id.as_str()) {
            push_err(
                errors,
                "custom_widget_id_collision",
                "terminal.ourio.widgets.custom_widgets",
                "custom widget id collides with a built-in widget id",
            );
        } else if !custom_ids.insert(custom.id.clone()) {
            push_err(
                errors,
                "duplicate_custom_widget_id",
                "terminal.ourio.widgets.custom_widgets",
                "duplicate custom widget id",
            );
        }

        if sanitize_display_text(&custom.label, 64).is_empty() {
            push_err(
                errors,
                "empty_custom_widget_label",
                "terminal.ourio.widgets.custom_widgets",
                "custom widget label must contain visible characters after sanitization",
            );
        }

        if custom.args.len() > MAX_CUSTOM_WIDGET_ARGS {
            push_err(
                errors,
                "custom_widget_too_many_args",
                "terminal.ourio.widgets.custom_widgets",
                format!("custom widget args must not exceed {MAX_CUSTOM_WIDGET_ARGS}"),
            );
        }

        if AllowedCommand::new(
            custom_allowlist,
            custom.program.as_str(),
            custom.args.iter().map(String::as_str),
        )
        .is_err()
        {
            push_err(
                errors,
                "custom_widget_command_rejected",
                "terminal.ourio.widgets.custom_widgets",
                "custom widget program must be explicitly listed in commands.extra_allowed_programs and free of shell wrappers or control characters",
            );
        }

        if !(MIN_CUSTOM_REFRESH_SECS..=MAX_CUSTOM_REFRESH_SECS)
            .contains(&custom.refresh_interval_secs)
        {
            push_err(
                errors,
                "custom_widget_invalid_refresh",
                "terminal.ourio.widgets.custom_widgets",
                format!(
                    "refresh_interval_secs must be between {MIN_CUSTOM_REFRESH_SECS} and {MAX_CUSTOM_REFRESH_SECS}"
                ),
            );
        }

        if !(MIN_COMMAND_TIMEOUT_MS..=MAX_CUSTOM_TIMEOUT_MS).contains(&custom.timeout_ms) {
            push_err(
                errors,
                "custom_widget_invalid_timeout",
                "terminal.ourio.widgets.custom_widgets",
                format!(
                    "custom widget timeout_ms must be between {MIN_COMMAND_TIMEOUT_MS} and {MAX_CUSTOM_TIMEOUT_MS}"
                ),
            );
        }

        if !(MIN_OUTPUT_BYTES..=MAX_CUSTOM_OUTPUT_BYTES).contains(&custom.max_output_bytes) {
            push_err(
                errors,
                "custom_widget_invalid_output_limit",
                "terminal.ourio.widgets.custom_widgets",
                format!(
                    "custom widget max_output_bytes must be between {MIN_OUTPUT_BYTES} and {MAX_CUSTOM_OUTPUT_BYTES}"
                ),
            );
        }

        if let Some(token) = &custom.theme_token
            && !is_valid_theme_token(token)
        {
            push_err(
                errors,
                "invalid_theme_token",
                "terminal.ourio.widgets.custom_widgets",
                "custom widget theme_token must match [a-z][a-z0-9._-]* without '..'",
            );
        }
    }

    custom_ids
}

/// Strictly validates a [`WidgetsConfig`] against layout, theme, command-override,
/// and custom-widget safety rules.
///
/// Returns non-blocking [`DiagnosticSeverity::Warning`] notices when elevated
/// command overrides, `extra_allowed_programs`, or `custom_widgets` are configured.
///
/// # Errors
///
/// Returns [`WidgetError::ConfigValidation`] containing all blocking diagnostics if
/// any rule is violated.
///
/// # Examples
///
/// ```
/// use ourio_widgets::{WidgetsConfig, validate_widgets_config};
///
/// let warnings = validate_widgets_config(&WidgetsConfig::default())?;
/// assert!(warnings.is_empty());
/// # Ok::<(), ourio_widgets::WidgetError>(())
/// ```
pub fn validate_widgets_config(cfg: &WidgetsConfig) -> Result<Vec<ConfigDiagnostic>, WidgetError> {
    let mut errors = Vec::new();
    let mut warnings = Vec::new();
    validate_theme_tokens(cfg, &mut errors);
    let custom_allowlist = validate_command_overrides(cfg, &mut errors, &mut warnings);
    let custom_ids = validate_custom_widgets(cfg, &custom_allowlist, &mut errors, &mut warnings);

    let mut seen_layout = BTreeSet::new();
    for slot in &cfg.layout {
        if !is_valid_widget_id(&slot.id) {
            push_err(
                &mut errors,
                "invalid_widget_id",
                "terminal.ourio.widgets.layout",
                "layout widget id must match [A-Za-z0-9][A-Za-z0-9._-]* without '..'",
            );
            continue;
        }
        if !seen_layout.insert(slot.id.clone()) {
            push_err(
                &mut errors,
                "duplicate_layout_widget",
                "terminal.ourio.widgets.layout",
                "duplicate widget id in layout",
            );
        }
        let known = BUILTIN_WIDGET_IDS.contains(&slot.id.as_str()) || custom_ids.contains(&slot.id);
        if !known {
            push_err(
                &mut errors,
                "unknown_layout_widget",
                "terminal.ourio.widgets.layout",
                "layout references an unknown widget id",
            );
        }
        if let Some(token) = &slot.theme_token
            && !is_valid_theme_token(token)
        {
            push_err(
                &mut errors,
                "invalid_theme_token",
                "terminal.ourio.widgets.layout",
                "layout theme_token must match [a-z][a-z0-9._-]* without '..'",
            );
        }
    }

    if !errors.is_empty() {
        tracing::warn!(
            error_count = errors.len(),
            "widget configuration validation failed"
        );
        return Err(WidgetError::ConfigValidation(errors));
    }

    Ok(warnings)
}
