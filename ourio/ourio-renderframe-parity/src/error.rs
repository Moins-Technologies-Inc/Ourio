//! Typed error definitions for `ourio-renderframe-parity`.
//!
//! # Examples
//!
//! ```
//! use ourio_renderframe_parity::error::ParityError;
//!
//! let err = ParityError::UnknownClient { client_id: 42 };
//! assert!(err.to_string().contains("42"));
//! ```

use thiserror::Error;

/// Errors returned by scrollback, selection, search, graphics, and multi-client
/// parity operations.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum ParityError {
    /// A configured resource limit was invalid (for example zero capacity).
    #[error("invalid parity limit: {reason}")]
    InvalidLimit {
        /// Static, sanitized reason string.
        reason: &'static str,
    },

    /// A Kitty `SharedFile` path or descriptor failed `/dev/shm` hardening checks.
    #[error("shared-file graphics payload rejected: {reason}")]
    InvalidSharedFile {
        /// Static, sanitized reason string (never includes untrusted path bytes).
        reason: &'static str,
    },

    /// A Kitty `SharedFile` was not owned by the current effective UID.
    #[error(
        "shared-file owner uid {actual_uid} does not match effective uid {expected_uid}"
    )]
    SharedFileOwnershipMismatch {
        /// Current process effective UID.
        expected_uid: u32,
        /// Observed file owner UID.
        actual_uid: u32,
    },

    /// A Kitty `SharedFile` length did not match the declared `byte_len`.
    #[error("shared-file byte length {actual} does not match expected {expected}")]
    SharedFileSizeMismatch {
        /// Declared pixel byte length.
        expected: usize,
        /// Actual file or read byte length.
        actual: usize,
    },

    /// A single image exceeded `max_image_bytes`.
    #[error("image byte length exceeds per-image limit of {limit} bytes")]
    ImageLimitExceeded {
        /// Configured single-image byte cap.
        limit: usize,
    },

    /// Total resident graphics bytes exceeded `max_total_bytes`.
    #[error("graphics memory usage exceeds total limit of {limit} bytes")]
    TotalMemoryLimitExceeded {
        /// Configured total memory byte cap.
        limit: usize,
    },

    /// Resident image count exceeded `max_images`.
    #[error("resident image count exceeds limit of {limit}")]
    ImageCountLimitExceeded {
        /// Configured resident image count cap.
        limit: usize,
    },

    /// Active placement count exceeded `max_placements`.
    #[error("active graphics placement count exceeds limit of {limit}")]
    PlacementCountLimitExceeded {
        /// Configured active placement count cap.
        limit: usize,
    },

    /// A graphics placement referenced an image ID that is not currently resident.
    #[error("graphics placement references non-resident image id {image_id}")]
    UnknownGraphicsImage {
        /// Referenced non-resident image identifier.
        image_id: u64,
    },

    /// Image pixel dimensions did not match the declared RGBA8 byte length.
    #[error(
        "invalid RGBA8 dimensions {width}x{height}: expected {expected_bytes} bytes, got {actual_bytes}"
    )]
    InvalidImageDimensions {
        /// Declared image width in pixels.
        width: u32,
        /// Declared image height in pixels.
        height: u32,
        /// Expected `width * height * 4` byte length.
        expected_bytes: usize,
        /// Provided payload byte length.
        actual_bytes: usize,
    },

    /// Unsupported pixel format code (only `0` = RGBA8 is supported).
    #[error("unsupported graphics pixel format {format} (expected 0 = RGBA8)")]
    UnsupportedImageFormat {
        /// Wire pixel format identifier.
        format: u32,
    },

    /// A Sixel chunk exceeded `max_sixel_chunk_bytes` or `max_sixel_chunks`.
    #[error("sixel resource limit of {limit} exceeded")]
    SixelLimitExceeded {
        /// Configured Sixel limit.
        limit: usize,
    },

    /// Referenced client is not attached to the coordinator.
    #[error("unknown render client id {client_id}")]
    UnknownClient {
        /// Missing client identifier.
        client_id: u64,
    },

    /// Attempted to attach a client ID that is already attached.
    #[error("render client id {client_id} is already attached")]
    DuplicateClient {
        /// Duplicate client identifier.
        client_id: u64,
    },

    /// Underlying `ourio-renderframe` decode failure.
    #[error("renderframe decode error: {0}")]
    FrameDecode(#[from] ourio_renderframe::DecodeError),

    /// Underlying `ourio-osc-parity` validation failure.
    #[error("osc parity validation error: {0}")]
    OscParity(#[from] ourio_osc_parity::ParityError),
}
