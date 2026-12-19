//! Production Hermes Agent session resurrection and alt-screen hygiene for
//! Ourio and Zellij (`OUR-M4-1` / `OUR-M4-2`).
//!
//! Provides:
//! - Safe argv and POSIX shell-quoted command construction ([`ResumeCommand`], [`SessionId`])
//! - Argv-only Zellij `v0.46.1` `action set-resurrect-command` registration
//!   ([`ZellijResurrectionRegistrar`])
//! - Hardened read-only breadcrumb lookup under `$HERMES_HOME/terminal-sessions/`
//!   ([`BreadcrumbResolver`])
//! - Breadcrumb resolution by tty and Hermes profile with the baseline rule of
//!   `OUR-041` ([`TtyBreadcrumbResolver`], [`BreadcrumbBaseline`], [`tty_breadcrumb_key`])
//! - Alt-screen workload classification and DECSET/DECRST tracking
//!   ([`AltScreenClassifier`], [`AltScreenTracker`], [`PaneWorkloadKind`])
//! - Zellij KDL/CLI serialization policy enforcing `serialize_pane_viewport false`
//!   for alt-screen and Hermes Agent panes ([`SessionSerializationPolicy`])
//! - Structured resurrection status, sanitized failure diagnostic banners, and
//!   one-click fresh-shell recovery ([`ResurrectionStatus`], [`RecoveryBanner`],
//!   [`RecoveryAction`], [`HermesRecoveryLifecycle`])
//!
//! # Examples
//!
//! ```
//! use std::path::Path;
//! use ourio_hermes::{ResumeCommand, ResumeMode, SessionId, SessionSerializationPolicy};
//!
//! let sid = SessionId::new("ses_demo_001").expect("valid id");
//! let cmd = ResumeCommand::hermes(
//!     ResumeMode::ResumeSession(sid),
//!     Path::new("/srv/test/workspace"),
//! )
//! .expect("valid command");
//! assert_eq!(
//!     cmd.argv(),
//!     vec!["hermes", "--resume", "ses_demo_001", "--in", "/srv/test/workspace"]
//! );
//!
//! let policy = SessionSerializationPolicy::for_alt_screen_agents();
//! assert!(policy.to_kdl().contains("serialize_pane_viewport false"));
//! ```

pub mod alt_screen;
pub mod banner;
pub mod baseline;
pub mod breadcrumb;
pub mod command;
pub mod error;
pub mod lifecycle;
pub mod policy;
pub mod registrar;
pub mod tty_breadcrumb;
pub mod tty_key;

pub use alt_screen::{
    AltScreenClassifier, AltScreenTracker, PaneObservation, PaneWorkloadKind,
    SanitizedProgram,
};
pub use banner::{
    BannerSeverity, MAX_BANNER_DETAIL_LEN, RecoveryAction, RecoveryBanner,
    RecoveryFailureReason, ResurrectionStatus, SanitizedBannerText, sanitize_banner_text,
};
pub use baseline::{BreadcrumbBaseline, BreadcrumbIdentity, BreadcrumbSnapshot};
pub use breadcrumb::{
    Breadcrumb, BreadcrumbResolver, DEFAULT_MAX_BREADCRUMB_AGE, MAX_BREADCRUMB_BYTES,
};
pub use command::{
    MAX_SESSION_ID_LEN, ResumeCommand, ResumeMode, SessionId, ValidatedBinary,
    ValidatedCwd, posix_shell_quote,
};
pub use error::HermesRecoveryError;
pub use lifecycle::{HermesRecoveryLifecycle, ResurrectionOutcome};
pub use policy::SessionSerializationPolicy;
pub use registrar::{
    DEFAULT_REGISTRAR_TIMEOUT, ZellijResurrectionRegistrar, ZellijResurrectionSubcommand,
};
pub use tty_breadcrumb::{MAX_PROFILES, TtyBreadcrumb, TtyBreadcrumbResolver};
pub use tty_key::{
    MAX_TTY_KEY_BODY_CHARS, ProfileName, tty_breadcrumb_key, validate_resume_directory,
};
