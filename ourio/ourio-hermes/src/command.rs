//! Safe argv and POSIX shell-quoted command builder for Hermes Agent resurrection.

use std::path::{Component, Path, PathBuf};

use crate::error::HermesRecoveryError;

/// Maximum permitted length in bytes for a Hermes session identifier.
pub const MAX_SESSION_ID_LEN: usize = 128;

/// Characters rejected anywhere in a working directory or binary path to prevent
/// shell metacharacter injection even if the command is later rendered for a shell.
const FORBIDDEN_SHELL_METACHARS: &[char] =
    &['`', '$', ';', '|', '&', '<', '>', '(', ')', '\\', '\'', '"'];

/// Validated Hermes Agent session identifier.
///
/// Permits 1..=128 ASCII characters from `[A-Za-z0-9._-]`, disallowing a leading
/// `-` (flag injection) or `.` (hidden/traversal names).
///
/// # Examples
///
/// ```
/// use ourio_hermes::SessionId;
///
/// let id = SessionId::new("ses_2026_01").expect("valid session id");
/// assert_eq!(id.as_str(), "ses_2026_01");
/// assert!(SessionId::new("-bad").is_err());
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SessionId(String);

impl SessionId {
    /// Validates and constructs a [`SessionId`].
    ///
    /// # Errors
    ///
    /// Returns [`HermesRecoveryError::InvalidSessionId`] if `raw` is empty,
    /// longer than [`MAX_SESSION_ID_LEN`], starts with `-` or `.`, or contains
    /// any character outside ASCII `[A-Za-z0-9._-]`.
    pub fn new(raw: impl AsRef<str>) -> Result<Self, HermesRecoveryError> {
        let s = raw.as_ref();
        if s.is_empty() {
            return Err(HermesRecoveryError::InvalidSessionId {
                reason: "session id must not be empty",
            });
        }
        if s.len() > MAX_SESSION_ID_LEN {
            return Err(HermesRecoveryError::InvalidSessionId {
                reason: "session id exceeds maximum length of 128 bytes",
            });
        }
        if s.starts_with('-') || s.starts_with('.') {
            return Err(HermesRecoveryError::InvalidSessionId {
                reason: "session id must not start with '-' or '.'",
            });
        }
        if !s
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
        {
            return Err(HermesRecoveryError::InvalidSessionId {
                reason: "session id may contain only ASCII [A-Za-z0-9._-]",
            });
        }
        Ok(Self(s.to_owned()))
    }

    /// Returns the validated session identifier as a string slice.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Resurrection mode for launching Hermes Agent in a recovered pane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResumeMode {
    /// Continue the most recent Hermes session for the pane/directory (`hermes -c --in <cwd>`).
    Continue,
    /// Resume an exact Hermes session ID (`hermes --resume <session_id> --in <cwd>`).
    ResumeSession(SessionId),
}

/// Validated Hermes Agent resurrection command, representable both as an exact
/// argv vector (for shell-free `Command::new` / `zellij action set-resurrect-command`)
/// and as a POSIX single-quoted shell command string.
///
/// # Examples
///
/// ```
/// use std::path::Path;
/// use ourio_hermes::{ResumeCommand, ResumeMode};
///
/// let cmd = ResumeCommand::hermes(ResumeMode::Continue, Path::new("/srv/test/repo"))
///     .expect("valid command");
/// assert_eq!(cmd.argv(), vec!["hermes", "-c", "--in", "/srv/test/repo"]);
/// assert_eq!(cmd.to_shell_command(), "'hermes' '-c' '--in' '/srv/test/repo'");
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResumeCommand {
    binary: String,
    mode: ResumeMode,
    cwd: PathBuf,
}

impl ResumeCommand {
    /// Builds a resurrection command using the default `"hermes"` binary name.
    ///
    /// # Errors
    ///
    /// Returns [`HermesRecoveryError::InvalidCwd`] if `cwd` fails validation.
    pub fn hermes(mode: ResumeMode, cwd: &Path) -> Result<Self, HermesRecoveryError> {
        Self::new("hermes", mode, cwd)
    }

    /// Builds a resurrection command with an explicit Hermes binary name or path.
    ///
    /// # Errors
    ///
    /// Returns [`HermesRecoveryError::InvalidBinary`] or
    /// [`HermesRecoveryError::InvalidCwd`] if validation fails.
    pub fn new(
        binary: impl AsRef<str>,
        mode: ResumeMode,
        cwd: &Path,
    ) -> Result<Self, HermesRecoveryError> {
        let validated_bin = validate_binary(binary.as_ref())?;
        let validated_cwd = validate_cwd(cwd)?;
        Ok(Self {
            binary: validated_bin,
            mode,
            cwd: validated_cwd,
        })
    }

    /// Returns the validated working directory for resurrection.
    #[must_use]
    pub fn cwd(&self) -> &Path {
        &self.cwd
    }

    /// Returns the resurrection mode.
    #[must_use]
    pub fn mode(&self) -> &ResumeMode {
        &self.mode
    }

    /// Returns the exact argv vector to execute without shell interpretation.
    #[must_use]
    pub fn argv(&self) -> Vec<String> {
        let cwd_str = self.cwd.to_string_lossy().into_owned();
        match &self.mode {
            ResumeMode::Continue => {
                vec![
                    self.binary.clone(),
                    "-c".to_owned(),
                    "--in".to_owned(),
                    cwd_str,
                ]
            }
            ResumeMode::ResumeSession(id) => vec![
                self.binary.clone(),
                "--resume".to_owned(),
                id.as_str().to_owned(),
                "--in".to_owned(),
                cwd_str,
            ],
        }
    }

    /// Renders the command as a POSIX single-quoted string suitable for
    /// documentation or shell wrapper hooks.
    #[must_use]
    pub fn to_shell_command(&self) -> String {
        self.argv()
            .iter()
            .map(|arg| posix_shell_quote(arg))
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// Safely quotes a single argument using POSIX single-quote escaping.
///
/// Note: NUL bytes (`\0`) cannot be represented in POSIX shell arguments or
/// OS `argv` C strings. Callers passing untrusted strings must reject control
/// characters before quoting (as [`ResumeCommand`] does).
///
/// # Examples
///
/// ```
/// use ourio_hermes::posix_shell_quote;
///
/// assert_eq!(posix_shell_quote("/srv/test/my dir"), "'/srv/test/my dir'");
/// ```
#[must_use]
pub fn posix_shell_quote(arg: &str) -> String {
    let mut out = String::with_capacity(arg.len() + 2);
    out.push('\'');
    for ch in arg.chars() {
        if ch == '\'' {
            out.push_str("'\\''");
        } else {
            out.push(ch);
        }
    }
    out.push('\'');
    out
}

/// Validates a working directory path for Hermes resurrection.
///
/// Requires an absolute UTF-8 path with no `..` traversal components, no ASCII
/// control characters (including `\0`, `\n`, `\r`), and no shell metacharacters.
pub(crate) fn validate_cwd(cwd: &Path) -> Result<PathBuf, HermesRecoveryError> {
    let Some(s) = cwd.to_str() else {
        return Err(HermesRecoveryError::InvalidCwd {
            reason: "cwd must be valid UTF-8",
        });
    };
    if s.is_empty() {
        return Err(HermesRecoveryError::InvalidCwd {
            reason: "cwd must not be empty",
        });
    }
    if !cwd.is_absolute() {
        return Err(HermesRecoveryError::InvalidCwd {
            reason: "cwd must be an absolute path",
        });
    }
    if s.chars().any(char::is_control) {
        return Err(HermesRecoveryError::InvalidCwd {
            reason: "cwd must not contain control characters or NUL",
        });
    }
    if s.chars().any(|c| FORBIDDEN_SHELL_METACHARS.contains(&c)) {
        return Err(HermesRecoveryError::InvalidCwd {
            reason: "cwd must not contain shell metacharacters",
        });
    }
    for component in cwd.components() {
        if matches!(component, Component::ParentDir) {
            return Err(HermesRecoveryError::InvalidCwd {
                reason: "cwd must not contain '..' parent directory components",
            });
        }
    }
    Ok(cwd.to_path_buf())
}

/// Validates a binary name or path for command execution.
///
/// Accepts ONLY:
/// - an absolute UTF-8 path with no `.` or `..` segments, no trailing `/`, and
///   a normal final filename component; OR
/// - a bare executable name containing no `/`, no whitespace, and not `.` or `..`.
pub(crate) fn validate_binary(raw: &str) -> Result<String, HermesRecoveryError> {
    if raw.is_empty() {
        return Err(HermesRecoveryError::InvalidBinary {
            reason: "binary must not be empty",
        });
    }
    if raw.starts_with('-') {
        return Err(HermesRecoveryError::InvalidBinary {
            reason: "binary must not start with '-'",
        });
    }
    if raw.chars().any(char::is_control) {
        return Err(HermesRecoveryError::InvalidBinary {
            reason: "binary must not contain control characters or NUL",
        });
    }
    if raw.chars().any(|c| FORBIDDEN_SHELL_METACHARS.contains(&c)) {
        return Err(HermesRecoveryError::InvalidBinary {
            reason: "binary must not contain shell metacharacters",
        });
    }
    if raw.starts_with('/') {
        if raw.ends_with('/') {
            return Err(HermesRecoveryError::InvalidBinary {
                reason: "absolute binary path must not end with '/'",
            });
        }
        if raw.split('/').any(|seg| seg == "." || seg == "..") {
            return Err(HermesRecoveryError::InvalidBinary {
                reason: "binary path must not contain '.' or '..' components",
            });
        }
        let path = Path::new(raw);
        let has_normal_leaf =
            matches!(path.components().next_back(), Some(Component::Normal(_)));
        if !has_normal_leaf {
            return Err(HermesRecoveryError::InvalidBinary {
                reason: "absolute binary path must end with a normal filename",
            });
        }
        return Ok(raw.to_owned());
    }

    if raw.contains('/') {
        return Err(HermesRecoveryError::InvalidBinary {
            reason: "relative binary paths are not permitted; use a bare name or absolute path",
        });
    }
    if raw == "." || raw == ".." {
        return Err(HermesRecoveryError::InvalidBinary {
            reason: "binary name must not be '.' or '..'",
        });
    }
    if raw.contains(char::is_whitespace) {
        return Err(HermesRecoveryError::InvalidBinary {
            reason: "bare binary name must not contain whitespace",
        });
    }
    Ok(raw.to_owned())
}
