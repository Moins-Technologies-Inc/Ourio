//! Bounded DCS and CSI passthrough validators.

use crate::error::DropReason;

/// A bounded, control-safe Device Control String (`DCS`) payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatedDcs {
    bytes: Vec<u8>,
}

impl ValidatedDcs {
    /// Returns the validated raw DCS payload bytes.
    #[must_use]
    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// Consumes the wrapper and returns the owned payload buffer.
    #[must_use]
    pub fn into_bytes(self) -> Vec<u8> {
        self.bytes
    }
}

/// A bounded, ECMA-48-safe Control Sequence Introducer (`CSI`) payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatedCsi {
    bytes: Vec<u8>,
}

impl ValidatedCsi {
    /// Returns the validated raw CSI payload bytes (parameter + intermediate + final).
    #[must_use]
    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// Consumes the wrapper and returns the owned payload buffer.
    #[must_use]
    pub fn into_bytes(self) -> Vec<u8> {
        self.bytes
    }
}

pub(crate) fn parse_dcs(
    payload: &[u8],
    max_bytes: usize,
) -> Result<ValidatedDcs, DropReason> {
    if payload.is_empty() {
        return Err(DropReason::MalformedSyntax);
    }
    if payload.len() > max_bytes {
        return Err(DropReason::PayloadTooLarge);
    }
    for &b in payload {
        if b == 0 {
            return Err(DropReason::NulByte);
        }
        // Reject C0 controls, DEL, and raw/UTF-8 C1 control bytes (0x80..=0x9f,
        // including 0x9c ST and 0x9d OSC).
        if b < 0x20 || b == 0x7f || (0x80..=0x9f).contains(&b) {
            return Err(DropReason::ControlCharacter);
        }
    }
    if payload.iter().any(|&b| b >= 0x80) {
        return match std::str::from_utf8(payload) {
            Ok(text) if text.chars().any(char::is_control) => {
                Err(DropReason::ControlCharacter)
            }
            Ok(_) => Err(DropReason::MalformedSyntax),
            Err(_) => Err(DropReason::InvalidUtf8),
        };
    }
    Ok(ValidatedDcs {
        bytes: payload.to_vec(),
    })
}

pub(crate) fn parse_csi(
    payload: &[u8],
    max_bytes: usize,
) -> Result<ValidatedCsi, DropReason> {
    if payload.is_empty() {
        return Err(DropReason::MalformedSyntax);
    }
    if payload.len() > max_bytes {
        return Err(DropReason::PayloadTooLarge);
    }

    let (&final_byte, prefix) =
        payload.split_last().ok_or(DropReason::MalformedSyntax)?;

    // Reject NUL/control anywhere first so drop reasons are consistent.
    for &b in payload {
        if b == 0 {
            return Err(DropReason::NulByte);
        }
        if b < 0x20 || b == 0x7f {
            return Err(DropReason::ControlCharacter);
        }
    }

    // ECMA-48 CSI grammar: parameter bytes 0x30..=0x3F, intermediate 0x20..=0x2F, final 0x40..=0x7E.
    if !(0x40..=0x7e).contains(&final_byte) {
        return Err(DropReason::MalformedSyntax);
    }

    let mut in_intermediates = false;
    for &b in prefix {
        if (0x30..=0x3f).contains(&b) {
            if in_intermediates {
                return Err(DropReason::MalformedSyntax);
            }
        } else if (0x20..=0x2f).contains(&b) {
            in_intermediates = true;
        } else {
            return Err(DropReason::MalformedSyntax);
        }
    }

    Ok(ValidatedCsi {
        bytes: payload.to_vec(),
    })
}
