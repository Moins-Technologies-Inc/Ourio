//! OUR-037 Slice A: live application of Ourio settings to the host runtime.

use ourio_host::{OurioHostRuntime, SidebarDock, SidebarMode, WorkspaceHostController};
use ourio_links::DeepLinkError;
use ourio_settings_adapter::{ApplyScope, OurioSettings, SidebarPosition};
use ourio_stack::EffectiveStackMode;
use ourio_theme_sync::animation::{PaneRect, PaneTransitionSpec, TransitionKind};

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn active() -> OurioHostRuntime {
    OurioHostRuntime::from_stack_mode(EffectiveStackMode::FullStack)
}

fn with_ui(edit: impl FnOnce(&mut ourio_settings_adapter::UiSettings)) -> OurioSettings {
    let mut settings = OurioSettings::default();
    edit(&mut settings.terminal.ourio.ui);
    settings
}

fn transition_is_animated(
    runtime: &mut OurioHostRuntime,
) -> Result<bool, Box<dyn std::error::Error>> {
    let rect = PaneRect {
        x: 0.0,
        y: 0.0,
        width: 10.0,
        height: 10.0,
    };
    let engine = runtime.pane_transitions_mut().ok_or("engine present")?;
    let state = engine.start_transition(PaneTransitionSpec {
        pane_id: 7,
        kind: TransitionKind::Focus,
        from_rect: rect,
        to_rect: PaneRect {
            width: 20.0,
            ..rect
        },
        from_opacity: 0.0,
        to_opacity: 1.0,
        duration_ms: Some(200),
        easing: None,
    })?;
    let animated = !state.settled;
    let _ = engine.remove_pane(7);
    Ok(animated)
}

#[test]
fn start_up_settings_are_applied_and_the_sidebar_starts_hidden() -> TestResult {
    let settings = with_ui(|ui| {
        ui.sidebar_position = SidebarPosition::Right;
        ui.sidebar_width_px = 400;
    });
    let runtime = OurioHostRuntime::from_stack_mode_with_settings(
        EffectiveStackMode::FullStack,
        settings.clone(),
    );
    let ws = runtime.workspace().ok_or("active")?;
    assert_eq!(
        ws.sidebar_mode(),
        SidebarMode::Hidden,
        "never covers the PTY at start"
    );
    assert_eq!(ws.sidebar_dock(), SidebarDock::Right);
    assert_eq!(ws.sidebar_width_px(), 400);
    assert!(ws.sidebar_enabled());
    assert!(ws.overview_enabled());
    assert_eq!(runtime.settings(), Some(&settings));

    // The default position "left" also starts hidden.
    let default_runtime = active();
    let ws = default_runtime.workspace().ok_or("active")?;
    assert_eq!(ws.sidebar_mode(), SidebarMode::Hidden);
    assert_eq!(ws.sidebar_dock(), SidebarDock::Left);
    assert_eq!(ws.sidebar_width_px(), 220);
    Ok(())
}

#[test]
fn sidebar_position_and_width_apply_live_without_reopening() -> TestResult {
    let mut runtime = active();
    assert!(runtime.toggle_switcher());

    let changes = runtime.apply_settings_update(with_ui(|ui| {
        ui.sidebar_position = SidebarPosition::Right;
        ui.sidebar_width_px = 480;
    }));
    let keys: Vec<&str> = changes.iter().map(|c| c.key.as_str()).collect();
    assert_eq!(
        keys,
        vec![
            "terminal.ourio.ui.sidebar_position",
            "terminal.ourio.ui.sidebar_width_px"
        ]
    );
    assert!(changes.iter().all(|c| c.apply_scope == ApplyScope::Live));

    let ws = runtime.workspace().ok_or("active")?;
    assert_eq!(ws.sidebar_dock(), SidebarDock::Right);
    assert_eq!(ws.sidebar_width_px(), 480);
    assert_eq!(
        ws.sidebar_mode(),
        SidebarMode::Expanded,
        "an open sidebar stays open"
    );

    runtime
        .apply_settings_update(with_ui(|ui| ui.sidebar_position = SidebarPosition::Left));
    let ws = runtime.workspace().ok_or("active")?;
    assert_eq!(ws.sidebar_dock(), SidebarDock::Left);
    assert_eq!(
        ws.sidebar_width_px(),
        220,
        "an omitted key returns to its default"
    );
    Ok(())
}

#[test]
fn sidebar_hidden_closes_the_sidebar_and_disables_the_toggle() -> TestResult {
    let mut runtime = active();
    assert!(runtime.toggle_switcher());
    assert!(runtime.has_visual_overlay());

    runtime.apply_settings_update(with_ui(|ui| {
        ui.sidebar_position = SidebarPosition::Hidden
    }));
    let ws = runtime.workspace().ok_or("active")?;
    assert!(!ws.sidebar_enabled());
    assert_eq!(ws.sidebar_mode(), SidebarMode::Hidden);
    assert!(!runtime.has_visual_overlay());

    // Ctrl+Shift+B reaches toggle_switcher: it must now be a no-op.
    assert!(!runtime.toggle_switcher());
    assert!(!runtime.toggle_switcher());
    assert_eq!(
        runtime.workspace().ok_or("active")?.sidebar_mode(),
        SidebarMode::Hidden
    );

    // Re-enabling does not reopen it, and the toggle works again.
    runtime.apply_settings_update(OurioSettings::default());
    assert_eq!(
        runtime.workspace().ok_or("active")?.sidebar_mode(),
        SidebarMode::Hidden
    );
    assert!(runtime.toggle_switcher());
    Ok(())
}

#[test]
fn overview_grid_false_closes_and_disables_the_overview() -> TestResult {
    let mut runtime = active();
    assert!(runtime.toggle_overview());
    assert!(runtime.is_overview_open());

    runtime.apply_settings_update(with_ui(|ui| ui.overview_grid = false));
    assert!(!runtime.is_overview_open(), "an open overview is closed");
    assert!(
        !runtime.toggle_overview(),
        "the toggle is a no-op while disabled"
    );
    assert!(!runtime.is_overview_open());
    assert!(!runtime.workspace().ok_or("active")?.overview_enabled());

    runtime.apply_settings_update(OurioSettings::default());
    assert!(
        !runtime.is_overview_open(),
        "re-enabling does not reopen it"
    );
    assert!(runtime.toggle_overview());
    Ok(())
}

#[test]
fn animations_and_reduced_motion_drive_the_transition_engine() -> TestResult {
    let mut runtime = active();
    assert!(transition_is_animated(&mut runtime)?, "defaults animate");

    runtime.apply_settings_update(with_ui(|ui| ui.animations = false));
    assert!(
        !transition_is_animated(&mut runtime)?,
        "animations = false snaps"
    );

    runtime.apply_settings_update(OurioSettings::default());
    assert!(transition_is_animated(&mut runtime)?, "back to animated");

    runtime.apply_settings_update(with_ui(|ui| ui.reduced_motion = true));
    assert!(
        !transition_is_animated(&mut runtime)?,
        "reduced_motion = true snaps"
    );

    let start = OurioHostRuntime::from_stack_mode_with_settings(
        EffectiveStackMode::FullStack,
        with_ui(|ui| ui.animations = false),
    );
    let mut start = start;
    assert!(
        !transition_is_animated(&mut start)?,
        "applied at start-up too"
    );
    Ok(())
}

#[test]
fn secrets_filter_is_stored_but_not_applied_to_the_runner() -> TestResult {
    // Q6: stored only in this slice; wired later with a confirmation path.
    let mut runtime = active();
    let redacting = |runtime: &OurioHostRuntime| {
        runtime
            .runner()
            .map(|runner| runner.privacy().redact_secret_commands)
    };
    assert_eq!(redacting(&runtime), Some(true));

    let mut settings = OurioSettings::default();
    settings.terminal.ourio.atuin.secrets_filter = false;
    let changes = runtime.apply_settings_update(settings);
    assert_eq!(changes.len(), 1, "the value is stored and reported");
    assert!(
        !runtime
            .settings()
            .ok_or("active")?
            .terminal
            .ourio
            .atuin
            .secrets_filter
    );
    assert_eq!(
        redacting(&runtime),
        Some(true),
        "the running filter is not switched off by a file edit"
    );

    // Not at start-up either.
    let mut settings = OurioSettings::default();
    settings.terminal.ourio.atuin.secrets_filter = false;
    let start = OurioHostRuntime::from_stack_mode_with_settings(
        EffectiveStackMode::FullStack,
        settings,
    );
    assert_eq!(redacting(&start), Some(true));
    Ok(())
}

#[test]
fn links_settings_update_the_deep_link_policy_live() {
    let mut runtime = active();
    assert!(runtime.validate_deep_link("ourio://workspace/dev").is_ok());
    assert!(runtime.validate_deep_link("rio://workspace/dev").is_err());

    let mut settings = OurioSettings::default();
    settings.terminal.ourio.links.enable_ourio_scheme = false;
    settings.terminal.ourio.links.enable_rio_compat_scheme = true;
    runtime.apply_settings_update(settings);
    assert!(runtime.validate_deep_link("ourio://workspace/dev").is_err());
    assert!(runtime.validate_deep_link("rio://workspace/dev").is_ok());

    // 300 bytes: under the default limit (512), over a limit of 256.
    let long = format!("ourio://workspace/{}", "a".repeat(282));
    assert_eq!(long.len(), 300);
    let too_long = |runtime: &OurioHostRuntime, max: usize| {
        matches!(
            runtime.validate_deep_link(&long),
            Err(DeepLinkError::UriTooLong { max: got, .. }) if got == max
        )
    };
    runtime.apply_settings_update(OurioSettings::default());
    assert!(
        !too_long(&runtime, 512),
        "300 bytes pass the default length check"
    );

    let mut settings = OurioSettings::default();
    settings.terminal.ourio.links.max_uri_bytes = 256;
    runtime.apply_settings_update(settings);
    assert!(too_long(&runtime, 256), "over the live 256-byte limit");
    assert!(runtime.validate_deep_link("ourio://workspace/dev").is_ok());

    let mut settings = OurioSettings::default();
    settings.terminal.ourio.links.max_uri_bytes = 299;
    runtime.apply_settings_update(settings);
    assert!(
        too_long(&runtime, 299),
        "the limit follows the setting exactly"
    );
}

#[test]
fn every_other_key_is_swapped_into_the_in_memory_settings() -> TestResult {
    let mut runtime = active();
    let mut settings = OurioSettings::default();
    settings.terminal.ourio.recording.enabled = true;
    settings.terminal.ourio.zellij.trust_osc7 = false;
    settings.terminal.ourio.automation.io_timeout_ms = 9000;
    let changes = runtime.apply_settings_update(settings.clone());
    assert_eq!(changes.len(), 3);
    assert_eq!(runtime.settings(), Some(&settings));

    assert!(
        runtime.apply_settings_update(settings).is_empty(),
        "an identical update changes nothing"
    );
    Ok(())
}

#[test]
fn plain_and_plain_fallback_runtimes_ignore_settings_entirely() {
    for mode in [EffectiveStackMode::Plain, EffectiveStackMode::PlainFallback] {
        let mut runtime = OurioHostRuntime::from_stack_mode_with_settings(
            mode,
            with_ui(|ui| ui.sidebar_width_px = 400),
        );
        assert!(runtime.is_plain());
        assert!(runtime.settings().is_none());
        assert!(runtime.workspace().is_none());
        let changes =
            runtime.apply_settings_update(with_ui(|ui| ui.overview_grid = false));
        assert!(changes.is_empty());
        assert!(runtime.settings().is_none());
        assert!(runtime.pane_transitions_mut().is_none());
    }
}

#[test]
fn workspace_controller_defaults_match_the_default_settings() {
    let ws = WorkspaceHostController::new();
    assert_eq!(ws.sidebar_dock(), SidebarDock::Left);
    assert_eq!(ws.sidebar_width_px(), 220);
    assert!(ws.sidebar_enabled());
    assert!(ws.overview_enabled());
}

#[test]
fn settings_notice_is_a_visual_overlay_until_cleared() {
    let mut runtime = active();
    assert!(runtime.settings_notice().is_none());
    assert!(!runtime.has_visual_overlay());

    runtime.set_settings_notice(Some("Ourio settings reload rejected".to_owned()));
    assert_eq!(
        runtime.settings_notice(),
        Some("Ourio settings reload rejected")
    );
    assert!(runtime.has_visual_overlay(), "the notice must be painted");

    runtime.set_settings_notice(None);
    assert!(runtime.settings_notice().is_none());
    assert!(!runtime.has_visual_overlay());
}

#[test]
fn plain_runtime_never_holds_a_settings_notice() {
    let mut runtime = OurioHostRuntime::from_stack_mode(EffectiveStackMode::Plain);
    runtime.set_settings_notice(Some("ignored".to_owned()));
    assert!(runtime.settings_notice().is_none());
    assert!(!runtime.has_visual_overlay());
}
