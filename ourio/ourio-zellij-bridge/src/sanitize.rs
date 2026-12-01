//! Strict input validation and untrusted terminal title sanitization.

use std::path::{Component, Path, PathBuf};

use crate::error::BridgeError;

/// Maximum UTF-8 byte length retained for sanitized tab and pane titles.
pub const MAX_TITLE_LEN: usize = 256;

/// Maximum UTF-8 byte length permitted for session, tab, and pane names.
pub const MAX_NAME_LEN: usize = 128;

/// Sanitizes an untrusted tab or pane title received from Zellij by stripping
/// ANSI CSI/OSC/DCS/APC/PM/SOS/nF escape sequences, C0/C1 control characters,
/// line/paragraph separators, and invisible/Bidi/tag format characters, then
/// truncating to [`MAX_TITLE_LEN`] bytes on a valid UTF-8 character boundary.
///
/// # Examples
///
/// ```
/// use ourio_zellij_bridge::sanitize_title;
///
/// let clean = sanitize_title("\x1b[32mbuild\x1b[0m \u{202e}ok");
/// assert_eq!(clean, "build ok");
/// ```
#[must_use]
pub fn sanitize_title(raw: &str) -> String {
    sanitize_bounded(raw, MAX_TITLE_LEN)
}

/// Sanitizes and bounds untrusted diagnostic/error detail strings to at most
/// [`MAX_NAME_LEN`] (128) UTF-8 bytes.
#[must_use]
pub(crate) fn sanitize_error_detail(raw: &str) -> String {
    sanitize_bounded(raw, MAX_NAME_LEN)
}

fn sanitize_bounded(raw: &str, max_bytes: usize) -> String {
    let mut out = String::with_capacity(raw.len().min(max_bytes));
    let mut chars = raw.chars().peekable();

    while let Some(ch) = chars.next() {
        if ch == '\x1b' {
            skip_escape_sequence(&mut chars);
            continue;
        }
        // 8-bit C1 CSI (U+009B)
        if ch == '\u{009b}' {
            skip_csi_body(&mut chars);
            continue;
        }
        // 8-bit C1 OSC (U+009D) / DCS (U+0090) / SOS (U+0098) / PM (U+009E) / APC (U+009F)
        if matches!(
            ch,
            '\u{0090}' | '\u{0098}' | '\u{009d}' | '\u{009e}' | '\u{009f}'
        ) {
            skip_st_terminated(&mut chars);
            continue;
        }
        if is_disallowed_unicode_control(ch) {
            continue;
        }
        if ch == '\n' || ch == '\r' || ch == '\t' {
            push_collapsed_space(&mut out, max_bytes);
            continue;
        }
        if ch.is_control() {
            continue;
        }
        if out.len() + ch.len_utf8() > max_bytes {
            break;
        }
        out.push(ch);
    }

    out.trim().to_owned()
}

fn push_collapsed_space(out: &mut String, max_bytes: usize) {
    if !out.is_empty() && !out.ends_with(' ') && out.len() < max_bytes {
        out.push(' ');
    }
}

fn skip_escape_sequence(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) {
    let Some(&next) = chars.peek() else {
        return;
    };
    match next {
        '[' => {
            let _ = chars.next();
            skip_csi_body(chars);
        }
        ']' | 'P' | 'X' | '^' | '_' => {
            let _ = chars.next();
            skip_st_terminated(chars);
        }
        ' '..='/' => {
            // ECMA-48 nF sequence: intermediate bytes (0x20..=0x2F) followed by
            // a single final byte (0x30..=0x7E).
            while let Some(&ch) = chars.peek() {
                if (' '..='/').contains(&ch) {
                    let _ = chars.next();
                } else {
                    break;
                }
            }
            if let Some(&ch) = chars.peek()
                && ('0'..='~').contains(&ch)
            {
                let _ = chars.next();
            }
        }
        '\x1b' | '\u{0090}' | '\u{0098}' | '\u{009b}' | '\u{009d}' | '\u{009e}' | '\u{009f}' => {
            // Leave interrupting ESC/C1 introducer for the outer loop to dispatch.
        }
        _ => {
            let _ = chars.next();
        }
    }
}

fn skip_csi_body(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) {
    // ECMA-48 CSI: parameter bytes (0x30..=0x3F), intermediate bytes (0x20..=0x2F),
    // then a single final byte (0x40..=0x7E). Peek so interrupting ESC/C1 sequences
    // are re-dispatched by the outer loop rather than consumed.
    while let Some(&ch) = chars.peek() {
        if ('0'..='?').contains(&ch) {
            let _ = chars.next();
        } else {
            break;
        }
    }
    while let Some(&ch) = chars.peek() {
        if (' '..='/').contains(&ch) {
            let _ = chars.next();
        } else {
            break;
        }
    }
    if let Some(&ch) = chars.peek()
        && ('@'..='~').contains(&ch)
    {
        let _ = chars.next();
    }
}

fn skip_st_terminated(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) {
    while let Some(ch) = chars.next() {
        if ch == '\x07' || ch == '\u{009c}' {
            break;
        }
        if ch == '\x1b' && chars.peek() == Some(&'\\') {
            let _ = chars.next();
            break;
        }
    }
}

const fn is_disallowed_unicode_control(ch: char) -> bool {
    matches!(
        ch,
        '\u{061c}'
            | '\u{200b}'..='\u{200f}'
            | '\u{2028}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}'
            | '\u{feff}'
            | '\u{e0000}'..='\u{e007f}'
    )
}

/// Validates a Zellij session name (`1..=128` ASCII bytes, leading alphanumeric
/// or `_`, remaining bytes alphanumeric or `-`, `_`, `.`).
///
/// # Examples
///
/// ```
/// use ourio_zellij_bridge::validate_session_name;
///
/// assert!(validate_session_name("work-1").is_ok());
/// assert!(validate_session_name("-evil").is_err());
/// ```
///
/// # Errors
///
/// Returns [`BridgeError::InvalidSessionName`] if the session name is empty,
/// overlong, starts with `-`, is `.`/`..`, or contains unsafe characters.
pub fn validate_session_name(session: &str) -> Result<(), BridgeError> {
    let bytes = session.as_bytes();
    let Some(&first) = bytes.first() else {
        return Err(BridgeError::InvalidSessionName {
            reason: "session name must not be empty",
        });
    };
    if bytes.len() > MAX_NAME_LEN {
        return Err(BridgeError::InvalidSessionName {
            reason: "session name must be at most 128 bytes",
        });
    }
    if session == "." || session == ".." {
        return Err(BridgeError::InvalidSessionName {
            reason: "session name must not be '.' or '..'",
        });
    }
    if first == b'-' {
        return Err(BridgeError::InvalidSessionName {
            reason: "session name must not start with '-'",
        });
    }
    if !(first.is_ascii_alphanumeric() || first == b'_')
        || !bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    {
        return Err(BridgeError::InvalidSessionName {
            reason: "session name contains unsafe or disallowed characters",
        });
    }
    Ok(())
}

/// Validates a Zellij tab name (`1..=128` bytes, no leading `-`, no control or
/// Bidi override characters).
///
/// # Examples
///
/// ```
/// use ourio_zellij_bridge::validate_tab_name;
///
/// assert!(validate_tab_name("editor").is_ok());
/// assert!(validate_tab_name("--flag").is_err());
/// ```
///
/// # Errors
///
/// Returns [`BridgeError::InvalidTabName`] if the tab name fails validation.
pub fn validate_tab_name(name: &str) -> Result<(), BridgeError> {
    validate_display_arg(name).map_err(|reason| BridgeError::InvalidTabName { reason })
}

/// Validates a Zellij pane name (`1..=128` bytes, no leading `-`, no control or
/// Bidi override characters).
///
/// # Examples
///
/// ```
/// use ourio_zellij_bridge::validate_pane_name;
///
/// assert!(validate_pane_name("runner").is_ok());
/// assert!(validate_pane_name("-pane").is_err());
/// ```
///
/// # Errors
///
/// Returns [`BridgeError::InvalidPaneName`] if the pane name fails validation.
pub fn validate_pane_name(name: &str) -> Result<(), BridgeError> {
    validate_display_arg(name).map_err(|reason| BridgeError::InvalidPaneName { reason })
}

fn validate_display_arg(value: &str) -> Result<(), &'static str> {
    if value.is_empty() {
        return Err("name must not be empty");
    }
    if value.len() > MAX_NAME_LEN {
        return Err("name must be at most 128 bytes");
    }
    if value.starts_with('-') {
        return Err("name must not start with '-'");
    }
    if value
        .chars()
        .any(|c| c.is_control() || c == '\0' || is_disallowed_unicode_control(c))
    {
        return Err("name must not contain control, NUL, separator, or invisible/Bidi characters");
    }
    Ok(())
}

/// Validates a Zellij pane identifier (`<digits>`, `terminal_<digits>`, or
/// `plugin_<digits>`).
///
/// # Examples
///
/// ```
/// use ourio_zellij_bridge::validate_pane_id;
///
/// assert!(validate_pane_id("terminal_1").is_ok());
/// assert!(validate_pane_id("plugin_3").is_ok());
/// assert!(validate_pane_id("42").is_ok());
/// assert!(validate_pane_id("--evil").is_err());
/// ```
///
/// # Errors
///
/// Returns [`BridgeError::InvalidPaneId`] if `raw` does not match the expected
/// Zellij pane ID format.
pub fn validate_pane_id(raw: &str) -> Result<(), BridgeError> {
    let digits = raw
        .strip_prefix("terminal_")
        .or_else(|| raw.strip_prefix("plugin_"))
        .unwrap_or(raw);
    if digits.is_empty() || digits.len() > 20 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err(BridgeError::InvalidPaneId {
            reason: "pane id must be '<digits>', 'terminal_<digits>', or 'plugin_<digits>'",
        });
    }
    Ok(())
}

/// Validates a `zellij` binary path or bare executable name.
///
/// # Errors
///
/// Returns [`BridgeError::InvalidBinary`] if `binary` is not valid UTF-8, is
/// empty, starts with `-`, contains control/shell metacharacters, or uses
/// relative traversal components (`.` / `..`).
pub(crate) fn validate_binary(binary: &Path) -> Result<String, BridgeError> {
    let Some(s) = binary.to_str() else {
        return Err(BridgeError::InvalidBinary {
            reason: "binary path must be valid UTF-8",
        });
    };
    if s.is_empty() || s.len() > 512 {
        return Err(BridgeError::InvalidBinary {
            reason: "binary path must be 1..=512 bytes",
        });
    }
    if s.starts_with('-') {
        return Err(BridgeError::InvalidBinary {
            reason: "binary path must not start with '-'",
        });
    }
    if s.chars().any(|c| {
        c.is_control()
            || matches!(
                c,
                ';' | '&' | '|' | '$' | '`' | '>' | '<' | '(' | ')' | '{' | '}' | '\n' | '\r'
            )
    }) {
        return Err(BridgeError::InvalidBinary {
            reason: "binary path contains control or shell metacharacters",
        });
    }
    let path = Path::new(s);
    if path.is_absolute() {
        if path
            .components()
            .any(|c| matches!(c, Component::CurDir | Component::ParentDir))
        {
            return Err(BridgeError::InvalidBinary {
                reason: "absolute binary path must not contain '.' or '..'",
            });
        }
        return Ok(s.to_owned());
    }
    if s.contains('/') || s.contains('\\') || s == "." || s == ".." {
        return Err(BridgeError::InvalidBinary {
            reason: "relative binary paths are forbidden; use a bare name or absolute path",
        });
    }
    Ok(s.to_owned())
}

/// Validates an absolute normalized filesystem path (for `ZELLIJ_SOCKET_DIR` or `--cwd`).
///
/// # Errors
///
/// Returns [`BridgeError::InvalidPath`] if `path` is not absolute, not valid
/// UTF-8, contains `.`/`..`, or contains control/NUL characters.
pub(crate) fn validate_abs_path(path: &Path) -> Result<PathBuf, BridgeError> {
    let Some(s) = path.to_str() else {
        return Err(BridgeError::InvalidPath {
            reason: "path must be valid UTF-8",
        });
    };
    if !path.is_absolute() {
        return Err(BridgeError::InvalidPath {
            reason: "path must be absolute",
        });
    }
    if s.len() > 4096 || s.chars().any(|c| c.is_control() || c == '\0') {
        return Err(BridgeError::InvalidPath {
            reason: "path is overlong or contains control characters",
        });
    }
    if path
        .components()
        .any(|c| matches!(c, Component::CurDir | Component::ParentDir))
    {
        return Err(BridgeError::InvalidPath {
            reason: "path must not contain '.' or '..'",
        });
    }
    Ok(path.to_path_buf())
}
