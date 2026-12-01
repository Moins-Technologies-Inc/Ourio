//! Structured resurrection status, sanitized failure diagnostic banner, and
//! one-click fresh-shell recovery actions (`OUR-M4-2`).

use std::fmt;
use std::ops::Deref;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::alt_screen::SanitizedProgram;
use crate::command::{SessionId, ValidatedBinary, ValidatedCwd};
use crate::error::HermesRecoveryError;

/// Maximum number of characters retained in a sanitized diagnostic detail string.
pub const MAX_BANNER_DETAIL_LEN: usize = 256;

/// Terminal-safe, length-bounded diagnostic text guaranteed to have passed
/// through [`sanitize_banner_text`] with [`MAX_BANNER_DETAIL_LEN`] on both
/// construction and `serde::Deserialize`.
///
/// # Examples
///
/// ```
/// use ourio_hermes::SanitizedBannerText;
///
/// let detail = SanitizedBannerText::from("\x1b[31mpane missing\x1b[0m\r\n");
/// assert_eq!(detail.as_str(), "pane missing");
/// assert_eq!(&*detail, "pane missing");
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(from = "String")]
pub struct SanitizedBannerText(String);

impl SanitizedBannerText {
    /// Sanitizes `raw` via [`sanitize_banner_text`] bounded to
    /// [`MAX_BANNER_DETAIL_LEN`] characters.
    #[must_use]
    pub fn new(raw: impl AsRef<str>) -> Self {
        Self(sanitize_banner_text(raw.as_ref(), MAX_BANNER_DETAIL_LEN))
    }

    /// Returns the sanitized diagnostic string slice.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Deref for SanitizedBannerText {
    type Target = str;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl AsRef<str> for SanitizedBannerText {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for SanitizedBannerText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<&str> for SanitizedBannerText {
    fn from(raw: &str) -> Self {
        Self::new(raw)
    }
}

impl From<String> for SanitizedBannerText {
    fn from(raw: String) -> Self {
        Self::new(raw)
    }
}

/// Visual severity of a [`RecoveryBanner`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BannerSeverity {
    /// Non-fatal degradation (for example missing/expired session ID).
    Warning,
    /// Hard resurrection failure (for example invalid CWD or command exit failure).
    Error,
}

/// Structured root cause for a degraded or failed pane resurrection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum RecoveryFailureReason {
    /// No Hermes session breadcrumb was found for the pane.
    MissingSessionId,
    /// The Hermes session breadcrumb exceeded its staleness threshold.
    ExpiredSessionId {
        /// Observed breadcrumb age in seconds.
        age_secs: u64,
        /// Configured maximum age in seconds.
        max_age_secs: u64,
    },
    /// The recorded session identifier failed strict format validation.
    InvalidSessionId {
        /// Sanitized validation failure detail.
        detail: SanitizedBannerText,
    },
    /// The pane or breadcrumb working directory is invalid or no longer exists.
    InvalidCwd {
        /// Sanitized CWD failure detail.
        detail: SanitizedBannerText,
    },
    /// The resurrection registrar or resumed command exited with a non-zero status.
    CommandExitFailure {
        /// Process exit code, or `None` if terminated by signal.
        exit_code: Option<i32>,
        /// Sanitized stderr or diagnostic excerpt.
        detail: SanitizedBannerText,
    },
    /// The resurrection registrar timed out before completing.
    TimedOut {
        /// Configured timeout in milliseconds.
        timeout_ms: u64,
    },
    /// The breadcrumb path was a symlink, non-regular file, or exceeded size limits.
    UnsafeBreadcrumbPath {
        /// Sanitized safety rejection detail.
        detail: SanitizedBannerText,
    },
    /// The breadcrumb JSON payload could not be parsed.
    MalformedBreadcrumb {
        /// Sanitized parse failure detail.
        detail: SanitizedBannerText,
    },
}

impl RecoveryFailureReason {
    /// Returns a stable machine-readable reason code for structured telemetry.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::MissingSessionId => "missing_session_id",
            Self::ExpiredSessionId { .. } => "expired_session_id",
            Self::InvalidSessionId { .. } => "invalid_session_id",
            Self::InvalidCwd { .. } => "invalid_cwd",
            Self::CommandExitFailure { .. } => "command_exit_failure",
            Self::TimedOut { .. } => "timed_out",
            Self::UnsafeBreadcrumbPath { .. } => "unsafe_breadcrumb_path",
            Self::MalformedBreadcrumb { .. } => "malformed_breadcrumb",
        }
    }

    /// Returns the default severity associated with this failure reason.
    #[must_use]
    pub const fn severity(&self) -> BannerSeverity {
        match self {
            Self::MissingSessionId | Self::ExpiredSessionId { .. } => {
                BannerSeverity::Warning
            }
            Self::InvalidSessionId { .. }
            | Self::InvalidCwd { .. }
            | Self::CommandExitFailure { .. }
            | Self::TimedOut { .. }
            | Self::UnsafeBreadcrumbPath { .. }
            | Self::MalformedBreadcrumb { .. } => BannerSeverity::Error,
        }
    }
}

/// User-triggerable recovery action presented on a [`RecoveryBanner`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum RecoveryAction {
    /// One-click recovery that clears any broken resurrection command and opens
    /// a clean interactive shell in a validated working directory.
    FreshShell {
        /// Validated shell binary name or absolute path.
        shell: ValidatedBinary,
        /// Validated absolute working directory.
        cwd: ValidatedCwd,
    },
    /// Secondary action to retry continuing the most recent Hermes session
    /// (`hermes -c`) in a validated working directory.
    RetryContinue {
        /// Validated absolute working directory.
        cwd: ValidatedCwd,
    },
    /// Dismiss the diagnostic banner without altering the pane.
    Dismiss,
}

impl RecoveryAction {
    /// Validates `shell` and `cwd` and constructs a [`RecoveryAction::FreshShell`].
    ///
    /// # Errors
    ///
    /// Returns [`HermesRecoveryError::InvalidBinary`] or
    /// [`HermesRecoveryError::InvalidCwd`] if validation fails.
    pub fn fresh_shell(
        shell: impl AsRef<str>,
        cwd: &Path,
    ) -> Result<Self, HermesRecoveryError> {
        let validated_shell = ValidatedBinary::new(shell.as_ref())?;
        let validated_cwd = ValidatedCwd::new(cwd)?;
        Ok(Self::FreshShell {
            shell: validated_shell,
            cwd: validated_cwd,
        })
    }

    /// Validates `cwd` and constructs a [`RecoveryAction::RetryContinue`].
    ///
    /// # Errors
    ///
    /// Returns [`HermesRecoveryError::InvalidCwd`] if `cwd` fails validation.
    pub fn retry_continue(cwd: &Path) -> Result<Self, HermesRecoveryError> {
        let validated_cwd = ValidatedCwd::new(cwd)?;
        Ok(Self::RetryContinue { cwd: validated_cwd })
    }

    /// Returns the exact argv vector to execute for this action (strictly
    /// argv-based, zero shell interpolation), or `None` for [`Self::Dismiss`].
    #[must_use]
    pub fn argv(&self) -> Option<Vec<String>> {
        match self {
            Self::FreshShell { shell, .. } => Some(vec![shell.as_str().to_owned()]),
            Self::RetryContinue { cwd } => Some(vec![
                "hermes".to_owned(),
                "-c".to_owned(),
                "--in".to_owned(),
                cwd.as_path().to_string_lossy().into_owned(),
            ]),
            Self::Dismiss => None,
        }
    }

    /// Returns a concise UI button label for this action.
    #[must_use]
    pub const fn label(&self) -> &'static str {
        match self {
            Self::FreshShell { .. } => "Fresh Shell",
            Self::RetryContinue { .. } => "Continue Latest Session",
            Self::Dismiss => "Dismiss",
        }
    }
}

/// Raw wire representation of [`RecoveryBanner`] validated on `serde::Deserialize`.
#[derive(Deserialize)]
struct RawRecoveryBanner {
    severity: BannerSeverity,
    title: String,
    summary: String,
    reason: RecoveryFailureReason,
    primary_action: RecoveryAction,
    secondary_actions: Vec<RecoveryAction>,
}

/// Structured, sanitized diagnostic banner surfaced when pane resurrection
/// degrades or fails, paired with a one-click [`RecoveryAction::FreshShell`].
///
/// All text fields are guaranteed sanitized and `primary_action` is guaranteed
/// to be [`RecoveryAction::FreshShell`] on both construction and
/// `serde::Deserialize`.
///
/// # Examples
///
/// ```
/// use std::path::Path;
/// use ourio_hermes::{RecoveryAction, RecoveryBanner, RecoveryFailureReason};
///
/// let action = RecoveryAction::fresh_shell("/bin/sh", Path::new("/srv/test"))
///     .expect("valid action");
/// let banner = RecoveryBanner::for_failure(
///     RecoveryFailureReason::MissingSessionId,
///     action,
///     None,
/// )
/// .expect("valid banner");
/// assert!(banner.render_plain_text().contains("Fresh Shell"));
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "RawRecoveryBanner")]
pub struct RecoveryBanner {
    severity: BannerSeverity,
    title: String,
    summary: String,
    reason: RecoveryFailureReason,
    primary_action: RecoveryAction,
    secondary_actions: Vec<RecoveryAction>,
}

impl TryFrom<RawRecoveryBanner> for RecoveryBanner {
    type Error = HermesRecoveryError;

    fn try_from(raw: RawRecoveryBanner) -> Result<Self, Self::Error> {
        if !matches!(raw.primary_action, RecoveryAction::FreshShell { .. }) {
            return Err(HermesRecoveryError::InvalidAction {
                reason: "RecoveryBanner primary_action must be RecoveryAction::FreshShell",
            });
        }
        Ok(Self {
            severity: raw.severity,
            title: sanitize_banner_text(&raw.title, MAX_BANNER_DETAIL_LEN),
            summary: sanitize_banner_text(&raw.summary, MAX_BANNER_DETAIL_LEN),
            reason: raw.reason,
            primary_action: raw.primary_action,
            secondary_actions: raw.secondary_actions,
        })
    }
}

impl RecoveryBanner {
    /// Builds a sanitized [`RecoveryBanner`] for `reason`, attaching
    /// `fresh_shell` as the primary one-click recovery action and optionally a
    /// `RetryContinue` secondary action when `retry_cwd` is provided.
    ///
    /// # Errors
    ///
    /// Returns [`HermesRecoveryError::InvalidAction`] if `fresh_shell` is not
    /// [`RecoveryAction::FreshShell`], or [`HermesRecoveryError::InvalidCwd`] if
    /// `retry_cwd` fails strict CWD validation.
    pub fn for_failure(
        reason: RecoveryFailureReason,
        fresh_shell: RecoveryAction,
        retry_cwd: Option<&Path>,
    ) -> Result<Self, HermesRecoveryError> {
        if !matches!(fresh_shell, RecoveryAction::FreshShell { .. }) {
            return Err(HermesRecoveryError::InvalidAction {
                reason: "RecoveryBanner primary_action must be RecoveryAction::FreshShell",
            });
        }
        let severity = reason.severity();
        let (raw_title, raw_summary) = describe_reason(&reason);
        let title = sanitize_banner_text(&raw_title, MAX_BANNER_DETAIL_LEN);
        let summary = sanitize_banner_text(&raw_summary, MAX_BANNER_DETAIL_LEN);
        let mut secondary_actions = Vec::new();
        if let Some(cwd) = retry_cwd {
            secondary_actions.push(RecoveryAction::retry_continue(cwd)?);
        }
        Ok(Self {
            severity,
            title,
            summary,
            reason,
            primary_action: fresh_shell,
            secondary_actions,
        })
    }

    /// Internal total constructor for callers that already hold validated
    /// [`ValidatedBinary`] and [`ValidatedCwd`] values.
    #[must_use]
    pub(crate) fn from_validated_failure(
        reason: RecoveryFailureReason,
        shell: ValidatedBinary,
        cwd: ValidatedCwd,
        retry_cwd: Option<ValidatedCwd>,
    ) -> Self {
        let severity = reason.severity();
        let (raw_title, raw_summary) = describe_reason(&reason);
        let title = sanitize_banner_text(&raw_title, MAX_BANNER_DETAIL_LEN);
        let summary = sanitize_banner_text(&raw_summary, MAX_BANNER_DETAIL_LEN);
        let mut secondary_actions = Vec::new();
        if let Some(retry) = retry_cwd {
            secondary_actions.push(RecoveryAction::RetryContinue { cwd: retry });
        }
        Self {
            severity,
            title,
            summary,
            reason,
            primary_action: RecoveryAction::FreshShell { shell, cwd },
            secondary_actions,
        }
    }

    /// Returns the visual severity level (`Warning` or `Error`).
    #[must_use]
    pub const fn severity(&self) -> BannerSeverity {
        self.severity
    }

    /// Returns the short, sanitized heading.
    #[must_use]
    pub fn title(&self) -> &str {
        &self.title
    }

    /// Returns the actionable, sanitized diagnostic summary.
    #[must_use]
    pub fn summary(&self) -> &str {
        &self.summary
    }

    /// Returns the structured, sanitized root cause.
    #[must_use]
    pub const fn reason(&self) -> &RecoveryFailureReason {
        &self.reason
    }

    /// Returns the primary one-click recovery action (always `FreshShell`).
    #[must_use]
    pub const fn primary_action(&self) -> &RecoveryAction {
        &self.primary_action
    }

    /// Returns optional secondary recovery actions.
    #[must_use]
    pub fn secondary_actions(&self) -> &[RecoveryAction] {
        &self.secondary_actions
    }

    /// Renders a terminal-safe plain-text banner containing no raw ANSI escape
    /// sequences or control characters.
    #[must_use]
    pub fn render_plain_text(&self) -> String {
        let tag = match self.severity {
            BannerSeverity::Warning => "WARN",
            BannerSeverity::Error => "ERROR",
        };
        let title = sanitize_banner_text(&self.title, MAX_BANNER_DETAIL_LEN);
        let summary = sanitize_banner_text(&self.summary, MAX_BANNER_DETAIL_LEN);
        let mut actions = vec![format!("[{}]", self.primary_action.label())];
        for sec in &self.secondary_actions {
            actions.push(format!("[{}]", sec.label()));
        }
        format!(
            "[{tag}] {title}: {summary} | Actions: {}",
            actions.join(" ")
        )
    }
}

/// Structured outcome status of a pane resurrection or recovery action.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ResurrectionStatus {
    /// Hermes Agent session resumed cleanly with an explicit validated session ID.
    Resumed {
        /// Validated Hermes session identifier.
        session_id: SessionId,
        /// Validated working directory.
        cwd: ValidatedCwd,
    },
    /// Hermes Agent continued the most recent session in `cwd`.
    Continued {
        /// Validated working directory.
        cwd: ValidatedCwd,
    },
    /// Generic alt-screen TUI resurrected with `serialize_pane_viewport false`.
    ViewportSuppressed {
        /// Sanitized TUI program name.
        program: SanitizedProgram,
        /// Optional validated working directory of the pane.
        cwd: Option<ValidatedCwd>,
    },
    /// Normal non-alt-screen shell pane restored with standard viewport policy.
    NormalShellRestored {
        /// Optional validated working directory of the pane.
        cwd: Option<ValidatedCwd>,
    },
    /// Resurrection degraded or failed; an actionable diagnostic banner is shown.
    Degraded {
        /// Structured root cause.
        reason: RecoveryFailureReason,
        /// Sanitized diagnostic banner with one-click fresh-shell recovery.
        banner: RecoveryBanner,
    },
    /// One-click fresh-shell recovery succeeded and replaced the broken command.
    FreshShellRecovered {
        /// Validated shell binary launched for recovery.
        shell: ValidatedBinary,
        /// Validated working directory for the fresh shell.
        cwd: ValidatedCwd,
    },
}

impl ResurrectionStatus {
    /// Returns `true` when the pane is in a degraded state requiring user action.
    #[must_use]
    pub const fn is_degraded(&self) -> bool {
        matches!(self, Self::Degraded { .. })
    }

    /// Returns the attached [`RecoveryBanner`] when degraded.
    #[must_use]
    pub const fn banner(&self) -> Option<&RecoveryBanner> {
        match self {
            Self::Degraded { banner, .. } => Some(banner),
            _ => None,
        }
    }
}

/// Strips ANSI CSI/OSC/DCS/APC/PM/SOS/nF escape sequences, C1 8-bit controls,
/// Unicode Bidi format controls, and control characters from untrusted
/// diagnostic text, collapses whitespace, and bounds the output to `max_chars`.
///
/// # Examples
///
/// ```
/// use ourio_hermes::sanitize_banner_text;
///
/// let clean = sanitize_banner_text("\x1b[31mboom\x1b[0m\r\n", 64);
/// assert_eq!(clean, "boom");
/// ```
#[must_use]
pub fn sanitize_banner_text(raw: &str, max_chars: usize) -> String {
    let stripped = strip_ansi_sequences(raw);
    let mut out = String::with_capacity(stripped.len().min(max_chars));
    let mut prev_space = true;
    let mut count = 0usize;
    let mut truncated = false;

    for ch in stripped.chars() {
        let mapped = if matches!(ch, '\n' | '\r' | '\t') {
            Some(' ')
        } else if ch.is_control() || is_bidi_control(ch) {
            None
        } else {
            Some(ch)
        };

        let Some(c) = mapped else {
            continue;
        };
        if c == ' ' {
            if prev_space {
                continue;
            }
            prev_space = true;
        } else {
            prev_space = false;
        }

        if count >= max_chars {
            truncated = true;
            break;
        }
        out.push(c);
        count = count.saturating_add(1);
    }

    let trimmed = out.trim_end().to_owned();
    if truncated && max_chars >= 3 {
        let keep = max_chars.saturating_sub(3);
        let prefix: String = trimmed.chars().take(keep).collect();
        format!("{}...", prefix.trim_end())
    } else {
        trimmed
    }
}

const fn is_bidi_control(ch: char) -> bool {
    matches!(
        ch,
        '\u{202a}'..='\u{202e}'
            | '\u{2066}'..='\u{2069}'
            | '\u{200e}'
            | '\u{200f}'
            | '\u{061c}'
    )
}

fn consume_csi_body(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) {
    for c in chars.by_ref() {
        if ('@'..='~').contains(&c) {
            break;
        }
    }
}

fn consume_string_until_st_or_bel(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) {
    while let Some(c) = chars.next() {
        if c == '\x07' || c == '\u{009c}' {
            break;
        }
        if c == '\x1b' && chars.peek() == Some(&'\\') {
            let _ = chars.next();
            break;
        }
    }
}

fn strip_ansi_sequences(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        if is_bidi_control(ch) {
            continue;
        }
        match ch {
            // C1 8-bit CSI
            '\u{009b}' => {
                consume_csi_body(&mut chars);
            }
            // C1 8-bit DCS / SOS / OSC / PM / APC
            '\u{0090}' | '\u{0098}' | '\u{009d}' | '\u{009e}' | '\u{009f}' => {
                consume_string_until_st_or_bel(&mut chars);
            }
            '\x1b' => match chars.peek().copied() {
                Some('[') => {
                    let _ = chars.next();
                    consume_csi_body(&mut chars);
                }
                Some(']' | 'P' | '_' | '^' | 'X') => {
                    let _ = chars.next();
                    consume_string_until_st_or_bel(&mut chars);
                }
                // nF intermediate sequence: (0x20..=0x2F)+ followed by 0x30..=0x7E
                Some(' '..='/') => {
                    while let Some(' '..='/') = chars.peek().copied() {
                        let _ = chars.next();
                    }
                    if let Some('0'..='~') = chars.peek().copied() {
                        let _ = chars.next();
                    }
                }
                Some(_) => {
                    let _ = chars.next();
                }
                None => {}
            },
            other => out.push(other),
        }
    }
    out
}

fn describe_reason(reason: &RecoveryFailureReason) -> (String, String) {
    match reason {
        RecoveryFailureReason::MissingSessionId => (
            "Hermes session not found".to_owned(),
            "No Hermes session breadcrumb exists for this pane; start a fresh shell or continue the latest session."
                .to_owned(),
        ),
        RecoveryFailureReason::ExpiredSessionId {
            age_secs,
            max_age_secs,
        } => (
            "Hermes session expired".to_owned(),
            format!(
                "Recorded session breadcrumb is {age_secs}s old (limit {max_age_secs}s); start a fresh shell or continue the latest session."
            ),
        ),
        RecoveryFailureReason::InvalidSessionId { detail } => (
            "Invalid Hermes session ID".to_owned(),
            format!("Session identifier rejected: {detail}"),
        ),
        RecoveryFailureReason::InvalidCwd { detail } => (
            "Invalid working directory".to_owned(),
            format!("Pane working directory cannot be restored: {detail}"),
        ),
        RecoveryFailureReason::CommandExitFailure { exit_code, detail } => {
            let code_label = exit_code
                .map(|c| format!("exit code {c}"))
                .unwrap_or_else(|| "terminated by signal".to_owned());
            let summary = if detail.is_empty() {
                format!("Resurrection command failed ({code_label}).")
            } else {
                format!("Resurrection command failed ({code_label}): {detail}")
            };
            ("Hermes resurrection failed".to_owned(), summary)
        }
        RecoveryFailureReason::TimedOut { timeout_ms } => (
            "Resurrection timed out".to_owned(),
            format!("Zellij resurrection registration timed out after {timeout_ms}ms."),
        ),
        RecoveryFailureReason::UnsafeBreadcrumbPath { detail } => (
            "Unsafe breadcrumb rejected".to_owned(),
            format!("Refused unsafe session breadcrumb: {detail}"),
        ),
        RecoveryFailureReason::MalformedBreadcrumb { detail } => (
            "Malformed session breadcrumb".to_owned(),
            format!("Session breadcrumb could not be parsed: {detail}"),
        ),
    }
}
