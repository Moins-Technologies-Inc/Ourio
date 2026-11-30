//! Zeroizing, redacted transient secret buffers and PTY payload sanitization.

use std::fmt;

use zeroize::Zeroizing;

use crate::error::SecretsBridgeError;

/// Default maximum secret payload length (in bytes) accepted for PTY auto-fill.
pub const DEFAULT_MAX_PAYLOAD_BYTES: usize = 4096;

/// Returns `true` if `ch` is a Unicode bidirectional formatting control
/// character that can spoof displayed text or terminal output.
#[must_use]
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

/// Sanitizes untrusted non-secret metadata (provider names, interface strings,
/// prompt labels, RPC error messages) by stripping control, Bidi, and Unicode
/// line/paragraph separator characters and capping the result to `max_chars`
/// scalar values.
#[must_use]
pub(crate) fn sanitize_metadata(raw: &str, max_chars: usize) -> String {
    let mut out = String::new();
    let mut count = 0usize;
    for ch in raw.chars() {
        if count >= max_chars {
            break;
        }
        if !ch.is_control() && !is_bidi_control(ch) && !matches!(ch, '\u{2028}' | '\u{2029}') {
            out.push(ch);
            count += 1;
        }
    }
    out
}

/// Transient secret byte buffer backed by [`Zeroizing`].
///
/// Memory is overwritten with zeroes when dropped. Both [`fmt::Debug`] and
/// [`fmt::Display`] unconditionally print `[REDACTED]` and never expose secret
/// bytes.
pub struct SecretBytes(Zeroizing<Vec<u8>>);

impl SecretBytes {
    /// Wraps raw secret bytes in a zeroizing buffer.
    #[must_use]
    pub fn from_vec(bytes: Vec<u8>) -> Self {
        Self(Zeroizing::new(bytes))
    }

    /// Wraps an already-[`Zeroizing`] byte vector.
    #[must_use]
    pub fn from_zeroizing(bytes: Zeroizing<Vec<u8>>) -> Self {
        Self(bytes)
    }

    /// Returns a read-only view of the underlying secret bytes.
    #[must_use]
    pub fn as_bytes(&self) -> &[u8] {
        self.0.as_slice()
    }

    /// Returns the length of the secret payload in bytes.
    #[must_use]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Returns `true` if the secret payload is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl fmt::Debug for SecretBytes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretBytes([REDACTED])")
    }
}

impl fmt::Display for SecretBytes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}

/// Transient UTF-8 secret string backed by [`Zeroizing`].
///
/// Memory is overwritten with zeroes when dropped. Both [`fmt::Debug`] and
/// [`fmt::Display`] unconditionally print `[REDACTED]`.
pub struct SecretText(Zeroizing<String>);

impl SecretText {
    /// Wraps a [`Zeroizing`] string as a redacted secret text buffer.
    #[must_use]
    pub fn from_string(text: Zeroizing<String>) -> Self {
        Self(text)
    }

    /// Returns a read-only string slice of the secret text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }

    /// Converts this secret text into [`SecretBytes`] without leaving an
    /// unzeroized copy behind.
    #[must_use]
    pub fn into_bytes(mut self) -> SecretBytes {
        let raw = std::mem::take(&mut *self.0);
        SecretBytes::from_vec(raw.into_bytes())
    }
}

impl fmt::Debug for SecretText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretText([REDACTED])")
    }
}

impl fmt::Display for SecretText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}

/// Policy governing payload size and control-character checks before writing a
/// secret into a terminal PTY.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SanitizationPolicy {
    /// Maximum allowed payload size in bytes.
    pub max_bytes: usize,
    /// Whether LF (`\n`), CR (`\r`), and Unicode line/paragraph separators
    /// (`U+2028`, `U+2029`) are permitted in auto-fill payloads.
    ///
    /// Disabled by default to prevent unintended command execution.
    pub allow_newlines: bool,
    /// Whether horizontal tab (`\t`) is permitted in auto-fill payloads.
    pub allow_tab: bool,
}

impl Default for SanitizationPolicy {
    fn default() -> Self {
        Self {
            max_bytes: DEFAULT_MAX_PAYLOAD_BYTES,
            allow_newlines: false,
            allow_tab: false,
        }
    }
}

/// Validates that a [`SecretBytes`] payload is safe to write into a PTY sink
/// under the given [`SanitizationPolicy`].
///
/// Fails closed on non-UTF-8 payloads (including raw `0x80..=0x9F` bytes).
/// Rejects empty payloads, oversized payloads, NUL, ESC (`0x1b`), DEL (`0x7f`),
/// C0 control characters (except `\n`/`\r` and `\t` when explicitly allowed),
/// UTF-8 C1 control characters (`U+0080..=U+009F`, including 8-bit CSI
/// `U+009B`), Unicode bidirectional controls (`U+061C`, `U+200E`, `U+200F`,
/// `U+202A..=U+202E`, `U+2066..=U+2069`), and Unicode line/paragraph separators
/// (`U+2028`, `U+2029`) when `!policy.allow_newlines`.
///
/// # Errors
///
/// Returns [`SecretsBridgeError::PayloadEmpty`],
/// [`SecretsBridgeError::PayloadTooLarge`],
/// [`SecretsBridgeError::InvalidUtf8Payload`], or
/// [`SecretsBridgeError::DisallowedControlCharacter`].
pub fn sanitize_for_pty(
    secret: &SecretBytes,
    policy: &SanitizationPolicy,
) -> Result<(), SecretsBridgeError> {
    let bytes = secret.as_bytes();
    if bytes.is_empty() {
        return Err(SecretsBridgeError::PayloadEmpty);
    }
    if bytes.len() > policy.max_bytes {
        return Err(SecretsBridgeError::PayloadTooLarge {
            len: bytes.len(),
            max: policy.max_bytes,
        });
    }

    // Fail closed on invalid UTF-8 so raw 0x80..=0x9F C1 bytes can never bypass
    // scalar-value control-character inspection.
    let text = std::str::from_utf8(bytes).map_err(|_| SecretsBridgeError::InvalidUtf8Payload)?;

    for (offset, ch) in text.char_indices() {
        if ch == '\u{007f}' {
            return Err(SecretsBridgeError::DisallowedControlCharacter { offset });
        }
        if ('\u{0000}'..='\u{001f}').contains(&ch) {
            let allowed = match ch {
                '\n' | '\r' => policy.allow_newlines,
                '\t' => policy.allow_tab,
                _ => false,
            };
            if !allowed {
                return Err(SecretsBridgeError::DisallowedControlCharacter { offset });
            }
        }
        if ('\u{0080}'..='\u{009f}').contains(&ch) || is_bidi_control(ch) {
            return Err(SecretsBridgeError::DisallowedControlCharacter { offset });
        }
        if matches!(ch, '\u{2028}' | '\u{2029}') && !policy.allow_newlines {
            return Err(SecretsBridgeError::DisallowedControlCharacter { offset });
        }
    }

    Ok(())
}
