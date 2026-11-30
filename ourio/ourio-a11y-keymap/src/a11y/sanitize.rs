//! Control, ANSI CSI/OSC, and bidi character sanitization for accessibility text.

use std::collections::VecDeque;

/// Maximum number of Unicode scalar values retained for single-line labels.
pub const MAX_LABEL_CHARS: usize = 256;

/// Maximum number of Unicode scalar values retained for terminal pane text snapshots.
pub const MAX_PANE_TEXT_CHARS: usize = 4096;

const fn is_bidi_control(ch: char) -> bool {
    matches!(
        ch,
        '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'
    )
}

const fn is_c0_or_c1_or_del(ch: char) -> bool {
    matches!(ch, '\u{0000}'..='\u{001F}' | '\u{007F}'..='\u{009F}')
}

const fn is_csi_final(ch: char) -> bool {
    matches!(ch, '\u{0040}'..='\u{007E}')
}

const fn is_esc_intermediate(ch: char) -> bool {
    matches!(ch, '\u{0020}'..='\u{002F}')
}

const fn is_esc_final(ch: char) -> bool {
    matches!(ch, '\u{0030}'..='\u{007E}')
}

/// Consume ANSI CSI, OSC, or ISO-2022 2-byte/intermediate ESC sequences starting at `ch`.
fn skip_ansi_sequence(ch: char, chars: &mut std::iter::Peekable<std::str::Chars<'_>>) -> bool {
    match ch {
        '\u{001B}' => match chars.peek().copied() {
            // 7-bit CSI: ESC [ ... <final 0x40..=0x7E>
            Some('[') => {
                chars.next();
                for next in chars.by_ref() {
                    if is_csi_final(next) {
                        break;
                    }
                }
                true
            }
            // 7-bit OSC: ESC ] ... (BEL | ESC \ | ST)
            Some(']') => {
                chars.next();
                consume_osc_body(chars);
                true
            }
            // ISO-2022 2-byte / intermediate ESC sequences:
            // ESC <0+ intermediates 0x20..=0x2F> <final 0x30..=0x7E> (e.g. ESC ( B)
            Some(next) if is_esc_intermediate(next) || is_esc_final(next) => {
                while let Some(&c) = chars.peek() {
                    if is_esc_intermediate(c) {
                        chars.next();
                    } else {
                        break;
                    }
                }
                if let Some(&c) = chars.peek()
                    && is_esc_final(c)
                {
                    chars.next();
                }
                true
            }
            _ => false,
        },
        // 8-bit CSI: 0x9B ... <final 0x40..=0x7E>
        '\u{009B}' => {
            for next in chars.by_ref() {
                if is_csi_final(next) {
                    break;
                }
            }
            true
        }
        // 8-bit OSC: 0x9D ... (BEL | ESC \ | ST)
        '\u{009D}' => {
            consume_osc_body(chars);
            true
        }
        _ => false,
    }
}

fn consume_osc_body(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) {
    while let Some(next) = chars.next() {
        if next == '\u{0007}' || next == '\u{009C}' {
            break;
        }
        if next == '\u{001B}' && chars.peek() == Some(&'\\') {
            chars.next();
            break;
        }
    }
}

/// Sanitize a single-line accessibility label by stripping CSI/OSC, C0/C1/DEL, and bidi controls.
///
/// Retains at most [`MAX_LABEL_CHARS`] Unicode scalar values.
///
/// # Example
///
/// ```
/// use ourio_a11y_keymap::a11y::sanitize_label;
///
/// assert_eq!(sanitize_label("Tab \x1b[31mRed\x1b[0m"), "Tab Red");
/// ```
#[must_use]
pub fn sanitize_label(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len().min(MAX_LABEL_CHARS));
    let mut count = 0_usize;
    let mut chars = raw.chars().peekable();

    while let Some(ch) = chars.next() {
        if count >= MAX_LABEL_CHARS {
            break;
        }
        if skip_ansi_sequence(ch, &mut chars) {
            continue;
        }
        if is_bidi_control(ch) {
            continue;
        }
        if matches!(ch, '\n' | '\r' | '\t') {
            out.push(' ');
            count += 1;
            continue;
        }
        if is_c0_or_c1_or_del(ch) {
            continue;
        }
        out.push(ch);
        count += 1;
    }

    out
}

/// Sanitize multiline terminal text by stripping CSI/OSC, disallowed controls, and bidi characters.
///
/// When the sanitized text exceeds [`MAX_PANE_TEXT_CHARS`], the trailing (most recent)
/// [`MAX_PANE_TEXT_CHARS`] Unicode scalar values are retained.
///
/// # Example
///
/// ```
/// use ourio_a11y_keymap::a11y::sanitize_pane_text;
///
/// assert_eq!(sanitize_pane_text("\x1b[32mok\x1b[0m\nready"), "ok\nready");
/// ```
#[must_use]
pub fn sanitize_pane_text(raw: &str) -> String {
    let mut ring: VecDeque<char> = VecDeque::with_capacity(raw.len().min(MAX_PANE_TEXT_CHARS));
    let mut chars = raw.chars().peekable();

    while let Some(ch) = chars.next() {
        if skip_ansi_sequence(ch, &mut chars) {
            continue;
        }
        if is_bidi_control(ch) {
            continue;
        }
        if !matches!(ch, '\n' | '\t') && is_c0_or_c1_or_del(ch) {
            continue;
        }
        if ring.len() == MAX_PANE_TEXT_CHARS {
            ring.pop_front();
        }
        ring.push_back(ch);
    }

    ring.into_iter().collect()
}
