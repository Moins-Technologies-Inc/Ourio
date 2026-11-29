//! Pure validation helpers for workspace identifiers, metadata, and paths.

use std::path::{Component, Path};

use crate::error::WorkspaceError;
use crate::model::{WorkspaceAppearance, WorkspaceLayout};

const MAX_ID_LEN: usize = 64;
const MAX_NAME_LEN: usize = 128;
const MAX_FIELD_LEN: usize = 128;

pub(crate) fn validate_id(value: &str) -> Result<(), WorkspaceError> {
    if value.is_empty() {
        return Err(WorkspaceError::InvalidId {
            value: value.to_owned(),
            reason: "identifier must not be empty",
        });
    }
    if value.len() > MAX_ID_LEN {
        return Err(WorkspaceError::InvalidId {
            value: value.to_owned(),
            reason: "identifier exceeds 64 bytes",
        });
    }
    if value.chars().any(char::is_control) {
        return Err(WorkspaceError::InvalidId {
            value: value.to_owned(),
            reason: "identifier must not contain control characters",
        });
    }
    if !value
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(WorkspaceError::InvalidId {
            value: value.to_owned(),
            reason: "identifier may only contain ASCII letters, digits, '-' or '_'",
        });
    }
    Ok(())
}

pub(crate) fn validate_name(value: &str) -> Result<(), WorkspaceError> {
    if value.trim().is_empty() {
        return Err(WorkspaceError::InvalidName {
            value: value.to_owned(),
            reason: "name must not be empty or whitespace-only",
        });
    }
    if value.trim() != value {
        return Err(WorkspaceError::InvalidName {
            value: value.to_owned(),
            reason: "name must not have leading or trailing whitespace",
        });
    }
    if value.chars().count() > MAX_NAME_LEN {
        return Err(WorkspaceError::InvalidName {
            value: value.to_owned(),
            reason: "name exceeds 128 characters",
        });
    }
    if value.chars().any(char::is_control) {
        return Err(WorkspaceError::InvalidName {
            value: value.to_owned(),
            reason: "name must not contain control characters",
        });
    }
    Ok(())
}

pub(crate) fn validate_appearance(
    appearance: &WorkspaceAppearance,
) -> Result<(), WorkspaceError> {
    validate_optional_text("icon", appearance.icon.as_deref())?;
    validate_optional_text("theme", appearance.theme.as_deref())?;
    if let Some(color) = appearance.accent_color.as_deref() {
        validate_accent_color(color)?;
    }
    Ok(())
}

pub(crate) fn validate_layout(layout: &WorkspaceLayout) -> Result<(), WorkspaceError> {
    if let Some(session) = layout.zellij_session.as_deref() {
        validate_identifier_like("zellij_session", session)?;
    }
    if let Some(preset) = layout.layout_preset.as_deref() {
        validate_identifier_like("layout_preset", preset)?;
    }
    if let Some(file) = layout.layout_file.as_deref() {
        validate_path("layout_file", file)?;
    }
    if let Some(cwd) = layout.default_cwd.as_deref() {
        validate_path("default_cwd", cwd)?;
    }
    Ok(())
}

pub(crate) fn validate_path(
    field: &'static str,
    path: &Path,
) -> Result<(), WorkspaceError> {
    if path.as_os_str().is_empty() {
        return Err(WorkspaceError::InvalidPath {
            field,
            path: path.to_path_buf(),
            reason: "path must not be empty",
        });
    }
    if !path.is_absolute() {
        return Err(WorkspaceError::InvalidPath {
            field,
            path: path.to_path_buf(),
            reason: "path must be absolute",
        });
    }
    if path
        .components()
        .any(|component| matches!(component, Component::ParentDir | Component::CurDir))
    {
        return Err(WorkspaceError::InvalidPath {
            field,
            path: path.to_path_buf(),
            reason: "path must not contain '.' or '..' components",
        });
    }
    let Some(text) = path.to_str() else {
        return Err(WorkspaceError::InvalidPath {
            field,
            path: path.to_path_buf(),
            reason: "path must be valid UTF-8",
        });
    };
    if text
        .split(['/', '\\'])
        .any(|segment| segment == "." || segment == "..")
    {
        return Err(WorkspaceError::InvalidPath {
            field,
            path: path.to_path_buf(),
            reason: "path must not contain '.' or '..' components",
        });
    }
    if text.chars().any(char::is_control) {
        return Err(WorkspaceError::InvalidPath {
            field,
            path: path.to_path_buf(),
            reason: "path must not contain control characters",
        });
    }
    Ok(())
}

fn validate_optional_text(
    field: &'static str,
    value: Option<&str>,
) -> Result<(), WorkspaceError> {
    let Some(text) = value else {
        return Ok(());
    };
    if text.trim().is_empty() {
        return Err(WorkspaceError::InvalidField {
            field,
            reason: "value must not be empty or whitespace-only",
        });
    }
    if text.trim() != text {
        return Err(WorkspaceError::InvalidField {
            field,
            reason: "value must not have leading or trailing whitespace",
        });
    }
    if text.chars().count() > MAX_FIELD_LEN {
        return Err(WorkspaceError::InvalidField {
            field,
            reason: "value exceeds 128 characters",
        });
    }
    if text.chars().any(char::is_control) {
        return Err(WorkspaceError::InvalidField {
            field,
            reason: "value must not contain control characters",
        });
    }
    Ok(())
}

fn validate_identifier_like(
    field: &'static str,
    value: &str,
) -> Result<(), WorkspaceError> {
    validate_optional_text(field, Some(value))?;
    if value.contains('/') || value.contains('\\') {
        return Err(WorkspaceError::InvalidField {
            field,
            reason: "value must not contain path separators",
        });
    }
    if value == "." || value == ".." || value.contains("..") {
        return Err(WorkspaceError::InvalidField {
            field,
            reason: "value must not be '.' or contain '..'",
        });
    }
    Ok(())
}

fn validate_accent_color(color: &str) -> Result<(), WorkspaceError> {
    let Some(hex) = color.strip_prefix('#') else {
        return Err(WorkspaceError::InvalidField {
            field: "accent_color",
            reason: "accent color must start with '#'",
        });
    };
    let valid_len = hex.len() == 6 || hex.len() == 8;
    if !valid_len || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(WorkspaceError::InvalidField {
            field: "accent_color",
            reason: "accent color must be #RRGGBB or #RRGGBBAA hex",
        });
    }
    Ok(())
}

pub(crate) fn line_and_column(source: &str, byte_offset: usize) -> (usize, usize) {
    let mut line = 1usize;
    let mut column = 1usize;
    for (idx, ch) in source.char_indices() {
        if idx >= byte_offset {
            break;
        }
        if ch == '\n' {
            line = line.saturating_add(1);
            column = 1;
        } else {
            column = column.saturating_add(1);
        }
    }
    (line, column)
}
