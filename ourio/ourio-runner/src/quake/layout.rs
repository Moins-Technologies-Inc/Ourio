//! Quake dropdown configuration, monitor geometry, and monitor-bounded layout calculation.

use serde::{Deserialize, Serialize};

use crate::error::RunnerError;

/// Default Wayland layer-shell namespace used by the Ourio Quake surface.
pub const DEFAULT_QUAKE_NAMESPACE: &str = "ourio-quake";

/// Maximum permitted byte length for compositor identifiers (`monitor.id`, `special_workspace_name`).
const MAX_IDENTIFIER_LEN: usize = 64;

/// Validates that `value` is a non-empty `1..=64` ASCII `[A-Za-z0-9_-]` identifier
/// not starting with `-` (preventing flag or Hyprland batch injection).
fn validate_safe_identifier(value: &str, field: &'static str) -> Result<(), RunnerError> {
    if value.trim().is_empty() {
        return Err(RunnerError::EmptyIdentifier { field });
    }
    if value.len() > MAX_IDENTIFIER_LEN
        || value.starts_with('-')
        || !value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return Err(RunnerError::InvalidIdentifier { field });
    }
    Ok(())
}

/// Screen edge to which the Quake dropdown terminal is anchored.
///
/// # Examples
///
/// ```
/// use ourio_runner::QuakeAnchor;
///
/// assert_eq!(QuakeAnchor::default(), QuakeAnchor::Top);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QuakeAnchor {
    /// Anchored to the top edge of the monitor.
    #[default]
    Top,
    /// Anchored to the bottom edge of the monitor.
    Bottom,
    /// Anchored to the left edge of the monitor.
    Left,
    /// Anchored to the right edge of the monitor.
    Right,
}

/// Linux compositor integration backend targeted by the Quake controller.
///
/// # Examples
///
/// ```
/// use ourio_runner::CompositorHint;
///
/// assert_eq!(CompositorHint::default(), CompositorHint::WaylandLayerShell);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CompositorHint {
    /// Generic wlroots/Wayland `zwlr_layer_shell_v1` overlay surface.
    #[default]
    WaylandLayerShell,
    /// Hyprland special workspace toggled via `hyprctl dispatch`.
    HyprlandSpecialWorkspace,
}

/// Configuration for the Wayland/Hyprland Quake dropdown terminal.
///
/// # Examples
///
/// ```
/// use ourio_runner::QuakeConfig;
///
/// let cfg = QuakeConfig::default();
/// assert!(cfg.validate().is_ok());
/// assert_eq!(cfg.width_percent, 90);
/// assert_eq!(cfg.height_percent, 45);
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuakeConfig {
    /// Whether the Quake dropdown feature is enabled.
    pub enabled: bool,
    /// Surface width as a percentage of usable monitor width (`10..=100`).
    pub width_percent: u8,
    /// Surface height as a percentage of usable monitor height (`10..=100`).
    pub height_percent: u8,
    /// Offset in pixels from the anchored edge inside the usable monitor area.
    pub top_margin_px: u32,
    /// Edge to anchor the dropdown surface against.
    pub anchor: QuakeAnchor,
    /// Automatically hide the dropdown when keyboard focus moves to another surface.
    pub hide_on_focus_loss: bool,
    /// Slide/fade animation duration in milliseconds when motion is enabled.
    pub animation_ms: u32,
    /// Respects reduced-motion accessibility preference by forcing animation to `0ms`.
    pub reduced_motion: bool,
    /// Compositor backend hint for emitted actions.
    pub compositor_hint: CompositorHint,
    /// Special workspace name used when [`CompositorHint::HyprlandSpecialWorkspace`] is active.
    pub special_workspace_name: String,
}

impl Default for QuakeConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            width_percent: 90,
            height_percent: 45,
            top_margin_px: 0,
            anchor: QuakeAnchor::Top,
            hide_on_focus_loss: true,
            animation_ms: 120,
            reduced_motion: false,
            compositor_hint: CompositorHint::WaylandLayerShell,
            special_workspace_name: DEFAULT_QUAKE_NAMESPACE.to_owned(),
        }
    }
}

impl QuakeConfig {
    /// Validates percentage bounds and compositor identifier safety.
    ///
    /// # Errors
    ///
    /// Returns [`RunnerError::InvalidWidthPercent`] or [`RunnerError::InvalidHeightPercent`]
    /// if percentages fall outside `10..=100`, or [`RunnerError::EmptyIdentifier`] /
    /// [`RunnerError::InvalidIdentifier`] if `special_workspace_name` is invalid.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_runner::QuakeConfig;
    ///
    /// let mut cfg = QuakeConfig::default();
    /// cfg.width_percent = 85;
    /// assert!(cfg.validate().is_ok());
    /// ```
    pub fn validate(&self) -> Result<(), RunnerError> {
        if !(10..=100).contains(&self.width_percent) {
            return Err(RunnerError::InvalidWidthPercent {
                value: self.width_percent,
            });
        }
        if !(10..=100).contains(&self.height_percent) {
            return Err(RunnerError::InvalidHeightPercent {
                value: self.height_percent,
            });
        }
        validate_safe_identifier(&self.special_workspace_name, "special_workspace_name")?;
        Ok(())
    }

    /// Returns the effective animation duration, honoring [`Self::reduced_motion`].
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_runner::QuakeConfig;
    ///
    /// let cfg = QuakeConfig { reduced_motion: true, animation_ms: 150, ..QuakeConfig::default() };
    /// assert_eq!(cfg.effective_animation_ms(), 0);
    /// ```
    #[must_use]
    pub const fn effective_animation_ms(&self) -> u32 {
        if self.reduced_motion {
            0
        } else {
            self.animation_ms
        }
    }
}

/// Exclusive zone insets reserved by panels/bars on a monitor in logical pixels.
///
/// # Examples
///
/// ```
/// use ourio_runner::ExclusiveInsets;
///
/// let insets = ExclusiveInsets { top: 32, ..ExclusiveInsets::default() };
/// assert_eq!(insets.top, 32);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ExclusiveInsets {
    /// Top bar exclusive zone in pixels.
    pub top: u32,
    /// Bottom dock/bar exclusive zone in pixels.
    pub bottom: u32,
    /// Left panel exclusive zone in pixels.
    pub left: u32,
    /// Right panel exclusive zone in pixels.
    pub right: u32,
}

/// Logical geometry and focus state for a Wayland output/monitor.
///
/// # Examples
///
/// ```
/// use ourio_runner::{ExclusiveInsets, MonitorGeometry};
///
/// let mon = MonitorGeometry {
///     id: "DP-1".to_owned(),
///     x: 0,
///     y: 0,
///     width_px: 1920,
///     height_px: 1080,
///     scale_factor_millis: 1000,
///     exclusive_insets: ExclusiveInsets::default(),
///     focused: true,
///     primary: true,
/// };
/// assert!(mon.validate().is_ok());
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MonitorGeometry {
    /// Compositor output name (for example `"DP-1"` or `"eDP-1"`).
    pub id: String,
    /// Global compositor X origin in logical pixels.
    pub x: i32,
    /// Global compositor Y origin in logical pixels.
    pub y: i32,
    /// Output width in logical pixels.
    pub width_px: u32,
    /// Output height in logical pixels.
    pub height_px: u32,
    /// Fractional scale factor multiplied by `1000` (e.g. `1250` for `1.25x`).
    pub scale_factor_millis: u32,
    /// Exclusive insets reserved by status bars and panels.
    pub exclusive_insets: ExclusiveInsets,
    /// Whether this monitor currently has compositor pointer/keyboard focus.
    pub focused: bool,
    /// Whether this monitor is marked primary.
    pub primary: bool,
}

impl MonitorGeometry {
    /// Validates monitor identifier safety, positive dimensions, positive scale factor,
    /// and non-overflowing `i32` bounds.
    ///
    /// # Errors
    ///
    /// Returns [`RunnerError::EmptyIdentifier`] or [`RunnerError::InvalidIdentifier`] for
    /// invalid `id`, [`RunnerError::InvalidMonitorDimensions`] for zero width/height,
    /// [`RunnerError::InvalidMonitorScaleFactor`] for zero scale factor, or
    /// [`RunnerError::MonitorBoundsOverflow`] when `x + width_px` or `y + height_px`
    /// overflows `i32`.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_runner::{ExclusiveInsets, MonitorGeometry};
    ///
    /// let mon = MonitorGeometry {
    ///     id: "HDMI-A-1".to_owned(),
    ///     x: 0,
    ///     y: 0,
    ///     width_px: 1920,
    ///     height_px: 1080,
    ///     scale_factor_millis: 1000,
    ///     exclusive_insets: ExclusiveInsets::default(),
    ///     focused: false,
    ///     primary: true,
    /// };
    /// assert!(mon.validate().is_ok());
    /// ```
    pub fn validate(&self) -> Result<(), RunnerError> {
        validate_safe_identifier(&self.id, "monitor.id")?;
        if self.width_px == 0 || self.height_px == 0 {
            return Err(RunnerError::InvalidMonitorDimensions {
                monitor_id: self.id.clone(),
                width_px: self.width_px,
                height_px: self.height_px,
            });
        }
        if self.scale_factor_millis == 0 {
            return Err(RunnerError::InvalidMonitorScaleFactor {
                monitor_id: self.id.clone(),
                scale_factor_millis: self.scale_factor_millis,
            });
        }
        let width_i32 =
            i32::try_from(self.width_px).map_err(|_| RunnerError::MonitorBoundsOverflow {
                monitor_id: self.id.clone(),
            })?;
        let height_i32 =
            i32::try_from(self.height_px).map_err(|_| RunnerError::MonitorBoundsOverflow {
                monitor_id: self.id.clone(),
            })?;
        if self.x.checked_add(width_i32).is_none() || self.y.checked_add(height_i32).is_none() {
            return Err(RunnerError::MonitorBoundsOverflow {
                monitor_id: self.id.clone(),
            });
        }
        Ok(())
    }
}

/// Exact pixel bounds and layer-shell margins computed for a Quake dropdown surface.
///
/// # Examples
///
/// ```
/// use ourio_runner::{ExclusiveInsets, MonitorGeometry, QuakeConfig, QuakeLayout};
///
/// let mon = MonitorGeometry {
///     id: "DP-1".to_owned(),
///     x: 0,
///     y: 0,
///     width_px: 1920,
///     height_px: 1080,
///     scale_factor_millis: 1000,
///     exclusive_insets: ExclusiveInsets::default(),
///     focused: true,
///     primary: true,
/// };
/// let layout = QuakeLayout::compute(&QuakeConfig::default(), &mon).unwrap();
/// assert_eq!(layout.width_px, 1728);
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuakeLayout {
    /// Target monitor identifier.
    pub monitor_id: String,
    /// Absolute X coordinate in global compositor space.
    pub x: i32,
    /// Absolute Y coordinate in global compositor space.
    pub y: i32,
    /// Computed surface width in logical pixels.
    pub width_px: u32,
    /// Computed surface height in logical pixels.
    pub height_px: u32,
    /// Layer-shell top margin in logical pixels.
    pub margin_top_px: u32,
    /// Layer-shell bottom margin in logical pixels.
    pub margin_bottom_px: u32,
    /// Layer-shell left margin in logical pixels.
    pub margin_left_px: u32,
    /// Layer-shell right margin in logical pixels.
    pub margin_right_px: u32,
    /// Layer-shell exclusive zone (`0` so the dropdown overlays without displacing tiled windows).
    pub exclusive_zone: i32,
    /// Effective anchor edge.
    pub anchor: QuakeAnchor,
    /// Effective animation duration in milliseconds.
    pub animation_ms: u32,
}

impl QuakeLayout {
    /// Selects the active monitor for the Quake dropdown using deterministic priority:
    /// explicit `preferred_id` -> `focused` -> `primary` -> first monitor.
    ///
    /// # Errors
    ///
    /// Returns [`RunnerError::NoMonitorsAvailable`] if `monitors` is empty,
    /// [`RunnerError::MonitorNotFound`] if `preferred_id` does not match any monitor,
    /// or any validation error from [`MonitorGeometry::validate`].
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_runner::{ExclusiveInsets, MonitorGeometry, QuakeLayout};
    ///
    /// let monitors = vec![MonitorGeometry {
    ///     id: "eDP-1".to_owned(),
    ///     x: 0,
    ///     y: 0,
    ///     width_px: 1920,
    ///     height_px: 1080,
    ///     scale_factor_millis: 1000,
    ///     exclusive_insets: ExclusiveInsets::default(),
    ///     focused: true,
    ///     primary: true,
    /// }];
    /// let active = QuakeLayout::select_active_monitor(&monitors, None).unwrap();
    /// assert_eq!(active.id, "eDP-1");
    /// ```
    pub fn select_active_monitor<'a>(
        monitors: &'a [MonitorGeometry],
        preferred_id: Option<&str>,
    ) -> Result<&'a MonitorGeometry, RunnerError> {
        if monitors.is_empty() {
            return Err(RunnerError::NoMonitorsAvailable);
        }

        let selected = if let Some(target_id) = preferred_id {
            monitors.iter().find(|m| m.id == target_id).ok_or_else(|| {
                RunnerError::MonitorNotFound {
                    monitor_id: target_id.to_owned(),
                }
            })?
        } else if let Some(focused) = monitors.iter().find(|m| m.focused) {
            focused
        } else if let Some(primary) = monitors.iter().find(|m| m.primary) {
            primary
        } else {
            monitors.first().ok_or(RunnerError::NoMonitorsAvailable)?
        };

        selected.validate()?;
        Ok(selected)
    }

    /// Computes monitor-clamped pixel bounds and layer-shell margins from `config` and `monitor`.
    ///
    /// Effective exclusive insets are clamped so at least `1px` of usable span remains on
    /// both axes and `margin_left_px + width_px + margin_right_px == monitor.width_px` and
    /// `margin_top_px + height_px + margin_bottom_px == monitor.height_px` always hold.
    ///
    /// # Errors
    ///
    /// Returns any validation error from [`QuakeConfig::validate`] or
    /// [`MonitorGeometry::validate`].
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_runner::{ExclusiveInsets, MonitorGeometry, QuakeConfig, QuakeLayout};
    ///
    /// let mon = MonitorGeometry {
    ///     id: "DP-1".to_owned(),
    ///     x: 0,
    ///     y: 0,
    ///     width_px: 1000,
    ///     height_px: 1000,
    ///     scale_factor_millis: 1000,
    ///     exclusive_insets: ExclusiveInsets { top: 20, ..ExclusiveInsets::default() },
    ///     focused: true,
    ///     primary: true,
    /// };
    /// let layout = QuakeLayout::compute(&QuakeConfig::default(), &mon).unwrap();
    /// assert_eq!(layout.margin_top_px, 20);
    /// ```
    pub fn compute(config: &QuakeConfig, monitor: &MonitorGeometry) -> Result<Self, RunnerError> {
        config.validate()?;
        monitor.validate()?;

        let (eff_left, eff_right) = clamp_inset_pair(
            monitor.exclusive_insets.left,
            monitor.exclusive_insets.right,
            monitor.width_px,
        );
        let (eff_top, eff_bottom) = clamp_inset_pair(
            monitor.exclusive_insets.top,
            monitor.exclusive_insets.bottom,
            monitor.height_px,
        );

        let usable_w = monitor
            .width_px
            .saturating_sub(eff_left.saturating_add(eff_right))
            .max(1);
        let usable_h = monitor
            .height_px
            .saturating_sub(eff_top.saturating_add(eff_bottom))
            .max(1);

        let raw_w = percent_of(usable_w, config.width_percent);
        let raw_h = percent_of(usable_h, config.height_percent);

        let (width_px, height_px, margin_top_px, margin_bottom_px, margin_left_px, margin_right_px) =
            match config.anchor {
                QuakeAnchor::Top => {
                    let eff_margin = config.top_margin_px.min(usable_h.saturating_sub(1));
                    let h = raw_h.min(usable_h.saturating_sub(eff_margin)).max(1);
                    let w = raw_w;
                    let left = eff_left.saturating_add(usable_w.saturating_sub(w) / 2);
                    let right = monitor.width_px.saturating_sub(left.saturating_add(w));
                    let top = eff_top.saturating_add(eff_margin);
                    let bottom = monitor.height_px.saturating_sub(top.saturating_add(h));
                    (w, h, top, bottom, left, right)
                }
                QuakeAnchor::Bottom => {
                    let eff_margin = config.top_margin_px.min(usable_h.saturating_sub(1));
                    let h = raw_h.min(usable_h.saturating_sub(eff_margin)).max(1);
                    let w = raw_w;
                    let left = eff_left.saturating_add(usable_w.saturating_sub(w) / 2);
                    let right = monitor.width_px.saturating_sub(left.saturating_add(w));
                    let bottom = eff_bottom.saturating_add(eff_margin);
                    let top = monitor.height_px.saturating_sub(bottom.saturating_add(h));
                    (w, h, top, bottom, left, right)
                }
                QuakeAnchor::Left => {
                    let eff_margin = config.top_margin_px.min(usable_w.saturating_sub(1));
                    let w = raw_w.min(usable_w.saturating_sub(eff_margin)).max(1);
                    let h = raw_h;
                    let top = eff_top.saturating_add(usable_h.saturating_sub(h) / 2);
                    let bottom = monitor.height_px.saturating_sub(top.saturating_add(h));
                    let left = eff_left.saturating_add(eff_margin);
                    let right = monitor.width_px.saturating_sub(left.saturating_add(w));
                    (w, h, top, bottom, left, right)
                }
                QuakeAnchor::Right => {
                    let eff_margin = config.top_margin_px.min(usable_w.saturating_sub(1));
                    let w = raw_w.min(usable_w.saturating_sub(eff_margin)).max(1);
                    let h = raw_h;
                    let top = eff_top.saturating_add(usable_h.saturating_sub(h) / 2);
                    let bottom = monitor.height_px.saturating_sub(top.saturating_add(h));
                    let right = eff_right.saturating_add(eff_margin);
                    let left = monitor.width_px.saturating_sub(right.saturating_add(w));
                    (w, h, top, bottom, left, right)
                }
            };

        let x = monitor
            .x
            .saturating_add(i32::try_from(margin_left_px).unwrap_or(i32::MAX));
        let y = monitor
            .y
            .saturating_add(i32::try_from(margin_top_px).unwrap_or(i32::MAX));

        Ok(Self {
            monitor_id: monitor.id.clone(),
            x,
            y,
            width_px,
            height_px,
            margin_top_px,
            margin_bottom_px,
            margin_left_px,
            margin_right_px,
            exclusive_zone: 0,
            anchor: config.anchor,
            animation_ms: config.effective_animation_ms(),
        })
    }
}

/// Clamps an opposing pair of exclusive insets so their sum never exceeds `dimension - 1`.
fn clamp_inset_pair(first: u32, second: u32, dimension: u32) -> (u32, u32) {
    let max_total = dimension.saturating_sub(1);
    let eff_first = first.min(max_total);
    let remaining = max_total.saturating_sub(eff_first);
    let eff_second = second.min(remaining);
    (eff_first, eff_second)
}

/// Computes `((dimension * percent) / 100)` clamped to `1..=dimension`.
fn percent_of(dimension: u32, percent: u8) -> u32 {
    let scaled = (u64::from(dimension) * u64::from(percent)) / 100;
    u32::try_from(scaled)
        .unwrap_or(dimension)
        .clamp(1, dimension)
}
