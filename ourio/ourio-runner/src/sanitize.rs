//! Display text and command payload sanitization for OuroSearch runner items.
//!
//! Strips ECMA-48 §5.4 CSI, 7-bit and 8-bit C1 control strings (OSC/DCS/SOS/PM/APC),
//! nF escape sequences, C0/C1 control characters, and Unicode Bidi/zero-width/invisible/tag
//! characters while preserving valid UTF-8 boundaries.

use std::iter::Peekable;
use std::str::Chars;

/// Maximum character count preserved for sanitized runner result titles.
pub const MAX_TITLE_CHARS: usize = 120;

/// Maximum character count preserved for sanitized runner result subtitles.
pub const MAX_SUBTITLE_CHARS: usize = 180;

/// Maximum character count permitted for an `InsertCommand` payload.
pub const MAX_COMMAND_CHARS: usize = 4096;

/// Returns `true` when `ch` is a Unicode bidirectional, zero-width, invisible format,
/// or tag character that could spoof displayed text or hide tokens from filters.
fn is_bidi_or_invisible_control(ch: char) -> bool {
    matches!(
        ch,
        '\u{00AD}'
            | '\u{034F}'
            | '\u{061C}'
            | '\u{180E}'
            | '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{206F}'
            | '\u{FEFF}'
            | '\u{FFF9}'..='\u{FFFB}'
            | '\u{E0000}'..='\u{E007F}'
    )
}

/// Returns `true` when `ch` is a line separator (`\n`, `\r`, NEL, LS, PS).
fn is_line_separator(ch: char) -> bool {
    matches!(ch, '\n' | '\r' | '\u{0085}' | '\u{2028}' | '\u{2029}')
}

/// Returns `true` when `ch` is a line/tab separator normalized to a single ASCII space in display text.
fn is_separator_control(ch: char) -> bool {
    ch == '\t' || is_line_separator(ch)
}

/// Returns `true` when `ch` is a C0 or C1 control character (including DEL).
fn is_c0_or_c1_control(ch: char) -> bool {
    let code = u32::from(ch);
    code <= 0x1F || code == 0x7F || (0x80..=0x9F).contains(&code)
}

/// Attempts to consume an 8-bit C1 escape introducer (`CSI`/`OSC`/`DCS`/`SOS`/`PM`/`APC`).
/// Returns `true` if `ch` was handled as an 8-bit sequence introducer.
fn try_skip_c1_sequence(ch: char, chars: &mut Peekable<Chars<'_>>) -> bool {
    match ch {
        '\u{009B}' => {
            skip_csi_sequence(chars);
            true
        }
        '\u{0090}' | '\u{0098}' | '\u{009D}' | '\u{009E}' | '\u{009F}' => {
            skip_control_string(chars);
            true
        }
        _ => false,
    }
}

/// Advances `chars` past an ECMA-48 §5.4 CSI body after consuming `ESC [` or `\u{009B}`.
///
/// Consumes parameter bytes (`0x30..=0x3F`), then intermediate bytes (`0x20..=0x2F`),
/// then a single final byte (`0x40..=0x7E`). Breaks cleanly on an embedded `ESC` so the
/// outer loop can parse the nested sequence, and terminates on `CAN` (`0x18`) or `SUB` (`0x1A`).
fn skip_csi_sequence(chars: &mut Peekable<Chars<'_>>) {
    while let Some(&c) = chars.peek() {
        let code = u32::from(c);
        if (0x30..=0x3F).contains(&code) {
            let _ = chars.next();
        } else {
            break;
        }
    }

    while let Some(&c) = chars.peek() {
        let code = u32::from(c);
        if (0x20..=0x2F).contains(&code) {
            let _ = chars.next();
        } else {
            break;
        }
    }

    if let Some(&c) = chars.peek() {
        let code = u32::from(c);
        if (0x40..=0x7E).contains(&code) || code == 0x18 || code == 0x1A {
            let _ = chars.next();
        }
    }
}

/// Advances `chars` past a control string (`OSC`, `DCS`, `SOS`, `PM`, `APC`) until
/// `BEL` (`\x07`), 7-bit `ST` (`ESC \`), 8-bit `ST` (`\u{009C}`), `CAN` (`\x18`), `SUB` (`\x1A`),
/// or an embedded escape / 8-bit C1 introducer.
fn skip_control_string(chars: &mut Peekable<Chars<'_>>) {
    while let Some(c) = chars.next() {
        if matches!(c, '\x07' | '\u{009C}' | '\x18' | '\x1A') {
            break;
        }
        if c == '\x1b' {
            if chars.peek().copied() == Some('\\') {
                let _ = chars.next();
            } else {
                skip_escape_sequence(chars);
            }
            break;
        }
        if matches!(
            c,
            '\u{0090}' | '\u{0098}' | '\u{009B}' | '\u{009D}' | '\u{009E}' | '\u{009F}'
        ) {
            let _ = try_skip_c1_sequence(c, chars);
            break;
        }
    }
}

/// Advances `chars` past a 7-bit escape sequence after consuming `\x1b`.
fn skip_escape_sequence(chars: &mut Peekable<Chars<'_>>) {
    match chars.peek().copied() {
        Some('[') => {
            let _ = chars.next();
            skip_csi_sequence(chars);
        }
        Some(']' | 'P' | 'X' | '^' | '_') => {
            let _ = chars.next();
            skip_control_string(chars);
        }
        Some(c) if (0x20..=0x2F).contains(&u32::from(c)) => {
            // nF sequence: ESC + 0x20..=0x2F+ + 0x30..=0x7E
            while let Some(&next) = chars.peek() {
                if (0x20..=0x2F).contains(&u32::from(next)) {
                    let _ = chars.next();
                } else {
                    break;
                }
            }
            if let Some(&final_ch) = chars.peek()
                && (0x30..=0x7E).contains(&u32::from(final_ch))
            {
                let _ = chars.next();
            }
        }
        Some('\x1b') | None => {
            // Leave embedded ESC for the outer loop.
        }
        Some(c) if (0x30..=0x7E).contains(&u32::from(c)) => {
            // 2-byte Fe/Fp/Fs escape sequence.
            let _ = chars.next();
        }
        Some(_) => {}
    }
}

/// Sanitizes untrusted terminal or session text for safe display in OuroSearch results.
///
/// ANSI/ECMA-48 CSI, 7-bit/8-bit C1 control strings, nF sequences, C0/C1 controls, and
/// Unicode Bidi/zero-width/invisible/tag characters are removed. Whitespace runs are
/// collapsed to single ASCII spaces and the result is truncated to at most `max_chars`
/// Unicode scalar values.
///
/// # Examples
///
/// ```
/// use ourio_runner::sanitize_display_text;
///
/// let clean = sanitize_display_text("\x1b[32mDeploy\x1b[0m\t\u{202E}Prod", 32);
/// assert_eq!(clean, "Deploy Prod");
/// ```
#[must_use]
pub fn sanitize_display_text(input: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }

    let mut out = String::with_capacity(input.len().min(max_chars));
    let mut chars = input.chars().peekable();
    let mut prev_was_space = true;
    let mut emitted_chars = 0usize;

    while let Some(ch) = chars.next() {
        if emitted_chars >= max_chars {
            break;
        }

        if ch == '\x1b' {
            skip_escape_sequence(&mut chars);
            continue;
        }

        if try_skip_c1_sequence(ch, &mut chars) {
            continue;
        }

        if is_bidi_or_invisible_control(ch) {
            continue;
        }

        if is_separator_control(ch) || ch.is_whitespace() {
            if !prev_was_space {
                out.push(' ');
                prev_was_space = true;
                emitted_chars += 1;
            }
            continue;
        }

        if is_c0_or_c1_control(ch) {
            continue;
        }

        out.push(ch);
        prev_was_space = false;
        emitted_chars += 1;
    }

    while out.ends_with(' ') {
        out.pop();
    }

    out
}

/// Sanitizes a recent command payload for `InsertCommand` activation without collapsing
/// interior spaces or prefix-truncating long commands.
///
/// Trailing `\r`/`\n` characters are trimmed, horizontal tabs (`\t`) are normalized to
/// single ASCII spaces without collapsing adjacent spaces, and escape sequences, C0/C1
/// controls, and Unicode Bidi/zero-width/invisible/tag characters are stripped. Returns
/// `None` when any interior line separator (`\n`, `\r`, `\u{0085}`, `\u{2028}`, `\u{2029}`)
/// is present, when the resulting command is empty, or when it exceeds [`MAX_COMMAND_CHARS`].
///
/// # Examples
///
/// ```
/// use ourio_runner::sanitize_command_payload;
///
/// assert_eq!(
///     sanitize_command_payload("echo  \"hello  world\""),
///     Some("echo  \"hello  world\"".to_owned())
/// );
/// assert_eq!(sanitize_command_payload("\x1b[31m\x1b[0m"), None);
/// ```
#[must_use]
pub fn sanitize_command_payload(input: &str) -> Option<String> {
    let trimmed_input = input.trim_end_matches(['\r', '\n']);
    let mut out = String::with_capacity(trimmed_input.len().min(MAX_COMMAND_CHARS));
    let mut chars = trimmed_input.chars().peekable();
    let mut emitted_chars = 0usize;

    while let Some(ch) = chars.next() {
        if ch == '\x1b' {
            skip_escape_sequence(&mut chars);
            continue;
        }

        if try_skip_c1_sequence(ch, &mut chars) {
            continue;
        }

        if is_line_separator(ch) {
            return None;
        }

        if is_bidi_or_invisible_control(ch) {
            continue;
        }

        let out_ch = if ch == '\t' {
            ' '
        } else if is_c0_or_c1_control(ch) {
            continue;
        } else {
            ch
        };

        emitted_chars += 1;
        if emitted_chars > MAX_COMMAND_CHARS {
            return None;
        }
        out.push(out_ch);
    }

    let trimmed = out.trim();
    if trimmed.is_empty() {
        return None;
    }

    Some(trimmed.to_owned())
}

/// Sanitizes a runner result title and truncates it to [`MAX_TITLE_CHARS`].
///
/// # Examples
///
/// ```
/// use ourio_runner::sanitize_title;
///
/// assert_eq!(sanitize_title("\x1b[31mBuild\x1b[0m \u{202E}Task"), "Build Task");
/// ```
#[must_use]
pub fn sanitize_title(input: &str) -> String {
    sanitize_display_text(input, MAX_TITLE_CHARS)
}

/// Sanitizes a runner result subtitle and truncates it to [`MAX_SUBTITLE_CHARS`].
///
/// # Examples
///
/// ```
/// use ourio_runner::sanitize_subtitle;
///
/// assert_eq!(sanitize_subtitle("\x1b]0;Ignored\x07Workspace\tInfo"), "Workspace Info");
/// ```
#[must_use]
pub fn sanitize_subtitle(input: &str) -> String {
    sanitize_display_text(input, MAX_SUBTITLE_CHARS)
}
