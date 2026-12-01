//! Production Hermes Agent resurrection lifecycle coordinator (`OUR-M4-2`).
//!
//! Coordinates:
//! - Alt-screen workload classification ([`AltScreenClassifier`])
//! - `serialize_pane_viewport false` hygiene ([`SessionSerializationPolicy`])
//! - Breadcrumb resolution ([`BreadcrumbResolver`])
//! - Stock Zellij `v0.46.1` `set-resurrect-command` argv registration
//!   ([`ZellijResurrectionRegistrar`])
//! - Structured degradation diagnostics ([`ResurrectionStatus`], [`RecoveryBanner`])
//! - One-click fresh-shell recovery ([`RecoveryAction::FreshShell`])

use std::path::Path;
use std::time::{Duration, SystemTime};

use crate::alt_screen::{AltScreenClassifier, PaneObservation, PaneWorkloadKind};
use crate::banner::{
    RecoveryAction, RecoveryBanner, RecoveryFailureReason, ResurrectionStatus,
    SanitizedBannerText,
};
use crate::breadcrumb::BreadcrumbResolver;
use crate::command::{ResumeCommand, ResumeMode, ValidatedBinary, ValidatedCwd};
use crate::error::HermesRecoveryError;
use crate::policy::SessionSerializationPolicy;
use crate::registrar::{ZellijResurrectionRegistrar, ZellijResurrectionSubcommand};

/// Complete output of reconciling a pane for resurrection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResurrectionOutcome {
    /// Classified workload of the pane.
    pub workload: PaneWorkloadKind,
    /// Enforced Zellij serialization policy for this pane.
    pub policy: SessionSerializationPolicy,
    /// Structured resurrection status (including any diagnostic banner).
    pub status: ResurrectionStatus,
    /// The validated Hermes [`ResumeCommand`] registered with Zellij, if any.
    pub registered_command: Option<ResumeCommand>,
}

/// Production coordinator for Hermes Agent resurrection and alt-screen pane
/// hygiene integrated with stock Zellij `v0.46.1` `set-resurrect-command`.
///
/// # Examples
///
/// ```
/// use std::path::Path;
/// use ourio_hermes::HermesRecoveryLifecycle;
///
/// let lifecycle = HermesRecoveryLifecycle::new(
///     "/srv/test/hermes-home",
///     "zellij",
///     "/bin/sh",
///     Path::new("/srv/test/fallback"),
/// )
/// .expect("valid lifecycle configuration");
/// assert_eq!(lifecycle.default_shell(), "/bin/sh");
/// ```
#[derive(Debug, Clone)]
pub struct HermesRecoveryLifecycle {
    resolver: BreadcrumbResolver,
    registrar: ZellijResurrectionRegistrar,
    classifier: AltScreenClassifier,
    hermes_binary: ValidatedBinary,
    default_shell: ValidatedBinary,
    fallback_cwd: ValidatedCwd,
    verify_cwd_exists: bool,
}

impl HermesRecoveryLifecycle {
    /// Constructs a production lifecycle coordinator targeting stock Zellij
    /// `v0.46.1` `action set-resurrect-command`.
    ///
    /// # Errors
    ///
    /// Returns [`HermesRecoveryError::InvalidBinary`] or
    /// [`HermesRecoveryError::InvalidCwd`] if `zellij_binary`, `default_shell`,
    /// or `fallback_cwd` fails validation.
    pub fn new(
        hermes_home: impl AsRef<Path>,
        zellij_binary: impl AsRef<Path>,
        default_shell: impl AsRef<str>,
        fallback_cwd: &Path,
    ) -> Result<Self, HermesRecoveryError> {
        let registrar = ZellijResurrectionRegistrar::for_zellij_v0_46(zellij_binary)?;
        let validated_shell = ValidatedBinary::new(default_shell.as_ref())?;
        let validated_fallback = ValidatedCwd::new(fallback_cwd)?;
        let hermes_binary = ValidatedBinary::new("hermes")?;
        Ok(Self {
            resolver: BreadcrumbResolver::new(hermes_home),
            registrar,
            classifier: AltScreenClassifier::default(),
            hermes_binary,
            default_shell: validated_shell,
            fallback_cwd: validated_fallback,
            verify_cwd_exists: true,
        })
    }

    /// Sets an explicit Zellij `--session=<name>` target.
    ///
    /// # Errors
    ///
    /// Returns [`HermesRecoveryError::InvalidSessionName`] if `name` is invalid.
    pub fn with_session_name(
        mut self,
        name: impl AsRef<str>,
    ) -> Result<Self, HermesRecoveryError> {
        self.registrar = self.registrar.with_session_name(name)?;
        Ok(self)
    }

    /// Overrides the Hermes executable name or absolute path.
    ///
    /// # Errors
    ///
    /// Returns [`HermesRecoveryError::InvalidBinary`] if `binary` is invalid.
    pub fn with_hermes_binary(
        mut self,
        binary: impl AsRef<str>,
    ) -> Result<Self, HermesRecoveryError> {
        self.hermes_binary = ValidatedBinary::new(binary.as_ref())?;
        Ok(self)
    }

    /// Overrides the registrar timeout.
    #[must_use]
    pub fn with_registrar_timeout(mut self, timeout: Duration) -> Self {
        self.registrar = self.registrar.with_timeout(timeout);
        self
    }

    /// Overrides the maximum permitted breadcrumb age.
    #[must_use]
    pub fn with_max_breadcrumb_age(mut self, max_age: Duration) -> Self {
        self.resolver = self.resolver.with_max_age(max_age);
        self
    }

    /// Overrides whether candidate working directories must exist as directories
    /// on disk before registering a resurrection command (default: `true`).
    #[must_use]
    pub const fn with_verify_cwd_exists(mut self, verify: bool) -> Self {
        self.verify_cwd_exists = verify;
        self
    }

    /// Overrides the alt-screen classifier.
    #[must_use]
    pub fn with_classifier(mut self, classifier: AltScreenClassifier) -> Self {
        self.classifier = classifier;
        self
    }

    /// Overrides the Zellij action subcommand.
    #[must_use]
    pub fn with_subcommand(mut self, subcommand: ZellijResurrectionSubcommand) -> Self {
        self.registrar = self.registrar.with_subcommand(subcommand);
        self
    }

    /// Returns the validated default shell binary used for fresh-shell recovery.
    #[must_use]
    pub fn default_shell(&self) -> &str {
        self.default_shell.as_str()
    }

    /// Reconciles a pane's resurrection configuration and hygiene policy:
    ///
    /// - **Hermes Agent panes**: resolves and validates session ID & CWD,
    ///   enforces `serialize_pane_viewport false`, and registers the argv
    ///   command via Zellij `set-resurrect-command`. When no breadcrumb exists
    ///   but live `obs.cwd` is valid, registers `hermes -c --in <cwd>` and
    ///   returns [`ResurrectionStatus::Continued`]. On expired/invalid session
    ///   ID, missing/invalid CWD, or registrar error, clears any stale command
    ///   and returns [`ResurrectionStatus::Degraded`] with a sanitized
    ///   [`RecoveryBanner`] and one-click [`RecoveryAction::FreshShell`].
    /// - **Generic alt-screen TUIs** (`vim`, `htop`, `btop`, `less`, or active
    ///   alt-screen): enforces `serialize_pane_viewport false` and returns
    ///   [`ResurrectionStatus::ViewportSuppressed`].
    /// - **Normal shells**: returns standard viewport policy and
    ///   [`ResurrectionStatus::NormalShellRestored`].
    #[must_use]
    pub fn reconcile_pane(
        &self,
        obs: &PaneObservation,
        now: SystemTime,
    ) -> ResurrectionOutcome {
        let workload = self.classifier.classify(obs);
        let policy = SessionSerializationPolicy::for_pane_workload(&workload);
        let validated_obs_cwd =
            obs.cwd.as_deref().and_then(|p| ValidatedCwd::new(p).ok());

        tracing::info!(
            workload = workload.label(),
            serialize_pane_viewport = policy.serialize_pane_viewport(),
            alt_screen_active = obs.alt_screen_active,
            "reconciling pane resurrection hygiene"
        );

        match &workload {
            PaneWorkloadKind::HermesAgent => self.reconcile_hermes_pane(obs, now, policy),
            PaneWorkloadKind::GenericAltScreenTui { program } => ResurrectionOutcome {
                workload: workload.clone(),
                policy,
                status: ResurrectionStatus::ViewportSuppressed {
                    program: program.clone(),
                    cwd: validated_obs_cwd,
                },
                registered_command: None,
            },
            PaneWorkloadKind::NormalShell => ResurrectionOutcome {
                workload,
                policy,
                status: ResurrectionStatus::NormalShellRestored {
                    cwd: validated_obs_cwd,
                },
                registered_command: None,
            },
        }
    }

    /// Evaluates a non-zero exit from a resurrected Hermes command, clears the
    /// broken resurrection command (best-effort), and returns a degraded
    /// [`ResurrectionStatus`] carrying a sanitized [`RecoveryBanner`] with
    /// one-click [`RecoveryAction::FreshShell`].
    #[must_use]
    pub fn evaluate_resurrection_exit(
        &self,
        pane_id: &str,
        exit_code: Option<i32>,
        stderr: &str,
        cwd: Option<&Path>,
    ) -> ResurrectionStatus {
        self.clear_pane_best_effort(pane_id);
        let detail = SanitizedBannerText::from(stderr);
        let reason = RecoveryFailureReason::CommandExitFailure { exit_code, detail };
        let (safe_cwd, retry_cwd) = self.select_recovery_cwds(cwd);
        tracing::warn!(
            reason_code = reason.code(),
            exit_code = ?exit_code,
            "resurrected Hermes command exited unsuccessfully; surfacing recovery banner"
        );
        let banner = RecoveryBanner::from_validated_failure(
            reason.clone(),
            self.default_shell.clone(),
            safe_cwd,
            retry_cwd,
        );
        ResurrectionStatus::Degraded { reason, banner }
    }

    /// Executes a one-click [`RecoveryAction::FreshShell`] recovery by clearing
    /// any broken Hermes resurrection command and registering a clean shell via
    /// argv (zero shell interpolation).
    ///
    /// When `verify_cwd_exists` is enabled and the requested `cwd` does not
    /// exist as a directory on disk, falls back to `self.fallback_cwd`
    /// (verifying its existence on disk) and returns the effective `cwd` in
    /// [`ResurrectionStatus::FreshShellRecovered`].
    ///
    /// # Errors
    ///
    /// Returns [`HermesRecoveryError::InvalidAction`] if `action` is not
    /// [`RecoveryAction::FreshShell`], [`HermesRecoveryError::InvalidCwd`] if
    /// neither the requested CWD nor `fallback_cwd` exists on disk when
    /// `verify_cwd_exists` is enabled, or validation / registrar errors if the
    /// pane ID or Zellij invocation fails.
    pub fn recover_with_fresh_shell(
        &self,
        pane_id: &str,
        action: &RecoveryAction,
    ) -> Result<ResurrectionStatus, HermesRecoveryError> {
        let RecoveryAction::FreshShell { shell, cwd } = action else {
            return Err(HermesRecoveryError::InvalidAction {
                reason: "recover_with_fresh_shell requires RecoveryAction::FreshShell",
            });
        };

        let effective_cwd = if self.verify_cwd_exists && !cwd.as_path().is_dir() {
            if !self.fallback_cwd.as_path().is_dir() {
                return Err(HermesRecoveryError::InvalidCwd {
                    reason: "neither requested working directory nor fallback_cwd exists on disk",
                });
            }
            self.fallback_cwd.clone()
        } else {
            cwd.clone()
        };

        let pane_registrar = self.registrar.clone().with_pane_id(pane_id)?;

        pane_registrar.clear()?;
        let shell_arg = shell.as_str().to_owned();
        pane_registrar
            .register_argv(effective_cwd.as_path(), std::slice::from_ref(&shell_arg))?;

        tracing::info!(
            action = "fresh_shell",
            used_fallback_cwd = effective_cwd != *cwd,
            "completed one-click fresh-shell pane recovery"
        );

        Ok(ResurrectionStatus::FreshShellRecovered {
            shell: shell.clone(),
            cwd: effective_cwd,
        })
    }

    fn reconcile_hermes_pane(
        &self,
        obs: &PaneObservation,
        now: SystemTime,
        policy: SessionSerializationPolicy,
    ) -> ResurrectionOutcome {
        let (mode, candidate_cwd) =
            match self.resolver.resolve_for_pane(&obs.pane_id, now) {
                Ok(Some(bc)) => (
                    ResumeMode::ResumeSession(bc.session_id),
                    bc.cwd.or_else(|| obs.cwd.clone()),
                ),
                Ok(None) => {
                    // OD-6 / OUR-M4-1 §3.2: without a breadcrumb, fall back to
                    // `hermes -c --in <cwd>` when live `obs.cwd` is valid.
                    match self.validate_live_cwd(obs.cwd.as_deref()) {
                        Ok(validated_cwd) => {
                            return self.register_and_build_outcome(
                                &obs.pane_id,
                                policy,
                                ResumeMode::Continue,
                                validated_cwd,
                            );
                        }
                        Err(_) => {
                            return self.degraded_outcome(
                                &obs.pane_id,
                                policy,
                                RecoveryFailureReason::MissingSessionId,
                                obs.cwd.as_deref(),
                            );
                        }
                    }
                }
                Err(err) => {
                    let reason = failure_reason_from_error(&err);
                    return self.degraded_outcome(
                        &obs.pane_id,
                        policy,
                        reason,
                        obs.cwd.as_deref(),
                    );
                }
            };

        let validated_cwd = match self.validate_live_cwd(candidate_cwd.as_deref()) {
            Ok(cwd) => cwd,
            Err(reason) => {
                return self.degraded_outcome(&obs.pane_id, policy, reason, None);
            }
        };

        self.register_and_build_outcome(&obs.pane_id, policy, mode, validated_cwd)
    }

    fn register_and_build_outcome(
        &self,
        pane_id: &str,
        policy: SessionSerializationPolicy,
        mode: ResumeMode,
        validated_cwd: ValidatedCwd,
    ) -> ResurrectionOutcome {
        let cmd = match ResumeCommand::new(
            self.hermes_binary.as_str(),
            mode.clone(),
            validated_cwd.as_path(),
        ) {
            Ok(cmd) => cmd,
            Err(err) => {
                return self.degraded_outcome(
                    pane_id,
                    policy,
                    failure_reason_from_error(&err),
                    Some(validated_cwd.as_path()),
                );
            }
        };

        let pane_registrar = match self.registrar.clone().with_pane_id(pane_id) {
            Ok(r) => r,
            Err(err) => {
                return self.degraded_outcome(
                    pane_id,
                    policy,
                    failure_reason_from_error(&err),
                    Some(validated_cwd.as_path()),
                );
            }
        };

        if let Err(err) = pane_registrar.register(&cmd) {
            let reason = failure_reason_from_error(&err);
            return self.degraded_outcome(
                pane_id,
                policy,
                reason,
                Some(validated_cwd.as_path()),
            );
        }

        let status = match mode {
            ResumeMode::ResumeSession(session_id) => ResurrectionStatus::Resumed {
                session_id,
                cwd: validated_cwd,
            },
            ResumeMode::Continue => ResurrectionStatus::Continued { cwd: validated_cwd },
        };

        tracing::info!(
            workload = PaneWorkloadKind::HermesAgent.label(),
            serialize_pane_viewport = policy.serialize_pane_viewport(),
            "registered Hermes resurrection command"
        );

        ResurrectionOutcome {
            workload: PaneWorkloadKind::HermesAgent,
            policy,
            status,
            registered_command: Some(cmd),
        }
    }

    fn validate_live_cwd(
        &self,
        candidate: Option<&Path>,
    ) -> Result<ValidatedCwd, RecoveryFailureReason> {
        let Some(raw_cwd) = candidate else {
            return Err(RecoveryFailureReason::InvalidCwd {
                detail: SanitizedBannerText::from(
                    "no working directory recorded for pane",
                ),
            });
        };
        let validated = ValidatedCwd::new(raw_cwd).map_err(|err| {
            RecoveryFailureReason::InvalidCwd {
                detail: SanitizedBannerText::from(err.to_string()),
            }
        })?;
        if self.verify_cwd_exists && !validated.as_path().is_dir() {
            return Err(RecoveryFailureReason::InvalidCwd {
                detail: SanitizedBannerText::from(
                    "working directory does not exist on disk",
                ),
            });
        }
        Ok(validated)
    }

    fn select_recovery_cwds(
        &self,
        candidate: Option<&Path>,
    ) -> (ValidatedCwd, Option<ValidatedCwd>) {
        if let Ok(valid) = self.validate_live_cwd(candidate) {
            (valid.clone(), Some(valid))
        } else {
            (self.fallback_cwd.clone(), None)
        }
    }

    fn degraded_outcome(
        &self,
        pane_id: &str,
        policy: SessionSerializationPolicy,
        reason: RecoveryFailureReason,
        candidate_cwd: Option<&Path>,
    ) -> ResurrectionOutcome {
        self.clear_pane_best_effort(pane_id);
        let (safe_cwd, retry_cwd) = self.select_recovery_cwds(candidate_cwd);
        let allow_retry = matches!(
            reason,
            RecoveryFailureReason::MissingSessionId
                | RecoveryFailureReason::ExpiredSessionId { .. }
        );
        tracing::warn!(
            reason_code = reason.code(),
            "Hermes pane resurrection degraded; surfacing diagnostic banner"
        );
        let banner = RecoveryBanner::from_validated_failure(
            reason.clone(),
            self.default_shell.clone(),
            safe_cwd,
            if allow_retry { retry_cwd } else { None },
        );
        ResurrectionOutcome {
            workload: PaneWorkloadKind::HermesAgent,
            policy,
            status: ResurrectionStatus::Degraded { reason, banner },
            registered_command: None,
        }
    }

    fn clear_pane_best_effort(&self, pane_id: &str) {
        if let Ok(pane_reg) = self.registrar.clone().with_pane_id(pane_id) {
            let _ = pane_reg.clear();
        }
    }
}

fn failure_reason_from_error(err: &HermesRecoveryError) -> RecoveryFailureReason {
    match err {
        HermesRecoveryError::BreadcrumbStale {
            age_secs,
            max_age_secs,
            ..
        } => RecoveryFailureReason::ExpiredSessionId {
            age_secs: *age_secs,
            max_age_secs: *max_age_secs,
        },
        HermesRecoveryError::InvalidSessionId { reason } => {
            RecoveryFailureReason::InvalidSessionId {
                detail: SanitizedBannerText::from(*reason),
            }
        }
        HermesRecoveryError::InvalidCwd { reason } => RecoveryFailureReason::InvalidCwd {
            detail: SanitizedBannerText::from(*reason),
        },
        HermesRecoveryError::SymlinkRejected { .. }
        | HermesRecoveryError::BreadcrumbTooLarge { .. }
        | HermesRecoveryError::BreadcrumbNotRegularFile { .. } => {
            RecoveryFailureReason::UnsafeBreadcrumbPath {
                detail: SanitizedBannerText::from(err.to_string()),
            }
        }
        HermesRecoveryError::BreadcrumbMalformed { reason, .. } => {
            RecoveryFailureReason::MalformedBreadcrumb {
                detail: SanitizedBannerText::from(reason.as_str()),
            }
        }
        HermesRecoveryError::RegistrarTimedOut { timeout_ms } => {
            RecoveryFailureReason::TimedOut {
                timeout_ms: *timeout_ms,
            }
        }
        HermesRecoveryError::RegistrarFailed { exit_code, stderr } => {
            RecoveryFailureReason::CommandExitFailure {
                exit_code: *exit_code,
                detail: SanitizedBannerText::from(stderr.as_str()),
            }
        }
        other => RecoveryFailureReason::CommandExitFailure {
            exit_code: None,
            detail: SanitizedBannerText::from(other.to_string()),
        },
    }
}
