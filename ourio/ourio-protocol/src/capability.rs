//! Capability negotiation and local trust policy configuration.

use std::time::Duration;

/// Per-protocol byte limits, resource quotas, and warning rate-limit settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProtocolLimits {
    /// Maximum raw byte length accepted for an OSC 7 URI payload.
    pub osc7_max_bytes: usize,
    /// Maximum raw byte length accepted for an OSC 52 encoded payload (`<sel>;<b64>`).
    pub osc52_max_encoded_bytes: usize,
    /// Maximum decoded byte length accepted for an OSC 52 clipboard write.
    pub osc52_max_decoded_bytes: usize,
    /// Maximum raw byte length accepted for an OSC 133 payload.
    pub osc133_max_bytes: usize,
    /// Maximum raw byte length accepted for an OSC 7501 payload.
    pub osc7501_max_bytes: usize,
    /// Maximum UTF-8 byte length accepted for an OSC 7501 label.
    pub osc7501_max_label_bytes: usize,
    /// Maximum raw byte length accepted for a Kitty graphics control header.
    pub kitty_max_header_bytes: usize,
    /// Maximum raw byte length accepted for a Kitty graphics base64 payload chunk.
    pub kitty_max_payload_bytes: usize,
    /// Maximum decoded pixel area (`width * height`) for a single Kitty image.
    pub kitty_max_pixels: u64,
    /// Maximum concurrent active Kitty graphics images tracked by a gate.
    pub kitty_max_images: usize,
    /// Maximum raw byte length accepted for a DCS passthrough payload.
    pub dcs_max_bytes: usize,
    /// Maximum raw byte length accepted for a CSI passthrough payload.
    pub csi_max_bytes: usize,
    /// Rate-limit window duration for structured drop warnings.
    pub warn_rate_limit_window: Duration,
    /// Maximum warnings emitted per `(protocol, reason)` within one window.
    pub warn_rate_limit_burst: u32,
}

impl Default for ProtocolLimits {
    fn default() -> Self {
        Self {
            osc7_max_bytes: 4096,
            osc52_max_encoded_bytes: 65_536,
            osc52_max_decoded_bytes: 49_152,
            osc133_max_bytes: 1024,
            osc7501_max_bytes: 1024,
            osc7501_max_label_bytes: 128,
            kitty_max_header_bytes: 2048,
            kitty_max_payload_bytes: 4 * 1024 * 1024,
            kitty_max_pixels: 4096 * 4096,
            kitty_max_images: 256,
            dcs_max_bytes: 4096,
            csi_max_bytes: 1024,
            warn_rate_limit_window: Duration::from_secs(10),
            warn_rate_limit_burst: 5,
        }
    }
}

/// Advertised or negotiated terminal protocol capabilities for a PTY/multiplexer link.
///
/// By default ([`Default::default`]), dangerous capabilities (`osc52_read`,
/// `kitty_file_transfer`, and `dcs_passthrough`) are disabled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProtocolCapabilities {
    /// Allow OSC 7 working-directory updates.
    pub osc7: bool,
    /// Allow OSC 52 clipboard writes and clears.
    pub osc52_write: bool,
    /// Allow OSC 52 clipboard reads (`?`). Defaults to `false`.
    pub osc52_read: bool,
    /// Allow OSC 133 shell-integration markers.
    pub osc133: bool,
    /// Allow OSC 7501 session activity/progress updates.
    pub osc7501: bool,
    /// Allow Kitty graphics protocol sequences.
    pub kitty_graphics: bool,
    /// Allow Kitty graphics file/temp/shm transfer (`t=f`, `t=t`, `t=s`). Defaults to `false`.
    pub kitty_file_transfer: bool,
    /// Allow validated DCS passthrough sequences. Defaults to `false`.
    pub dcs_passthrough: bool,
    /// Allow validated CSI passthrough sequences.
    pub csi_passthrough: bool,
    /// Per-protocol byte limits and quotas.
    pub limits: ProtocolLimits,
}

impl Default for ProtocolCapabilities {
    fn default() -> Self {
        Self::untrusted_default()
    }
}

impl ProtocolCapabilities {
    /// Conservative capability set suitable for untrusted PTY streams.
    #[must_use]
    pub fn untrusted_default() -> Self {
        Self {
            osc7: true,
            osc52_write: true,
            osc52_read: false,
            osc133: true,
            osc7501: true,
            kitty_graphics: true,
            kitty_file_transfer: false,
            dcs_passthrough: false,
            csi_passthrough: true,
            limits: ProtocolLimits::default(),
        }
    }

    /// Capability set with every protocol disabled.
    #[must_use]
    pub fn all_disabled() -> Self {
        Self {
            osc7: false,
            osc52_write: false,
            osc52_read: false,
            osc133: false,
            osc7501: false,
            kitty_graphics: false,
            kitty_file_transfer: false,
            dcs_passthrough: false,
            csi_passthrough: false,
            limits: ProtocolLimits::default(),
        }
    }
}

/// Local trust policy governing capability negotiation and host validation.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TrustPolicy {
    /// Maximum capabilities the local terminal is willing to grant.
    pub capabilities: ProtocolCapabilities,
    /// Optional local hostname additionally accepted by OSC 7 alongside empty and `localhost`.
    pub local_hostname: Option<String>,
}

impl TrustPolicy {
    /// Creates a policy with explicit capability flags and limits.
    #[must_use]
    pub const fn new(capabilities: ProtocolCapabilities) -> Self {
        Self {
            capabilities,
            local_hostname: None,
        }
    }

    /// Configures the local hostname accepted in OSC 7 `file://<host>/...` URIs.
    #[must_use]
    pub fn with_local_hostname(mut self, host: impl Into<String>) -> Self {
        self.local_hostname = Some(host.into());
        self
    }

    /// Explicitly enables or disables OSC 52 clipboard reads (`?`).
    #[must_use]
    pub const fn with_osc52_read(mut self, allow: bool) -> Self {
        self.capabilities.osc52_read = allow;
        self
    }

    /// Explicitly enables or disables Kitty graphics file/temp/shm transfer modes.
    #[must_use]
    pub const fn with_kitty_file_transfer(mut self, allow: bool) -> Self {
        self.capabilities.kitty_file_transfer = allow;
        self
    }

    /// Explicitly enables or disables DCS passthrough.
    #[must_use]
    pub const fn with_dcs_passthrough(mut self, allow: bool) -> Self {
        self.capabilities.dcs_passthrough = allow;
        self
    }
}

/// Intersects local [`TrustPolicy`] with remote advertised [`ProtocolCapabilities`].
///
/// The result never enables a capability refused by `local` and always selects the
/// stricter (smaller) byte/pixel/image limit from either side. Local rate-limit settings
/// are preserved.
///
/// # Examples
///
/// ```
/// use ourio_protocol::{ProtocolCapabilities, TrustPolicy, negotiate};
///
/// let local = TrustPolicy::default();
/// let mut remote = ProtocolCapabilities::default();
/// remote.osc52_read = true;
///
/// let effective = negotiate(&local, &remote);
/// assert!(!effective.osc52_read);
/// ```
#[must_use]
pub fn negotiate(
    local: &TrustPolicy,
    remote: &ProtocolCapabilities,
) -> ProtocolCapabilities {
    let l = &local.capabilities;
    let ll = &l.limits;
    let rl = &remote.limits;

    ProtocolCapabilities {
        osc7: l.osc7 && remote.osc7,
        osc52_write: l.osc52_write && remote.osc52_write,
        osc52_read: l.osc52_read && remote.osc52_read,
        osc133: l.osc133 && remote.osc133,
        osc7501: l.osc7501 && remote.osc7501,
        kitty_graphics: l.kitty_graphics && remote.kitty_graphics,
        kitty_file_transfer: l.kitty_file_transfer && remote.kitty_file_transfer,
        dcs_passthrough: l.dcs_passthrough && remote.dcs_passthrough,
        csi_passthrough: l.csi_passthrough && remote.csi_passthrough,
        limits: ProtocolLimits {
            osc7_max_bytes: ll.osc7_max_bytes.min(rl.osc7_max_bytes),
            osc52_max_encoded_bytes: ll
                .osc52_max_encoded_bytes
                .min(rl.osc52_max_encoded_bytes),
            osc52_max_decoded_bytes: ll
                .osc52_max_decoded_bytes
                .min(rl.osc52_max_decoded_bytes),
            osc133_max_bytes: ll.osc133_max_bytes.min(rl.osc133_max_bytes),
            osc7501_max_bytes: ll.osc7501_max_bytes.min(rl.osc7501_max_bytes),
            osc7501_max_label_bytes: ll
                .osc7501_max_label_bytes
                .min(rl.osc7501_max_label_bytes),
            kitty_max_header_bytes: ll
                .kitty_max_header_bytes
                .min(rl.kitty_max_header_bytes),
            kitty_max_payload_bytes: ll
                .kitty_max_payload_bytes
                .min(rl.kitty_max_payload_bytes),
            kitty_max_pixels: ll.kitty_max_pixels.min(rl.kitty_max_pixels),
            kitty_max_images: ll.kitty_max_images.min(rl.kitty_max_images),
            dcs_max_bytes: ll.dcs_max_bytes.min(rl.dcs_max_bytes),
            csi_max_bytes: ll.csi_max_bytes.min(rl.csi_max_bytes),
            warn_rate_limit_window: ll.warn_rate_limit_window,
            warn_rate_limit_burst: ll.warn_rate_limit_burst,
        },
    }
}
