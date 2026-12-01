//! Deterministic Quake dropdown state machine emitting Wayland layer-shell and Hyprland IPC actions.

use serde::{Deserialize, Serialize};
use tracing::debug;

use crate::error::RunnerError;
use crate::quake::layout::{
    CompositorHint, DEFAULT_QUAKE_NAMESPACE, MonitorGeometry, QuakeConfig, QuakeLayout,
};

/// Wayland `zwlr_layer_shell_v1` layer level for the Quake surface.
///
/// # Examples
///
/// ```
/// use ourio_runner::LayerShellLayer;
///
/// assert_eq!(LayerShellLayer::Overlay, LayerShellLayer::Overlay);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LayerShellLayer {
    /// Top layer (above regular windows).
    Top,
    /// Overlay layer (above panels and fullscreen windows).
    Overlay,
}

/// Wayland layer-shell keyboard interactivity mode.
///
/// # Examples
///
/// ```
/// use ourio_runner::KeyboardInteractivity;
///
/// assert_eq!(KeyboardInteractivity::Exclusive, KeyboardInteractivity::Exclusive);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyboardInteractivity {
    /// Surface does not accept keyboard focus.
    None,
    /// Surface grabs keyboard focus exclusively while visible.
    Exclusive,
    /// Surface receives keyboard focus on demand.
    OnDemand,
}

/// Explicit Wayland layer-shell configure specification emitted by [`QuakeController`].
///
/// # Examples
///
/// ```
/// use ourio_runner::{
///     ExclusiveInsets, KeyboardInteractivity, LayerShellConfigureSpec, LayerShellLayer,
///     MonitorGeometry, QuakeConfig, QuakeLayout,
/// };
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
/// let spec = LayerShellConfigureSpec {
///     output_id: "DP-1".to_owned(),
///     namespace: "ourio-quake".to_owned(),
///     layer: LayerShellLayer::Overlay,
///     keyboard_interactivity: KeyboardInteractivity::Exclusive,
///     layout,
///     visible: true,
/// };
/// assert!(spec.visible);
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LayerShellConfigureSpec {
    /// Target Wayland output identifier.
    pub output_id: String,
    /// Layer-shell namespace string.
    pub namespace: String,
    /// Layer level on which the surface is placed.
    pub layer: LayerShellLayer,
    /// Keyboard interactivity mode for this configure transition.
    pub keyboard_interactivity: KeyboardInteractivity,
    /// Computed geometry and margins.
    pub layout: QuakeLayout,
    /// Whether the surface should be mapped (`true`) or unmapped (`false`).
    pub visible: bool,
}

/// Explicit Hyprland IPC dispatch command emitted when targeting Hyprland special workspaces.
///
/// # Examples
///
/// ```
/// use ourio_runner::HyprlandDispatchSpec;
///
/// let spec = HyprlandDispatchSpec::new("togglespecialworkspace", "ourio-quake");
/// assert_eq!(spec.to_hyprctl_args(), vec!["dispatch", "togglespecialworkspace", "ourio-quake"]);
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HyprlandDispatchSpec {
    /// Hyprland dispatcher name (for example `"togglespecialworkspace"`).
    pub dispatcher: String,
    /// Argument string passed to the dispatcher.
    pub arg: String,
}

impl HyprlandDispatchSpec {
    /// Constructs a new Hyprland dispatch specification.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_runner::HyprlandDispatchSpec;
    ///
    /// let spec = HyprlandDispatchSpec::new("togglespecialworkspace", "ourio-quake");
    /// assert_eq!(spec.dispatcher, "togglespecialworkspace");
    /// ```
    #[must_use]
    pub fn new(dispatcher: impl Into<String>, arg: impl Into<String>) -> Self {
        Self {
            dispatcher: dispatcher.into(),
            arg: arg.into(),
        }
    }

    /// Formats this dispatch as argument tokens suitable for `hyprctl`.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_runner::HyprlandDispatchSpec;
    ///
    /// let spec = HyprlandDispatchSpec::new("togglespecialworkspace", "ourio-quake");
    /// assert_eq!(spec.to_hyprctl_args().len(), 3);
    /// ```
    #[must_use]
    pub fn to_hyprctl_args(&self) -> Vec<String> {
        vec![
            "dispatch".to_owned(),
            self.dispatcher.clone(),
            self.arg.clone(),
        ]
    }
}

/// Explicit action commands produced by [`QuakeController`] state transitions.
///
/// # Examples
///
/// ```
/// use ourio_runner::QuakeAction;
///
/// let action = QuakeAction::FocusTerminal { monitor_id: "DP-1".to_owned() };
/// assert!(matches!(action, QuakeAction::FocusTerminal { .. }));
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum QuakeAction {
    /// Apply a Wayland `zwlr_layer_shell_v1` configure/visibility update.
    ConfigureLayerShell(LayerShellConfigureSpec),
    /// Execute a Hyprland IPC dispatch command.
    HyprlandDispatch(HyprlandDispatchSpec),
    /// Focus the Ourio Quake terminal surface on the given monitor.
    FocusTerminal {
        /// Monitor hosting the visible Quake surface.
        monitor_id: String,
    },
    /// Return keyboard focus to the window that was active before Quake opened.
    RestorePreviousFocus {
        /// Compositor window identifier saved on show.
        window_id: String,
    },
    /// Explicit no-op (for example when Quake is disabled in configuration).
    NoOp,
}

/// Visibility state of the Quake dropdown surface.
///
/// # Examples
///
/// ```
/// use ourio_runner::QuakeVisibility;
///
/// assert_eq!(QuakeVisibility::Hidden, QuakeVisibility::Hidden);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QuakeVisibility {
    /// Dropdown is hidden/unmapped.
    Hidden,
    /// Dropdown is visible and active.
    Visible,
}

/// Records which compositor backend and workspace were actually opened on `show()`,
/// ensuring `hide()` tears down the matching surface even after config updates.
#[derive(Debug, Clone, PartialEq, Eq)]
enum ActiveBackendSession {
    WaylandLayerShell,
    HyprlandSpecialWorkspace { workspace_name: String },
}

/// Deterministic state machine managing Quake dropdown visibility, monitor selection,
/// and focus handoff for Wayland layer-shell and Hyprland special workspaces.
///
/// # Examples
///
/// ```
/// use ourio_runner::{ExclusiveInsets, MonitorGeometry, QuakeConfig, QuakeController};
///
/// let mut ctrl = QuakeController::new(QuakeConfig::default()).unwrap();
/// let monitors = vec![MonitorGeometry {
///     id: "DP-1".to_owned(),
///     x: 0,
///     y: 0,
///     width_px: 1920,
///     height_px: 1080,
///     scale_factor_millis: 1000,
///     exclusive_insets: ExclusiveInsets::default(),
///     focused: true,
///     primary: true,
/// }];
/// let actions = ctrl.toggle(&monitors, None, Some("win-1".to_owned())).unwrap();
/// assert!(ctrl.is_visible());
/// assert_eq!(actions.len(), 2);
/// ```
#[derive(Debug, Clone)]
pub struct QuakeController {
    config: QuakeConfig,
    visibility: QuakeVisibility,
    focused: bool,
    active_monitor_id: Option<String>,
    previous_focused_window: Option<String>,
    last_layout: Option<QuakeLayout>,
    active_backend: Option<ActiveBackendSession>,
}

impl QuakeController {
    /// Creates a new controller after validating `config`.
    ///
    /// # Errors
    ///
    /// Returns any validation error from [`QuakeConfig::validate`].
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_runner::{QuakeConfig, QuakeController, QuakeVisibility};
    ///
    /// let ctrl = QuakeController::new(QuakeConfig::default()).unwrap();
    /// assert_eq!(ctrl.visibility(), QuakeVisibility::Hidden);
    /// ```
    pub fn new(config: QuakeConfig) -> Result<Self, RunnerError> {
        config.validate()?;
        Ok(Self {
            config,
            visibility: QuakeVisibility::Hidden,
            focused: false,
            active_monitor_id: None,
            previous_focused_window: None,
            last_layout: None,
            active_backend: None,
        })
    }

    /// Returns the active Quake configuration.
    #[must_use]
    pub const fn config(&self) -> &QuakeConfig {
        &self.config
    }

    /// Replaces the controller configuration after validating it.
    ///
    /// # Errors
    ///
    /// Returns any validation error from [`QuakeConfig::validate`].
    pub fn update_config(&mut self, config: QuakeConfig) -> Result<(), RunnerError> {
        config.validate()?;
        self.config = config;
        Ok(())
    }

    /// Returns the current visibility state.
    #[must_use]
    pub const fn visibility(&self) -> QuakeVisibility {
        self.visibility
    }

    /// Returns `true` when the dropdown is currently visible.
    #[must_use]
    pub const fn is_visible(&self) -> bool {
        matches!(self.visibility, QuakeVisibility::Visible)
    }

    /// Returns `true` when the dropdown is visible and currently holds focus.
    #[must_use]
    pub const fn is_focused(&self) -> bool {
        self.focused
    }

    /// Returns the monitor identifier currently hosting the Quake surface, if shown.
    #[must_use]
    pub fn active_monitor_id(&self) -> Option<&str> {
        self.active_monitor_id.as_deref()
    }

    /// Returns the previously focused window identifier recorded on show, if any.
    #[must_use]
    pub fn previous_focused_window(&self) -> Option<&str> {
        self.previous_focused_window.as_deref()
    }

    /// Returns the most recently computed [`QuakeLayout`], if the dropdown has been shown.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_runner::{QuakeConfig, QuakeController};
    ///
    /// let ctrl = QuakeController::new(QuakeConfig::default()).unwrap();
    /// assert!(ctrl.last_layout().is_none());
    /// ```
    #[must_use]
    pub const fn last_layout(&self) -> Option<&QuakeLayout> {
        self.last_layout.as_ref()
    }

    /// Toggles dropdown visibility: shows when hidden, re-focuses an unfocused visible
    /// dropdown when `hide_on_focus_loss` is `false`, or hides and restores focus when
    /// visible and focused. If disabled while visible, hides the open dropdown cleanly.
    ///
    /// # Errors
    ///
    /// Returns any monitor-selection or layout error from [`Self::show`].
    pub fn toggle(
        &mut self,
        monitors: &[MonitorGeometry],
        preferred_monitor: Option<&str>,
        current_focused_window: Option<String>,
    ) -> Result<Vec<QuakeAction>, RunnerError> {
        if !self.config.enabled {
            return match self.visibility {
                QuakeVisibility::Visible => Ok(self.hide()),
                QuakeVisibility::Hidden => Ok(vec![QuakeAction::NoOp]),
            };
        }
        match self.visibility {
            QuakeVisibility::Hidden => {
                self.show(monitors, preferred_monitor, current_focused_window)
            }
            QuakeVisibility::Visible => {
                if !self.focused && !self.config.hide_on_focus_loss {
                    self.show(monitors, preferred_monitor, current_focused_window)
                } else {
                    Ok(self.hide())
                }
            }
        }
    }

    /// Shows the Quake dropdown on the selected monitor and records `current_focused_window`
    /// for later focus handoff (ignoring empty or whitespace-only identifiers).
    ///
    /// When already visible, does not re-emit Hyprland `togglespecialworkspace` and instead
    /// emits only [`QuakeAction::FocusTerminal`] (plus a layer-shell geometry update when
    /// targeting a different monitor or layout).
    ///
    /// # Errors
    ///
    /// Returns [`RunnerError::NoMonitorsAvailable`], [`RunnerError::MonitorNotFound`], or
    /// any configuration/monitor validation error.
    pub fn show(
        &mut self,
        monitors: &[MonitorGeometry],
        preferred_monitor: Option<&str>,
        current_focused_window: Option<String>,
    ) -> Result<Vec<QuakeAction>, RunnerError> {
        if !self.config.enabled {
            return Ok(vec![QuakeAction::NoOp]);
        }

        let monitor = QuakeLayout::select_active_monitor(monitors, preferred_monitor)?;
        let layout = QuakeLayout::compute(&self.config, monitor)?;

        let was_hidden = self.visibility == QuakeVisibility::Hidden;
        let monitor_changed = self.active_monitor_id.as_deref() != Some(layout.monitor_id.as_str());
        let layout_changed = self.last_layout.as_ref() != Some(&layout);

        if was_hidden {
            self.previous_focused_window = current_focused_window
                .map(|w| w.trim().to_owned())
                .filter(|w| !w.is_empty());
            self.active_backend = Some(match self.config.compositor_hint {
                CompositorHint::WaylandLayerShell => ActiveBackendSession::WaylandLayerShell,
                CompositorHint::HyprlandSpecialWorkspace => {
                    ActiveBackendSession::HyprlandSpecialWorkspace {
                        workspace_name: self.config.special_workspace_name.clone(),
                    }
                }
            });
        }
        self.visibility = QuakeVisibility::Visible;
        self.focused = true;
        self.active_monitor_id = Some(layout.monitor_id.clone());
        self.last_layout = Some(layout.clone());

        debug!(
            monitor_count = monitors.len(),
            width_px = layout.width_px,
            height_px = layout.height_px,
            animation_ms = layout.animation_ms,
            was_hidden,
            "quake dropdown shown"
        );

        let mut actions = Vec::with_capacity(2);
        if was_hidden {
            match self.active_backend.as_ref() {
                Some(ActiveBackendSession::WaylandLayerShell) | None => {
                    actions.push(QuakeAction::ConfigureLayerShell(LayerShellConfigureSpec {
                        output_id: layout.monitor_id.clone(),
                        namespace: DEFAULT_QUAKE_NAMESPACE.to_owned(),
                        layer: LayerShellLayer::Overlay,
                        keyboard_interactivity: KeyboardInteractivity::Exclusive,
                        layout: layout.clone(),
                        visible: true,
                    }));
                }
                Some(ActiveBackendSession::HyprlandSpecialWorkspace { workspace_name }) => {
                    actions.push(QuakeAction::HyprlandDispatch(HyprlandDispatchSpec::new(
                        "togglespecialworkspace",
                        workspace_name.clone(),
                    )));
                }
            }
        } else if (monitor_changed || layout_changed)
            && matches!(
                self.active_backend.as_ref(),
                Some(ActiveBackendSession::WaylandLayerShell)
            )
        {
            actions.push(QuakeAction::ConfigureLayerShell(LayerShellConfigureSpec {
                output_id: layout.monitor_id.clone(),
                namespace: DEFAULT_QUAKE_NAMESPACE.to_owned(),
                layer: LayerShellLayer::Overlay,
                keyboard_interactivity: KeyboardInteractivity::Exclusive,
                layout: layout.clone(),
                visible: true,
            }));
        }

        actions.push(QuakeAction::FocusTerminal {
            monitor_id: layout.monitor_id,
        });

        Ok(actions)
    }

    /// Explicitly hides the Quake dropdown and emits a focus-restore action for the
    /// previously focused window, if one was recorded.
    #[must_use]
    pub fn hide(&mut self) -> Vec<QuakeAction> {
        if self.visibility == QuakeVisibility::Hidden {
            return Vec::new();
        }
        self.hide_internal(true)
    }

    /// Handles compositor focus loss while the dropdown is visible.
    ///
    /// Marks the dropdown unfocused. When [`QuakeConfig::hide_on_focus_loss`] is enabled,
    /// hides the dropdown without stealing focus back to the previously recorded window.
    #[must_use]
    pub fn on_focus_lost(&mut self) -> Vec<QuakeAction> {
        self.focused = false;
        if self.visibility == QuakeVisibility::Hidden || !self.config.hide_on_focus_loss {
            return Vec::new();
        }
        self.hide_internal(false)
    }

    fn hide_internal(&mut self, restore_previous_focus: bool) -> Vec<QuakeAction> {
        self.visibility = QuakeVisibility::Hidden;
        self.focused = false;
        self.active_monitor_id = None;
        let previous_window = self.previous_focused_window.take();
        let opened_backend = self.active_backend.take();

        debug!(
            restore_previous_focus,
            had_previous_window = previous_window.is_some(),
            "quake dropdown hidden"
        );

        let mut actions = Vec::with_capacity(2);
        match opened_backend {
            Some(ActiveBackendSession::WaylandLayerShell) => {
                if let Some(layout) = self.last_layout.clone() {
                    actions.push(QuakeAction::ConfigureLayerShell(LayerShellConfigureSpec {
                        output_id: layout.monitor_id.clone(),
                        namespace: DEFAULT_QUAKE_NAMESPACE.to_owned(),
                        layer: LayerShellLayer::Overlay,
                        keyboard_interactivity: KeyboardInteractivity::None,
                        layout,
                        visible: false,
                    }));
                }
            }
            Some(ActiveBackendSession::HyprlandSpecialWorkspace { workspace_name }) => {
                actions.push(QuakeAction::HyprlandDispatch(HyprlandDispatchSpec::new(
                    "togglespecialworkspace",
                    workspace_name,
                )));
            }
            None => {}
        }

        if restore_previous_focus && let Some(window_id) = previous_window {
            actions.push(QuakeAction::RestorePreviousFocus { window_id });
        }

        actions
    }
}
