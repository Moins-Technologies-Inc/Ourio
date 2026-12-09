//! Typed CLI/panel string value parsing and redacted formatting (OD-B1).

use crate::error::SettingsError;
use crate::redact::redact_personal_paths;
use crate::schema::{Constraint, SettingValue, ValueType, descriptor_for};
use crate::store::FORBIDDEN_FILE_SETTING;

/// Validates a raw CLI/panel string value against `key`'s schema type and
/// constraints without exposing `toml_edit` internals.
///
/// # Errors
///
/// Returns [`SettingsError::CredentialStorageForbidden`], [`SettingsError::UnknownKey`],
/// or [`SettingsError::InvalidValue`] with a static, value-free reason.
///
/// # Examples
///
/// ```
/// use ourio_settings_adapter::validate_raw_setting_value;
///
/// assert!(validate_raw_setting_value("terminal.ourio.ui.sidebar_width_px", "320").is_ok());
/// assert!(validate_raw_setting_value("terminal.ourio.ui.sidebar_width_px", "999").is_err());
/// ```
pub fn validate_raw_setting_value(key: &str, raw: &str) -> Result<(), SettingsError> {
    let _ = parse_cli_value(key, raw)?;
    Ok(())
}

/// Parses a CLI/panel raw string value according to `key`'s schema type and
/// constraints into a [`toml_edit::Item`].
///
/// Enforces OD-B1:
/// - `OptionalString`: non-empty string sets the value; `unset` is the sole
///   clear path (no `"none"` sentinel).
/// - `StringList`: comma-separated tokens (`""` -> `[]`).
///
/// Error reasons are always static/type-based and never echo raw user input.
pub(crate) fn parse_cli_value(
    key: &str,
    raw: &str,
) -> Result<toml_edit::Item, SettingsError> {
    if key == FORBIDDEN_FILE_SETTING {
        return Err(SettingsError::CredentialStorageForbidden);
    }
    let Some(desc) = descriptor_for(key) else {
        return Err(SettingsError::UnknownKey(key.to_owned()));
    };

    match &desc.value_type {
        ValueType::Bool => match raw {
            "true" => Ok(toml_edit::value(true)),
            "false" => Ok(toml_edit::value(false)),
            _ => Err(SettingsError::InvalidValue {
                key: desc.key,
                reason: "expected boolean ('true' or 'false')".to_owned(),
            }),
        },
        ValueType::Integer => {
            let parsed = raw
                .parse::<i64>()
                .map_err(|_| SettingsError::InvalidValue {
                    key: desc.key.clone(),
                    reason: "expected integer".to_owned(),
                })?;
            if let Constraint::IntRange { min, max } = desc.constraint
                && !(min..=max).contains(&parsed)
            {
                return Err(SettingsError::InvalidValue {
                    key: desc.key,
                    reason: format!("integer must be within {min}..={max}"),
                });
            }
            Ok(toml_edit::value(parsed))
        }
        ValueType::String => Ok(toml_edit::value(raw)),
        ValueType::OptionalString => {
            if raw.is_empty() {
                return Err(SettingsError::InvalidValue {
                    key: desc.key,
                    reason: "empty value not allowed; use 'unset' to clear".to_owned(),
                });
            }
            Ok(toml_edit::value(raw))
        }
        ValueType::StringList => {
            let mut arr = toml_edit::Array::new();
            if !raw.is_empty() {
                for token in raw.split(',') {
                    let trimmed = token.trim();
                    if trimmed.is_empty() {
                        return Err(SettingsError::InvalidValue {
                            key: desc.key,
                            reason: "comma-separated list contains an empty item"
                                .to_owned(),
                        });
                    }
                    arr.push(trimmed);
                }
            }
            Ok(toml_edit::Item::Value(toml_edit::Value::Array(arr)))
        }
        ValueType::Enum(variants) => {
            if variants.iter().any(|v| v == raw) {
                Ok(toml_edit::value(raw))
            } else {
                Err(SettingsError::InvalidValue {
                    key: desc.key,
                    reason: format!("expected one of: {}", variants.join(", ")),
                })
            }
        }
    }
}

/// Formats a [`SettingValue`] for plain-text CLI display, redacting sensitive
/// values (`<redacted>`) and personal home paths (`~`).
///
/// # Examples
///
/// ```
/// use ourio_settings_adapter::{SettingValue, format_setting_value_text};
///
/// assert_eq!(format_setting_value_text(&SettingValue::Bool(true)), "true");
/// assert_eq!(format_setting_value_text(&SettingValue::Redacted), "<redacted>");
/// assert_eq!(format_setting_value_text(&SettingValue::OptionalString(None)), "<unset>");
/// ```
#[must_use]
pub fn format_setting_value_text(value: &SettingValue) -> String {
    match value {
        SettingValue::Bool(b) => b.to_string(),
        SettingValue::Integer(n) => n.to_string(),
        SettingValue::String(s) => redact_personal_paths(s),
        SettingValue::OptionalString(Some(s)) => redact_personal_paths(s),
        SettingValue::OptionalString(None) => "<unset>".to_owned(),
        SettingValue::StringList(items) => {
            if items.is_empty() {
                "[]".to_owned()
            } else {
                items
                    .iter()
                    .map(|item| redact_personal_paths(item))
                    .collect::<Vec<_>>()
                    .join(",")
            }
        }
        SettingValue::Redacted => "<redacted>".to_owned(),
    }
}

/// Returns a copy of `value` with sensitive values replaced by
/// [`SettingValue::Redacted`] and personal home paths rewritten to `~`.
///
/// # Examples
///
/// ```
/// use ourio_settings_adapter::{SettingValue, redact_setting_value};
///
/// let secret = SettingValue::OptionalString(Some("tok".to_owned()));
/// assert_eq!(redact_setting_value(&secret, true), SettingValue::Redacted);
/// assert_eq!(
///     redact_setting_value(&SettingValue::OptionalString(None), true),
///     SettingValue::OptionalString(None)
/// );
/// ```
#[must_use]
pub fn redact_setting_value(value: &SettingValue, sensitive: bool) -> SettingValue {
    if sensitive && *value != SettingValue::OptionalString(None) {
        return SettingValue::Redacted;
    }
    match value {
        SettingValue::Bool(b) => SettingValue::Bool(*b),
        SettingValue::Integer(n) => SettingValue::Integer(*n),
        SettingValue::String(s) => SettingValue::String(redact_personal_paths(s)),
        SettingValue::OptionalString(opt) => {
            SettingValue::OptionalString(opt.as_deref().map(redact_personal_paths))
        }
        SettingValue::StringList(items) => SettingValue::StringList(
            items
                .iter()
                .map(|item| redact_personal_paths(item))
                .collect(),
        ),
        SettingValue::Redacted => SettingValue::Redacted,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_all_value_types_and_rejects_bad_inputs_without_echo() {
        assert_eq!(
            parse_cli_value("terminal.ourio.ui.overview_grid", "true")
                .expect("bool")
                .as_bool(),
            Some(true)
        );
        let err = parse_cli_value("terminal.ourio.ui.overview_grid", "SECRET_BOOL")
            .expect_err("bad bool");
        assert!(!err.to_string().contains("SECRET_BOOL"));

        assert_eq!(
            parse_cli_value("terminal.ourio.ui.sidebar_width_px", "320")
                .expect("int")
                .as_integer(),
            Some(320)
        );
        assert!(matches!(
            parse_cli_value("terminal.ourio.ui.sidebar_width_px", "999"),
            Err(SettingsError::InvalidValue { .. })
        ));
        assert!(matches!(
            parse_cli_value("terminal.ourio.ui.sidebar_width_px", "-1"),
            Err(SettingsError::InvalidValue { .. })
        ));

        // Enum rejects unknown variant
        assert!(matches!(
            parse_cli_value("terminal.ourio.ui.sidebar_position", "top"),
            Err(SettingsError::InvalidValue { .. })
        ));
        assert_eq!(
            parse_cli_value("terminal.ourio.ui.sidebar_position", "right")
                .expect("enum")
                .as_str(),
            Some("right")
        );

        // OptionalString rejects empty, accepts "none" literally
        assert!(matches!(
            parse_cli_value("terminal.ourio.stack.shell", ""),
            Err(SettingsError::InvalidValue { .. })
        ));
        assert_eq!(
            parse_cli_value("terminal.ourio.stack.shell", "none")
                .expect("opt")
                .as_str(),
            Some("none")
        );

        // StringList
        let empty =
            parse_cli_value("terminal.ourio.ui.enabled_widgets", "").expect("empty");
        assert_eq!(empty.as_array().expect("arr").len(), 0);
        let list =
            parse_cli_value("terminal.ourio.ui.enabled_widgets", "a, b").expect("list");
        assert_eq!(list.as_array().expect("arr").len(), 2);
        assert!(matches!(
            parse_cli_value("terminal.ourio.ui.enabled_widgets", "a,,b"),
            Err(SettingsError::InvalidValue { .. })
        ));

        // Forbidden credential key
        assert!(matches!(
            parse_cli_value("terminal.ourio.atuin.sync_token", "x"),
            Err(SettingsError::CredentialStorageForbidden)
        ));
    }
}
