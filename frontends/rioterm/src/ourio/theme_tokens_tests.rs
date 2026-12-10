//! Strict TDD tests for OuroTheme overlay palette mapping, bounded/safe local
//! `theme.toml` loading, fallback notices, live reload, and `--plain` inertness
//! (`Moins-Technologies-Inc/Ourio#112`).

use std::fs;
use std::os::unix::fs::{symlink, DirBuilderExt, PermissionsExt};
use std::path::Path;

use ourio_host::ourio_settings_adapter::{OurioSettings, SettingsStore};
use ourio_host::settings_panel::SettingsPanelState;
use ourio_stack::EffectiveStackMode;
use ratatui::backend::TestBackend;
use ratatui::style::Color;
use ratatui::Terminal;

use super::*;
use crate::ourio::settings_tui_render;
use crate::ourio::startup::OurioStartup;
use crate::ourio::test_support::ScratchConfig;
use crate::ourio::OurioFrontendHost;

fn chmod(path: &Path, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("chmod");
}

fn host_for(cfg: &ScratchConfig, mode: EffectiveStackMode) -> OurioFrontendHost {
    let store = SettingsStore::new(cfg.create_ourio_dir());
    let loaded = store.load().ok();
    OurioFrontendHost::from_startup(OurioStartup {
        mode,
        file_present: loaded.as_ref().is_some_and(|loaded| loaded.file_present),
        settings: loaded.map(|loaded| loaded.settings),
        rejection: None,
        store: Some(store),
        file_writable_by_others: Default::default(),
    })
}

fn active_host_for(cfg: &ScratchConfig) -> OurioFrontendHost {
    host_for(cfg, EffectiveStackMode::FullStack)
}

#[test]
fn moinstech_palette_maps_semantic_tokens_to_srgb_and_tui_rgb() {
    let theme = ouro_theme::moinstech();
    let pal = OverlayPalette::moinstech();

    assert_eq!(pal.sidebar_bg, theme.color.panel.to_srgb_f32());
    assert_eq!(pal.palette_bg, theme.color.panel.to_srgb_f32());
    assert_eq!(pal.panel_bg, theme.color.panel.to_srgb_f32());
    assert_eq!(pal.panel_border, theme.color.panel_border.to_srgb_f32());
    assert_eq!(pal.palette_border, theme.color.panel_border.to_srgb_f32());
    assert_eq!(pal.sidebar_active_bg, theme.color.row_current.to_srgb_f32());
    assert_eq!(pal.row_selected_bg, theme.color.row_current.to_srgb_f32());
    assert_eq!(pal.tab_active_bg, theme.color.chip_active.to_srgb_f32());
    assert_eq!(pal.tab_idle_bg, theme.color.chip.to_srgb_f32());
    assert_eq!(pal.filter_bg, theme.color.entry.to_srgb_f32());
    assert_eq!(pal.detail_bg, theme.color.card.to_srgb_f32());
    assert_eq!(
        pal.confirm_border,
        theme.palette.warning.with_alpha(0.95).to_srgb_f32()
    );

    assert_eq!(
        pal.text_primary,
        [
            theme.color.text.r,
            theme.color.text.g,
            theme.color.text.b,
            theme.color.text.a
        ]
    );
    assert_eq!(
        pal.text_muted,
        [
            theme.color.text_muted.r,
            theme.color.text_muted.g,
            theme.color.text_muted.b,
            theme.color.text_muted.a
        ]
    );
    assert_eq!(
        pal.text_accent,
        [
            theme.color.status.r,
            theme.color.status.g,
            theme.color.status.b,
            theme.color.status.a
        ]
    );
    assert_eq!(
        pal.text_on_accent,
        [
            theme.color.text_on_accent.r,
            theme.color.text_on_accent.g,
            theme.color.text_on_accent.b,
            theme.color.text_on_accent.a
        ]
    );
    assert_eq!(
        pal.text_warn,
        [
            theme.palette.warning.r,
            theme.palette.warning.g,
            theme.palette.warning.b,
            theme.palette.warning.a
        ]
    );

    // TUI colours are concrete Color::Rgb derived from semantic tokens.
    assert_eq!(
        pal.tui_text_accent,
        Color::Rgb(
            theme.color.status.r,
            theme.color.status.g,
            theme.color.status.b
        )
    );
    assert_eq!(
        pal.tui_text_primary,
        Color::Rgb(theme.color.text.r, theme.color.text.g, theme.color.text.b)
    );
    assert!(matches!(pal.tui_header_bg, Color::Rgb(_, _, _)));
    assert!(matches!(pal.tui_row_selected_bg, Color::Rgb(_, _, _)));
}

#[test]
fn custom_toml_override_changes_sugarloaf_rgba_and_tui_rendered_colors() {
    let cfg = ScratchConfig::new("theme-override");
    let custom_toml =
        "[palette]\naccent = \"#00AAFF\"\nink = \"#102030\"\nsurface = \"#182838\"\n";
    let theme_path = cfg.write(THEME_FILE_NAME, custom_toml);
    chmod(&theme_path, 0o600);

    let default_pal = OverlayPalette::moinstech();
    let loaded = load_overlay_theme(&cfg.ourio_dir());
    assert_eq!(
        loaded.status,
        ThemeLoadStatus::LoadedLocal {
            from_shared_ouro_dir: false
        }
    );
    assert!(loaded.notice.is_none());
    assert_ne!(loaded.palette.tab_active_bg, default_pal.tab_active_bg);
    assert_ne!(loaded.palette.panel_bg, default_pal.panel_bg);
    assert_eq!(loaded.palette.text_accent, [0x00, 0xAA, 0xFF, 0xFF]);
    assert_eq!(loaded.palette.tui_text_accent, Color::Rgb(0x00, 0xAA, 0xFF));

    // Render the 2-pane TUI with the custom palette and verify cells use the override colours.
    let settings = OurioSettings::default();
    let mut panel = SettingsPanelState::new(&settings);
    panel.open(&settings);
    let backend = TestBackend::new(120, 32);
    let mut terminal = Terminal::new(backend).expect("create TestBackend");
    terminal
        .draw(|frame| {
            settings_tui_render::render(frame, &mut panel, None, &loaded.palette)
        })
        .expect("render themed tui");
    let buf = terminal.backend().buffer();
    assert_eq!(buf[(0, 0)].bg, loaded.palette.tui_header_bg);
    assert_eq!(buf[(0, 0)].fg, loaded.palette.tui_header_fg);
}

#[test]
fn shared_ouro_dir_fallback_loads_when_ourio_theme_absent_and_ourio_takes_precedence() {
    let cfg = ScratchConfig::new("theme-fallback-dir");
    cfg.create_ourio_dir();
    let ouro_dir = cfg.root().join("ouro");
    fs::DirBuilder::new()
        .mode(0o700)
        .create(&ouro_dir)
        .expect("create ouro dir");
    let shared_path = ouro_dir.join(THEME_FILE_NAME);
    fs::write(&shared_path, "[palette]\naccent = \"#22CC88\"\n")
        .expect("write shared theme");
    chmod(&shared_path, 0o600);

    let from_shared = load_overlay_theme(&cfg.ourio_dir());
    assert_eq!(
        from_shared.status,
        ThemeLoadStatus::LoadedLocal {
            from_shared_ouro_dir: true
        }
    );
    assert_eq!(from_shared.palette.text_accent, [0x22, 0xCC, 0x88, 0xFF]);

    // Adding ourio/theme.toml overrides ouro/theme.toml.
    let local_path = cfg.write(THEME_FILE_NAME, "[palette]\naccent = \"#EE5599\"\n");
    chmod(&local_path, 0o600);
    let from_local = load_overlay_theme(&cfg.ourio_dir());
    assert_eq!(
        from_local.status,
        ThemeLoadStatus::LoadedLocal {
            from_shared_ouro_dir: false
        }
    );
    assert_eq!(from_local.palette.text_accent, [0xEE, 0x55, 0x99, 0xFF]);
}

#[test]
fn malformed_oversized_symlinked_and_writable_theme_fall_back_safely_to_moinstech() {
    let default_pal = OverlayPalette::moinstech();

    // 1. Malformed TOML
    let cfg_bad = ScratchConfig::new("theme-malformed");
    let bad_path = cfg_bad.write(THEME_FILE_NAME, "not valid toml = [[[\n");
    chmod(&bad_path, 0o600);
    let res_bad = load_overlay_theme(&cfg_bad.ourio_dir());
    assert_eq!(res_bad.palette, default_pal);
    assert!(matches!(res_bad.status, ThemeLoadStatus::FallbackNotice(_)));
    let notice_bad = res_bad.notice.expect("malformed theme notice");
    assert!(!notice_bad.contains(cfg_bad.root().to_string_lossy().as_ref()));

    // 2. Oversized (> 256 KiB)
    let cfg_big = ScratchConfig::new("theme-oversized");
    let big_content = "#".repeat((MAX_THEME_FILE_BYTES as usize) + 64);
    let big_path = cfg_big.write(THEME_FILE_NAME, &big_content);
    chmod(&big_path, 0o600);
    let res_big = load_overlay_theme(&cfg_big.ourio_dir());
    assert_eq!(res_big.palette, default_pal);
    assert!(matches!(res_big.status, ThemeLoadStatus::FallbackNotice(_)));
    assert!(res_big.notice.is_some());

    // 3. Symlinked theme.toml
    let cfg_sym = ScratchConfig::new("theme-symlink");
    let target = cfg_sym.root().join("real-theme.toml");
    fs::write(&target, "[palette]\naccent = \"#123456\"\n").expect("write target");
    chmod(&target, 0o600);
    let link = cfg_sym.create_ourio_dir().join(THEME_FILE_NAME);
    symlink(&target, &link).expect("symlink theme");
    let res_sym = load_overlay_theme(&cfg_sym.ourio_dir());
    assert_eq!(res_sym.palette, default_pal);
    assert!(matches!(res_sym.status, ThemeLoadStatus::FallbackNotice(_)));
    assert!(res_sym.notice.is_some());

    // 4. Group/world-writable theme.toml
    let cfg_perm = ScratchConfig::new("theme-writable");
    let perm_path = cfg_perm.write(THEME_FILE_NAME, "[palette]\naccent = \"#123456\"\n");
    chmod(&perm_path, 0o664);
    let res_perm = load_overlay_theme(&cfg_perm.ourio_dir());
    assert_eq!(res_perm.palette, default_pal);
    assert!(matches!(
        res_perm.status,
        ThemeLoadStatus::FallbackNotice(_)
    ));
    assert!(res_perm.notice.is_some());
}

#[test]
fn live_reload_updates_host_palette_on_theme_edit_and_reverts_on_delete() {
    let cfg = ScratchConfig::new("theme-live-reload");
    cfg.create_ourio_dir();
    let mut host = active_host_for(&cfg);
    let default_pal = OverlayPalette::moinstech();
    assert_eq!(*host.overlay_palette(), default_pal);
    assert!(!host.reload_settings(), "no change yet -> no redraw");

    // Write custom theme.toml -> reload_settings returns true and updates palette.
    let path = cfg.write(THEME_FILE_NAME, "[palette]\naccent = \"#33DD77\"\n");
    chmod(&path, 0o600);
    assert!(
        host.reload_settings(),
        "theme.toml edit must request window redraw"
    );
    assert_eq!(host.overlay_palette().text_accent, [0x33, 0xDD, 0x77, 0xFF]);
    assert!(
        !host.reload_settings(),
        "unchanged theme.toml must not trigger redundant redraw"
    );

    // Malformed edit -> falls back to moinstech() with non-blocking notice and redraws.
    fs::write(&path, "broken = [[[\n").expect("write broken");
    assert!(
        host.reload_settings(),
        "fallback to moinstech + notice must redraw"
    );
    assert_eq!(*host.overlay_palette(), default_pal);
    assert!(
        host.settings_notice().is_some(),
        "invalid theme.toml must publish a non-blocking notice"
    );

    // Removing theme.toml clears the notice and keeps moinstech().
    fs::remove_file(&path).expect("remove theme.toml");
    assert!(host.reload_settings(), "clearing notice must redraw");
    assert_eq!(*host.overlay_palette(), default_pal);
    assert!(host.settings_notice().is_none());
}

#[test]
fn plain_mode_ignores_local_theme_override_and_stays_inert() {
    let cfg = ScratchConfig::new("theme-plain");
    let path = cfg.write(THEME_FILE_NAME, "[palette]\naccent = \"#FF00AA\"\n");
    chmod(&path, 0o600);

    let mut host = host_for(&cfg, EffectiveStackMode::Plain);
    assert!(host.is_plain());
    assert!(!host.reload_settings());
    assert_eq!(*host.overlay_palette(), OverlayPalette::moinstech());
    assert!(host.settings_notice().is_none());
}

#[test]
fn watcher_classifies_and_delivers_theme_toml_events_in_ourio_and_shared_ouro_dirs() {
    use std::path::PathBuf;
    use std::sync::mpsc::channel;
    use std::time::Duration;

    use notify::event::{CreateKind, ModifyKind};
    use notify::{Event, EventKind};

    use crate::ourio::watcher::{
        classify, classify_with_shared, OurioSettingsWatcher, WatchSignal,
    };

    let ourio_dir = Path::new("/xdg/ourio");
    let ouro_dir = Path::new("/xdg/ouro");
    let ev_local = Event::new(EventKind::Modify(ModifyKind::Any))
        .add_path(PathBuf::from("/xdg/ourio/theme.toml"));
    assert_eq!(
        classify(&ev_local, ourio_dir),
        Some(WatchSignal::ThemeChanged)
    );

    let ev_shared = Event::new(EventKind::Create(CreateKind::File))
        .add_path(PathBuf::from("/xdg/ouro/theme.toml"));
    assert_eq!(
        classify_with_shared(&ev_shared, ourio_dir, Some(ouro_dir)),
        Some(WatchSignal::ThemeChanged)
    );
    assert_eq!(
        classify_with_shared(&ev_shared, ourio_dir, None),
        None,
        "shared dir ignored when not configured"
    );

    // Real inotify delivery on ScratchConfig
    let cfg = ScratchConfig::new("theme-watch-live");
    let (tx, rx) = channel();
    let _watcher = OurioSettingsWatcher::start(&cfg.create_ourio_dir(), move |sig| {
        let _ = tx.send(sig);
    })
    .expect("start watcher");
    cfg.write_atomic(THEME_FILE_NAME, "[palette]\naccent = \"#44BBFF\"\n");
    assert_eq!(
        rx.recv_timeout(Duration::from_millis(500)),
        Ok(WatchSignal::ThemeChanged)
    );
}
