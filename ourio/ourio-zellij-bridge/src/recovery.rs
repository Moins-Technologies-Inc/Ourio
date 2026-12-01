//! Disconnect and crash detection, bounded reconnect backoff, and actionable
//! `--plain` shell fallback recovery planning.

use std::time::Duration;

use crate::client::ZellijBridgeClient;
use crate::error::BridgeError;
use crate::sanitize::validate_session_name;

/// CLI flag used to open a direct plain-shell fallback tab/window bypassing Zellij.
pub const PLAIN_SHELL_CLI_FLAG: &str = "--plain";

/// Categorized reason for a bridge disconnect or failed probe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisconnectReason {
    /// Zellij session server exited or closed its socket.
    ServerExited,
    /// Bridge CLI probe or action timed out.
    TimedOut,
    /// Target session was no longer present in `zellij list-sessions`.
    SessionNotFound,
    /// Bridge pipe channel returned an error.
    PipeBroken,
    /// Spawning the `zellij` binary failed.
    SpawnFailed,
}

/// Live health state of the Zellij bridge connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BridgeHealth {
    /// Target Zellij session is reachable and responsive.
    Connected,
    /// Transient failure observed; bounded reconnect probes remain available.
    Degraded {
        /// Number of consecutive failed probes/commands.
        consecutive_failures: u32,
        /// Most recent failure classification.
        last_reason: DisconnectReason,
    },
    /// Retry budget exhausted; operator intervention or `--plain` fallback needed.
    Disconnected {
        /// Number of consecutive failed probes/commands.
        consecutive_failures: u32,
        /// Most recent failure classification.
        last_reason: DisconnectReason,
    },
}

/// Actionable recovery option surfaced to the Ourio UI/host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecoveryOption {
    /// Re-probe and reattach to the target Zellij session after `backoff`.
    ReconnectSession {
        /// Target Zellij session name.
        session: String,
        /// Bounded delay before the next idempotent probe.
        backoff: Duration,
        /// 1-based reconnect attempt number.
        attempt: u32,
        /// Maximum configured reconnect attempts.
        max_attempts: u32,
    },
    /// Launch a direct plain shell bypassing Zellij (`ourio --plain`).
    PlainShellFallback {
        /// Exact CLI flag (`--plain`) for plain-shell mode.
        cli_flag: &'static str,
    },
}

/// Actionable recovery plan computed from the current [`BridgeHealth`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoveryPlan {
    /// Updated bridge health state.
    pub health: BridgeHealth,
    /// Primary recommended recovery option.
    pub recommended: RecoveryOption,
    /// Always-available direct plain-shell fallback option (`--plain`).
    pub fallback: RecoveryOption,
    /// Whether another bounded idempotent probe may be attempted automatically.
    pub can_retry_probe: bool,
}

/// Bounded exponential backoff policy for idempotent session liveness probes.
///
/// # Examples
///
/// ```
/// use std::time::Duration;
/// use ourio_zellij_bridge::BackoffPolicy;
///
/// let policy = BackoffPolicy::default();
/// assert_eq!(policy.delay_for_attempt(1), Duration::from_millis(250));
/// assert!(policy.delay_for_attempt(10) <= policy.max);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BackoffPolicy {
    /// Initial backoff delay on the first failure.
    pub initial: Duration,
    /// Upper bound on any computed backoff delay.
    pub max: Duration,
    /// Maximum consecutive probe attempts before transitioning to [`BridgeHealth::Disconnected`].
    pub max_attempts: u32,
}

impl Default for BackoffPolicy {
    fn default() -> Self {
        Self {
            initial: Duration::from_millis(250),
            max: Duration::from_secs(5),
            max_attempts: 5,
        }
    }
}

impl BackoffPolicy {
    /// Computes the bounded exponential backoff delay for a 1-based `attempt`.
    #[must_use]
    pub fn delay_for_attempt(&self, attempt: u32) -> Duration {
        let shift = attempt.saturating_sub(1).min(16);
        let factor = 1_u32.checked_shl(shift).unwrap_or(u32::MAX);
        let scaled = self.initial.saturating_mul(factor);
        if scaled > self.max { self.max } else { scaled }
    }
}

/// Tracks Zellij session liveness, bounded reconnect backoff, and `--plain`
/// shell fallback transitions.
///
/// Only idempotent read probes (`list-sessions`) are ever retried; mutating
/// actions are never automatically retried.
///
/// # Examples
///
/// ```
/// use ourio_zellij_bridge::{
///     BackoffPolicy, BridgeHealth, BridgeRecoveryController, DisconnectReason, RecoveryOption,
/// };
///
/// let mut ctrl = BridgeRecoveryController::new("work-1", BackoffPolicy::default())?;
/// let plan = ctrl.record_failure(DisconnectReason::ServerExited);
/// assert!(matches!(plan.health, BridgeHealth::Degraded { .. }));
/// assert_eq!(
///     plan.fallback,
///     RecoveryOption::PlainShellFallback { cli_flag: "--plain" }
/// );
/// # Ok::<(), ourio_zellij_bridge::BridgeError>(())
/// ```
#[derive(Debug, Clone)]
pub struct BridgeRecoveryController {
    session: String,
    policy: BackoffPolicy,
    health: BridgeHealth,
    consecutive_failures: u32,
}

impl BridgeRecoveryController {
    /// Creates a new recovery controller for `session` using `policy`.
    ///
    /// # Errors
    ///
    /// Returns [`BridgeError::InvalidSessionName`] if `session` fails validation.
    pub fn new(session: impl AsRef<str>, policy: BackoffPolicy) -> Result<Self, BridgeError> {
        let name = session.as_ref();
        validate_session_name(name)?;
        Ok(Self {
            session: name.to_owned(),
            policy,
            health: BridgeHealth::Connected,
            consecutive_failures: 0,
        })
    }

    /// Returns the tracked Zellij session name.
    #[must_use]
    pub fn session(&self) -> &str {
        &self.session
    }

    /// Returns the current [`BridgeHealth`].
    #[must_use]
    pub const fn health(&self) -> &BridgeHealth {
        &self.health
    }

    /// Returns the CLI flag used for direct plain-shell fallback (`--plain`).
    #[must_use]
    pub const fn plain_shell_fallback_flag() -> &'static str {
        PLAIN_SHELL_CLI_FLAG
    }

    /// Marks the session as healthy and resets consecutive failure counters.
    pub fn record_success(&mut self) {
        self.consecutive_failures = 0;
        self.health = BridgeHealth::Connected;
    }

    /// Records a disconnect or probe failure and computes the next [`RecoveryPlan`].
    pub fn record_failure(&mut self, reason: DisconnectReason) -> RecoveryPlan {
        self.consecutive_failures = self.consecutive_failures.saturating_add(1);
        let max_attempts = self.policy.max_attempts.max(1);
        let exhausted = self.consecutive_failures >= max_attempts;

        self.health = if exhausted {
            BridgeHealth::Disconnected {
                consecutive_failures: self.consecutive_failures,
                last_reason: reason,
            }
        } else {
            BridgeHealth::Degraded {
                consecutive_failures: self.consecutive_failures,
                last_reason: reason,
            }
        };

        let fallback = RecoveryOption::PlainShellFallback {
            cli_flag: PLAIN_SHELL_CLI_FLAG,
        };
        let recommended = if exhausted {
            fallback.clone()
        } else {
            RecoveryOption::ReconnectSession {
                session: self.session.clone(),
                backoff: self.policy.delay_for_attempt(self.consecutive_failures),
                attempt: self.consecutive_failures,
                max_attempts,
            }
        };

        tracing::warn!(
            session = %self.session,
            consecutive_failures = self.consecutive_failures,
            exhausted,
            "Zellij bridge failure recorded"
        );

        RecoveryPlan {
            health: self.health.clone(),
            recommended,
            fallback,
            can_retry_probe: !exhausted,
        }
    }

    /// Classifies a [`BridgeError`] into a [`DisconnectReason`] and updates the
    /// recovery state.
    pub fn record_error(&mut self, err: &BridgeError) -> RecoveryPlan {
        let reason = match err {
            BridgeError::CommandTimedOut { .. } => DisconnectReason::TimedOut,
            BridgeError::SpawnFailed { .. } => DisconnectReason::SpawnFailed,
            BridgeError::SessionDisconnected { reason, .. } => {
                let lower = reason.to_ascii_lowercase();
                if lower.contains("not found") || lower.contains("no active") {
                    DisconnectReason::SessionNotFound
                } else {
                    DisconnectReason::ServerExited
                }
            }
            BridgeError::CommandFailed { stderr, .. } => {
                let lower = stderr.to_ascii_lowercase();
                if lower.contains("no active") || lower.contains("not found") {
                    DisconnectReason::SessionNotFound
                } else {
                    DisconnectReason::PipeBroken
                }
            }
            _ => DisconnectReason::ServerExited,
        };
        self.record_failure(reason)
    }

    /// Runs an idempotent `zellij list-sessions --no-formatting` probe via
    /// `client`, updates [`BridgeHealth`], and returns the resulting
    /// [`RecoveryPlan`].
    pub fn probe_and_update(&mut self, client: &ZellijBridgeClient) -> RecoveryPlan {
        match client.probe_session(&self.session) {
            Ok(true) => {
                self.record_success();
                RecoveryPlan {
                    health: BridgeHealth::Connected,
                    recommended: RecoveryOption::ReconnectSession {
                        session: self.session.clone(),
                        backoff: Duration::ZERO,
                        attempt: 0,
                        max_attempts: self.policy.max_attempts.max(1),
                    },
                    fallback: RecoveryOption::PlainShellFallback {
                        cli_flag: PLAIN_SHELL_CLI_FLAG,
                    },
                    can_retry_probe: false,
                }
            }
            Ok(false) => self.record_failure(DisconnectReason::SessionNotFound),
            Err(ref err) => self.record_error(err),
        }
    }
}
