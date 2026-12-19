//! The validated values of one resume and the argument lists built from
//! them.
//!
//! The `resume` argument list is a persisted format: it is stored in
//! Zellij's saved layouts and read back by a later start of the helper, maybe
//! a newer version. The two forms built here must stay accepted.

use std::path::{Path, PathBuf};

use ourio_hermes::{ProfileName, SessionId, validate_resume_directory};

use crate::logging::Reason;

/// A Hermes session to resume: its id, its directory and its profile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ResumeSpec {
    /// Validated Hermes session id.
    pub(crate) session: SessionId,
    /// Absolute directory without `..` or control characters.
    pub(crate) cwd: PathBuf,
    /// Validated profile name (`default` for the Hermes home root).
    pub(crate) profile: ProfileName,
}

impl ResumeSpec {
    /// Validates the three values; a missing value is invalid.
    pub(crate) fn parse(
        session: Option<&str>,
        cwd: Option<&str>,
        profile: Option<&str>,
    ) -> Result<Self, Reason> {
        let session = session
            .and_then(|raw| SessionId::new(raw).ok())
            .ok_or(Reason::InvalidSession)?;
        let cwd = cwd.and_then(directory).ok_or(Reason::InvalidDirectory)?;
        let profile = profile
            .and_then(|raw| ProfileName::new(raw).ok())
            .ok_or(Reason::InvalidProfile)?;
        Ok(Self {
            session,
            cwd,
            profile,
        })
    }
}

/// Validates a directory argument: absolute, no `..`, no control characters.
/// The shell-string rules of `ResumeCommand` do not apply, because no shell
/// string is built.
pub(crate) fn directory(raw: &str) -> Option<PathBuf> {
    validate_resume_directory(Path::new(raw)).ok()
}

/// `<helper> resume --session <id> --cwd <dir> --profile <name>`.
pub(crate) fn resume_argv(helper: &str, spec: &ResumeSpec) -> Vec<String> {
    vec![
        helper.to_owned(),
        "resume".to_owned(),
        "--session".to_owned(),
        spec.session.as_str().to_owned(),
        "--cwd".to_owned(),
        spec.cwd.to_string_lossy().into_owned(),
        "--profile".to_owned(),
        spec.profile.as_str().to_owned(),
    ]
}

/// `<helper> resume --shell-only --cwd <dir>`; `None` for a directory that is
/// not valid UTF-8.
pub(crate) fn shell_only_argv(helper: &str, cwd: &Path) -> Option<Vec<String>> {
    Some(vec![
        helper.to_owned(),
        "resume".to_owned(),
        "--shell-only".to_owned(),
        "--cwd".to_owned(),
        cwd.to_str()?.to_owned(),
    ])
}

/// The helper's own executable path, as registered in Zellij and as matched
/// by `start-held`. `None` when it is unknown, not UTF-8, not absolute or
/// holds a control character.
pub(crate) fn helper_path() -> Option<String> {
    let path = std::env::current_exe().ok()?;
    let text = path.to_str()?;
    (path.is_absolute() && !text.chars().any(char::is_control)).then(|| text.to_owned())
}
