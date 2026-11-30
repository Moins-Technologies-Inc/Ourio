//! Strict OSC 7501 session activity, progress, and attention parser.

use crate::error::DropReason;

/// High-level session activity state reported via OSC 7501.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SessionActivityState {
    /// Session is idle at a prompt.
    Idle,
    /// Session is actively running a task.
    Running,
    /// Session requires user attention.
    Attention,
    /// Session encountered an error condition.
    Error,
}

/// Validated OSC 7501 session activity update.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SessionActivity {
    /// Optional validated activity state.
    pub state: Option<SessionActivityState>,
    /// Optional validated progress percentage in `0..=100`.
    pub progress: Option<u8>,
    /// Optional sanitized short human-readable label (zero control/ANSI chars).
    pub label: Option<String>,
}

pub(crate) fn parse_osc7501(
    payload: &[u8],
    max_bytes: usize,
    max_label_bytes: usize,
) -> Result<SessionActivity, DropReason> {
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
    if text.is_empty() {
        return Err(DropReason::MalformedSyntax);
    }

    let mut activity = SessionActivity::default();
    let mut parsed_any = false;

    for token in text.split(';') {
        if token.is_empty() {
            return Err(DropReason::MalformedSyntax);
        }
        if let Some((key, value)) = token.split_once('=') {
            match key {
                "state" => {
                    if activity.state.is_some() {
                        return Err(DropReason::MalformedSyntax);
                    }
                    activity.state = Some(parse_state(value)?);
                }
                "progress" => {
                    if activity.progress.is_some() {
                        return Err(DropReason::MalformedSyntax);
                    }
                    let pct = value
                        .parse::<u8>()
                        .map_err(|_| DropReason::InvalidProgress)?;
                    if pct > 100 {
                        return Err(DropReason::InvalidProgress);
                    }
                    activity.progress = Some(pct);
                }
                "label" => {
                    if activity.label.is_some() || value.is_empty() {
                        return Err(DropReason::MalformedSyntax);
                    }
                    if value.len() > max_label_bytes {
                        return Err(DropReason::PayloadTooLarge);
                    }
                    activity.label = Some(value.to_owned());
                }
                _ => return Err(DropReason::MalformedSyntax),
            }
            parsed_any = true;
        } else {
            if activity.state.is_some() {
                return Err(DropReason::MalformedSyntax);
            }
            activity.state = Some(parse_state(token)?);
            parsed_any = true;
        }
    }

    if !parsed_any {
        return Err(DropReason::MalformedSyntax);
    }

    Ok(activity)
}

fn parse_state(token: &str) -> Result<SessionActivityState, DropReason> {
    match token {
        "idle" => Ok(SessionActivityState::Idle),
        "running" => Ok(SessionActivityState::Running),
        "attention" => Ok(SessionActivityState::Attention),
        "error" => Ok(SessionActivityState::Error),
        _ => Err(DropReason::MalformedSyntax),
    }
}
