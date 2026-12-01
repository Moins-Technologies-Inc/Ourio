//! Public `OuroTheme` JSON and TOML design-token importer.
//!
//! Supports the public two-tier `OuroTheme` token schema (`palette`, `color`, and `ansi`
//! tables, with optional `"<token> / <alpha>"` suffixes) without depending on any private
//! crate.

use std::collections::BTreeMap;

use serde::Deserialize;

use crate::error::ThemeSyncError;
use crate::palette::{OurioThemePalette, Rgb8, validate_theme_name};

/// Supported serialization formats for public `OuroTheme` token documents.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OuroThemeImportFormat {
    /// JSON token document.
    Json,
    /// TOML token document.
    Toml,
}

#[derive(Debug, Default, Deserialize)]
struct OuroThemeHeader {
    name: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct OuroThemeDocument {
    name: Option<String>,
    #[serde(default)]
    theme: Option<OuroThemeHeader>,
    #[serde(default)]
    palette: BTreeMap<String, String>,
    #[serde(default)]
    color: BTreeMap<String, String>,
    #[serde(default)]
    ansi: BTreeMap<String, String>,
}

/// Imports a public `OuroTheme` JSON document into an [`OurioThemePalette`].
///
/// # Examples
///
/// ```
/// use ourio_theme_sync::ouro_theme::import_ouro_theme_json;
///
/// let json = r##"{"theme":{"name":"demo"},"palette":{"ink":"#171918","canvas":"#FAF9F6"},"color":{"panel":"ink / 0.90","text":"canvas"}}"##;
/// let palette = import_ouro_theme_json(json)?;
/// assert_eq!(palette.name, "demo");
/// # Ok::<(), ourio_theme_sync::error::ThemeSyncError>(())
/// ```
///
/// # Errors
///
/// Returns [`ThemeSyncError::InvalidTokenFormat`] on malformed JSON or invalid alpha suffixes,
/// [`ThemeSyncError::InvalidHexColor`] on invalid color literals,
/// [`ThemeSyncError::MissingToken`] on unresolved palette references, or
/// [`ThemeSyncError::InvalidThemeName`] if the theme name is unsafe.
pub fn import_ouro_theme_json(input: &str) -> Result<OurioThemePalette, ThemeSyncError> {
    let doc: OuroThemeDocument =
        serde_json::from_str(input).map_err(|err| ThemeSyncError::InvalidTokenFormat {
            format: "json",
            message: err.to_string(),
        })?;
    resolve_document(doc, "json")
}

/// Imports a public `OuroTheme` TOML document into an [`OurioThemePalette`].
///
/// # Examples
///
/// ```
/// use ourio_theme_sync::ouro_theme::import_ouro_theme_toml;
///
/// let toml = "[theme]\nname = \"demo\"\n[palette]\nink = \"#171918\"\ncanvas = \"#FAF9F6\"\n[color]\npanel = \"ink\"\ntext = \"canvas\"\n";
/// let palette = import_ouro_theme_toml(toml)?;
/// assert_eq!(palette.name, "demo");
/// # Ok::<(), ourio_theme_sync::error::ThemeSyncError>(())
/// ```
///
/// # Errors
///
/// Returns [`ThemeSyncError::InvalidTokenFormat`] on malformed TOML or invalid alpha suffixes,
/// [`ThemeSyncError::InvalidHexColor`] on invalid color literals,
/// [`ThemeSyncError::MissingToken`] on unresolved palette references, or
/// [`ThemeSyncError::InvalidThemeName`] if the theme name is unsafe.
pub fn import_ouro_theme_toml(input: &str) -> Result<OurioThemePalette, ThemeSyncError> {
    let doc: OuroThemeDocument =
        toml::from_str(input).map_err(|err| ThemeSyncError::InvalidTokenFormat {
            format: "toml",
            message: err.to_string(),
        })?;
    resolve_document(doc, "toml")
}

/// Imports a public `OuroTheme` document using the specified [`OuroThemeImportFormat`].
///
/// # Examples
///
/// ```
/// use ourio_theme_sync::ouro_theme::{OuroThemeImportFormat, import_ouro_theme};
///
/// let json = r##"{"palette":{"ink":"#171918","canvas":"#FAF9F6"},"color":{"panel":"ink","text":"canvas"}}"##;
/// let palette = import_ouro_theme(json, OuroThemeImportFormat::Json)?;
/// assert_eq!(palette.name, "ouro-theme");
/// # Ok::<(), ourio_theme_sync::error::ThemeSyncError>(())
/// ```
///
/// # Errors
///
/// Propagates parsing and validation errors from [`import_ouro_theme_json`] or
/// [`import_ouro_theme_toml`].
pub fn import_ouro_theme(
    input: &str,
    format: OuroThemeImportFormat,
) -> Result<OurioThemePalette, ThemeSyncError> {
    match format {
        OuroThemeImportFormat::Json => import_ouro_theme_json(input),
        OuroThemeImportFormat::Toml => import_ouro_theme_toml(input),
    }
}

fn resolve_document(
    doc: OuroThemeDocument,
    format: &'static str,
) -> Result<OurioThemePalette, ThemeSyncError> {
    let name = doc
        .theme
        .and_then(|t| t.name)
        .or(doc.name)
        .unwrap_or_else(|| "ouro-theme".to_owned());
    validate_theme_name(&name)?;

    let mut resolved_palette = BTreeMap::new();
    for (key, raw) in &doc.palette {
        let rgb = Rgb8::from_hex(raw)?;
        resolved_palette.insert(key.clone(), rgb);
    }

    let mut base = OurioThemePalette::moinstech_dark();
    base.name = name;

    // Resolve ANSI color0..color15 entries if provided.
    for (idx, slot) in base.ansi.iter_mut().enumerate() {
        let key = format!("color{idx}");
        if let Some(expr) = doc.ansi.get(&key) {
            *slot = resolve_color_expr(expr, &resolved_palette, format)?;
        }
    }

    // Resolve semantic tokens with deterministic fallback order.
    let bg = resolve_first_present(
        &doc.color,
        &["bg", "background", "panel"],
        &resolved_palette,
        format,
    )?;
    let fg = resolve_first_present(
        &doc.color,
        &["fg", "foreground", "text"],
        &resolved_palette,
        format,
    )?;

    let [ansi_black, .., ansi_bright_white] = base.ansi;

    base.bg = match bg {
        Some(c) => c,
        None => resolved_palette
            .get("ink")
            .copied()
            .or_else(|| doc.ansi.contains_key("color0").then_some(ansi_black))
            .ok_or_else(|| ThemeSyncError::MissingToken {
                token: "color.panel / palette.ink".to_owned(),
            })?,
    };

    base.fg = match fg {
        Some(c) => c,
        None => resolved_palette
            .get("canvas")
            .copied()
            .or_else(|| {
                doc.ansi
                    .contains_key("color15")
                    .then_some(ansi_bright_white)
            })
            .ok_or_else(|| ThemeSyncError::MissingToken {
                token: "color.text / palette.canvas".to_owned(),
            })?,
    };

    if let Some(accent) = resolve_first_present(
        &doc.color,
        &["accent", "status", "badge"],
        &resolved_palette,
        format,
    )?
    .or_else(|| resolved_palette.get("accent").copied())
    {
        base.accent = accent;
        base.border_active = accent;
    }

    if let Some(cursor) = resolve_first_present(&doc.color, &["cursor"], &resolved_palette, format)?
    {
        base.cursor = cursor;
    } else {
        base.cursor = base.accent;
    }

    if let Some(sel_bg) = resolve_first_present(
        &doc.color,
        &["selection_bg", "tile"],
        &resolved_palette,
        format,
    )?
    .or_else(|| resolved_palette.get("raised").copied())
    {
        base.selection_bg = sel_bg;
    }

    if let Some(sel_fg) =
        resolve_first_present(&doc.color, &["selection_fg"], &resolved_palette, format)?
    {
        base.selection_fg = sel_fg;
    } else {
        base.selection_fg = base.fg;
    }

    if let Some(border_active) =
        resolve_first_present(&doc.color, &["border_active"], &resolved_palette, format)?
    {
        base.border_active = border_active;
    }

    if let Some(border_inactive) = resolve_first_present(
        &doc.color,
        &["border_inactive", "panel_border"],
        &resolved_palette,
        format,
    )?
    .or_else(|| resolved_palette.get("divider").copied())
    {
        base.border_inactive = border_inactive;
    }

    tracing::debug!(theme = %base.name, "imported OuroTheme palette");
    Ok(base)
}

fn resolve_first_present(
    table: &BTreeMap<String, String>,
    keys: &[&str],
    palette: &BTreeMap<String, Rgb8>,
    format: &'static str,
) -> Result<Option<Rgb8>, ThemeSyncError> {
    for key in keys {
        if let Some(expr) = table.get(*key) {
            return Ok(Some(resolve_color_expr(expr, palette, format)?));
        }
    }
    Ok(None)
}

fn resolve_color_expr(
    expr: &str,
    palette: &BTreeMap<String, Rgb8>,
    format: &'static str,
) -> Result<Rgb8, ThemeSyncError> {
    let trimmed = expr.trim();
    // Parse and validate optional alpha syntax `"token / 0.90"` or `"#171918 / 0.90"`.
    let (base_token, alpha_opt) = match trimmed.split_once('/') {
        Some((lhs, rhs)) => (lhs.trim(), Some(rhs.trim())),
        None => (trimmed, None),
    };

    if let Some(alpha_raw) = alpha_opt {
        let alpha = alpha_raw
            .parse::<f32>()
            .map_err(|_| ThemeSyncError::InvalidTokenFormat {
                format,
                message: format!("invalid alpha suffix `{alpha_raw}` in `{expr}`"),
            })?;
        if !alpha.is_finite() || !(0.0..=1.0).contains(&alpha) {
            return Err(ThemeSyncError::InvalidTokenFormat {
                format,
                message: format!("alpha suffix `{alpha_raw}` must be finite in 0.0..=1.0"),
            });
        }
    }

    if base_token.starts_with('#') {
        return Rgb8::from_hex(base_token);
    }

    if let Some(rgb) = palette.get(base_token) {
        return Ok(*rgb);
    }

    Err(ThemeSyncError::MissingToken {
        token: base_token.to_owned(),
    })
}
