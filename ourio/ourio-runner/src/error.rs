//! Typed error definitions for `ourio-runner`.

use thiserror::Error;

/// High-level classification of a JSON IPC serialization or deserialization failure.
///
/// # Examples
///
/// ```
/// use ourio_runner::JsonErrorCategory;
///
/// assert_eq!(JsonErrorCategory::Syntax, JsonErrorCategory::Syntax);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JsonErrorCategory {
    /// Underlying I/O error while reading or writing JSON.
    Io,
    /// Malformed JSON syntax.
    Syntax,
    /// Valid JSON that does not match the expected schema (type mismatch or unknown/missing field).
    Data,
    /// Unexpected end of JSON input.
    Eof,
}

impl From<serde_json::error::Category> for JsonErrorCategory {
    fn from(value: serde_json::error::Category) -> Self {
        match value {
            serde_json::error::Category::Io => Self::Io,
            serde_json::error::Category::Syntax => Self::Syntax,
            serde_json::error::Category::Data => Self::Data,
            serde_json::error::Category::Eof => Self::Eof,
        }
    }
}

/// Errors returned by Quake dropdown geometry/state operations and OuroSearch runner IPC.
///
/// # Examples
///
/// ```
/// use ourio_runner::RunnerError;
///
/// let err = RunnerError::InvalidWidthPercent { value: 5 };
/// assert!(err.to_string().contains("5"));
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum RunnerError {
    /// Configured Quake width percentage is outside the inclusive `10..=100` range.
    #[error("quake width_percent must be within 10..=100, got {value}")]
    InvalidWidthPercent {
        /// The rejected width percentage.
        value: u8,
    },

    /// Configured Quake height percentage is outside the inclusive `10..=100` range.
    #[error("quake height_percent must be within 10..=100, got {value}")]
    InvalidHeightPercent {
        /// The rejected height percentage.
        value: u8,
    },

    /// A monitor reported zero width or zero height.
    #[error("monitor '{monitor_id}' has invalid dimensions {width_px}x{height_px}")]
    InvalidMonitorDimensions {
        /// Identifier of the invalid monitor.
        monitor_id: String,
        /// Reported width in pixels.
        width_px: u32,
        /// Reported height in pixels.
        height_px: u32,
    },

    /// A monitor reported a zero scale factor.
    #[error("monitor '{monitor_id}' has invalid scale_factor_millis {scale_factor_millis}")]
    InvalidMonitorScaleFactor {
        /// Identifier of the invalid monitor.
        monitor_id: String,
        /// Reported scale factor multiplied by `1000`.
        scale_factor_millis: u32,
    },

    /// A monitor origin plus dimension overflows signed 32-bit compositor coordinates.
    #[error("monitor '{monitor_id}' bounds overflow i32 coordinate space")]
    MonitorBoundsOverflow {
        /// Identifier of the overflowing monitor.
        monitor_id: String,
    },

    /// No monitors were supplied when computing a Quake layout.
    #[error("no monitors available for quake layout calculation")]
    NoMonitorsAvailable,

    /// The explicitly requested monitor identifier was not found in the monitor list.
    #[error("requested monitor '{monitor_id}' was not found")]
    MonitorNotFound {
        /// Identifier that could not be matched.
        monitor_id: String,
    },

    /// A required identifier field was empty or whitespace-only.
    #[error("required identifier '{field}' must not be empty")]
    EmptyIdentifier {
        /// Name of the offending field.
        field: &'static str,
    },

    /// An identifier field contained disallowed characters, a leading hyphen, or exceeded 64 bytes.
    #[error(
        "identifier '{field}' must be 1..=64 ASCII [A-Za-z0-9_-] characters and not start with '-'"
    )]
    InvalidIdentifier {
        /// Name of the offending field.
        field: &'static str,
    },

    /// Incoming JSON IPC request exceeded the configured byte limit.
    #[error("runner JSON request size {bytes} bytes exceeds maximum {max_bytes} bytes")]
    RequestTooLarge {
        /// Actual byte length of the rejected payload.
        bytes: usize,
        /// Maximum permitted byte length.
        max_bytes: usize,
    },

    /// Failed to serialize or deserialize a JSON runner IPC payload without echoing raw input.
    #[error("invalid runner JSON payload ({category:?} at line {line}, column {column})")]
    InvalidJson {
        /// High-level error category from the JSON parser or serializer.
        category: JsonErrorCategory,
        /// 1-based line number where the error occurred (`0` if unavailable).
        line: usize,
        /// 1-based column number where the error occurred (`0` if unavailable).
        column: usize,
    },
}

impl RunnerError {
    /// Builds a classified [`Self::InvalidJson`] error without echoing raw input text.
    #[must_use]
    pub(crate) fn from_json_error(err: &serde_json::Error) -> Self {
        Self::InvalidJson {
            category: JsonErrorCategory::from(err.classify()),
            line: err.line(),
            column: err.column(),
        }
    }
}
