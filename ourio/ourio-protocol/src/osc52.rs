//! Strict OSC 52 clipboard validator (read disabled by default).

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;

use crate::error::DropReason;

const MAX_TARGET_SELECTORS: usize = 16;

/// Validated OSC 52 clipboard selection target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ClipboardTarget {
    /// System clipboard (`c`).
    Clipboard,
    /// Primary X11/Wayland selection (`p`).
    Primary,
    /// Secondary selection (`q`).
    Secondary,
    /// Select target (`s`).
    Select,
    /// Cut buffer `0..=7`.
    CutBuffer(u8),
}

/// Validated OSC 52 clipboard operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Osc52Action {
    /// Request to read clipboard contents (`?`). Only produced when `osc52_read == true`.
    Read {
        /// Validated clipboard targets.
        targets: Vec<ClipboardTarget>,
    },
    /// Request to write decoded bytes into clipboard targets.
    Write {
        /// Validated clipboard targets.
        targets: Vec<ClipboardTarget>,
        /// Strictly decoded clipboard payload bytes.
        data: Vec<u8>,
    },
    /// Request to clear clipboard targets (empty base64 payload).
    Clear {
        /// Validated clipboard targets.
        targets: Vec<ClipboardTarget>,
    },
}

pub(crate) fn parse_osc52(
    payload: &[u8],
    allow_read: bool,
    allow_write: bool,
    max_encoded_bytes: usize,
    max_decoded_bytes: usize,
) -> Result<Osc52Action, DropReason> {
    if payload.len() > max_encoded_bytes {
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

    let sep_pos = payload
        .iter()
        .position(|&b| b == b';')
        .ok_or(DropReason::MalformedSyntax)?;
    let selector_bytes = payload.get(..sep_pos).ok_or(DropReason::MalformedSyntax)?;
    let data_bytes = payload
        .get(sep_pos.saturating_add(1)..)
        .ok_or(DropReason::MalformedSyntax)?;

    let targets = parse_targets(selector_bytes)?;

    if data_bytes == b"?" {
        if !allow_read {
            return Err(DropReason::ClipboardReadDisabled);
        }
        return Ok(Osc52Action::Read { targets });
    }

    if !allow_write {
        return Err(DropReason::CapabilityDisabled);
    }

    if data_bytes.is_empty() {
        return Ok(Osc52Action::Clear { targets });
    }

    // Reject oversized decoded payloads before allocating the decode buffer.
    let max_b64_len = (max_decoded_bytes / 3)
        .saturating_add(usize::from(!max_decoded_bytes.is_multiple_of(3)))
        .saturating_mul(4);
    if data_bytes.len() > max_b64_len {
        return Err(DropReason::PayloadTooLarge);
    }

    let decoded = STANDARD
        .decode(data_bytes)
        .map_err(|_| DropReason::InvalidBase64)?;
    if decoded.len() > max_decoded_bytes {
        return Err(DropReason::PayloadTooLarge);
    }

    Ok(Osc52Action::Write {
        targets,
        data: decoded,
    })
}

fn parse_targets(selector: &[u8]) -> Result<Vec<ClipboardTarget>, DropReason> {
    if selector.is_empty() {
        return Ok(vec![ClipboardTarget::Clipboard]);
    }
    if selector.len() > MAX_TARGET_SELECTORS {
        return Err(DropReason::InvalidClipboardTarget);
    }

    let mut targets = Vec::with_capacity(selector.len());
    for &b in selector {
        let target = match b {
            b'c' => ClipboardTarget::Clipboard,
            b'p' => ClipboardTarget::Primary,
            b'q' => ClipboardTarget::Secondary,
            b's' => ClipboardTarget::Select,
            b'0'..=b'7' => ClipboardTarget::CutBuffer(b - b'0'),
            _ => return Err(DropReason::InvalidClipboardTarget),
        };
        targets.push(target);
    }
    Ok(targets)
}
