//! Typed protocol identifiers, drop reasons, and error types.

use std::fmt;

/// Terminal protocol surface validated by [`crate::ProtocolGate`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ProtocolKind {
    /// OSC 7: current working directory URI (`file://...`).
    Osc7,
    /// OSC 52: clipboard read/write/clear sequence.
    Osc52,
    /// OSC 133: shell integration command lifecycle markers (`A`/`B`/`C`/`D`).
    Osc133,
    /// OSC 7501: session activity, progress, and attention notifications.
    Osc7501,
    /// Kitty graphics protocol (`APC G ...`).
    KittyGraphics,
    /// Device Control String (`DCS`) passthrough sequence.
    DcsPassthrough,
    /// Control Sequence Introducer (`CSI`) passthrough sequence.
    CsiPassthrough,
}

impl ProtocolKind {
    /// Returns a stable lowercase identifier for structured logging and metrics.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Osc7 => "osc7",
            Self::Osc52 => "osc52",
            Self::Osc133 => "osc133",
            Self::Osc7501 => "osc7501",
            Self::KittyGraphics => "kitty_graphics",
            Self::DcsPassthrough => "dcs_passthrough",
            Self::CsiPassthrough => "csi_passthrough",
        }
    }
}

impl fmt::Display for ProtocolKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Specific trust-boundary violation causing an untrusted sequence to be dropped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum DropReason {
    /// The negotiated capability is disabled by local or remote policy.
    CapabilityDisabled,
    /// OSC 52 clipboard read (`?`) was attempted while `osc52_read` is disabled.
    ClipboardReadDisabled,
    /// Encoded, header, label, or decoded payload exceeded configured byte limits.
    PayloadTooLarge,
    /// Payload or percent-decoded bytes were not valid UTF-8.
    InvalidUtf8,
    /// Payload contained disallowed C0/C1/DEL or ANSI escape control characters.
    ControlCharacter,
    /// Payload contained an embedded or percent-encoded NUL (`0x00`) byte.
    NulByte,
    /// Payload violated the protocol's grammar or key-value syntax.
    MalformedSyntax,
    /// OSC 7 URI did not use the `file://` scheme.
    InvalidScheme,
    /// OSC 7 URI named a host other than empty, `localhost`, or the configured local host.
    ForeignHost,
    /// OSC 7 URI path was missing or did not start with `/`.
    RelativePath,
    /// OSC 7 URI path contained a `..` parent-directory traversal component.
    PathTraversal,
    /// Canonicalizing an OSC 7 path escaped the configured allowed root via symlink.
    SymlinkEscape,
    /// Canonicalizing an OSC 7 path failed because it does not exist or is not a directory.
    PathNotDirectory,
    /// Base64 payload failed strict standard base64 decoding.
    InvalidBase64,
    /// OSC 52 clipboard target selector contained an unsupported character.
    InvalidClipboardTarget,
    /// OSC 133 `D` exit code could not be parsed as a signed 32-bit integer.
    InvalidExitCode,
    /// OSC 7501 progress value was not an integer in `0..=100`.
    InvalidProgress,
    /// Kitty graphics transmission medium (`t=f`, `t=t`, `t=s`) is forbidden by policy.
    UnsupportedTransmissionMedium,
    /// Kitty graphics image dimensions exceeded the configured pixel quota.
    PixelQuotaExceeded,
    /// Active Kitty graphics image count exceeded the configured quota.
    ImageCountQuotaExceeded,
}

impl DropReason {
    /// Returns a stable snake_case identifier for structured logging and metrics.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::CapabilityDisabled => "capability_disabled",
            Self::ClipboardReadDisabled => "clipboard_read_disabled",
            Self::PayloadTooLarge => "payload_too_large",
            Self::InvalidUtf8 => "invalid_utf8",
            Self::ControlCharacter => "control_character",
            Self::NulByte => "nul_byte",
            Self::MalformedSyntax => "malformed_syntax",
            Self::InvalidScheme => "invalid_scheme",
            Self::ForeignHost => "foreign_host",
            Self::RelativePath => "relative_path",
            Self::PathTraversal => "path_traversal",
            Self::SymlinkEscape => "symlink_escape",
            Self::PathNotDirectory => "path_not_directory",
            Self::InvalidBase64 => "invalid_base64",
            Self::InvalidClipboardTarget => "invalid_clipboard_target",
            Self::InvalidExitCode => "invalid_exit_code",
            Self::InvalidProgress => "invalid_progress",
            Self::UnsupportedTransmissionMedium => "unsupported_transmission_medium",
            Self::PixelQuotaExceeded => "pixel_quota_exceeded",
            Self::ImageCountQuotaExceeded => "image_count_quota_exceeded",
        }
    }
}

impl fmt::Display for DropReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Typed error returned when an untrusted protocol sequence is rejected.
///
/// The [`Display`](fmt::Display) representation records only the protocol name,
/// structured [`DropReason`], and raw byte length — never raw untrusted payload bytes.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ProtocolError {
    /// An untrusted sequence was dropped at the trust boundary.
    #[error("dropped {protocol} sequence ({byte_len} bytes): {reason}")]
    Dropped {
        /// Protocol surface that rejected the sequence.
        protocol: ProtocolKind,
        /// Specific trust-boundary violation.
        reason: DropReason,
        /// Byte length of the rejected payload.
        byte_len: usize,
    },
}
