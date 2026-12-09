//! Validation rules, numeric range checks, and cross-field conflict detection.

use crate::error::{DiagnosticSeverity, SettingsError, ValidationDiagnostic};
use crate::model::{OurioSettings, WidgetsPolicy, parse_settings_toml};

const MIN_SIDEBAR_WIDTH_PX: u16 = 120;
const MAX_SIDEBAR_WIDTH_PX: u16 = 640;
const MIN_AUTOMATION_FRAME_BYTES: u32 = 1_024;
const MAX_AUTOMATION_FRAME_BYTES: u32 = 16_777_216;
const MIN_AUTOMATION_TIMEOUT_MS: u64 = 100;
const MAX_AUTOMATION_TIMEOUT_MS: u64 = 300_000;
const MIN_AUTOMATION_CONNECTIONS: u16 = 1;
const MAX_AUTOMATION_CONNECTIONS: u16 = 256;
const MIN_LINKS_MAX_URI_BYTES: u32 = 256;
const MAX_LINKS_MAX_URI_BYTES: u32 = 65_536;

/// Validates a complete [`OurioSettings`] configuration against all range, format,
/// cross-field conflict, and security policy rules.
///
/// Returns non-blocking warnings and elevated security notices on success.
///
/// # Errors
///
/// Returns [`SettingsError::Validation`] if any diagnostic has
/// [`DiagnosticSeverity::Error`].
///
/// # Examples
///
/// ```
/// use ourio_settings_adapter::{OurioSettings, validate};
///
/// let diagnostics = validate(&OurioSettings::default()).expect("defaults are valid");
/// assert!(diagnostics.is_empty());
/// ```
pub fn validate(
    settings: &OurioSettings,
) -> Result<Vec<ValidationDiagnostic>, SettingsError> {
    let mut diagnostics = Vec::new();
    let cfg = &settings.terminal.ourio;

    validate_stack(cfg, &mut diagnostics);
    validate_ui(cfg, &mut diagnostics);
    validate_zellij(cfg, &mut diagnostics);
    validate_atuin(cfg, &mut diagnostics);
    validate_automation_and_integrations(cfg, &mut diagnostics);

    let has_errors = diagnostics
        .iter()
        .any(|d| d.severity == DiagnosticSeverity::Error);

    tracing::debug!(
        diagnostic_count = diagnostics.len(),
        has_errors,
        "completed ourio settings validation"
    );

    if has_errors {
        Err(SettingsError::Validation(diagnostics))
    } else {
        Ok(diagnostics)
    }
}

/// Strictly parses and validates a TOML settings document in one step.
///
/// # Errors
///
/// Returns [`SettingsError::Parse`] on syntax/schema mismatch or
/// [`SettingsError::Validation`] if validation fails.
///
/// # Examples
///
/// ```
/// use ourio_settings_adapter::validate_toml;
///
/// let (settings, diags) = validate_toml("[terminal.ourio.ui]\nsidebar_width_px = 280\n")
///     .expect("valid settings");
/// assert_eq!(settings.terminal.ourio.ui.sidebar_width_px, 280);
/// assert!(diags.is_empty());
/// ```
pub fn validate_toml(
    input: &str,
) -> Result<(OurioSettings, Vec<ValidationDiagnostic>), SettingsError> {
    let settings = parse_settings_toml(input)?;
    let diagnostics = validate(&settings)?;
    Ok((settings, diagnostics))
}

fn validate_stack(
    cfg: &crate::model::OurioNamespace,
    diagnostics: &mut Vec<ValidationDiagnostic>,
) {
    if !cfg.stack.plain_escape_hatch {
        // E616: the key is kept for compatibility and changes nothing.
        diagnostics.push(ValidationDiagnostic::warning(
            "stack_plain_escape_hatch_ignored",
            "terminal.ourio.stack.plain_escape_hatch",
            "plain_escape_hatch = false has no effect: --plain recovery cannot be disabled and is always honoured",
        ));
    }

    if let Some(shell) = cfg.stack.shell.as_deref() {
        if shell.trim().is_empty() {
            diagnostics.push(ValidationDiagnostic::error(
                "stack_shell_empty",
                "terminal.ourio.stack.shell",
                "configured shell must not be empty or whitespace-only",
            ));
        } else if !is_valid_shell(shell) {
            diagnostics.push(ValidationDiagnostic::error(
                "stack_shell_invalid",
                "terminal.ourio.stack.shell",
                "configured shell must be a safe bare executable name or normalized /... or ~/... path without traversal, whitespace, shell metacharacters, or control characters",
            ));
        }
    }
}

fn validate_ui(
    cfg: &crate::model::OurioNamespace,
    diagnostics: &mut Vec<ValidationDiagnostic>,
) {
    if !(MIN_SIDEBAR_WIDTH_PX..=MAX_SIDEBAR_WIDTH_PX).contains(&cfg.ui.sidebar_width_px) {
        diagnostics.push(ValidationDiagnostic::error(
            "ui_sidebar_width_out_of_range",
            "terminal.ourio.ui.sidebar_width_px",
            format!(
                "sidebar_width_px must be within {MIN_SIDEBAR_WIDTH_PX}..={MAX_SIDEBAR_WIDTH_PX}"
            ),
        ));
    }

    if cfg.ui.widgets_policy == WidgetsPolicy::Locked
        && !cfg.ui.enabled_widgets.is_empty()
    {
        diagnostics.push(ValidationDiagnostic::error(
            "widgets_locked_conflict",
            "terminal.ourio.ui.enabled_widgets",
            "enabled_widgets cannot be non-empty while widgets_policy is locked",
        ));
    }

    // Validate IdentifierPattern on enabled_widgets under both Locked and Unlocked policies.
    if cfg
        .ui
        .enabled_widgets
        .iter()
        .any(|widget| !is_valid_identifier(widget))
    {
        diagnostics.push(ValidationDiagnostic::error(
            "ui_invalid_widget_name",
            "terminal.ourio.ui.enabled_widgets",
            "each enabled_widgets entry must start with an ASCII alphanumeric character and use only [A-Za-z0-9._-] without '..'",
        ));
    }

    if cfg.ui.reduced_motion && cfg.ui.animations {
        diagnostics.push(ValidationDiagnostic::warning(
            "reduced_motion_overrides_animations",
            "terminal.ourio.ui.animations",
            "reduced_motion is enabled and will suppress UI animations at runtime",
        ));
    }
}

fn validate_zellij(
    cfg: &crate::model::OurioNamespace,
    diagnostics: &mut Vec<ValidationDiagnostic>,
) {
    if !is_valid_identifier(&cfg.zellij.default_layout) {
        diagnostics.push(ValidationDiagnostic::error(
            "zellij_invalid_layout_name",
            "terminal.ourio.zellij.default_layout",
            "default_layout must start with an ASCII alphanumeric character and use only [A-Za-z0-9._-] without '..'",
        ));
    }

    if cfg.zellij.osc52_read {
        diagnostics.push(ValidationDiagnostic::security_notice(
            "zellij_osc52_read_elevated",
            "terminal.ourio.zellij.osc52_read",
            "allowing OSC 52 clipboard reads grants terminal panes access to clipboard contents",
        ));
    }

    if cfg.zellij.kitty_file_transfer {
        diagnostics.push(ValidationDiagnostic::security_notice(
            "zellij_kitty_file_transfer_elevated",
            "terminal.ourio.zellij.kitty_file_transfer",
            "kitty_file_transfer permits file transfer sequences from terminal panes",
        ));
    }

    if cfg.zellij.dcs_passthrough {
        diagnostics.push(ValidationDiagnostic::security_notice(
            "zellij_dcs_passthrough_elevated",
            "terminal.ourio.zellij.dcs_passthrough",
            "dcs_passthrough forwards raw DCS sequences through the multiplexer",
        ));
    }

    if cfg.zellij.csi_passthrough {
        diagnostics.push(ValidationDiagnostic::security_notice(
            "zellij_csi_passthrough_elevated",
            "terminal.ourio.zellij.csi_passthrough",
            "csi_passthrough forwards raw CSI sequences through the multiplexer",
        ));
    }

    if cfg.zellij.native_plugin_bridge {
        diagnostics.push(ValidationDiagnostic::security_notice(
            "zellij_native_plugin_bridge_elevated",
            "terminal.ourio.zellij.native_plugin_bridge",
            "native_plugin_bridge enables opt-in ourio.ui.v1 Zellij plugin IPC",
        ));
    }
}

fn validate_atuin(
    cfg: &crate::model::OurioNamespace,
    diagnostics: &mut Vec<ValidationDiagnostic>,
) {
    if let Some(token) = cfg.atuin.sync_token.as_deref()
        && !is_valid_non_whitespace_token(token)
    {
        diagnostics.push(ValidationDiagnostic::error(
            "atuin_sync_token_invalid",
            "terminal.ourio.atuin.sync_token",
            "atuin.sync_token must be non-empty and must not contain whitespace, control, or bidi characters",
        ));
    }

    if let Some(addr) = cfg.atuin.sync_address.as_deref()
        && !is_valid_non_whitespace_token(addr)
    {
        diagnostics.push(ValidationDiagnostic::error(
            "atuin_sync_address_invalid",
            "terminal.ourio.atuin.sync_address",
            "atuin.sync_address must be non-empty and must not contain whitespace, control, or bidi characters",
        ));
    }

    if cfg.atuin.local_only_lock {
        if cfg.atuin.auto_sync {
            diagnostics.push(ValidationDiagnostic::error(
                "atuin_local_only_conflict",
                "terminal.ourio.atuin.auto_sync",
                "atuin.auto_sync cannot be enabled while atuin.local_only_lock is active",
            ));
        }
        if cfg.atuin.sync_token.is_some() {
            diagnostics.push(ValidationDiagnostic::warning(
                "atuin_sync_token_unused_under_local_only",
                "terminal.ourio.atuin.sync_token",
                "atuin.sync_token is configured but ignored while atuin.local_only_lock is true",
            ));
        }
        if cfg.atuin.sync_address.is_some() {
            diagnostics.push(ValidationDiagnostic::warning(
                "atuin_sync_address_unused_under_local_only",
                "terminal.ourio.atuin.sync_address",
                "atuin.sync_address is configured but ignored while atuin.local_only_lock is true",
            ));
        }
        if cfg.atuin.output_enabled {
            diagnostics.push(ValidationDiagnostic::warning(
                "atuin_output_enabled_under_local_only",
                "terminal.ourio.atuin.output_enabled",
                "atuin.output_enabled captures command output locally while atuin.local_only_lock is true",
            ));
        }
        if cfg.atuin.threads_enabled {
            diagnostics.push(ValidationDiagnostic::warning(
                "atuin_threads_enabled_under_local_only",
                "terminal.ourio.atuin.threads_enabled",
                "atuin.threads_enabled is enabled while atuin.local_only_lock is true",
            ));
        }
    } else {
        diagnostics.push(ValidationDiagnostic::security_notice(
            "atuin_local_only_unlocked",
            "terminal.ourio.atuin.local_only_lock",
            "disabling atuin.local_only_lock permits remote shell history synchronization",
        ));
        if cfg.atuin.auto_sync {
            diagnostics.push(ValidationDiagnostic::security_notice(
                "atuin_auto_sync_elevated",
                "terminal.ourio.atuin.auto_sync",
                "atuin.auto_sync automatically transmits recorded shell history to a remote server",
            ));
        }
    }

    if cfg.atuin.update_check {
        diagnostics.push(ValidationDiagnostic::security_notice(
            "atuin_update_check_elevated",
            "terminal.ourio.atuin.update_check",
            "atuin.update_check permits outbound network requests to upstream update servers",
        ));
    }

    if !cfg.atuin.secrets_filter {
        diagnostics.push(ValidationDiagnostic::security_notice(
            "atuin_secrets_filter_disabled",
            "terminal.ourio.atuin.secrets_filter",
            "disabling atuin.secrets_filter allows likely credentials to be stored in shell history",
        ));
    }
}

fn validate_automation_and_integrations(
    cfg: &crate::model::OurioNamespace,
    diagnostics: &mut Vec<ValidationDiagnostic>,
) {
    if !(MIN_AUTOMATION_FRAME_BYTES..=MAX_AUTOMATION_FRAME_BYTES)
        .contains(&cfg.automation.max_frame_bytes)
    {
        diagnostics.push(ValidationDiagnostic::error(
            "automation_max_frame_bytes_out_of_range",
            "terminal.ourio.automation.max_frame_bytes",
            format!(
                "max_frame_bytes must be within {MIN_AUTOMATION_FRAME_BYTES}..={MAX_AUTOMATION_FRAME_BYTES}"
            ),
        ));
    }

    if !(MIN_AUTOMATION_TIMEOUT_MS..=MAX_AUTOMATION_TIMEOUT_MS)
        .contains(&cfg.automation.io_timeout_ms)
    {
        diagnostics.push(ValidationDiagnostic::error(
            "automation_io_timeout_out_of_range",
            "terminal.ourio.automation.io_timeout_ms",
            format!(
                "io_timeout_ms must be within {MIN_AUTOMATION_TIMEOUT_MS}..={MAX_AUTOMATION_TIMEOUT_MS}"
            ),
        ));
    }

    if !(MIN_AUTOMATION_CONNECTIONS..=MAX_AUTOMATION_CONNECTIONS)
        .contains(&cfg.automation.max_connections)
    {
        diagnostics.push(ValidationDiagnostic::error(
            "automation_max_connections_out_of_range",
            "terminal.ourio.automation.max_connections",
            format!(
                "max_connections must be within {MIN_AUTOMATION_CONNECTIONS}..={MAX_AUTOMATION_CONNECTIONS}"
            ),
        ));
    }

    if cfg.automation.enabled {
        diagnostics.push(ValidationDiagnostic::security_notice(
            "automation_enabled_elevated",
            "terminal.ourio.automation.enabled",
            "automation.enabled exposes the local automation IPC endpoint",
        ));
    }

    if cfg.automation.allow_control && !cfg.automation.enabled {
        diagnostics.push(ValidationDiagnostic::error(
            "automation_control_requires_enabled",
            "terminal.ourio.automation.allow_control",
            "automation.allow_control cannot be true while automation.enabled is false",
        ));
    } else if cfg.automation.allow_control && cfg.automation.enabled {
        diagnostics.push(ValidationDiagnostic::security_notice(
            "automation_control_elevated",
            "terminal.ourio.automation.allow_control",
            "automation.allow_control permits mutating control commands over IPC",
        ));
    }

    if cfg.ourowarden.ipc_enabled {
        diagnostics.push(ValidationDiagnostic::security_notice(
            "ourowarden_ipc_enabled_elevated",
            "terminal.ourio.ourowarden.ipc_enabled",
            "ourowarden.ipc_enabled exposes the OuroWarden security IPC bridge",
        ));
    }

    if !(MIN_LINKS_MAX_URI_BYTES..=MAX_LINKS_MAX_URI_BYTES)
        .contains(&cfg.links.max_uri_bytes)
    {
        diagnostics.push(ValidationDiagnostic::error(
            "links_max_uri_bytes_out_of_range",
            "terminal.ourio.links.max_uri_bytes",
            format!(
                "max_uri_bytes must be within {MIN_LINKS_MAX_URI_BYTES}..={MAX_LINKS_MAX_URI_BYTES}"
            ),
        ));
    }
}

fn is_bidi_char(ch: char) -> bool {
    matches!(
        ch,
        '\u{061C}' | '\u{200E}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'
    )
}

fn is_valid_non_whitespace_token(value: &str) -> bool {
    !value.is_empty()
        && !value
            .chars()
            .any(|ch| ch.is_whitespace() || ch.is_control() || is_bidi_char(ch))
}

fn is_valid_identifier(name: &str) -> bool {
    let Some(first) = name.bytes().next() else {
        return false;
    };
    first.is_ascii_alphanumeric()
        && !name.contains("..")
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

fn is_safe_shell_segment_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'+')
}

fn is_valid_shell(shell: &str) -> bool {
    if shell.is_empty()
        || shell
            .chars()
            .any(|ch| ch.is_whitespace() || ch.is_control() || is_bidi_char(ch))
        || crate::redact::redact_personal_paths(shell) == "~"
    {
        return false;
    }

    if let Some(rest) = shell.strip_prefix("~/").or_else(|| shell.strip_prefix('/')) {
        if rest.is_empty() {
            return false;
        }
        return rest.split('/').all(|seg| {
            !seg.is_empty()
                && seg != "."
                && seg != ".."
                && seg.bytes().all(is_safe_shell_segment_byte)
        });
    }

    // Bare executable name: no '/', must start with ASCII alphanumeric, no "..".
    let Some(first) = shell.bytes().next() else {
        return false;
    };
    first.is_ascii_alphanumeric()
        && !shell.contains('/')
        && !shell.contains("..")
        && shell.bytes().all(is_safe_shell_segment_byte)
}
