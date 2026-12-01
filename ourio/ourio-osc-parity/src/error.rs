//! Typed error definitions for `ourio-osc-parity`.

use thiserror::Error;

/// Errors produced while parsing, validating, or tracking OSC and Kitty graphics streams.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum ParityError {
    /// An escape sequence exceeded the configured byte cap before its terminator.
    #[error("escape sequence exceeded limit of {limit} bytes")]
    SequenceTooLong {
        /// Maximum allowed raw sequence length in bytes.
        limit: usize,
    },

    /// An OSC 7 payload was malformed or violated path safety invariants.
    #[error("invalid OSC 7 working directory URI: {reason}")]
    InvalidOsc7 {
        /// Static, sanitized reason string (never contains untrusted payload data).
        reason: &'static str,
    },

    /// An OSC 133 shell integration sequence was malformed.
    #[error("invalid OSC 133 shell integration sequence: {reason}")]
    InvalidOsc133 {
        /// Static, sanitized reason string.
        reason: &'static str,
    },

    /// An OSC 7501 progress/attention sequence was malformed or out of range.
    #[error("invalid OSC 7501 progress sequence: {reason}")]
    InvalidOsc7501 {
        /// Static, sanitized reason string.
        reason: &'static str,
    },

    /// A Kitty graphics APC sequence header or payload was malformed.
    #[error("invalid Kitty graphics sequence: {reason}")]
    InvalidKitty {
        /// Static, sanitized reason string.
        reason: &'static str,
    },

    /// A single Kitty graphics chunk exceeded `max_chunk_bytes`.
    #[error("Kitty chunk exceeded limit of {limit} bytes")]
    ChunkLimitExceeded {
        /// Maximum allowed bytes per chunk.
        limit: usize,
    },

    /// A reassembled or decoded Kitty image exceeded `max_image_bytes`.
    #[error("Kitty image exceeded limit of {limit} bytes")]
    ImageLimitExceeded {
        /// Maximum allowed bytes per image.
        limit: usize,
    },

    /// Streaming zlib decompression exceeded `max_decompressed_bytes` (zip-bomb defense).
    #[error("Kitty zlib decompression exceeded limit of {limit} bytes")]
    DecompressionLimitExceeded {
        /// Maximum allowed decompressed output in bytes.
        limit: usize,
    },

    /// Streaming zlib decompression failed due to corrupt compressed data.
    #[error("Kitty zlib decompression failed")]
    DecompressionFailed,

    /// A Kitty `SharedFile` (`t=f` / `t=s`) path failed `/dev/shm/` security validation.
    #[error("Kitty shared-file path rejected: {reason}")]
    InvalidSharedFile {
        /// Static, sanitized reason string (never includes the rejected path).
        reason: &'static str,
    },

    /// Storing a decoded Kitty image would exceed `max_total_bytes` across the tracker.
    #[error("Kitty total memory budget of {limit} bytes exceeded")]
    TotalMemoryLimitExceeded {
        /// Maximum total stored Kitty image bytes across all panes.
        limit: usize,
    },

    /// Storing a Kitty image would exceed the per-pane `max_images` count cap.
    #[error("Kitty image count limit of {limit} exceeded")]
    ImageCountLimitExceeded {
        /// Maximum number of stored Kitty images per pane.
        limit: usize,
    },
}
