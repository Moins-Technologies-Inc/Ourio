//! Deterministic GPU pane transition animation state machine with reduced-motion support.
//!
//! Designed for 120Hz+ frame pacing with integer-microsecond time accumulation, bounded
//! durations, a bounded active-transition cap, instant snap-to-target under reduced motion,
//! and a strict zero-wakeup idle contract (`needs_redraw() == false` once settled).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::error::ThemeSyncError;

/// Axis-aligned pane rectangle in logical or physical GPU surface coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PaneRect {
    /// Horizontal origin.
    pub x: f32,
    /// Vertical origin.
    pub y: f32,
    /// Pane width.
    pub width: f32,
    /// Pane height.
    pub height: f32,
}

impl PaneRect {
    /// Linearly interpolates between `self` and `target` at factor `t` clamped to `0.0..=1.0`.
    ///
    /// Non-finite `t` values (`NaN`, `±inf`) return `self`.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_theme_sync::animation::PaneRect;
    ///
    /// let a = PaneRect { x: 0.0, y: 0.0, width: 100.0, height: 100.0 };
    /// let b = PaneRect { x: 100.0, y: 0.0, width: 200.0, height: 100.0 };
    /// let mid = a.lerp(b, 0.5);
    /// assert_eq!(mid.x, 50.0);
    /// assert_eq!(mid.width, 150.0);
    /// ```
    #[must_use]
    pub fn lerp(self, target: Self, t: f32) -> Self {
        if !t.is_finite() || t <= 0.0 {
            return self;
        }
        if t >= 1.0 {
            return target;
        }
        let inv = 1.0 - t;
        Self {
            x: self.x * inv + target.x * t,
            y: self.y * inv + target.y * t,
            width: self.width * inv + target.width * t,
            height: self.height * inv + target.height * t,
        }
    }

    fn is_valid(self) -> bool {
        self.x.is_finite()
            && self.y.is_finite()
            && self.width.is_finite()
            && self.height.is_finite()
            && self.width >= 0.0
            && self.height >= 0.0
    }
}

/// Kind of pane layout or focus transition being animated.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TransitionKind {
    /// Focus highlight / elevation transition.
    Focus,
    /// Pane resize transition.
    Resize,
    /// New pane split entrance transition.
    Split,
    /// Tab switch viewport transition.
    TabSwitch,
}

/// Deterministic easing curves for GPU pane transitions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum EasingCurve {
    /// Constant-velocity linear interpolation.
    Linear,
    /// Smooth deceleration curve suited to high-refresh pane motion.
    #[default]
    EaseOutCubic,
    /// Symmetric accelerate/decelerate curve.
    EaseInOutCubic,
    /// Crisp fast-out quartic deceleration curve.
    EaseOutQuart,
}

impl EasingCurve {
    /// Evaluates the easing curve for normalized time `t`, clamped to `0.0..=1.0`.
    ///
    /// Non-finite `t` values (`NaN`, `±inf`) return `0.0`.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_theme_sync::animation::EasingCurve;
    ///
    /// assert_eq!(EasingCurve::Linear.sample(0.5), 0.5);
    /// assert_eq!(EasingCurve::EaseOutCubic.sample(1.0), 1.0);
    /// ```
    #[must_use]
    pub fn sample(self, t: f32) -> f32 {
        if !t.is_finite() || t <= 0.0 {
            return 0.0;
        }
        if t >= 1.0 {
            return 1.0;
        }
        match self {
            Self::Linear => t,
            Self::EaseOutCubic => {
                let inv = 1.0 - t;
                1.0 - inv * inv * inv
            }
            Self::EaseInOutCubic => {
                if t < 0.5 {
                    4.0 * t * t * t
                } else {
                    let k = -2.0 * t + 2.0;
                    1.0 - (k * k * k) / 2.0
                }
            }
            Self::EaseOutQuart => {
                let inv = 1.0 - t;
                1.0 - inv * inv * inv * inv
            }
        }
    }
}

/// Combined reduced-motion inputs from Ourio config (`ui.reduced_motion`) and desktop settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ReducedMotionState {
    /// Explicit `ui.reduced_motion` setting from Ourio configuration.
    pub config_reduced_motion: bool,
    /// Desktop preference (e.g. `org.freedesktop.appearance` `reduced-motion == 1`).
    pub desktop_reduced_motion: bool,
}

impl ReducedMotionState {
    /// Returns `true` when either configuration or desktop reduced motion is active.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_theme_sync::animation::ReducedMotionState;
    ///
    /// let state = ReducedMotionState {
    ///     config_reduced_motion: false,
    ///     desktop_reduced_motion: true,
    /// };
    /// assert!(state.is_active());
    /// ```
    #[must_use]
    pub const fn is_active(self) -> bool {
        self.config_reduced_motion || self.desktop_reduced_motion
    }
}

/// Bounded configuration for [`PaneTransitionEngine`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnimationConfig {
    /// Default transition duration in milliseconds when a spec omits one.
    pub default_duration_ms: u32,
    /// Hard upper bound on any single transition duration in milliseconds.
    pub max_duration_ms: u32,
    /// Hard upper bound on simultaneously active transitions.
    pub max_active_transitions: usize,
    /// Target display refresh rate in Hz (e.g. `120`, `144`, `240`).
    pub target_refresh_hz: u16,
    /// Default easing curve.
    pub easing: EasingCurve,
    /// Active reduced-motion flags.
    pub reduced_motion: ReducedMotionState,
}

impl Default for AnimationConfig {
    fn default() -> Self {
        Self {
            default_duration_ms: 160,
            max_duration_ms: 500,
            max_active_transitions: 64,
            target_refresh_hz: 120,
            easing: EasingCurve::EaseOutCubic,
            reduced_motion: ReducedMotionState::default(),
        }
    }
}

impl AnimationConfig {
    /// Validates all animation bounds.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_theme_sync::animation::AnimationConfig;
    ///
    /// assert!(AnimationConfig::default().validate().is_ok());
    /// ```
    ///
    /// # Errors
    ///
    /// Returns [`ThemeSyncError::InvalidAnimationConfig`] if `target_refresh_hz == 0`,
    /// `max_active_transitions == 0`, `max_duration_ms == 0`, or
    /// `default_duration_ms > max_duration_ms`.
    pub fn validate(&self) -> Result<(), ThemeSyncError> {
        if self.target_refresh_hz == 0 {
            return Err(ThemeSyncError::InvalidAnimationConfig {
                message: "target_refresh_hz must be at least 1".to_owned(),
            });
        }
        if self.max_active_transitions == 0 {
            return Err(ThemeSyncError::InvalidAnimationConfig {
                message: "max_active_transitions must be at least 1".to_owned(),
            });
        }
        if self.max_duration_ms == 0 {
            return Err(ThemeSyncError::InvalidAnimationConfig {
                message: "max_duration_ms must be at least 1".to_owned(),
            });
        }
        if self.default_duration_ms > self.max_duration_ms {
            return Err(ThemeSyncError::InvalidAnimationConfig {
                message: format!(
                    "default_duration_ms ({}) exceeds max_duration_ms ({})",
                    self.default_duration_ms, self.max_duration_ms
                ),
            });
        }
        Ok(())
    }
}

/// Specification for starting a pane transition.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PaneTransitionSpec {
    /// Unique identifier of the pane being animated.
    pub pane_id: u64,
    /// Transition category.
    pub kind: TransitionKind,
    /// Starting rectangle.
    pub from_rect: PaneRect,
    /// Destination rectangle.
    pub to_rect: PaneRect,
    /// Starting opacity (`0.0..=1.0`).
    pub from_opacity: f32,
    /// Destination opacity (`0.0..=1.0`).
    pub to_opacity: f32,
    /// Optional duration override in milliseconds (clamped to `max_duration_ms`).
    pub duration_ms: Option<u32>,
    /// Optional easing override.
    pub easing: Option<EasingCurve>,
}

/// Current interpolated visual state of a pane.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PaneVisualState {
    /// Pane identifier.
    pub pane_id: u64,
    /// Active or most recent transition kind.
    pub kind: TransitionKind,
    /// Current interpolated rectangle.
    pub rect: PaneRect,
    /// Current interpolated opacity (`0.0..=1.0`).
    pub opacity: f32,
    /// Eased progress in `0.0..=1.0`.
    pub progress: f32,
    /// `true` once the transition has reached its exact destination.
    pub settled: bool,
}

/// Summary returned after advancing the animation state machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameTickReport {
    /// Total microseconds stepped in this call.
    pub elapsed_us: u64,
    /// Transitions still in-flight after stepping.
    pub active_transitions: usize,
    /// Transitions that settled during this call.
    pub completed_transitions: usize,
    /// Whether the renderer must schedule another frame (`false` when idle).
    pub needs_redraw: bool,
}

#[derive(Debug, Clone, Copy)]
struct ActiveTransition {
    kind: TransitionKind,
    from_rect: PaneRect,
    to_rect: PaneRect,
    from_opacity: f32,
    to_opacity: f32,
    elapsed_us: u64,
    duration_us: u64,
    easing: EasingCurve,
}

/// Deterministic GPU pane transition engine with reduced-motion and zero-wakeup idle semantics.
#[derive(Debug)]
pub struct PaneTransitionEngine {
    config: AnimationConfig,
    active: BTreeMap<u64, ActiveTransition>,
    visuals: BTreeMap<u64, PaneVisualState>,
}

impl PaneTransitionEngine {
    /// Constructs a new [`PaneTransitionEngine`] after validating `config`.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_theme_sync::animation::{AnimationConfig, PaneTransitionEngine};
    ///
    /// let engine = PaneTransitionEngine::new(AnimationConfig::default())?;
    /// assert!(!engine.needs_redraw());
    /// # Ok::<(), ourio_theme_sync::error::ThemeSyncError>(())
    /// ```
    ///
    /// # Errors
    ///
    /// Returns [`ThemeSyncError::InvalidAnimationConfig`] if `config` violates bounds.
    pub fn new(config: AnimationConfig) -> Result<Self, ThemeSyncError> {
        config.validate()?;
        Ok(Self {
            config,
            active: BTreeMap::new(),
            visuals: BTreeMap::new(),
        })
    }

    /// Returns the nominal frame interval in microseconds for `target_refresh_hz`.
    #[must_use]
    pub const fn frame_interval_us(&self) -> u64 {
        1_000_000 / self.config.target_refresh_hz as u64
    }

    /// Returns `true` strictly while at least one transition is in-flight.
    ///
    /// Once all transitions have settled (or under reduced motion), this returns `false`
    /// so the render loop sleeps with zero wakeups.
    #[must_use]
    pub fn needs_redraw(&self) -> bool {
        !self.active.is_empty()
    }

    /// Returns the number of currently in-flight transitions.
    #[must_use]
    pub fn active_count(&self) -> usize {
        self.active.len()
    }

    /// Returns the latest visual state for `pane_id`, if known.
    #[must_use]
    pub fn visual_state(&self, pane_id: u64) -> Option<&PaneVisualState> {
        self.visuals.get(&pane_id)
    }

    /// Removes `pane_id` from both active transitions and cached visual states.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_theme_sync::animation::{
    ///     AnimationConfig, PaneRect, PaneTransitionEngine, PaneTransitionSpec, TransitionKind,
    /// };
    ///
    /// let mut engine = PaneTransitionEngine::new(AnimationConfig::default())?;
    /// let rect = PaneRect { x: 0.0, y: 0.0, width: 200.0, height: 100.0 };
    /// engine.start_transition(PaneTransitionSpec {
    ///     pane_id: 1,
    ///     kind: TransitionKind::Focus,
    ///     from_rect: rect,
    ///     to_rect: rect,
    ///     from_opacity: 0.5,
    ///     to_opacity: 1.0,
    ///     duration_ms: Some(120),
    ///     easing: None,
    /// })?;
    /// assert!(engine.remove_pane(1).is_some());
    /// assert!(!engine.needs_redraw());
    /// # Ok::<(), ourio_theme_sync::error::ThemeSyncError>(())
    /// ```
    pub fn remove_pane(&mut self, pane_id: u64) -> Option<PaneVisualState> {
        self.active.remove(&pane_id);
        self.visuals.remove(&pane_id)
    }

    /// Updates the reduced-motion state.
    ///
    /// If reduced motion becomes active while transitions are in-flight, every active
    /// transition is immediately snapped to its exact destination and cleared so
    /// [`Self::needs_redraw`] becomes `false`.
    pub fn set_reduced_motion(&mut self, state: ReducedMotionState) {
        self.config.reduced_motion = state;
        if state.is_active() && !self.active.is_empty() {
            let drained: Vec<(u64, ActiveTransition)> =
                std::mem::take(&mut self.active).into_iter().collect();
            for (pane_id, tr) in drained {
                self.visuals.insert(
                    pane_id,
                    PaneVisualState {
                        pane_id,
                        kind: tr.kind,
                        rect: tr.to_rect,
                        opacity: tr.to_opacity.clamp(0.0, 1.0),
                        progress: 1.0,
                        settled: true,
                    },
                );
            }
            tracing::debug!("reduced motion enabled; snapped active pane transitions to target");
        }
    }

    /// Starts (or replaces) a transition for `spec.pane_id`.
    ///
    /// When reduced motion is active or the clamped duration is zero, snaps immediately to
    /// the target state without scheduling any animation frames.
    ///
    /// # Errors
    ///
    /// Returns [`ThemeSyncError::InvalidAnimationConfig`] if any rectangle field or opacity is
    /// non-finite, or if any rectangle width/height is negative.
    /// Returns [`ThemeSyncError::TransitionCapacityExceeded`] if `spec.pane_id` is not already
    /// active and `active_count() >= max_active_transitions`.
    pub fn start_transition(
        &mut self,
        spec: PaneTransitionSpec,
    ) -> Result<PaneVisualState, ThemeSyncError> {
        if !spec.from_rect.is_valid() || !spec.to_rect.is_valid() {
            return Err(ThemeSyncError::InvalidAnimationConfig {
                message: "pane rectangles must have finite fields and non-negative dimensions"
                    .to_owned(),
            });
        }
        if !spec.from_opacity.is_finite() || !spec.to_opacity.is_finite() {
            return Err(ThemeSyncError::InvalidAnimationConfig {
                message: "pane opacities must be finite".to_owned(),
            });
        }

        let clamped_ms = spec
            .duration_ms
            .unwrap_or(self.config.default_duration_ms)
            .min(self.config.max_duration_ms);
        let from_opacity = spec.from_opacity.clamp(0.0, 1.0);
        let to_opacity = spec.to_opacity.clamp(0.0, 1.0);

        if self.config.reduced_motion.is_active() || clamped_ms == 0 {
            self.active.remove(&spec.pane_id);
            let settled = PaneVisualState {
                pane_id: spec.pane_id,
                kind: spec.kind,
                rect: spec.to_rect,
                opacity: to_opacity,
                progress: 1.0,
                settled: true,
            };
            self.visuals.insert(spec.pane_id, settled);
            return Ok(settled);
        }

        if !self.active.contains_key(&spec.pane_id)
            && self.active.len() >= self.config.max_active_transitions
        {
            return Err(ThemeSyncError::TransitionCapacityExceeded {
                max_active: self.config.max_active_transitions,
            });
        }

        let duration_us = u64::from(clamped_ms).saturating_mul(1_000);
        let easing = spec.easing.unwrap_or(self.config.easing);

        self.active.insert(
            spec.pane_id,
            ActiveTransition {
                kind: spec.kind,
                from_rect: spec.from_rect,
                to_rect: spec.to_rect,
                from_opacity,
                to_opacity,
                elapsed_us: 0,
                duration_us,
                easing,
            },
        );

        let initial = PaneVisualState {
            pane_id: spec.pane_id,
            kind: spec.kind,
            rect: spec.from_rect,
            opacity: from_opacity,
            progress: 0.0,
            settled: false,
        };
        self.visuals.insert(spec.pane_id, initial);
        Ok(initial)
    }

    /// Advances all active transitions by `dt_us` microseconds.
    ///
    /// When no transitions are active, returns immediately with `needs_redraw == false`.
    pub fn advance_frame(&mut self, dt_us: u64) -> FrameTickReport {
        if self.active.is_empty() {
            return FrameTickReport {
                elapsed_us: dt_us,
                active_transitions: 0,
                completed_transitions: 0,
                needs_redraw: false,
            };
        }

        let mut completed_ids = Vec::new();
        for (&pane_id, tr) in &mut self.active {
            tr.elapsed_us = tr.elapsed_us.saturating_add(dt_us);
            if tr.elapsed_us >= tr.duration_us {
                self.visuals.insert(
                    pane_id,
                    PaneVisualState {
                        pane_id,
                        kind: tr.kind,
                        rect: tr.to_rect,
                        opacity: tr.to_opacity,
                        progress: 1.0,
                        settled: true,
                    },
                );
                completed_ids.push(pane_id);
            } else {
                let raw_t = (tr.elapsed_us as f64 / tr.duration_us as f64) as f32;
                let eased = tr.easing.sample(raw_t);
                let rect = tr.from_rect.lerp(tr.to_rect, eased);
                let opacity = tr.from_opacity + (tr.to_opacity - tr.from_opacity) * eased;
                self.visuals.insert(
                    pane_id,
                    PaneVisualState {
                        pane_id,
                        kind: tr.kind,
                        rect,
                        opacity: opacity.clamp(0.0, 1.0),
                        progress: eased,
                        settled: false,
                    },
                );
            }
        }

        let completed_transitions = completed_ids.len();
        for pane_id in completed_ids {
            self.active.remove(&pane_id);
        }

        FrameTickReport {
            elapsed_us: dt_us,
            active_transitions: self.active.len(),
            completed_transitions,
            needs_redraw: !self.active.is_empty(),
        }
    }

    /// Steps up to `frame_count` discrete frames at [`Self::frame_interval_us`] per frame,
    /// stopping early as soon as no active transitions remain.
    pub fn advance_frames_at_hz(&mut self, frame_count: u32) -> FrameTickReport {
        let dt = self.frame_interval_us();
        let mut total_elapsed = 0_u64;
        let mut total_completed = 0_usize;

        for _ in 0..frame_count {
            if self.active.is_empty() {
                break;
            }
            let tick = self.advance_frame(dt);
            total_elapsed = total_elapsed.saturating_add(tick.elapsed_us);
            total_completed = total_completed.saturating_add(tick.completed_transitions);
        }

        FrameTickReport {
            elapsed_us: total_elapsed,
            active_transitions: self.active.len(),
            completed_transitions: total_completed,
            needs_redraw: !self.active.is_empty(),
        }
    }
}
