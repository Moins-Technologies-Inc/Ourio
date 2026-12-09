//! Headless Linux-only `ourio settings` CLI (`get`, `set`, `unset`, `explain`,
//! `validate`, `list`).
//!
//! Dispatched in `frontends/rioterm/src/main.rs` before logger, Rio config,
//! winit, GPU, or PTY initialization so it works cleanly in headless shells.

use std::io::{IsTerminal, Write};
use std::path::PathBuf;

use clap::{Args, Subcommand};
use ourio_host::ourio_settings_adapter::{
    explain, format_setting_value_text, redact_personal_paths, redact_setting_value,
    sanitize_parse_error, schema, ApplyScope, DiagnosticSeverity, SecurityImpact,
    SettingValue, SettingsError, SettingsStore, ValidationDiagnostic, WriteOutcome,
};
use serde::Serialize;

use crate::ourio::settings_tui;

const VALID_SECTIONS: [&str; 8] = [
    "stack",
    "ui",
    "zellij",
    "atuin",
    "automation",
    "ourowarden",
    "recording",
    "links",
];

/// Top-level Linux-only Ourio subcommands attached to `Cli`.
#[derive(Subcommand, Debug, Clone, PartialEq, Eq)]
pub enum OurioSubcommand {
    /// Inspect, validate, and edit Ourio live settings (`settings.toml`).
    Settings(SettingsArgs),
}

/// Arguments for `ourio settings`.
#[derive(Args, Debug, Clone, PartialEq, Eq)]
pub struct SettingsArgs {
    /// Settings operation to execute (omit on an interactive terminal to launch the TUI).
    #[command(subcommand)]
    pub command: Option<SettingsCommand>,
}

/// Subcommands under `ourio settings`.
#[derive(Subcommand, Debug, Clone, PartialEq, Eq)]
pub enum SettingsCommand {
    /// Launch the interactive 2-pane terminal settings UI.
    Tui,
    /// Print the effective value of a setting key.
    Get {
        /// Canonical setting key (e.g. `terminal.ourio.ui.sidebar_width_px`).
        key: String,
        /// Emit machine-readable JSON output.
        #[arg(long)]
        json: bool,
    },
    /// Set a setting key in `settings.toml` (comment-preserving, atomic).
    Set {
        /// Canonical setting key.
        key: String,
        /// New value string.
        value: String,
        /// Explicitly confirm elevated security impact or new security notices.
        #[arg(long)]
        confirm_elevated: bool,
        /// Validate and preview changes without modifying `settings.toml`.
        #[arg(long)]
        dry_run: bool,
        /// Emit machine-readable JSON output.
        #[arg(long)]
        json: bool,
    },
    /// Remove a setting key from `settings.toml` so defaults/fallback apply.
    Unset {
        /// Canonical setting key.
        key: String,
        /// Explicitly confirm elevated security impact or new security notices.
        #[arg(long)]
        confirm_elevated: bool,
        /// Validate and preview changes without modifying `settings.toml`.
        #[arg(long)]
        dry_run: bool,
        /// Emit machine-readable JSON output.
        #[arg(long)]
        json: bool,
    },
    /// Explain provenance, winning layer, default, and schema metadata for a key.
    Explain {
        /// Canonical setting key.
        key: String,
        /// Emit machine-readable JSON output.
        #[arg(long)]
        json: bool,
    },
    /// Validate `settings.toml` (or an explicit `--file`).
    Validate {
        /// Explicit TOML file to validate instead of `$XDG_CONFIG_HOME/ourio/settings.toml`.
        #[arg(long, value_name = "PATH")]
        file: Option<PathBuf>,
        /// Emit machine-readable JSON output.
        #[arg(long)]
        json: bool,
    },
    /// List registered Ourio settings and their effective values.
    List {
        /// Filter to a single section (e.g. `stack`, `ui`, `zellij`, `atuin`).
        #[arg(long)]
        section: Option<String>,
        /// Emit machine-readable JSON output.
        #[arg(long)]
        json: bool,
    },
}

/// Runs `ourio settings` against the current user's `$XDG_CONFIG_HOME/ourio`
/// store and returns the process exit code (`0`, `1`, or `2`).
#[must_use]
pub fn run(args: SettingsArgs) -> i32 {
    let env = ourio_stack::LaunchEnv::from_process();
    let dir = ourio_stack::resolve_ourio_config_dir(
        env.xdg_config_home.as_deref(),
        env.home.as_deref(),
    );
    let store = SettingsStore::new(dir);
    let is_tty = std::io::stdin().is_terminal() && std::io::stdout().is_terminal();
    match args.command {
        Some(SettingsCommand::Tui) => {
            let mut stderr = std::io::stderr().lock();
            settings_tui::run_tui(&store, &mut stderr)
        }
        None if is_tty => {
            let mut stderr = std::io::stderr().lock();
            settings_tui::run_tui(&store, &mut stderr)
        }
        other => {
            let mut stdout = std::io::stdout().lock();
            let mut stderr = std::io::stderr().lock();
            execute(
                &store,
                SettingsArgs { command: other },
                &mut stdout,
                &mut stderr,
            )
        }
    }
}

/// Executes `ourio settings` against `store`, writing output to `out` and
/// diagnostics/errors to `err` (non-interactive path).
pub fn execute(
    store: &SettingsStore,
    args: SettingsArgs,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let Some(command) = args.command else {
        let _ = writeln!(
            err,
            "Usage: ourio settings <tui|get|set|unset|explain|validate|list> [OPTIONS]\n\
             Run `ourio settings` in an interactive terminal to launch the settings TUI, \
             or `ourio settings --help` for subcommand details."
        );
        return 2;
    };
    match command {
        SettingsCommand::Tui => {
            let _ = writeln!(
                err,
                "error [settings_tui_requires_tty]: interactive settings TUI requires a terminal (TTY) on stdin and stdout."
            );
            2
        }
        SettingsCommand::Get { key, json } => cmd_get(store, &key, json, out, err),
        SettingsCommand::Set {
            key,
            value,
            confirm_elevated,
            dry_run,
            json,
        } => cmd_write(
            store.set_key(&key, &value, confirm_elevated, dry_run),
            json,
            out,
            err,
        ),
        SettingsCommand::Unset {
            key,
            confirm_elevated,
            dry_run,
            json,
        } => cmd_write(
            store.unset_key(&key, confirm_elevated, dry_run),
            json,
            out,
            err,
        ),
        SettingsCommand::Explain { key, json } => {
            cmd_explain(store, &key, json, out, err)
        }
        SettingsCommand::Validate { file, json } => {
            cmd_validate(store, file.as_deref(), json, out, err)
        }
        SettingsCommand::List { section, json } => {
            cmd_list(store, section.as_deref(), json, out, err)
        }
    }
}

fn exit_code_for_error(error: &SettingsError) -> i32 {
    match error {
        SettingsError::UnsafePath
        | SettingsError::OwnerOrMode
        | SettingsError::TooLarge
        | SettingsError::InvalidUtf8
        | SettingsError::Io(_) => 1,
        SettingsError::Parse(_)
        | SettingsError::FileParse { .. }
        | SettingsError::Validation(_)
        | SettingsError::UnknownKey(_)
        | SettingsError::Render(_)
        | SettingsError::CredentialStorageForbidden
        | SettingsError::ElevatedConfirmationRequired { .. }
        | SettingsError::InvalidValue { .. } => 2,
    }
}

fn report_error(
    error: &SettingsError,
    json: bool,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let code = exit_code_for_error(error);
    let message = redact_personal_paths(&sanitize_parse_error(error));
    if let SettingsError::ElevatedConfirmationRequired { notices, .. } = error {
        print_security_notices(notices, err);
    }
    if json {
        let payload = serde_json::json!({
            "ok": false,
            "error_code": error.code(),
            "key": error.key(),
            "message": message,
        });
        let _ = writeln!(out, "{payload}");
    } else {
        let _ = writeln!(err, "error [{}]: {message}", error.code());
    }
    code
}

fn print_security_notices(diagnostics: &[ValidationDiagnostic], err: &mut dyn Write) {
    for diag in diagnostics
        .iter()
        .filter(|d| d.severity == DiagnosticSeverity::SecurityNotice)
    {
        let msg = redact_personal_paths(&diag.message);
        let _ = writeln!(err, "security notice [{}] {}: {msg}", diag.code, diag.key);
    }
}

fn json_setting_value(value: &SettingValue, sensitive: bool) -> serde_json::Value {
    match redact_setting_value(value, sensitive) {
        SettingValue::Bool(b) => serde_json::Value::Bool(b),
        SettingValue::Integer(n) => serde_json::Value::Number(n.into()),
        SettingValue::String(s) => serde_json::Value::String(s),
        SettingValue::OptionalString(Some(s)) => serde_json::Value::String(s),
        SettingValue::OptionalString(None) => serde_json::Value::Null,
        SettingValue::StringList(items) => serde_json::Value::Array(
            items.into_iter().map(serde_json::Value::String).collect(),
        ),
        SettingValue::Redacted => serde_json::Value::String("<redacted>".to_owned()),
    }
}

fn cmd_get(
    store: &SettingsStore,
    key: &str,
    json: bool,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let layers = match store.load_layers(None) {
        Ok(layers) => layers,
        Err(error) => return report_error(&error, json, out, err),
    };
    let exp = match explain(&layers, key) {
        Ok(exp) => exp,
        Err(error) => return report_error(&error, json, out, err),
    };
    if json {
        let payload = serde_json::json!({
            "key": exp.key,
            "value": json_setting_value(&exp.effective_value, exp.descriptor.sensitive),
            "winning_layer": exp.winning_layer,
        });
        let _ = writeln!(out, "{payload}");
    } else {
        let safe = redact_setting_value(&exp.effective_value, exp.descriptor.sensitive);
        let _ = writeln!(out, "{}", format_setting_value_text(&safe));
    }
    0
}

fn cmd_write(
    result: Result<WriteOutcome, SettingsError>,
    json: bool,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let outcome = match result {
        Ok(outcome) => outcome,
        Err(error) => return report_error(&error, json, out, err),
    };
    print_security_notices(&outcome.preview.diagnostics, err);

    if json {
        let changes: Vec<serde_json::Value> = outcome
            .preview
            .changes
            .iter()
            .map(|c| {
                serde_json::json!({
                    "key": c.key,
                    "old_value": json_setting_value(&c.old_value, false),
                    "new_value": json_setting_value(&c.new_value, false),
                    "apply_scope": c.apply_scope,
                    "requires_restart": c.requires_restart,
                    "security_impact": c.security_impact,
                })
            })
            .collect();
        let payload = serde_json::json!({
            "wrote": outcome.wrote,
            "changes": changes,
            "diagnostics": outcome.preview.diagnostics,
        });
        let _ = writeln!(out, "{payload}");
    } else if outcome.preview.changes.is_empty() {
        let _ = writeln!(
            out,
            "{}",
            if outcome.wrote {
                "No effective changes (settings.toml updated)."
            } else {
                "Dry run: no effective changes."
            }
        );
    } else {
        let prefix = if outcome.wrote { "Updated" } else { "Dry run" };
        for c in &outcome.preview.changes {
            let old_txt = format_setting_value_text(&c.old_value);
            let new_txt = format_setting_value_text(&c.new_value);
            let _ = writeln!(
                out,
                "{prefix} {}: {old_txt} -> {new_txt} ({})",
                c.key,
                scope_label(c.apply_scope)
            );
        }
    }
    0
}

fn cmd_explain(
    store: &SettingsStore,
    key: &str,
    json: bool,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let layers = match store.load_layers(None) {
        Ok(layers) => layers,
        Err(error) => return report_error(&error, json, out, err),
    };
    let exp = match explain(&layers, key) {
        Ok(exp) => exp,
        Err(error) => return report_error(&error, json, out, err),
    };
    if json {
        match serde_json::to_string_pretty(&exp) {
            Ok(rendered) => {
                let _ = writeln!(out, "{rendered}");
            }
            Err(_) => return 1,
        }
    } else {
        let eff = format_setting_value_text(&redact_setting_value(
            &exp.effective_value,
            exp.descriptor.sensitive,
        ));
        let def = format_setting_value_text(&exp.default_value);
        let _ = writeln!(out, "key: {}", exp.key);
        let _ = writeln!(out, "section: {}", exp.descriptor.breadcrumb);
        let _ = writeln!(out, "effective: {eff}");
        let _ = writeln!(out, "default: {def}");
        let _ = writeln!(out, "winning_layer: {:?}", exp.winning_layer);
        let _ = writeln!(
            out,
            "apply_scope: {}",
            scope_label(exp.descriptor.apply_scope)
        );
        let _ = writeln!(
            out,
            "security_impact: {}",
            impact_label(exp.descriptor.security_impact)
        );
        let _ = writeln!(out, "description: {}", exp.descriptor.description);
        let _ = writeln!(out, "layers:");
        for entry in &exp.overridden_chain {
            let v = format_setting_value_text(&redact_setting_value(
                &entry.value,
                exp.descriptor.sensitive,
            ));
            let src = redact_personal_paths(&entry.source);
            let _ = writeln!(out, "  - {:?} ({src}): {v}", entry.layer);
        }
    }
    0
}

fn cmd_validate(
    store: &SettingsStore,
    file: Option<&std::path::Path>,
    json: bool,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let diagnostics = match file {
        Some(path) => SettingsStore::validate_file(path),
        None => store.load().map(|outcome| outcome.diagnostics),
    };
    match diagnostics {
        Ok(diags) => {
            print_security_notices(&diags, err);
            if json {
                let payload = serde_json::json!({
                    "valid": true,
                    "diagnostics": diags,
                });
                let _ = writeln!(out, "{payload}");
            } else {
                let _ = writeln!(out, "valid ({} diagnostic(s))", diags.len());
            }
            0
        }
        Err(error) => {
            let code = exit_code_for_error(&error);
            let message = redact_personal_paths(&sanitize_parse_error(&error));
            if json {
                let payload = serde_json::json!({
                    "valid": false,
                    "error_code": error.code(),
                    "key": error.key(),
                    "message": message,
                });
                let _ = writeln!(out, "{payload}");
            } else {
                let _ = writeln!(err, "invalid [{}]: {message}", error.code());
            }
            code
        }
    }
}

#[derive(Serialize)]
struct ListEntry {
    key: String,
    value: serde_json::Value,
    default: serde_json::Value,
    apply_scope: ApplyScope,
    security_impact: SecurityImpact,
    winning_layer: ourio_host::ourio_settings_adapter::LayerKind,
}

fn cmd_list(
    store: &SettingsStore,
    section: Option<&str>,
    json: bool,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let section_prefix = if let Some(sec) = section {
        let lower = sec.to_ascii_lowercase();
        if !VALID_SECTIONS.contains(&lower.as_str()) {
            let msg = format!(
                "unknown section; valid sections: {}",
                VALID_SECTIONS.join(", ")
            );
            if json {
                let payload = serde_json::json!({
                    "ok": false,
                    "error_code": "settings_unknown_section",
                    "message": msg,
                });
                let _ = writeln!(out, "{payload}");
            } else {
                let _ = writeln!(err, "error [settings_unknown_section]: {msg}");
            }
            return 2;
        }
        Some(format!("terminal.ourio.{lower}."))
    } else {
        None
    };

    let layers = match store.load_layers(None) {
        Ok(layers) => layers,
        Err(error) => return report_error(&error, json, out, err),
    };

    let mut entries = Vec::new();
    for desc in schema().settings {
        if let Some(prefix) = section_prefix.as_deref() {
            if !desc.key.starts_with(prefix) {
                continue;
            }
        }
        let Ok(exp) = explain(&layers, &desc.key) else {
            continue;
        };
        entries.push((desc, exp));
    }

    if json {
        let json_entries: Vec<ListEntry> = entries
            .iter()
            .map(|(desc, exp)| ListEntry {
                key: desc.key.clone(),
                value: json_setting_value(&exp.effective_value, desc.sensitive),
                default: json_setting_value(&desc.default_value, desc.sensitive),
                apply_scope: desc.apply_scope,
                security_impact: desc.security_impact,
                winning_layer: exp.winning_layer,
            })
            .collect();
        match serde_json::to_string_pretty(&json_entries) {
            Ok(rendered) => {
                let _ = writeln!(out, "{rendered}");
            }
            Err(_) => return 1,
        }
    } else {
        for (desc, exp) in &entries {
            let eff = format_setting_value_text(&redact_setting_value(
                &exp.effective_value,
                desc.sensitive,
            ));
            let _ = writeln!(
                out,
                "{} = {} [scope={}, impact={}, layer={:?}]",
                desc.key,
                eff,
                scope_label(desc.apply_scope),
                impact_label(desc.security_impact),
                exp.winning_layer
            );
        }
    }
    0
}

const fn scope_label(scope: ApplyScope) -> &'static str {
    match scope {
        ApplyScope::Live => "live",
        ApplyScope::NextWindow => "next-window",
        ApplyScope::NextSession => "next-session",
    }
}

const fn impact_label(impact: SecurityImpact) -> &'static str {
    match impact {
        SecurityImpact::None => "none",
        SecurityImpact::Low => "low",
        SecurityImpact::Elevated => "elevated",
    }
}

#[cfg(test)]
#[path = "settings_cli_tests.rs"]
mod tests;
