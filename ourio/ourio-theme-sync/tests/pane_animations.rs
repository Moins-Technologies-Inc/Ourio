//! Integration tests for deterministic GPU pane transitions, reduced motion, and zero-wakeup idle semantics.

use ourio_theme_sync::animation::{
    AnimationConfig, EasingCurve, PaneRect, PaneTransitionEngine, PaneTransitionSpec,
    ReducedMotionState, TransitionKind,
};
use ourio_theme_sync::error::ThemeSyncError;

fn rect(x: f32, y: f32, w: f32, h: f32) -> PaneRect {
    PaneRect {
        x,
        y,
        width: w,
        height: h,
    }
}

#[test]
fn easing_curves_hit_exact_endpoints_and_are_monotonic() {
    for curve in [
        EasingCurve::Linear,
        EasingCurve::EaseOutCubic,
        EasingCurve::EaseInOutCubic,
        EasingCurve::EaseOutQuart,
    ] {
        assert_eq!(curve.sample(-0.5), 0.0);
        assert_eq!(curve.sample(0.0), 0.0);
        assert_eq!(curve.sample(1.0), 1.0);
        assert_eq!(curve.sample(1.5), 1.0);

        let mut prev = 0.0_f32;
        for step in 1..=100 {
            let t = step as f32 / 100.0;
            let val = curve.sample(t);
            assert!(
                val >= prev - 1e-6 && val <= 1.0 + 1e-6,
                "curve {curve:?} not monotonic at t={t}: prev={prev}, val={val}"
            );
            prev = val;
        }
    }
}

#[test]
fn reduced_motion_config_flag_snaps_instantly_with_zero_wakeup_idle() {
    let config = AnimationConfig {
        reduced_motion: ReducedMotionState {
            config_reduced_motion: true,
            desktop_reduced_motion: false,
        },
        ..AnimationConfig::default()
    };
    let mut engine = PaneTransitionEngine::new(config).expect("valid config");
    assert!(!engine.needs_redraw());

    let target = rect(100.0, 20.0, 800.0, 600.0);
    let state = engine
        .start_transition(PaneTransitionSpec {
            pane_id: 42,
            kind: TransitionKind::Split,
            from_rect: rect(0.0, 0.0, 400.0, 600.0),
            to_rect: target,
            from_opacity: 0.25,
            to_opacity: 1.0,
            duration_ms: Some(160),
            easing: None,
        })
        .expect("start transition");

    assert!(state.settled);
    assert_eq!(state.progress, 1.0);
    assert_eq!(state.rect, target);
    assert_eq!(state.opacity, 1.0);
    assert_eq!(engine.active_count(), 0);
    assert!(!engine.needs_redraw());

    let tick = engine.advance_frame(engine.frame_interval_us());
    assert_eq!(tick.active_transitions, 0);
    assert_eq!(tick.completed_transitions, 0);
    assert!(!tick.needs_redraw);
}

#[test]
fn desktop_reduced_motion_preference_snaps_instantly_and_midflight_toggle_settles_all() {
    let config = AnimationConfig {
        reduced_motion: ReducedMotionState {
            config_reduced_motion: false,
            desktop_reduced_motion: true,
        },
        ..AnimationConfig::default()
    };
    let mut engine = PaneTransitionEngine::new(config).expect("valid config");
    let target = rect(0.0, 0.0, 1920.0, 1080.0);
    let state = engine
        .start_transition(PaneTransitionSpec {
            pane_id: 7,
            kind: TransitionKind::TabSwitch,
            from_rect: rect(1920.0, 0.0, 1920.0, 1080.0),
            to_rect: target,
            from_opacity: 0.0,
            to_opacity: 1.0,
            duration_ms: Some(180),
            easing: None,
        })
        .expect("start transition");
    assert!(state.settled);
    assert_eq!(state.rect, target);
    assert!(!engine.needs_redraw());

    // Now test toggling reduced motion ON mid-flight.
    let mut live_engine = PaneTransitionEngine::new(AnimationConfig::default()).expect("default");
    let dest = rect(200.0, 100.0, 600.0, 400.0);
    live_engine
        .start_transition(PaneTransitionSpec {
            pane_id: 9,
            kind: TransitionKind::Resize,
            from_rect: rect(0.0, 0.0, 300.0, 400.0),
            to_rect: dest,
            from_opacity: 0.8,
            to_opacity: 1.0,
            duration_ms: Some(200),
            easing: None,
        })
        .expect("start live transition");
    assert!(live_engine.needs_redraw());
    assert_eq!(live_engine.active_count(), 1);

    live_engine.set_reduced_motion(ReducedMotionState {
        config_reduced_motion: false,
        desktop_reduced_motion: true,
    });
    assert!(!live_engine.needs_redraw());
    assert_eq!(live_engine.active_count(), 0);
    let settled = live_engine.visual_state(9).expect("visual state exists");
    assert!(settled.settled);
    assert_eq!(settled.rect, dest);
    assert_eq!(settled.opacity, 1.0);
}

#[test]
fn frame_stepping_at_120hz_interpolates_smoothly_and_reaches_zero_wakeup_idle() {
    let config = AnimationConfig {
        default_duration_ms: 160,
        max_duration_ms: 500,
        max_active_transitions: 32,
        target_refresh_hz: 120,
        easing: EasingCurve::EaseOutCubic,
        reduced_motion: ReducedMotionState::default(),
    };
    let mut engine = PaneTransitionEngine::new(config).expect("valid 120Hz config");
    assert_eq!(engine.frame_interval_us(), 8_333);
    assert!(!engine.needs_redraw());

    let start = rect(0.0, 0.0, 400.0, 600.0);
    let end = rect(400.0, 0.0, 800.0, 600.0);
    let initial = engine
        .start_transition(PaneTransitionSpec {
            pane_id: 1,
            kind: TransitionKind::Focus,
            from_rect: start,
            to_rect: end,
            from_opacity: 0.5,
            to_opacity: 1.0,
            duration_ms: Some(160),
            easing: None,
        })
        .expect("start focus transition");

    assert!(!initial.settled);
    assert_eq!(initial.rect, start);
    assert!(engine.needs_redraw());

    // Step 10 frames at 120Hz (~83.33ms, halfway through 160ms).
    let mid = engine.advance_frames_at_hz(10);
    assert!(mid.needs_redraw);
    assert_eq!(mid.active_transitions, 1);
    let mid_state = engine.visual_state(1).expect("mid visual state");
    assert!(!mid_state.settled);
    assert!(mid_state.rect.x > 200.0 && mid_state.rect.x < 400.0);
    assert!(mid_state.rect.width > 600.0 && mid_state.rect.width < 800.0);
    assert!(mid_state.opacity > 0.75 && mid_state.opacity < 1.0);

    // Step 10 more frames (~166.66ms total > 160ms): must settle cleanly.
    let done = engine.advance_frames_at_hz(10);
    assert!(!done.needs_redraw);
    assert_eq!(done.active_transitions, 0);
    assert_eq!(done.completed_transitions, 1);
    assert!(!engine.needs_redraw());

    let final_state = engine.visual_state(1).expect("final visual state");
    assert!(final_state.settled);
    assert_eq!(final_state.progress, 1.0);
    assert_eq!(final_state.rect, end);
    assert_eq!(final_state.opacity, 1.0);

    // Idle frames must never re-arm redraws.
    let idle = engine.advance_frames_at_hz(60);
    assert!(!idle.needs_redraw);
    assert_eq!(idle.active_transitions, 0);
    assert_eq!(idle.completed_transitions, 0);
}

#[test]
fn bounded_duration_and_active_transition_cap_are_enforced() {
    let config = AnimationConfig {
        default_duration_ms: 100,
        max_duration_ms: 250,
        max_active_transitions: 2,
        target_refresh_hz: 240,
        easing: EasingCurve::Linear,
        reduced_motion: ReducedMotionState::default(),
    };
    let mut engine = PaneTransitionEngine::new(config).expect("valid config");

    // Requesting 5000ms must be clamped to max_duration_ms (250ms).
    engine
        .start_transition(PaneTransitionSpec {
            pane_id: 10,
            kind: TransitionKind::Resize,
            from_rect: rect(0.0, 0.0, 100.0, 100.0),
            to_rect: rect(0.0, 0.0, 200.0, 100.0),
            from_opacity: 1.0,
            to_opacity: 1.0,
            duration_ms: Some(5_000),
            easing: None,
        })
        .expect("pane 10 accepted");

    engine
        .start_transition(PaneTransitionSpec {
            pane_id: 20,
            kind: TransitionKind::Split,
            from_rect: rect(0.0, 0.0, 100.0, 100.0),
            to_rect: rect(100.0, 0.0, 100.0, 100.0),
            from_opacity: 1.0,
            to_opacity: 1.0,
            duration_ms: Some(250),
            easing: None,
        })
        .expect("pane 20 accepted");

    // Updating an already-active pane replaces in-place without tripping the cap.
    engine
        .start_transition(PaneTransitionSpec {
            pane_id: 20,
            kind: TransitionKind::Resize,
            from_rect: rect(100.0, 0.0, 100.0, 100.0),
            to_rect: rect(150.0, 0.0, 150.0, 100.0),
            from_opacity: 1.0,
            to_opacity: 1.0,
            duration_ms: Some(250),
            easing: None,
        })
        .expect("replacing active pane 20 succeeds");
    assert_eq!(engine.active_count(), 2);

    // Adding a third distinct pane exceeds max_active_transitions = 2.
    let err = engine
        .start_transition(PaneTransitionSpec {
            pane_id: 30,
            kind: TransitionKind::Focus,
            from_rect: rect(0.0, 0.0, 50.0, 50.0),
            to_rect: rect(10.0, 10.0, 50.0, 50.0),
            from_opacity: 1.0,
            to_opacity: 1.0,
            duration_ms: Some(100),
            easing: None,
        })
        .unwrap_err();
    assert!(matches!(
        err,
        ThemeSyncError::TransitionCapacityExceeded { max_active: 2 }
    ));

    // Stepping 250_000 us settles the clamped 5000ms -> 250ms transition.
    let done = engine.advance_frame(250_000);
    assert!(!done.needs_redraw);
    assert_eq!(done.completed_transitions, 2);
    assert!(engine.visual_state(10).unwrap().settled);
}

#[test]
fn invalid_animation_config_is_rejected() {
    let bad_hz = AnimationConfig {
        target_refresh_hz: 0,
        ..AnimationConfig::default()
    };
    assert!(matches!(
        PaneTransitionEngine::new(bad_hz),
        Err(ThemeSyncError::InvalidAnimationConfig { .. })
    ));

    let bad_cap = AnimationConfig {
        max_active_transitions: 0,
        ..AnimationConfig::default()
    };
    assert!(matches!(
        PaneTransitionEngine::new(bad_cap),
        Err(ThemeSyncError::InvalidAnimationConfig { .. })
    ));

    let bad_duration = AnimationConfig {
        default_duration_ms: 600,
        max_duration_ms: 500,
        ..AnimationConfig::default()
    };
    assert!(matches!(
        PaneTransitionEngine::new(bad_duration),
        Err(ThemeSyncError::InvalidAnimationConfig { .. })
    ));
}

#[test]
fn start_transition_rejects_non_finite_and_negative_dimensions() {
    let mut engine = PaneTransitionEngine::new(AnimationConfig::default()).expect("default");
    let valid_rect = rect(0.0, 0.0, 400.0, 300.0);

    let bad_specs = [
        PaneTransitionSpec {
            pane_id: 1,
            kind: TransitionKind::Resize,
            from_rect: rect(f32::NAN, 0.0, 100.0, 100.0),
            to_rect: valid_rect,
            from_opacity: 1.0,
            to_opacity: 1.0,
            duration_ms: Some(100),
            easing: None,
        },
        PaneTransitionSpec {
            pane_id: 2,
            kind: TransitionKind::Resize,
            from_rect: valid_rect,
            to_rect: rect(0.0, f32::INFINITY, 100.0, 100.0),
            from_opacity: 1.0,
            to_opacity: 1.0,
            duration_ms: Some(100),
            easing: None,
        },
        PaneTransitionSpec {
            pane_id: 3,
            kind: TransitionKind::Resize,
            from_rect: rect(0.0, 0.0, -10.0, 100.0),
            to_rect: valid_rect,
            from_opacity: 1.0,
            to_opacity: 1.0,
            duration_ms: Some(100),
            easing: None,
        },
        PaneTransitionSpec {
            pane_id: 4,
            kind: TransitionKind::Resize,
            from_rect: valid_rect,
            to_rect: rect(0.0, 0.0, 100.0, -1.0),
            from_opacity: 1.0,
            to_opacity: 1.0,
            duration_ms: Some(100),
            easing: None,
        },
        PaneTransitionSpec {
            pane_id: 5,
            kind: TransitionKind::Focus,
            from_rect: valid_rect,
            to_rect: valid_rect,
            from_opacity: f32::NAN,
            to_opacity: 1.0,
            duration_ms: Some(100),
            easing: None,
        },
        PaneTransitionSpec {
            pane_id: 6,
            kind: TransitionKind::Focus,
            from_rect: valid_rect,
            to_rect: valid_rect,
            from_opacity: 1.0,
            to_opacity: f32::NEG_INFINITY,
            duration_ms: Some(100),
            easing: None,
        },
    ];

    for spec in bad_specs {
        assert!(
            matches!(
                engine.start_transition(spec),
                Err(ThemeSyncError::InvalidAnimationConfig { .. })
            ),
            "expected error for pane {}",
            spec.pane_id
        );
    }
    assert_eq!(engine.active_count(), 0);
    assert!(!engine.needs_redraw());
}

#[test]
fn non_finite_t_and_extreme_endpoints_are_safe_in_easing_and_lerp() {
    for curve in [
        EasingCurve::Linear,
        EasingCurve::EaseOutCubic,
        EasingCurve::EaseInOutCubic,
        EasingCurve::EaseOutQuart,
    ] {
        assert_eq!(curve.sample(f32::NAN), 0.0);
        assert_eq!(curve.sample(f32::INFINITY), 0.0);
        assert_eq!(curve.sample(f32::NEG_INFINITY), 0.0);
    }

    let a = rect(-f32::MAX, -f32::MAX, 0.0, 0.0);
    let b = rect(f32::MAX, f32::MAX, f32::MAX, f32::MAX);
    assert_eq!(a.lerp(b, f32::NAN), a);
    assert_eq!(a.lerp(b, f32::INFINITY), a);
    assert_eq!(a.lerp(b, f32::NEG_INFINITY), a);
    assert_eq!(a.lerp(b, 0.0), a);
    assert_eq!(a.lerp(b, 1.0), b);
    let mid = a.lerp(b, 0.5);
    assert!(
        mid.x.is_finite() && mid.y.is_finite() && mid.width.is_finite() && mid.height.is_finite()
    );

    let c0 = ourio_theme_sync::palette::Rgb8::new(10, 20, 30);
    let c1 = ourio_theme_sync::palette::Rgb8::new(200, 210, 220);
    assert_eq!(c0.lerp(c1, f32::NAN), c0);
    assert_eq!(c0.lerp(c1, f32::INFINITY), c0);
    assert_eq!(c0.lerp(c1, f32::NEG_INFINITY), c0);
    assert_eq!(c0.lerp(c1, 0.0), c0);
    assert_eq!(c0.lerp(c1, 1.0), c1);
}

#[test]
fn remove_pane_clears_active_and_visual_state_and_advance_frames_early_breaks() {
    let mut engine = PaneTransitionEngine::new(AnimationConfig::default()).expect("default");
    engine
        .start_transition(PaneTransitionSpec {
            pane_id: 77,
            kind: TransitionKind::Focus,
            from_rect: rect(0.0, 0.0, 200.0, 200.0),
            to_rect: rect(100.0, 0.0, 200.0, 200.0),
            from_opacity: 0.5,
            to_opacity: 1.0,
            duration_ms: Some(160),
            easing: None,
        })
        .expect("start pane 77");
    assert!(engine.needs_redraw());
    assert!(engine.visual_state(77).is_some());

    let removed = engine.remove_pane(77);
    assert!(removed.is_some());
    assert!(!engine.needs_redraw());
    assert_eq!(engine.active_count(), 0);
    assert!(engine.visual_state(77).is_none());
    assert!(engine.remove_pane(77).is_none());

    // Early-break must prevent spinning u32::MAX iterations when idle.
    let report = engine.advance_frames_at_hz(u32::MAX);
    assert_eq!(report.elapsed_us, 0);
    assert_eq!(report.active_transitions, 0);
    assert_eq!(report.completed_transitions, 0);
    assert!(!report.needs_redraw);
}
