//! User confirmation tokens, consent gates, and replay protection.

use std::collections::HashMap;

use crate::error::SecretsBridgeError;
use crate::protocol::{PaneId, RequestNonce};
use crate::secret::sanitize_metadata;

/// Maximum number of unexpired consumed nonces retained for replay detection.
pub const MAX_TRACKED_NONCES: usize = 1024;

/// Maximum sanitized length (in Unicode scalar values) of `prompt_label`.
pub const MAX_PROMPT_LABEL_CHARS: usize = 128;

/// Maximum sanitized length (in Unicode scalar values) of `item_hint`.
pub const MAX_ITEM_HINT_CHARS: usize = 128;

/// User decision produced by a [`ConsentGate`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConsentDecision {
    /// User explicitly approved the targeted secret operation.
    Approved,
    /// User denied or cancelled the confirmation prompt.
    Denied,
}

/// Request presented to a [`ConsentGate`] for explicit user confirmation.
///
/// Constructed exclusively by [`crate::SecretsBridge`] so timestamps,
/// bridge identity, and sanitized scope fields cannot be forged by external
/// callers.
#[derive(Debug, PartialEq, Eq)]
pub struct ApprovalRequest {
    bridge_id: u64,
    nonce: RequestNonce,
    target_pane: PaneId,
    prompt_label: String,
    item_hint: Option<String>,
    raw_prompt_label: String,
    raw_item_hint: Option<String>,
    action_summary: String,
    issued_at_monotonic_ms: u64,
    expires_at_monotonic_ms: u64,
}

impl ApprovalRequest {
    #[must_use]
    pub(crate) fn new(
        bridge_id: u64,
        nonce: RequestNonce,
        target_pane: PaneId,
        raw_prompt_label: &str,
        raw_item_hint: Option<&str>,
        issued_at_monotonic_ms: u64,
        expires_at_monotonic_ms: u64,
    ) -> Self {
        let prompt_label = sanitize_metadata(raw_prompt_label, MAX_PROMPT_LABEL_CHARS);
        let item_hint = raw_item_hint.map(|h| sanitize_metadata(h, MAX_ITEM_HINT_CHARS));
        let action_summary = format!("Auto-fill secret into {target_pane}");
        Self {
            bridge_id,
            nonce,
            target_pane,
            prompt_label,
            item_hint,
            raw_prompt_label: raw_prompt_label.to_string(),
            raw_item_hint: raw_item_hint.map(str::to_string),
            action_summary,
            issued_at_monotonic_ms,
            expires_at_monotonic_ms,
        }
    }

    /// Returns the unique request nonce.
    #[must_use]
    pub fn nonce(&self) -> &RequestNonce {
        &self.nonce
    }

    /// Returns the target terminal pane.
    #[must_use]
    pub fn target_pane(&self) -> PaneId {
        self.target_pane
    }

    /// Returns the sanitized prompt label bound to this confirmation request.
    #[must_use]
    pub fn prompt_label(&self) -> &str {
        self.prompt_label.as_str()
    }

    /// Returns the sanitized optional item hint bound to this confirmation
    /// request.
    #[must_use]
    pub fn item_hint(&self) -> Option<&str> {
        self.item_hint.as_deref()
    }

    /// Returns a short non-sensitive summary for display to the user.
    #[must_use]
    pub fn action_summary(&self) -> &str {
        self.action_summary.as_str()
    }

    /// Returns the monotonic timestamp (milliseconds) when this request was
    /// issued.
    #[must_use]
    pub fn issued_at_monotonic_ms(&self) -> u64 {
        self.issued_at_monotonic_ms
    }

    /// Returns the monotonic timestamp (milliseconds) after which approvals
    /// issued from this request expire.
    #[must_use]
    pub fn expires_at_monotonic_ms(&self) -> u64 {
        self.expires_at_monotonic_ms
    }

    /// Produces a sealed [`ApprovalToken`] bound to this request and the user's
    /// [`ConsentDecision`].
    #[must_use]
    pub fn decide(&self, decision: ConsentDecision) -> ApprovalToken {
        ApprovalToken {
            bridge_id: self.bridge_id,
            nonce: self.nonce.clone(),
            target_pane: self.target_pane,
            prompt_label: self.prompt_label.clone(),
            item_hint: self.item_hint.clone(),
            raw_prompt_label: self.raw_prompt_label.clone(),
            raw_item_hint: self.raw_item_hint.clone(),
            expires_at_monotonic_ms: self.expires_at_monotonic_ms,
            decision,
        }
    }

    /// Convenience wrapper producing an approved [`ApprovalToken`].
    #[must_use]
    pub fn approve(&self) -> ApprovalToken {
        self.decide(ConsentDecision::Approved)
    }

    /// Convenience wrapper producing a denied [`ApprovalToken`].
    #[must_use]
    pub fn deny(&self) -> ApprovalToken {
        self.decide(ConsentDecision::Denied)
    }
}

/// Nonce-, pane-, bridge-, and scope-bound user confirmation token.
///
/// Can only be issued from a bridge-created [`ApprovalRequest`] via
/// [`ApprovalRequest::decide`], [`ApprovalRequest::approve`], or
/// [`ApprovalRequest::deny`].
#[derive(Debug, PartialEq, Eq)]
pub struct ApprovalToken {
    bridge_id: u64,
    nonce: RequestNonce,
    target_pane: PaneId,
    prompt_label: String,
    item_hint: Option<String>,
    raw_prompt_label: String,
    raw_item_hint: Option<String>,
    expires_at_monotonic_ms: u64,
    decision: ConsentDecision,
}

impl ApprovalToken {
    /// Returns the bound request nonce.
    #[must_use]
    pub fn nonce(&self) -> &RequestNonce {
        &self.nonce
    }

    /// Returns the target pane bound to this approval.
    #[must_use]
    pub fn target_pane(&self) -> PaneId {
        self.target_pane
    }

    /// Returns the sanitized prompt label bound to this approval.
    #[must_use]
    pub fn prompt_label(&self) -> &str {
        self.prompt_label.as_str()
    }

    /// Returns the sanitized item hint bound to this approval.
    #[must_use]
    pub fn item_hint(&self) -> Option<&str> {
        self.item_hint.as_deref()
    }

    /// Returns the monotonic timestamp (milliseconds) at which this token
    /// expires.
    #[must_use]
    pub fn expires_at_monotonic_ms(&self) -> u64 {
        self.expires_at_monotonic_ms
    }

    /// Returns the user's [`ConsentDecision`].
    #[must_use]
    pub fn decision(&self) -> ConsentDecision {
        self.decision
    }
}

/// Interactive or policy-backed user confirmation gate.
pub trait ConsentGate {
    /// Prompts the user to confirm `request` and returns a bound
    /// [`ApprovalToken`].
    ///
    /// # Errors
    ///
    /// Returns an error if the confirmation UI cannot be shown or fails.
    fn confirm(&self, request: &ApprovalRequest) -> Result<ApprovalToken, SecretsBridgeError>;
}

/// Verifies [`ApprovalToken`]s and enforces single-attempt nonce consumption.
#[derive(Debug)]
pub struct ApprovalVerifier {
    consumed: HashMap<RequestNonce, u64>,
    max_tracked_nonces: usize,
}

impl Default for ApprovalVerifier {
    fn default() -> Self {
        Self::new()
    }
}

/// Borrowed verification context passed by [`crate::SecretsBridge`] into
/// [`ApprovalVerifier::verify_and_consume`].
pub(crate) struct VerificationContext<'a> {
    pub(crate) bridge_id: u64,
    pub(crate) expected_nonce: &'a RequestNonce,
    pub(crate) target_pane: PaneId,
    pub(crate) expected_raw_prompt_label: &'a str,
    pub(crate) expected_raw_item_hint: Option<&'a str>,
    pub(crate) focused_pane: Option<PaneId>,
    pub(crate) now_monotonic_ms: u64,
    pub(crate) max_ttl_ms: u64,
}

impl ApprovalVerifier {
    /// Creates an empty [`ApprovalVerifier`] with capacity
    /// [`MAX_TRACKED_NONCES`].
    #[must_use]
    pub fn new() -> Self {
        Self::with_capacity(MAX_TRACKED_NONCES)
    }

    /// Creates an empty [`ApprovalVerifier`] with an explicit unexpired-nonce
    /// capacity bound.
    #[must_use]
    pub fn with_capacity(max_tracked_nonces: usize) -> Self {
        Self {
            consumed: HashMap::new(),
            max_tracked_nonces,
        }
    }

    /// Validates an optional [`ApprovalToken`] against the expected bridge id,
    /// request nonce, target pane, exact and sanitized prompt label/item hint,
    /// monotonic timestamp, and configured TTL bound; immediately burns the
    /// valid nonce; and then verifies that the target pane is currently focused
    /// so a pre-IPC unfocused abort burns the token identically to a post-IPC
    /// focus-abort.
    ///
    /// Expired nonces are pruned before checking capacity. If the cache is full
    /// of unexpired nonces, this method fails closed with
    /// [`SecretsBridgeError::NonceCacheFull`] and never evicts unexpired
    /// nonces.
    ///
    /// # Errors
    ///
    /// Returns typed [`SecretsBridgeError`] variants for missing, denied,
    /// mismatched, unfocused, expired, over-TTL, already-used, or
    /// cache-capacity-exceeded approvals.
    pub(crate) fn verify_and_consume(
        &mut self,
        approval: Option<&ApprovalToken>,
        ctx: &VerificationContext<'_>,
    ) -> Result<(), SecretsBridgeError> {
        self.consumed
            .retain(|_, &mut expires_at| expires_at >= ctx.now_monotonic_ms);

        let Some(token) = approval else {
            tracing::warn!(
                pane_id = ctx.target_pane.0,
                "refusing secret request: missing approval token"
            );
            return Err(SecretsBridgeError::UnconfirmedRequest);
        };
        if token.bridge_id != ctx.bridge_id {
            tracing::warn!(
                pane_id = ctx.target_pane.0,
                "refusing secret request: approval token issued by different bridge instance"
            );
            return Err(SecretsBridgeError::ApprovalScopeMismatch);
        }
        if token.decision != ConsentDecision::Approved {
            tracing::warn!(
                pane_id = ctx.target_pane.0,
                "refusing secret request: approval denied"
            );
            return Err(SecretsBridgeError::ApprovalDenied);
        }
        if token.nonce != *ctx.expected_nonce {
            tracing::warn!(
                pane_id = ctx.target_pane.0,
                "refusing secret request: approval nonce mismatch"
            );
            return Err(SecretsBridgeError::ApprovalNonceMismatch);
        }
        if token.target_pane != ctx.target_pane {
            tracing::warn!(
                pane_id = ctx.target_pane.0,
                "refusing secret request: approval target pane mismatch"
            );
            return Err(SecretsBridgeError::ApprovalPaneMismatch {
                expected: ctx.target_pane,
                actual: Some(token.target_pane),
            });
        }
        let expected_sanitized_label =
            sanitize_metadata(ctx.expected_raw_prompt_label, MAX_PROMPT_LABEL_CHARS);
        let expected_sanitized_hint = ctx
            .expected_raw_item_hint
            .map(|h| sanitize_metadata(h, MAX_ITEM_HINT_CHARS));
        if token.prompt_label != expected_sanitized_label
            || token.item_hint.as_deref() != expected_sanitized_hint.as_deref()
            || token.raw_prompt_label != ctx.expected_raw_prompt_label
            || token.raw_item_hint.as_deref() != ctx.expected_raw_item_hint
        {
            tracing::warn!(
                pane_id = ctx.target_pane.0,
                "refusing secret request: approval scope mismatch"
            );
            return Err(SecretsBridgeError::ApprovalScopeMismatch);
        }
        if ctx.now_monotonic_ms > token.expires_at_monotonic_ms {
            tracing::warn!(
                pane_id = ctx.target_pane.0,
                "refusing secret request: approval token expired"
            );
            return Err(SecretsBridgeError::ApprovalExpired);
        }
        if token.expires_at_monotonic_ms > ctx.now_monotonic_ms.saturating_add(ctx.max_ttl_ms) {
            tracing::warn!(
                pane_id = ctx.target_pane.0,
                "refusing secret request: approval token exceeds configured TTL"
            );
            return Err(SecretsBridgeError::ApprovalTtlExceeded);
        }
        if self.consumed.contains_key(ctx.expected_nonce) {
            tracing::warn!(
                pane_id = ctx.target_pane.0,
                "refusing secret request: approval nonce already used"
            );
            return Err(SecretsBridgeError::ApprovalAlreadyUsed);
        }
        if self.consumed.len() >= self.max_tracked_nonces {
            tracing::warn!(
                pane_id = ctx.target_pane.0,
                tracked_nonces = self.consumed.len(),
                "refusing secret request: unexpired nonce replay cache is full"
            );
            return Err(SecretsBridgeError::NonceCacheFull);
        }

        // Burn the valid nonce before the focus check so a pre-IPC unfocused
        // abort consumes the token just like a post-IPC focus-abort.
        self.consumed
            .insert(ctx.expected_nonce.clone(), token.expires_at_monotonic_ms);

        if ctx.focused_pane != Some(ctx.target_pane) {
            tracing::warn!(
                pane_id = ctx.target_pane.0,
                "refusing secret request: target pane is not focused"
            );
            return Err(SecretsBridgeError::ApprovalPaneMismatch {
                expected: ctx.target_pane,
                actual: ctx.focused_pane,
            });
        }
        Ok(())
    }
}
