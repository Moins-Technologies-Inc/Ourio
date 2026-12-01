//! OSC 7501 (program progress and attention badge) parser and hierarchical aggregator.

use crate::error::ParityError;
use crate::is_forbidden_control_or_bidi;

const MAX_OSC7501_BODY_BYTES: usize = 512;
const MAX_OSC7501_FIELDS: usize = 8;

/// Progress state reported via OSC 7501 (Zellij v0.46 + Ourio).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ProgressState {
    /// No active progress indicator.
    #[default]
    Hidden,
    /// Indeterminate / pulsing progress.
    Indeterminate,
    /// Determinate normal progress.
    Normal,
    /// Progress is paused.
    Paused,
    /// An error state requiring user notice.
    Error,
}

impl ProgressState {
    /// Returns the deterministic severity rank used when aggregating badges.
    ///
    /// Higher rank dominates: `Error > Paused > Normal > Indeterminate > Hidden`.
    #[must_use]
    pub const fn priority(self) -> u8 {
        match self {
            Self::Hidden => 0,
            Self::Indeterminate => 1,
            Self::Normal => 2,
            Self::Paused => 3,
            Self::Error => 4,
        }
    }
}

/// Parsed OSC 7501 update for a single pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Osc7501Update {
    /// Reported progress state.
    pub state: ProgressState,
    /// Optional progress percentage in `0..=100`.
    pub percent: Option<u8>,
    /// Whether the attention / bell flag is raised.
    pub attention: bool,
}

/// Deterministic aggregated attention/progress badge at pane, tab, or workspace scope.
///
/// # Examples
///
/// ```
/// use ourio_osc_parity::{AttentionBadge, ProgressState, aggregate_badges};
///
/// let a = AttentionBadge::from_pane(ProgressState::Normal, Some(40), false);
/// let b = AttentionBadge::from_pane(ProgressState::Error, Some(100), true);
/// let combined = aggregate_badges([a, b]);
/// assert_eq!(combined.state, ProgressState::Error);
/// assert!(combined.attention);
/// assert_eq!(combined.attention_count, 1);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AttentionBadge {
    /// Highest-priority progress state across the aggregated scope.
    pub state: ProgressState,
    /// Aggregated progress percentage (`0..=100`), if any contributing pane reports one.
    pub percent: Option<u8>,
    /// `true` if any pane in the scope has attention raised.
    pub attention: bool,
    /// Number of panes in the scope currently requesting attention.
    pub attention_count: usize,
}

impl AttentionBadge {
    /// Builds a single-pane badge from its state, percentage, and attention flag.
    ///
    /// Percentages are normalized to `None` for [`ProgressState::Hidden`] and
    /// [`ProgressState::Indeterminate`].
    #[must_use]
    pub const fn from_pane(
        state: ProgressState,
        percent: Option<u8>,
        attention: bool,
    ) -> Self {
        let normalized_percent = match state {
            ProgressState::Hidden | ProgressState::Indeterminate => None,
            ProgressState::Normal | ProgressState::Paused | ProgressState::Error => {
                percent
            }
        };
        Self {
            state,
            percent: normalized_percent,
            attention,
            attention_count: if attention { 1 } else { 0 },
        }
    }
}

/// Aggregates an iterator of badges into a deterministic summary badge.
///
/// - `state` chooses the highest [`ProgressState::priority`].
/// - `attention` is `true` if any input has `attention == true`.
/// - `attention_count` sums all `attention_count` values saturating at `usize::MAX`.
/// - `percent` averages reported percentages among panes that provide one (integer floor).
#[must_use]
pub fn aggregate_badges<I>(badges: I) -> AttentionBadge
where
    I: IntoIterator<Item = AttentionBadge>,
{
    let mut best_state = ProgressState::Hidden;
    let mut attention = false;
    let mut attention_count = 0usize;
    let mut percent_sum = 0u64;
    let mut percent_count = 0u64;

    for badge in badges {
        if badge.state.priority() > best_state.priority() {
            best_state = badge.state;
        }
        if badge.attention {
            attention = true;
        }
        attention_count = attention_count.saturating_add(badge.attention_count);
        if let Some(pct) = badge.percent {
            percent_sum = percent_sum.saturating_add(u64::from(pct));
            percent_count = percent_count.saturating_add(1);
        }
    }

    let percent = percent_sum
        .checked_div(percent_count)
        .and_then(|avg| u8::try_from(avg).ok());

    AttentionBadge {
        state: best_state,
        percent,
        attention,
        attention_count,
    }
}

/// Parses an OSC 7501 body (the portion after `7501;`).
///
/// Accepts both `k=v` parameters (`state=normal;progress=42;attention=1`) and positional
/// form (`<state>[;<percent>[;<attention>]]`).
///
/// # Errors
///
/// Returns [`ParityError::InvalidOsc7501`] if state is unknown, percentage exceeds `100`,
/// or syntax is malformed.
///
/// # Examples
///
/// ```
/// use ourio_osc_parity::{ProgressState, parse_osc7501};
///
/// let update = parse_osc7501(b"state=normal;progress=75;attention=1").unwrap();
/// assert_eq!(update.state, ProgressState::Normal);
/// assert_eq!(update.percent, Some(75));
/// assert!(update.attention);
/// ```
pub fn parse_osc7501(body: &[u8]) -> Result<Osc7501Update, ParityError> {
    if body.is_empty() {
        return Err(ParityError::InvalidOsc7501 {
            reason: "empty OSC 7501 payload",
        });
    }
    if body.len() > MAX_OSC7501_BODY_BYTES {
        return Err(ParityError::InvalidOsc7501 {
            reason: "OSC 7501 payload exceeds maximum length",
        });
    }
    let text = std::str::from_utf8(body).map_err(|_| ParityError::InvalidOsc7501 {
        reason: "OSC 7501 payload is not valid UTF-8",
    })?;
    if text.chars().any(is_forbidden_control_or_bidi) {
        return Err(ParityError::InvalidOsc7501 {
            reason: "OSC 7501 payload contains control or bidi character",
        });
    }

    let mut field_count = 0usize;
    let mut has_non_empty = false;
    let mut has_kv = false;
    for token in text.split(';') {
        field_count += 1;
        if field_count > MAX_OSC7501_FIELDS {
            return Err(ParityError::InvalidOsc7501 {
                reason: "too many OSC 7501 fields",
            });
        }
        if !token.is_empty() {
            has_non_empty = true;
            if token.contains('=') {
                has_kv = true;
            }
        }
    }
    if !has_non_empty {
        return Err(ParityError::InvalidOsc7501 {
            reason: "empty OSC 7501 fields",
        });
    }

    if has_kv {
        parse_kv_osc7501(text.split(';').filter(|s| !s.is_empty()))
    } else {
        parse_positional_osc7501(text.split(';'))
    }
}

fn parse_kv_osc7501<'a, I>(parts: I) -> Result<Osc7501Update, ParityError>
where
    I: Iterator<Item = &'a str>,
{
    let mut state: Option<ProgressState> = None;
    let mut percent: Option<u8> = None;
    let mut attention: Option<bool> = None;

    for token in parts {
        let (key, val) = token.split_once('=').ok_or(ParityError::InvalidOsc7501 {
            reason: "mixed positional and k=v fields in OSC 7501",
        })?;
        match key {
            "state" | "s" => {
                if state.is_some() {
                    return Err(ParityError::InvalidOsc7501 {
                        reason: "duplicate state key in OSC 7501",
                    });
                }
                state = Some(parse_state(val)?);
            }
            "progress" | "percent" | "p" => {
                if percent.is_some() {
                    return Err(ParityError::InvalidOsc7501 {
                        reason: "duplicate progress key in OSC 7501",
                    });
                }
                percent = Some(parse_percent(val)?);
            }
            "attention" | "bell" | "a" => {
                if attention.is_some() {
                    return Err(ParityError::InvalidOsc7501 {
                        reason: "duplicate attention key in OSC 7501",
                    });
                }
                attention = Some(parse_bool_flag(val)?);
            }
            _ => {
                return Err(ParityError::InvalidOsc7501 {
                    reason: "unknown OSC 7501 key",
                });
            }
        }
    }

    let final_state = state.ok_or(ParityError::InvalidOsc7501 {
        reason: "missing state field in OSC 7501",
    })?;
    let final_percent = if matches!(
        final_state,
        ProgressState::Hidden | ProgressState::Indeterminate
    ) {
        None
    } else {
        percent
    };
    let final_attention = attention.unwrap_or(false);

    tracing::debug!(
        state = ?final_state,
        percent = ?final_percent,
        attention = final_attention,
        "parsed OSC 7501"
    );

    Ok(Osc7501Update {
        state: final_state,
        percent: final_percent,
        attention: final_attention,
    })
}

fn parse_positional_osc7501<'a, I>(mut parts: I) -> Result<Osc7501Update, ParityError>
where
    I: Iterator<Item = &'a str>,
{
    let first = parts.next().ok_or(ParityError::InvalidOsc7501 {
        reason: "missing OSC 7501 state",
    })?;
    if first.is_empty() {
        return Err(ParityError::InvalidOsc7501 {
            reason: "missing OSC 7501 state",
        });
    }
    let state = parse_state(first)?;
    let percent = match parts.next() {
        Some("") | None => None,
        Some(raw) => Some(parse_percent(raw)?),
    };
    let attention = match parts.next() {
        Some("") | None => false,
        Some(raw) => parse_bool_flag(raw)?,
    };
    if parts.next().is_some() {
        return Err(ParityError::InvalidOsc7501 {
            reason: "too many positional OSC 7501 fields",
        });
    }
    let final_percent =
        if matches!(state, ProgressState::Hidden | ProgressState::Indeterminate) {
            None
        } else {
            percent
        };
    Ok(Osc7501Update {
        state,
        percent: final_percent,
        attention,
    })
}

fn parse_state(raw: &str) -> Result<ProgressState, ParityError> {
    match raw {
        "hidden" | "0" => Ok(ProgressState::Hidden),
        "normal" | "1" => Ok(ProgressState::Normal),
        "error" | "2" => Ok(ProgressState::Error),
        "indeterminate" | "3" => Ok(ProgressState::Indeterminate),
        "paused" | "4" => Ok(ProgressState::Paused),
        _ => Err(ParityError::InvalidOsc7501 {
            reason: "unknown OSC 7501 progress state",
        }),
    }
}

fn parse_percent(raw: &str) -> Result<u8, ParityError> {
    let value = raw.parse::<u8>().map_err(|_| ParityError::InvalidOsc7501 {
        reason: "invalid OSC 7501 percentage",
    })?;
    if value > 100 {
        return Err(ParityError::InvalidOsc7501 {
            reason: "OSC 7501 percentage exceeds 100",
        });
    }
    Ok(value)
}

fn parse_bool_flag(raw: &str) -> Result<bool, ParityError> {
    match raw {
        "1" | "true" | "yes" | "bell" => Ok(true),
        "0" | "false" | "no" => Ok(false),
        _ => Err(ParityError::InvalidOsc7501 {
            reason: "invalid OSC 7501 attention flag",
        }),
    }
}
