//! ECMA-48, C1, Unicode Bidi, and zero-width label sanitization and session-name
//! validation.

use crate::error::SwitcherError;

/// Maximum permitted length of a Zellij session name in bytes/characters.
///
/// # Examples
///
/// ```
/// use ourio_switcher::MAX_SESSION_NAME_LEN;
///
/// assert_eq!(MAX_SESSION_NAME_LEN, 64);
/// ```
pub const MAX_SESSION_NAME_LEN: usize = 64;

/// Sanitizes untrusted workspace, session, or tab labels for safe display.
///
/// Removes:
/// - 7-bit ECMA-48 escape sequences (CSI, OSC, DCS, SOS, PM, APC, and 2-byte escapes)
/// - 8-bit C1 control sequences (`U+0090`–`U+009F`) and all C0/C1 control characters
/// - Unicode bidirectional overrides, isolates, embeddings, and marks
/// - Zero-width spaces, joiners, soft hyphens, and BOM invisibles
///
/// # Examples
///
/// ```
/// use ourio_switcher::sanitize_label;
///
/// let clean = sanitize_label("\x1b[31mProd\x1b[0m\u{202E}\u{200B}Ops");
/// assert_eq!(clean, "ProdOps");
/// ```
#[must_use]
pub fn sanitize_label(input: &str) -> String {
    sanitize_with_options(input, false)
}

/// Sanitizes untrusted multi-line terminal output (such as `zellij list-sessions`),
/// stripping multi-line OSC/DCS/APC/PM/SOS sequences across the full buffer while
/// preserving ground-state `\n` line breaks.
#[must_use]
pub(crate) fn sanitize_multiline(input: &str) -> String {
    sanitize_with_options(input, true)
}

fn sanitize_with_options(input: &str, preserve_newlines: bool) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();

    while let Some(ch) = chars.next() {
        if ch == '\x1b' {
            skip_esc_sequence(&mut chars);
            continue;
        }
        if is_c1_sequence_introducer(ch) {
            skip_c1_sequence(ch, &mut chars);
            continue;
        }
        if preserve_newlines && ch == '\n' {
            out.push('\n');
            continue;
        }
        if is_disallowed_control_or_invisible(ch) {
            continue;
        }
        out.push(ch);
    }

    out
}

/// Validates a Zellij session name (`[A-Za-z0-9._-]`, 1..=64 chars, not starting
/// with `-` or `.`, and not a reserved Zellij subcommand such as `options` or `help`).
///
/// # Errors
///
/// Returns [`SwitcherError::InvalidSessionName`] if the name is empty, too long,
/// starts with `-` or `.`, contains disallowed characters, or matches a reserved
/// Zellij subcommand (`options` or `help`, ASCII case-insensitively).
///
/// # Examples
///
/// ```
/// use ourio_switcher::validate_session_name;
///
/// assert_eq!(validate_session_name("work-1").as_deref(), Ok("work-1"));
/// assert!(validate_session_name("--evil").is_err());
/// assert!(validate_session_name("options").is_err());
/// ```
pub fn validate_session_name(raw: &str) -> Result<String, SwitcherError> {
    let mut chars = raw.chars();
    let Some(first) = chars.next() else {
        return Err(SwitcherError::InvalidSessionName {
            reason: "session name must not be empty",
        });
    };
    if matches!(first, '-' | '.') {
        return Err(SwitcherError::InvalidSessionName {
            reason: "session name must not start with '-' or '.'",
        });
    }
    let mut count = 0usize;
    for ch in raw.chars() {
        if !matches!(ch, 'A'..='Z' | 'a'..='z' | '0'..='9' | '.' | '_' | '-') {
            return Err(SwitcherError::InvalidSessionName {
                reason: "session name may only contain ASCII letters, digits, '.', '_', or '-'",
            });
        }
        count = count.saturating_add(1);
    }
    if count > MAX_SESSION_NAME_LEN {
        return Err(SwitcherError::InvalidSessionName {
            reason: "session name exceeds 64 characters",
        });
    }
    if raw.eq_ignore_ascii_case("options") || raw.eq_ignore_ascii_case("help") {
        return Err(SwitcherError::InvalidSessionName {
            reason: "session name must not be a reserved Zellij subcommand ('options' or 'help')",
        });
    }
    Ok(raw.to_owned())
}

fn skip_esc_sequence(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) {
    match chars.peek().copied() {
        Some('[') => {
            let _ = chars.next();
            skip_csi_body(chars);
        }
        Some(']' | 'P' | 'X' | '^' | '_') => {
            let _ = chars.next();
            skip_string_terminated_sequence(chars);
        }
        Some(next) if (' '..='/').contains(&next) => {
            // nF sequence: intermediate bytes 0x20..=0x2F followed by final 0x30..=0x7E
            while let Some(&ch) = chars.peek() {
                if (' '..='/').contains(&ch) {
                    let _ = chars.next();
                } else {
                    break;
                }
            }
            if let Some(&ch) = chars.peek()
                && (('0'..='~').contains(&ch) || ch == '\x18' || ch == '\x1a')
            {
                let _ = chars.next();
            }
        }
        Some(next) if ('0'..='~').contains(&next) => {
            // 2-byte ESC sequence consumes only 0x30..=0x7E
            let _ = chars.next();
        }
        Some(_) | None => {}
    }
}

fn is_c1_sequence_introducer(ch: char) -> bool {
    matches!(
        ch,
        '\u{0090}' | '\u{0098}' | '\u{009B}' | '\u{009D}' | '\u{009E}' | '\u{009F}'
    )
}

fn skip_c1_sequence(
    introducer: char,
    chars: &mut std::iter::Peekable<std::str::Chars<'_>>,
) {
    if introducer == '\u{009B}' {
        skip_csi_body(chars);
    } else {
        skip_string_terminated_sequence(chars);
    }
}

fn skip_csi_body(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) {
    while let Some(&next) = chars.peek() {
        if (' '..='?').contains(&next) {
            let _ = chars.next();
        } else {
            break;
        }
    }
    if let Some(&next) = chars.peek()
        && (('@'..='~').contains(&next) || next == '\x18' || next == '\x1a')
    {
        let _ = chars.next();
    }
}

fn skip_string_terminated_sequence(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) {
    while let Some(&next) = chars.peek() {
        if is_c1_sequence_introducer(next) {
            break;
        }
        if next == '\x1b' {
            let mut lookahead = chars.clone();
            let _ = lookahead.next();
            if lookahead.peek() == Some(&'\\') {
                // ST (ESC \) terminates the string sequence
                let _ = chars.next();
                let _ = chars.next();
            }
            // Otherwise leave ESC unconsumed so the outer loop starts a new sequence
            break;
        }
        let _ = chars.next();
        if next == '\x07' || next == '\u{009C}' || next == '\x18' || next == '\x1a' {
            break;
        }
    }
}

fn is_disallowed_control_or_invisible(ch: char) -> bool {
    let code = ch as u32;
    // C0 controls, DEL, C1 controls
    if code <= 0x1F || (0x7F..=0x9F).contains(&code) {
        return true;
    }
    // Line/paragraph separators and Unicode Bidi controls:
    // ALM, LRM, RLM, LS, PS, LRE..RLO, LRI..PDI
    if matches!(
        code,
        0x061C | 0x200E | 0x200F | 0x2028..=0x202E | 0x2066..=0x2069
    ) {
        return true;
    }
    // Zero-width, invisible operators, deprecated format controls, interlinear
    // annotation controls, BOM, and Unicode tag characters
    matches!(
        code,
        0x00AD
            | 0x034F
            | 0x180E
            | 0x200B..=0x200D
            | 0x2060..=0x2064
            | 0x206A..=0x206F
            | 0xFEFF
            | 0xFFF9..=0xFFFB
            | 0xE0000..=0xE007F
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_strips_all_ecma48_c1_bidi_and_zero_width_sequences() {
        assert_eq!(sanitize_label("plain text"), "plain text");
        assert_eq!(sanitize_label("\x1b[38;5;196mred\x1b[0m"), "red");
        assert_eq!(sanitize_label("\x1b]0;window title\x07ok"), "ok");
        assert_eq!(sanitize_label("\x1b]52;c;abc\x1b\\ok"), "ok");
        assert_eq!(sanitize_label("\x1bP1$r0m\x1b\\dcs"), "dcs");
        assert_eq!(sanitize_label("\u{009B}1;32mgreen\u{009B}0m"), "green");
        assert_eq!(sanitize_label("\u{009D}0;osc\u{009C}clean"), "clean");
        assert_eq!(
            sanitize_label("\u{202E}rtl\u{202C}\u{2066}iso\u{2069}"),
            "rtliso"
        );
        assert_eq!(
            sanitize_label("a\u{200B}b\u{200C}c\u{200D}d\u{FEFF}e\u{00AD}f"),
            "abcdef"
        );
    }

    #[test]
    fn sanitize_handles_interrupted_sequences_can_sub_2byte_esc_and_extra_invisibles() {
        // Incomplete CSI interrupted by new ESC sequence
        assert_eq!(sanitize_label("\x1b[31\x1b[32mhi\x1b[0m"), "hi");
        // Incomplete CSI interrupted by C1 introducer
        assert_eq!(sanitize_label("\x1b[31\u{009D}0;title\x07ok"), "ok");
        // Incomplete CSI cancelled by CAN (\x18) or SUB (\x1a)
        assert_eq!(sanitize_label("\x1b[31\x18kept"), "kept");
        assert_eq!(sanitize_label("\x1b[31\x1akept"), "kept");
        // Incomplete OSC interrupted by new ESC CSI (must not swallow rest of string)
        assert_eq!(
            sanitize_label("\x1b]0;title\x1b[31mvisible\x1b[0m"),
            "visible"
        );
        // Incomplete OSC interrupted by C1 CSI
        assert_eq!(sanitize_label("\x1b]0;title\u{009B}31mvisible"), "visible");
        // Incomplete OSC cancelled by CAN/SUB
        assert_eq!(sanitize_label("\x1b]0;title\x18after"), "after");
        assert_eq!(sanitize_label("\x1b]0;title\x1aafter"), "after");
        // Incomplete nF sequence interrupted by ESC or CAN
        assert_eq!(sanitize_label("\x1b(\x1b[31mnf\x1b[0m"), "nf");
        assert_eq!(sanitize_label("\x1b(\x18nf"), "nf");
        // 2-byte ESC consumes only 0x30..=0x7E (must not eat non-ASCII or new ESC)
        assert_eq!(sanitize_label("\x1bé"), "é");
        assert_eq!(sanitize_label("\x1b\x1b[31mhi\x1b[0m"), "hi");
        // Extra Unicode invisibles/format/tag ranges
        assert_eq!(
            sanitize_label(
                "a\u{2028}b\u{2029}c\u{2061}d\u{2064}e\u{206A}f\u{206F}g\u{FFF9}h\u{FFFB}i\u{E0000}j\u{E007F}k"
            ),
            "abcdefghijk"
        );
    }

    #[test]
    fn r2_f1_truncated_csi_c1_and_nf_preserve_following_non_ascii_scalars() {
        assert_eq!(sanitize_label("\x1b[31éCafé"), "éCafé");
        assert_eq!(sanitize_label("\x1b[31日本語"), "日本語");
        assert_eq!(sanitize_label("\u{009B}31日本語"), "日本語");
        assert_eq!(sanitize_label("\x1b 日本語"), "日本語");
    }

    #[test]
    fn validate_session_name_enforces_rules() {
        assert_eq!(
            validate_session_name("dev_01.a-b").as_deref(),
            Ok("dev_01.a-b")
        );
        assert!(validate_session_name("").is_err());
        assert!(validate_session_name("-lead").is_err());
        assert!(validate_session_name(".dot").is_err());
        assert!(validate_session_name("bad space").is_err());
        assert!(validate_session_name(&"x".repeat(MAX_SESSION_NAME_LEN + 1)).is_err());
        // Reserved Zellij subcommands (ASCII case-insensitive)
        assert!(validate_session_name("options").is_err());
        assert!(validate_session_name("OPTIONS").is_err());
        assert!(validate_session_name("help").is_err());
        assert!(validate_session_name("HeLp").is_err());
    }
}
