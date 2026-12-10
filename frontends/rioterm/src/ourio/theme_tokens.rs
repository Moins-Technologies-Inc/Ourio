//! Semantic overlay colour palette adapter backed by `ouro-theme` (`CORE-004`)
//! and safe, bounded local `theme.toml` loading + live reload (`Ourio#112`).

use std::path::Path;

use ourio_host::ourio_settings_adapter::{read_guarded, GuardedRead, SettingsError};
use ouro_theme::{
    load_toml_with_override, moinstech, ContrastCheckMode, Rgba, Theme, ThemeSource,
    MOINSTECH_TOML,
};
use ratatui::style::Color;

/// Local theme override filename inside `$XDG_CONFIG_HOME/ourio/` or
/// `$XDG_CONFIG_HOME/ouro/`.
pub const THEME_FILE_NAME: &str = "theme.toml";

/// Maximum accepted size for a local `theme.toml` override (256 KiB).
pub const MAX_THEME_FILE_BYTES: u64 = 256 * 1024;

const COMPONENT: &str = "ourio-theme";
const NOTICE_PATH_UNSAFE: &str =
    "Ourio theme.toml refused: symlink or non-regular path (using MoinsTech defaults)";
const NOTICE_OWNER_OR_MODE: &str =
    "Ourio theme.toml refused: wrong owner or writable by others (using MoinsTech defaults)";
const NOTICE_TOO_LARGE: &str =
    "Ourio theme.toml refused: exceeds 256 KiB limit (using MoinsTech defaults)";
const NOTICE_INVALID_UTF8: &str =
    "Ourio theme.toml refused: invalid UTF-8 (using MoinsTech defaults)";
const NOTICE_IO_ERROR: &str =
    "Ourio theme.toml refused: read error (using MoinsTech defaults)";
const NOTICE_PARSE_ERROR: &str =
    "Ourio theme.toml invalid: parse or colour error (using MoinsTech defaults)";

/// Outcome status of loading a local theme override.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThemeLoadStatus {
    /// No local override present; embedded `ouro_theme::moinstech()` is active.
    Embedded,
    /// Loaded from `$XDG_CONFIG_HOME/ourio/theme.toml` or fallback
    /// `$XDG_CONFIG_HOME/ouro/theme.toml`.
    LoadedLocal {
        /// `true` when loaded from the shared `$XDG_CONFIG_HOME/ouro/theme.toml`
        /// fallback rather than `$XDG_CONFIG_HOME/ourio/theme.toml`.
        from_shared_ouro_dir: bool,
    },
    /// Local override was invalid or refused; fell back safely to `moinstech()`.
    FallbackNotice(&'static str),
}

/// Result of resolving the active overlay theme from disk or embedded defaults.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ThemeLoadResult {
    /// Resolved Sugarloaf + TUI overlay palette.
    pub palette: OverlayPalette,
    /// Deterministic fingerprint of the resolved theme.
    pub fingerprint: u64,
    /// Load status for telemetry and tests.
    pub status: ThemeLoadStatus,
    /// Optional non-blocking redacted notice when a local theme was refused.
    pub notice: Option<&'static str>,
}

/// Resolved semantic colour palette for Ourio Sugarloaf overlays and `ratatui` TUI.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OverlayPalette {
    /// Workspace sidebar background (Sugarloaf sRGB RGBA).
    pub sidebar_bg: [f32; 4],
    /// Active sidebar / overview row highlight fill.
    pub sidebar_active_bg: [f32; 4],
    /// Command/history/overview/notice backdrop fill.
    pub palette_bg: [f32; 4],
    /// Command/history/overview outer border colour.
    pub palette_border: [f32; 4],
    /// Settings modal panel backdrop fill.
    pub panel_bg: [f32; 4],
    /// Settings modal panel outer border colour.
    pub panel_border: [f32; 4],
    /// Active settings section tab fill.
    pub tab_active_bg: [f32; 4],
    /// Inactive settings section tab fill.
    pub tab_idle_bg: [f32; 4],
    /// Selected settings list row fill.
    pub row_selected_bg: [f32; 4],
    /// Settings filter input fill.
    pub filter_bg: [f32; 4],
    /// Settings detail card fill.
    pub detail_bg: [f32; 4],
    /// Warning status banner fill.
    pub banner_warn_bg: [f32; 4],
    /// Error status banner fill.
    pub banner_err_bg: [f32; 4],
    /// Success status banner fill.
    pub banner_ok_bg: [f32; 4],
    /// Informational status banner fill.
    pub banner_info_bg: [f32; 4],
    /// Elevated confirmation modal backdrop fill.
    pub confirm_bg: [f32; 4],
    /// Elevated confirmation modal border colour.
    pub confirm_border: [f32; 4],
    /// Primary overlay text colour (`[r, g, b, a]`).
    pub text_primary: [u8; 4],
    /// Muted/secondary overlay text colour (`[r, g, b, a]`).
    pub text_muted: [u8; 4],
    /// Accent text colour (`[r, g, b, a]`).
    pub text_accent: [u8; 4],
    /// High-contrast text drawn over accent fills (`[r, g, b, a]`).
    pub text_on_accent: [u8; 4],
    /// Warning text colour (`[r, g, b, a]`).
    pub text_warn: [u8; 4],
    /// Error text colour (`[r, g, b, a]`).
    pub text_error: [u8; 4],
    /// Success/ok text colour (`[r, g, b, a]`).
    pub text_ok: [u8; 4],
    /// `ratatui` TUI header foreground.
    pub tui_header_fg: Color,
    /// `ratatui` TUI header background.
    pub tui_header_bg: Color,
    /// `ratatui` TUI primary foreground.
    pub tui_text_primary: Color,
    /// `ratatui` TUI muted foreground.
    pub tui_text_muted: Color,
    /// `ratatui` TUI accent foreground.
    pub tui_text_accent: Color,
    /// `ratatui` TUI warning foreground.
    pub tui_text_warn: Color,
    /// `ratatui` TUI success/ok foreground.
    pub tui_text_ok: Color,
    /// `ratatui` TUI foreground on accent surfaces.
    pub tui_text_on_accent: Color,
    /// `ratatui` TUI selected row background.
    pub tui_row_selected_bg: Color,
    /// `ratatui` TUI selected row foreground.
    pub tui_row_selected_fg: Color,
    /// `ratatui` TUI error banner background.
    pub tui_banner_err_bg: Color,
    /// `ratatui` TUI warning banner background.
    pub tui_banner_warn_bg: Color,
    /// `ratatui` TUI info banner background.
    pub tui_banner_info_bg: Color,
    /// `ratatui` TUI success banner background.
    pub tui_banner_ok_bg: Color,
}

const fn rgba_u8(rgba: Rgba) -> [u8; 4] {
    [rgba.r, rgba.g, rgba.b, rgba.a]
}

fn tinted_banner(tint: Rgba, base: Rgba, tint_alpha: f32) -> Rgba {
    tint.with_alpha(tint_alpha).over(base).with_alpha(0.95)
}

impl OverlayPalette {
    /// Convert an `ouro_theme::Rgba` into an opaque `ratatui::style::Color::Rgb`.
    #[must_use]
    pub const fn rgba_to_tui_rgb(rgba: Rgba) -> Color {
        Color::Rgb(rgba.r, rgba.g, rgba.b)
    }

    /// Convert an `ouro_theme::Rgba` into Sugarloaf sRGB `[f32; 4]`.
    #[must_use]
    pub fn srgb_f32(rgba: Rgba) -> [f32; 4] {
        rgba.to_srgb_f32()
    }

    /// Derive an [`OverlayPalette`] from a resolved [`ouro_theme::Theme`].
    #[must_use]
    pub fn from_theme(theme: &Theme) -> Self {
        let base_ink = theme.palette.ink;
        let ok_rgba = theme.ansi.get(2).unwrap_or(theme.color.status);
        let warn_rgba = theme.palette.warning;
        let err_rgba = theme.palette.danger;

        let banner_warn = tinted_banner(warn_rgba, base_ink, 0.24);
        let banner_err = tinted_banner(err_rgba, base_ink, 0.24);
        let banner_ok = tinted_banner(ok_rgba, base_ink, 0.24);
        let banner_info = tinted_banner(theme.color.status, base_ink, 0.20);

        let tui_muted = theme.color.text_muted.over(base_ink);
        let tui_selected = theme.color.row_current.over(base_ink);
        let tui_header_surface = theme.color.card.over(base_ink);

        Self {
            sidebar_bg: Self::srgb_f32(theme.color.panel),
            sidebar_active_bg: Self::srgb_f32(theme.color.row_current),
            palette_bg: Self::srgb_f32(theme.color.panel),
            palette_border: Self::srgb_f32(theme.color.panel_border),
            panel_bg: Self::srgb_f32(theme.color.panel),
            panel_border: Self::srgb_f32(theme.color.panel_border),
            tab_active_bg: Self::srgb_f32(theme.color.chip_active),
            tab_idle_bg: Self::srgb_f32(theme.color.chip),
            row_selected_bg: Self::srgb_f32(theme.color.row_current),
            filter_bg: Self::srgb_f32(theme.color.entry),
            detail_bg: Self::srgb_f32(theme.color.card),
            banner_warn_bg: Self::srgb_f32(banner_warn),
            banner_err_bg: Self::srgb_f32(banner_err),
            banner_ok_bg: Self::srgb_f32(banner_ok),
            banner_info_bg: Self::srgb_f32(banner_info),
            confirm_bg: Self::srgb_f32(theme.color.panel.with_alpha(0.98)),
            confirm_border: Self::srgb_f32(warn_rgba.with_alpha(0.95)),
            text_primary: rgba_u8(theme.color.text),
            text_muted: rgba_u8(theme.color.text_muted),
            text_accent: rgba_u8(theme.color.status),
            text_on_accent: rgba_u8(theme.color.text_on_accent),
            text_warn: rgba_u8(warn_rgba),
            text_error: rgba_u8(err_rgba),
            text_ok: rgba_u8(ok_rgba),
            tui_header_fg: Self::rgba_to_tui_rgb(theme.color.text),
            tui_header_bg: Self::rgba_to_tui_rgb(tui_header_surface),
            tui_text_primary: Self::rgba_to_tui_rgb(theme.color.text),
            tui_text_muted: Self::rgba_to_tui_rgb(tui_muted),
            tui_text_accent: Self::rgba_to_tui_rgb(theme.color.status),
            tui_text_warn: Self::rgba_to_tui_rgb(warn_rgba),
            tui_text_ok: Self::rgba_to_tui_rgb(ok_rgba),
            tui_text_on_accent: Self::rgba_to_tui_rgb(theme.color.text_on_accent),
            tui_row_selected_bg: Self::rgba_to_tui_rgb(tui_selected),
            tui_row_selected_fg: Self::rgba_to_tui_rgb(theme.color.text),
            tui_banner_err_bg: Self::rgba_to_tui_rgb(banner_err),
            tui_banner_warn_bg: Self::rgba_to_tui_rgb(banner_warn),
            tui_banner_info_bg: Self::rgba_to_tui_rgb(banner_info),
            tui_banner_ok_bg: Self::rgba_to_tui_rgb(banner_ok),
        }
    }

    /// Return the default MoinsTech 2026 overlay palette.
    #[must_use]
    pub fn moinstech() -> Self {
        Self::from_theme(&moinstech())
    }
}

fn fallback_result(code: &'static str, notice: &'static str) -> ThemeLoadResult {
    tracing::warn!(
        component = COMPONENT,
        error_code = code,
        "ourio_theme_fallback_moinstech"
    );
    let theme = moinstech();
    ThemeLoadResult {
        palette: OverlayPalette::from_theme(&theme),
        fingerprint: theme.fingerprint(),
        status: ThemeLoadStatus::FallbackNotice(code),
        notice: Some(notice),
    }
}

fn map_fs_error(err: &SettingsError) -> (&'static str, &'static str) {
    match err {
        SettingsError::UnsafePath => ("theme_path_unsafe", NOTICE_PATH_UNSAFE),
        SettingsError::OwnerOrMode => ("theme_owner_or_mode", NOTICE_OWNER_OR_MODE),
        SettingsError::TooLarge => ("theme_too_large", NOTICE_TOO_LARGE),
        SettingsError::InvalidUtf8 => ("theme_invalid_utf8", NOTICE_INVALID_UTF8),
        _ => ("theme_io_error", NOTICE_IO_ERROR),
    }
}

fn try_load_from_dir(
    dir: &Path,
    logical_label: &str,
    from_shared_ouro_dir: bool,
) -> Option<ThemeLoadResult> {
    match read_guarded(dir, THEME_FILE_NAME, MAX_THEME_FILE_BYTES) {
        Ok(GuardedRead::Missing) => None,
        Ok(GuardedRead::Content {
            writable_by_others: true,
            ..
        }) => Some(fallback_result(
            "theme_writable_by_others",
            NOTICE_OWNER_OR_MODE,
        )),
        Ok(GuardedRead::Content {
            text,
            writable_by_others: false,
        }) => match load_toml_with_override(
            MOINSTECH_TOML,
            &text,
            ThemeSource::File(logical_label.to_owned()),
            ContrastCheckMode::Warn,
        ) {
            Ok(outcome) => {
                if !outcome.warnings.is_empty() {
                    tracing::debug!(
                        component = COMPONENT,
                        warning_count = outcome.warnings.len(),
                        "ourio_theme_loaded_with_warnings"
                    );
                }
                Some(ThemeLoadResult {
                    palette: OverlayPalette::from_theme(&outcome.theme),
                    fingerprint: outcome.theme.fingerprint(),
                    status: ThemeLoadStatus::LoadedLocal {
                        from_shared_ouro_dir,
                    },
                    notice: None,
                })
            }
            Err(_) => Some(fallback_result("theme_parse_error", NOTICE_PARSE_ERROR)),
        },
        Err(err) => {
            let (code, notice) = map_fs_error(&err);
            Some(fallback_result(code, notice))
        }
    }
}

/// Load the overlay theme from `$XDG_CONFIG_HOME/ourio/theme.toml`, falling back
/// to `$XDG_CONFIG_HOME/ouro/theme.toml`, then embedded `ouro_theme::moinstech()`.
#[must_use]
pub fn load_overlay_theme(ourio_dir: &Path) -> ThemeLoadResult {
    let shared_ouro_dir = ourio_dir.parent().map(|parent| parent.join("ouro"));
    load_overlay_theme_from_dirs(ourio_dir, shared_ouro_dir.as_deref())
}

/// Load the overlay theme given explicit `ourio_dir` and optional `shared_ouro_dir`.
#[must_use]
pub fn load_overlay_theme_from_dirs(
    ourio_dir: &Path,
    shared_ouro_dir: Option<&Path>,
) -> ThemeLoadResult {
    if let Some(result) = try_load_from_dir(ourio_dir, "ourio/theme.toml", false) {
        return result;
    }
    if let Some(ouro_dir) = shared_ouro_dir {
        if let Some(result) = try_load_from_dir(ouro_dir, "ouro/theme.toml", true) {
            return result;
        }
    }
    let theme = moinstech();
    ThemeLoadResult {
        palette: OverlayPalette::from_theme(&theme),
        fingerprint: theme.fingerprint(),
        status: ThemeLoadStatus::Embedded,
        notice: None,
    }
}

#[cfg(test)]
#[path = "theme_tokens_tests.rs"]
mod tests;
