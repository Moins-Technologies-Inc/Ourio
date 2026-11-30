//! Zellij 0.46.1 input modes and default keybinding table.

use super::KeyChord;
use super::presets::{DEFAULT_PRESET_KDL, UNLOCK_FIRST_PRESET_KDL};
use crate::kdl_parser::{KdlError, apply_preset_kdl};
use std::collections::BTreeMap;

/// Built-in Zellij `0.46.1` keybind preset.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ZellijPreset {
    Default,
    UnlockFirst,
}

/// Parameterized leader keys for a Zellij `keybinds` block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LeaderConfig {
    pub(crate) primary: String,
    pub(crate) secondary: String,
    pub(crate) unlock: String,
}

impl Default for LeaderConfig {
    fn default() -> Self {
        Self {
            primary: "Ctrl".into(),
            secondary: "Alt".into(),
            unlock: "Ctrl g".into(),
        }
    }
}

impl LeaderConfig {
    /// Parse `primary`, `secondary`, and `unlock` properties from a KDL `keybinds` node.
    ///
    /// Falls back to default leaders if any leader is empty or any two leaders are equal,
    /// matching Zellij `0.46.1`.
    pub(crate) fn from_props(props: &[(String, String)]) -> Self {
        let mut cfg = Self::default();
        for (k, v) in props {
            let trimmed = v.trim();
            if k.eq_ignore_ascii_case("primary") {
                cfg.primary = trimmed.to_owned();
            } else if k.eq_ignore_ascii_case("secondary") {
                cfg.secondary = trimmed.to_owned();
            } else if k.eq_ignore_ascii_case("unlock") {
                cfg.unlock = trimmed.to_owned();
            }
        }
        if cfg.primary.is_empty()
            || cfg.secondary.is_empty()
            || cfg.unlock.is_empty()
            || cfg.primary.eq_ignore_ascii_case(&cfg.secondary)
            || cfg.primary.eq_ignore_ascii_case(&cfg.unlock)
            || cfg.secondary.eq_ignore_ascii_case(&cfg.unlock)
        {
            return Self::default();
        }
        cfg
    }

    pub(crate) fn expand(&self, raw: &str) -> String {
        raw.replace("{primary}", &self.primary)
            .replace("{secondary}", &self.secondary)
            .replace("{unlock}", &self.unlock)
    }
}

/// Zellij input mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ZellijMode {
    /// Default normal mode.
    Normal,
    /// Locked mode (most bindings disabled so terminal apps receive input).
    Locked,
    /// Pane management mode.
    Pane,
    /// Tab management mode.
    Tab,
    /// Pane resize mode.
    Resize,
    /// Pane move mode.
    Move,
    /// Search mode.
    Search,
    /// Session management mode.
    Session,
    /// Scrollback navigation mode.
    Scroll,
    /// Enter-search input mode.
    EnterSearch,
    /// Tmux compatibility prefix mode.
    Tmux,
    /// Rename tab mode.
    RenameTab,
    /// Rename pane mode.
    RenamePane,
    /// Rename session mode.
    RenameSession,
    /// Prompt mode.
    Prompt,
}

impl ZellijMode {
    /// All concrete Zellij modes in deterministic order.
    pub const ALL: [Self; 15] = [
        Self::Normal,
        Self::Locked,
        Self::Pane,
        Self::Tab,
        Self::Resize,
        Self::Move,
        Self::Search,
        Self::Session,
        Self::Scroll,
        Self::EnterSearch,
        Self::Tmux,
        Self::RenameTab,
        Self::RenamePane,
        Self::RenameSession,
        Self::Prompt,
    ];

    /// Parse a Zellij KDL mode name (case-insensitive).
    #[must_use]
    pub fn from_kdl_name(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "normal" => Some(Self::Normal),
            "locked" => Some(Self::Locked),
            "pane" => Some(Self::Pane),
            "tab" => Some(Self::Tab),
            "resize" => Some(Self::Resize),
            "move" => Some(Self::Move),
            "search" => Some(Self::Search),
            "session" => Some(Self::Session),
            "scroll" => Some(Self::Scroll),
            "entersearch" => Some(Self::EnterSearch),
            "tmux" => Some(Self::Tmux),
            "renametab" => Some(Self::RenameTab),
            "renamepane" => Some(Self::RenamePane),
            "renamesession" => Some(Self::RenameSession),
            "prompt" => Some(Self::Prompt),
            _ => None,
        }
    }

    /// Canonical lowercase KDL mode name.
    #[must_use]
    pub const fn as_kdl_name(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Locked => "locked",
            Self::Pane => "pane",
            Self::Tab => "tab",
            Self::Resize => "resize",
            Self::Move => "move",
            Self::Search => "search",
            Self::Session => "session",
            Self::Scroll => "scroll",
            Self::EnterSearch => "entersearch",
            Self::Tmux => "tmux",
            Self::RenameTab => "renametab",
            Self::RenamePane => "renamepane",
            Self::RenameSession => "renamesession",
            Self::Prompt => "prompt",
        }
    }
}

/// Resolved set of Zellij keybindings per mode.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ZellijKeybinds {
    /// Active bindings indexed by `(mode, chord)` -> action description.
    pub bindings: BTreeMap<(ZellijMode, KeyChord), String>,
}

impl ZellijKeybinds {
    /// Construct an empty keybind table.
    #[must_use]
    pub fn empty() -> Self {
        Self::default()
    }

    /// Construct a keybind table pre-populated with stock Zellij `0.46.1` default keybindings.
    ///
    /// # Example
    ///
    /// ```
    /// use ourio_a11y_keymap::keymap::{KeyChord, ZellijKeybinds, ZellijMode};
    ///
    /// let defaults = ZellijKeybinds::with_defaults();
    /// let ctrl_b = KeyChord::parse_zellij("Ctrl b").expect("valid");
    /// assert_eq!(defaults.get(ZellijMode::Normal, ctrl_b), Some("SwitchToMode \"Tmux\""));
    /// ```
    #[must_use]
    pub fn with_defaults() -> Self {
        Self::from_preset(ZellijPreset::Default, &LeaderConfig::default()).unwrap_or_default()
    }

    /// Construct a keybind table pre-populated with the stock Zellij `0.46.1` `unlock-first` preset.
    ///
    /// # Example
    ///
    /// ```
    /// use ourio_a11y_keymap::keymap::{KeyChord, ZellijKeybinds, ZellijMode};
    ///
    /// let unlock_first = ZellijKeybinds::with_unlock_first();
    /// let ctrl_g = KeyChord::parse_zellij("Ctrl g").expect("valid");
    /// assert_eq!(unlock_first.get(ZellijMode::Locked, ctrl_g), Some("SwitchToMode \"Normal\""));
    /// ```
    #[must_use]
    pub fn with_unlock_first() -> Self {
        Self::from_preset(ZellijPreset::UnlockFirst, &LeaderConfig::default()).unwrap_or_default()
    }

    pub(crate) fn from_preset(
        preset: ZellijPreset,
        leaders: &LeaderConfig,
    ) -> Result<Self, KdlError> {
        let mut table = Self::empty();
        let kdl = match preset {
            ZellijPreset::Default => DEFAULT_PRESET_KDL,
            ZellijPreset::UnlockFirst => UNLOCK_FIRST_PRESET_KDL,
        };
        apply_preset_kdl(kdl, leaders, &mut table)?;
        Ok(table)
    }

    /// Look up the bound Zellij action for `(mode, chord)`.
    #[must_use]
    pub fn get(&self, mode: ZellijMode, chord: KeyChord) -> Option<&str> {
        self.bindings.get(&(mode, chord)).map(String::as_str)
    }
}
