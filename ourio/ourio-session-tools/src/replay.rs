//! Deterministic terminal recording replay with escape-sequence neutralization.

use crate::error::SessionToolError;
use crate::recording::{
    RECORDING_FORMAT_VERSION, Recording, RecordingEvent, RecordingEventKind,
};
use crate::sanitize::sanitize_replay_output;

/// Minimum allowed replay speed multiplier.
pub const MIN_REPLAY_SPEED: f64 = 0.1;

/// Maximum allowed replay speed multiplier.
pub const MAX_REPLAY_SPEED: f64 = 100.0;

/// Single frame produced by [`ReplayPlayer::next_frame`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplayFrame {
    /// 0-based index into the recording's event sequence.
    pub index: usize,
    /// Delay in microseconds from the previous frame, scaled by replay speed.
    pub delay_us: u64,
    /// Original event timestamp in microseconds.
    pub elapsed_us: u64,
    /// Recorded event payload (with host-side OSC/query sequences neutralized).
    pub kind: RecordingEventKind,
}

/// Deterministic frame-by-frame player for a [`Recording`].
#[derive(Debug, Clone)]
pub struct ReplayPlayer {
    recording: Recording,
    cursor: usize,
    current_elapsed_us: u64,
    speed: f64,
}

impl ReplayPlayer {
    /// Creates a new deterministic replay player at `1.0x` speed.
    ///
    /// Validates header version and dimensions, non-zero resize dimensions, and monotonic
    /// timestamps, and neutralizes host-side OSC, terminal query, and DCS/SOS/PM/APC
    /// sequences in output events while preserving visual SGR and cursor CSI sequences.
    ///
    /// # Errors
    ///
    /// Returns [`SessionToolError::UnsupportedRecordingVersion`] if `header.version` is not
    /// [`RECORDING_FORMAT_VERSION`], [`SessionToolError::InvalidDimensions`] if header or
    /// resize dimensions are zero, or [`SessionToolError::NonMonotonicTimestamp`] if any
    /// event timestamp decreases relative to the previous event.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_session_tools::{
    ///     RecordingConfig, RecordingEventKind, RecordingLimits, ReplayPlayer,
    ///     SessionRecorder,
    /// };
    ///
    /// let mut recorder = SessionRecorder::new(RecordingConfig {
    ///     enabled: true,
    ///     limits: RecordingLimits::default(),
    /// });
    /// recorder.start(80, 24, 1_700_000_000).unwrap();
    /// recorder.record_output(100, "hello").unwrap();
    /// let recording = recorder.finish().unwrap();
    ///
    /// let mut player = ReplayPlayer::new(recording).unwrap();
    /// let frame = player.next_frame().unwrap();
    /// assert_eq!(frame.kind, RecordingEventKind::Output("hello".to_string()));
    /// ```
    pub fn new(mut recording: Recording) -> Result<Self, SessionToolError> {
        if recording.header.version != RECORDING_FORMAT_VERSION {
            return Err(SessionToolError::UnsupportedRecordingVersion {
                version: recording.header.version,
            });
        }
        if recording.header.cols == 0 || recording.header.rows == 0 {
            return Err(SessionToolError::InvalidDimensions);
        }

        let mut prev_us: Option<u64> = None;
        for event in &mut recording.events {
            if let Some(prev) = prev_us
                && event.elapsed_us < prev
            {
                return Err(SessionToolError::NonMonotonicTimestamp {
                    previous_us: prev,
                    provided_us: event.elapsed_us,
                });
            }
            prev_us = Some(event.elapsed_us);

            match &mut event.kind {
                RecordingEventKind::Resize { cols, rows } => {
                    if *cols == 0 || *rows == 0 {
                        return Err(SessionToolError::InvalidDimensions);
                    }
                }
                RecordingEventKind::Output(data) => {
                    *data = sanitize_replay_output(data);
                }
            }
        }

        Ok(Self {
            recording,
            cursor: 0,
            current_elapsed_us: 0,
            speed: 1.0,
        })
    }

    /// Returns the current replay speed multiplier.
    #[must_use]
    pub fn speed_multiplier(&self) -> f64 {
        self.speed
    }

    /// Sets the replay speed multiplier, validating finite positive bounds.
    ///
    /// # Errors
    ///
    /// Returns [`SessionToolError::InvalidReplaySpeed`] if `speed` is non-finite or
    /// outside `[MIN_REPLAY_SPEED, MAX_REPLAY_SPEED]`.
    pub fn set_speed_multiplier(&mut self, speed: f64) -> Result<(), SessionToolError> {
        if !speed.is_finite() || !(MIN_REPLAY_SPEED..=MAX_REPLAY_SPEED).contains(&speed) {
            return Err(SessionToolError::InvalidReplaySpeed);
        }
        self.speed = speed;
        Ok(())
    }

    /// Advances by one frame and returns it, or `None` when replay is complete.
    pub fn next_frame(&mut self) -> Option<ReplayFrame> {
        let event = self.recording.events.get(self.cursor)?;
        let index = self.cursor;
        let raw_delta = event.elapsed_us.saturating_sub(self.current_elapsed_us);
        let scaled = ((raw_delta as f64) / self.speed).round();
        let delay_us = if scaled <= 0.0 {
            0
        } else if scaled >= (u64::MAX as f64) {
            u64::MAX
        } else {
            scaled as u64
        };

        self.current_elapsed_us = event.elapsed_us;
        self.cursor += 1;

        Some(ReplayFrame {
            index,
            delay_us,
            elapsed_us: event.elapsed_us,
            kind: event.kind.clone(),
        })
    }

    /// Seeks deterministically to `elapsed_us`, returning all events up to and including it.
    pub fn seek_to(&mut self, elapsed_us: u64) -> Vec<&RecordingEvent> {
        let next_idx = self
            .recording
            .events
            .partition_point(|e| e.elapsed_us <= elapsed_us);
        self.cursor = next_idx;
        self.current_elapsed_us = elapsed_us;
        self.recording.events.iter().take(next_idx).collect()
    }

    /// Resets playback position to the beginning.
    pub fn reset(&mut self) {
        self.cursor = 0;
        self.current_elapsed_us = 0;
    }

    /// Returns the 0-based index of the next event to be played.
    #[must_use]
    pub fn position(&self) -> usize {
        self.cursor
    }

    /// Returns the current playback elapsed time in microseconds.
    #[must_use]
    pub fn current_elapsed_us(&self) -> u64 {
        self.current_elapsed_us
    }

    /// Returns `true` when all events have been played.
    #[must_use]
    pub fn is_finished(&self) -> bool {
        self.cursor >= self.recording.events.len()
    }

    /// Returns the total number of events in the recording.
    #[must_use]
    pub fn total_events(&self) -> usize {
        self.recording.events.len()
    }
}
