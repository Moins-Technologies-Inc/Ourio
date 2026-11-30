//! Display text sanitization, path redaction, and strict identifier/token validators.
//!
//! Strips terminal escape sequences (ECMA-48 CSI, OSC, DCS, SOS, PM, APC, nF,
//! 2-byte ESC, and 8-bit C1 initiators), ASCII/C1 control characters, zero-width
//! invisible format/filler codepoints, and Unicode BiDi override/isolate controls
//! from untrusted metadata before rendering.

use std::iter::Peekable;
use std::str::Chars;

/// Default maximum character length for sanitized widget labels.
pub const DEFAULT_MAX_LABEL_CHARS: usize = 64;
/// Default maximum character length for sanitized widget values.
pub const DEFAULT_MAX_VALUE_CHARS: usize = 96;
/// Default maximum character length for sanitized custom widget text.
pub const DEFAULT_MAX_CUSTOM_TEXT_CHARS: usize = 160;

pub(crate) fn is_bidi_control(ch: char) -> bool {
    matches!(
        ch,
        '\u{061C}'
            | '\u{200E}'
            | '\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2066}'..='\u{2069}'
    )
}

fn is_c1_control(ch: char) -> bool {
    matches!(ch, '\u{0080}'..='\u{009F}')
}

fn is_invisible_format_or_filler(ch: char) -> bool {
    matches!(
        ch,
        '\u{00AD}'
            | '\u{034F}'
            | '\u{061C}'
            | '\u{115F}'
            | '\u{1160}'
            | '\u{17B4}'
            | '\u{17B5}'
            | '\u{180B}'..='\u{180E}'
            | '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{206F}'
            | '\u{3164}'
            | '\u{FE00}'..='\u{FE0F}'
            | '\u{FEFF}'
            | '\u{FFA0}'
            | '\u{FFF9}'..='\u{FFFB}'
            | '\u{E0000}'..='\u{E007F}'
            | '\u{E0100}'..='\u{E01EF}'
    )
}

enum StringSeqOutcome {
    Done,
    NewEsc,
}

fn consume_csi(chars: &mut Peekable<Chars<'_>>) {
    while let Some(&next) = chars.peek() {
        if next == '\x1b' {
            // Break cleanly on embedded ESC so the outer loop parses the new sequence.
            break;
        }
        if matches!(next, '\x18' | '\x1a') {
            let _ = chars.next();
            break;
        }
        if ('@'..='~').contains(&next) {
            let _ = chars.next();
            break;
        }
        if (' '..='?').contains(&next) {
            let _ = chars.next();
            continue;
        }
        break;
    }
}

fn consume_string_sequence(chars: &mut Peekable<Chars<'_>>) -> StringSeqOutcome {
    while let Some(next) = chars.next() {
        if matches!(next, '\x07' | '\u{9C}' | '\x18' | '\x1a') {
            return StringSeqOutcome::Done;
        }
        if next == '\x1b' {
            if chars.peek() == Some(&'\\') {
                let _ = chars.next();
                return StringSeqOutcome::Done;
            }
            // Abort cleanly on unexpected ESC and let caller parse the new ESC sequence.
            return StringSeqOutcome::NewEsc;
        }
    }
    StringSeqOutcome::Done
}

fn consume_esc_sequence(chars: &mut Peekable<Chars<'_>>) {
    loop {
        match chars.peek().copied() {
            Some('[') => {
                let _ = chars.next();
                consume_csi(chars);
                break;
            }
            Some(']' | 'P' | 'X' | '^' | '_') => {
                let _ = chars.next();
                match consume_string_sequence(chars) {
                    StringSeqOutcome::Done => break,
                    StringSeqOutcome::NewEsc => continue,
                }
            }
            Some(c) if (' '..='/').contains(&c) => {
                // ECMA-48 nF sequence: 0x20..=0x2F* + 0x30..=0x7E
                while let Some(&mid) = chars.peek() {
                    if (' '..='/').contains(&mid) {
                        let _ = chars.next();
                    } else {
                        break;
                    }
                }
                if let Some(&final_byte) = chars.peek()
                    && ('0'..='~').contains(&final_byte)
                {
                    let _ = chars.next();
                }
                break;
            }
            Some('\x1b') => {
                let _ = chars.next();
                continue;
            }
            Some(c) if ('0'..='~').contains(&c) => {
                let _ = chars.next();
                break;
            }
            Some(_) | None => break,
        }
    }
}

/// Sanitizes untrusted display text for safe terminal sidebar and status-bar rendering.
///
/// Strips ECMA-48 CSI/OSC/DCS/SOS/PM/APC/nF/ESC and 8-bit C1 escape sequences,
/// C0/C1 control characters, NUL bytes, zero-width/invisible format/filler
/// codepoints, and Unicode BiDi override/isolate characters; collapses
/// whitespace to single spaces; and truncates to at most `max_chars` Unicode
/// scalar values (appending `…` when truncated).
///
/// # Examples
///
/// ```
/// use ourio_widgets::sanitize_display_text;
///
/// let clean = sanitize_display_text("\x1b[31mSong\x1b[0m\n\u{202E}Title", 32);
/// assert_eq!(clean, "Song Title");
/// ```
#[must_use]
pub fn sanitize_display_text(raw: &str, max_chars: usize) -> String {
    if max_chars == 0 || raw.is_empty() {
        return String::new();
    }

    let mut stripped = String::with_capacity(raw.len().min(max_chars.saturating_mul(4)));
    let mut chars = raw.chars().peekable();

    while let Some(ch) = chars.next() {
        if ch == '\x1b' {
            consume_esc_sequence(&mut chars);
            continue;
        }
        if ch == '\u{9B}' {
            consume_csi(&mut chars);
            continue;
        }
        if matches!(ch, '\u{90}' | '\u{98}' | '\u{9D}' | '\u{9E}' | '\u{9F}') {
            if matches!(
                consume_string_sequence(&mut chars),
                StringSeqOutcome::NewEsc
            ) {
                consume_esc_sequence(&mut chars);
            }
            continue;
        }

        if matches!(ch, '\n' | '\r' | '\t') {
            stripped.push(' ');
            continue;
        }

        if ch.is_control()
            || is_c1_control(ch)
            || is_bidi_control(ch)
            || is_invisible_format_or_filler(ch)
        {
            continue;
        }

        stripped.push(ch);
    }

    // Collapse runs of whitespace and trim ends
    let mut collapsed = String::with_capacity(stripped.len());
    let mut prev_space = true;
    for ch in stripped.chars() {
        if ch.is_whitespace() {
            if !prev_space {
                collapsed.push(' ');
                prev_space = true;
            }
        } else {
            collapsed.push(ch);
            prev_space = false;
        }
    }
    if collapsed.ends_with(' ') {
        collapsed.pop();
    }

    let total_chars = collapsed.chars().count();
    if total_chars <= max_chars {
        return collapsed;
    }

    if max_chars == 1 {
        return collapsed.chars().take(1).collect();
    }

    let mut truncated: String = collapsed.chars().take(max_chars - 1).collect();
    truncated.push('…');
    truncated
}

fn is_path_delim(ch: char) -> bool {
    ch.is_whitespace()
        || matches!(
            ch,
            '"' | '\'' | ',' | ']' | '}' | ')' | '>' | ';' | ':' | '\\'
        )
}

/// Redacts personal home directory prefixes (`/home/<user>`, `/var/home/<user>`,
/// `/Users/<user>`, `/root`) and `file://...` URIs from diagnostic, provenance,
/// and preview strings.
pub(crate) fn redact_home_paths(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;

    while !rest.is_empty() {
        if let Some(after_scheme) = rest.strip_prefix("file://") {
            let skip_len = after_scheme
                .find(is_path_delim)
                .unwrap_or(after_scheme.len());
            out.push_str("<redacted-uri>");
            rest = after_scheme.get(skip_len..).unwrap_or("");
            continue;
        }

        let home_prefix = ["/var/home/", "/home/", "/Users/"]
            .into_iter()
            .find_map(|prefix| rest.strip_prefix(prefix));
        if let Some(after_prefix) = home_prefix {
            let user_len = after_prefix
                .find(|c: char| c == '/' || is_path_delim(c))
                .unwrap_or(after_prefix.len());
            out.push('~');
            rest = after_prefix.get(user_len..).unwrap_or("");
            continue;
        }

        if let Some(after_root) = rest.strip_prefix("/root") {
            let boundary = after_root
                .chars()
                .next()
                .is_none_or(|c| c == '/' || is_path_delim(c));
            if boundary {
                out.push('~');
                rest = after_root;
                continue;
            }
        }

        if let Some(ch) = rest.chars().next() {
            out.push(ch);
            rest = rest.get(ch.len_utf8()..).unwrap_or("");
        } else {
            break;
        }
    }

    out
}

/// Validates a widget identifier against the `IdentifierPattern` contract
/// (`[A-Za-z0-9][A-Za-z0-9._-]*`, length `1..=64`, no `".."`).
///
/// # Examples
///
/// ```
/// use ourio_widgets::is_valid_widget_id;
///
/// assert!(is_valid_widget_id("spotify-media"));
/// assert!(!is_valid_widget_id("../escape"));
/// assert!(!is_valid_widget_id("bad widget"));
/// ```
#[must_use]
pub fn is_valid_widget_id(id: &str) -> bool {
    let len = id.len();
    if len == 0 || len > 64 || id.contains("..") {
        return false;
    }
    let mut chars = id.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !first.is_ascii_alphanumeric() {
        return false;
    }
    chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// Validates a semantic theme token name (`[a-z][a-z0-9._-]*`, length `1..=64`, no `".."`).
///
/// # Examples
///
/// ```
/// use ourio_widgets::is_valid_theme_token;
///
/// assert!(is_valid_theme_token("widget.accent.primary"));
/// assert!(!is_valid_theme_token("Bad Token"));
/// ```
#[must_use]
pub fn is_valid_theme_token(token: &str) -> bool {
    let len = token.len();
    if len == 0 || len > 64 || token.contains("..") {
        return false;
    }
    let mut chars = token.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !first.is_ascii_lowercase() {
        return false;
    }
    chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-'))
}

pub(crate) fn is_valid_bluetooth_address(address: &str) -> bool {
    let bytes = address.as_bytes();
    if bytes.len() != 17 {
        return false;
    }
    bytes.iter().enumerate().all(|(idx, byte)| {
        if idx % 3 == 2 {
            *byte == b':'
        } else {
            byte.is_ascii_hexdigit()
        }
    })
}

pub(crate) fn is_valid_cli_operand(operand: &str) -> bool {
    !operand.is_empty()
        && operand.trim() == operand
        && !operand.starts_with('-')
        && !operand
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || is_bidi_control(c))
}
