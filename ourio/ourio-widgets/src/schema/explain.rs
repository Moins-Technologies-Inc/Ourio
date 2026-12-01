//! Multi-layer `explain` provenance and non-mutating `preview` helpers for
//! `[terminal.ourio.widgets]`.

use serde::{Deserialize, Serialize};

use crate::config::{
    PatchField, WidgetsConfig, WidgetsConfigPatch, parse_widgets_patch_toml, render_widgets_toml,
};
use crate::error::{ConfigDiagnostic, WidgetError};
use crate::sanitize::redact_home_paths;
use crate::schema::validate::validate_widgets_config;
use crate::schema::{WidgetSettingDescriptor, widget_descriptor_for, widget_schema};

/// Ordered configuration layer precedence (`BuiltinDefault < System < User < Workspace < CliOverride`).
///
/// # Examples
///
/// ```
/// use ourio_widgets::ConfigLayerKind;
///
/// assert!(ConfigLayerKind::System < ConfigLayerKind::User);
/// assert!(ConfigLayerKind::User < ConfigLayerKind::CliOverride);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ConfigLayerKind {
    /// Compiled-in defaults.
    BuiltinDefault,
    /// Machine-wide system policy layer.
    System,
    /// Per-user configuration layer.
    User,
    /// Workspace-scoped overlay.
    Workspace,
    /// Explicit CLI flag override.
    CliOverride,
}

/// Single configuration layer participating in resolution and [`explain_widget_setting`].
///
/// # Examples
///
/// ```
/// use ourio_widgets::{ConfigLayerKind, WidgetConfigLayer, WidgetsConfigPatch};
///
/// let layer = WidgetConfigLayer::new(ConfigLayerKind::User, "user.toml", WidgetsConfigPatch::default());
/// assert_eq!(layer.kind, ConfigLayerKind::User);
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WidgetConfigLayer {
    /// Precedence tier of this layer.
    pub kind: ConfigLayerKind,
    /// Source label.
    pub source: String,
    /// Partial settings overlay supplied by this layer.
    pub patch: WidgetsConfigPatch,
}

impl WidgetConfigLayer {
    /// Constructs a new [`WidgetConfigLayer`].
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_widgets::{ConfigLayerKind, WidgetConfigLayer, WidgetsConfigPatch};
    ///
    /// let layer = WidgetConfigLayer::new(ConfigLayerKind::System, "system.toml", WidgetsConfigPatch::default());
    /// assert_eq!(layer.source, "system.toml");
    /// ```
    #[must_use]
    pub fn new(
        kind: ConfigLayerKind,
        source: impl Into<String>,
        patch: WidgetsConfigPatch,
    ) -> Self {
        Self {
            kind,
            source: source.into(),
            patch,
        }
    }
}

/// Single layer contribution in an override chain returned by [`explain_widget_setting`].
///
/// # Examples
///
/// ```
/// use ourio_widgets::{ConfigLayerKind, WidgetLayerContribution};
///
/// let contrib = WidgetLayerContribution {
///     layer: ConfigLayerKind::User,
///     source: "~/.config/ourio/widgets.toml".to_owned(),
///     value: "false".to_owned(),
/// };
/// assert_eq!(contrib.layer, ConfigLayerKind::User);
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WidgetLayerContribution {
    /// Layer precedence tier.
    pub layer: ConfigLayerKind,
    /// Path-redacted source label.
    pub source: String,
    /// Path-redacted rendered value contributed by this layer.
    pub value: String,
}

/// Provenance explanation for a widget setting across configuration layers.
///
/// # Examples
///
/// ```
/// use ourio_widgets::{ConfigLayerKind, explain_widget_setting};
///
/// let exp = explain_widget_setting(&[], "terminal.ourio.widgets.enabled")?;
/// assert_eq!(exp.winning_layer, ConfigLayerKind::BuiltinDefault);
/// assert_eq!(exp.effective_value, "true");
/// # Ok::<(), ourio_widgets::WidgetError>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WidgetSettingExplanation {
    /// Canonical setting key path.
    pub key: String,
    /// Schema descriptor.
    pub descriptor: WidgetSettingDescriptor,
    /// Highest-precedence layer that determined the effective value.
    pub winning_layer: ConfigLayerKind,
    /// Built-in default value.
    pub default_value: String,
    /// Path-redacted effective resolved value.
    pub effective_value: String,
    /// Ordered override chain from lowest to highest precedence.
    pub overridden_chain: Vec<WidgetLayerContribution>,
}

/// Single effective setting difference produced by [`preview_widgets_config`].
///
/// # Examples
///
/// ```
/// use ourio_widgets::WidgetSettingChange;
///
/// let change = WidgetSettingChange {
///     key: "terminal.ourio.widgets.enabled".to_owned(),
///     old_value: "true".to_owned(),
///     new_value: "false".to_owned(),
///     requires_restart: false,
/// };
/// assert!(!change.requires_restart);
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WidgetSettingChange {
    /// Canonical setting key path.
    pub key: String,
    /// Previous path-redacted effective value.
    pub old_value: String,
    /// Proposed path-redacted effective value.
    pub new_value: String,
    /// Whether applying this change requires restarting the widget host.
    pub requires_restart: bool,
}

/// Output of a non-mutating [`preview_widgets_config`] operation.
///
/// # Examples
///
/// ```
/// use ourio_widgets::{WidgetsConfig, preview_widgets_config};
///
/// let res = preview_widgets_config(
///     &WidgetsConfig::default(),
///     "[terminal.ourio.widgets]\nenabled = false\n",
/// )?;
/// assert_eq!(res.changes.len(), 1);
/// # Ok::<(), ourio_widgets::WidgetError>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WidgetPreviewResult {
    /// Deterministic list of changed settings.
    pub changes: Vec<WidgetSettingChange>,
    /// Non-blocking validation diagnostics.
    pub diagnostics: Vec<ConfigDiagnostic>,
    /// Deterministic path-redacted `[terminal.ourio.widgets]` TOML preview.
    pub rendered_toml: String,
}

/// Resolves an arbitrary slice of [`WidgetConfigLayer`]s into a single [`WidgetsConfig`]
/// according to [`ConfigLayerKind`] precedence.
///
/// # Examples
///
/// ```
/// use ourio_widgets::{
///     ConfigLayerKind, WidgetConfigLayer, parse_widgets_patch_toml, resolve_widget_layers,
/// };
///
/// let patch = parse_widgets_patch_toml("[terminal.ourio.widgets]\nsidebar_visible = false\n")?;
/// let resolved = resolve_widget_layers(&[WidgetConfigLayer::new(ConfigLayerKind::User, "user.toml", patch)]);
/// assert!(!resolved.sidebar_visible);
/// # Ok::<(), ourio_widgets::WidgetError>(())
/// ```
#[must_use]
pub fn resolve_widget_layers(layers: &[WidgetConfigLayer]) -> WidgetsConfig {
    let mut ordered: Vec<&WidgetConfigLayer> = layers.iter().collect();
    ordered.sort_by_key(|layer| layer.kind);

    let mut effective = WidgetsConfig::default();
    for layer in ordered {
        effective.apply_patch(&layer.patch);
    }
    effective
}

fn format_opt_str(opt: &Option<String>) -> String {
    opt.clone().unwrap_or_else(|| "null".to_owned())
}

fn format_patch_field(field: &PatchField<String>) -> Option<String> {
    match field {
        PatchField::Unchanged => None,
        PatchField::Clear => Some("null".to_owned()),
        PatchField::Set(val) => Some(val.clone()),
    }
}

fn extract_config_value(cfg: &WidgetsConfig, key: &str) -> Option<String> {
    match key {
        "terminal.ourio.widgets.enabled" => Some(cfg.enabled.to_string()),
        "terminal.ourio.widgets.sidebar_visible" => Some(cfg.sidebar_visible.to_string()),
        "terminal.ourio.widgets.status_bar_visible" => Some(cfg.status_bar_visible.to_string()),
        "terminal.ourio.widgets.max_custom_widgets" => Some(cfg.max_custom_widgets.to_string()),
        "terminal.ourio.widgets.theme.surface_bg" => Some(cfg.theme.surface_bg.clone()),
        "terminal.ourio.widgets.theme.surface_fg" => Some(cfg.theme.surface_fg.clone()),
        "terminal.ourio.widgets.theme.accent" => Some(cfg.theme.accent.clone()),
        "terminal.ourio.widgets.theme.warning" => Some(cfg.theme.warning.clone()),
        "terminal.ourio.widgets.theme.critical" => Some(cfg.theme.critical.clone()),
        "terminal.ourio.widgets.theme.muted" => Some(cfg.theme.muted.clone()),
        "terminal.ourio.widgets.theme.border" => Some(cfg.theme.border.clone()),
        "terminal.ourio.widgets.commands.playerctl" => {
            Some(format_opt_str(&cfg.commands.playerctl))
        }
        "terminal.ourio.widgets.commands.wpctl" => Some(format_opt_str(&cfg.commands.wpctl)),
        "terminal.ourio.widgets.commands.bluetoothctl" => {
            Some(format_opt_str(&cfg.commands.bluetoothctl))
        }
        "terminal.ourio.widgets.commands.nmcli" => Some(format_opt_str(&cfg.commands.nmcli)),
        "terminal.ourio.widgets.commands.upower" => Some(format_opt_str(&cfg.commands.upower)),
        "terminal.ourio.widgets.commands.brightnessctl" => {
            Some(format_opt_str(&cfg.commands.brightnessctl))
        }
        "terminal.ourio.widgets.commands.extra_allowed_programs" => {
            serde_json::to_string(&cfg.commands.extra_allowed_programs).ok()
        }
        "terminal.ourio.widgets.commands.timeout_ms" => Some(cfg.commands.timeout_ms.to_string()),
        "terminal.ourio.widgets.commands.max_output_bytes" => {
            Some(cfg.commands.max_output_bytes.to_string())
        }
        "terminal.ourio.widgets.layout" => serde_json::to_string(&cfg.layout).ok(),
        "terminal.ourio.widgets.custom_widgets" => serde_json::to_string(&cfg.custom_widgets).ok(),
        _ => None,
    }
}

fn extract_patch_value(patch: &WidgetsConfigPatch, key: &str) -> Option<String> {
    match key {
        "terminal.ourio.widgets.enabled" => patch.enabled.map(|v| v.to_string()),
        "terminal.ourio.widgets.sidebar_visible" => patch.sidebar_visible.map(|v| v.to_string()),
        "terminal.ourio.widgets.status_bar_visible" => {
            patch.status_bar_visible.map(|v| v.to_string())
        }
        "terminal.ourio.widgets.max_custom_widgets" => {
            patch.max_custom_widgets.map(|v| v.to_string())
        }
        "terminal.ourio.widgets.theme.surface_bg" => {
            patch.theme.as_ref().and_then(|t| t.surface_bg.clone())
        }
        "terminal.ourio.widgets.theme.surface_fg" => {
            patch.theme.as_ref().and_then(|t| t.surface_fg.clone())
        }
        "terminal.ourio.widgets.theme.accent" => {
            patch.theme.as_ref().and_then(|t| t.accent.clone())
        }
        "terminal.ourio.widgets.theme.warning" => {
            patch.theme.as_ref().and_then(|t| t.warning.clone())
        }
        "terminal.ourio.widgets.theme.critical" => {
            patch.theme.as_ref().and_then(|t| t.critical.clone())
        }
        "terminal.ourio.widgets.theme.muted" => patch.theme.as_ref().and_then(|t| t.muted.clone()),
        "terminal.ourio.widgets.theme.border" => {
            patch.theme.as_ref().and_then(|t| t.border.clone())
        }
        "terminal.ourio.widgets.commands.playerctl" => patch
            .commands
            .as_ref()
            .and_then(|c| format_patch_field(&c.playerctl)),
        "terminal.ourio.widgets.commands.wpctl" => patch
            .commands
            .as_ref()
            .and_then(|c| format_patch_field(&c.wpctl)),
        "terminal.ourio.widgets.commands.bluetoothctl" => patch
            .commands
            .as_ref()
            .and_then(|c| format_patch_field(&c.bluetoothctl)),
        "terminal.ourio.widgets.commands.nmcli" => patch
            .commands
            .as_ref()
            .and_then(|c| format_patch_field(&c.nmcli)),
        "terminal.ourio.widgets.commands.upower" => patch
            .commands
            .as_ref()
            .and_then(|c| format_patch_field(&c.upower)),
        "terminal.ourio.widgets.commands.brightnessctl" => patch
            .commands
            .as_ref()
            .and_then(|c| format_patch_field(&c.brightnessctl)),
        "terminal.ourio.widgets.commands.extra_allowed_programs" => patch
            .commands
            .as_ref()
            .and_then(|c| c.extra_allowed_programs.as_ref())
            .and_then(|v| serde_json::to_string(v).ok()),
        "terminal.ourio.widgets.commands.timeout_ms" => patch
            .commands
            .as_ref()
            .and_then(|c| c.timeout_ms.map(|v| v.to_string())),
        "terminal.ourio.widgets.commands.max_output_bytes" => patch
            .commands
            .as_ref()
            .and_then(|c| c.max_output_bytes.map(|v| v.to_string())),
        "terminal.ourio.widgets.layout" => patch
            .layout
            .as_ref()
            .and_then(|l| serde_json::to_string(l).ok()),
        "terminal.ourio.widgets.custom_widgets" => patch
            .custom_widgets
            .as_ref()
            .and_then(|c| serde_json::to_string(c).ok()),
        _ => None,
    }
}

/// Explains the effective value, winning layer, default value, and override chain
/// for `key` across `layers`, redacting personal home directory prefixes.
///
/// # Errors
///
/// Returns [`WidgetError::UnknownSettingKey`] if `key` is not registered in [`widget_schema`].
///
/// # Examples
///
/// ```
/// use ourio_widgets::{
///     ConfigLayerKind, WidgetConfigLayer, explain_widget_setting, parse_widgets_patch_toml,
/// };
///
/// let patch = parse_widgets_patch_toml("[terminal.ourio.widgets]\nenabled = false\n")?;
/// let layers = vec![WidgetConfigLayer::new(ConfigLayerKind::User, "user.toml", patch)];
/// let exp = explain_widget_setting(&layers, "terminal.ourio.widgets.enabled")?;
/// assert_eq!(exp.winning_layer, ConfigLayerKind::User);
/// assert_eq!(exp.effective_value, "false");
/// # Ok::<(), ourio_widgets::WidgetError>(())
/// ```
pub fn explain_widget_setting(
    layers: &[WidgetConfigLayer],
    key: &str,
) -> Result<WidgetSettingExplanation, WidgetError> {
    let Some(descriptor) = widget_descriptor_for(key) else {
        return Err(WidgetError::UnknownSettingKey {
            key: key.to_owned(),
        });
    };

    let mut ordered: Vec<&WidgetConfigLayer> = layers.iter().collect();
    ordered.sort_by_key(|layer| layer.kind);

    let default_value = descriptor.default_value.clone();
    let mut overridden_chain = vec![WidgetLayerContribution {
        layer: ConfigLayerKind::BuiltinDefault,
        source: "builtin-default".to_owned(),
        value: default_value.clone(),
    }];
    let mut winning_layer = ConfigLayerKind::BuiltinDefault;
    let mut effective_value = default_value.clone();

    for layer in ordered {
        if let Some(raw_val) = extract_patch_value(&layer.patch, key) {
            let val = redact_home_paths(&raw_val);
            winning_layer = layer.kind;
            effective_value = val.clone();
            overridden_chain.push(WidgetLayerContribution {
                layer: layer.kind,
                source: redact_home_paths(&layer.source),
                value: val,
            });
        }
    }

    tracing::debug!(
        key,
        layer_count = overridden_chain.len(),
        "explained widget setting provenance"
    );

    Ok(WidgetSettingExplanation {
        key: key.to_owned(),
        descriptor,
        winning_layer,
        default_value,
        effective_value,
        overridden_chain,
    })
}

/// Non-mutatingly parses `proposed_toml`, merges it onto `current`, validates the result,
/// computes the path-redacted setting diff, and renders deterministic preview TOML.
///
/// # Errors
///
/// Returns [`WidgetError::ConfigParse`], [`WidgetError::ConfigValidation`], or
/// [`WidgetError::ConfigRender`].
///
/// # Examples
///
/// ```
/// use ourio_widgets::{WidgetsConfig, preview_widgets_config};
///
/// let current = WidgetsConfig::default();
/// let res = preview_widgets_config(
///     &current,
///     "[terminal.ourio.widgets]\nsidebar_visible = false\n",
/// )?;
/// assert_eq!(res.changes.len(), 1);
/// assert!(current.sidebar_visible);
/// # Ok::<(), ourio_widgets::WidgetError>(())
/// ```
pub fn preview_widgets_config(
    current: &WidgetsConfig,
    proposed_toml: &str,
) -> Result<WidgetPreviewResult, WidgetError> {
    let patch = parse_widgets_patch_toml(proposed_toml)?;
    let mut merged = current.clone();
    merged.apply_patch(&patch);

    let diagnostics = validate_widgets_config(&merged)?;

    let mut changes = Vec::new();
    for desc in widget_schema().settings {
        let old_value = redact_home_paths(
            &extract_config_value(current, &desc.key).unwrap_or_else(|| desc.default_value.clone()),
        );
        let new_value = redact_home_paths(
            &extract_config_value(&merged, &desc.key).unwrap_or_else(|| desc.default_value.clone()),
        );
        if old_value != new_value {
            changes.push(WidgetSettingChange {
                key: desc.key,
                old_value,
                new_value,
                requires_restart: desc.requires_restart,
            });
        }
    }

    let rendered_toml = redact_home_paths(&render_widgets_toml(&merged)?);

    tracing::debug!(
        change_count = changes.len(),
        diagnostic_count = diagnostics.len(),
        "computed non-mutating widget config preview"
    );

    Ok(WidgetPreviewResult {
        changes,
        diagnostics,
        rendered_toml,
    })
}
