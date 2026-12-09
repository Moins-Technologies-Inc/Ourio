//! Typed settings model and partial patch overlays for `Terminal > Ourio > ...`.

mod patch;
mod types;

use std::fmt;
use std::marker::PhantomData;

use serde::de::{self, MapAccess, Visitor};
use serde::ser::SerializeMap;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::error::SettingsError;

pub use self::patch::{
    AtuinSettingsPatch, AutomationSettingsPatch, LinksSettingsPatch, OurioNamespacePatch,
    OurioSettingsPatch, OuroWardenSettingsPatch, RecordingSettingsPatch,
    StackSettingsPatch, TerminalNamespacePatch, UiSettingsPatch, ZellijSettingsPatch,
};
pub use self::types::{
    AtuinHistoryScope, AtuinQueryBackend, AtuinSettings, AutomationSettings,
    LinksSettings, OurioNamespace, OurioSettings, OuroWardenSettings, RecordingSettings,
    SidebarPosition, StackMode, StackSettings, TerminalNamespace, UiSettings,
    WidgetsPolicy, ZellijMode, ZellijRenderMode, ZellijSettings,
};

/// Deserializes an optional settings table, refusing every other shape.
///
/// Serde-derived structs also deserialize from a sequence (positional
/// fields). In a settings file that would let `terminal = [ ... ]` or
/// `ui = ["right", 500]` set keys without naming them, so the namespaces and
/// sections accept a TOML table only.
pub(crate) fn table_only<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    struct TableOnly<T>(PhantomData<T>);

    impl<'de, T: Deserialize<'de>> Visitor<'de> for TableOnly<T> {
        type Value = Option<T>;

        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            formatter.write_str("a table")
        }

        fn visit_map<M: MapAccess<'de>>(self, map: M) -> Result<Self::Value, M::Error> {
            T::deserialize(de::value::MapAccessDeserializer::new(map)).map(Some)
        }
    }

    deserializer.deserialize_any(TableOnly(PhantomData))
}

/// Bounds an integer setting saturates to when a value does not fit its type.
pub(crate) trait SaturatingBounds {
    /// Used for a negative value.
    const LOW: Self;
    /// Used for a value above the type's maximum.
    const HIGH: Self;
}

macro_rules! saturating_bounds {
    ($($int:ty),*) => {$(
        impl SaturatingBounds for $int {
            const LOW: Self = <$int>::MIN;
            const HIGH: Self = <$int>::MAX;
        }
    )*};
}
saturating_bounds!(u16, u32, u64);

/// Deserializes an optional integer setting through `i64` (every TOML
/// integer), so a value the field type cannot hold is not a key-less parse
/// error: it saturates to the type's bound, which lies outside every
/// validation range, and validation reports the key with its out-of-range
/// code. The value itself never reaches an error text.
pub(crate) fn saturating_int<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: TryFrom<i64> + SaturatingBounds,
{
    let wide = i64::deserialize(deserializer)?;
    let bound = if wide < 0 { T::LOW } else { T::HIGH };
    Ok(Some(T::try_from(wide).unwrap_or(bound)))
}

/// Explicit three-state overlay value for nullable settings in partial patches.
///
/// Distinguishes leaving a field unchanged ([`PatchField::Unchanged`]),
/// clearing a lower-precedence value back to `None` ([`PatchField::Clear`]),
/// and overriding it with `Some(value)` ([`PatchField::Set`]).
///
/// In TOML patches, an omitted key deserializes as `Unchanged`, a value deserializes
/// as `Set(value)`, and `{ clear = true }` deserializes as `Clear`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum PatchField<T> {
    /// Leave the lower-precedence value untouched.
    #[default]
    Unchanged,
    /// Explicitly clear the field back to `None`.
    Clear,
    /// Override the field with `Some(value)`.
    Set(T),
}

impl<T> PatchField<T> {
    /// Returns `true` when this field does not modify the target setting.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_settings_adapter::PatchField;
    ///
    /// let field: PatchField<String> = PatchField::Unchanged;
    /// assert!(field.is_unchanged());
    /// assert!(!PatchField::<String>::Clear.is_unchanged());
    /// ```
    #[must_use]
    pub const fn is_unchanged(&self) -> bool {
        matches!(self, Self::Unchanged)
    }
}

impl<T: Serialize> Serialize for PatchField<T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Unchanged => serializer.serialize_none(),
            Self::Clear => {
                let mut map = serializer.serialize_map(Some(1))?;
                map.serialize_entry("clear", &true)?;
                map.end()
            }
            Self::Set(value) => value.serialize(serializer),
        }
    }
}

impl<'de> Deserialize<'de> for PatchField<String> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct PatchStringVisitor(PhantomData<String>);

        impl<'de> Visitor<'de> for PatchStringVisitor {
            type Value = PatchField<String>;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a string value or `{ clear = true }`")
            }

            fn visit_str<E: de::Error>(self, value: &str) -> Result<Self::Value, E> {
                Ok(PatchField::Set(value.to_owned()))
            }

            fn visit_string<E: de::Error>(self, value: String) -> Result<Self::Value, E> {
                Ok(PatchField::Set(value))
            }

            fn visit_map<M: MapAccess<'de>>(
                self,
                mut map: M,
            ) -> Result<Self::Value, M::Error> {
                let mut clear: Option<bool> = None;
                while let Some(key) = map.next_key::<String>()? {
                    if key == "clear" {
                        if clear.is_some() {
                            return Err(de::Error::duplicate_field("clear"));
                        }
                        clear = Some(map.next_value::<bool>()?);
                    } else {
                        return Err(de::Error::unknown_field(&key, &["clear"]));
                    }
                }
                match clear {
                    Some(true) => Ok(PatchField::Clear),
                    Some(false) => Err(de::Error::custom(
                        "`{ clear = false }` is invalid; omit the key to leave it unchanged",
                    )),
                    None => Err(de::Error::missing_field("clear")),
                }
            }
        }

        deserializer.deserialize_any(PatchStringVisitor(PhantomData))
    }
}

/// Strictly parses a full settings TOML document (`#[serde(deny_unknown_fields)]`).
///
/// # Errors
///
/// Returns [`SettingsError::Parse`] if the TOML syntax is invalid, contains unknown
/// keys, or has mismatched value types.
///
/// # Examples
///
/// ```
/// use ourio_settings_adapter::parse_settings_toml;
///
/// let cfg = parse_settings_toml("[terminal.ourio.links]\nenable_ourio_scheme = true\n")
///     .expect("valid TOML");
/// assert!(cfg.terminal.ourio.links.enable_ourio_scheme);
/// ```
pub fn parse_settings_toml(input: &str) -> Result<OurioSettings, SettingsError> {
    tracing::debug!(bytes = input.len(), "parsing full ourio settings TOML");
    Ok(toml::from_str(input)?)
}

/// Strictly parses a partial settings overlay patch from TOML.
///
/// # Errors
///
/// Returns [`SettingsError::Parse`] if the TOML syntax is invalid, contains unknown
/// keys, or has mismatched value types.
///
/// # Examples
///
/// ```
/// use ourio_settings_adapter::parse_patch_toml;
///
/// let patch = parse_patch_toml("[terminal.ourio.ui]\nsidebar_width_px = 300\n")
///     .expect("valid patch");
/// assert!(patch.terminal.is_some());
/// ```
pub fn parse_patch_toml(input: &str) -> Result<OurioSettingsPatch, SettingsError> {
    tracing::debug!(
        bytes = input.len(),
        "parsing partial ourio settings patch TOML"
    );
    Ok(toml::from_str(input)?)
}
