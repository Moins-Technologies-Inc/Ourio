//! Integration tests for Wayland/Hyprland Quake dropdown layout and state machine.

use ourio_runner::{
    CompositorHint, ExclusiveInsets, HyprlandDispatchSpec, KeyboardInteractivity, LayerShellLayer,
    MonitorGeometry, QuakeAction, QuakeAnchor, QuakeConfig, QuakeController, QuakeLayout,
    QuakeVisibility, RunnerError,
};

fn primary_monitor() -> MonitorGeometry {
    MonitorGeometry {
        id: "DP-1".to_owned(),
        x: 0,
        y: 0,
        width_px: 1920,
        height_px: 1080,
        scale_factor_millis: 1000,
        exclusive_insets: ExclusiveInsets {
            top: 32,
            bottom: 0,
            left: 0,
            right: 0,
        },
        focused: false,
        primary: true,
    }
}

fn secondary_focused_monitor() -> MonitorGeometry {
    MonitorGeometry {
        id: "DP-2".to_owned(),
        x: 1920,
        y: 0,
        width_px: 2560,
        height_px: 1440,
        scale_factor_millis: 1250,
        exclusive_insets: ExclusiveInsets {
            top: 40,
            bottom: 20,
            left: 10,
            right: 10,
        },
        focused: true,
        primary: false,
    }
}

#[test]
fn config_rejects_width_below_10_or_above_100() {
    let low = QuakeConfig {
        width_percent: 9,
        ..QuakeConfig::default()
    };
    assert_eq!(
        low.validate(),
        Err(RunnerError::InvalidWidthPercent { value: 9 })
    );

    let high = QuakeConfig {
        width_percent: 101,
        ..QuakeConfig::default()
    };
    assert_eq!(
        high.validate(),
        Err(RunnerError::InvalidWidthPercent { value: 101 })
    );
}

#[test]
fn config_rejects_height_below_10_or_above_100() {
    let low = QuakeConfig {
        height_percent: 0,
        ..QuakeConfig::default()
    };
    assert_eq!(
        low.validate(),
        Err(RunnerError::InvalidHeightPercent { value: 0 })
    );

    let high = QuakeConfig {
        height_percent: 105,
        ..QuakeConfig::default()
    };
    assert_eq!(
        high.validate(),
        Err(RunnerError::InvalidHeightPercent { value: 105 })
    );
}

#[test]
fn reduced_motion_forces_zero_effective_animation_ms() {
    let mut cfg = QuakeConfig {
        animation_ms: 180,
        reduced_motion: false,
        ..QuakeConfig::default()
    };
    assert_eq!(cfg.effective_animation_ms(), 180);

    cfg.reduced_motion = true;
    assert_eq!(cfg.effective_animation_ms(), 0);
}

#[test]
fn layout_computes_exact_bounds_respecting_exclusive_insets_and_top_margin() {
    let cfg = QuakeConfig {
        enabled: true,
        width_percent: 80,
        height_percent: 50,
        top_margin_px: 16,
        anchor: QuakeAnchor::Top,
        hide_on_focus_loss: true,
        animation_ms: 120,
        reduced_motion: false,
        compositor_hint: CompositorHint::WaylandLayerShell,
        special_workspace_name: "ourio-quake".to_owned(),
    };
    let mon = primary_monitor();
    let layout = QuakeLayout::compute(&cfg, &mon).unwrap();

    // Usable area: 1920 x (1080 - 32) = 1920 x 1048
    // 80% of 1920 = 1536, 50% of 1048 = 524
    // Centered x = (1920 - 1536) / 2 = 192
    // y = 0 + 32 (exclusive top) + 16 (top_margin) = 48
    assert_eq!(layout.monitor_id, "DP-1");
    assert_eq!(layout.width_px, 1536);
    assert_eq!(layout.height_px, 524);
    assert_eq!(layout.x, 192);
    assert_eq!(layout.y, 48);
    assert_eq!(layout.margin_top_px, 48);
    assert_eq!(layout.margin_left_px, 192);
    assert_eq!(layout.exclusive_zone, 0);
    assert_eq!(layout.animation_ms, 120);
}

#[test]
fn layout_clamps_excessive_top_margin_within_monitor_bounds() {
    let cfg = QuakeConfig {
        width_percent: 100,
        height_percent: 80,
        top_margin_px: 900,
        ..QuakeConfig::default()
    };
    let mon = primary_monitor();
    let layout = QuakeLayout::compute(&cfg, &mon).unwrap();

    assert!(layout.y >= mon.y + mon.exclusive_insets.top as i32);
    assert!(layout.y + layout.height_px as i32 <= mon.y + mon.height_px as i32);
    assert!(layout.height_px >= 1);
}

#[test]
fn multi_monitor_selection_prefers_explicit_then_focused_then_primary() {
    let monitors = vec![primary_monitor(), secondary_focused_monitor()];

    let explicit = QuakeLayout::select_active_monitor(&monitors, Some("DP-1")).unwrap();
    assert_eq!(explicit.id, "DP-1");

    let focused = QuakeLayout::select_active_monitor(&monitors, None).unwrap();
    assert_eq!(focused.id, "DP-2");

    let only_primary = vec![primary_monitor()];
    let primary = QuakeLayout::select_active_monitor(&only_primary, None).unwrap();
    assert_eq!(primary.id, "DP-1");

    assert_eq!(
        QuakeLayout::select_active_monitor(&[], None),
        Err(RunnerError::NoMonitorsAvailable)
    );
    assert_eq!(
        QuakeLayout::select_active_monitor(&monitors, Some("HDMI-9")),
        Err(RunnerError::MonitorNotFound {
            monitor_id: "HDMI-9".to_owned()
        })
    );
}

#[test]
fn controller_wayland_layer_shell_toggle_and_focus_handoff() {
    let cfg = QuakeConfig {
        compositor_hint: CompositorHint::WaylandLayerShell,
        hide_on_focus_loss: true,
        ..QuakeConfig::default()
    };
    let mut ctrl = QuakeController::new(cfg).unwrap();
    let monitors = vec![primary_monitor(), secondary_focused_monitor()];

    assert_eq!(ctrl.visibility(), QuakeVisibility::Hidden);

    let show_actions = ctrl
        .toggle(&monitors, None, Some("win-editor-42".to_owned()))
        .unwrap();
    assert_eq!(ctrl.visibility(), QuakeVisibility::Visible);
    assert_eq!(ctrl.active_monitor_id(), Some("DP-2"));
    assert_eq!(ctrl.previous_focused_window(), Some("win-editor-42"));

    assert_eq!(show_actions.len(), 2);
    match &show_actions[0] {
        QuakeAction::ConfigureLayerShell(spec) => {
            assert_eq!(spec.output_id, "DP-2");
            assert_eq!(spec.layer, LayerShellLayer::Overlay);
            assert_eq!(
                spec.keyboard_interactivity,
                KeyboardInteractivity::Exclusive
            );
            assert!(spec.visible);
            assert!(spec.layout.x >= 1920);
        }
        other => panic!("expected ConfigureLayerShell, got {other:?}"),
    }
    assert_eq!(
        show_actions[1],
        QuakeAction::FocusTerminal {
            monitor_id: "DP-2".to_owned()
        }
    );

    // Explicit toggle hide restores previous focus
    let hide_actions = ctrl.toggle(&monitors, None, None).unwrap();
    assert_eq!(ctrl.visibility(), QuakeVisibility::Hidden);
    assert_eq!(ctrl.previous_focused_window(), None);
    assert_eq!(hide_actions.len(), 2);
    match &hide_actions[0] {
        QuakeAction::ConfigureLayerShell(spec) => {
            assert!(!spec.visible);
            assert_eq!(spec.keyboard_interactivity, KeyboardInteractivity::None);
        }
        other => panic!("expected ConfigureLayerShell hide, got {other:?}"),
    }
    assert_eq!(
        hide_actions[1],
        QuakeAction::RestorePreviousFocus {
            window_id: "win-editor-42".to_owned()
        }
    );
}

#[test]
fn controller_focus_loss_hides_without_stealing_focus_back() {
    let cfg = QuakeConfig {
        compositor_hint: CompositorHint::WaylandLayerShell,
        hide_on_focus_loss: true,
        ..QuakeConfig::default()
    };
    let mut ctrl = QuakeController::new(cfg).unwrap();
    let monitors = vec![primary_monitor()];

    ctrl.show(&monitors, None, Some("win-browser-7".to_owned()))
        .unwrap();
    assert!(ctrl.is_visible());

    let actions = ctrl.on_focus_lost();
    assert!(!ctrl.is_visible());
    assert!(
        !actions
            .iter()
            .any(|a| matches!(a, QuakeAction::RestorePreviousFocus { .. })),
        "focus loss must not steal focus back to previous window"
    );
    assert_eq!(actions.len(), 1);
}

#[test]
fn controller_hyprland_special_workspace_emits_ipc_dispatch_specs() {
    let cfg = QuakeConfig {
        compositor_hint: CompositorHint::HyprlandSpecialWorkspace,
        special_workspace_name: "ourio-quake".to_owned(),
        ..QuakeConfig::default()
    };
    let mut ctrl = QuakeController::new(cfg).unwrap();
    let monitors = vec![primary_monitor()];

    let show_actions = ctrl
        .show(&monitors, None, Some("win-prev".to_owned()))
        .unwrap();
    assert!(ctrl.is_visible());
    assert_eq!(
        show_actions[0],
        QuakeAction::HyprlandDispatch(HyprlandDispatchSpec {
            dispatcher: "togglespecialworkspace".to_owned(),
            arg: "ourio-quake".to_owned(),
        })
    );
    assert_eq!(
        show_actions[0],
        QuakeAction::HyprlandDispatch(HyprlandDispatchSpec::new(
            "togglespecialworkspace",
            "ourio-quake"
        ))
    );
    if let QuakeAction::HyprlandDispatch(spec) = &show_actions[0] {
        assert_eq!(
            spec.to_hyprctl_args(),
            vec!["dispatch", "togglespecialworkspace", "ourio-quake"]
        );
    }

    let hide_actions = ctrl.hide();
    assert!(!ctrl.is_visible());
    assert_eq!(
        hide_actions[0],
        QuakeAction::HyprlandDispatch(HyprlandDispatchSpec::new(
            "togglespecialworkspace",
            "ourio-quake"
        ))
    );
    assert_eq!(
        hide_actions[1],
        QuakeAction::RestorePreviousFocus {
            window_id: "win-prev".to_owned()
        }
    );
}

#[test]
fn controller_disabled_config_is_noop() {
    let cfg = QuakeConfig {
        enabled: false,
        ..QuakeConfig::default()
    };
    let mut ctrl = QuakeController::new(cfg).unwrap();
    let monitors = vec![primary_monitor()];

    let actions = ctrl.toggle(&monitors, None, None).unwrap();
    assert_eq!(actions, vec![QuakeAction::NoOp]);
    assert!(!ctrl.is_visible());
}

#[test]
fn layout_supports_bottom_left_and_right_anchors_within_bounds() {
    let mon = secondary_focused_monitor();
    for anchor in [QuakeAnchor::Bottom, QuakeAnchor::Left, QuakeAnchor::Right] {
        let cfg = QuakeConfig {
            width_percent: 40,
            height_percent: 40,
            top_margin_px: 12,
            anchor,
            ..QuakeConfig::default()
        };
        let layout = QuakeLayout::compute(&cfg, &mon).unwrap();
        assert_eq!(layout.anchor, anchor);
        assert!(layout.x >= mon.x);
        assert!(layout.y >= mon.y);
        assert!(layout.x + layout.width_px as i32 <= mon.x + mon.width_px as i32);
        assert!(layout.y + layout.height_px as i32 <= mon.y + mon.height_px as i32);
    }
}

#[test]
fn controller_ignores_focus_loss_when_disabled() {
    let cfg = QuakeConfig {
        hide_on_focus_loss: false,
        ..QuakeConfig::default()
    };
    let mut ctrl = QuakeController::new(cfg).unwrap();
    let monitors = vec![primary_monitor()];

    ctrl.show(&monitors, None, Some("win-1".to_owned()))
        .unwrap();
    let actions = ctrl.on_focus_lost();
    assert!(actions.is_empty());
    assert!(ctrl.is_visible());
}

#[test]
fn config_and_monitor_validation_reject_invalid_inputs() {
    let bad_hypr = QuakeConfig {
        compositor_hint: CompositorHint::HyprlandSpecialWorkspace,
        special_workspace_name: "   ".to_owned(),
        ..QuakeConfig::default()
    };
    assert_eq!(
        bad_hypr.validate(),
        Err(RunnerError::EmptyIdentifier {
            field: "special_workspace_name"
        })
    );

    let zero_mon = MonitorGeometry {
        width_px: 0,
        ..primary_monitor()
    };
    assert_eq!(
        QuakeLayout::compute(&QuakeConfig::default(), &zero_mon),
        Err(RunnerError::InvalidMonitorDimensions {
            monitor_id: "DP-1".to_owned(),
            width_px: 0,
            height_px: 1080,
        })
    );
}

#[test]
fn f3_layout_clamps_insets_exceeding_monitor_dimensions_for_all_anchors() {
    let mon = MonitorGeometry {
        id: "DP-1".to_owned(),
        x: 100,
        y: 50,
        width_px: 800,
        height_px: 600,
        scale_factor_millis: 1000,
        exclusive_insets: ExclusiveInsets {
            top: 900,
            bottom: 700,
            left: 1200,
            right: 900,
        },
        focused: true,
        primary: true,
    };

    for anchor in [
        QuakeAnchor::Top,
        QuakeAnchor::Bottom,
        QuakeAnchor::Left,
        QuakeAnchor::Right,
    ] {
        let cfg = QuakeConfig {
            anchor,
            top_margin_px: 500,
            ..QuakeConfig::default()
        };
        let layout = QuakeLayout::compute(&cfg, &mon).unwrap();
        assert!(layout.x >= mon.x, "anchor {anchor:?}: x out of bounds");
        assert!(layout.y >= mon.y, "anchor {anchor:?}: y out of bounds");
        assert!(
            layout.x + layout.width_px as i32 <= mon.x + mon.width_px as i32,
            "anchor {anchor:?}: right edge out of bounds"
        );
        assert!(
            layout.y + layout.height_px as i32 <= mon.y + mon.height_px as i32,
            "anchor {anchor:?}: bottom edge out of bounds"
        );
        assert_eq!(
            layout.margin_left_px + layout.width_px + layout.margin_right_px,
            mon.width_px,
            "anchor {anchor:?}: horizontal margins + width != monitor width"
        );
        assert_eq!(
            layout.margin_top_px + layout.height_px + layout.margin_bottom_px,
            mon.height_px,
            "anchor {anchor:?}: vertical margins + height != monitor height"
        );
    }
}

#[test]
fn f3_monitor_validation_rejects_zero_scale_and_i32_overflow() {
    let zero_scale = MonitorGeometry {
        scale_factor_millis: 0,
        ..primary_monitor()
    };
    assert!(zero_scale.validate().is_err());

    let overflow_x = MonitorGeometry {
        x: i32::MAX - 10,
        width_px: 100,
        ..primary_monitor()
    };
    assert!(overflow_x.validate().is_err());
}

#[test]
fn f4_validation_rejects_unsafe_workspace_and_monitor_identifiers() {
    for bad in [
        "quake;exec evil",
        "quake name",
        "quake\nnext",
        "--batch",
        "-leading-dash",
        &"a".repeat(65),
    ] {
        let cfg = QuakeConfig {
            compositor_hint: CompositorHint::HyprlandSpecialWorkspace,
            special_workspace_name: bad.to_owned(),
            ..QuakeConfig::default()
        };
        assert!(
            cfg.validate().is_err(),
            "expected invalid workspace name: {bad:?}"
        );

        let mon = MonitorGeometry {
            id: bad.to_owned(),
            ..primary_monitor()
        };
        assert!(
            mon.validate().is_err(),
            "expected invalid monitor id: {bad:?}"
        );
    }
}

#[test]
fn f4_hyprland_show_while_visible_does_not_reemit_toggle_and_hide_uses_opened_backend() {
    let cfg = QuakeConfig {
        compositor_hint: CompositorHint::HyprlandSpecialWorkspace,
        special_workspace_name: "quake_ws".to_owned(),
        ..QuakeConfig::default()
    };
    let mut ctrl = QuakeController::new(cfg).unwrap();
    let monitors = vec![primary_monitor(), secondary_focused_monitor()];

    let first_show = ctrl
        .show(&monitors, Some("DP-1"), Some("win-1".to_owned()))
        .unwrap();
    assert!(
        first_show
            .iter()
            .any(|a| matches!(a, QuakeAction::HyprlandDispatch(_)))
    );

    // Second show while already Visible must NOT emit togglespecialworkspace again
    let second_show = ctrl.show(&monitors, Some("DP-1"), None).unwrap();
    assert!(
        !second_show
            .iter()
            .any(|a| matches!(a, QuakeAction::HyprlandDispatch(_))),
        "second show while visible must not toggle Hyprland special workspace closed"
    );
    assert_eq!(
        second_show,
        vec![QuakeAction::FocusTerminal {
            monitor_id: "DP-1".to_owned()
        }]
    );

    // Changing config to disabled + WaylandLayerShell while Visible must still allow toggle() to tear down Hyprland workspace
    let updated = QuakeConfig {
        enabled: false,
        compositor_hint: CompositorHint::WaylandLayerShell,
        special_workspace_name: "other_ws".to_owned(),
        ..QuakeConfig::default()
    };
    ctrl.update_config(updated).unwrap();
    let hide_actions = ctrl.toggle(&monitors, None, None).unwrap();
    assert!(!ctrl.is_visible());
    assert_eq!(
        hide_actions[0],
        QuakeAction::HyprlandDispatch(HyprlandDispatchSpec::new(
            "togglespecialworkspace",
            "quake_ws"
        ))
    );
}

#[test]
fn f7_controller_clears_active_monitor_ignores_blank_window_and_refocuses_unfocused_visible() {
    let cfg = QuakeConfig {
        hide_on_focus_loss: false,
        ..QuakeConfig::default()
    };
    let mut ctrl = QuakeController::new(cfg).unwrap();
    let monitors = vec![primary_monitor()];

    ctrl.show(&monitors, None, Some("   ".to_owned())).unwrap();
    assert_eq!(ctrl.previous_focused_window(), None);
    assert_eq!(ctrl.active_monitor_id(), Some("DP-1"));

    // Focus lost with hide_on_focus_loss == false keeps dropdown visible but unfocused
    assert!(ctrl.on_focus_lost().is_empty());
    assert!(ctrl.is_visible());

    // Toggle while visible & unfocused should re-focus rather than hide
    let refocus = ctrl.toggle(&monitors, None, None).unwrap();
    assert!(ctrl.is_visible());
    assert_eq!(
        refocus,
        vec![QuakeAction::FocusTerminal {
            monitor_id: "DP-1".to_owned()
        }]
    );

    // Next toggle (now focused) hides and clears active_monitor_id
    let _ = ctrl.toggle(&monitors, None, None).unwrap();
    assert!(!ctrl.is_visible());
    assert_eq!(ctrl.active_monitor_id(), None);
    assert!(ctrl.last_layout().is_some());
}

#[test]
fn f4_wayland_show_while_visible_updates_geometry_only_on_monitor_change() {
    let mut ctrl = QuakeController::new(QuakeConfig::default()).unwrap();
    let monitors = vec![primary_monitor(), secondary_focused_monitor()];

    let first = ctrl.show(&monitors, Some("DP-1"), None).unwrap();
    assert_eq!(first.len(), 2);
    assert_eq!(ctrl.last_layout().unwrap().monitor_id, "DP-1");

    // Same monitor while visible -> only FocusTerminal
    let same = ctrl.show(&monitors, Some("DP-1"), None).unwrap();
    assert_eq!(
        same,
        vec![QuakeAction::FocusTerminal {
            monitor_id: "DP-1".to_owned()
        }]
    );

    // Different monitor while visible -> ConfigureLayerShell + FocusTerminal
    let moved = ctrl.show(&monitors, Some("DP-2"), None).unwrap();
    assert_eq!(moved.len(), 2);
    assert!(matches!(moved[0], QuakeAction::ConfigureLayerShell(_)));
    assert_eq!(ctrl.last_layout().unwrap().monitor_id, "DP-2");
}

#[test]
fn r2_b3_wayland_show_while_visible_reconfigures_when_layout_changes_on_same_monitor() {
    let mut ctrl = QuakeController::new(QuakeConfig::default()).unwrap();
    let monitors = vec![primary_monitor()];

    let first = ctrl.show(&monitors, Some("DP-1"), None).unwrap();
    assert_eq!(first.len(), 2);
    let initial_height = ctrl.last_layout().unwrap().height_px;

    // Config change affecting layout on the same monitor while visible -> ConfigureLayerShell + FocusTerminal
    let updated_cfg = QuakeConfig {
        height_percent: 65,
        ..QuakeConfig::default()
    };
    ctrl.update_config(updated_cfg).unwrap();
    let resized = ctrl.show(&monitors, Some("DP-1"), None).unwrap();
    assert_eq!(resized.len(), 2);
    match &resized[0] {
        QuakeAction::ConfigureLayerShell(spec) => {
            assert_eq!(spec.output_id, "DP-1");
            assert!(spec.visible);
            assert!(spec.layout.height_px > initial_height);
        }
        other => panic!("expected ConfigureLayerShell on layout change, got {other:?}"),
    }
    assert_eq!(
        resized[1],
        QuakeAction::FocusTerminal {
            monitor_id: "DP-1".to_owned()
        }
    );

    // Monitor inset change on same monitor while visible -> ConfigureLayerShell + FocusTerminal
    let mut shifted_monitor = primary_monitor();
    shifted_monitor.exclusive_insets.top = 64;
    let shifted = ctrl.show(&[shifted_monitor], Some("DP-1"), None).unwrap();
    assert_eq!(shifted.len(), 2);
    assert!(matches!(shifted[0], QuakeAction::ConfigureLayerShell(_)));
}
