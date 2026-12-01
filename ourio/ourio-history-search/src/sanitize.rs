//! Display snippet sanitization stripping ANSI escape sequences (ECMA-35/ECMA-48),
//! C0/C1 control characters, Unicode Bidi overrides/isolates, and invisible
//! zero-width/ignorable/tag characters.

/// Maximum raw input byte length scanned by [`sanitize_and_truncate`] before
/// escape stripping to bound CPU and memory work on adversarial input (64 KiB).
pub const MAX_RAW_SANITIZE_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Ground,
    Escape,
    EscapeIntermediate,
    CsiParam,
    CsiIntermediate,
    CsiIgnore,
    StringPayload,
    StringEsc,
}

/// Strip ANSI escape sequences (CSI, OSC, DCS/SOS/PM/APC, 2-byte/nF ESC),
/// C0/DEL/C1 control characters, Unicode Bidi override/isolate characters, and
/// zero-width/ignorable/tag characters from `input` so untrusted terminal
/// scrollback or transcripts cannot spoof or inject control sequences into the
/// search UI.
///
/// Tabs and newlines are normalized to single spaces for single-line display.
///
/// # Examples
///
/// ```rust
/// use ourio_history_search::sanitize_display_snippet;
///
/// let clean = sanitize_display_snippet("\x1b[31merror:\x1b[0m \u{202e}spoof");
/// assert_eq!(clean, "error: spoof");
/// ```
#[must_use]
pub fn sanitize_display_snippet(input: &str) -> String {
    let mut out = String::with_capacity(input.len().min(MAX_RAW_SANITIZE_BYTES));
    let mut state = State::Ground;

    for ch in input.chars() {
        state = step(state, ch, &mut out);
    }

    out
}

/// Apply the 64 KiB raw DoS cap, strip ANSI/C1/Bidi/invisible sequences via
/// [`sanitize_display_snippet`], and truncate the resulting visible UTF-8 text
/// to at most `max_visible_bytes` bytes on a valid character boundary.
///
/// # Examples
///
/// ```rust
/// use ourio_history_search::sanitize::sanitize_and_truncate;
///
/// let clean = sanitize_and_truncate("\x1b[31mhello world\x1b[0m", 5);
/// assert_eq!(clean, "hello");
/// ```
#[must_use]
pub fn sanitize_and_truncate(input: &str, max_visible_bytes: usize) -> String {
    let raw_bounded = truncate_utf8_bytes(input, MAX_RAW_SANITIZE_BYTES);
    let sanitized = sanitize_display_snippet(raw_bounded);
    if sanitized.len() <= max_visible_bytes {
        sanitized
    } else {
        truncate_utf8_bytes(&sanitized, max_visible_bytes).to_owned()
    }
}

/// Truncate `input` to at most `max_bytes` UTF-8 bytes without splitting a
/// multi-byte Unicode scalar value.
#[must_use]
pub(crate) fn truncate_utf8_bytes(input: &str, max_bytes: usize) -> &str {
    if input.len() <= max_bytes {
        return input;
    }
    let mut end = 0usize;
    for (idx, ch) in input.char_indices() {
        let next = idx.saturating_add(ch.len_utf8());
        if next > max_bytes {
            break;
        }
        end = next;
    }
    input.get(..end).unwrap_or("")
}

fn step(mut state: State, ch: char, out: &mut String) -> State {
    // Handle StringEsc first: `ESC \` terminates string; any other char aborts
    // the string and re-dispatches in `State::Escape`.
    if state == State::StringEsc {
        if ch == '\\' {
            return State::Ground;
        }
        state = State::Escape;
    }

    // Anywhere transitions for ESC, 8-bit C1 introducers, and CAN/SUB/ST.
    match ch {
        '\x1b' => {
            return if state == State::StringPayload {
                State::StringEsc
            } else {
                State::Escape
            };
        }
        '\u{009b}' => return State::CsiParam,
        '\u{0090}' | '\u{0098}' | '\u{009d}' | '\u{009e}' | '\u{009f}' => {
            return State::StringPayload;
        }
        '\x18' | '\x1a' | '\u{009c}' => return State::Ground,
        _ => {}
    }

    match state {
        State::Ground => {
            emit_ground_char(ch, out);
            State::Ground
        }
        State::Escape => match ch {
            '[' => State::CsiParam,
            ']' | 'P' | 'X' | '^' | '_' => State::StringPayload,
            '\x20'..='\x2f' => State::EscapeIntermediate,
            '\x30'..='\x7e' => State::Ground,
            '\t' | '\n' | '\r' => {
                out.push(' ');
                State::Ground
            }
            c if is_c0_del_or_c1(c) => State::Ground,
            c => {
                emit_ground_char(c, out);
                State::Ground
            }
        },
        State::EscapeIntermediate => match ch {
            '\x20'..='\x2f' => State::EscapeIntermediate,
            '\x30'..='\x7e' => State::Ground,
            '\t' | '\n' | '\r' => {
                out.push(' ');
                State::Ground
            }
            c if is_c0_del_or_c1(c) => State::Ground,
            c => {
                emit_ground_char(c, out);
                State::Ground
            }
        },
        State::CsiParam => match ch {
            '\x30'..='\x3f' => State::CsiParam,
            '\x20'..='\x2f' => State::CsiIntermediate,
            '\x40'..='\x7e' => State::Ground,
            '\t' | '\n' | '\r' => {
                out.push(' ');
                State::Ground
            }
            c if is_c0_del_or_c1(c) => State::CsiParam,
            c => {
                emit_ground_char(c, out);
                State::Ground
            }
        },
        State::CsiIntermediate => match ch {
            '\x20'..='\x2f' => State::CsiIntermediate,
            '\x30'..='\x3f' => State::CsiIgnore,
            '\x40'..='\x7e' => State::Ground,
            '\t' | '\n' | '\r' => {
                out.push(' ');
                State::Ground
            }
            c if is_c0_del_or_c1(c) => State::CsiIntermediate,
            c => {
                emit_ground_char(c, out);
                State::Ground
            }
        },
        State::CsiIgnore => match ch {
            '\x40'..='\x7e' => State::Ground,
            '\x20'..='\x3f' => State::CsiIgnore,
            '\t' | '\n' | '\r' => {
                out.push(' ');
                State::Ground
            }
            c if is_c0_del_or_c1(c) => State::CsiIgnore,
            c => {
                emit_ground_char(c, out);
                State::Ground
            }
        },
        State::StringPayload => match ch {
            '\x07' => State::Ground,
            '\n' | '\r' => {
                out.push(' ');
                State::Ground
            }
            _ => State::StringPayload,
        },
        State::StringEsc => State::Ground,
    }
}

fn emit_ground_char(ch: char, out: &mut String) {
    match ch {
        '\t' | '\n' | '\r' | '\u{2028}' | '\u{2029}' => out.push(' '),
        c if is_forbidden_char(c) => {}
        c => out.push(c),
    }
}

fn is_c0_del_or_c1(c: char) -> bool {
    let code = u32::from(c);
    code <= 0x1F || (0x7F..=0x9F).contains(&code)
}

fn is_forbidden_char(c: char) -> bool {
    let code = u32::from(c);
    if is_c0_del_or_c1(c) {
        return true;
    }
    // Unicode Bidi overrides, isolates, directional marks, BOM, zero-width,
    // default-ignorable, variation selectors, interlinear annotations, and tags.
    matches!(
        code,
        0x00AD
            | 0x034F
            | 0x061C
            | 0x180E
            | 0x200B..=0x200F
            | 0x202A..=0x202E
            | 0x2060..=0x2064
            | 0x2066..=0x2069
            | 0xFE00..=0xFE0F
            | 0xFEFF
            | 0xFFF9..=0xFFFB
            | 0xE0000..=0xE007F
    )
}
