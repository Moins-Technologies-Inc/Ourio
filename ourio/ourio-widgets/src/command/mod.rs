//! Allowlisted external `argv` command validation and bounded execution.

mod exec;

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs;
use std::io::ErrorKind;
use std::os::unix::fs::PermissionsExt;
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use crate::error::{CommandRejectReason, WidgetError};
use crate::sanitize::is_bidi_control;

pub use exec::CommandRunner;

/// Default allowlisted program names for non-Ouro fallback execution.
pub const DEFAULT_ALLOWED_PROGRAMS: &[&str] = &[
    "playerctl",
    "wpctl",
    "bluetoothctl",
    "nmcli",
    "upower",
    "brightnessctl",
];

const FORBIDDEN_SHELL_WRAPPERS: &[&str] = &[
    "sh",
    "bash",
    "dash",
    "fish",
    "zsh",
    "ksh",
    "csh",
    "tcsh",
    "ash",
    "python",
    "python3",
    "perl",
    "ruby",
    "node",
    "env",
    "exec",
    "eval",
    "awk",
    "gawk",
    "mawk",
    "nawk",
    "xargs",
    "busybox",
    "find",
    "lua",
    "php",
    "pwsh",
    "nu",
    "tclsh",
    "expect",
    "deno",
    "bun",
    "nohup",
    "nice",
    "timeout",
    "setsid",
    "stdbuf",
    "strace",
    "gdb",
    "systemd-run",
    "run0",
    "bwrap",
    "unshare",
    "nsenter",
    "chroot",
    "sudo",
    "sudo-rs",
    "pkexec",
    "su",
    "doas",
    "script",
    "watch",
    "flock",
];

pub(super) fn is_forbidden_program_name(basename: &str) -> bool {
    let lower = basename.to_ascii_lowercase();
    if lower.starts_with("ld-linux")
        || lower.starts_with("ld-musl")
        || (lower.starts_with("ld-") && lower.contains(".so"))
    {
        return true;
    }
    if FORBIDDEN_SHELL_WRAPPERS.contains(&lower.as_str()) {
        return true;
    }
    let stem = lower.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.');
    !stem.is_empty() && FORBIDDEN_SHELL_WRAPPERS.contains(&stem)
}

fn check_canonical_not_forbidden(path: &Path) -> Result<PathBuf, WidgetError> {
    let canonical = fs::canonicalize(path).map_err(|source| WidgetError::Io {
        program: path.to_string_lossy().into_owned(),
        source,
    })?;
    let canonical_name =
        canonical
            .file_name()
            .and_then(OsStr::to_str)
            .ok_or(WidgetError::CommandRejected {
                reason: CommandRejectReason::EmptyProgram,
            })?;
    if is_forbidden_program_name(canonical_name) {
        return Err(WidgetError::CommandRejected {
            reason: CommandRejectReason::ShellWrapper,
        });
    }
    Ok(canonical)
}

pub(super) fn resolve_executable(
    program: &str,
    search_path: Option<&OsStr>,
) -> Result<PathBuf, WidgetError> {
    if program.starts_with('/') {
        return check_canonical_not_forbidden(Path::new(program));
    }

    if let Some(paths) = search_path {
        for dir in std::env::split_paths(paths) {
            let candidate = dir.join(program);
            if let Ok(meta) = fs::metadata(&candidate)
                && meta.is_file()
                && (meta.permissions().mode() & 0o111) != 0
            {
                return check_canonical_not_forbidden(&candidate);
            }
        }
    }

    Err(WidgetError::Io {
        program: program.to_owned(),
        source: std::io::Error::new(
            ErrorKind::NotFound,
            format!("executable '{program}' not found in PATH"),
        ),
    })
}

/// Allowlist of permitted non-Ouro command names or absolute executable paths.
///
/// # Examples
///
/// ```
/// use ourio_widgets::CommandAllowlist;
///
/// let list = CommandAllowlist::default();
/// assert!(list.contains("playerctl"));
/// assert!(!list.contains("sh"));
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandAllowlist {
    programs: BTreeSet<String>,
}

impl Default for CommandAllowlist {
    fn default() -> Self {
        Self::from_programs(DEFAULT_ALLOWED_PROGRAMS.iter().copied())
    }
}

impl CommandAllowlist {
    /// Creates an allowlist from an iterator of program names or absolute paths.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_widgets::CommandAllowlist;
    ///
    /// let list = CommandAllowlist::from_programs(["playerctl", "wpctl"]);
    /// assert!(list.contains("wpctl"));
    /// ```
    #[must_use]
    pub fn from_programs<I, S>(programs: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self {
            programs: programs.into_iter().map(Into::into).collect(),
        }
    }

    /// Adds a program name or absolute path to this allowlist.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_widgets::CommandAllowlist;
    ///
    /// let list = CommandAllowlist::default().with_allowed_program("/srv/test/bin/playerctl");
    /// assert!(list.contains("/srv/test/bin/playerctl"));
    /// ```
    #[must_use]
    pub fn with_allowed_program(mut self, program: impl Into<String>) -> Self {
        self.programs.insert(program.into());
        self
    }

    /// Returns `true` if `program` is explicitly present in this allowlist.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_widgets::CommandAllowlist;
    ///
    /// let list = CommandAllowlist::default();
    /// assert!(list.contains("nmcli"));
    /// ```
    #[must_use]
    pub fn contains(&self, program: &str) -> bool {
        self.programs.contains(program)
    }
}

/// Validated `argv` command ready for direct execution without a shell.
///
/// # Examples
///
/// ```
/// use ourio_widgets::{AllowedCommand, CommandAllowlist};
///
/// let allowlist = CommandAllowlist::default();
/// let cmd = AllowedCommand::new(&allowlist, "playerctl", ["status"])?;
/// assert_eq!(cmd.program(), "playerctl");
/// assert_eq!(cmd.args(), &["status".to_owned()]);
/// # Ok::<(), ourio_widgets::WidgetError>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AllowedCommand {
    program: String,
    args: Vec<String>,
}

impl AllowedCommand {
    /// Validates `program` and `args` against `allowlist` and security rules.
    ///
    /// Rejects empty program names, shell/interpreter/loader/privilege wrappers,
    /// relative paths, parent-directory traversals (`..`), control characters,
    /// BiDi controls, NUL bytes, and programs not present in `allowlist`.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_widgets::{AllowedCommand, CommandAllowlist, CommandRejectReason, WidgetError};
    ///
    /// let allowlist = CommandAllowlist::default();
    /// let err = AllowedCommand::new(&allowlist, "sh", ["-c", "true"]).unwrap_err();
    /// assert!(matches!(
    ///     err,
    ///     WidgetError::CommandRejected {
    ///         reason: CommandRejectReason::ShellWrapper
    ///     }
    /// ));
    /// ```
    pub fn new<I, S>(
        allowlist: &CommandAllowlist,
        program: impl Into<String>,
        args: I,
    ) -> Result<Self, WidgetError>
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self::new_internal(allowlist, program, args, false)
    }

    /// Crate-private constructor permitting ASCII Unit Separator (`\x1f`) in
    /// hardcoded internal `playerctl --format` arguments while still rejecting
    /// all other control characters and BiDi controls.
    pub(crate) fn new_with_unit_separator<I, S>(
        allowlist: &CommandAllowlist,
        program: impl Into<String>,
        args: I,
    ) -> Result<Self, WidgetError>
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self::new_internal(allowlist, program, args, true)
    }

    fn new_internal<I, S>(
        allowlist: &CommandAllowlist,
        program: impl Into<String>,
        args: I,
        allow_unit_sep: bool,
    ) -> Result<Self, WidgetError>
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let program = program.into();
        if program.is_empty() {
            return Err(WidgetError::CommandRejected {
                reason: CommandRejectReason::EmptyProgram,
            });
        }
        if program
            .chars()
            .any(|c| c.is_control() || is_bidi_control(c))
        {
            return Err(WidgetError::CommandRejected {
                reason: CommandRejectReason::ControlCharacter,
            });
        }
        if program.contains('/') {
            if !program.starts_with('/') {
                return Err(WidgetError::CommandRejected {
                    reason: CommandRejectReason::RelativePath,
                });
            }
            if Path::new(&program)
                .components()
                .any(|c| matches!(c, Component::ParentDir))
            {
                return Err(WidgetError::CommandRejected {
                    reason: CommandRejectReason::PathTraversal,
                });
            }
        }

        let basename = Path::new(&program)
            .file_name()
            .and_then(OsStr::to_str)
            .ok_or(WidgetError::CommandRejected {
                reason: CommandRejectReason::EmptyProgram,
            })?;
        if is_forbidden_program_name(basename) {
            return Err(WidgetError::CommandRejected {
                reason: CommandRejectReason::ShellWrapper,
            });
        }
        if program.starts_with('/')
            && let Ok(canonical) = fs::canonicalize(&program)
        {
            let canonical_name = canonical.file_name().and_then(OsStr::to_str).ok_or(
                WidgetError::CommandRejected {
                    reason: CommandRejectReason::EmptyProgram,
                },
            )?;
            if is_forbidden_program_name(canonical_name) {
                return Err(WidgetError::CommandRejected {
                    reason: CommandRejectReason::ShellWrapper,
                });
            }
        }

        if !allowlist.contains(&program) {
            return Err(WidgetError::CommandRejected {
                reason: CommandRejectReason::NotAllowlisted,
            });
        }

        let mut validated_args = Vec::new();
        for arg in args {
            let arg = arg.into();
            let invalid = arg.chars().any(|c| {
                is_bidi_control(c) || (c.is_control() && (!allow_unit_sep || c != '\x1f'))
            });
            if invalid {
                return Err(WidgetError::CommandRejected {
                    reason: CommandRejectReason::ArgControlCharacter,
                });
            }
            validated_args.push(arg);
        }

        Ok(Self {
            program,
            args: validated_args,
        })
    }

    /// Returns the validated program name or absolute path.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_widgets::{AllowedCommand, CommandAllowlist};
    ///
    /// let cmd = AllowedCommand::new(&CommandAllowlist::default(), "wpctl", ["status"])?;
    /// assert_eq!(cmd.program(), "wpctl");
    /// # Ok::<(), ourio_widgets::WidgetError>(())
    /// ```
    #[must_use]
    pub fn program(&self) -> &str {
        &self.program
    }

    /// Returns the validated argument vector.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_widgets::{AllowedCommand, CommandAllowlist};
    ///
    /// let cmd = AllowedCommand::new(&CommandAllowlist::default(), "wpctl", ["status"])?;
    /// assert_eq!(cmd.args(), &["status".to_owned()]);
    /// # Ok::<(), ourio_widgets::WidgetError>(())
    /// ```
    #[must_use]
    pub fn args(&self) -> &[String] {
        &self.args
    }
}

/// Resource limits applied to each fallback command execution.
///
/// # Examples
///
/// ```
/// use std::time::Duration;
/// use ourio_widgets::CommandLimits;
///
/// let limits = CommandLimits {
///     timeout: Duration::from_secs(2),
///     max_output_bytes: 8192,
/// };
/// assert_eq!(limits.max_output_bytes, 8192);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CommandLimits {
    /// Maximum wall-clock runtime before the child is killed and reaped.
    pub timeout: Duration,
    /// Maximum byte count accepted from stdout or stderr.
    pub max_output_bytes: usize,
}

impl Default for CommandLimits {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(5),
            max_output_bytes: 64 * 1024,
        }
    }
}

/// Captured output from a completed allowlisted command.
///
/// # Examples
///
/// ```
/// use ourio_widgets::CommandOutput;
///
/// let out = CommandOutput {
///     stdout: b"ok\n".to_vec(),
///     stderr: Vec::new(),
///     exit_code: 0,
/// };
/// assert_eq!(out.exit_code, 0);
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandOutput {
    /// Captured standard output bytes.
    pub stdout: Vec<u8>,
    /// Captured standard error bytes.
    pub stderr: Vec<u8>,
    /// Process exit code.
    pub exit_code: i32,
}
