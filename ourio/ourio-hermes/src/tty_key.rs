//! Breadcrumb key derivation for a terminal device, Hermes profile names, and
//! the plain directory rule used on the session-restore path (`OUR-041`).

use std::fmt;
use std::path::{Component, Path, PathBuf};

use crate::error::HermesRecoveryError;

/// Number of characters Hermes keeps of a sanitised terminal device name.
///
/// # Examples
///
/// ```
/// use ourio_hermes::{MAX_TTY_KEY_BODY_CHARS, tty_breadcrumb_key};
///
/// let long_device = format!("/dev/{}", "x".repeat(300));
/// let key = tty_breadcrumb_key(&long_device).expect("valid device");
/// assert_eq!(key.len(), "tty-".len() + MAX_TTY_KEY_BODY_CHARS);
/// ```
pub const MAX_TTY_KEY_BODY_CHARS: usize = 120;

/// Longest permitted profile name, in bytes.
const MAX_PROFILE_NAME_LEN: usize = 64;

/// Name of the profile that lives in the Hermes home root.
const DEFAULT_PROFILE: &str = "default";

/// Derives the breadcrumb file name Hermes uses for a terminal device.
///
/// The result is `tty-` followed by the device path with surrounding white
/// space and slashes removed, every character outside ASCII `[A-Za-z0-9._-]`
/// replaced by `-`, cut to [`MAX_TTY_KEY_BODY_CHARS`] characters. This is the
/// same derivation as Hermes's `terminal_breadcrumbs` module, so the key names
/// the file Hermes writes for that terminal.
///
/// # Errors
///
/// Returns [`HermesRecoveryError::InvalidTtyDevice`] when `device` is empty,
/// is only white space, or contains a NUL byte.
///
/// # Examples
///
/// ```
/// use ourio_hermes::tty_breadcrumb_key;
///
/// assert_eq!(tty_breadcrumb_key("/dev/pts/3").expect("valid device"), "tty-dev-pts-3");
/// assert!(tty_breadcrumb_key("").is_err());
/// ```
pub fn tty_breadcrumb_key(device: &str) -> Result<String, HermesRecoveryError> {
    if device.contains('\0') {
        return Err(HermesRecoveryError::InvalidTtyDevice {
            reason: "device name must not contain NUL bytes",
        });
    }
    let trimmed = device.trim_matches(is_python_space);
    if trimmed.is_empty() {
        return Err(HermesRecoveryError::InvalidTtyDevice {
            reason: "device name must not be empty",
        });
    }
    let body: String = trimmed
        .trim_matches('/')
        .chars()
        .take(MAX_TTY_KEY_BODY_CHARS)
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '-'
            }
        })
        .collect();
    Ok(format!("tty-{body}"))
}

/// White space as Python's `str.strip()` sees it: the Unicode `White_Space`
/// set plus the four ASCII information separators.
fn is_python_space(c: char) -> bool {
    c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c)
}

/// Validated Hermes profile name.
///
/// Follows Hermes's rule `^[a-z0-9][a-z0-9_-]{0,63}$`. The name `default`
/// stands for the Hermes home root, which holds no `profiles/default`
/// directory.
///
/// # Examples
///
/// ```
/// use ourio_hermes::ProfileName;
///
/// let work = ProfileName::new("work").expect("valid name");
/// assert_eq!(work.as_str(), "work");
/// assert!(!work.is_default());
/// assert!(ProfileName::default_profile().is_default());
/// assert!(ProfileName::new("Work").is_err());
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ProfileName(String);

impl ProfileName {
    /// Validates and constructs a [`ProfileName`].
    ///
    /// # Errors
    ///
    /// Returns [`HermesRecoveryError::InvalidProfileName`] when `raw` does not
    /// match `^[a-z0-9][a-z0-9_-]{0,63}$`.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_hermes::ProfileName;
    ///
    /// assert!(ProfileName::new("team_a-2").is_ok());
    /// assert!(ProfileName::new("-leading-dash").is_err());
    /// assert!(ProfileName::new("").is_err());
    /// ```
    pub fn new(raw: impl AsRef<str>) -> Result<Self, HermesRecoveryError> {
        let s = raw.as_ref();
        if s.is_empty() || s.len() > MAX_PROFILE_NAME_LEN {
            return Err(HermesRecoveryError::InvalidProfileName {
                reason: "profile name must be 1..=64 bytes",
            });
        }
        let lower_or_digit = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
        if !s.bytes().next().is_some_and(lower_or_digit) {
            return Err(HermesRecoveryError::InvalidProfileName {
                reason: "profile name must start with a lower-case letter or a digit",
            });
        }
        if !s
            .bytes()
            .all(|b| lower_or_digit(b) || matches!(b, b'_' | b'-'))
        {
            return Err(HermesRecoveryError::InvalidProfileName {
                reason: "profile name may contain only ASCII [a-z0-9_-]",
            });
        }
        Ok(Self(s.to_owned()))
    }

    /// Returns the profile of the Hermes home root, `default`.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_hermes::ProfileName;
    ///
    /// assert_eq!(ProfileName::default_profile().as_str(), "default");
    /// ```
    #[must_use]
    pub fn default_profile() -> Self {
        Self(DEFAULT_PROFILE.to_owned())
    }

    /// Returns the validated name as a string slice.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_hermes::ProfileName;
    ///
    /// assert_eq!(ProfileName::new("work").expect("valid name").as_str(), "work");
    /// ```
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Returns `true` for the profile of the Hermes home root.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_hermes::ProfileName;
    ///
    /// assert!(ProfileName::new("default").expect("valid name").is_default());
    /// assert!(!ProfileName::new("work").expect("valid name").is_default());
    /// ```
    #[must_use]
    pub fn is_default(&self) -> bool {
        self.0 == DEFAULT_PROFILE
    }
}

impl fmt::Display for ProfileName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Validates a directory that is passed on as one argv element.
///
/// The directory must be valid UTF-8, absolute, free of `..` components and
/// free of control characters. Shell metacharacters and spaces are allowed,
/// because no shell string is ever built from it; use
/// [`ValidatedCwd`](crate::ValidatedCwd) where a shell string is rendered.
///
/// # Errors
///
/// Returns [`HermesRecoveryError::InvalidCwd`] when a rule is broken.
///
/// # Examples
///
/// ```
/// use std::path::Path;
/// use ourio_hermes::validate_resume_directory;
///
/// assert!(validate_resume_directory(Path::new("/srv/test/my dir (old)")).is_ok());
/// assert!(validate_resume_directory(Path::new("/srv/test/../etc")).is_err());
/// assert!(validate_resume_directory(Path::new("relative")).is_err());
/// ```
pub fn validate_resume_directory(dir: &Path) -> Result<PathBuf, HermesRecoveryError> {
    let Some(s) = dir.to_str() else {
        return Err(HermesRecoveryError::InvalidCwd {
            reason: "directory must be valid UTF-8",
        });
    };
    if s.is_empty() {
        return Err(HermesRecoveryError::InvalidCwd {
            reason: "directory must not be empty",
        });
    }
    if !dir.is_absolute() {
        return Err(HermesRecoveryError::InvalidCwd {
            reason: "directory must be an absolute path",
        });
    }
    if s.chars().any(char::is_control) {
        return Err(HermesRecoveryError::InvalidCwd {
            reason: "directory must not contain control characters or NUL",
        });
    }
    if dir.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(HermesRecoveryError::InvalidCwd {
            reason: "directory must not contain '..' parent directory components",
        });
    }
    Ok(dir.to_path_buf())
}
