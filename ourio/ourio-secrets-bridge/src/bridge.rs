//! High-level OuroWarden secrets bridge coordinator (`SecretsBridge`).

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use serde_json::json;

use crate::approval::{
    ApprovalRequest, ApprovalToken, ApprovalVerifier, ConsentGate, VerificationContext,
};
use crate::config::OuroWardenConfig;
use crate::error::SecretsBridgeError;
use crate::protocol::{
    Capabilities, Capability, METHOD_DISCOVER, METHOD_REQUEST_SECRET, METHOD_SSH_AGENT_STATUS,
    PaneId, SecretPromptRequest, SshAgentStatus, decode_rpc_result, decode_secret_response,
};
use crate::secret::{SecretBytes, sanitize_for_pty};
use crate::transport::SecretsTransport;

static NEXT_BRIDGE_ID: AtomicU64 = AtomicU64::new(1);

/// Monotonic clock abstraction for deterministic approval-token expiry checks.
///
/// Monotonic semantics prevent wall-clock rollbacks from extending or disabling
/// approval token expiry.
pub trait Clock {
    /// Returns a monotonic timestamp in milliseconds.
    fn now_monotonic_millis(&self) -> u64;
}

/// Default monotonic clock implementation backed by [`Instant`].
#[derive(Debug, Clone, Copy)]
pub struct SystemClock {
    origin: Instant,
}

impl SystemClock {
    /// Creates a new [`SystemClock`] anchored to the current [`Instant`].
    #[must_use]
    pub fn new() -> Self {
        Self {
            origin: Instant::now(),
        }
    }
}

impl Default for SystemClock {
    fn default() -> Self {
        Self::new()
    }
}

impl Clock for SystemClock {
    fn now_monotonic_millis(&self) -> u64 {
        u64::try_from(self.origin.elapsed().as_millis()).unwrap_or(u64::MAX)
    }
}

/// Target PTY sink receiving sanitized, transient secret bytes.
///
/// Implementations must write bytes directly to the live PTY without persisting
/// them to scrollback, history, logs, or any sidecar database.
pub trait PtySink {
    /// Returns the currently focused terminal pane, if any.
    fn focused_pane(&self) -> Option<PaneId>;

    /// Writes transient secret `bytes` directly to `pane_id`.
    ///
    /// # Errors
    ///
    /// Returns [`SecretsBridgeError::PtyWriteFailed`] if the PTY write fails.
    fn write_secret(&mut self, pane_id: PaneId, bytes: &[u8]) -> Result<(), SecretsBridgeError>;
}

/// Runtime availability result of [`SecretsBridge::discover`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProviderAvailability {
    /// The bridge is disabled by configuration (`ourowarden.ipc_enabled = false`).
    Disabled,
    /// The bridge is enabled, but no compatible provider is currently reachable.
    Absent {
        /// Sanitized operational reason for absence.
        reason: String,
    },
    /// A compatible `org.ouro.SecretsBridge1` provider was discovered.
    Available(Capabilities),
}

/// Non-sensitive receipt returned after a confirmed auto-fill completes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AutofillReceipt {
    /// Pane that received the transient secret bytes.
    pub pane_id: PaneId,
    /// Number of bytes written to the PTY sink.
    pub bytes_written: usize,
}

/// Optional public-IPC client for `org.ouro.SecretsBridge1`.
///
/// Disabled by default (`OuroWardenConfig::default().ipc_enabled == false`).
/// Never logs or persists secret bytes.
#[derive(Debug)]
pub struct SecretsBridge<T, C = SystemClock> {
    bridge_id: u64,
    config: OuroWardenConfig,
    transport: T,
    clock: C,
    verifier: ApprovalVerifier,
    next_rpc_id: AtomicU64,
}

impl<T: SecretsTransport> SecretsBridge<T, SystemClock> {
    /// Creates a new [`SecretsBridge`] using [`SystemClock`].
    #[must_use]
    pub fn with_system_clock(config: OuroWardenConfig, transport: T) -> Self {
        Self::new(config, transport, SystemClock::new())
    }
}

impl<T: SecretsTransport, C: Clock> SecretsBridge<T, C> {
    /// Creates a new [`SecretsBridge`] with an explicit [`Clock`].
    #[must_use]
    pub fn new(config: OuroWardenConfig, transport: T, clock: C) -> Self {
        Self {
            bridge_id: NEXT_BRIDGE_ID.fetch_add(1, Ordering::Relaxed),
            config,
            transport,
            clock,
            verifier: ApprovalVerifier::new(),
            next_rpc_id: AtomicU64::new(1),
        }
    }

    /// Creates a new [`SecretsBridge`] with an explicit [`Clock`] and
    /// [`ApprovalVerifier`].
    #[must_use]
    pub fn with_verifier(
        config: OuroWardenConfig,
        transport: T,
        clock: C,
        verifier: ApprovalVerifier,
    ) -> Self {
        Self {
            bridge_id: NEXT_BRIDGE_ID.fetch_add(1, Ordering::Relaxed),
            config,
            transport,
            clock,
            verifier,
            next_rpc_id: AtomicU64::new(1),
        }
    }

    /// Returns `true` if `ourowarden.ipc_enabled` is enabled.
    #[must_use]
    pub fn is_enabled(&self) -> bool {
        self.config.ipc_enabled
    }

    /// Returns a reference to the active [`OuroWardenConfig`].
    #[must_use]
    pub fn config(&self) -> &OuroWardenConfig {
        &self.config
    }

    /// Builds a bridge-issued [`ApprovalRequest`] bound to `request`, the
    /// active monotonic clock, and the configured `approval_ttl`.
    #[must_use]
    pub fn prepare_approval_request(&self, request: &SecretPromptRequest) -> ApprovalRequest {
        let now = self.clock.now_monotonic_millis();
        let ttl_ms = u64::try_from(self.config.approval_ttl.as_millis()).unwrap_or(u64::MAX);
        let expires_at = now.saturating_add(ttl_ms);
        ApprovalRequest::new(
            self.bridge_id,
            request.nonce.clone(),
            request.pane_id,
            &request.prompt_label,
            request.item_hint.as_deref(),
            now,
            expires_at,
        )
    }

    /// Performs runtime capability discovery against the configured provider.
    ///
    /// Degrades cleanly to [`ProviderAvailability::Disabled`] when disabled and
    /// [`ProviderAvailability::Absent`] when no compatible provider is present.
    pub fn discover(&self) -> ProviderAvailability {
        if !self.config.ipc_enabled {
            tracing::debug!(ipc_enabled = false, "secrets bridge discovery skipped");
            return ProviderAvailability::Disabled;
        }
        if let Err(err) = self.config.validate() {
            tracing::warn!(reason = %err, "secrets bridge discovery refused: invalid config");
            return ProviderAvailability::Absent {
                reason: err.to_string(),
            };
        }

        match self.discover_strict() {
            Ok(caps) => {
                tracing::info!(
                    interface = %caps.interface,
                    version = caps.version,
                    provider = %caps.provider_name,
                    capability_count = caps.supported.len(),
                    "discovered secrets bridge provider"
                );
                ProviderAvailability::Available(caps)
            }
            Err(err) => {
                tracing::debug!(reason = %err, "secrets bridge provider absent");
                ProviderAvailability::Absent {
                    reason: err.to_string(),
                }
            }
        }
    }

    /// Queries the provider for SSH agent status.
    ///
    /// Returns `Err(SecretsBridgeError::Disabled)` if the bridge is disabled.
    /// Degrades cleanly to `Ok(None)` when the provider is absent or does not
    /// advertise [`Capability::SshAgentStatus`].
    ///
    /// # Errors
    ///
    /// Returns [`SecretsBridgeError::Disabled`] when disabled, or a config,
    /// socket security, protocol, or transport error if an active provider
    /// responds with invalid data.
    pub fn ssh_agent_status(&self) -> Result<Option<SshAgentStatus>, SecretsBridgeError> {
        if !self.config.ipc_enabled {
            return Err(SecretsBridgeError::Disabled);
        }
        self.config.validate()?;

        let caps = match self.discover_strict() {
            Ok(caps) => caps,
            Err(SecretsBridgeError::ProviderUnavailable { reason }) => {
                tracing::debug!(
                    reason = %reason,
                    "ssh agent status unavailable because provider is absent"
                );
                return Ok(None);
            }
            Err(err) => return Err(err),
        };

        if !caps.supports(Capability::SshAgentStatus) {
            tracing::debug!(
                provider = %caps.provider_name,
                "provider does not advertise ssh_agent_status capability"
            );
            return Ok(None);
        }

        let id = self.next_id();
        let raw = self
            .transport
            .call(id, METHOD_SSH_AGENT_STATUS, json!({}))?;
        let status: SshAgentStatus = decode_rpc_result(raw, id)?;
        tracing::info!(
            state = ?status.state,
            key_count = status.key_count,
            socket_present = status.socket_present,
            "fetched ssh agent status"
        );
        Ok(Some(status))
    }

    /// Prompts the user via `gate` for explicit confirmation and then requests
    /// and auto-fills the secret into the focused pane of `sink`.
    ///
    /// # Errors
    ///
    /// Returns any config, confirmation, capability, transport, sanitization,
    /// or PTY write error.
    pub fn request_confirmed_secret_and_autofill<G: ConsentGate, S: PtySink>(
        &mut self,
        request: &SecretPromptRequest,
        gate: &G,
        sink: &mut S,
    ) -> Result<AutofillReceipt, SecretsBridgeError> {
        if !self.config.ipc_enabled {
            tracing::warn!(
                pane_id = request.pane_id.0,
                "refusing autofill: bridge disabled"
            );
            return Err(SecretsBridgeError::Disabled);
        }
        self.config.validate()?;

        let approval_req = self.prepare_approval_request(request);
        let token = gate.confirm(&approval_req)?;
        self.request_secret_and_autofill(request, Some(&token), sink)
    }

    /// Requests a secret using an explicit [`ApprovalToken`] and writes the
    /// sanitized transient bytes directly into the focused pane of `sink`.
    ///
    /// Refuses unconfirmed, denied, wrong-pane, wrong-scope, unfocused-pane,
    /// expired, over-TTL, mismatched-nonce, and replayed requests. The nonce is
    /// burned immediately upon passing pre-IPC verification (single-attempt
    /// semantics). Secret bytes are held strictly in [`SecretBytes`]
    /// (`Zeroizing<Vec<u8>>`) and zeroized on drop.
    ///
    /// # Errors
    ///
    /// Returns a typed [`SecretsBridgeError`] on any config, guard, capability,
    /// transport, sanitization, or PTY failure.
    pub fn request_secret_and_autofill<S: PtySink>(
        &mut self,
        request: &SecretPromptRequest,
        approval: Option<&ApprovalToken>,
        sink: &mut S,
    ) -> Result<AutofillReceipt, SecretsBridgeError> {
        if !self.config.ipc_enabled {
            tracing::warn!(
                pane_id = request.pane_id.0,
                "refusing autofill: bridge disabled"
            );
            return Err(SecretsBridgeError::Disabled);
        }
        self.config.validate()?;

        let now = self.clock.now_monotonic_millis();
        let max_ttl_ms = u64::try_from(self.config.approval_ttl.as_millis()).unwrap_or(u64::MAX);
        let focused = sink.focused_pane();
        let ctx = VerificationContext {
            bridge_id: self.bridge_id,
            expected_nonce: &request.nonce,
            target_pane: request.pane_id,
            expected_raw_prompt_label: &request.prompt_label,
            expected_raw_item_hint: request.item_hint.as_deref(),
            focused_pane: focused,
            now_monotonic_ms: now,
            max_ttl_ms,
        };

        self.verifier.verify_and_consume(approval, &ctx)?;

        let token = approval.ok_or(SecretsBridgeError::UnconfirmedRequest)?;
        let expires_at = token.expires_at_monotonic_ms();

        let caps = self.discover_strict()?;
        if !caps.supports(Capability::SecretPrompt) {
            tracing::warn!(
                pane_id = request.pane_id.0,
                "refusing autofill: provider lacks secret_prompt capability"
            );
            return Err(SecretsBridgeError::UnsupportedCapability {
                capability: Capability::SecretPrompt,
            });
        }
        if !caps.supports(Capability::AutoFill) {
            tracing::warn!(
                pane_id = request.pane_id.0,
                "refusing autofill: provider lacks auto_fill capability"
            );
            return Err(SecretsBridgeError::UnsupportedCapability {
                capability: Capability::AutoFill,
            });
        }

        let secret = self.fetch_secret(token)?;
        let policy = self.config.sanitization_policy();
        if let Err(err) = sanitize_for_pty(&secret, &policy) {
            tracing::warn!(
                pane_id = request.pane_id.0,
                reason = %err,
                "refusing autofill: payload failed PTY sanitization"
            );
            return Err(err);
        }

        // Re-verify BOTH non-expiry AND pane focus immediately before writing
        // to prevent expiry or focus-steal races between IPC return and PTY
        // write.
        let now_before_write = self.clock.now_monotonic_millis();
        if now_before_write > expires_at {
            tracing::warn!(
                pane_id = request.pane_id.0,
                "refusing autofill: approval expired before PTY write"
            );
            return Err(SecretsBridgeError::ApprovalExpired);
        }
        let focused_now = sink.focused_pane();
        if focused_now != Some(request.pane_id) {
            tracing::warn!(
                pane_id = request.pane_id.0,
                "refusing autofill: focused pane changed before PTY write"
            );
            return Err(SecretsBridgeError::ApprovalPaneMismatch {
                expected: request.pane_id,
                actual: focused_now,
            });
        }

        let bytes_written = secret.len();
        sink.write_secret(request.pane_id, secret.as_bytes())?;
        drop(secret);

        tracing::info!(
            pane_id = request.pane_id.0,
            bytes_written = bytes_written,
            "completed confirmed secret auto-fill"
        );

        Ok(AutofillReceipt {
            pane_id: request.pane_id,
            bytes_written,
        })
    }

    fn next_id(&self) -> u64 {
        self.next_rpc_id.fetch_add(1, Ordering::Relaxed)
    }

    fn discover_strict(&self) -> Result<Capabilities, SecretsBridgeError> {
        let id = self.next_id();
        let raw = self.transport.call(id, METHOD_DISCOVER, json!({}))?;
        let mut caps: Capabilities = decode_rpc_result(raw, id)?;
        caps.validate_protocol()?;
        caps.sanitize_metadata_fields();
        Ok(caps)
    }

    fn fetch_secret(&self, token: &ApprovalToken) -> Result<SecretBytes, SecretsBridgeError> {
        let id = self.next_id();
        let params = json!({
            "nonce": token.nonce().as_str(),
            "pane_id": token.target_pane().0,
            "prompt_label": token.prompt_label(),
            "item_hint": token.item_hint(),
        });
        let raw = self.transport.call(id, METHOD_REQUEST_SECRET, params)?;
        let response = decode_secret_response(raw, id)?;
        Ok(response.into_secret())
    }
}
