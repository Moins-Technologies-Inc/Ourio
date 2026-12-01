//! OSC 7 (working directory URI) parser and security validator.

use std::path::{Component, Path, PathBuf};

use crate::error::ParityError;
use crate::is_forbidden_control_or_bidi;

const MAX_OSC7_URI_BYTES: usize = 4096;

/// A validated absolute working directory path extracted from an OSC 7 `file://` URI.
///
/// # Examples
///
/// ```
/// use std::path::Path;
/// use ourio_osc_parity::parse_osc7;
///
/// let cwd = parse_osc7(b"file://localhost/tmp/my%20dir").unwrap();
/// assert_eq!(cwd.host(), "localhost");
/// assert_eq!(cwd.as_path(), Path::new("/tmp/my dir"));
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatedCwd {
    host: String,
    path: PathBuf,
}

impl ValidatedCwd {
    /// Returns the validated host component from the `file://` URI (may be empty for `file:///`).
    #[must_use]
    pub fn host(&self) -> &str {
        &self.host
    }

    /// Returns the validated, percent-decoded absolute path.
    #[must_use]
    pub fn as_path(&self) -> &Path {
        &self.path
    }
}

/// Parses and validates an OSC 7 payload (`file://<host><percent-encoded-path>`).
///
/// Rejects non-`file://` schemes, invalid percent encodings, NUL bytes, control or bidi
/// characters, relative paths, and any `..` path traversal components.
///
/// # Errors
///
/// Returns [`ParityError::InvalidOsc7`] if the payload fails any validation rule.
///
/// # Examples
///
/// ```
/// use ourio_osc_parity::parse_osc7;
///
/// assert!(parse_osc7(b"file:///tmp/work").is_ok());
/// assert!(parse_osc7(b"file://localhost/tmp/../etc").is_err());
/// ```
pub fn parse_osc7(payload: &[u8]) -> Result<ValidatedCwd, ParityError> {
    if payload.is_empty() {
        return Err(ParityError::InvalidOsc7 {
            reason: "empty OSC 7 payload",
        });
    }
    if payload.len() > MAX_OSC7_URI_BYTES {
        return Err(ParityError::InvalidOsc7 {
            reason: "OSC 7 payload exceeds maximum length",
        });
    }
    if payload.contains(&0) {
        return Err(ParityError::InvalidOsc7 {
            reason: "OSC 7 payload contains NUL byte",
        });
    }

    let raw_str = std::str::from_utf8(payload).map_err(|_| ParityError::InvalidOsc7 {
        reason: "OSC 7 payload is not valid UTF-8",
    })?;

    if raw_str.chars().any(is_forbidden_control_or_bidi) {
        return Err(ParityError::InvalidOsc7 {
            reason: "OSC 7 payload contains control or bidi character",
        });
    }

    let rest = raw_str
        .strip_prefix("file://")
        .ok_or(ParityError::InvalidOsc7 {
            reason: "OSC 7 URI must use file:// scheme",
        })?;

    let slash_idx = rest.find('/').ok_or(ParityError::InvalidOsc7 {
        reason: "OSC 7 URI must contain an absolute path",
    })?;

    let host = rest.get(..slash_idx).ok_or(ParityError::InvalidOsc7 {
        reason: "invalid host slice",
    })?;
    let encoded_path = rest.get(slash_idx..).ok_or(ParityError::InvalidOsc7 {
        reason: "invalid path slice",
    })?;

    validate_host(host)?;

    let decoded_bytes = percent_decode(encoded_path.as_bytes())?;
    if decoded_bytes.contains(&0) {
        return Err(ParityError::InvalidOsc7 {
            reason: "decoded OSC 7 path contains NUL byte",
        });
    }

    let decoded_str =
        String::from_utf8(decoded_bytes).map_err(|_| ParityError::InvalidOsc7 {
            reason: "decoded OSC 7 path is not valid UTF-8",
        })?;

    if decoded_str.chars().any(is_forbidden_control_or_bidi) {
        return Err(ParityError::InvalidOsc7 {
            reason: "decoded OSC 7 path contains control or bidi character",
        });
    }

    if !decoded_str.starts_with('/') {
        return Err(ParityError::InvalidOsc7 {
            reason: "decoded OSC 7 path must be absolute",
        });
    }

    let path = PathBuf::from(&decoded_str);
    for component in path.components() {
        if matches!(component, Component::ParentDir) {
            return Err(ParityError::InvalidOsc7 {
                reason: "OSC 7 path contains parent directory traversal",
            });
        }
    }

    tracing::debug!(
        host_len = host.len(),
        path_len = decoded_str.len(),
        "validated OSC 7"
    );
    Ok(ValidatedCwd {
        host: host.to_owned(),
        path,
    })
}

fn validate_host(host: &str) -> Result<(), ParityError> {
    if host.len() > 255 {
        return Err(ParityError::InvalidOsc7 {
            reason: "OSC 7 host exceeds 255 bytes",
        });
    }
    for byte in host.bytes() {
        let allowed =
            byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b':');
        if !allowed {
            return Err(ParityError::InvalidOsc7 {
                reason: "OSC 7 host contains invalid character",
            });
        }
    }
    Ok(())
}

fn percent_decode(input: &[u8]) -> Result<Vec<u8>, ParityError> {
    let mut out = Vec::with_capacity(input.len());
    let mut iter = input.iter().copied();
    while let Some(b) = iter.next() {
        if b == b'%' {
            let hi = iter.next().ok_or(ParityError::InvalidOsc7 {
                reason: "truncated percent-encoding escape",
            })?;
            let lo = iter.next().ok_or(ParityError::InvalidOsc7 {
                reason: "truncated percent-encoding escape",
            })?;
            let hi_val = hex_nibble(hi)?;
            let lo_val = hex_nibble(lo)?;
            out.push((hi_val << 4) | lo_val);
        } else {
            out.push(b);
        }
    }
    Ok(out)
}

fn hex_nibble(byte: u8) -> Result<u8, ParityError> {
    match byte {
        b'0'..=b'9' => Ok(byte - b'0'),
        b'a'..=b'f' => Ok(byte - b'a' + 10),
        b'A'..=b'F' => Ok(byte - b'A' + 10),
        _ => Err(ParityError::InvalidOsc7 {
            reason: "invalid hex digit in percent-encoding",
        }),
    }
}
