//! Multi-layer configuration resolution and `explain` provenance queries.

use serde::{Deserialize, Serialize};

use crate::error::SettingsError;
use crate::extract::extract_patch_value;
use crate::model::{OurioSettings, OurioSettingsPatch};
use crate::redact::redact_personal_paths;
use crate::schema::{SettingDescriptor, SettingValue, descriptor_for};

/// Ordered configuration layer precedence (`BuiltinDefault < System < User < Workspace < CliOverride`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LayerKind {
    /// Compiled-in adapter defaults.
    BuiltinDefault,
    /// Machine-wide system policy layer.
    System,
    /// Per-user configuration layer.
    User,
    /// Workspace-scoped configuration overlay.
    Workspace,
    /// Explicit CLI flag override (highest precedence).
    CliOverride,
}

/// Single configuration layer participating in resolution and `explain`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigLayer {
    /// Precedence tier of this layer.
    pub kind: LayerKind,
    /// Source label (sanitized of personal home paths on export).
    pub source: String,
    /// Partial settings overlay provided by this layer.
    pub patch: OurioSettingsPatch,
}

impl ConfigLayer {
    /// Constructs a new [`ConfigLayer`].
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_settings_adapter::{ConfigLayer, LayerKind, OurioSettingsPatch};
    ///
    /// let layer = ConfigLayer::new(LayerKind::User, "user.toml", OurioSettingsPatch::default());
    /// assert_eq!(layer.kind, LayerKind::User);
    /// ```
    #[must_use]
    pub fn new(
        kind: LayerKind,
        source: impl Into<String>,
        patch: OurioSettingsPatch,
    ) -> Self {
        Self {
            kind,
            source: source.into(),
            patch,
        }
    }
}

/// Single layer's contribution to a setting's override chain.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LayerContribution {
    /// Precedence tier of the contributing layer.
    pub layer: LayerKind,
    /// Privacy-sanitized source label.
    pub source: String,
    /// Sanitized value supplied by this layer.
    pub value: SettingValue,
}

/// Complete provenance explanation returned by [`explain`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SettingExplanation {
    /// Canonical setting key path.
    pub key: String,
    /// Schema descriptor (breadcrumb, type, constraints, description).
    pub descriptor: SettingDescriptor,
    /// Highest-precedence layer that determined the effective value.
    pub winning_layer: LayerKind,
    /// Built-in default value for this setting.
    pub default_value: SettingValue,
    /// Effective resolved value (redacted if sensitive).
    pub effective_value: SettingValue,
    /// Ordered chain of all layers that set this key from lowest to highest precedence.
    pub overridden_chain: Vec<LayerContribution>,
}

/// Resolves an arbitrary slice of [`ConfigLayer`]s into a single [`OurioSettings`]
/// according to [`LayerKind`] precedence.
///
/// # Examples
///
/// ```
/// use ourio_settings_adapter::{ConfigLayer, LayerKind, parse_patch_toml, resolve_layers};
///
/// let patch = parse_patch_toml("[terminal.ourio.ui]\nsidebar_width_px = 360\n")
///     .expect("valid patch");
/// let resolved = resolve_layers(&[ConfigLayer::new(LayerKind::User, "user.toml", patch)]);
/// assert_eq!(resolved.terminal.ourio.ui.sidebar_width_px, 360);
/// ```
#[must_use]
pub fn resolve_layers(layers: &[ConfigLayer]) -> OurioSettings {
    let mut ordered: Vec<&ConfigLayer> = layers.iter().collect();
    ordered.sort_by_key(|layer| layer.kind);

    let mut effective = OurioSettings::default();
    for layer in ordered {
        effective.apply_patch(&layer.patch);
    }
    effective
}

/// Explains the effective value, winning layer, default value, override chain,
/// and schema documentation for `key` across `layers`.
///
/// Sensitive values are always redacted to [`SettingValue::Redacted`], and personal
/// home-directory prefixes in values or layer sources are rewritten to `~`.
///
/// # Errors
///
/// Returns [`SettingsError::UnknownKey`] if `key` is not registered in the schema.
///
/// # Examples
///
/// ```
/// use ourio_settings_adapter::{ConfigLayer, LayerKind, SettingValue, explain, parse_patch_toml};
///
/// let patch = parse_patch_toml("[terminal.ourio.ui]\nsidebar_width_px = 300\n")
///     .expect("valid patch");
/// let layers = vec![ConfigLayer::new(LayerKind::User, "user.toml", patch)];
/// let exp = explain(&layers, "terminal.ourio.ui.sidebar_width_px").expect("known key");
/// assert_eq!(exp.winning_layer, LayerKind::User);
/// assert_eq!(exp.effective_value, SettingValue::Integer(300));
/// ```
pub fn explain(
    layers: &[ConfigLayer],
    key: &str,
) -> Result<SettingExplanation, SettingsError> {
    let Some(descriptor) = descriptor_for(key) else {
        return Err(SettingsError::UnknownKey(key.to_owned()));
    };

    let mut ordered: Vec<&ConfigLayer> = layers.iter().collect();
    ordered.sort_by_key(|layer| layer.kind);

    let default_value = descriptor.default_value.clone();
    let mut overridden_chain = vec![LayerContribution {
        layer: LayerKind::BuiltinDefault,
        source: "builtin-default".to_owned(),
        value: default_value.clone(),
    }];

    let mut winning_layer = LayerKind::BuiltinDefault;
    let mut effective_value = default_value.clone();

    for layer in ordered {
        if let Some(val) = extract_patch_value(&layer.patch, key) {
            let safe_val =
                if descriptor.sensitive && val != SettingValue::OptionalString(None) {
                    SettingValue::Redacted
                } else {
                    val
                };
            winning_layer = layer.kind;
            effective_value = safe_val.clone();
            overridden_chain.push(LayerContribution {
                layer: layer.kind,
                source: redact_personal_paths(&layer.source),
                value: safe_val,
            });
        }
    }

    tracing::debug!(
        key,
        layer_count = overridden_chain.len(),
        "explained ourio setting provenance"
    );

    Ok(SettingExplanation {
        key: key.to_owned(),
        descriptor,
        winning_layer,
        default_value,
        effective_value,
        overridden_chain,
    })
}
