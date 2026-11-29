//! Stateful protocol trust-boundary gate enforcing negotiated capabilities and rate-limited logging.

use std::path::{Path, PathBuf};

use crate::capability::{ProtocolCapabilities, TrustPolicy, negotiate};
use crate::error::{DropReason, ProtocolError, ProtocolKind};
use crate::kitty::{KittyAction, KittyGraphicsCommand, parse_kitty_graphics};
use crate::osc7::{ValidatedCwd, parse_osc7};
use crate::osc52::{Osc52Action, parse_osc52};
use crate::osc133::{ShellIntegrationEvent, parse_osc133};
use crate::osc7501::{SessionActivity, parse_osc7501};
use crate::passthrough::{ValidatedCsi, ValidatedDcs, parse_csi, parse_dcs};
use crate::rate_limit::{DropLogger, DropStats};

#[derive(Debug, Clone, Copy)]
struct InFlightKitty {
    action: KittyAction,
    accumulated_bytes: usize,
}

/// Stateful trust-boundary validator for untrusted PTY escape sequences.
///
/// Every rejected sequence increments per-protocol drop counters, emits a rate-limited
/// structured `tracing::warn!` event containing only `protocol`, `reason`, `byte_len`,
/// and `suppressed` (never raw payload contents), and returns [`ProtocolError::Dropped`].
///
/// # Examples
///
/// ```
/// use ourio_protocol::{DropReason, ProtocolError, ProtocolGate, ProtocolKind, TrustPolicy};
///
/// let mut gate = ProtocolGate::from_policy(TrustPolicy::default());
/// let err = gate.validate_osc52(b"c;?").unwrap_err();
/// assert_eq!(
///     err,
///     ProtocolError::Dropped {
///         protocol: ProtocolKind::Osc52,
///         reason: DropReason::ClipboardReadDisabled,
///         byte_len: 3,
///     }
/// );
/// ```
#[derive(Debug, Clone)]
pub struct ProtocolGate {
    capabilities: ProtocolCapabilities,
    local_hostname: Option<String>,
    active_kitty_images: usize,
    in_flight_kitty: Option<InFlightKitty>,
    drop_logger: DropLogger,
}

impl ProtocolGate {
    /// Creates a gate by negotiating `local` trust policy against `remote` advertised capabilities.
    #[must_use]
    pub fn new(local: &TrustPolicy, remote: &ProtocolCapabilities) -> Self {
        let capabilities = negotiate(local, remote);
        let drop_logger = DropLogger::new(
            capabilities.limits.warn_rate_limit_window,
            capabilities.limits.warn_rate_limit_burst,
        );
        Self {
            capabilities,
            local_hostname: local.local_hostname.clone(),
            active_kitty_images: 0,
            in_flight_kitty: None,
            drop_logger,
        }
    }

    /// Creates a gate directly from a local [`TrustPolicy`] (without a separate remote advertisement).
    #[must_use]
    pub fn from_policy(local: TrustPolicy) -> Self {
        let drop_logger = DropLogger::new(
            local.capabilities.limits.warn_rate_limit_window,
            local.capabilities.limits.warn_rate_limit_burst,
        );
        Self {
            capabilities: local.capabilities,
            local_hostname: local.local_hostname,
            active_kitty_images: 0,
            in_flight_kitty: None,
            drop_logger,
        }
    }

    /// Returns the effective negotiated capabilities enforced by this gate.
    #[must_use]
    pub const fn capabilities(&self) -> &ProtocolCapabilities {
        &self.capabilities
    }

    /// Returns drop and warning statistics for a specific [`ProtocolKind`].
    #[must_use]
    pub fn drop_stats(&self, protocol: ProtocolKind) -> DropStats {
        self.drop_logger.stats_for(protocol)
    }

    /// Returns the total number of dropped sequences across all protocols.
    #[must_use]
    pub fn total_drops(&self) -> u64 {
        self.drop_logger.total_drops()
    }

    /// Validates an untrusted OSC 7 working-directory URI payload.
    ///
    /// # Errors
    ///
    /// Returns [`ProtocolError::Dropped`] if OSC 7 is disabled or the URI violates any
    /// scheme, host, UTF-8, NUL/control, traversal, or byte-length constraint.
    pub fn validate_osc7(
        &mut self,
        payload: &[u8],
    ) -> Result<ValidatedCwd, ProtocolError> {
        if !self.capabilities.osc7 {
            return Err(self.reject(
                ProtocolKind::Osc7,
                DropReason::CapabilityDisabled,
                payload.len(),
            ));
        }
        parse_osc7(
            payload,
            self.local_hostname.as_deref(),
            self.capabilities.limits.osc7_max_bytes,
        )
        .map_err(|reason| self.reject(ProtocolKind::Osc7, reason, payload.len()))
    }

    /// Validates an untrusted OSC 7 working-directory URI and canonicalizes it on disk.
    ///
    /// In addition to all [`Self::validate_osc7`] checks, verifies that the path exists,
    /// is a directory, and (when `allowed_root` is provided) remains within `allowed_root`
    /// after symlink resolution. Canonicalization failures are recorded in drop statistics
    /// and rate-limited warnings.
    ///
    /// # Errors
    ///
    /// Returns [`ProtocolError::Dropped`] if OSC 7 is disabled, URI parsing fails,
    /// canonicalization fails ([`DropReason::PathNotDirectory`]), or the canonical path
    /// escapes `allowed_root` ([`DropReason::SymlinkEscape`]).
    pub fn validate_osc7_canonical(
        &mut self,
        payload: &[u8],
        allowed_root: Option<&Path>,
    ) -> Result<PathBuf, ProtocolError> {
        let validated = self.validate_osc7(payload)?;
        validated
            .canonicalize(allowed_root)
            .map_err(|err| match err {
                ProtocolError::Dropped { reason, .. } => {
                    self.reject(ProtocolKind::Osc7, reason, payload.len())
                }
            })
    }

    /// Validates an untrusted OSC 52 clipboard sequence (`<targets>;<base64-or-?>`).
    ///
    /// Clipboard reads (`?`) are rejected with [`DropReason::ClipboardReadDisabled`] unless
    /// `osc52_read` was explicitly enabled in the negotiated capabilities.
    ///
    /// # Errors
    ///
    /// Returns [`ProtocolError::Dropped`] on disabled capability, disallowed read,
    /// invalid target, invalid base64, or byte-limit violation.
    pub fn validate_osc52(
        &mut self,
        payload: &[u8],
    ) -> Result<Osc52Action, ProtocolError> {
        if !self.capabilities.osc52_write && !self.capabilities.osc52_read {
            return Err(self.reject(
                ProtocolKind::Osc52,
                DropReason::CapabilityDisabled,
                payload.len(),
            ));
        }
        parse_osc52(
            payload,
            self.capabilities.osc52_read,
            self.capabilities.osc52_write,
            self.capabilities.limits.osc52_max_encoded_bytes,
            self.capabilities.limits.osc52_max_decoded_bytes,
        )
        .map_err(|reason| self.reject(ProtocolKind::Osc52, reason, payload.len()))
    }

    /// Validates an untrusted OSC 133 shell-integration command lifecycle payload.
    ///
    /// # Errors
    ///
    /// Returns [`ProtocolError::Dropped`] if disabled or if syntax, exit code, control
    /// characters, or byte limits fail validation.
    pub fn validate_osc133(
        &mut self,
        payload: &[u8],
    ) -> Result<ShellIntegrationEvent, ProtocolError> {
        if !self.capabilities.osc133 {
            return Err(self.reject(
                ProtocolKind::Osc133,
                DropReason::CapabilityDisabled,
                payload.len(),
            ));
        }
        parse_osc133(payload, self.capabilities.limits.osc133_max_bytes)
            .map_err(|reason| self.reject(ProtocolKind::Osc133, reason, payload.len()))
    }

    /// Validates an untrusted OSC 7501 session activity/progress/attention payload.
    ///
    /// # Errors
    ///
    /// Returns [`ProtocolError::Dropped`] if disabled or if state, progress (`0..=100`),
    /// label sanitization, or byte limits fail validation.
    pub fn validate_osc7501(
        &mut self,
        payload: &[u8],
    ) -> Result<SessionActivity, ProtocolError> {
        if !self.capabilities.osc7501 {
            return Err(self.reject(
                ProtocolKind::Osc7501,
                DropReason::CapabilityDisabled,
                payload.len(),
            ));
        }
        parse_osc7501(
            payload,
            self.capabilities.limits.osc7501_max_bytes,
            self.capabilities.limits.osc7501_max_label_bytes,
        )
        .map_err(|reason| self.reject(ProtocolKind::Osc7501, reason, payload.len()))
    }

    /// Validates an untrusted Kitty graphics APC payload (`G<control>;<base64>`).
    ///
    /// File/temp/shared-memory transmission modes (`t=f`, `t=t`, `t=s`) are rejected by
    /// default to prevent arbitrary local file exfiltration.
    ///
    /// # Errors
    ///
    /// Returns [`ProtocolError::Dropped`] if disabled, if a disallowed transmission medium
    /// is requested, or if header/payload/pixel/image quotas or base64 decoding fail.
    pub fn validate_kitty_graphics(
        &mut self,
        payload: &[u8],
    ) -> Result<KittyGraphicsCommand, ProtocolError> {
        if !self.capabilities.kitty_graphics {
            return Err(self.reject(
                ProtocolKind::KittyGraphics,
                DropReason::CapabilityDisabled,
                payload.len(),
            ));
        }

        let in_flight_action = self.in_flight_kitty.map(|state| state.action);
        let used_images = self
            .active_kitty_images
            .saturating_add(usize::from(self.in_flight_kitty.is_some()));

        let cmd = match parse_kitty_graphics(
            payload,
            self.capabilities.kitty_file_transfer,
            &self.capabilities.limits,
            used_images,
            in_flight_action,
        ) {
            Ok(cmd) => cmd,
            Err(reason) => {
                self.in_flight_kitty = None;
                return Err(self.reject(
                    ProtocolKind::KittyGraphics,
                    reason,
                    payload.len(),
                ));
            }
        };

        if let Some(in_flight) = self.in_flight_kitty {
            let next_total = in_flight.accumulated_bytes.checked_add(cmd.payload.len());
            let Some(total) = next_total.filter(|&total| {
                total <= self.capabilities.limits.kitty_max_payload_bytes
            }) else {
                self.in_flight_kitty = None;
                return Err(self.reject(
                    ProtocolKind::KittyGraphics,
                    DropReason::PayloadTooLarge,
                    payload.len(),
                ));
            };
            if cmd.more_chunks {
                self.in_flight_kitty = Some(InFlightKitty {
                    action: in_flight.action,
                    accumulated_bytes: total,
                });
            } else {
                self.in_flight_kitty = None;
                self.active_kitty_images = self.active_kitty_images.saturating_add(1);
            }
        } else if matches!(
            cmd.action,
            KittyAction::Transmit | KittyAction::TransmitAndDisplay | KittyAction::Frame
        ) {
            if cmd.more_chunks {
                if cmd.payload.len() > self.capabilities.limits.kitty_max_payload_bytes {
                    return Err(self.reject(
                        ProtocolKind::KittyGraphics,
                        DropReason::PayloadTooLarge,
                        payload.len(),
                    ));
                }
                self.in_flight_kitty = Some(InFlightKitty {
                    action: cmd.action,
                    accumulated_bytes: cmd.payload.len(),
                });
            } else {
                self.active_kitty_images = self.active_kitty_images.saturating_add(1);
            }
        }

        Ok(cmd)
    }

    /// Releases one active Kitty graphics image slot back to the image-count quota.
    pub fn release_kitty_image(&mut self) {
        self.active_kitty_images = self.active_kitty_images.saturating_sub(1);
    }

    /// Validates an untrusted DCS passthrough payload.
    ///
    /// # Errors
    ///
    /// Returns [`ProtocolError::Dropped`] if DCS passthrough is disabled or if the payload
    /// is empty, oversized, or contains NUL/control bytes.
    pub fn validate_dcs(
        &mut self,
        payload: &[u8],
    ) -> Result<ValidatedDcs, ProtocolError> {
        if !self.capabilities.dcs_passthrough {
            return Err(self.reject(
                ProtocolKind::DcsPassthrough,
                DropReason::CapabilityDisabled,
                payload.len(),
            ));
        }
        parse_dcs(payload, self.capabilities.limits.dcs_max_bytes).map_err(|reason| {
            self.reject(ProtocolKind::DcsPassthrough, reason, payload.len())
        })
    }

    /// Validates an untrusted CSI passthrough payload (parameter + intermediate + final bytes).
    ///
    /// # Errors
    ///
    /// Returns [`ProtocolError::Dropped`] if CSI passthrough is disabled or if the sequence
    /// violates ECMA-48 byte ranges or configured length limits.
    pub fn validate_csi(
        &mut self,
        payload: &[u8],
    ) -> Result<ValidatedCsi, ProtocolError> {
        if !self.capabilities.csi_passthrough {
            return Err(self.reject(
                ProtocolKind::CsiPassthrough,
                DropReason::CapabilityDisabled,
                payload.len(),
            ));
        }
        parse_csi(payload, self.capabilities.limits.csi_max_bytes).map_err(|reason| {
            self.reject(ProtocolKind::CsiPassthrough, reason, payload.len())
        })
    }

    fn reject(
        &mut self,
        protocol: ProtocolKind,
        reason: DropReason,
        byte_len: usize,
    ) -> ProtocolError {
        self.drop_logger.record_drop(protocol, reason, byte_len);
        ProtocolError::Dropped {
            protocol,
            reason,
            byte_len,
        }
    }
}
