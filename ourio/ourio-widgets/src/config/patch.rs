//! Partial configuration patches, tri-state clearable fields, and TOML
//! parse/render helpers for `[terminal.ourio.widgets]`.

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::config::{CustomWidgetConfig, WidgetSlotConfig, WidgetsConfig};
use crate::error::WidgetError;
use crate::sanitize::{redact_home_paths, sanitize_display_text};

const MAX_PARSE_ERROR_CHARS: usize = 256;

/// Tri-state patch field distinguishing omitted (`Unchanged`), explicitly
/// cleared (`Clear`), and explicitly set (`Set`) values.
///
/// In TOML patches, omitting a key deserializes to [`PatchField::Unchanged`],
/// setting an empty string (`key = ""`) deserializes to [`PatchField::Clear`],
/// and setting a non-empty string deserializes to [`PatchField::Set`].
///
/// # Examples
///
/// ```
/// use ourio_widgets::PatchField;
///
/// let field: PatchField<String> = PatchField::Clear;
/// assert!(!field.is_unchanged());
/// assert!(PatchField::<String>::Unchanged.is_unchanged());
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum PatchField<T> {
    /// Field was omitted from the patch; preserve the existing value.
    #[default]
    Unchanged,
    /// Field was explicitly cleared (reset to `None`).
    Clear,
    /// Field was explicitly set to a new value.
    Set(T),
}

impl<T> PatchField<T> {
    /// Returns `true` if this field was omitted from the patch.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_widgets::PatchField;
    ///
    /// assert!(PatchField::<String>::Unchanged.is_unchanged());
    /// assert!(!PatchField::Set("wpctl".to_owned()).is_unchanged());
    /// ```
    #[must_use]
    pub const fn is_unchanged(&self) -> bool {
        matches!(self, Self::Unchanged)
    }
}

impl Serialize for PatchField<String> {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        match self {
            Self::Unchanged => serializer.serialize_none(),
            Self::Clear => serializer.serialize_str(""),
            Self::Set(val) => serializer.serialize_str(val),
        }
    }
}

impl<'de> Deserialize<'de> for PatchField<String> {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let opt = Option::<String>::deserialize(deserializer)?;
        Ok(match opt {
            None => Self::Clear,
            Some(s) if s.is_empty() => Self::Clear,
            Some(s) => Self::Set(s),
        })
    }
}

fn apply_patch_field(target: &mut Option<String>, field: &PatchField<String>) {
    match field {
        PatchField::Unchanged => {}
        PatchField::Clear => *target = None,
        PatchField::Set(v) => *target = Some(v.clone()),
    }
}

/// Partial overlay for `[terminal.ourio.widgets.theme]`.
///
/// # Examples
///
/// ```
/// use ourio_widgets::WidgetThemeTokensPatch;
///
/// let patch = WidgetThemeTokensPatch {
///     accent: Some("widget.accent.custom".to_owned()),
///     ..WidgetThemeTokensPatch::default()
/// };
/// assert_eq!(patch.accent.as_deref(), Some("widget.accent.custom"));
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WidgetThemeTokensPatch {
    /// Optional override for `surface_bg`.
    pub surface_bg: Option<String>,
    /// Optional override for `surface_fg`.
    pub surface_fg: Option<String>,
    /// Optional override for `accent`.
    pub accent: Option<String>,
    /// Optional override for `warning`.
    pub warning: Option<String>,
    /// Optional override for `critical`.
    pub critical: Option<String>,
    /// Optional override for `muted`.
    pub muted: Option<String>,
    /// Optional override for `border`.
    pub border: Option<String>,
}

/// Partial overlay for `[terminal.ourio.widgets.commands]`.
///
/// # Examples
///
/// ```
/// use ourio_widgets::{CommandOverridesPatch, PatchField};
///
/// let patch = CommandOverridesPatch {
///     playerctl: PatchField::Clear,
///     timeout_ms: Some(2500),
///     ..CommandOverridesPatch::default()
/// };
/// assert_eq!(patch.playerctl, PatchField::Clear);
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommandOverridesPatch {
    /// Optional override or explicit clear for `playerctl`.
    #[serde(default, skip_serializing_if = "PatchField::is_unchanged")]
    pub playerctl: PatchField<String>,
    /// Optional override or explicit clear for `wpctl`.
    #[serde(default, skip_serializing_if = "PatchField::is_unchanged")]
    pub wpctl: PatchField<String>,
    /// Optional override or explicit clear for `bluetoothctl`.
    #[serde(default, skip_serializing_if = "PatchField::is_unchanged")]
    pub bluetoothctl: PatchField<String>,
    /// Optional override or explicit clear for `nmcli`.
    #[serde(default, skip_serializing_if = "PatchField::is_unchanged")]
    pub nmcli: PatchField<String>,
    /// Optional override or explicit clear for `upower`.
    #[serde(default, skip_serializing_if = "PatchField::is_unchanged")]
    pub upower: PatchField<String>,
    /// Optional override or explicit clear for `brightnessctl`.
    #[serde(default, skip_serializing_if = "PatchField::is_unchanged")]
    pub brightnessctl: PatchField<String>,
    /// Optional override for `extra_allowed_programs`.
    pub extra_allowed_programs: Option<Vec<String>>,
    /// Optional override for `timeout_ms`.
    pub timeout_ms: Option<u64>,
    /// Optional override for `max_output_bytes`.
    pub max_output_bytes: Option<usize>,
}

/// Partial overlay for `[terminal.ourio.widgets]` used by `explain` and `preview`.
///
/// # Examples
///
/// ```
/// use ourio_widgets::{WidgetsConfig, parse_widgets_patch_toml};
///
/// let patch = parse_widgets_patch_toml("[terminal.ourio.widgets]\nsidebar_visible = false\n")?;
/// let mut cfg = WidgetsConfig::default();
/// cfg.apply_patch(&patch);
/// assert!(!cfg.sidebar_visible);
/// # Ok::<(), ourio_widgets::WidgetError>(())
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WidgetsConfigPatch {
    /// Optional override for `enabled`.
    pub enabled: Option<bool>,
    /// Optional override for `sidebar_visible`.
    pub sidebar_visible: Option<bool>,
    /// Optional override for `status_bar_visible`.
    pub status_bar_visible: Option<bool>,
    /// Optional override for `max_custom_widgets`.
    pub max_custom_widgets: Option<usize>,
    /// Optional partial override for `theme`.
    pub theme: Option<WidgetThemeTokensPatch>,
    /// Optional replacement for `layout`.
    pub layout: Option<Vec<WidgetSlotConfig>>,
    /// Optional partial override for `commands`.
    pub commands: Option<CommandOverridesPatch>,
    /// Optional replacement for `custom_widgets`.
    pub custom_widgets: Option<Vec<CustomWidgetConfig>>,
}

impl WidgetsConfig {
    /// Applies a partial [`WidgetsConfigPatch`] on top of `self`.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_widgets::{WidgetsConfig, WidgetsConfigPatch};
    ///
    /// let mut cfg = WidgetsConfig::default();
    /// let patch = WidgetsConfigPatch {
    ///     status_bar_visible: Some(false),
    ///     ..WidgetsConfigPatch::default()
    /// };
    /// cfg.apply_patch(&patch);
    /// assert!(!cfg.status_bar_visible);
    /// ```
    pub fn apply_patch(&mut self, patch: &WidgetsConfigPatch) {
        if let Some(v) = patch.enabled {
            self.enabled = v;
        }
        if let Some(v) = patch.sidebar_visible {
            self.sidebar_visible = v;
        }
        if let Some(v) = patch.status_bar_visible {
            self.status_bar_visible = v;
        }
        if let Some(v) = patch.max_custom_widgets {
            self.max_custom_widgets = v;
        }
        if let Some(theme) = &patch.theme {
            if let Some(v) = &theme.surface_bg {
                self.theme.surface_bg = v.clone();
            }
            if let Some(v) = &theme.surface_fg {
                self.theme.surface_fg = v.clone();
            }
            if let Some(v) = &theme.accent {
                self.theme.accent = v.clone();
            }
            if let Some(v) = &theme.warning {
                self.theme.warning = v.clone();
            }
            if let Some(v) = &theme.critical {
                self.theme.critical = v.clone();
            }
            if let Some(v) = &theme.muted {
                self.theme.muted = v.clone();
            }
            if let Some(v) = &theme.border {
                self.theme.border = v.clone();
            }
        }
        if let Some(layout) = &patch.layout {
            self.layout = layout.clone();
        }
        if let Some(commands) = &patch.commands {
            apply_patch_field(&mut self.commands.playerctl, &commands.playerctl);
            apply_patch_field(&mut self.commands.wpctl, &commands.wpctl);
            apply_patch_field(&mut self.commands.bluetoothctl, &commands.bluetoothctl);
            apply_patch_field(&mut self.commands.nmcli, &commands.nmcli);
            apply_patch_field(&mut self.commands.upower, &commands.upower);
            apply_patch_field(&mut self.commands.brightnessctl, &commands.brightnessctl);
            if let Some(v) = &commands.extra_allowed_programs {
                self.commands.extra_allowed_programs = v.clone();
            }
            if let Some(v) = commands.timeout_ms {
                self.commands.timeout_ms = v;
            }
            if let Some(v) = commands.max_output_bytes {
                self.commands.max_output_bytes = v;
            }
        }
        if let Some(custom) = &patch.custom_widgets {
            self.custom_widgets = custom.clone();
        }
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct TerminalDocument<T> {
    #[serde(default)]
    terminal: TerminalSection<T>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct TerminalSection<T> {
    #[serde(default)]
    ourio: OurioSection<T>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct OurioSection<T> {
    #[serde(default)]
    widgets: T,
}

fn sanitize_parse_error(raw: &str) -> String {
    let redacted = redact_home_paths(raw);
    sanitize_display_text(&redacted, MAX_PARSE_ERROR_CHARS)
}

/// Strictly parses a `[terminal.ourio.widgets]` TOML document into [`WidgetsConfig`].
///
/// Rejects unknown keys via `deny_unknown_fields`.
///
/// # Errors
///
/// Returns [`WidgetError::ConfigParse`] with a sanitized and path-redacted error
/// message if the TOML syntax or schema is invalid.
///
/// # Examples
///
/// ```
/// use ourio_widgets::parse_widgets_toml;
///
/// let cfg = parse_widgets_toml("[terminal.ourio.widgets]\nsidebar_visible = false\n")?;
/// assert!(!cfg.sidebar_visible);
/// # Ok::<(), ourio_widgets::WidgetError>(())
/// ```
pub fn parse_widgets_toml(raw: &str) -> Result<WidgetsConfig, WidgetError> {
    let doc: TerminalDocument<WidgetsConfig> =
        toml::from_str(raw).map_err(|err| WidgetError::ConfigParse {
            message: sanitize_parse_error(err.message()),
        })?;
    Ok(doc.terminal.ourio.widgets)
}

/// Strictly parses a partial `[terminal.ourio.widgets]` TOML patch into [`WidgetsConfigPatch`].
///
/// # Errors
///
/// Returns [`WidgetError::ConfigParse`] with a sanitized and path-redacted error
/// message if the TOML syntax or schema is invalid.
///
/// # Examples
///
/// ```
/// use ourio_widgets::parse_widgets_patch_toml;
///
/// let patch = parse_widgets_patch_toml("[terminal.ourio.widgets]\nenabled = false\n")?;
/// assert_eq!(patch.enabled, Some(false));
/// # Ok::<(), ourio_widgets::WidgetError>(())
/// ```
pub fn parse_widgets_patch_toml(raw: &str) -> Result<WidgetsConfigPatch, WidgetError> {
    let doc: TerminalDocument<WidgetsConfigPatch> =
        toml::from_str(raw).map_err(|err| WidgetError::ConfigParse {
            message: sanitize_parse_error(err.message()),
        })?;
    Ok(doc.terminal.ourio.widgets)
}

/// Deterministically renders a [`WidgetsConfig`] as a `[terminal.ourio.widgets]` TOML document.
///
/// # Errors
///
/// Returns [`WidgetError::ConfigRender`] if TOML serialization fails.
///
/// # Examples
///
/// ```
/// use ourio_widgets::{WidgetsConfig, render_widgets_toml};
///
/// let rendered = render_widgets_toml(&WidgetsConfig::default())?;
/// assert!(rendered.contains("[terminal.ourio.widgets]"));
/// # Ok::<(), ourio_widgets::WidgetError>(())
/// ```
pub fn render_widgets_toml(cfg: &WidgetsConfig) -> Result<String, WidgetError> {
    let doc = TerminalDocument {
        terminal: TerminalSection {
            ourio: OurioSection {
                widgets: cfg.clone(),
            },
        },
    };
    toml::to_string_pretty(&doc).map_err(|err| WidgetError::ConfigRender {
        message: err.to_string(),
    })
}
