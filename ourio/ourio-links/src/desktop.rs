//! Freedesktop `.desktop` MIME handler entry generator for deep-link schemes.

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::deeplink::DeepLinkPolicy;

/// Default desktop application display name.
pub const DEFAULT_APP_NAME: &str = "Ourio";

/// Default desktop executable name.
pub const DEFAULT_DESKTOP_EXEC: &str = "ourio";

/// Configuration for generating a `.desktop` MIME handler file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesktopEntryConfig {
    /// Application display name (`Name=`).
    pub app_name: String,
    /// Executable binary name or safe path (`Exec=<exec_binary> --open-uri %u`).
    pub exec_binary: String,
    /// Icon theme identifier (`Icon=`).
    pub icon: String,
    /// Short description (`Comment=`).
    pub comment: String,
}

impl Default for DesktopEntryConfig {
    fn default() -> Self {
        Self {
            app_name: DEFAULT_APP_NAME.to_owned(),
            exec_binary: DEFAULT_DESKTOP_EXEC.to_owned(),
            icon: DEFAULT_DESKTOP_EXEC.to_owned(),
            comment: "GPU-accelerated terminal with workspace deep links".to_owned(),
        }
    }
}

/// Errors returned when generating a `.desktop` MIME handler entry.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum DesktopEntryError {
    /// No deep-link schemes are enabled in the policy.
    #[error("cannot generate desktop entry when all deep-link schemes are disabled")]
    NoSchemesEnabled,
    /// A configuration field contains unsafe characters (newlines, control chars, or shell metacharacters).
    #[error("desktop entry field `{field}` contains unsafe characters")]
    UnsafeFieldValue {
        /// The offending configuration field name.
        field: &'static str,
    },
}

/// Renders a `.desktop` MIME handler entry using [`DesktopEntryConfig::default`].
///
/// # Examples
///
/// ```
/// use ourio_links::{DeepLinkPolicy, render_desktop_entry};
///
/// let default_entry = render_desktop_entry(&DeepLinkPolicy::default())?;
/// assert!(default_entry.contains("MimeType=x-scheme-handler/ourio;"));
/// assert!(!default_entry.contains("x-scheme-handler/rio;"));
/// # Ok::<(), ourio_links::DesktopEntryError>(())
/// ```
///
/// # Errors
///
/// Returns [`DesktopEntryError::NoSchemesEnabled`] if all schemes in `policy` are disabled.
pub fn render_desktop_entry(policy: &DeepLinkPolicy) -> Result<String, DesktopEntryError> {
    render_desktop_entry_with_config(policy, &DesktopEntryConfig::default())
}

/// Renders a `.desktop` MIME handler entry with custom metadata fields.
///
/// # Examples
///
/// ```
/// use ourio_links::{DeepLinkPolicy, DesktopEntryConfig, render_desktop_entry_with_config};
///
/// let config = DesktopEntryConfig {
///     exec_binary: "/usr/bin/ourio".to_owned(),
///     icon: "/usr/share/icons/ourio.png".to_owned(),
///     ..DesktopEntryConfig::default()
/// };
/// let entry = render_desktop_entry_with_config(&DeepLinkPolicy::default(), &config)?;
/// assert!(entry.contains("Exec=/usr/bin/ourio --open-uri %u\n"));
/// assert!(entry.contains("Icon=/usr/share/icons/ourio.png\n"));
/// # Ok::<(), ourio_links::DesktopEntryError>(())
/// ```
///
/// # Errors
///
/// Returns [`DesktopEntryError`] if no schemes are enabled or any config field
/// contains unsafe characters.
pub fn render_desktop_entry_with_config(
    policy: &DeepLinkPolicy,
    config: &DesktopEntryConfig,
) -> Result<String, DesktopEntryError> {
    if !policy.enable_ourio_scheme && !policy.enable_rio_compat_scheme {
        return Err(DesktopEntryError::NoSchemesEnabled);
    }

    validate_text_field(&config.app_name, "app_name")?;
    validate_exec_binary(&config.exec_binary)?;
    validate_icon_field(&config.icon)?;
    validate_text_field(&config.comment, "comment")?;

    let mut mime_types = String::new();
    if policy.enable_ourio_scheme {
        mime_types.push_str("x-scheme-handler/ourio;");
    }
    if policy.enable_rio_compat_scheme {
        mime_types.push_str("x-scheme-handler/rio;");
    }

    Ok(format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name={name}\n\
         Comment={comment}\n\
         Exec={exec} --open-uri %u\n\
         Icon={icon}\n\
         Terminal=false\n\
         NoDisplay=true\n\
         Categories=System;TerminalEmulator;\n\
         MimeType={mime_types}\n",
        name = config.app_name,
        comment = config.comment,
        exec = config.exec_binary,
        icon = config.icon,
    ))
}

fn validate_exec_binary(value: &str) -> Result<(), DesktopEntryError> {
    let err = || DesktopEntryError::UnsafeFieldValue {
        field: "exec_binary",
    };
    if let Some(rest) = value.strip_prefix('/') {
        if rest.is_empty() || rest.ends_with('/') {
            return Err(err());
        }
        let mut last_segment = "";
        for segment in rest.split('/') {
            if segment.is_empty()
                || segment == "."
                || segment == ".."
                || !segment.bytes().all(is_exec_char)
            {
                return Err(err());
            }
            last_segment = segment;
        }
        if !last_segment
            .bytes()
            .next()
            .is_some_and(|b| b.is_ascii_alphanumeric())
        {
            return Err(err());
        }
        Ok(())
    } else {
        if value.contains('/') {
            return Err(err());
        }
        let mut bytes = value.bytes();
        if !bytes.next().is_some_and(|b| b.is_ascii_alphanumeric()) {
            return Err(err());
        }
        if bytes.all(is_exec_char) {
            Ok(())
        } else {
            Err(err())
        }
    }
}

const fn is_exec_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'+')
}

fn validate_icon_field(value: &str) -> Result<(), DesktopEntryError> {
    let err = || DesktopEntryError::UnsafeFieldValue { field: "icon" };
    if let Some(rest) = value.strip_prefix('/') {
        if rest.is_empty() || rest.ends_with('/') {
            return Err(err());
        }
        for segment in rest.split('/') {
            if segment.is_empty()
                || segment == "."
                || segment == ".."
                || !segment.bytes().all(is_icon_char)
            {
                return Err(err());
            }
        }
        Ok(())
    } else {
        if value.contains('/') {
            return Err(err());
        }
        let mut bytes = value.bytes();
        if !bytes.next().is_some_and(|b| b.is_ascii_alphanumeric()) {
            return Err(err());
        }
        if bytes.all(is_icon_char) {
            Ok(())
        } else {
            Err(err())
        }
    }
}

const fn is_icon_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-')
}

fn validate_text_field(value: &str, field: &'static str) -> Result<(), DesktopEntryError> {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed != value {
        return Err(DesktopEntryError::UnsafeFieldValue { field });
    }
    for ch in value.chars() {
        if ch.is_control()
            || matches!(
                ch,
                ';' | '$'
                    | '`'
                    | '\\'
                    | '%'
                    | '\u{061C}'
                    | '\u{200E}'
                    | '\u{200F}'
                    | '\u{2028}'
                    | '\u{2029}'
                    | '\u{202A}'..='\u{202E}'
                    | '\u{2066}'..='\u{2069}'
            )
        {
            return Err(DesktopEntryError::UnsafeFieldValue { field });
        }
    }
    Ok(())
}
