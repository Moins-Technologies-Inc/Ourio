//! Opt-in bounded asciicast v2 terminal recording and deterministic replay.

use std::borrow::Cow;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;

use crate::error::{RecordingLimitKind, SessionToolError};
use crate::persist::write_atomic_0600;
pub use crate::replay::{MAX_REPLAY_SPEED, MIN_REPLAY_SPEED, ReplayFrame, ReplayPlayer};

/// Supported asciicast JSON-lines format version.
pub const RECORDING_FORMAT_VERSION: u32 = 2;

const MICROS_PER_SECOND: u64 = 1_000_000;
const MAX_HEADER_BYTES: usize = 4096;
const MAX_SCIENTIFIC_EXPONENT: i32 = 1000;

/// Memory and event count bounds applied during recording and deserialization.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecordingLimits {
    /// Maximum number of events allowed in a single recording.
    pub max_events: usize,
    /// Maximum cumulative payload bytes across all events.
    pub max_total_bytes: usize,
    /// Maximum payload bytes for a single event.
    pub max_event_bytes: usize,
}

impl Default for RecordingLimits {
    fn default() -> Self {
        Self {
            max_events: 100_000,
            max_total_bytes: 16 * 1024 * 1024,
            max_event_bytes: 64 * 1024,
        }
    }
}

/// Configuration for opt-in terminal session recording.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RecordingConfig {
    /// Recording is disabled by default and must be explicitly opted into.
    pub enabled: bool,
    /// Resource bounds to prevent unbounded memory growth.
    pub limits: RecordingLimits,
}

/// Asciicast v2 compatible header line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordingHeader {
    /// Format version (always `2`).
    pub version: u32,
    /// Terminal column count (serialized as `width` for asciicast v2 compatibility).
    #[serde(rename = "width", alias = "cols")]
    pub cols: u16,
    /// Terminal row count (serialized as `height` for asciicast v2 compatibility).
    #[serde(rename = "height", alias = "rows")]
    pub rows: u16,
    /// Unix timestamp in seconds when recording started.
    pub timestamp: u64,
}

/// Kind of recorded terminal event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecordingEventKind {
    /// Terminal output bytes (UTF-8 text, asciicast code `"o"`).
    Output(String),
    /// Terminal resize event (asciicast code `"r"`, formatted as `"{cols}x{rows}"`).
    Resize {
        /// New column count.
        cols: u16,
        /// New row count.
        rows: u16,
    },
}

/// Single timestamped event within a recording.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordingEvent {
    /// Monotonic non-negative offset from recording start in microseconds.
    pub elapsed_us: u64,
    /// Event payload.
    pub kind: RecordingEventKind,
}

/// Complete in-memory terminal recording.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recording {
    /// Recording metadata header.
    pub header: RecordingHeader,
    /// Ordered sequence of recorded events.
    pub events: Vec<RecordingEvent>,
}

fn format_micros_as_decimal_seconds(elapsed_us: u64) -> String {
    let secs = elapsed_us / MICROS_PER_SECOND;
    let frac = elapsed_us % MICROS_PER_SECOND;
    format!("{secs}.{frac:06}")
}

fn parse_decimal_seconds_to_micros(
    raw: &str,
    line: usize,
) -> Result<u64, SessionToolError> {
    if raw.is_empty() || raw.starts_with('-') || raw.starts_with('+') {
        return Err(SessionToolError::InvalidRecordingFormat {
            line,
            reason: "timestamp must be a non-negative JSON number",
        });
    }

    let (mantissa, exp) = match raw.find(['e', 'E']) {
        Some(idx) => {
            let m = raw.get(..idx).unwrap_or("");
            let exp_str = raw.get(idx + 1..).unwrap_or("");
            let (neg_exp, exp_digits) = match exp_str.as_bytes().first().copied() {
                Some(b'-') => (true, exp_str.get(1..).unwrap_or("")),
                Some(b'+') => (false, exp_str.get(1..).unwrap_or("")),
                _ => (false, exp_str),
            };
            if exp_digits.is_empty() || !exp_digits.bytes().all(|b| b.is_ascii_digit()) {
                return Err(SessionToolError::InvalidRecordingFormat {
                    line,
                    reason: "invalid exponent in timestamp",
                });
            }
            let abs_exp = exp_digits.parse::<i32>().map_err(|_| {
                SessionToolError::InvalidRecordingFormat {
                    line,
                    reason: "timestamp exponent out of bounds",
                }
            })?;
            if abs_exp > MAX_SCIENTIFIC_EXPONENT {
                return Err(SessionToolError::InvalidRecordingFormat {
                    line,
                    reason: "timestamp exponent out of bounds",
                });
            }
            (m, if neg_exp { -abs_exp } else { abs_exp })
        }
        None => (raw, 0i32),
    };

    let (int_part, frac_part) = match mantissa.split_once('.') {
        Some((i, f)) => {
            if f.is_empty() || !f.bytes().all(|b| b.is_ascii_digit()) {
                return Err(SessionToolError::InvalidRecordingFormat {
                    line,
                    reason: "invalid fractional seconds in timestamp",
                });
            }
            (i, f)
        }
        None => (mantissa, ""),
    };
    if int_part.is_empty() || !int_part.bytes().all(|b| b.is_ascii_digit()) {
        return Err(SessionToolError::InvalidRecordingFormat {
            line,
            reason: "invalid integer seconds in timestamp",
        });
    }

    let mut digits = Vec::with_capacity(int_part.len() + frac_part.len());
    digits.extend_from_slice(int_part.as_bytes());
    digits.extend_from_slice(frac_part.as_bytes());

    let Some(start) = digits.iter().position(|&b| b != b'0') else {
        return Ok(0);
    };
    let sig = digits.get(start..).unwrap_or(&[]);

    // Value in microseconds = int(sig) * 10^(exp - frac_part.len() + 6).
    let frac_len = i64::try_from(frac_part.len()).map_err(|_| {
        SessionToolError::InvalidRecordingFormat {
            line,
            reason: "timestamp fractional part too long",
        }
    })?;
    let scale = i64::from(exp) - frac_len + 6;

    let (kept, trailing_zeros): (&[u8], usize) = if scale < 0 {
        let drop_count = usize::try_from(-scale).unwrap_or(usize::MAX);
        if drop_count >= sig.len() {
            return Ok(0);
        }
        let keep_len = sig.len() - drop_count;
        (sig.get(..keep_len).unwrap_or(&[]), 0)
    } else {
        let tz = usize::try_from(scale).map_err(|_| {
            SessionToolError::InvalidRecordingFormat {
                line,
                reason: "timestamp microseconds overflow u64",
            }
        })?;
        (sig, tz)
    };

    let mut micros: u64 = 0;
    for &byte in kept {
        let digit = u64::from(byte - b'0');
        micros = micros
            .checked_mul(10)
            .and_then(|v| v.checked_add(digit))
            .ok_or(SessionToolError::InvalidRecordingFormat {
                line,
                reason: "timestamp microseconds overflow u64",
            })?;
    }
    for _ in 0..trailing_zeros {
        micros =
            micros
                .checked_mul(10)
                .ok_or(SessionToolError::InvalidRecordingFormat {
                    line,
                    reason: "timestamp microseconds overflow u64",
                })?;
    }

    Ok(micros)
}

fn parse_resize_payload(
    payload: &str,
    line: usize,
) -> Result<(u16, u16), SessionToolError> {
    let (cols_str, rows_str) =
        payload
            .split_once('x')
            .ok_or(SessionToolError::InvalidRecordingFormat {
                line,
                reason: "resize payload must be formatted as '<cols>x<rows>'",
            })?;
    let cols = cols_str.parse::<u16>().map_err(|_| {
        SessionToolError::InvalidRecordingFormat {
            line,
            reason: "invalid resize column count",
        }
    })?;
    let rows = rows_str.parse::<u16>().map_err(|_| {
        SessionToolError::InvalidRecordingFormat {
            line,
            reason: "invalid resize row count",
        }
    })?;
    if cols == 0 || rows == 0 {
        return Err(SessionToolError::InvalidDimensions);
    }
    Ok((cols, rows))
}

impl Recording {
    /// Serializes the recording to asciicast v2 compatible JSON-lines text.
    ///
    /// Timestamps are encoded as exact 6-decimal-place seconds so roundtrips preserve
    /// `u64` microsecond offsets without floating-point drift.
    ///
    /// # Errors
    ///
    /// Returns [`SessionToolError::UnsupportedRecordingVersion`] if `header.version` is
    /// unsupported, [`SessionToolError::InvalidDimensions`] if header or resize dimensions
    /// are zero, [`SessionToolError::NonMonotonicTimestamp`] if timestamps decrease, or
    /// [`SessionToolError::InvalidRecordingFormat`] if JSON serialization fails.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_session_tools::{
    ///     Recording, RecordingConfig, RecordingLimits, SessionRecorder,
    /// };
    ///
    /// let mut rec = SessionRecorder::new(RecordingConfig {
    ///     enabled: true,
    ///     limits: RecordingLimits::default(),
    /// });
    /// rec.start(80, 24, 1_700_000_000).unwrap();
    /// rec.record_output(500, "ok").unwrap();
    /// let recording = rec.finish().unwrap();
    /// let jsonl = recording.to_jsonl().unwrap();
    /// assert_eq!(
    ///     Recording::from_jsonl(&jsonl, &RecordingLimits::default()).unwrap(),
    ///     recording
    /// );
    /// ```
    pub fn to_jsonl(&self) -> Result<String, SessionToolError> {
        if self.header.version != RECORDING_FORMAT_VERSION {
            return Err(SessionToolError::UnsupportedRecordingVersion {
                version: self.header.version,
            });
        }
        if self.header.cols == 0 || self.header.rows == 0 {
            return Err(SessionToolError::InvalidDimensions);
        }

        let mut out = serde_json::to_string(&self.header).map_err(|_| {
            SessionToolError::InvalidRecordingFormat {
                line: 1,
                reason: "failed to serialize header",
            }
        })?;
        out.push('\n');

        let mut last_us: Option<u64> = None;
        for (idx, event) in self.events.iter().enumerate() {
            if let Some(prev) = last_us
                && event.elapsed_us < prev
            {
                return Err(SessionToolError::NonMonotonicTimestamp {
                    previous_us: prev,
                    provided_us: event.elapsed_us,
                });
            }
            last_us = Some(event.elapsed_us);

            let ts = format_micros_as_decimal_seconds(event.elapsed_us);
            let (code, payload_cow): (&str, Cow<'_, str>) = match &event.kind {
                RecordingEventKind::Output(data) => ("o", Cow::Borrowed(data.as_str())),
                RecordingEventKind::Resize { cols, rows } => {
                    if *cols == 0 || *rows == 0 {
                        return Err(SessionToolError::InvalidDimensions);
                    }
                    ("r", Cow::Owned(format!("{cols}x{rows}")))
                }
            };
            let payload_json =
                serde_json::to_string(payload_cow.as_ref()).map_err(|_| {
                    SessionToolError::InvalidRecordingFormat {
                        line: idx + 2,
                        reason: "failed to serialize event payload",
                    }
                })?;
            out.push('[');
            out.push_str(&ts);
            out.push_str(",\"");
            out.push_str(code);
            out.push_str("\",");
            out.push_str(&payload_json);
            out.push_str("]\n");
        }
        Ok(out)
    }

    /// Atomically persists the recording as asciicast v2 JSON-lines with `0600` permissions.
    ///
    /// Rejects symlink or non-regular targets and symlinked parent directories, writes to a
    /// `0600` sibling temporary file, syncs data and parent directory, and cleans up on error.
    ///
    /// # Errors
    ///
    /// Returns any validation/serialization error from [`Recording::to_jsonl`] or
    /// [`SessionToolError::Io`] if path validation or atomic persistence fails.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_session_tools::{RecordingConfig, RecordingLimits, SessionRecorder};
    ///
    /// let dir = tempfile::tempdir().unwrap();
    /// let mut rec = SessionRecorder::new(RecordingConfig {
    ///     enabled: true,
    ///     limits: RecordingLimits::default(),
    /// });
    /// rec.start(80, 24, 1_700_000_000).unwrap();
    /// let recording = rec.finish().unwrap();
    /// let dest = dir.path().join("session.cast");
    /// recording.save_jsonl_atomic(&dest).unwrap();
    /// assert!(dest.is_file());
    /// ```
    pub fn save_jsonl_atomic(&self, path: &Path) -> Result<(), SessionToolError> {
        let jsonl = self.to_jsonl()?;
        write_atomic_0600(path, jsonl.as_bytes())
    }

    /// Parses and validates an asciicast v2 compatible JSON-lines recording.
    ///
    /// # Errors
    ///
    /// Returns [`SessionToolError::InvalidRecordingFormat`],
    /// [`SessionToolError::UnsupportedRecordingVersion`],
    /// [`SessionToolError::InvalidDimensions`],
    /// [`SessionToolError::NonMonotonicTimestamp`], or
    /// [`SessionToolError::RecordingLimitExceeded`] if the input violates format or limits.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_session_tools::{Recording, RecordingLimits};
    ///
    /// let raw = "{\"version\":2,\"width\":80,\"height\":24,\"timestamp\":1}\n[0.0,\"o\",\"hi\"]\n";
    /// let rec = Recording::from_jsonl(raw, &RecordingLimits::default()).unwrap();
    /// assert_eq!(rec.events.len(), 1);
    /// ```
    pub fn from_jsonl(
        input: &str,
        limits: &RecordingLimits,
    ) -> Result<Self, SessionToolError> {
        let max_total_lines = limits.max_events.saturating_mul(2).saturating_add(64);
        let max_raw_event_line_bytes =
            limits.max_event_bytes.saturating_mul(6).saturating_add(128);
        let max_input_bytes = MAX_HEADER_BYTES
            .saturating_add(limits.max_total_bytes.saturating_mul(6))
            .saturating_add(limits.max_events.saturating_mul(128))
            .saturating_add(1024);

        if input.len() > max_input_bytes {
            return Err(SessionToolError::RecordingLimitExceeded {
                kind: RecordingLimitKind::MaxBytes,
            });
        }

        let mut raw_lines = input.lines().enumerate();
        let mut header_opt: Option<(usize, &str)> = None;
        for (idx, line) in raw_lines.by_ref() {
            if idx + 1 > max_total_lines {
                return Err(SessionToolError::RecordingLimitExceeded {
                    kind: RecordingLimitKind::MaxEvents,
                });
            }
            if !line.trim().is_empty() {
                header_opt = Some((idx, line));
                break;
            }
        }

        let (header_idx, header_line) =
            header_opt.ok_or(SessionToolError::InvalidRecordingFormat {
                line: 1,
                reason: "empty recording input",
            })?;

        if header_line.len() > MAX_HEADER_BYTES {
            return Err(SessionToolError::InvalidRecordingFormat {
                line: header_idx + 1,
                reason: "header line exceeds maximum byte length",
            });
        }

        let header: RecordingHeader =
            serde_json::from_str(header_line).map_err(|_| {
                SessionToolError::InvalidRecordingFormat {
                    line: header_idx + 1,
                    reason: "invalid header JSON",
                }
            })?;

        if header.version != RECORDING_FORMAT_VERSION {
            return Err(SessionToolError::UnsupportedRecordingVersion {
                version: header.version,
            });
        }
        if header.cols == 0 || header.rows == 0 {
            return Err(SessionToolError::InvalidDimensions);
        }

        let mut events = Vec::new();
        let mut total_bytes: usize = 0;
        let mut last_us: Option<u64> = None;

        for (zero_idx, raw_line) in raw_lines {
            let line_num = zero_idx + 1;
            if line_num > max_total_lines {
                return Err(SessionToolError::RecordingLimitExceeded {
                    kind: RecordingLimitKind::MaxEvents,
                });
            }
            if raw_line.trim().is_empty() {
                continue;
            }
            if events.len() >= limits.max_events {
                return Err(SessionToolError::RecordingLimitExceeded {
                    kind: RecordingLimitKind::MaxEvents,
                });
            }
            if raw_line.len() > max_raw_event_line_bytes {
                return Err(SessionToolError::RecordingLimitExceeded {
                    kind: RecordingLimitKind::MaxEventBytes,
                });
            }

            let (ts_raw, code, payload): (Box<RawValue>, String, String) =
                serde_json::from_str(raw_line).map_err(|_| {
                    SessionToolError::InvalidRecordingFormat {
                        line: line_num,
                        reason: "invalid event JSON tuple",
                    }
                })?;

            let elapsed_us = parse_decimal_seconds_to_micros(ts_raw.get(), line_num)?;

            if let Some(prev) = last_us
                && elapsed_us < prev
            {
                return Err(SessionToolError::NonMonotonicTimestamp {
                    previous_us: prev,
                    provided_us: elapsed_us,
                });
            }
            last_us = Some(elapsed_us);

            if payload.len() > limits.max_event_bytes {
                return Err(SessionToolError::RecordingLimitExceeded {
                    kind: RecordingLimitKind::MaxEventBytes,
                });
            }
            let next_total = total_bytes.checked_add(payload.len()).ok_or(
                SessionToolError::RecordingLimitExceeded {
                    kind: RecordingLimitKind::MaxBytes,
                },
            )?;
            if next_total > limits.max_total_bytes {
                return Err(SessionToolError::RecordingLimitExceeded {
                    kind: RecordingLimitKind::MaxBytes,
                });
            }
            total_bytes = next_total;

            let kind = match code.as_str() {
                "o" => RecordingEventKind::Output(payload),
                "r" => {
                    let (cols, rows) = parse_resize_payload(&payload, line_num)?;
                    RecordingEventKind::Resize { cols, rows }
                }
                _ => {
                    return Err(SessionToolError::InvalidRecordingFormat {
                        line: line_num,
                        reason: "unsupported event code (expected 'o' or 'r')",
                    });
                }
            };

            events.push(RecordingEvent { elapsed_us, kind });
        }

        Ok(Self { header, events })
    }
}

#[derive(Debug)]
struct ActiveRecording {
    header: RecordingHeader,
    events: Vec<RecordingEvent>,
    total_bytes: usize,
    last_elapsed_us: Option<u64>,
}

/// Opt-in, bounded terminal session recorder.
///
/// # Examples
///
/// ```
/// use ourio_session_tools::{RecordingConfig, SessionRecorder, SessionToolError};
///
/// let mut recorder = SessionRecorder::new(RecordingConfig::default());
/// assert!(matches!(
///     recorder.start(80, 24, 1_700_000_000),
///     Err(SessionToolError::RecordingDisabled)
/// ));
/// ```
#[derive(Debug)]
pub struct SessionRecorder {
    config: RecordingConfig,
    active: Option<ActiveRecording>,
}

impl SessionRecorder {
    /// Creates a new recorder with the supplied configuration.
    #[must_use]
    pub fn new(config: RecordingConfig) -> Self {
        Self {
            config,
            active: None,
        }
    }

    /// Starts a new recording session if opt-in recording is enabled.
    ///
    /// # Errors
    ///
    /// Returns [`SessionToolError::RecordingDisabled`],
    /// [`SessionToolError::RecordingAlreadyActive`], or
    /// [`SessionToolError::InvalidDimensions`].
    pub fn start(
        &mut self,
        cols: u16,
        rows: u16,
        timestamp: u64,
    ) -> Result<(), SessionToolError> {
        if !self.config.enabled {
            return Err(SessionToolError::RecordingDisabled);
        }
        if self.active.is_some() {
            return Err(SessionToolError::RecordingAlreadyActive);
        }
        if cols == 0 || rows == 0 {
            return Err(SessionToolError::InvalidDimensions);
        }

        self.active = Some(ActiveRecording {
            header: RecordingHeader {
                version: RECORDING_FORMAT_VERSION,
                cols,
                rows,
                timestamp,
            },
            events: Vec::new(),
            total_bytes: 0,
            last_elapsed_us: None,
        });
        tracing::info!(cols, rows, "opt-in terminal recording started");
        Ok(())
    }

    fn push_event(
        &mut self,
        elapsed_us: u64,
        payload_bytes: usize,
        kind: RecordingEventKind,
    ) -> Result<(), SessionToolError> {
        let active = self
            .active
            .as_mut()
            .ok_or(SessionToolError::RecordingNotActive)?;

        if let Some(prev) = active.last_elapsed_us
            && elapsed_us < prev
        {
            return Err(SessionToolError::NonMonotonicTimestamp {
                previous_us: prev,
                provided_us: elapsed_us,
            });
        }
        if active.events.len() >= self.config.limits.max_events {
            return Err(SessionToolError::RecordingLimitExceeded {
                kind: RecordingLimitKind::MaxEvents,
            });
        }
        if payload_bytes > self.config.limits.max_event_bytes {
            return Err(SessionToolError::RecordingLimitExceeded {
                kind: RecordingLimitKind::MaxEventBytes,
            });
        }
        let next_total = active.total_bytes.checked_add(payload_bytes).ok_or(
            SessionToolError::RecordingLimitExceeded {
                kind: RecordingLimitKind::MaxBytes,
            },
        )?;
        if next_total > self.config.limits.max_total_bytes {
            return Err(SessionToolError::RecordingLimitExceeded {
                kind: RecordingLimitKind::MaxBytes,
            });
        }

        active.total_bytes = next_total;
        active.last_elapsed_us = Some(elapsed_us);
        active.events.push(RecordingEvent { elapsed_us, kind });
        Ok(())
    }

    /// Appends a terminal output event at `elapsed_us`.
    ///
    /// # Errors
    ///
    /// Returns [`SessionToolError::RecordingNotActive`],
    /// [`SessionToolError::NonMonotonicTimestamp`], or
    /// [`SessionToolError::RecordingLimitExceeded`].
    pub fn record_output(
        &mut self,
        elapsed_us: u64,
        data: &str,
    ) -> Result<(), SessionToolError> {
        self.push_event(
            elapsed_us,
            data.len(),
            RecordingEventKind::Output(data.to_string()),
        )
    }

    /// Appends a terminal resize event at `elapsed_us`.
    ///
    /// # Errors
    ///
    /// Returns [`SessionToolError::InvalidDimensions`],
    /// [`SessionToolError::RecordingNotActive`],
    /// [`SessionToolError::NonMonotonicTimestamp`], or
    /// [`SessionToolError::RecordingLimitExceeded`].
    pub fn record_resize(
        &mut self,
        elapsed_us: u64,
        cols: u16,
        rows: u16,
    ) -> Result<(), SessionToolError> {
        if cols == 0 || rows == 0 {
            return Err(SessionToolError::InvalidDimensions);
        }
        let wire_len = format!("{cols}x{rows}").len();
        self.push_event(
            elapsed_us,
            wire_len,
            RecordingEventKind::Resize { cols, rows },
        )
    }

    /// Finalizes the active recording and returns the completed [`Recording`].
    ///
    /// # Errors
    ///
    /// Returns [`SessionToolError::RecordingNotActive`] if no recording is active.
    pub fn finish(&mut self) -> Result<Recording, SessionToolError> {
        let active = self
            .active
            .take()
            .ok_or(SessionToolError::RecordingNotActive)?;
        tracing::info!(
            event_count = active.events.len(),
            total_bytes = active.total_bytes,
            "opt-in terminal recording finished"
        );
        Ok(Recording {
            header: active.header,
            events: active.events,
        })
    }
}
