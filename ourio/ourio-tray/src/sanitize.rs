//! Text sanitization and UTF-8 char-boundary truncation for tray labels and OS notifications.
//!
//! Strips ANSI CSI/OSC/DCS/APC/PM/SOS escape sequences, C0/DEL/C1 control characters,
//! Unicode bidirectional overrides, and invisible format/tag characters before any text
//! reaches a Wayland tray host or desktop notification daemon.

use std::iter::Peekable;
use std::str::Chars;

/// Default maximum character count for notification summaries/titles.
pub const MAX_TITLE_CHARS: usize = 128;

/// Default maximum character count for notification bodies.
pub const MAX_BODY_CHARS: usize = 512;

/// Default maximum character count for dbusmenu item labels.
pub const MAX_LABEL_CHARS: usize = 96;

/// Sanitizes a notification summary/title into a clean single-line string truncated to
/// [`MAX_TITLE_CHARS`].
///
/// # Examples
///
/// ```
/// use ourio_tray::sanitize_title;
///
/// assert_eq!(sanitize_title("\x1b[31mAlert\x1b[0m\r\nReady"), "Alert Ready");
/// ```
#[must_use]
pub fn sanitize_title(input: &str) -> String {
    sanitize_single_line(input, MAX_TITLE_CHARS)
}

/// Sanitizes a notification body, preserving normalized `\n` line breaks and truncating
/// cleanly on UTF-8 character boundaries to [`MAX_BODY_CHARS`].
///
/// # Examples
///
/// ```
/// use ourio_tray::sanitize_body;
///
/// assert_eq!(sanitize_body("Line 1\r\n\x1b[32mLine 2\x1b[0m"), "Line 1\nLine 2");
/// ```
#[must_use]
pub fn sanitize_body(input: &str) -> String {
    sanitize_multiline(input, MAX_BODY_CHARS)
}

/// Sanitizes a tray or dbusmenu label into a clean single-line string truncated to
/// `max_chars`.
///
/// # Examples
///
/// ```
/// use ourio_tray::sanitize_label;
///
/// assert_eq!(sanitize_label("dev-main\u{202E}", 32), "dev-main");
/// ```
#[must_use]
pub fn sanitize_label(input: &str, max_chars: usize) -> String {
    sanitize_single_line(input, max_chars)
}

/// Escapes `&`, `<`, and `>` so untrusted notification bodies cannot inject Pango/HTML
/// markup links when the desktop notification daemon supports `body-markup`.
///
/// # Examples
///
/// ```
/// use ourio_tray::escape_notification_markup;
///
/// assert_eq!(
///     escape_notification_markup("<a href=\"x\">click</a> & go"),
///     "&lt;a href=\"x\"&gt;click&lt;/a&gt; &amp; go"
/// );
/// ```
#[must_use]
pub fn escape_notification_markup(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            other => out.push(other),
        }
    }
    out
}

/// Escapes `'_'` as `"__"` for `com.canonical.dbusmenu` wire labels so underscores are not
/// interpreted as mnemonic accelerators by tray hosts.
///
/// # Examples
///
/// ```
/// use ourio_tray::escape_dbusmenu_label;
///
/// assert_eq!(escape_dbusmenu_label("dev_main"), "dev__main");
/// ```
#[must_use]
pub fn escape_dbusmenu_label(label: &str) -> String {
    label.replace('_', "__")
}

/// Truncates `input` to at most `max_chars` Unicode scalar values, appending `'…'` if
/// truncation occurred.
///
/// # Examples
///
/// ```
/// use ourio_tray::truncate_chars;
///
/// assert_eq!(truncate_chars("abcdef", 4), "abc…");
/// assert_eq!(truncate_chars("abc", 4), "abc");
/// ```
#[must_use]
pub fn truncate_chars(input: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    let mut chars = input.chars();
    let mut out = String::new();
    let keep = max_chars.saturating_sub(1);
    for _ in 0..keep {
        match chars.next() {
            Some(ch) => out.push(ch),
            None => return out,
        }
    }
    match chars.next() {
        None => out,
        Some(last_if_exact) => {
            if chars.next().is_none() {
                out.push(last_if_exact);
            } else {
                out.push('…');
            }
            out
        }
    }
}

fn sanitize_single_line(input: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    let limit = max_chars.saturating_add(1);
    let mut out = String::with_capacity(input.len().min(limit.saturating_mul(4)));
    let mut chars = input.chars().peekable();
    let mut pending_space = false;
    let mut count: usize = 0;

    while let Some(ch) = chars.next() {
        if consume_escape_if_present(ch, &mut chars) {
            continue;
        }
        if matches!(ch, '\r' | '\n' | '\t' | ' ' | '\u{2028}' | '\u{2029}') {
            if !out.is_empty() {
                pending_space = true;
            }
            continue;
        }
        if is_disallowed_char(ch) {
            continue;
        }
        if pending_space {
            out.push(' ');
            pending_space = false;
            count = count.saturating_add(1);
            if count >= limit {
                break;
            }
        }
        out.push(ch);
        count = count.saturating_add(1);
        if count >= limit {
            break;
        }
    }

    truncate_chars(&out, max_chars)
}

fn sanitize_multiline(input: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    let limit = max_chars.saturating_add(1);
    let mut out = String::with_capacity(input.len().min(limit.saturating_mul(4)));
    let mut chars = input.chars().peekable();
    let mut count: usize = 0;

    while let Some(ch) = chars.next() {
        if consume_escape_if_present(ch, &mut chars) {
            continue;
        }
        let emitted = match ch {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    let _ = chars.next();
                }
                Some('\n')
            }
            '\n' | '\u{2028}' | '\u{2029}' => Some('\n'),
            '\t' => Some(' '),
            other if is_disallowed_char(other) => None,
            other => Some(other),
        };
        if let Some(emitted_ch) = emitted {
            out.push(emitted_ch);
            count = count.saturating_add(1);
            if count >= limit {
                break;
            }
        }
    }

    truncate_chars(&out, max_chars)
}

fn consume_escape_if_present(ch: char, chars: &mut Peekable<Chars<'_>>) -> bool {
    match ch {
        '\x1b' => {
            match chars.peek().copied() {
                Some('[') => {
                    let _ = chars.next();
                    consume_csi(chars);
                }
                Some(']' | 'P' | '_' | '^' | 'X') => {
                    let _ = chars.next();
                    consume_string_terminated(chars);
                }
                Some(next) if ('\x20'..='\x2F').contains(&next) => {
                    // ECMA-48 nF sequence: intermediate bytes 0x20..=0x2F then final 0x30..=0x7E.
                    while let Some(&mid) = chars.peek() {
                        if ('\x20'..='\x2F').contains(&mid) {
                            let _ = chars.next();
                        } else {
                            break;
                        }
                    }
                    if let Some(&final_ch) = chars.peek()
                        && ('\x30'..='\x7E').contains(&final_ch)
                    {
                        let _ = chars.next();
                    }
                }
                Some(next) if ('\x30'..='\x7E').contains(&next) => {
                    // Single-character Fp/Fe/Fs escape sequence.
                    let _ = chars.next();
                }
                Some(_) | None => {}
            }
            true
        }
        '\u{009B}' => {
            consume_csi(chars);
            true
        }
        '\u{009D}' | '\u{0090}' | '\u{0098}' | '\u{009E}' | '\u{009F}' => {
            consume_string_terminated(chars);
            true
        }
        _ => false,
    }
}

fn consume_csi(chars: &mut Peekable<Chars<'_>>) {
    // ECMA-48 §5.4: parameter bytes 0x30..=0x3F
    while let Some(&next) = chars.peek() {
        if ('\x30'..='\x3F').contains(&next) {
            let _ = chars.next();
        } else {
            break;
        }
    }
    // ECMA-48 §5.4: intermediate bytes 0x20..=0x2F
    while let Some(&next) = chars.peek() {
        if ('\x20'..='\x2F').contains(&next) {
            let _ = chars.next();
        } else {
            break;
        }
    }
    // ECMA-48 §5.4: optional final byte 0x40..=0x7E (do not consume non-CSI chars)
    if let Some(&next) = chars.peek()
        && ('\x40'..='\x7E').contains(&next)
    {
        let _ = chars.next();
    }
}

fn consume_string_terminated(chars: &mut Peekable<Chars<'_>>) {
    while let Some(next) = chars.next() {
        match next {
            '\x07' | '\u{009C}' => break,
            '\x1b' if chars.peek() == Some(&'\\') => {
                let _ = chars.next();
                break;
            }
            _ => {}
        }
    }
}

pub(crate) fn is_disallowed_char(ch: char) -> bool {
    let code = ch as u32;
    // C0 controls, DEL, and C1 controls
    if code <= 0x1F || (0x7F..=0x9F).contains(&code) {
        return true;
    }
    // Line/paragraph separators, Unicode bidirectional controls/isolates/overrides,
    // zero-width/invisible formatters, BOM, annotations, tags
    matches!(
        code,
        0x00AD
            | 0x061C
            | 0x180E
            | 0x200B..=0x200F
            | 0x2028..=0x202E
            | 0x2060..=0x206F
            | 0xFEFF
            | 0xFFF9..=0xFFFB
            | 0xE0000..=0xE007F
    )
}
