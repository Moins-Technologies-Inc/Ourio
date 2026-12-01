//! Configurable widget layout, ordering, visibility, theme token binding,
//! non-Ouro command overrides, and custom widget definitions under
//! `[terminal.ourio.widgets]`.

mod patch;

use std::time::Duration;

use serde::{Deserialize, Deserializer, Serialize};

use crate::backend::FallbackPrograms;
use crate::command::{AllowedCommand, CommandAllowlist, CommandLimits, CommandRunner};
use crate::error::{CommandRejectReason, WidgetError};

pub use patch::{
    CommandOverridesPatch, PatchField, WidgetThemeTokensPatch, WidgetsConfigPatch,
    parse_widgets_patch_toml, parse_widgets_toml, render_widgets_toml,
};

/// Canonical identifiers for the built-in Ourio widgets.
pub const BUILTIN_WIDGET_IDS: &[&str] =
    &["spotify-media", "audio", "bluetooth", "network", "battery"];

/// Minimum allowed command timeout in milliseconds.
pub const MIN_COMMAND_TIMEOUT_MS: u64 = 100;
/// Maximum allowed fallback command timeout in milliseconds.
pub const MAX_COMMAND_TIMEOUT_MS: u64 = 30_000;
/// Minimum allowed output byte cap.
pub const MIN_OUTPUT_BYTES: usize = 64;
/// Maximum allowed fallback command output byte cap (1 MiB).
pub const MAX_FALLBACK_OUTPUT_BYTES: usize = 1024 * 1024;
/// Maximum allowed custom widget count.
pub const MAX_CUSTOM_WIDGETS_LIMIT: usize = 16;
/// Maximum allowed arguments per custom widget command.
pub const MAX_CUSTOM_WIDGET_ARGS: usize = 16;
/// Minimum allowed custom widget refresh interval in seconds.
pub const MIN_CUSTOM_REFRESH_SECS: u64 = 1;
/// Maximum allowed custom widget refresh interval in seconds.
pub const MAX_CUSTOM_REFRESH_SECS: u64 = 3600;
/// Maximum allowed custom widget timeout in milliseconds.
pub const MAX_CUSTOM_TIMEOUT_MS: u64 = 10_000;
/// Maximum allowed custom widget output byte cap (16 KiB).
pub const MAX_CUSTOM_OUTPUT_BYTES: usize = 16 * 1024;

fn deserialize_clearable_option_string<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
where
    D: Deserializer<'de>,
{
    let opt = Option::<String>::deserialize(deserializer)?;
    Ok(opt.filter(|s| !s.is_empty()))
}

/// Target UI surface(s) where a widget may be rendered.
///
/// # Examples
///
/// ```
/// use ourio_widgets::WidgetSurface;
///
/// assert!(WidgetSurface::Both.includes_sidebar());
/// assert!(WidgetSurface::Both.includes_status_bar());
/// assert!(!WidgetSurface::Hidden.includes_sidebar());
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WidgetSurface {
    /// Render in the Ourio sidebar only.
    Sidebar,
    /// Render in the Ourio status bar only.
    StatusBar,
    /// Render in both sidebar and status bar.
    Both,
    /// Suppress rendering on both surfaces.
    Hidden,
}

impl WidgetSurface {
    /// Returns `true` if this surface includes the sidebar.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_widgets::WidgetSurface;
    ///
    /// assert!(WidgetSurface::Sidebar.includes_sidebar());
    /// assert!(!WidgetSurface::StatusBar.includes_sidebar());
    /// ```
    #[must_use]
    pub const fn includes_sidebar(self) -> bool {
        matches!(self, Self::Sidebar | Self::Both)
    }

    /// Returns `true` if this surface includes the status bar.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_widgets::WidgetSurface;
    ///
    /// assert!(WidgetSurface::StatusBar.includes_status_bar());
    /// assert!(!WidgetSurface::Sidebar.includes_status_bar());
    /// ```
    #[must_use]
    pub const fn includes_status_bar(self) -> bool {
        matches!(self, Self::StatusBar | Self::Both)
    }
}

/// Layout, ordering, visibility, and optional theme token override for one widget.
///
/// # Examples
///
/// ```
/// use ourio_widgets::{WidgetSlotConfig, WidgetSurface};
///
/// let slot = WidgetSlotConfig {
///     id: "audio".to_owned(),
///     visible: true,
///     surface: WidgetSurface::Both,
///     order: 20,
///     theme_token: None,
/// };
/// assert_eq!(slot.id, "audio");
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WidgetSlotConfig {
    /// Stable widget identifier (built-in or custom widget ID).
    pub id: String,
    /// Whether this widget is currently visible.
    #[serde(default = "default_true")]
    pub visible: bool,
    /// Surface(s) where this widget is rendered.
    #[serde(default = "default_surface_both")]
    pub surface: WidgetSurface,
    /// Deterministic ascending sort order (ties break by widget ID).
    #[serde(default)]
    pub order: u16,
    /// Optional per-widget semantic theme token override (`""` clears to `None`).
    #[serde(default, deserialize_with = "deserialize_clearable_option_string")]
    pub theme_token: Option<String>,
}

/// Semantic theme token bindings for widget surfaces and severity states.
///
/// # Examples
///
/// ```
/// use ourio_widgets::WidgetThemeTokens;
///
/// let tokens = WidgetThemeTokens::default();
/// assert_eq!(tokens.accent, "widget.accent");
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct WidgetThemeTokens {
    /// Background token for widget cards and status-bar pills.
    pub surface_bg: String,
    /// Primary foreground text token.
    pub surface_fg: String,
    /// Accent token for active playback, VPN, or highlighted controls.
    pub accent: String,
    /// Warning token (e.g. low battery).
    pub warning: String,
    /// Critical token (e.g. critical battery or error state).
    pub critical: String,
    /// Muted token for disabled/disconnected/offline items.
    pub muted: String,
    /// Border token for panel dividers.
    pub border: String,
}

impl Default for WidgetThemeTokens {
    fn default() -> Self {
        Self {
            surface_bg: "widget.surface.bg".to_owned(),
            surface_fg: "widget.surface.fg".to_owned(),
            accent: "widget.accent".to_owned(),
            warning: "widget.warning".to_owned(),
            critical: "widget.critical".to_owned(),
            muted: "widget.muted".to_owned(),
            border: "widget.border".to_owned(),
        }
    }
}

/// Non-Ouro fallback command executable overrides and execution limits.
///
/// # Examples
///
/// ```
/// use ourio_widgets::CommandOverrides;
///
/// let overrides = CommandOverrides::default();
/// assert_eq!(overrides.timeout_ms, 5000);
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CommandOverrides {
    /// Override executable name or absolute path for `playerctl`.
    pub playerctl: Option<String>,
    /// Override executable name or absolute path for `wpctl`.
    pub wpctl: Option<String>,
    /// Override executable name or absolute path for `bluetoothctl`.
    pub bluetoothctl: Option<String>,
    /// Override executable name or absolute path for `nmcli`.
    pub nmcli: Option<String>,
    /// Override executable name or absolute path for `upower`.
    pub upower: Option<String>,
    /// Override executable name or absolute path for `brightnessctl`.
    pub brightnessctl: Option<String>,
    /// Additional allowlisted executable names or absolute paths for custom widgets.
    pub extra_allowed_programs: Vec<String>,
    /// Monotonic command timeout in milliseconds.
    pub timeout_ms: u64,
    /// Maximum stdout/stderr byte cap per command invocation.
    pub max_output_bytes: usize,
}

impl Default for CommandOverrides {
    fn default() -> Self {
        Self {
            playerctl: None,
            wpctl: None,
            bluetoothctl: None,
            nmcli: None,
            upower: None,
            brightnessctl: None,
            extra_allowed_programs: Vec::new(),
            timeout_ms: 5000,
            max_output_bytes: 64 * 1024,
        }
    }
}

impl CommandOverrides {
    /// Validates and builds the effective [`CommandAllowlist`], [`CommandRunner`],
    /// and [`FallbackPrograms`] for non-Ouro command fallback execution.
    ///
    /// # Errors
    ///
    /// Returns [`WidgetError::CommandRejected`] if `timeout_ms` or `max_output_bytes`
    /// are out of bounds, or if any overridden program or extra allowlisted program
    /// violates command security rules (shell wrappers, relative paths, `..`,
    /// control characters).
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_widgets::CommandOverrides;
    ///
    /// let (allowlist, runner, programs) = CommandOverrides::default().to_fallback_components()?;
    /// assert!(allowlist.contains("playerctl"));
    /// assert_eq!(programs.wpctl, "wpctl");
    /// assert_eq!(runner.limits().timeout.as_millis(), 5000);
    /// # Ok::<(), ourio_widgets::WidgetError>(())
    /// ```
    pub fn to_fallback_components(
        &self,
    ) -> Result<(CommandAllowlist, CommandRunner, FallbackPrograms), WidgetError> {
        if !(MIN_COMMAND_TIMEOUT_MS..=MAX_COMMAND_TIMEOUT_MS).contains(&self.timeout_ms)
            || !(MIN_OUTPUT_BYTES..=MAX_FALLBACK_OUTPUT_BYTES).contains(&self.max_output_bytes)
        {
            return Err(WidgetError::CommandRejected {
                reason: CommandRejectReason::InvalidOperand,
            });
        }

        let mut programs = FallbackPrograms::default();
        let mut allowlist = CommandAllowlist::default();

        let overrides = [
            (&self.playerctl, &mut programs.playerctl),
            (&self.wpctl, &mut programs.wpctl),
            (&self.bluetoothctl, &mut programs.bluetoothctl),
            (&self.nmcli, &mut programs.nmcli),
            (&self.upower, &mut programs.upower),
            (&self.brightnessctl, &mut programs.brightnessctl),
        ];

        for (opt, target) in overrides {
            if let Some(prog) = opt {
                let probe_list = CommandAllowlist::from_programs([prog.as_str()]);
                let _ =
                    AllowedCommand::new(&probe_list, prog.as_str(), std::iter::empty::<&str>())?;
                allowlist = allowlist.with_allowed_program(prog.clone());
                *target = prog.clone();
            }
        }

        for extra in &self.extra_allowed_programs {
            let probe_list = CommandAllowlist::from_programs([extra.as_str()]);
            let _ = AllowedCommand::new(&probe_list, extra.as_str(), std::iter::empty::<&str>())?;
            allowlist = allowlist.with_allowed_program(extra.clone());
        }

        let runner = CommandRunner::new(CommandLimits {
            timeout: Duration::from_millis(self.timeout_ms),
            max_output_bytes: self.max_output_bytes,
        });

        Ok((allowlist, runner, programs))
    }

    /// Builds a dedicated [`CommandAllowlist`] for custom widgets containing ONLY
    /// explicitly validated entries from `extra_allowed_programs`.
    ///
    /// # Errors
    ///
    /// Returns [`WidgetError::CommandRejected`] if any entry in `extra_allowed_programs`
    /// violates command security rules.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_widgets::CommandOverrides;
    ///
    /// let list = CommandOverrides::default().to_custom_allowlist()?;
    /// assert!(!list.contains("nmcli"));
    /// # Ok::<(), ourio_widgets::WidgetError>(())
    /// ```
    pub fn to_custom_allowlist(&self) -> Result<CommandAllowlist, WidgetError> {
        let mut allowlist = CommandAllowlist::from_programs(std::iter::empty::<&str>());
        for extra in &self.extra_allowed_programs {
            let probe_list = CommandAllowlist::from_programs([extra.as_str()]);
            let _ = AllowedCommand::new(&probe_list, extra.as_str(), std::iter::empty::<&str>())?;
            allowlist = allowlist.with_allowed_program(extra.clone());
        }
        Ok(allowlist)
    }
}

/// User-defined allowlisted custom command widget specification.
///
/// # Examples
///
/// ```
/// use ourio_widgets::{CustomWidgetConfig, WidgetSurface};
///
/// let custom = CustomWidgetConfig {
///     id: "cpu-temp".to_owned(),
///     label: "CPU".to_owned(),
///     program: "/usr/bin/pactl".to_owned(),
///     args: vec!["info".to_owned()],
///     refresh_interval_secs: 15,
///     timeout_ms: 1500,
///     max_output_bytes: 1024,
///     surface: WidgetSurface::StatusBar,
///     visible: true,
///     order: 70,
///     theme_token: None,
/// };
/// assert_eq!(custom.id, "cpu-temp");
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CustomWidgetConfig {
    /// Stable custom widget identifier (must not collide with built-in IDs).
    pub id: String,
    /// Display label (sanitized before rendering).
    pub label: String,
    /// Allowlisted executable name or absolute path (no shell wrappers).
    pub program: String,
    /// Direct `argv` arguments passed without a shell.
    #[serde(default)]
    pub args: Vec<String>,
    /// Refresh cadence in seconds (`1..=3600`).
    #[serde(default = "default_custom_refresh_secs")]
    pub refresh_interval_secs: u64,
    /// Monotonic timeout in milliseconds (`100..=10_000`).
    #[serde(default = "default_custom_timeout_ms")]
    pub timeout_ms: u64,
    /// Maximum stdout/stderr byte cap (`64..=16_384`).
    #[serde(default = "default_custom_max_output_bytes")]
    pub max_output_bytes: usize,
    /// Surface(s) where this custom widget is rendered.
    #[serde(default = "default_surface_both")]
    pub surface: WidgetSurface,
    /// Whether this custom widget is visible.
    #[serde(default = "default_true")]
    pub visible: bool,
    /// Deterministic ascending sort order.
    #[serde(default = "default_custom_order")]
    pub order: u16,
    /// Optional semantic theme token override (`""` clears to `None`).
    #[serde(default, deserialize_with = "deserialize_clearable_option_string")]
    pub theme_token: Option<String>,
}

/// Complete `[terminal.ourio.widgets]` configuration model.
///
/// # Examples
///
/// ```
/// use ourio_widgets::WidgetsConfig;
///
/// let cfg = WidgetsConfig::default();
/// assert!(cfg.enabled);
/// assert_eq!(cfg.layout.len(), 5);
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct WidgetsConfig {
    /// Master enable toggle for Ourio widgets.
    pub enabled: bool,
    /// Whether the sidebar widget surface is visible.
    pub sidebar_visible: bool,
    /// Whether the status-bar widget surface is visible.
    pub status_bar_visible: bool,
    /// Maximum number of custom command widgets allowed (`0..=16`).
    pub max_custom_widgets: usize,
    /// Semantic theme token bindings.
    pub theme: WidgetThemeTokens,
    /// Ordered layout and visibility definitions for built-in and custom widgets.
    pub layout: Vec<WidgetSlotConfig>,
    /// Non-Ouro fallback command overrides and limits.
    pub commands: CommandOverrides,
    /// User-defined allowlisted custom command widgets.
    pub custom_widgets: Vec<CustomWidgetConfig>,
}

impl Default for WidgetsConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            sidebar_visible: true,
            status_bar_visible: true,
            max_custom_widgets: 4,
            theme: WidgetThemeTokens::default(),
            layout: vec![
                WidgetSlotConfig {
                    id: "spotify-media".to_owned(),
                    visible: true,
                    surface: WidgetSurface::Both,
                    order: 10,
                    theme_token: None,
                },
                WidgetSlotConfig {
                    id: "audio".to_owned(),
                    visible: true,
                    surface: WidgetSurface::Both,
                    order: 20,
                    theme_token: None,
                },
                WidgetSlotConfig {
                    id: "bluetooth".to_owned(),
                    visible: true,
                    surface: WidgetSurface::Both,
                    order: 30,
                    theme_token: None,
                },
                WidgetSlotConfig {
                    id: "network".to_owned(),
                    visible: true,
                    surface: WidgetSurface::Both,
                    order: 40,
                    theme_token: None,
                },
                WidgetSlotConfig {
                    id: "battery".to_owned(),
                    visible: true,
                    surface: WidgetSurface::Both,
                    order: 50,
                    theme_token: None,
                },
            ],
            commands: CommandOverrides::default(),
            custom_widgets: Vec::new(),
        }
    }
}

const fn default_true() -> bool {
    true
}

const fn default_surface_both() -> WidgetSurface {
    WidgetSurface::Both
}

const fn default_custom_refresh_secs() -> u64 {
    30
}

const fn default_custom_timeout_ms() -> u64 {
    2000
}

const fn default_custom_max_output_bytes() -> usize {
    4096
}

const fn default_custom_order() -> u16 {
    100
}
