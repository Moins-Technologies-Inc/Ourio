//! Typed error definitions for `ourio-renderframe-input`.
//!
//! # Example
//!
//! ```
//! use ourio_renderframe_input::InputError;
//!
//! let err = InputError::BufferTooSmall { required: 70, capacity: 64 };
//! assert!(err.to_string().contains("70"));
//! ```

use thiserror::Error;

/// Errors returned by input encoders and stack buffer helpers.
///
/// # Example
///
/// ```
/// use ourio_renderframe_input::InputError;
///
/// let err = InputError::UnsupportedKey;
/// assert_eq!(err.to_string(), "key event cannot be encoded in the active terminal mode");
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum InputError {
    /// Encoded payload exceeds the fixed inline stack buffer capacity.
    #[error(
        "encoded input requires {required} bytes, exceeding buffer capacity {capacity}"
    )]
    BufferTooSmall {
        /// Required byte length.
        required: usize,
        /// Fixed destination buffer capacity.
        capacity: usize,
    },
    /// Key event cannot be represented in the active terminal mode.
    #[error("key event cannot be encoded in the active terminal mode")]
    UnsupportedKey,
}
