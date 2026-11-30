//! Local-only Atuin privacy configuration builder and validator (OD-5 Option A).
//!
//! # Example
//!
//! ```rust
//! use ourio_atuin::config::{LocalOnlyConfig, validate_local_only_toml};
//!
//! let toml = LocalOnlyConfig::local_only().render_toml()?;
//! let validated = validate_local_only_toml(&toml)?;
//! assert!(!validated.auto_sync());
//! assert!(!validated.update_check());
//! assert!(validated.secrets_filter());
//! # Ok::<(), ourio_atuin::AtuinError>(())
//! ```

use std::path::Path;

use toml::Value;

use crate::error::AtuinError;
use crate::fs_atomic::write_atomic_private;

/// Canonical Fish shell initialization command for Ourio-managed Atuin (OD-5 Option A).
pub const FISH_INIT_COMMAND: &str = "atuin init fish --disable-up-arrow";

/// Local-only privacy configuration builder for Ourio-managed Atuin instances.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalOnlyConfig {
    /// Whether automatic remote sync is enabled (must remain `false` for OD-5 local-only).
    pub auto_sync: bool,
    /// Whether Atuin checks for remote updates (must remain `false` for OD-5 local-only).
    pub update_check: bool,
    /// Whether Atuin's secret filter is enabled (must remain `true` for OD-5 local-only).
    pub secrets_filter: bool,
    /// Whether `[output]` capture is enabled (must remain `false` by default).
    pub output_enabled: bool,
    /// Whether `[threads]` capture is enabled (must remain `false` by default).
    pub threads_enabled: bool,
    /// Optional explicit sync address (must remain `None` for local-only mode).
    pub sync_address: Option<String>,
}

impl Default for LocalOnlyConfig {
    fn default() -> Self {
        Self::local_only()
    }
}

impl LocalOnlyConfig {
    /// Construct the OD-5 Option A local-only privacy defaults.
    #[must_use]
    pub const fn local_only() -> Self {
        Self {
            auto_sync: false,
            update_check: false,
            secrets_filter: true,
            output_enabled: false,
            threads_enabled: false,
            sync_address: None,
        }
    }

    /// Return the Fish shell initialization snippet (`atuin init fish --disable-up-arrow`).
    #[must_use]
    pub const fn fish_init_command() -> &'static str {
        FISH_INIT_COMMAND
    }

    /// Render a validated Atuin TOML configuration enforcing OD-5 local-only invariants.
    ///
    /// # Errors
    ///
    /// Returns [`AtuinError::PrivacyViolation`] if any local-only invariant is violated,
    /// or [`AtuinError::AtuinConfigValidation`] if `atuin-client` rejects the TOML.
    pub fn render_toml(&self) -> Result<String, AtuinError> {
        self.check_invariants()?;

        let rendered = format!(
            "# Managed by Ourio (OD-5 local-only defaults)\n\
             auto_sync = {auto_sync}\n\
             update_check = {update_check}\n\
             secrets_filter = {secrets_filter}\n\
             \n\
             [output]\n\
             enabled = {output_enabled}\n\
             sync = false\n\
             \n\
             [threads]\n\
             enabled = {threads_enabled}\n\
             \n\
             [pty_proxy]\n\
             enabled = false\n\
             \n\
             [daemon]\n\
             sync_frequency = 0\n",
            auto_sync = self.auto_sync,
            update_check = self.update_check,
            secrets_filter = self.secrets_filter,
            output_enabled = self.output_enabled,
            threads_enabled = self.threads_enabled,
        );

        let _validated = validate_local_only_toml(&rendered)?;
        Ok(rendered)
    }

    /// Atomically write the rendered local-only configuration to `path` with `0700`
    /// parent directory and `0600` file permissions.
    ///
    /// # Errors
    ///
    /// Returns an error if validation fails or if the filesystem write fails.
    pub fn write_atomic(&self, path: &Path) -> Result<(), AtuinError> {
        let rendered = self.render_toml()?;
        write_atomic_private(path, rendered.as_bytes())
    }

    fn check_invariants(&self) -> Result<(), AtuinError> {
        if self.auto_sync {
            return Err(AtuinError::PrivacyViolation {
                reason: "auto_sync must be false in local-only mode",
            });
        }
        if self.update_check {
            return Err(AtuinError::PrivacyViolation {
                reason: "update_check must be false in local-only mode",
            });
        }
        if !self.secrets_filter {
            return Err(AtuinError::PrivacyViolation {
                reason: "secrets_filter must be true in local-only mode",
            });
        }
        if self.output_enabled {
            return Err(AtuinError::PrivacyViolation {
                reason: "[output].enabled must be false in local-only mode",
            });
        }
        if self.threads_enabled {
            return Err(AtuinError::PrivacyViolation {
                reason: "[threads].enabled must be false in local-only mode",
            });
        }
        if let Some(addr) = self.sync_address.as_deref()
            && !addr.trim().is_empty()
        {
            return Err(AtuinError::PrivacyViolation {
                reason: "sync_address must be absent in local-only mode",
            });
        }
        Ok(())
    }
}

/// Proof type returned by [`validate_local_only_toml`] confirming a TOML config
/// satisfies all OD-5 local-only privacy invariants.
///
/// Fields are private so callers cannot forge or mutate a validated proof after
/// verification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatedLocalConfig {
    raw_toml: String,
    auto_sync: bool,
    update_check: bool,
    secrets_filter: bool,
    output_enabled: bool,
    threads_enabled: bool,
}

impl ValidatedLocalConfig {
    /// Return the validated TOML source text.
    #[must_use]
    pub fn raw_toml(&self) -> &str {
        &self.raw_toml
    }

    /// Return the confirmed `auto_sync` setting (always `false`).
    #[must_use]
    pub const fn auto_sync(&self) -> bool {
        self.auto_sync
    }

    /// Return the confirmed `update_check` setting (always `false`).
    #[must_use]
    pub const fn update_check(&self) -> bool {
        self.update_check
    }

    /// Return the confirmed `secrets_filter` setting (always `true`).
    #[must_use]
    pub const fn secrets_filter(&self) -> bool {
        self.secrets_filter
    }

    /// Return the confirmed `[output].enabled` setting (always `false`).
    #[must_use]
    pub const fn output_enabled(&self) -> bool {
        self.output_enabled
    }

    /// Return the confirmed `[threads].enabled` setting (always `false`).
    #[must_use]
    pub const fn threads_enabled(&self) -> bool {
        self.threads_enabled
    }
}

fn require_explicit_bool(
    table: &toml::Table,
    key: &str,
    expected: bool,
    missing_reason: &'static str,
    wrong_reason: &'static str,
) -> Result<bool, AtuinError> {
    let val = table
        .get(key)
        .and_then(Value::as_bool)
        .ok_or(AtuinError::PrivacyViolation {
            reason: missing_reason,
        })?;
    if val != expected {
        return Err(AtuinError::PrivacyViolation {
            reason: wrong_reason,
        });
    }
    Ok(val)
}

fn require_optional_false_bool(
    table: &toml::Table,
    key: &str,
    reason: &'static str,
) -> Result<(), AtuinError> {
    if let Some(value) = table.get(key)
        && value.as_bool() != Some(false)
    {
        return Err(AtuinError::PrivacyViolation { reason });
    }
    Ok(())
}

fn is_zero_duration_value(value: &Value) -> bool {
    match value {
        Value::Integer(n) => *n == 0,
        Value::Float(f) => *f == 0.0,
        Value::String(s) => {
            let trimmed = s.trim();
            matches!(trimmed, "0" | "0s" | "0m" | "0h" | "0.0")
        }
        _ => false,
    }
}

fn contains_table(value: &Value) -> bool {
    match value {
        Value::Table(_) => true,
        Value::Array(items) => items.iter().any(contains_table),
        _ => false,
    }
}

fn is_allowed_keymap_leaf(path: &[&str], value: &Value) -> bool {
    matches!(
        path,
        [
            "keymap",
            "emacs" | "vim-normal" | "vim-insert" | "inspector" | "prefix"
        ]
    ) && !contains_table(value)
}

fn validate_value_no_dotted_keys<'a>(
    value: &'a Value,
    path: &mut Vec<&'a str>,
) -> Result<(), AtuinError> {
    match value {
        Value::Table(sub) => validate_no_dotted_keys(sub, path),
        Value::Array(items) => {
            for item in items {
                validate_value_no_dotted_keys(item, path)?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

fn validate_no_dotted_keys<'a>(
    table: &'a toml::Table,
    path: &mut Vec<&'a str>,
) -> Result<(), AtuinError> {
    for (key, value) in table {
        if key.contains('.') && !is_allowed_keymap_leaf(path, value) {
            return Err(AtuinError::PrivacyViolation {
                reason: "dotted TOML keys are forbidden outside keymap.<mode> leaf bindings in local-only mode",
            });
        }
        path.push(key.as_str());
        validate_value_no_dotted_keys(value, path)?;
        path.pop();
    }
    Ok(())
}

fn validate_disallowed_sections(root: &toml::Table) -> Result<(), AtuinError> {
    // Reject any `[ai]` section or legacy `[ai.sessions]` / `ai.endpoint` / `ai.capture_sessions`.
    if root.contains_key("ai") {
        return Err(AtuinError::PrivacyViolation {
            reason: "[ai] keys and legacy [ai.sessions] capture/endpoint settings are forbidden in local-only mode",
        });
    }

    // Reject `[__debug__]` (e.g. `hub_address`), which `atuin-client` leaves unchecked.
    if root.contains_key("__debug__") {
        return Err(AtuinError::PrivacyViolation {
            reason: "[__debug__] overrides (including hub_address) are forbidden in local-only mode",
        });
    }

    // Reject outbound `sync_address` if non-empty or non-string.
    if let Some(addr_val) = root.get("sync_address") {
        match addr_val.as_str() {
            Some(addr) if addr.trim().is_empty() => {}
            _ => {
                return Err(AtuinError::PrivacyViolation {
                    reason: "sync_address must not be configured in local-only mode",
                });
            }
        }
    }

    // Reject non-zero top-level `sync_frequency`.
    if let Some(freq) = root.get("sync_frequency")
        && !is_zero_duration_value(freq)
    {
        return Err(AtuinError::PrivacyViolation {
            reason: "sync_frequency must be 0 or absent in local-only mode",
        });
    }

    // Reject any `[sync]` section in local-only mode.
    if root.contains_key("sync") {
        return Err(AtuinError::PrivacyViolation {
            reason: "[sync] section is forbidden in local-only mode",
        });
    }

    // Reject `[output]` capture or sync (including string/integer bool coercions).
    if let Some(output_val) = root.get("output") {
        let Some(output) = output_val.as_table() else {
            return Err(AtuinError::PrivacyViolation {
                reason: "[output] must be a table with capture and sync disabled",
            });
        };
        require_optional_false_bool(
            output,
            "enabled",
            "[output].enabled must be explicitly false in local-only mode",
        )?;
        require_optional_false_bool(
            output,
            "sync",
            "[output].sync must be explicitly false in local-only mode",
        )?;
    }

    // Reject `[threads]` capture (including string/integer coercions and legacy `capture` alias).
    if let Some(threads_val) = root.get("threads") {
        let Some(threads) = threads_val.as_table() else {
            return Err(AtuinError::PrivacyViolation {
                reason: "[threads] must be a table with capture disabled",
            });
        };
        if threads.contains_key("capture") {
            return Err(AtuinError::PrivacyViolation {
                reason: "legacy [threads].capture key is forbidden in local-only mode",
            });
        }
        require_optional_false_bool(
            threads,
            "enabled",
            "[threads].enabled must be explicitly false in local-only mode",
        )?;
    }

    // Reject `[pty_proxy]` capture (including `enable` alias and string/integer coercions).
    if let Some(pty_val) = root.get("pty_proxy") {
        let Some(pty) = pty_val.as_table() else {
            return Err(AtuinError::PrivacyViolation {
                reason: "[pty_proxy] must be a table with capture disabled",
            });
        };
        require_optional_false_bool(
            pty,
            "enabled",
            "[pty_proxy].enabled must be explicitly false in local-only mode",
        )?;
        require_optional_false_bool(
            pty,
            "enable",
            "[pty_proxy].enable must be explicitly false in local-only mode",
        )?;
    }

    // Reject `[daemon]` enablement/autostart and require explicit `sync_frequency = 0`.
    if let Some(daemon_val) = root.get("daemon") {
        let Some(daemon) = daemon_val.as_table() else {
            return Err(AtuinError::PrivacyViolation {
                reason: "[daemon] must be a table",
            });
        };
        require_optional_false_bool(
            daemon,
            "enabled",
            "[daemon].enabled must be explicitly false in local-only mode",
        )?;
        require_optional_false_bool(
            daemon,
            "enable",
            "[daemon].enable must be explicitly false in local-only mode",
        )?;
        require_optional_false_bool(
            daemon,
            "autostart",
            "[daemon].autostart must be explicitly false in local-only mode",
        )?;
        if daemon.get("sync_frequency") != Some(&Value::Integer(0)) {
            return Err(AtuinError::PrivacyViolation {
                reason: "[daemon].sync_frequency must be explicitly set to integer 0 in local-only mode",
            });
        }
    }

    Ok(())
}

/// Parse and validate an Atuin TOML configuration against OD-5 local-only privacy
/// invariants (on the raw TOML AST) and `atuin-client`'s canonicalized
/// `Settings::validate_str` schema validator.
///
/// # Errors
///
/// Returns [`AtuinError::TomlParse`], [`AtuinError::PrivacyViolation`], or
/// [`AtuinError::AtuinConfigValidation`] if the config violates any invariant.
pub fn validate_local_only_toml(toml_str: &str) -> Result<ValidatedLocalConfig, AtuinError> {
    let root: toml::Table = toml::from_str(toml_str)?;

    let mut path = Vec::new();
    validate_no_dotted_keys(&root, &mut path)?;

    let auto_sync = require_explicit_bool(
        &root,
        "auto_sync",
        false,
        "auto_sync must be explicitly set to false",
        "auto_sync must be false in local-only mode",
    )?;
    let update_check = require_explicit_bool(
        &root,
        "update_check",
        false,
        "update_check must be explicitly set to false",
        "update_check must be false in local-only mode",
    )?;
    let secrets_filter = require_explicit_bool(
        &root,
        "secrets_filter",
        true,
        "secrets_filter must be explicitly set to true",
        "secrets_filter must be true in local-only mode",
    )?;

    validate_disallowed_sections(&root)?;

    let unknown = atuin_client::settings::Settings::validate_str(toml_str)
        .map_err(|err| AtuinError::AtuinConfigValidation(err.to_string()))?;
    if !unknown.is_empty() {
        return Err(AtuinError::AtuinConfigValidation(format!(
            "unknown configuration keys: {unknown:?}"
        )));
    }

    Ok(ValidatedLocalConfig {
        raw_toml: toml_str.to_owned(),
        auto_sync,
        update_check,
        secrets_filter,
        output_enabled: false,
        threads_enabled: false,
    })
}
