//! Shared control, Unicode bidi/zero-width, and VT/ANSI escape sanitization helpers.

use std::iter::Peekable;
use std::str::CharIndices;

struct CharCursor<'a> {
    iter: Peekable<CharIndices<'a>>,
}

impl<'a> CharCursor<'a> {
    fn new(s: &'a str) -> Self {
        Self {
            iter: s.char_indices().peekable(),
        }
    }

    fn next_indexed(&mut self) -> Option<(usize, char)> {
        self.iter.next()
    }

    fn next_char(&mut self) -> Option<char> {
        self.iter.next().map(|(_, ch)| ch)
    }

    fn peek_char(&mut self) -> Option<char> {
        self.iter.peek().map(|&(_, ch)| ch)
    }

    fn peek_second_char(&self) -> Option<char> {
        let mut lookahead = self.iter.clone();
        lookahead.next()?;
        lookahead.peek().map(|&(_, ch)| ch)
    }
}

/// Sanitized text paired with byte-offset maps back to the original input string.
pub(crate) struct MappedSanitizedText {
    pub(crate) text: String,
    orig_starts: Vec<usize>,
    orig_ends: Vec<usize>,
}

impl MappedSanitizedText {
    /// Maps a non-empty UTF-8 byte span in `self.text` back to valid UTF-8 byte
    /// offsets in the original unsanitized string.
    pub(crate) fn map_span(&self, start: usize, end: usize) -> Option<(usize, usize)> {
        if start >= end {
            return None;
        }
        let orig_start = *self.orig_starts.get(start)?;
        let orig_end = *self.orig_ends.get(end - 1)?;
        Some((orig_start, orig_end))
    }
}

/// Returns `true` if `ch` is a Unicode bidirectional override or isolate control character.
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

/// Returns `true` if `ch` is a zero-width or invisible Unicode format (`Cf`) character
/// that can split tokens or spoof text without visible glyphs.
pub(crate) fn is_zero_width_or_format(ch: char) -> bool {
    matches!(
        ch,
        '\u{00AD}'
            | '\u{034F}'
            | '\u{061C}'
            | '\u{115F}'
            | '\u{1160}'
            | '\u{17B4}'
            | '\u{17B5}'
            | '\u{180E}'
            | '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{206F}'
            | '\u{3164}'
            | '\u{FEFF}'
            | '\u{FFA0}'
            | '\u{E0000}'..='\u{E007F}'
    )
}

/// Returns `true` if `s` contains NUL, any C0/C1 control character, bidi controls,
/// or zero-width invisible format characters.
pub(crate) fn contains_forbidden_control(s: &str) -> bool {
    s.chars().any(|c| {
        c == '\0' || c.is_control() || is_bidi_control(c) || is_zero_width_or_format(c)
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CsiState {
    Param,
    Intermediate,
    Ignore,
}

struct CsiSequence {
    params: String,
    intermediates: String,
    final_byte: Option<char>,
    valid: bool,
}

fn is_csi_ignored_c0(ch: char) -> bool {
    matches!(ch, '\x00'..='\x17' | '\x19' | '\x1c'..='\x1f' | '\x7f')
}

fn consume_csi(cursor: &mut CharCursor<'_>) -> CsiSequence {
    let mut params = String::new();
    let mut intermediates = String::new();
    let mut final_byte = None;
    let mut state = CsiState::Param;
    let mut valid = true;

    while let Some(ch) = cursor.peek_char() {
        match ch {
            '\x18' | '\x1a' => {
                cursor.next_char();
                valid = false;
                final_byte = None;
                break;
            }
            '\x1b' => {
                valid = false;
                final_byte = None;
                break;
            }
            c if is_csi_ignored_c0(c) => {
                cursor.next_char();
            }
            _ => match state {
                CsiState::Param => match ch {
                    '0'..='?' => {
                        params.push(ch);
                        cursor.next_char();
                    }
                    ' '..='/' => {
                        intermediates.push(ch);
                        cursor.next_char();
                        state = CsiState::Intermediate;
                    }
                    '@'..='~' => {
                        final_byte = Some(ch);
                        cursor.next_char();
                        break;
                    }
                    c if c >= '\u{a0}' => {
                        cursor.next_char();
                        valid = false;
                        state = CsiState::Ignore;
                    }
                    _ => {
                        valid = false;
                        final_byte = None;
                        break;
                    }
                },
                CsiState::Intermediate => match ch {
                    ' '..='/' => {
                        intermediates.push(ch);
                        cursor.next_char();
                    }
                    '0'..='?' => {
                        cursor.next_char();
                        state = CsiState::Ignore;
                        valid = false;
                    }
                    '@'..='~' => {
                        final_byte = Some(ch);
                        cursor.next_char();
                        break;
                    }
                    c if c >= '\u{a0}' => {
                        cursor.next_char();
                        valid = false;
                        state = CsiState::Ignore;
                    }
                    _ => {
                        valid = false;
                        final_byte = None;
                        break;
                    }
                },
                CsiState::Ignore => match ch {
                    '@'..='~' => {
                        cursor.next_char();
                        break;
                    }
                    ' '..='?' => {
                        cursor.next_char();
                    }
                    c if c >= '\u{a0}' => {
                        cursor.next_char();
                    }
                    _ => {
                        break;
                    }
                },
            },
        }
    }

    CsiSequence {
        params,
        intermediates,
        final_byte,
        valid,
    }
}

fn consume_string_sequence(cursor: &mut CharCursor<'_>) {
    while let Some(ch) = cursor.peek_char() {
        match ch {
            '\x07' | '\u{9c}' | '\x18' | '\x1a' => {
                cursor.next_char();
                break;
            }
            '\x1b' => {
                if cursor.peek_second_char() == Some('\\') {
                    cursor.next_char();
                    cursor.next_char();
                }
                break;
            }
            _ => {
                cursor.next_char();
            }
        }
    }
}

fn consume_osc(cursor: &mut CharCursor<'_>) {
    consume_string_sequence(cursor);
}

fn consume_st_string(cursor: &mut CharCursor<'_>) {
    consume_string_sequence(cursor);
}

fn consume_nf_escape(cursor: &mut CharCursor<'_>) {
    while let Some(ch) = cursor.peek_char() {
        if (' '..='/').contains(&ch) {
            cursor.next_char();
        } else {
            break;
        }
    }
    if let Some(ch) = cursor.peek_char()
        && ('0'..='~').contains(&ch)
    {
        cursor.next_char();
    }
}

/// Strips VT/ANSI escape sequences (CSI, OSC, DCS/SOS/PM/APC, 2-byte/nF ESC),
/// C0/C1 control characters, Unicode bidi controls, and zero-width `Cf` characters,
/// preserving `\n` and `\t`, while recording byte-offset maps back to `s`.
pub(crate) fn strip_unsafe_controls_with_map(s: &str) -> MappedSanitizedText {
    let mut text = String::with_capacity(s.len());
    let mut orig_starts = Vec::with_capacity(s.len());
    let mut orig_ends = Vec::with_capacity(s.len());
    let mut cursor = CharCursor::new(s);

    while let Some((orig_start, ch)) = cursor.next_indexed() {
        match ch {
            '\x1b' => match cursor.peek_char() {
                Some('[') => {
                    cursor.next_char();
                    let _ = consume_csi(&mut cursor);
                }
                Some(']') => {
                    cursor.next_char();
                    consume_osc(&mut cursor);
                }
                Some('P' | 'X' | '^' | '_') => {
                    cursor.next_char();
                    consume_st_string(&mut cursor);
                }
                Some(next) if (' '..='/').contains(&next) => {
                    consume_nf_escape(&mut cursor);
                }
                Some(next) if ('0'..='~').contains(&next) => {
                    cursor.next_char();
                }
                _ => {}
            },
            '\u{9b}' => {
                let _ = consume_csi(&mut cursor);
            }
            '\u{9d}' => {
                consume_osc(&mut cursor);
            }
            '\u{90}' | '\u{98}' | '\u{9e}' | '\u{9f}' => {
                consume_st_string(&mut cursor);
            }
            '\n' | '\t' => {
                let orig_end = orig_start + ch.len_utf8();
                text.push(ch);
                orig_starts.push(orig_start);
                orig_ends.push(orig_end);
            }
            other => {
                if !other.is_control()
                    && !is_bidi_control(other)
                    && !is_zero_width_or_format(other)
                {
                    let len = other.len_utf8();
                    let orig_end = orig_start + len;
                    text.push(other);
                    for offset in 0..len {
                        orig_starts.push(orig_start + offset);
                        orig_ends.push(orig_end);
                    }
                }
            }
        }
    }

    MappedSanitizedText {
        text,
        orig_starts,
        orig_ends,
    }
}

/// Strips VT/ANSI escape sequences (CSI, OSC, DCS/SOS/PM/APC, 2-byte/nF ESC),
/// C0/C1 control characters, Unicode bidi controls, and zero-width `Cf` characters,
/// preserving `\n` and `\t`.
pub(crate) fn strip_unsafe_controls(s: &str) -> String {
    strip_unsafe_controls_with_map(s).text
}

fn is_safe_visual_csi(csi: &CsiSequence) -> bool {
    if !csi.valid {
        return false;
    }
    let Some(fb) = csi.final_byte else {
        return false;
    };
    if !csi.intermediates.is_empty() {
        return false;
    }
    if let Some(dec_params) = csi.params.strip_prefix('?') {
        if !matches!(fb, 'h' | 'l') || dec_params.is_empty() {
            return false;
        }
        return dec_params.split(';').all(|code| {
            matches!(code, "7" | "25" | "47" | "1047" | "1048" | "1049" | "2026")
        });
    }
    if !csi
        .params
        .bytes()
        .all(|b| b.is_ascii_digit() || b == b';' || b == b':')
    {
        return false;
    }
    matches!(
        fb,
        'm' | 'A'
            | 'B'
            | 'C'
            | 'D'
            | 'E'
            | 'F'
            | 'G'
            | 'H'
            | 'J'
            | 'K'
            | 'L'
            | 'M'
            | 'P'
            | 'S'
            | 'T'
            | 'X'
            | '@'
            | 'd'
            | 'f'
            | 'r'
            | 's'
            | 'u'
    )
}

/// Neutralizes host-side OSC sequences (OSC 7/8/9/52/99/777/etc.), terminal queries,
/// and DCS/SOS/PM/APC sequences in replay output while preserving safe visual SGR,
/// cursor movement, and screen/line editing CSI sequences.
pub(crate) fn sanitize_replay_output(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut cursor = CharCursor::new(s);

    while let Some(ch) = cursor.next_char() {
        match ch {
            '\x1b' => match cursor.peek_char() {
                Some('[') => {
                    cursor.next_char();
                    let csi = consume_csi(&mut cursor);
                    if is_safe_visual_csi(&csi)
                        && let Some(fb) = csi.final_byte
                    {
                        out.push('\x1b');
                        out.push('[');
                        out.push_str(&csi.params);
                        out.push(fb);
                    }
                }
                Some(']') => {
                    cursor.next_char();
                    consume_osc(&mut cursor);
                }
                Some('P' | 'X' | '^' | '_') => {
                    cursor.next_char();
                    consume_st_string(&mut cursor);
                }
                Some(next @ ('7' | '8' | 'D' | 'E' | 'M')) => {
                    cursor.next_char();
                    out.push('\x1b');
                    out.push(next);
                }
                Some(next) if (' '..='/').contains(&next) => {
                    consume_nf_escape(&mut cursor);
                }
                Some(next) if ('0'..='~').contains(&next) => {
                    cursor.next_char();
                }
                _ => {}
            },
            '\u{9b}' => {
                let csi = consume_csi(&mut cursor);
                if is_safe_visual_csi(&csi)
                    && let Some(fb) = csi.final_byte
                {
                    out.push('\x1b');
                    out.push('[');
                    out.push_str(&csi.params);
                    out.push(fb);
                }
            }
            '\u{9d}' => {
                consume_osc(&mut cursor);
            }
            '\u{90}' | '\u{98}' | '\u{9e}' | '\u{9f}' => {
                consume_st_string(&mut cursor);
            }
            '\n' | '\r' | '\t' | '\x08' => out.push(ch),
            other => {
                if !other.is_control() {
                    out.push(other);
                }
            }
        }
    }

    out
}
