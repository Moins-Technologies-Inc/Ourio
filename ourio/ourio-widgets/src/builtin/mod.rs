//! Built-in Ourio sidebar and status-bar widget render models (Spotify/MPRIS,
//! audio volume/sink switcher, Bluetooth device status & connect/disconnect,
//! network/VPN status, battery/power profile, and allowlisted custom widgets).

mod renderers;

use std::collections::BTreeMap;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::command::{AllowedCommand, CommandAllowlist, CommandLimits, CommandRunner};
use crate::config::{
    BUILTIN_WIDGET_IDS, CustomWidgetConfig, MAX_CUSTOM_OUTPUT_BYTES, MAX_CUSTOM_REFRESH_SECS,
    MAX_CUSTOM_TIMEOUT_MS, MAX_CUSTOM_WIDGET_ARGS, MAX_CUSTOM_WIDGETS_LIMIT,
    MIN_COMMAND_TIMEOUT_MS, MIN_CUSTOM_REFRESH_SECS, MIN_OUTPUT_BYTES, WidgetSlotConfig,
    WidgetSurface, WidgetsConfig,
};
use crate::error::{CommandRejectReason, WidgetError};
use crate::model::{CustomWidgetState, WidgetAction, WidgetKind, WidgetSnapshot};
use crate::policy::WidgetAccessPolicy;
use crate::sanitize::{
    DEFAULT_MAX_CUSTOM_TEXT_CHARS, DEFAULT_MAX_LABEL_CHARS, is_valid_widget_id,
    sanitize_display_text,
};

use self::renderers::{
    render_audio, render_battery, render_bluetooth, render_custom, render_media, render_network,
};

/// Audio output sink entry for the audio sink switcher widget.
///
/// # Examples
///
/// ```
/// use ourio_widgets::AudioSink;
///
/// let sink = AudioSink {
///     id: "42".to_owned(),
///     name: "USB DAC".to_owned(),
///     active: true,
/// };
/// assert!(sink.active);
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioSink {
    /// Stable sink identifier passed to [`WidgetAction::AudioSelectSink`].
    pub id: String,
    /// Human-readable sink name (sanitized before rendering).
    pub name: String,
    /// Whether this sink is currently the default output.
    pub active: bool,
}

/// VPN tunnel status displayed alongside network connectivity.
///
/// # Examples
///
/// ```
/// use ourio_widgets::VpnState;
///
/// let vpn = VpnState {
///     active: true,
///     name: Some("wg0".to_owned()),
///     protocol: Some("WireGuard".to_owned()),
/// };
/// assert!(vpn.active);
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VpnState {
    /// Whether a VPN tunnel is currently active.
    pub active: bool,
    /// Active VPN profile or interface name (sanitized before rendering).
    pub name: Option<String>,
    /// VPN protocol label (e.g. `WireGuard`, `OpenVPN`).
    pub protocol: Option<String>,
}

/// Active system power profile for the battery/power widget.
///
/// # Examples
///
/// ```
/// use ourio_widgets::PowerProfile;
///
/// assert_eq!(PowerProfile::PowerSaver.display_label(), "Power Saver");
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PowerProfile {
    /// Low-power / battery-saving profile.
    PowerSaver,
    /// Balanced default power profile.
    Balanced,
    /// High-performance power profile.
    Performance,
    /// Power profile could not be determined.
    Unknown,
}

impl PowerProfile {
    /// Returns a clean display label for this power profile.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_widgets::PowerProfile;
    ///
    /// assert_eq!(PowerProfile::Balanced.display_label(), "Balanced");
    /// ```
    #[must_use]
    pub const fn display_label(self) -> &'static str {
        match self {
            Self::PowerSaver => "Power Saver",
            Self::Balanced => "Balanced",
            Self::Performance => "Performance",
            Self::Unknown => "Unknown",
        }
    }
}

/// Optional enriched widget state complementing [`WidgetSnapshot`] for
/// sink switching, Wi-Fi SSID, VPN status, and power profiles.
///
/// # Examples
///
/// ```
/// use ourio_widgets::WidgetExtraState;
///
/// let extra = WidgetExtraState::default();
/// assert!(extra.audio_sinks.is_empty());
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WidgetExtraState {
    /// Available audio sinks for sink switching.
    pub audio_sinks: Vec<AudioSink>,
    /// Active Wi-Fi SSID, if connected to wireless LAN (sanitized before rendering).
    pub network_ssid: Option<String>,
    /// Active VPN tunnel state, if available.
    pub vpn: Option<VpnState>,
    /// Active system power profile, if available.
    pub power_profile: Option<PowerProfile>,
}

/// Visual severity hint mapped to semantic theme tokens.
///
/// # Examples
///
/// ```
/// use ourio_widgets::WidgetSeverity;
///
/// assert_ne!(WidgetSeverity::Warning, WidgetSeverity::Critical);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WidgetSeverity {
    /// Standard foreground presentation.
    Normal,
    /// Highlighted / active presentation.
    Accent,
    /// Warning state (e.g. low battery).
    Warning,
    /// Critical state (e.g. critical battery or error state).
    Critical,
    /// Muted / offline / disabled state.
    Muted,
}

/// Interactive control rendered inside a [`SidebarPanel`].
///
/// # Examples
///
/// ```
/// use ourio_widgets::{WidgetAction, WidgetControl};
///
/// let ctrl = WidgetControl {
///     id: "audio-mute".to_owned(),
///     label: "Toggle Mute".to_owned(),
///     action: WidgetAction::AudioToggleMute,
///     enabled: true,
///     requires_unlock: false,
/// };
/// assert!(ctrl.enabled);
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WidgetControl {
    /// Stable control identifier.
    pub id: String,
    /// Sanitized button/control label.
    pub label: String,
    /// Action dispatched when the control is activated.
    pub action: WidgetAction,
    /// Whether this control is enabled under the current [`WidgetAccessPolicy`].
    pub enabled: bool,
    /// Whether this control requires an unlocked desktop session.
    pub requires_unlock: bool,
}

/// Key/value detail row inside a [`SidebarPanel`].
///
/// # Examples
///
/// ```
/// use ourio_widgets::{PanelRow, WidgetSeverity};
///
/// let row = PanelRow {
///     label: "Volume".to_owned(),
///     value: "65%".to_owned(),
///     badge: None,
///     severity: WidgetSeverity::Normal,
/// };
/// assert_eq!(row.value, "65%");
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PanelRow {
    /// Row label.
    pub label: String,
    /// Sanitized row value.
    pub value: String,
    /// Optional short badge (e.g. `VPN`, `MUTED`, `82%`).
    pub badge: Option<String>,
    /// Visual severity hint.
    pub severity: WidgetSeverity,
}

/// Rendered sidebar panel model for a single built-in or custom widget.
///
/// # Examples
///
/// ```
/// use ourio_widgets::{SidebarPanel, WidgetKind};
///
/// let icon = "icon.battery";
/// let surface_fg = "widget.surface.fg";
/// let panel = SidebarPanel {
///     id: "battery".to_owned(),
///     kind: WidgetKind::Battery,
///     title: "Battery".to_owned(),
///     subtitle: None,
///     icon_token: icon.to_owned(),
///     theme_token: surface_fg.to_owned(),
///     rows: Vec::new(),
///     controls: Vec::new(),
/// };
/// assert_eq!(panel.id, "battery");
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SidebarPanel {
    /// Stable widget identifier.
    pub id: String,
    /// Widget domain.
    pub kind: WidgetKind,
    /// Sanitized panel heading.
    pub title: String,
    /// Optional sanitized subtitle.
    pub subtitle: Option<String>,
    /// Semantic icon token name.
    pub icon_token: String,
    /// Resolved semantic theme token name.
    pub theme_token: String,
    /// Structured status rows.
    pub rows: Vec<PanelRow>,
    /// Interactive controls gated by [`WidgetAccessPolicy`].
    pub controls: Vec<WidgetControl>,
}

/// Rendered status-bar slot model for a single built-in or custom widget.
///
/// # Examples
///
/// ```
/// use ourio_widgets::{StatusBarSlot, WidgetKind, WidgetSeverity};
///
/// let icon = "icon.battery";
/// let surface_fg = "widget.surface.fg";
/// let slot = StatusBarSlot {
///     id: "battery".to_owned(),
///     kind: WidgetKind::Battery,
///     label: "Bat".to_owned(),
///     icon_token: icon.to_owned(),
///     value: "80%".to_owned(),
///     badge: None,
///     severity: WidgetSeverity::Normal,
///     theme_token: surface_fg.to_owned(),
///     click_action: None,
///     interactive: false,
/// };
/// assert_eq!(slot.value, "80%");
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatusBarSlot {
    /// Stable widget identifier.
    pub id: String,
    /// Widget domain.
    pub kind: WidgetKind,
    /// Sanitized compact label.
    pub label: String,
    /// Semantic icon token name.
    pub icon_token: String,
    /// Sanitized compact value text.
    pub value: String,
    /// Optional short badge (e.g. `VPN`, `MUTED`).
    pub badge: Option<String>,
    /// Visual severity hint.
    pub severity: WidgetSeverity,
    /// Resolved semantic theme token name.
    pub theme_token: String,
    /// Optional primary click action (`None` whenever `!interactive`).
    pub click_action: Option<WidgetAction>,
    /// Whether the click action is enabled under the active [`WidgetAccessPolicy`].
    pub interactive: bool,
}

/// Combined rendered output for both sidebar panels and status-bar slots.
///
/// # Examples
///
/// ```
/// use ourio_widgets::RenderedWidgets;
///
/// let empty = RenderedWidgets::default();
/// assert!(empty.sidebar.is_empty());
/// assert!(empty.status_bar.is_empty());
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RenderedWidgets {
    /// Ordered sidebar panels.
    pub sidebar: Vec<SidebarPanel>,
    /// Ordered status-bar slots.
    pub status_bar: Vec<StatusBarSlot>,
}

/// Renders sidebar panels and status-bar slots deterministically according to
/// `config` layout, ordering, visibility, theme tokens, and `policy`.
///
/// Custom widgets are capped to `config.max_custom_widgets.min(MAX_CUSTOM_WIDGETS_LIMIT)`
/// and suppressed entirely when `policy` is [`WidgetAccessPolicy::Locked`].
///
/// # Examples
///
/// ```
/// use ourio_widgets::{
///     BackendKind, WidgetAccessPolicy, WidgetExtraState, WidgetSnapshot, WidgetsConfig,
///     render_widgets,
/// };
///
/// let snap = WidgetSnapshot::empty(BackendKind::CommandFallback);
/// let rendered = render_widgets(
///     &snap,
///     &WidgetExtraState::default(),
///     &WidgetsConfig::default(),
///     WidgetAccessPolicy::Unlocked,
/// );
/// assert_eq!(rendered.sidebar.len(), 5);
/// assert_eq!(rendered.status_bar.len(), 5);
/// ```
#[must_use]
pub fn render_widgets(
    snapshot: &WidgetSnapshot,
    extra: &WidgetExtraState,
    config: &WidgetsConfig,
    policy: WidgetAccessPolicy,
) -> RenderedWidgets {
    if !config.enabled {
        return RenderedWidgets::default();
    }

    let allow_custom = matches!(policy, WidgetAccessPolicy::Unlocked);
    let custom_cap = config.max_custom_widgets.min(MAX_CUSTOM_WIDGETS_LIMIT);

    let custom_defs: BTreeMap<&str, &CustomWidgetConfig> = if allow_custom {
        config
            .custom_widgets
            .iter()
            .take(custom_cap)
            .map(|c| (c.id.as_str(), c))
            .collect()
    } else {
        BTreeMap::new()
    };
    let custom_states: BTreeMap<&str, &CustomWidgetState> =
        snapshot.custom.iter().map(|c| (c.id.as_str(), c)).collect();

    let mut entries: Vec<WidgetSlotConfig> = config.layout.clone();
    if allow_custom {
        for custom in config.custom_widgets.iter().take(custom_cap) {
            if !entries.iter().any(|e| e.id == custom.id) {
                entries.push(WidgetSlotConfig {
                    id: custom.id.clone(),
                    visible: custom.visible,
                    surface: custom.surface,
                    order: custom.order,
                    theme_token: custom.theme_token.clone(),
                });
            }
        }
    }

    entries.sort_by(|a, b| a.order.cmp(&b.order).then_with(|| a.id.cmp(&b.id)));

    let mut sidebar = Vec::new();
    let mut status_bar = Vec::new();

    for entry in &entries {
        if !entry.visible || entry.surface == WidgetSurface::Hidden {
            continue;
        }
        let pair = match entry.id.as_str() {
            "spotify-media" => Some(render_media(
                snapshot.media.as_ref(),
                entry.theme_token.as_deref(),
                config,
                policy,
            )),
            "audio" => Some(render_audio(
                snapshot.audio.as_ref(),
                extra,
                entry.theme_token.as_deref(),
                config,
                policy,
            )),
            "bluetooth" => Some(render_bluetooth(
                snapshot.bluetooth.as_ref(),
                entry.theme_token.as_deref(),
                config,
                policy,
            )),
            "network" => Some(render_network(
                snapshot.network.as_ref(),
                extra,
                entry.theme_token.as_deref(),
                config,
                policy,
            )),
            "battery" => Some(render_battery(
                snapshot.battery.as_ref(),
                extra,
                entry.theme_token.as_deref(),
                config,
            )),
            other if allow_custom => custom_defs.get(other).map(|def| {
                render_custom(
                    def,
                    custom_states.get(other).copied(),
                    entry.theme_token.as_deref(),
                    config,
                    policy,
                )
            }),
            _ => None,
        };

        if let Some((panel, slot)) = pair {
            if config.sidebar_visible && entry.surface.includes_sidebar() {
                sidebar.push(panel);
            }
            if config.status_bar_visible && entry.surface.includes_status_bar() {
                status_bar.push(slot);
            }
        }
    }

    RenderedWidgets {
        sidebar,
        status_bar,
    }
}

/// Renders only the ordered sidebar panels.
///
/// # Examples
///
/// ```
/// use ourio_widgets::{
///     BackendKind, WidgetAccessPolicy, WidgetExtraState, WidgetSnapshot, WidgetsConfig,
///     render_sidebar_panels,
/// };
///
/// let panels = render_sidebar_panels(
///     &WidgetSnapshot::empty(BackendKind::CommandFallback),
///     &WidgetExtraState::default(),
///     &WidgetsConfig::default(),
///     WidgetAccessPolicy::Locked,
/// );
/// assert_eq!(panels.len(), 5);
/// ```
#[must_use]
pub fn render_sidebar_panels(
    snapshot: &WidgetSnapshot,
    extra: &WidgetExtraState,
    config: &WidgetsConfig,
    policy: WidgetAccessPolicy,
) -> Vec<SidebarPanel> {
    render_widgets(snapshot, extra, config, policy).sidebar
}

/// Renders only the ordered status-bar slots.
///
/// # Examples
///
/// ```
/// use ourio_widgets::{
///     BackendKind, WidgetAccessPolicy, WidgetExtraState, WidgetSnapshot, WidgetsConfig,
///     render_status_bar_slots,
/// };
///
/// let slots = render_status_bar_slots(
///     &WidgetSnapshot::empty(BackendKind::CommandFallback),
///     &WidgetExtraState::default(),
///     &WidgetsConfig::default(),
///     WidgetAccessPolicy::Locked,
/// );
/// assert_eq!(slots.len(), 5);
/// ```
#[must_use]
pub fn render_status_bar_slots(
    snapshot: &WidgetSnapshot,
    extra: &WidgetExtraState,
    config: &WidgetsConfig,
    policy: WidgetAccessPolicy,
) -> Vec<StatusBarSlot> {
    render_widgets(snapshot, extra, config, policy).status_bar
}

/// Executes a user-defined [`CustomWidgetConfig`] against `allowlist` under
/// `policy` with strict identifier/label/argument/refresh/timeout/output bounds
/// and sanitizes stdout into a [`CustomWidgetState`].
///
/// # Errors
///
/// Returns [`WidgetError::UnlockRequired`] when `policy` is
/// [`WidgetAccessPolicy::Locked`], [`WidgetError::CommandRejected`] if the
/// definition or program/args violate allowlist or safety bounds, or execution
/// errors ([`WidgetError::CommandTimedOut`], [`WidgetError::OutputTooLarge`],
/// [`WidgetError::CommandFailed`], [`WidgetError::Io`]).
///
/// # Examples
///
/// ```
/// use ourio_widgets::{
///     CommandAllowlist, CustomWidgetConfig, WidgetAccessPolicy, WidgetError, WidgetSurface,
///     execute_custom_widget,
/// };
///
/// let def = CustomWidgetConfig {
///     id: "bad".to_owned(),
///     label: "Bad".to_owned(),
///     program: "sh".to_owned(),
///     args: vec!["-c".to_owned(), "echo hi".to_owned()],
///     refresh_interval_secs: 10,
///     timeout_ms: 1000,
///     max_output_bytes: 512,
///     surface: WidgetSurface::StatusBar,
///     visible: true,
///     order: 90,
///     theme_token: None,
/// };
/// assert!(matches!(
///     execute_custom_widget(&def, &CommandAllowlist::default(), WidgetAccessPolicy::Locked),
///     Err(WidgetError::UnlockRequired { .. })
/// ));
/// ```
pub fn execute_custom_widget(
    def: &CustomWidgetConfig,
    allowlist: &CommandAllowlist,
    policy: WidgetAccessPolicy,
) -> Result<CustomWidgetState, WidgetError> {
    if matches!(policy, WidgetAccessPolicy::Locked) {
        return Err(WidgetError::UnlockRequired {
            widget: WidgetKind::Custom(def.id.clone()),
            action: "custom.execute",
        });
    }

    let clean_label = sanitize_display_text(&def.label, DEFAULT_MAX_LABEL_CHARS);
    if !is_valid_widget_id(&def.id)
        || BUILTIN_WIDGET_IDS.contains(&def.id.as_str())
        || clean_label.is_empty()
        || !(MIN_CUSTOM_REFRESH_SECS..=MAX_CUSTOM_REFRESH_SECS).contains(&def.refresh_interval_secs)
        || def.args.len() > MAX_CUSTOM_WIDGET_ARGS
        || !(MIN_COMMAND_TIMEOUT_MS..=MAX_CUSTOM_TIMEOUT_MS).contains(&def.timeout_ms)
        || !(MIN_OUTPUT_BYTES..=MAX_CUSTOM_OUTPUT_BYTES).contains(&def.max_output_bytes)
    {
        return Err(WidgetError::CommandRejected {
            reason: CommandRejectReason::InvalidOperand,
        });
    }

    let cmd = AllowedCommand::new(
        allowlist,
        def.program.as_str(),
        def.args.iter().map(String::as_str),
    )?;
    let runner = CommandRunner::new(CommandLimits {
        timeout: Duration::from_millis(def.timeout_ms),
        max_output_bytes: def.max_output_bytes,
    });

    tracing::debug!(widget_id = %def.id, "executing allowlisted custom widget");
    let output = runner.run(&cmd)?;
    let raw_text = String::from_utf8_lossy(&output.stdout);
    let clean_text = sanitize_display_text(&raw_text, DEFAULT_MAX_CUSTOM_TEXT_CHARS);

    Ok(CustomWidgetState {
        id: def.id.clone(),
        label: clean_label,
        payload: serde_json::json!({ "text": clean_text }),
    })
}
