//! Canonical key chord representation and Ourio/Zellij conflict detector.

mod conflicts;
mod presets;
mod zellij;

pub use conflicts::{
    BindingScope, ConflictKind, ConflictSeverity, HintKind, KeymapConflict, OurioBinding,
    ResolutionHint, detect_conflicts,
};
pub(crate) use zellij::{LeaderConfig, ZellijPreset};
pub use zellij::{ZellijKeybinds, ZellijMode};

use std::fmt;

/// Canonical set of keyboard modifiers.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ModifierSet {
    /// Control key (`Ctrl` / `Control`).
    pub ctrl: bool,
    /// Alt / Option key (`Alt` / `Option`).
    pub alt: bool,
    /// Shift key (`Shift`).
    pub shift: bool,
    /// Super / Meta / Command / Logo key (`Super` / `Meta` / `Cmd`).
    pub super_key: bool,
}

impl ModifierSet {
    /// Empty modifier set.
    pub const NONE: Self = Self {
        ctrl: false,
        alt: false,
        shift: false,
        super_key: false,
    };

    /// Return `true` when no modifiers are set.
    #[must_use]
    pub const fn is_empty(self) -> bool {
        !self.ctrl && !self.alt && !self.shift && !self.super_key
    }
}

/// Canonical normalized key code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum KeyCode {
    /// Single Unicode character (ASCII letters normalized to lowercase).
    Char(char),
    /// Enter / Return key.
    Enter,
    /// Tab key.
    Tab,
    /// Backspace key.
    Backspace,
    /// Escape key.
    Escape,
    /// Space bar.
    Space,
    /// Left arrow key.
    Left,
    /// Right arrow key.
    Right,
    /// Up arrow key.
    Up,
    /// Down arrow key.
    Down,
    /// Home key.
    Home,
    /// End key.
    End,
    /// Page Up key.
    PageUp,
    /// Page Down key.
    PageDown,
    /// Insert key.
    Insert,
    /// Delete key.
    Delete,
    /// Function key (`F1`..=`F24`).
    Function(u8),
}

impl KeyCode {
    fn format_display(self) -> String {
        match self {
            Self::Char(c) => c.to_ascii_uppercase().to_string(),
            Self::Enter => "Enter".into(),
            Self::Tab => "Tab".into(),
            Self::Backspace => "Backspace".into(),
            Self::Escape => "Escape".into(),
            Self::Space => "Space".into(),
            Self::Left => "Left".into(),
            Self::Right => "Right".into(),
            Self::Up => "Up".into(),
            Self::Down => "Down".into(),
            Self::Home => "Home".into(),
            Self::End => "End".into(),
            Self::PageUp => "PageUp".into(),
            Self::PageDown => "PageDown".into(),
            Self::Insert => "Insert".into(),
            Self::Delete => "Delete".into(),
            Self::Function(n) => format!("F{n}"),
        }
    }

    fn format_zellij(self) -> String {
        match self {
            Self::Char(c) => c.to_string(),
            Self::Escape => "Esc".into(),
            other => other.format_display(),
        }
    }
}

/// Error returned when parsing a key chord string.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum KeyParseError {
    /// Input string was empty or whitespace-only.
    #[error("empty key chord")]
    Empty,
    /// No primary key was found (only modifiers or trailing separator).
    #[error("key chord is missing a primary key")]
    MissingKey,
    /// More than one non-modifier key was specified.
    #[error("multiple primary keys in chord: {0}")]
    MultipleKeys(String),
    /// Unrecognized key or modifier token.
    #[error("unknown key or modifier token: {0}")]
    UnknownToken(String),
    /// Function key number outside `1..=24`.
    #[error("invalid function key: {0}")]
    InvalidFunctionKey(String),
}

/// Canonical normalized keyboard shortcut chord.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct KeyChord {
    /// Active modifier keys.
    pub modifiers: ModifierSet,
    /// Primary key.
    pub key: KeyCode,
}

impl KeyChord {
    /// Parse an Ourio/Rio key chord string (for example `"Ctrl+Shift+T"`, `"Super+1"`, `"Ctrl++"`).
    ///
    /// Modifiers are case-insensitive and order-independent. Single ASCII letters are normalized
    /// to lowercase; `Shift` must be specified explicitly in Ourio syntax. Literal `+` keys may be
    /// written as `"+"`, `"Ctrl++"`, or `"Ctrl+Plus"`.
    ///
    /// # Example
    ///
    /// ```
    /// use ourio_a11y_keymap::keymap::{KeyChord, KeyCode};
    ///
    /// let chord = KeyChord::parse_ourio("Ctrl++").expect("valid chord");
    /// assert_eq!(chord.key, KeyCode::Char('+'));
    /// assert_eq!(chord.to_string(), "Ctrl++");
    /// ```
    pub fn parse_ourio(input: &str) -> Result<Self, KeyParseError> {
        let trimmed = input.trim();
        if trimmed.is_empty() {
            return Err(KeyParseError::Empty);
        }
        if trimmed == "+" {
            return Ok(Self {
                modifiers: ModifierSet::NONE,
                key: KeyCode::Char('+'),
            });
        }

        let (prefix, trailing_plus_key) = if let Some(head) = trimmed.strip_suffix("++") {
            if head.trim().is_empty() {
                return Err(KeyParseError::UnknownToken(trimmed.to_owned()));
            }
            (head, true)
        } else if trimmed.ends_with('+') {
            return Err(KeyParseError::MissingKey);
        } else {
            (trimmed, false)
        };

        let mut tokens: Vec<&str> = Vec::new();
        for part in prefix.split('+') {
            let tok = part.trim();
            if tok.is_empty() {
                return Err(KeyParseError::UnknownToken(trimmed.to_owned()));
            }
            tokens.push(tok);
        }
        if trailing_plus_key {
            tokens.push("+");
        }

        parse_tokens(&tokens, false)
    }

    /// Parse a Zellij KDL key chord string (for example `"Ctrl t"`, `"Alt Left"`, `"Ctrl T"`, `" "`).
    ///
    /// Modifiers are case-insensitive and order-independent. An uppercase single ASCII letter
    /// (for example `"Ctrl T"`) implies `Shift` and normalizes the key to lowercase `'t'`.
    /// A single space `" "` parses as [`KeyCode::Space`].
    ///
    /// # Example
    ///
    /// ```
    /// use ourio_a11y_keymap::keymap::{KeyChord, KeyCode};
    ///
    /// let space = KeyChord::parse_zellij(" ").expect("valid space chord");
    /// assert_eq!(space.key, KeyCode::Space);
    /// ```
    pub fn parse_zellij(input: &str) -> Result<Self, KeyParseError> {
        if input == " " {
            return Ok(Self {
                modifiers: ModifierSet::NONE,
                key: KeyCode::Space,
            });
        }
        let trimmed = input.trim();
        if trimmed.is_empty() {
            return Err(KeyParseError::Empty);
        }
        let tokens: Vec<&str> = trimmed.split_whitespace().collect();
        parse_tokens(&tokens, true)
    }

    /// Format this chord in Zellij KDL syntax (for example `"Ctrl Shift t"`).
    #[must_use]
    pub fn to_zellij_string(self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if self.modifiers.ctrl {
            parts.push("Ctrl".into());
        }
        if self.modifiers.alt {
            parts.push("Alt".into());
        }
        if self.modifiers.shift {
            parts.push("Shift".into());
        }
        if self.modifiers.super_key {
            parts.push("Super".into());
        }
        parts.push(self.key.format_zellij());
        parts.join(" ")
    }
}

impl fmt::Display for KeyChord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut parts: Vec<String> = Vec::new();
        if self.modifiers.ctrl {
            parts.push("Ctrl".into());
        }
        if self.modifiers.alt {
            parts.push("Alt".into());
        }
        if self.modifiers.shift {
            parts.push("Shift".into());
        }
        if self.modifiers.super_key {
            parts.push("Super".into());
        }
        parts.push(self.key.format_display());
        write!(f, "{}", parts.join("+"))
    }
}

fn parse_tokens(tokens: &[&str], uppercase_implies_shift: bool) -> Result<KeyChord, KeyParseError> {
    if tokens.is_empty() {
        return Err(KeyParseError::Empty);
    }

    let mut modifiers = ModifierSet::NONE;
    let mut key: Option<KeyCode> = None;

    for &raw in tokens {
        let lower = raw.to_ascii_lowercase();
        match lower.as_str() {
            "ctrl" | "control" => {
                modifiers.ctrl = true;
                continue;
            }
            "alt" | "opt" | "option" => {
                modifiers.alt = true;
                continue;
            }
            "shift" => {
                modifiers.shift = true;
                continue;
            }
            "super" | "meta" | "cmd" | "command" | "win" | "logo" => {
                modifiers.super_key = true;
                continue;
            }
            _ => {}
        }

        let parsed = parse_key_token(raw, &lower, uppercase_implies_shift, &mut modifiers)?;
        if key.is_some() {
            return Err(KeyParseError::MultipleKeys(raw.to_owned()));
        }
        key = Some(parsed);
    }

    let Some(primary) = key else {
        return Err(KeyParseError::MissingKey);
    };

    Ok(KeyChord {
        modifiers,
        key: primary,
    })
}

fn parse_key_token(
    raw: &str,
    lower: &str,
    uppercase_implies_shift: bool,
    modifiers: &mut ModifierSet,
) -> Result<KeyCode, KeyParseError> {
    let named = match lower {
        "enter" | "return" => Some(KeyCode::Enter),
        "tab" => Some(KeyCode::Tab),
        "backspace" | "bs" => Some(KeyCode::Backspace),
        "esc" | "escape" => Some(KeyCode::Escape),
        "space" => Some(KeyCode::Space),
        "left" => Some(KeyCode::Left),
        "right" => Some(KeyCode::Right),
        "up" => Some(KeyCode::Up),
        "down" => Some(KeyCode::Down),
        "home" => Some(KeyCode::Home),
        "end" => Some(KeyCode::End),
        "pageup" | "pgup" => Some(KeyCode::PageUp),
        "pagedown" | "pgdn" => Some(KeyCode::PageDown),
        "insert" | "ins" => Some(KeyCode::Insert),
        "delete" | "del" => Some(KeyCode::Delete),
        "plus" => Some(KeyCode::Char('+')),
        _ => None,
    };
    if let Some(code) = named {
        return Ok(code);
    }

    if let Some(rest) = lower.strip_prefix('f')
        && !rest.is_empty()
        && rest.chars().all(|c| c.is_ascii_digit())
    {
        let num = rest
            .parse::<u8>()
            .map_err(|_| KeyParseError::InvalidFunctionKey(raw.to_owned()))?;
        if (1..=24).contains(&num) {
            return Ok(KeyCode::Function(num));
        }
        return Err(KeyParseError::InvalidFunctionKey(raw.to_owned()));
    }

    let mut chars = raw.chars();
    if let (Some(ch), None) = (chars.next(), chars.next()) {
        if uppercase_implies_shift && ch.is_ascii_uppercase() {
            modifiers.shift = true;
        }
        return Ok(KeyCode::Char(ch.to_ascii_lowercase()));
    }

    Err(KeyParseError::UnknownToken(raw.to_owned()))
}
