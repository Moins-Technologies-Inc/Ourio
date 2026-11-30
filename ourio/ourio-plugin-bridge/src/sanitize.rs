//! Input validation and UI string sanitization against C0/C1/bidi/Cf control
//! sequences and excessive combining marks.

use std::net::{Ipv4Addr, Ipv6Addr};

/// Maximum length (in ASCII bytes) of protocol identifiers.
pub const MAX_ID_LEN: usize = 128;

/// Maximum length (in Unicode scalar values) of single-line UI labels and titles.
pub const MAX_LABEL_LEN: usize = 256;

/// Maximum length (in Unicode scalar values) of multi-line UI bodies.
pub const MAX_BODY_LEN: usize = 2048;

/// Maximum length (in UTF-8 bytes) of outbound web request URLs.
pub const MAX_URL_LEN: usize = 2048;

/// Maximum length (in Unicode scalar values) of sanitized tokens echoed in errors
/// or negotiation outcomes.
pub const MAX_ERROR_TOKEN_LEN: usize = 64;

/// Maximum number of consecutive Unicode combining marks permitted per base scalar.
pub const MAX_CONSECUTIVE_COMBINING_MARKS: usize = 4;

/// Maximum number of items permitted in any UI request collection field.
pub const MAX_COLLECTION_ITEMS: usize = 64;

/// Returns `true` if `ch` is a forbidden C0, DEL, C1, line/paragraph separator,
/// Unicode bidi control, or invisible `Cf` format character.
#[must_use]
const fn is_forbidden_control(ch: char, allow_newline: bool) -> bool {
    if allow_newline && ch == '\n' {
        return false;
    }
    let code = ch as u32;
    // C0 controls (U+0000..=U+001F), DEL (U+007F), C1 controls (U+0080..=U+009F).
    if matches!(code, 0x0000..=0x001F | 0x007F..=0x009F) {
        return true;
    }
    // Line/paragraph separators, bidi controls, and invisible Cf format characters.
    matches!(
        code,
        0x00AD
            | 0x0600..=0x0605
            | 0x061C
            | 0x06DD
            | 0x070F
            | 0x0890..=0x0891
            | 0x08E2
            | 0x180E
            | 0x200B
            | 0x200E
            | 0x200F
            | 0x2028
            | 0x2029
            | 0x202A..=0x202E
            | 0x2060..=0x2064
            | 0x2066..=0x2069
            | 0x206A..=0x206F
            | 0xFEFF
            | 0xFFF9..=0xFFFB
            | 0x110BD
            | 0x110CD
            | 0x13430..=0x1343F
            | 0x1BCA0..=0x1BCA3
            | 0x1D173..=0x1D17A
            | 0xE0000..=0xE007F
    )
}

/// Returns `true` if `ch` is a Unicode combining mark (`Mn`/`Me`) or variation selector.
#[must_use]
const fn is_combining_mark(ch: char) -> bool {
    let code = ch as u32;
    matches!(
        code,
        0x0300..=0x036F
            | 0x0483..=0x0489
            | 0x0591..=0x05BD
            | 0x05BF
            | 0x05C1..=0x05C2
            | 0x05C4..=0x05C5
            | 0x05C7
            | 0x0610..=0x061A
            | 0x064B..=0x065F
            | 0x0670
            | 0x06D6..=0x06DC
            | 0x06DF..=0x06E4
            | 0x06E7..=0x06E8
            | 0x06EA..=0x06ED
            | 0x0711
            | 0x0730..=0x074A
            | 0x07A6..=0x07B0
            | 0x07EB..=0x07F3
            | 0x07FD
            | 0x0816..=0x0819
            | 0x081B..=0x0823
            | 0x0825..=0x0827
            | 0x0829..=0x082D
            | 0x0859..=0x085B
            | 0x0897..=0x089F
            | 0x08CA..=0x08E1
            | 0x08E3..=0x0902
            | 0x093A
            | 0x093C
            | 0x0941..=0x0948
            | 0x094D
            | 0x0951..=0x0957
            | 0x0962..=0x0963
            | 0x0981
            | 0x09BC
            | 0x09C1..=0x09C4
            | 0x09CD
            | 0x09E2..=0x09E3
            | 0x09FE
            | 0x0A01..=0x0A02
            | 0x0A3C
            | 0x0A41..=0x0A42
            | 0x0A47..=0x0A48
            | 0x0A4B..=0x0A4D
            | 0x0A51
            | 0x0A70..=0x0A71
            | 0x0A75
            | 0x0A81..=0x0A82
            | 0x0ABC
            | 0x0AC1..=0x0AC5
            | 0x0AC7..=0x0AC8
            | 0x0ACD
            | 0x0AE2..=0x0AE3
            | 0x0AFA..=0x0AFF
            | 0x0B01
            | 0x0B3C
            | 0x0B3F
            | 0x0B41..=0x0B44
            | 0x0B4D
            | 0x0B55..=0x0B56
            | 0x0B62..=0x0B63
            | 0x0B82
            | 0x0BC0
            | 0x0BCD
            | 0x0C00
            | 0x0C04
            | 0x0C3C
            | 0x0C3E..=0x0C40
            | 0x0C46..=0x0C48
            | 0x0C4A..=0x0C4D
            | 0x0C55..=0x0C56
            | 0x0C62..=0x0C63
            | 0x0C81
            | 0x0CBC
            | 0x0CBF
            | 0x0CC6
            | 0x0CCC..=0x0CCD
            | 0x0CE2..=0x0CE3
            | 0x0D00..=0x0D01
            | 0x0D3B..=0x0D3C
            | 0x0D41..=0x0D44
            | 0x0D4D
            | 0x0D62..=0x0D63
            | 0x0D81
            | 0x0DCA
            | 0x0DD2..=0x0DD4
            | 0x0DD6
            | 0x0E31
            | 0x0E34..=0x0E3A
            | 0x0E47..=0x0E4E
            | 0x0EB1
            | 0x0EB4..=0x0EBC
            | 0x0EC8..=0x0ECE
            | 0x0F18..=0x0F19
            | 0x0F35
            | 0x0F37
            | 0x0F39
            | 0x0F71..=0x0F84
            | 0x0F86..=0x0F87
            | 0x0F8D..=0x0F97
            | 0x0F99..=0x0FBC
            | 0x0FC6
            | 0x102D..=0x1030
            | 0x1032..=0x1037
            | 0x1039..=0x103A
            | 0x103D..=0x103E
            | 0x1058..=0x1059
            | 0x105E..=0x1060
            | 0x1071..=0x1074
            | 0x1082
            | 0x1085..=0x1086
            | 0x108D
            | 0x109D
            | 0x135D..=0x135F
            | 0x1712..=0x1714
            | 0x1732..=0x1733
            | 0x1752..=0x1753
            | 0x1772..=0x1773
            | 0x17B4..=0x17B5
            | 0x17B7..=0x17BD
            | 0x17C6
            | 0x17C9..=0x17D3
            | 0x17DD
            | 0x180B..=0x180D
            | 0x180F
            | 0x1885..=0x1886
            | 0x18A9
            | 0x1AB0..=0x1AFF
            | 0x1DC0..=0x1DFF
            | 0x20D0..=0x20FF
            | 0x2CEF..=0x2CF1
            | 0x2D7F
            | 0x2DE0..=0x2DFF
            | 0x302A..=0x302D
            | 0x3099..=0x309A
            | 0xA66F..=0xA672
            | 0xA674..=0xA67D
            | 0xA69E..=0xA69F
            | 0xA6F0..=0xA6F1
            | 0xFE00..=0xFE0F
            | 0xFE20..=0xFE2F
            | 0xE0100..=0xE01EF
    )
}

/// Returns `true` if `ch` is a Unicode blank filler or default-ignorable joiner/selector
/// that carries no visible glyph on its own.
#[must_use]
const fn is_non_visible_filler(ch: char) -> bool {
    matches!(
        ch as u32,
        0x034F
            | 0x115F..=0x1160
            | 0x17B4..=0x17B5
            | 0x180B..=0x180F
            | 0x200C..=0x200D
            | 0x2800
            | 0x3164
            | 0xFE00..=0xFE0F
            | 0xFFA0
            | 0xE0100..=0xE01EF
    )
}

/// Returns `true` when `ch` is a visible non-whitespace, non-control,
/// non-combining, non-blank-filler scalar.
#[must_use]
fn is_visible_scalar(ch: char) -> bool {
    !ch.is_whitespace()
        && !is_forbidden_control(ch, false)
        && !is_non_visible_filler(ch)
        && !is_combining_mark(ch)
}

/// Returns `true` when `value` contains at least one visible scalar.
#[must_use]
pub(crate) fn has_visible_text(value: &str) -> bool {
    value.chars().any(is_visible_scalar)
}

fn sanitize_text(input: &str, max_chars: usize, allow_newline: bool) -> String {
    let mut out = String::new();
    let mut count = 0_usize;
    let mut combining_run = 0_usize;
    let mut has_base = false;

    for ch in input.chars() {
        if count >= max_chars {
            break;
        }
        if is_forbidden_control(ch, allow_newline) {
            continue;
        }
        if is_combining_mark(ch) {
            if !has_base || combining_run >= MAX_CONSECUTIVE_COMBINING_MARKS {
                continue;
            }
            combining_run += 1;
        } else if matches!(ch, '\u{200C}' | '\u{200D}') {
            // Do not reset `combining_run` or establish a visible base on ZWNJ/ZWJ.
        } else if is_visible_scalar(ch) {
            has_base = true;
            combining_run = 0;
        } else {
            has_base = false;
            combining_run = 0;
        }
        out.push(ch);
        count += 1;
    }

    out
}

/// Bounds `input` to at most `max_chars` Unicode scalar values before
/// sanitizing a single-line error token to [`MAX_ERROR_TOKEN_LEN`].
#[must_use]
pub(crate) fn sanitize_bounded_error_token(
    input: &str,
    max_input_chars: usize,
) -> String {
    let bounded = match input.char_indices().nth(max_input_chars) {
        Some((byte_idx, _)) => input.get(..byte_idx).unwrap_or(input),
        None => input,
    };
    sanitize_single_line(bounded, MAX_ERROR_TOKEN_LEN)
}

/// Validates a protocol or UI identifier (`[A-Za-z0-9._:-]`, non-empty,
/// `<= MAX_ID_LEN` ASCII bytes, starting with ASCII alphanumeric, no `".."`
/// substrings, and no trailing `.`, `:`, or `-`).
#[must_use]
pub fn is_valid_identifier(value: &str) -> bool {
    let bytes = value.as_bytes();
    let Some(&first) = bytes.first() else {
        return false;
    };
    let Some(&last) = bytes.last() else {
        return false;
    };
    bytes.len() <= MAX_ID_LEN
        && first.is_ascii_alphanumeric()
        && !matches!(last, b'.' | b':' | b'-')
        && !value.contains("..")
        && bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b':'))
}

/// Strips C0, DEL, C1, line/paragraph separators, Unicode bidi/Cf controls, and
/// caps consecutive combining marks and total length to `max_chars` Unicode
/// scalar values.
///
/// # Examples
///
/// ```
/// use ourio_plugin_bridge::sanitize_single_line;
///
/// assert_eq!(sanitize_single_line("Hi\u{001B}[31m\u{202E}!", 64), "Hi[31m!");
/// ```
#[must_use]
pub fn sanitize_single_line(input: &str, max_chars: usize) -> String {
    sanitize_text(input, max_chars, false)
}

/// Strips forbidden control characters while preserving `\n`, capping
/// consecutive combining marks and total length to `max_chars` Unicode scalar
/// values.
#[must_use]
pub fn sanitize_multiline(input: &str, max_chars: usize) -> String {
    sanitize_text(input, max_chars, true)
}

/// Validates an outbound web request URL (`http://` or `https://`, bounded
/// UTF-8 byte length `<= MAX_URL_LEN`, no whitespace, backslashes, forbidden
/// controls, or userinfo `@` in authority, with a valid domain/IPv4/IPv6 host
/// and optional port `1..=65535`).
#[must_use]
pub fn is_valid_web_url(url: &str) -> bool {
    if url.len() > MAX_URL_LEN {
        return false;
    }
    let Some(rest) = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
    else {
        return false;
    };
    if url
        .chars()
        .any(|ch| ch.is_whitespace() || ch == '\\' || is_forbidden_control(ch, false))
    {
        return false;
    }

    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') {
        return false;
    }

    if let Some(after_open) = authority.strip_prefix('[') {
        let Some((ipv6_str, remainder)) = after_open.split_once(']') else {
            return false;
        };
        if ipv6_str.parse::<Ipv6Addr>().is_err() {
            return false;
        }
        return match remainder {
            "" => true,
            _ => remainder.strip_prefix(':').is_some_and(is_valid_port),
        };
    }

    let (host, port_opt) = match authority.split_once(':') {
        Some((h, p)) => (h, Some(p)),
        None => (authority, None),
    };

    if let Some(port_str) = port_opt
        && !is_valid_port(port_str)
    {
        return false;
    }

    is_valid_host(host)
}

fn is_valid_port(port_str: &str) -> bool {
    if port_str.is_empty() || !port_str.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    matches!(port_str.parse::<u16>(), Ok(1..=u16::MAX))
}

fn is_valid_host(host: &str) -> bool {
    if host.is_empty()
        || host.len() > 253
        || host.starts_with('.')
        || host.ends_with('.')
        || host.contains("..")
    {
        return false;
    }
    if host.parse::<Ipv4Addr>().is_ok() {
        return true;
    }
    let Some(last_label) = host.rsplit('.').next() else {
        return false;
    };
    if last_label.starts_with(|c: char| c.is_ascii_digit())
        || last_label.bytes().all(|b| b.is_ascii_digit())
    {
        return false;
    }
    host.split('.').all(is_valid_domain_label)
}

fn is_valid_domain_label(label: &str) -> bool {
    let bytes = label.as_bytes();
    let Some(&first) = bytes.first() else {
        return false;
    };
    let Some(&last) = bytes.last() else {
        return false;
    };
    bytes.len() <= 63
        && first.is_ascii_alphanumeric()
        && last.is_ascii_alphanumeric()
        && bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || *b == b'-')
}

/// Returns `true` when `name` is a strict POSIX environment variable identifier
/// (`[A-Za-z_][A-Za-z0-9_]*`, `1..=MAX_ID_LEN`).
#[must_use]
pub(crate) fn is_valid_env_var_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    let Some(&first) = bytes.first() else {
        return false;
    };
    bytes.len() <= MAX_ID_LEN
        && (first.is_ascii_alphabetic() || first == b'_')
        && bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || *b == b'_')
}

/// Returns `true` when `data` contains only safe printable characters, `\n`,
/// `\r`, or `\t` (rejecting ESC, C0/C1, DEL, and bidi/Cf control sequences).
#[must_use]
pub(crate) fn is_safe_pane_stdin(data: &str) -> bool {
    data.chars()
        .all(|ch| matches!(ch, '\n' | '\r' | '\t') || !is_forbidden_control(ch, false))
}

/// Returns `true` when `name` matches a sensitive environment variable pattern
/// that plugins are never allowed to read.
#[must_use]
pub(crate) fn is_sensitive_env_var(name: &str) -> bool {
    const SENSITIVE_SUBSTRINGS: &[&str] = &[
        "SECRET",
        "TOKEN",
        "KEY",
        "PASS",
        "CRED",
        "AUTH",
        "COOKIE",
        "BEARER",
        "PRIVATE",
        "CERT",
        "JWT",
        "ASKPASS",
        "DATABASE_URL",
        "REDIS_URL",
        "POSTGRES",
        "MONGO",
        "AMQP",
        "DSN",
        "BW_SESSION",
        "OP_SESSION",
        "KRB5CCNAME",
        "GNUPG",
        "NETRC",
    ];
    const SENSITIVE_PREFIXES: &[&str] = &[
        "OURIO_",
        "HERMES_",
        "OURO_",
        "OUROHUB_",
        "OURONEXUS_",
        "OUROWARDEN_",
    ];

    let upper = name.to_ascii_uppercase();
    SENSITIVE_SUBSTRINGS.iter().any(|pat| upper.contains(pat))
        || SENSITIVE_PREFIXES
            .iter()
            .any(|prefix| upper.starts_with(prefix))
}
