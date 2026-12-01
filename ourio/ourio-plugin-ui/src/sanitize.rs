//! ANSI/C1/Bidi string sanitization and semantic theme token validation.

use ourio_plugin_bridge::{
    BridgeEnvelope, ThemeToken, UiRequest, sanitize_multiline, sanitize_single_line,
};

use crate::error::UiSurfaceError;

/// Allowed semantic theme token namespaces.
const ALLOWED_THEME_NAMESPACES: &[&str] = &[
    "bg",
    "fg",
    "accent",
    "border",
    "status",
    "selection",
    "cursor",
    "tab",
    "surface",
];

/// Maximum length of the sub-key following the semantic namespace dot.
const MAX_THEME_SUBKEY_LEN: usize = 48;

/// Strips ECMA-48 CSI (`ESC [` / `U+009B`), control strings (`OSC`, `DCS`,
/// `SOS`, `PM`, `APC` in both 7-bit `ESC ]/P/X/^/_` and 8-bit C1 forms),
/// `nF` sequences (`ESC` + `0x20..=0x2F`+ + `0x30..=0x7E`), and two-byte
/// `ESC` sequences from `input`.
///
/// # Examples
///
/// ```
/// use ourio_plugin_ui::strip_ansi_escape_sequences;
///
/// assert_eq!(
///     strip_ansi_escape_sequences("\u{001B}[31mError\u{001B}[0m"),
///     "Error"
/// );
/// ```
#[must_use]
pub fn strip_ansi_escape_sequences(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();

    while let Some(ch) = chars.next() {
        match ch {
            '\u{001B}' => match chars.peek().copied() {
                Some('[') => {
                    let _ = chars.next();
                    consume_csi(&mut chars);
                }
                Some(']' | 'P' | 'X' | '^' | '_') => {
                    let _ = chars.next();
                    consume_control_string(&mut chars);
                }
                Some(next) if ('\u{0020}'..='\u{002F}').contains(&next) => {
                    let _ = chars.next();
                    consume_nf(&mut chars);
                }
                Some(next) if ('\u{0030}'..='\u{007E}').contains(&next) => {
                    let _ = chars.next();
                }
                _ => {}
            },
            '\u{009B}' => consume_csi(&mut chars),
            '\u{0090}' | '\u{0098}' | '\u{009D}' | '\u{009E}' | '\u{009F}' => {
                consume_control_string(&mut chars);
            }
            other => out.push(other),
        }
    }

    out
}

fn consume_csi<I: Iterator<Item = char>>(chars: &mut std::iter::Peekable<I>) {
    // ECMA-48 CSI parameter bytes: 0x30..=0x3F
    while let Some(&ch) = chars.peek() {
        if ('\u{0030}'..='\u{003F}').contains(&ch) {
            let _ = chars.next();
        } else {
            break;
        }
    }
    // ECMA-48 CSI intermediate bytes: 0x20..=0x2F
    while let Some(&ch) = chars.peek() {
        if ('\u{0020}'..='\u{002F}').contains(&ch) {
            let _ = chars.next();
        } else {
            break;
        }
    }
    // Final byte 0x40..=0x7E (or CAN/SUB abort); leave embedded ESC for outer loop
    if let Some(&ch) = chars.peek()
        && (('\u{0040}'..='\u{007E}').contains(&ch)
            || matches!(ch, '\u{0018}' | '\u{001A}'))
    {
        let _ = chars.next();
    }
}

fn consume_control_string<I: Iterator<Item = char>>(chars: &mut std::iter::Peekable<I>) {
    while let Some(ch) = chars.next() {
        if matches!(ch, '\u{0007}' | '\u{0018}' | '\u{001A}' | '\u{009C}') {
            break;
        }
        if ch == '\u{001B}' && chars.peek() == Some(&'\\') {
            let _ = chars.next();
            break;
        }
    }
}

fn consume_nf<I: Iterator<Item = char>>(chars: &mut std::iter::Peekable<I>) {
    while let Some(&ch) = chars.peek() {
        if ('\u{0020}'..='\u{002F}').contains(&ch) {
            let _ = chars.next();
        } else {
            break;
        }
    }
    if let Some(&ch) = chars.peek()
        && ('\u{0030}'..='\u{007E}').contains(&ch)
    {
        let _ = chars.next();
    }
}

/// Returns `true` when `ch` is a non-visible blank filler, joiner, variation
/// selector, or invisible format character.
#[must_use]
const fn is_invisible_ui_char(ch: char) -> bool {
    matches!(
        ch as u32,
        0x00AD
            | 0x034F
            | 0x061C
            | 0x115F..=0x1160
            | 0x17B4..=0x17B5
            | 0x180B..=0x180F
            | 0x200B..=0x200F
            | 0x2028..=0x202E
            | 0x2060..=0x206F
            | 0x2800
            | 0x3164
            | 0xFE00..=0xFE0F
            | 0xFEFF
            | 0xFFA0
            | 0xE0000..=0xE007F
            | 0xE0100..=0xE01EF
    )
}

/// Returns `true` when `value` contains at least one visible, non-whitespace,
/// non-control, non-filler Unicode scalar.
#[must_use]
pub(crate) fn has_visible_ui_text(value: &str) -> bool {
    value
        .chars()
        .any(|ch| !ch.is_whitespace() && !ch.is_control() && !is_invisible_ui_char(ch))
}

/// Strips ANSI/C1 escape sequences from UI display string fields inside a
/// parsed [`BridgeEnvelope`] before passing it to `ourio-plugin-bridge`.
///
/// Identifiers, protocol strings, theme token keys/values, URLs, and raw pane
/// stdin payloads are intentionally left untouched so the bridge gate still
/// rejects forbidden characters in those fields.
pub(crate) fn strip_ansi_from_envelope(envelope: &mut BridgeEnvelope) {
    match &mut envelope.payload {
        UiRequest::ShowMenu { title, items, .. } => {
            *title = strip_ansi_escape_sequences(title);
            for item in items {
                item.label = strip_ansi_escape_sequences(&item.label);
                if let Some(shortcut) = item.shortcut.as_mut() {
                    *shortcut = strip_ansi_escape_sequences(shortcut);
                }
            }
        }
        UiRequest::ShowDialog {
            title,
            body,
            actions,
            ..
        } => {
            *title = strip_ansi_escape_sequences(title);
            *body = strip_ansi_escape_sequences(body);
            for action in actions {
                action.label = strip_ansi_escape_sequences(&action.label);
            }
        }
        UiRequest::SetToolbarButton { label, tooltip, .. } => {
            *label = strip_ansi_escape_sequences(label);
            if let Some(tip) = tooltip.as_mut() {
                *tip = strip_ansi_escape_sequences(tip);
            }
        }
        UiRequest::RegisterSidebarPanel { title, .. } => {
            *title = strip_ansi_escape_sequences(title);
        }
        UiRequest::UpdateSidebarPanel { title, body, .. } => {
            if let Some(t) = title.as_mut() {
                *t = strip_ansi_escape_sequences(t);
            }
            *body = strip_ansi_escape_sequences(body);
        }
        UiRequest::SetStatusWidget { text, tooltip, .. } => {
            *text = strip_ansi_escape_sequences(text);
            if let Some(tip) = tooltip.as_mut() {
                *tip = strip_ansi_escape_sequences(tip);
            }
        }
        UiRequest::RegisterCommandPaletteEntry {
            title, subtitle, ..
        } => {
            *title = strip_ansi_escape_sequences(title);
            if let Some(sub) = subtitle.as_mut() {
                *sub = strip_ansi_escape_sequences(sub);
            }
        }
        UiRequest::SendNotification { title, body, .. } => {
            *title = strip_ansi_escape_sequences(title);
            *body = strip_ansi_escape_sequences(body);
        }
        UiRequest::OpenFilePicker { title, .. } => {
            *title = strip_ansi_escape_sequences(title);
        }
        UiRequest::RegisterThemeExtension { name, .. } => {
            *name = strip_ansi_escape_sequences(name);
        }
        UiRequest::InvokeWorkspaceAction { .. }
        | UiRequest::WriteClipboard { .. }
        | UiRequest::OpenTerminalOrPlugin { .. }
        | UiRequest::WritePaneStdin { .. }
        | UiRequest::OpenWebRequest { .. }
        | UiRequest::SubscribePipeEvents { .. }
        | UiRequest::DispatchPluginMessage { .. }
        | UiRequest::ExposeLocalWebPanel { .. }
        | UiRequest::RegisterInputInterceptor { .. }
        | UiRequest::ReadPaneSnapshot { .. }
        | UiRequest::ReadSessionEnv { .. } => {}
    }
}

/// Strips ANSI/C1 escape sequences and applies `ourio-plugin-bridge`
/// single-line C0/C1/Bidi/Cf and combining-mark sanitization.
///
/// # Examples
///
/// ```
/// use ourio_plugin_ui::sanitize_ui_single_line;
///
/// assert_eq!(
///     sanitize_ui_single_line("\u{001B}[32mOK\u{001B}[0m\u{202E}", 64),
///     "OK"
/// );
/// ```
#[must_use]
pub fn sanitize_ui_single_line(input: &str, max_chars: usize) -> String {
    let stripped = strip_ansi_escape_sequences(input);
    sanitize_single_line(&stripped, max_chars)
}

/// Strips ANSI/C1 escape sequences and applies `ourio-plugin-bridge`
/// multi-line C0/C1/Bidi/Cf and combining-mark sanitization (preserving `\n`).
///
/// # Examples
///
/// ```
/// use ourio_plugin_ui::sanitize_ui_multiline;
///
/// assert_eq!(
///     sanitize_ui_multiline("\u{001B}[1mLine 1\u{001B}[0m\nLine 2", 64),
///     "Line 1\nLine 2"
/// );
/// ```
#[must_use]
pub fn sanitize_ui_multiline(input: &str, max_chars: usize) -> String {
    let stripped = strip_ansi_escape_sequences(input);
    sanitize_multiline(&stripped, max_chars)
}

/// Returns `true` when `key` is an allowed semantic theme token key
/// (`<namespace>.<name>` with an allow-listed namespace and lowercase
/// `[a-z][a-z0-9_]*` name).
///
/// # Examples
///
/// ```
/// use ourio_plugin_ui::is_allowed_semantic_token_key;
///
/// assert!(is_allowed_semantic_token_key("bg.primary"));
/// assert!(is_allowed_semantic_token_key("accent.secondary"));
/// assert!(!is_allowed_semantic_token_key("custom.raw_css"));
/// assert!(!is_allowed_semantic_token_key("bg.primary;color:red"));
/// ```
#[must_use]
pub fn is_allowed_semantic_token_key(key: &str) -> bool {
    let Some((namespace, subkey)) = key.split_once('.') else {
        return false;
    };
    if !ALLOWED_THEME_NAMESPACES.contains(&namespace) {
        return false;
    }
    let bytes = subkey.as_bytes();
    let Some(&first) = bytes.first() else {
        return false;
    };
    bytes.len() <= MAX_THEME_SUBKEY_LEN
        && first.is_ascii_lowercase()
        && bytes
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'_')
}

/// Returns `true` when `value` is a strict hex color literal (`#RGB`,
/// `#RRGGBB`, or `#RRGGBBAA`), rejecting raw CSS, functions, and scripts.
///
/// # Examples
///
/// ```
/// use ourio_plugin_ui::is_valid_hex_color;
///
/// assert!(is_valid_hex_color("#0b0f19"));
/// assert!(is_valid_hex_color("#fff"));
/// assert!(is_valid_hex_color("#38bdf8ff"));
/// assert!(!is_valid_hex_color("url(https://example.com)"));
/// assert!(!is_valid_hex_color("var(--bg)"));
/// ```
#[must_use]
pub fn is_valid_hex_color(value: &str) -> bool {
    let Some(hex) = value.strip_prefix('#') else {
        return false;
    };
    matches!(hex.len(), 3 | 6 | 8) && hex.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Validates a [`ThemeToken`] against the semantic key allow-list and strict
/// hex color format, rejecting raw CSS or code.
///
/// # Errors
///
/// Returns [`UiSurfaceError::InvalidThemeToken`] if the token key is outside
/// the allowed semantic namespaces or the value is not a valid hex color.
///
/// # Examples
///
/// ```
/// use ourio_plugin_bridge::ThemeToken;
/// use ourio_plugin_ui::validate_theme_token;
///
/// let ok = ThemeToken {
///     key: "fg.primary".to_owned(),
///     value: "#e2e8f0".to_owned(),
/// };
/// assert!(validate_theme_token(&ok).is_ok());
/// ```
pub fn validate_theme_token(token: &ThemeToken) -> Result<(), UiSurfaceError> {
    if !is_allowed_semantic_token_key(&token.key) {
        return Err(UiSurfaceError::InvalidThemeToken {
            reason: "theme token key is outside allowed semantic namespaces",
        });
    }
    if !is_valid_hex_color(&token.value) {
        return Err(UiSurfaceError::InvalidThemeToken {
            reason: "theme token value must be a strict #RGB, #RRGGBB, or #RRGGBBAA hex color",
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_csi_osc_dcs_sos_pm_apc_nf_and_c1_sequences() {
        assert_eq!(
            strip_ansi_escape_sequences("\u{001B}[38;5;196mRed\u{001B}[0m"),
            "Red"
        );
        assert_eq!(
            strip_ansi_escape_sequences("\u{001B}[1 qCursor\u{001B}[31\u{001B}[0mSafe"),
            "CursorSafe"
        );
        assert_eq!(
            strip_ansi_escape_sequences("\u{001B}]0;window title\u{0007}Body"),
            "Body"
        );
        assert_eq!(
            strip_ansi_escape_sequences("\u{001B}]2;st-terminated\u{001B}\\Clean"),
            "Clean"
        );
        assert_eq!(
            strip_ansi_escape_sequences(
                "\u{001B}Pdcs\u{001B}\\A\u{001B}Xsos\u{009C}B\u{001B}^pm\u{0018}C\u{001B}_apc\u{001A}D"
            ),
            "ABCD"
        );
        assert_eq!(
            strip_ansi_escape_sequences(
                "\u{0090}dcs\u{009C}1\u{0098}sos\u{0007}2\u{009D}osc\u{001B}\\3\u{009E}pm\u{0018}4\u{009F}apc\u{001A}5"
            ),
            "12345"
        );
        assert_eq!(
            strip_ansi_escape_sequences("\u{001B}(BPlain\u{001B})0"),
            "Plain"
        );
        assert_eq!(strip_ansi_escape_sequences("\u{009B}2JHello"), "Hello");
    }

    #[test]
    fn rejects_non_hex_theme_values_and_css_injection() {
        for bad in [
            "red",
            "rgb(0,0,0)",
            "var(--bg)",
            "url(javascript:alert(1))",
            "#12345",
            "#gggggg",
            "#112233; color: red",
        ] {
            assert!(!is_valid_hex_color(bad), "expected rejection for {bad}");
        }
    }
}
