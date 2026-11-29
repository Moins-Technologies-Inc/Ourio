//! Strict OSC 133 shell-integration command lifecycle parser (`A`, `B`, `C`, `D`).

use crate::error::DropReason;

const MAX_METADATA_PAIRS: usize = 16;
const MAX_KEY_BYTES: usize = 32;

/// Validated OSC 133 shell-integration command lifecycle event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShellIntegrationEvent {
    /// Prompt start (`OSC 133 ; A`).
    PromptStart {
        /// Validated optional `key=value` metadata pairs.
        metadata: Vec<(String, String)>,
    },
    /// Command input start (`OSC 133 ; B`).
    CommandStart {
        /// Validated optional `key=value` metadata pairs.
        metadata: Vec<(String, String)>,
    },
    /// Command execution started (`OSC 133 ; C`).
    CommandExecuted {
        /// Validated optional `key=value` metadata pairs.
        metadata: Vec<(String, String)>,
    },
    /// Command execution finished (`OSC 133 ; D [; <exit_code>] [; k=v ...]`).
    CommandFinished {
        /// Optional validated process exit status.
        exit_code: Option<i32>,
        /// Validated optional `key=value` metadata pairs.
        metadata: Vec<(String, String)>,
    },
}

pub(crate) fn parse_osc133(
    payload: &[u8],
    max_bytes: usize,
) -> Result<ShellIntegrationEvent, DropReason> {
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

    let text = std::str::from_utf8(payload).map_err(|_| DropReason::InvalidUtf8)?;
    if text.chars().any(crate::is_forbidden_control_or_bidi) {
        return Err(DropReason::ControlCharacter);
    }

    let mut parts = text.split(';');
    let marker = parts.next().ok_or(DropReason::MalformedSyntax)?;

    match marker {
        "A" => Ok(ShellIntegrationEvent::PromptStart {
            metadata: parse_metadata(parts)?,
        }),
        "B" => Ok(ShellIntegrationEvent::CommandStart {
            metadata: parse_metadata(parts)?,
        }),
        "C" => Ok(ShellIntegrationEvent::CommandExecuted {
            metadata: parse_metadata(parts)?,
        }),
        "D" => {
            let mut exit_code = None;
            let mut metadata = Vec::new();
            let mut saw_first = false;

            for token in parts {
                if !saw_first {
                    saw_first = true;
                    if token.is_empty() {
                        continue;
                    }
                    if !token.contains('=') {
                        let parsed = token
                            .parse::<i32>()
                            .map_err(|_| DropReason::InvalidExitCode)?;
                        exit_code = Some(parsed);
                        continue;
                    }
                }
                push_metadata_pair(&mut metadata, token)?;
            }

            Ok(ShellIntegrationEvent::CommandFinished {
                exit_code,
                metadata,
            })
        }
        _ => Err(DropReason::MalformedSyntax),
    }
}

fn parse_metadata<'a>(
    parts: impl Iterator<Item = &'a str>,
) -> Result<Vec<(String, String)>, DropReason> {
    let mut metadata = Vec::new();
    for token in parts {
        if token.is_empty() {
            continue;
        }
        push_metadata_pair(&mut metadata, token)?;
    }
    Ok(metadata)
}

fn push_metadata_pair(
    metadata: &mut Vec<(String, String)>,
    token: &str,
) -> Result<(), DropReason> {
    if metadata.len() >= MAX_METADATA_PAIRS {
        return Err(DropReason::PayloadTooLarge);
    }
    let (key, value) = token.split_once('=').ok_or(DropReason::MalformedSyntax)?;
    if key.is_empty() || key.len() > MAX_KEY_BYTES {
        return Err(DropReason::MalformedSyntax);
    }
    if !key
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return Err(DropReason::MalformedSyntax);
    }
    if metadata.iter().any(|(existing, _)| existing == key) {
        return Err(DropReason::MalformedSyntax);
    }
    metadata.push((key.to_owned(), value.to_owned()));
    Ok(())
}
