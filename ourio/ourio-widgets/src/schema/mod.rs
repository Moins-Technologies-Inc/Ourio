//! Management schema (`Terminal > Ourio > Widgets`), strict validation,
//! multi-layer `explain`, and non-mutating `preview` helpers.

mod explain;
mod validate;

use serde::{Deserialize, Serialize};

use crate::config::WidgetsConfig;

pub use explain::{
    ConfigLayerKind, WidgetConfigLayer, WidgetLayerContribution, WidgetPreviewResult,
    WidgetSettingChange, WidgetSettingExplanation, explain_widget_setting, preview_widgets_config,
    resolve_widget_layers,
};
pub use validate::validate_widgets_config;

/// Canonical settings breadcrumb aligned with `ourio-settings-adapter`.
pub const WIDGETS_BREADCRUMB: &str = "Terminal > Ourio > Widgets";

/// Schema metadata descriptor for a single widget setting.
///
/// # Examples
///
/// ```
/// use ourio_widgets::widget_descriptor_for;
///
/// let desc = widget_descriptor_for("terminal.ourio.widgets.enabled");
/// assert!(desc.is_some());
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WidgetSettingDescriptor {
    /// Canonical setting key path (`terminal.ourio.widgets.*`).
    pub key: String,
    /// Settings UI breadcrumb (`Terminal > Ourio > Widgets`).
    pub breadcrumb: String,
    /// Human-readable value type description.
    pub value_type: String,
    /// Canonical string representation of the built-in default value.
    pub default_value: String,
    /// Concise setting description.
    pub description: String,
    /// Whether changing this setting requires restarting the widget host.
    pub requires_restart: bool,
}

/// Complete management schema for `Terminal > Ourio > Widgets`.
///
/// # Examples
///
/// ```
/// use ourio_widgets::{WIDGETS_BREADCRUMB, widget_schema};
///
/// let schema = widget_schema();
/// assert_eq!(schema.breadcrumb, WIDGETS_BREADCRUMB);
/// assert!(!schema.settings.is_empty());
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WidgetSchema {
    /// Settings UI breadcrumb.
    pub breadcrumb: String,
    /// Ordered setting descriptors.
    pub settings: Vec<WidgetSettingDescriptor>,
}

fn descriptor(
    key: &str,
    value_type: &str,
    default_value: &str,
    description: &str,
    requires_restart: bool,
) -> WidgetSettingDescriptor {
    WidgetSettingDescriptor {
        key: key.to_owned(),
        breadcrumb: WIDGETS_BREADCRUMB.to_owned(),
        value_type: value_type.to_owned(),
        default_value: default_value.to_owned(),
        description: description.to_owned(),
        requires_restart,
    }
}

/// Returns the complete management schema for `Terminal > Ourio > Widgets`.
///
/// # Examples
///
/// ```
/// use ourio_widgets::widget_schema;
///
/// let schema = widget_schema();
/// assert!(schema.settings.iter().any(|s| s.key == "terminal.ourio.widgets.enabled"));
/// ```
#[must_use]
pub fn widget_schema() -> WidgetSchema {
    let default_layout_json =
        serde_json::to_string(&WidgetsConfig::default().layout).unwrap_or_else(|_| "[]".to_owned());
    WidgetSchema {
        breadcrumb: WIDGETS_BREADCRUMB.to_owned(),
        settings: vec![
            descriptor(
                "terminal.ourio.widgets.enabled",
                "bool",
                "true",
                "Master enable toggle for Ourio sidebar and status-bar widgets.",
                false,
            ),
            descriptor(
                "terminal.ourio.widgets.sidebar_visible",
                "bool",
                "true",
                "Show or hide the Ourio sidebar widget panel surface.",
                false,
            ),
            descriptor(
                "terminal.ourio.widgets.status_bar_visible",
                "bool",
                "true",
                "Show or hide the Ourio status-bar widget slots.",
                false,
            ),
            descriptor(
                "terminal.ourio.widgets.max_custom_widgets",
                "integer(0..=16)",
                "4",
                "Maximum number of allowlisted custom command widgets.",
                false,
            ),
            descriptor(
                "terminal.ourio.widgets.theme.surface_bg",
                "theme-token",
                "widget.surface.bg",
                "Semantic background token for widget surfaces.",
                false,
            ),
            descriptor(
                "terminal.ourio.widgets.theme.surface_fg",
                "theme-token",
                "widget.surface.fg",
                "Semantic foreground text token for widget surfaces.",
                false,
            ),
            descriptor(
                "terminal.ourio.widgets.theme.accent",
                "theme-token",
                "widget.accent",
                "Semantic accent token for active playback, VPN, and controls.",
                false,
            ),
            descriptor(
                "terminal.ourio.widgets.theme.warning",
                "theme-token",
                "widget.warning",
                "Semantic warning token for low battery or degraded status.",
                false,
            ),
            descriptor(
                "terminal.ourio.widgets.theme.critical",
                "theme-token",
                "widget.critical",
                "Semantic critical token for critical battery or errors.",
                false,
            ),
            descriptor(
                "terminal.ourio.widgets.theme.muted",
                "theme-token",
                "widget.muted",
                "Semantic muted token for offline or disabled items.",
                false,
            ),
            descriptor(
                "terminal.ourio.widgets.theme.border",
                "theme-token",
                "widget.border",
                "Semantic border token for widget panels.",
                false,
            ),
            descriptor(
                "terminal.ourio.widgets.commands.playerctl",
                "optional-executable",
                "null",
                "Optional non-Ouro override executable for MPRIS media control.",
                true,
            ),
            descriptor(
                "terminal.ourio.widgets.commands.wpctl",
                "optional-executable",
                "null",
                "Optional non-Ouro override executable for PipeWire/WirePlumber audio.",
                true,
            ),
            descriptor(
                "terminal.ourio.widgets.commands.bluetoothctl",
                "optional-executable",
                "null",
                "Optional non-Ouro override executable for Bluetooth management.",
                true,
            ),
            descriptor(
                "terminal.ourio.widgets.commands.nmcli",
                "optional-executable",
                "null",
                "Optional non-Ouro override executable for NetworkManager status.",
                true,
            ),
            descriptor(
                "terminal.ourio.widgets.commands.upower",
                "optional-executable",
                "null",
                "Optional non-Ouro override executable for UPower battery status.",
                true,
            ),
            descriptor(
                "terminal.ourio.widgets.commands.brightnessctl",
                "optional-executable",
                "null",
                "Optional non-Ouro override executable for display brightness.",
                true,
            ),
            descriptor(
                "terminal.ourio.widgets.commands.extra_allowed_programs",
                "array<executable>",
                "[]",
                "Additional allowlisted executables permitted for custom command widgets.",
                true,
            ),
            descriptor(
                "terminal.ourio.widgets.commands.timeout_ms",
                "integer(100..=30000)",
                "5000",
                "Monotonic execution timeout in milliseconds for fallback commands.",
                false,
            ),
            descriptor(
                "terminal.ourio.widgets.commands.max_output_bytes",
                "integer(64..=1048576)",
                "65536",
                "Maximum stdout/stderr byte cap for fallback commands.",
                false,
            ),
            descriptor(
                "terminal.ourio.widgets.layout",
                "array<WidgetSlotConfig>",
                &default_layout_json,
                "Ordered layout, visibility, and surface assignments for widgets.",
                false,
            ),
            descriptor(
                "terminal.ourio.widgets.custom_widgets",
                "array<CustomWidgetConfig>",
                "[]",
                "User-defined allowlisted custom command widgets.",
                false,
            ),
        ],
    }
}

/// Looks up a single [`WidgetSettingDescriptor`] by canonical key path.
///
/// # Examples
///
/// ```
/// use ourio_widgets::widget_descriptor_for;
///
/// assert!(widget_descriptor_for("terminal.ourio.widgets.sidebar_visible").is_some());
/// assert!(widget_descriptor_for("terminal.ourio.widgets.unknown").is_none());
/// ```
#[must_use]
pub fn widget_descriptor_for(key: &str) -> Option<WidgetSettingDescriptor> {
    widget_schema()
        .settings
        .into_iter()
        .find(|desc| desc.key == key)
}
