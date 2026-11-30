//! Strict OSC 7 (`file://<host>/<path>`) working-directory validator.

use std::path::{Component, Path, PathBuf};

use crate::error::{DropReason, ProtocolError, ProtocolKind};

/// A validated absolute local working directory parsed from an OSC 7 URI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatedCwd {
    path: PathBuf,
}

impl ValidatedCwd {
    /// Returns the validated absolute path.
    #[must_use]
    pub fn as_path(&self) -> &Path {
        &self.path
    }

    /// Consumes the wrapper and returns the owned [`PathBuf`].
    #[must_use]
    pub fn into_path_buf(self) -> PathBuf {
        self.path
    }

    /// Canonicalizes the directory on the local host filesystem.
    ///
    /// Verifies that the canonical target exists and is a directory. When `allowed_root`
    /// is provided, also canonicalizes `allowed_root` and rejects symlinks that resolve
    /// outside that root with [`DropReason::SymlinkEscape`].
    ///
    /// # Errors
    ///
    /// Returns [`ProtocolError::Dropped`] with [`DropReason::PathNotDirectory`] if the
    /// path (or `allowed_root`) cannot be canonicalized or is not a directory, or
    /// [`DropReason::SymlinkEscape`] if the canonical path leaves `allowed_root`.
    pub fn canonicalize(
        &self,
        allowed_root: Option<&Path>,
    ) -> Result<PathBuf, ProtocolError> {
        let byte_len = self.path.as_os_str().len();
        let canonical =
            std::fs::canonicalize(&self.path).map_err(|_| ProtocolError::Dropped {
                protocol: ProtocolKind::Osc7,
                reason: DropReason::PathNotDirectory,
                byte_len,
            })?;

        if !canonical.is_dir() {
            return Err(ProtocolError::Dropped {
                protocol: ProtocolKind::Osc7,
                reason: DropReason::PathNotDirectory,
                byte_len,
            });
        }

        if let Some(root) = allowed_root {
            let canonical_root =
                std::fs::canonicalize(root).map_err(|_| ProtocolError::Dropped {
                    protocol: ProtocolKind::Osc7,
                    reason: DropReason::PathNotDirectory,
                    byte_len,
                })?;
            if !canonical.starts_with(&canonical_root) {
                return Err(ProtocolError::Dropped {
                    protocol: ProtocolKind::Osc7,
                    reason: DropReason::SymlinkEscape,
                    byte_len,
                });
            }
        }

        Ok(canonical)
    }
}

pub(crate) fn parse_osc7(
    payload: &[u8],
    local_hostname: Option<&str>,
    max_bytes: usize,
) -> Result<ValidatedCwd, DropReason> {
    if payload.len() > max_bytes {
        return Err(DropReason::PayloadTooLarge);
    }
    for &b in payload {
        if b == 0 {
            return Err(DropReason::NulByte);
        }
        if b < 0x20 || b == 0x7f {
            return Err(DropReason::ControlCharacter);
        }
    }

    let uri = std::str::from_utf8(payload).map_err(|_| DropReason::InvalidUtf8)?;
    if uri.chars().any(crate::is_forbidden_control_or_bidi) {
        return Err(DropReason::ControlCharacter);
    }
    let rest = uri
        .strip_prefix("file://")
        .ok_or(DropReason::InvalidScheme)?;

    let slash_idx = rest.find('/').ok_or(DropReason::RelativePath)?;
    let host = rest.get(..slash_idx).ok_or(DropReason::MalformedSyntax)?;
    let raw_path = rest.get(slash_idx..).ok_or(DropReason::MalformedSyntax)?;

    validate_host(host, local_hostname)?;
    if raw_path.contains('?') || raw_path.contains('#') {
        return Err(DropReason::MalformedSyntax);
    }
    let decoded = strict_percent_decode(raw_path.as_bytes())?;

    if !decoded.starts_with('/') {
        return Err(DropReason::RelativePath);
    }
    if decoded.starts_with("//") {
        return Err(DropReason::MalformedSyntax);
    }

    let path = PathBuf::from(decoded);
    for component in path.components() {
        if matches!(component, Component::ParentDir) {
            return Err(DropReason::PathTraversal);
        }
    }

    Ok(ValidatedCwd { path })
}

fn validate_host(host: &str, local_hostname: Option<&str>) -> Result<(), DropReason> {
    if host.is_empty() || host.eq_ignore_ascii_case("localhost") {
        return Ok(());
    }
    if host.contains('@') || host.contains(':') || host.contains('%') {
        return Err(DropReason::ForeignHost);
    }
    if let Some(expected) = local_hostname
        && !expected.is_empty()
        && host.eq_ignore_ascii_case(expected)
    {
        return Ok(());
    }
    Err(DropReason::ForeignHost)
}

fn strict_percent_decode(input: &[u8]) -> Result<String, DropReason> {
    let mut out = Vec::with_capacity(input.len());
    let mut iter = input.iter().copied();

    while let Some(b) = iter.next() {
        if b == b'%' {
            let hi = iter.next().ok_or(DropReason::MalformedSyntax)?;
            let lo = iter.next().ok_or(DropReason::MalformedSyntax)?;
            let val = (hex_nibble(hi)? << 4) | hex_nibble(lo)?;
            if val == 0 {
                return Err(DropReason::NulByte);
            }
            if val < 0x20 || val == 0x7f {
                return Err(DropReason::ControlCharacter);
            }
            out.push(val);
        } else {
            out.push(b);
        }
    }

    let s = String::from_utf8(out).map_err(|_| DropReason::InvalidUtf8)?;
    if s.chars().any(crate::is_forbidden_control_or_bidi) {
        return Err(DropReason::ControlCharacter);
    }
    Ok(s)
}

const fn hex_nibble(b: u8) -> Result<u8, DropReason> {
    match b {
        b'0'..=b'9' => Ok(b - b'0'),
        b'a'..=b'f' => Ok(b - b'a' + 10),
        b'A'..=b'F' => Ok(b - b'A' + 10),
        _ => Err(DropReason::MalformedSyntax),
    }
}
