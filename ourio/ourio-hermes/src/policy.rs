//! Zellij session serialization policy generator for clean alt-screen agent recovery.

use crate::alt_screen::PaneWorkloadKind;
use crate::error::HermesRecoveryError;

/// Generates Zellij session serialization configuration (`config.kdl` fragment
/// and equivalent CLI flags) ensuring alt-screen / agent panes resurrect cleanly
/// without stale ANSI viewport replay.
///
/// # Examples
///
/// ```
/// use ourio_hermes::SessionSerializationPolicy;
///
/// let policy = SessionSerializationPolicy::for_alt_screen_agents();
/// assert!(policy.to_kdl().contains("session_serialization true"));
/// assert!(policy.to_kdl().contains("serialize_pane_viewport false"));
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionSerializationPolicy {
    session_serialization: bool,
    serialize_pane_viewport: bool,
    serialization_interval_secs: Option<u32>,
}

impl SessionSerializationPolicy {
    /// Returns the recommended OD-6 policy for alt-screen agent panes:
    /// `session_serialization true` paired with `serialize_pane_viewport false`.
    #[must_use]
    pub const fn for_alt_screen_agents() -> Self {
        Self {
            session_serialization: true,
            serialize_pane_viewport: false,
            serialization_interval_secs: None,
        }
    }

    /// Returns the standard serialization policy for normal non-alt-screen shell panes:
    /// `session_serialization true` paired with `serialize_pane_viewport true`.
    #[must_use]
    pub const fn for_normal_shell() -> Self {
        Self {
            session_serialization: true,
            serialize_pane_viewport: true,
            serialization_interval_secs: None,
        }
    }

    /// Selects the appropriate serialization policy for a classified pane workload.
    ///
    /// Both [`PaneWorkloadKind::HermesAgent`] and
    /// [`PaneWorkloadKind::GenericAltScreenTui`] enforce
    /// `serialize_pane_viewport false` so resurrected TUIs never replay mangled
    /// stale viewports.
    #[must_use]
    pub const fn for_pane_workload(kind: &PaneWorkloadKind) -> Self {
        match kind {
            PaneWorkloadKind::HermesAgent
            | PaneWorkloadKind::GenericAltScreenTui { .. } => {
                Self::for_alt_screen_agents()
            }
            PaneWorkloadKind::NormalShell => Self::for_normal_shell(),
        }
    }

    /// Merges two serialization policies conservatively: if either policy
    /// suppresses pane viewport serialization (`serialize_pane_viewport false`),
    /// the merged policy suppresses it as well.
    ///
    /// When both policies specify a `serialization_interval`, the smaller
    /// (more frequent) interval is kept.
    #[must_use]
    pub const fn merge(self, other: Self) -> Self {
        let serialization_interval_secs = match (
            self.serialization_interval_secs,
            other.serialization_interval_secs,
        ) {
            (Some(a), Some(b)) => Some(if a < b { a } else { b }),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        };
        Self {
            session_serialization: self.session_serialization
                && other.session_serialization,
            serialize_pane_viewport: self.serialize_pane_viewport
                && other.serialize_pane_viewport,
            serialization_interval_secs,
        }
    }

    /// Computes the session-wide serialization policy across all panes in a
    /// Zellij session.
    ///
    /// Because `serialize_pane_viewport` is a session-level Zellij setting, any
    /// [`PaneWorkloadKind::HermesAgent`] or
    /// [`PaneWorkloadKind::GenericAltScreenTui`] pane in a mixed-pane session
    /// forces `serialize_pane_viewport false` session-wide. An empty or
    /// normal-shell-only session returns [`Self::for_normal_shell`].
    #[must_use]
    pub fn for_session_workloads<'a>(
        workloads: impl IntoIterator<Item = &'a PaneWorkloadKind>,
    ) -> Self {
        workloads
            .into_iter()
            .fold(Self::for_normal_shell(), |acc, kind| {
                acc.merge(Self::for_pane_workload(kind))
            })
    }

    /// Returns whether `serialize_pane_viewport` is enabled.
    #[must_use]
    pub const fn serialize_pane_viewport(&self) -> bool {
        self.serialize_pane_viewport
    }

    /// Returns `true` when this policy suppresses stale pane viewport replay
    /// (`serialize_pane_viewport false`).
    #[must_use]
    pub const fn enforces_viewport_suppression(&self) -> bool {
        !self.serialize_pane_viewport
    }

    /// Verifies that this policy satisfies alt-screen resurrection hygiene for `kind`.
    ///
    /// # Errors
    ///
    /// Returns [`HermesRecoveryError::ViewportHygieneViolation`] if `kind` requires
    /// viewport suppression (`HermesAgent` or `GenericAltScreenTui`) while this
    /// policy enables `serialize_pane_viewport`.
    pub const fn verify_for_workload(
        &self,
        kind: &PaneWorkloadKind,
    ) -> Result<(), HermesRecoveryError> {
        if kind.requires_viewport_suppression() && self.serialize_pane_viewport {
            return Err(HermesRecoveryError::ViewportHygieneViolation {
                workload: kind.label(),
            });
        }
        Ok(())
    }

    /// Sets an explicit `serialization_interval` in seconds (must be >= 1).
    ///
    /// # Errors
    ///
    /// Returns [`HermesRecoveryError::InvalidPolicy`] when `secs == 0`.
    pub const fn with_serialization_interval_secs(
        mut self,
        secs: u32,
    ) -> Result<Self, HermesRecoveryError> {
        if secs == 0 {
            return Err(HermesRecoveryError::InvalidPolicy {
                reason: "serialization_interval must be at least 1 second",
            });
        }
        self.serialization_interval_secs = Some(secs);
        Ok(self)
    }

    /// Renders a Zellij KDL configuration fragment implementing this policy.
    #[must_use]
    pub fn to_kdl(&self) -> String {
        let mut out = String::new();
        out.push_str(
            "// Generated by ourio-hermes (OD-6): clean alt-screen agent resurrection\n",
        );
        out.push_str(&format!(
            "session_serialization {}\n",
            self.session_serialization
        ));
        out.push_str(&format!(
            "serialize_pane_viewport {}\n",
            self.serialize_pane_viewport
        ));
        if let Some(interval) = self.serialization_interval_secs {
            out.push_str(&format!("serialization_interval {interval}\n"));
        }
        out
    }

    /// Returns the equivalent `zellij options` CLI flags as an argv vector.
    #[must_use]
    pub fn cli_flags(&self) -> Vec<String> {
        let mut flags = vec![
            "--session-serialization".to_owned(),
            self.session_serialization.to_string(),
            "--serialize-pane-viewport".to_owned(),
            self.serialize_pane_viewport.to_string(),
        ];
        if let Some(interval) = self.serialization_interval_secs {
            flags.push("--serialization-interval".to_owned());
            flags.push(interval.to_string());
        }
        flags
    }
}
