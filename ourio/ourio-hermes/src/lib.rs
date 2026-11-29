//! Clean Hermes Agent session resurrection wrapper for Ourio and Zellij (`OUR-M4-1`).
//!
//! Provides:
//! - Safe argv and POSIX shell-quoted command construction ([`ResumeCommand`], [`SessionId`])
//! - Argv-only `zellij action set-resurrect-command` registration ([`ZellijResurrectionRegistrar`])
//! - Hardened read-only breadcrumb lookup under `$HERMES_HOME/terminal-sessions/`
//!   ([`BreadcrumbResolver`])
//! - Zellij KDL/CLI serialization policy generation ([`SessionSerializationPolicy`])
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

pub mod breadcrumb;
pub mod command;
pub mod error;
pub mod policy;
pub mod registrar;

pub use breadcrumb::{
    Breadcrumb, BreadcrumbResolver, DEFAULT_MAX_BREADCRUMB_AGE, MAX_BREADCRUMB_BYTES,
};
pub use command::{
    MAX_SESSION_ID_LEN, ResumeCommand, ResumeMode, SessionId, posix_shell_quote,
};
pub use error::HermesRecoveryError;
pub use policy::SessionSerializationPolicy;
pub use registrar::{DEFAULT_REGISTRAR_TIMEOUT, ZellijResurrectionRegistrar};
