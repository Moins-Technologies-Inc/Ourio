//! Resource bounds and security caps for OSC and Kitty graphics processing.

/// Default maximum decompressed Kitty image size (`16 MiB`).
pub const MAX_DECOMPRESSED_BYTES: usize = 16 * 1024 * 1024;

/// Default maximum encoded Kitty chunk payload size (`1 MiB`).
pub const DEFAULT_MAX_CHUNK_BYTES: usize = 1024 * 1024;

/// Default maximum single Kitty image size (`16 MiB`).
pub const DEFAULT_MAX_IMAGE_BYTES: usize = MAX_DECOMPRESSED_BYTES;

/// Default maximum total stored Kitty image bytes across the tracker (`64 MiB`).
pub const DEFAULT_MAX_TOTAL_BYTES: usize = 64 * 1024 * 1024;

/// Default maximum raw escape-sequence frame buffer size (`2 MiB`).
pub const DEFAULT_MAX_SEQUENCE_BYTES: usize = 2 * 1024 * 1024;

/// Default maximum number of `k=v` metadata pairs in an OSC 133 sequence.
pub const DEFAULT_MAX_METADATA_PAIRS: usize = 16;

/// Default maximum number of stored Kitty images per pane.
pub const DEFAULT_MAX_IMAGES: usize = 256;

/// Configurable resource limits enforced by [`crate::ParityTracker`] and parsers.
///
/// # Examples
///
/// ```
/// use ourio_osc_parity::{MAX_DECOMPRESSED_BYTES, ParityLimits};
///
/// let limits = ParityLimits::default();
/// assert_eq!(limits.max_decompressed_bytes, MAX_DECOMPRESSED_BYTES);
/// assert!(limits.max_total_bytes >= limits.max_image_bytes);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParityLimits {
    /// Maximum raw byte length of a single OSC or APC frame before terminator.
    pub max_sequence_bytes: usize,
    /// Maximum decoded byte length of a single Kitty chunk payload.
    pub max_chunk_bytes: usize,
    /// Maximum decoded byte length of a single Kitty image.
    pub max_image_bytes: usize,
    /// Maximum streaming zlib decompression output in bytes (zip-bomb defense).
    pub max_decompressed_bytes: usize,
    /// Maximum total Kitty image bytes stored across all panes in a tracker.
    pub max_total_bytes: usize,
    /// Maximum number of `k=v` metadata pairs accepted on OSC 133 events.
    pub max_metadata_pairs: usize,
    /// Maximum number of stored Kitty images per pane.
    pub max_images: usize,
}

impl Default for ParityLimits {
    fn default() -> Self {
        Self {
            max_sequence_bytes: DEFAULT_MAX_SEQUENCE_BYTES,
            max_chunk_bytes: DEFAULT_MAX_CHUNK_BYTES,
            max_image_bytes: DEFAULT_MAX_IMAGE_BYTES,
            max_decompressed_bytes: MAX_DECOMPRESSED_BYTES,
            max_total_bytes: DEFAULT_MAX_TOTAL_BYTES,
            max_metadata_pairs: DEFAULT_MAX_METADATA_PAIRS,
            max_images: DEFAULT_MAX_IMAGES,
        }
    }
}
