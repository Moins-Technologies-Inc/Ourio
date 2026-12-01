//! OSC 133 (FinalTerm / shell integration) command lifecycle parser and state tracker.

use std::collections::BTreeMap;

use crate::error::ParityError;
use crate::is_forbidden_control_or_bidi;

const MAX_META_KEY_LEN: usize = 32;
const MAX_META_VAL_LEN: usize = 128;

/// Structured OSC 133 shell integration event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Osc133Event {
    /// `133;A` — Prompt start.
    PromptStart {
        /// Optional validated `k=v` metadata pairs.
        metadata: BTreeMap<String, String>,
    },
    /// `133;B` — Command input start (end of prompt).
    CommandStart {
        /// Optional validated `k=v` metadata pairs.
        metadata: BTreeMap<String, String>,
    },
    /// `133;C` — Command execution start (output begins).
    CommandExecuted {
        /// Optional validated `k=v` metadata pairs.
        metadata: BTreeMap<String, String>,
    },
    /// `133;D[;<exit_code>]` — Command finished with optional exit code.
    CommandFinished {
        /// Optional signed or unsigned exit status parsed as `i32`.
        exit_code: Option<i32>,
        /// Optional validated `k=v` metadata pairs.
        metadata: BTreeMap<String, String>,
    },
}

/// Deterministic lifecycle phase of a shell pane driven by OSC 133 events.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CommandPhase {
    /// No OSC 133 marker has been observed yet.
    #[default]
    Idle,
    /// Prompt is being rendered (`133;A`).
    Prompt,
    /// User is entering a command (`133;B`).
    CommandInput,
    /// Command is executing (`133;C`).
    Running,
    /// Command finished (`133;D`).
    Finished,
}

/// Per-pane command lifecycle state derived strictly from OSC 133 markers.
///
/// Raw command text is never captured or stored.
///
/// # Examples
///
/// ```
/// use ourio_osc_parity::{CommandLifecycleState, CommandPhase, parse_osc133};
///
/// let mut state = CommandLifecycleState::default();
/// state.apply(&parse_osc133(b"A", 16).unwrap());
/// assert_eq!(state.phase(), CommandPhase::Prompt);
/// state.apply(&parse_osc133(b"D;0", 16).unwrap());
/// assert_eq!(state.phase(), CommandPhase::Finished);
/// assert_eq!(state.last_exit_code(), Some(0));
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CommandLifecycleState {
    phase: CommandPhase,
    last_exit_code: Option<i32>,
    completed_commands: u64,
    last_metadata: BTreeMap<String, String>,
}

impl CommandLifecycleState {
    /// Returns the current lifecycle phase.
    #[must_use]
    pub fn phase(&self) -> CommandPhase {
        self.phase
    }

    /// Returns the most recently reported exit code from `133;D;<code?>`, if any.
    #[must_use]
    pub fn last_exit_code(&self) -> Option<i32> {
        self.last_exit_code
    }

    /// Returns the count of `133;D` command-finished transitions observed.
    #[must_use]
    pub fn completed_commands(&self) -> u64 {
        self.completed_commands
    }

    /// Returns the validated metadata attached to the most recent OSC 133 marker.
    #[must_use]
    pub fn last_metadata(&self) -> &BTreeMap<String, String> {
        &self.last_metadata
    }

    /// Applies an [`Osc133Event`] transition deterministically.
    pub fn apply(&mut self, event: &Osc133Event) {
        match event {
            Osc133Event::PromptStart { metadata } => {
                self.phase = CommandPhase::Prompt;
                self.last_metadata = metadata.clone();
            }
            Osc133Event::CommandStart { metadata } => {
                self.phase = CommandPhase::CommandInput;
                self.last_metadata = metadata.clone();
            }
            Osc133Event::CommandExecuted { metadata } => {
                self.phase = CommandPhase::Running;
                self.last_metadata = metadata.clone();
            }
            Osc133Event::CommandFinished {
                exit_code,
                metadata,
            } => {
                self.phase = CommandPhase::Finished;
                self.last_exit_code = *exit_code;
                self.completed_commands = self.completed_commands.saturating_add(1);
                self.last_metadata = metadata.clone();
            }
        }
    }
}

/// Parses an OSC 133 body (the portion after `133;`).
///
/// Supports `A`, `B`, `C`, and `D[;<exit_code>]` followed by optional `;k=v` metadata.
///
/// # Errors
///
/// Returns [`ParityError::InvalidOsc133`] if the marker, exit code, or metadata is invalid.
///
/// # Examples
///
/// ```
/// use ourio_osc_parity::{Osc133Event, parse_osc133};
///
/// let ev = parse_osc133(b"D;-1;err=sig", 16).unwrap();
/// match ev {
///     Osc133Event::CommandFinished { exit_code, metadata } => {
///         assert_eq!(exit_code, Some(-1));
///         assert_eq!(metadata.get("err").map(String::as_str), Some("sig"));
///     }
///     _ => unreachable!(),
/// }
/// ```
pub fn parse_osc133(
    body: &[u8],
    max_metadata_pairs: usize,
) -> Result<Osc133Event, ParityError> {
    if body.is_empty() {
        return Err(ParityError::InvalidOsc133 {
            reason: "empty OSC 133 payload",
        });
    }
    let text = std::str::from_utf8(body).map_err(|_| ParityError::InvalidOsc133 {
        reason: "OSC 133 payload is not valid UTF-8",
    })?;
    if text.chars().any(is_forbidden_control_or_bidi) {
        return Err(ParityError::InvalidOsc133 {
            reason: "OSC 133 payload contains control or bidi character",
        });
    }

    let mut parts = text.split(';');
    let marker = parts.next().ok_or(ParityError::InvalidOsc133 {
        reason: "missing OSC 133 marker",
    })?;

    match marker {
        "A" => {
            let metadata = parse_metadata(parts, max_metadata_pairs)?;
            tracing::debug!(marker = "A", meta_count = metadata.len(), "parsed OSC 133");
            Ok(Osc133Event::PromptStart { metadata })
        }
        "B" => {
            let metadata = parse_metadata(parts, max_metadata_pairs)?;
            tracing::debug!(marker = "B", meta_count = metadata.len(), "parsed OSC 133");
            Ok(Osc133Event::CommandStart { metadata })
        }
        "C" => {
            let metadata = parse_metadata(parts, max_metadata_pairs)?;
            tracing::debug!(marker = "C", meta_count = metadata.len(), "parsed OSC 133");
            Ok(Osc133Event::CommandExecuted { metadata })
        }
        "D" => {
            let mut exit_code: Option<i32> = None;
            let mut metadata = BTreeMap::new();
            let mut pair_count = 0usize;
            let mut first = true;
            for token in parts {
                if token.is_empty() {
                    first = false;
                    continue;
                }
                if first && !token.contains('=') {
                    let parsed =
                        token
                            .parse::<i32>()
                            .map_err(|_| ParityError::InvalidOsc133 {
                                reason: "invalid OSC 133;D exit code",
                            })?;
                    exit_code = Some(parsed);
                    first = false;
                } else {
                    first = false;
                    insert_metadata_pair(
                        &mut metadata,
                        &mut pair_count,
                        token,
                        max_metadata_pairs,
                    )?;
                }
            }
            tracing::debug!(
                marker = "D",
                has_exit_code = exit_code.is_some(),
                meta_count = metadata.len(),
                "parsed OSC 133"
            );
            Ok(Osc133Event::CommandFinished {
                exit_code,
                metadata,
            })
        }
        _ => Err(ParityError::InvalidOsc133 {
            reason: "unknown OSC 133 marker",
        }),
    }
}

fn parse_metadata<'a, I>(
    parts: I,
    max_metadata_pairs: usize,
) -> Result<BTreeMap<String, String>, ParityError>
where
    I: Iterator<Item = &'a str>,
{
    let mut map = BTreeMap::new();
    let mut pair_count = 0usize;
    for token in parts {
        if token.is_empty() {
            continue;
        }
        insert_metadata_pair(&mut map, &mut pair_count, token, max_metadata_pairs)?;
    }
    Ok(map)
}

fn insert_metadata_pair(
    map: &mut BTreeMap<String, String>,
    pair_count: &mut usize,
    token: &str,
    max_metadata_pairs: usize,
) -> Result<(), ParityError> {
    if *pair_count >= max_metadata_pairs {
        return Err(ParityError::InvalidOsc133 {
            reason: "too many OSC 133 metadata pairs",
        });
    }
    *pair_count += 1;

    let (key, val) = token.split_once('=').ok_or(ParityError::InvalidOsc133 {
        reason: "OSC 133 metadata entry must be k=v",
    })?;
    if key.is_empty() || key.len() > MAX_META_KEY_LEN || val.len() > MAX_META_VAL_LEN {
        return Err(ParityError::InvalidOsc133 {
            reason: "OSC 133 metadata key or value length out of bounds",
        });
    }
    if !key
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return Err(ParityError::InvalidOsc133 {
            reason: "OSC 133 metadata key contains invalid character",
        });
    }
    // Never accept any key attempting to smuggle raw command text (cmdline, cmdline_url, cmd*, command*).
    let is_cmd_key = key
        .get(..3)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("cmd"))
        || key
            .get(..7)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("command"));
    if is_cmd_key {
        return Err(ParityError::InvalidOsc133 {
            reason: "OSC 133 command text metadata is forbidden",
        });
    }
    map.insert(key.to_owned(), val.to_owned());
    Ok(())
}
