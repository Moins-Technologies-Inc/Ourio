//! Alt-screen detection and pane workload classification for clean resurrection
//! hygiene (`OUR-M4-2`).
//!
//! Distinguishes:
//! - [`PaneWorkloadKind::HermesAgent`] — Hermes Agent sessions
//! - [`PaneWorkloadKind::GenericAltScreenTui`] — Generic full-screen TUIs (`vim`,
//!   `nvim`, `htop`, `btop`, `less`, or any program holding the terminal alternate
//!   screen buffer)
//! - [`PaneWorkloadKind::NormalShell`] — Standard non-alt-screen shell panes

use std::fmt;
use std::ops::Deref;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Deserializer, Serialize};

use crate::banner::sanitize_banner_text;
use crate::error::HermesRecoveryError;

/// Maximum length in characters for a [`SanitizedProgram`] basename.
const MAX_PROGRAM_BASENAME_LEN: usize = 64;

/// Known executable basenames that identify a Hermes Agent pane.
const HERMES_BINARIES: &[&str] = &["hermes", "hermes-agent"];

/// Known executable basenames that operate as full-screen alt-screen TUIs.
const KNOWN_ALT_SCREEN_TUIS: &[&str] = &[
    "vim",
    "nvim",
    "vi",
    "view",
    "vimdiff",
    "htop",
    "btop",
    "top",
    "atop",
    "glances",
    "less",
    "more",
    "most",
    "man",
    "tmux",
    "screen",
    "lazygit",
    "lazydocker",
    "k9s",
    "ncdu",
    "mc",
    "ranger",
    "yazi",
    "lf",
    "nnn",
    "nano",
    "emacs",
    "hx",
    "helix",
    "kak",
    "tig",
    "alsamixer",
    "cmus",
    "mutt",
    "neomutt",
    "weechat",
    "irssi",
    "fzf",
];

/// Validated, terminal-safe executable basename for a generic alt-screen TUI.
///
/// Enforces basename validation on both construction and `serde::Deserialize`
/// (non-empty, `<= 64` chars, not `.`/`..`, no path separators, whitespace,
/// control characters, ANSI escapes, or Unicode Bidi controls).
///
/// # Examples
///
/// ```
/// use ourio_hermes::SanitizedProgram;
///
/// let prog = SanitizedProgram::new("htop").expect("valid program name");
/// assert_eq!(prog.as_str(), "htop");
/// assert!(SanitizedProgram::new("../evil").is_err());
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
#[serde(transparent)]
pub struct SanitizedProgram(String);

impl SanitizedProgram {
    /// Validates and constructs a [`SanitizedProgram`] from an already-clean
    /// executable basename.
    ///
    /// # Errors
    ///
    /// Returns [`HermesRecoveryError::InvalidBinary`] if `raw` is empty,
    /// longer than 64 characters, `.`/`..`, or contains path separators,
    /// whitespace, control characters, or ANSI/Bidi sequences.
    pub fn new(raw: impl AsRef<str>) -> Result<Self, HermesRecoveryError> {
        let s = raw.as_ref();
        if s.is_empty() || s.chars().count() > MAX_PROGRAM_BASENAME_LEN {
            return Err(HermesRecoveryError::InvalidBinary {
                reason: "program basename must be 1..=64 characters",
            });
        }
        if s == "." || s == ".." || s.contains('/') || s.contains('\\') {
            return Err(HermesRecoveryError::InvalidBinary {
                reason: "program basename must not contain path separators or traversal",
            });
        }
        if s.chars().any(|c| c.is_control() || c.is_whitespace()) {
            return Err(HermesRecoveryError::InvalidBinary {
                reason: "program basename must not contain control characters or whitespace",
            });
        }
        let Some(extracted) = extract_program_basename(s) else {
            return Err(HermesRecoveryError::InvalidBinary {
                reason: "program basename failed sanitization",
            });
        };
        if extracted != s {
            return Err(HermesRecoveryError::InvalidBinary {
                reason: "program basename contains unsafe escape or bidi sequences",
            });
        }
        Ok(Self(extracted))
    }

    /// Extracts and sanitizes a program basename from an arbitrary `argv[0]`
    /// path or name (for example `"/usr/bin/htop"` -> `Some("htop")`).
    #[must_use]
    pub fn from_argv0(raw: &str) -> Option<Self> {
        extract_program_basename(raw).map(Self)
    }

    /// Returns the sanitized program basename as a string slice.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl AsRef<str> for SanitizedProgram {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl Deref for SanitizedProgram {
    type Target = str;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl fmt::Display for SanitizedProgram {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for SanitizedProgram {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = String::deserialize(deserializer)?;
        Self::new(raw).map_err(serde::de::Error::custom)
    }
}

/// Classification of a terminal pane's foreground workload for resurrection hygiene.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum PaneWorkloadKind {
    /// Pane running Hermes Agent (requires argv session resurrection and
    /// `serialize_pane_viewport false`).
    HermesAgent,
    /// Pane running a generic alt-screen TUI such as `vim`, `htop`, `btop`, or
    /// `less` (requires `serialize_pane_viewport false` to avoid mangled replay).
    GenericAltScreenTui {
        /// Sanitized executable basename of the TUI program.
        program: SanitizedProgram,
    },
    /// Standard shell or line-oriented workload (viewport serialization allowed).
    NormalShell,
}

impl PaneWorkloadKind {
    /// Returns `true` when this workload must enforce `serialize_pane_viewport false`.
    #[must_use]
    pub const fn requires_viewport_suppression(&self) -> bool {
        matches!(self, Self::HermesAgent | Self::GenericAltScreenTui { .. })
    }

    /// Returns a stable static label suitable for structured telemetry and errors.
    #[must_use]
    pub const fn label(&self) -> &'static str {
        match self {
            Self::HermesAgent => "hermes_agent",
            Self::GenericAltScreenTui { .. } => "generic_alt_screen_tui",
            Self::NormalShell => "normal_shell",
        }
    }
}

/// Snapshot of a pane's foreground command, alt-screen state, and working directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaneObservation {
    /// Zellij pane identifier (e.g. `"terminal_1"` or `"1"`).
    pub pane_id: String,
    /// Foreground process argv vector (`argv[0]` is executable name or path).
    pub foreground_argv: Vec<String>,
    /// Whether the terminal alternate screen buffer (`?1049h`/`?1047h`/`?47h`) is active.
    pub alt_screen_active: bool,
    /// Observed working directory of the pane, if known.
    pub cwd: Option<PathBuf>,
}

impl PaneObservation {
    /// Constructs a new [`PaneObservation`].
    #[must_use]
    pub fn new(
        pane_id: impl Into<String>,
        foreground_argv: Vec<String>,
        alt_screen_active: bool,
        cwd: Option<PathBuf>,
    ) -> Self {
        Self {
            pane_id: pane_id.into(),
            foreground_argv,
            alt_screen_active,
            cwd,
        }
    }
}

/// Classifies terminal panes into [`PaneWorkloadKind`] for resurrection routing
/// and `serialize_pane_viewport` hygiene.
///
/// # Examples
///
/// ```
/// use ourio_hermes::{
///     AltScreenClassifier, PaneObservation, PaneWorkloadKind, SanitizedProgram,
/// };
///
/// let classifier = AltScreenClassifier::default();
/// let obs = PaneObservation::new(
///     "terminal_1",
///     vec!["/usr/bin/htop".to_owned()],
///     true,
///     None,
/// );
/// assert_eq!(
///     classifier.classify(&obs),
///     PaneWorkloadKind::GenericAltScreenTui {
///         program: SanitizedProgram::new("htop").expect("valid program"),
///     }
/// );
/// ```
#[derive(Debug, Clone, Default)]
pub struct AltScreenClassifier {
    extra_tui_programs: Vec<String>,
}

impl AltScreenClassifier {
    /// Adds a custom program basename treated as a generic alt-screen TUI.
    #[must_use]
    pub fn with_extra_tui_program(mut self, program: impl Into<String>) -> Self {
        let normalized = program.into().trim().to_ascii_lowercase();
        if !normalized.is_empty() {
            self.extra_tui_programs.push(normalized);
        }
        self
    }

    /// Classifies `obs` into [`PaneWorkloadKind`].
    #[must_use]
    pub fn classify(&self, obs: &PaneObservation) -> PaneWorkloadKind {
        let basename = obs
            .foreground_argv
            .first()
            .and_then(|arg0| SanitizedProgram::from_argv0(arg0));

        if let Some(ref prog) = basename {
            let lower = prog.as_str().to_ascii_lowercase();
            if HERMES_BINARIES.contains(&lower.as_str()) {
                return PaneWorkloadKind::HermesAgent;
            }
            if KNOWN_ALT_SCREEN_TUIS.contains(&lower.as_str())
                || self.extra_tui_programs.iter().any(|p| p == &lower)
            {
                return PaneWorkloadKind::GenericAltScreenTui {
                    program: prog.clone(),
                };
            }
        }

        if obs.alt_screen_active {
            let program =
                basename.unwrap_or_else(|| SanitizedProgram("alt-screen-tui".to_owned()));
            return PaneWorkloadKind::GenericAltScreenTui { program };
        }

        PaneWorkloadKind::NormalShell
    }
}

/// Internal O(1) streaming state machine for CSI `?` private mode parsing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum CsiPrivateParserState {
    #[default]
    Ground,
    Esc,
    CsiEntry,
    CsiPrivateParams {
        current: u16,
        has_digit: bool,
        matched_alt: bool,
    },
}

/// Streaming detector for terminal alternate screen buffer DECSET/DECRST escape
/// sequences (`\x1b[?1049h`/`l`, `\x1b[?1047h`/`l`, `\x1b[?47h`/`l`), including
/// `;`-separated compound private modes (for example `\x1b[?2004;1049h` and
/// `\x1b[?1049;2004l`), across arbitrary PTY read chunk boundaries.
///
/// # Examples
///
/// ```
/// use ourio_hermes::AltScreenTracker;
///
/// let mut tracker = AltScreenTracker::default();
/// assert!(!tracker.is_active());
/// assert!(tracker.feed(b"\x1b[?2004;1049h"));
/// assert!(!tracker.feed(b"\x1b[?1049;2004l"));
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AltScreenTracker {
    active: bool,
    state: CsiPrivateParserState,
}

impl AltScreenTracker {
    /// Returns whether the alternate screen buffer is currently active.
    #[must_use]
    pub const fn is_active(&self) -> bool {
        self.active
    }

    /// Feeds a chunk of PTY output bytes and returns the updated alt-screen state.
    pub fn feed(&mut self, chunk: &[u8]) -> bool {
        for &byte in chunk {
            self.step(byte);
        }
        self.active
    }

    fn step(&mut self, byte: u8) {
        if byte == b'\x1b' {
            self.state = CsiPrivateParserState::Esc;
            return;
        }

        match self.state {
            CsiPrivateParserState::Ground => {}
            CsiPrivateParserState::Esc => {
                if byte == b'[' {
                    self.state = CsiPrivateParserState::CsiEntry;
                } else {
                    self.state = CsiPrivateParserState::Ground;
                }
            }
            CsiPrivateParserState::CsiEntry => {
                if byte == b'?' {
                    self.state = CsiPrivateParserState::CsiPrivateParams {
                        current: 0,
                        has_digit: false,
                        matched_alt: false,
                    };
                } else {
                    self.state = CsiPrivateParserState::Ground;
                }
            }
            CsiPrivateParserState::CsiPrivateParams {
                current,
                has_digit,
                matched_alt,
            } => match byte {
                b'0'..=b'9' => {
                    let digit = u16::from(byte - b'0');
                    let next = current.saturating_mul(10).saturating_add(digit);
                    self.state = CsiPrivateParserState::CsiPrivateParams {
                        current: next,
                        has_digit: true,
                        matched_alt,
                    };
                }
                b';' => {
                    let next_matched =
                        matched_alt || (has_digit && is_alt_screen_mode(current));
                    self.state = CsiPrivateParserState::CsiPrivateParams {
                        current: 0,
                        has_digit: false,
                        matched_alt: next_matched,
                    };
                }
                b'h' => {
                    if matched_alt || (has_digit && is_alt_screen_mode(current)) {
                        self.active = true;
                    }
                    self.state = CsiPrivateParserState::Ground;
                }
                b'l' => {
                    if matched_alt || (has_digit && is_alt_screen_mode(current)) {
                        self.active = false;
                    }
                    self.state = CsiPrivateParserState::Ground;
                }
                _ => {
                    self.state = CsiPrivateParserState::Ground;
                }
            },
        }
    }
}

const fn is_alt_screen_mode(mode: u16) -> bool {
    matches!(mode, 47 | 1047 | 1049)
}

fn extract_program_basename(raw: &str) -> Option<String> {
    let stripped = sanitize_banner_text(raw, 256);
    let trimmed = stripped.trim();
    if trimmed.is_empty() {
        return None;
    }
    let name = Path::new(trimmed).file_name().and_then(|os| os.to_str())?;
    let clean: String = name
        .chars()
        .filter(|c| !c.is_control() && !c.is_whitespace() && !matches!(c, '/' | '\\'))
        .take(MAX_PROGRAM_BASENAME_LEN)
        .collect();
    if clean.is_empty() || clean == "." || clean == ".." {
        None
    } else {
        Some(clean)
    }
}
