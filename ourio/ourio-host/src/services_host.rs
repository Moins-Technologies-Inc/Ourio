//! Unified Linux host runtime composing Ourio stack mode, RenderFrame bridge,
//! workspace/switcher/history controllers, and auxiliary Linux services.

use ourio_a11y_keymap::a11y::A11yTreeBuilder;
use ourio_links::{DeepLink, DeepLinkError, DeepLinkPolicy, parse_deep_link};
use ourio_renderframe::frame::DecodedFrame;
use ourio_renderframe::resize::IntegrationMode;
use ourio_renderframe_input::{KeyEvent, MouseInputEvent};
use ourio_runner::{
    OuroSearchProvider, QuakeConfig, QuakeController, RunnerPrivacyConfig,
};
use ourio_settings_adapter::OurioSettings;
use ourio_stack::EffectiveStackMode;
use ourio_switcher::SidebarMode;
use ourio_theme_sync::animation::{AnimationConfig, PaneTransitionEngine};
use ourio_theme_sync::palette::OurioThemePalette;
use ourio_tray::{
    DbusMenuTree, SniTransport, StatusNotifierSnapshot, TrayController, TrayError,
};
use ourio_viewport_policy::WindowVisibility;
use ourio_widgets::WidgetsConfig;
use ourio_zellij_bridge::{BackoffPolicy, BridgeRecoveryController, BridgeState};

use crate::HostError;
use crate::renderframe_bridge::{
    RenderFrameHostBridge, RoutedKeyInput, RoutedMouseInput, SugarloafDrawList,
};
use crate::workspace_host::WorkspaceHostController;

/// High-level runtime mode of [`OurioHostRuntime`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostRuntimeMode {
    /// Inert plain-shell recovery mode (`--plain`, `stack.mode = "plain"`, or fallback).
    Plain,
    /// Full Ourio Linux runtime active (`FullStack` or `ZellijOnly`).
    Active,
}

/// Zero-overhead no-op SNI transport used until a live `zbus` session attaches.
#[derive(Debug, Default)]
pub struct NoopSniTransport;

impl SniTransport for NoopSniTransport {
    fn register_item(&mut self, _item: &StatusNotifierSnapshot) -> Result<(), TrayError> {
        Ok(())
    }

    fn update_item(&mut self, _item: &StatusNotifierSnapshot) -> Result<(), TrayError> {
        Ok(())
    }

    fn update_menu(&mut self, _menu: &DbusMenuTree) -> Result<(), TrayError> {
        Ok(())
    }

    fn unregister_item(&mut self) -> Result<(), TrayError> {
        Ok(())
    }
}

struct ActiveHostState {
    renderframe: RenderFrameHostBridge,
    workspace: WorkspaceHostController,
    zellij_bridge: BridgeState,
    zellij_recovery: Option<BridgeRecoveryController>,
    theme_palette: OurioThemePalette,
    pane_transitions: Option<PaneTransitionEngine>,
    a11y_builder: A11yTreeBuilder,
    settings: OurioSettings,
    tray: TrayController<NoopSniTransport>,
    quake: Option<QuakeController>,
    runner: OuroSearchProvider,
    widgets_config: WidgetsConfig,
    deep_link_policy: DeepLinkPolicy,
}

enum HostState {
    Plain,
    Active(Box<ActiveHostState>),
}

/// Unified Linux runtime host state wired into `frontends/rioterm`.
///
/// Completely inert (zero `RenderSurface` cell allocations, zero-wakeup,
/// zero-overlay, no-op event hooks) whenever constructed with
/// [`EffectiveStackMode::Plain`] or [`EffectiveStackMode::PlainFallback`].
///
/// # Examples
///
/// ```
/// use ourio_host::{HostRuntimeMode, OurioHostRuntime};
/// use ourio_stack::EffectiveStackMode;
///
/// let plain = OurioHostRuntime::from_stack_mode(EffectiveStackMode::Plain);
/// assert_eq!(plain.mode(), HostRuntimeMode::Plain);
/// assert!(plain.is_plain());
/// assert!(plain.renderframe().is_none());
///
/// let active = OurioHostRuntime::from_stack_mode(EffectiveStackMode::FullStack);
/// assert_eq!(active.mode(), HostRuntimeMode::Active);
/// assert!(active.is_active());
/// assert!(active.renderframe().is_some());
/// ```
pub struct OurioHostRuntime {
    stack_mode: EffectiveStackMode,
    state: HostState,
}

impl OurioHostRuntime {
    /// Construct a unified Linux host runtime from [`EffectiveStackMode`].
    #[must_use]
    pub fn from_stack_mode(stack_mode: EffectiveStackMode) -> Self {
        let state = if stack_mode.uses_zellij() {
            let zellij_recovery =
                BridgeRecoveryController::new("default", BackoffPolicy::default()).ok();
            let pane_transitions =
                PaneTransitionEngine::new(AnimationConfig::default()).ok();
            let quake = QuakeController::new(QuakeConfig::default()).ok();
            HostState::Active(Box::new(ActiveHostState {
                renderframe: RenderFrameHostBridge::new(80, 24),
                workspace: WorkspaceHostController::new(),
                zellij_bridge: BridgeState::new(),
                zellij_recovery,
                theme_palette: OurioThemePalette::moinstech_dark(),
                pane_transitions,
                a11y_builder: A11yTreeBuilder::new(),
                settings: OurioSettings::default(),
                tray: TrayController::new(NoopSniTransport),
                quake,
                runner: OuroSearchProvider::new(RunnerPrivacyConfig::default()),
                widgets_config: WidgetsConfig::default(),
                deep_link_policy: DeepLinkPolicy::default(),
            }))
        } else {
            HostState::Plain
        };

        let runtime_mode = if matches!(state, HostState::Active(_)) {
            HostRuntimeMode::Active
        } else {
            HostRuntimeMode::Plain
        };
        tracing::debug!(?stack_mode, ?runtime_mode, "initialized OurioHostRuntime");

        Self { stack_mode, state }
    }

    /// Return the underlying [`EffectiveStackMode`].
    #[must_use]
    pub const fn stack_mode(&self) -> EffectiveStackMode {
        self.stack_mode
    }

    /// Return the active [`HostRuntimeMode`].
    #[must_use]
    pub const fn mode(&self) -> HostRuntimeMode {
        match self.state {
            HostState::Plain => HostRuntimeMode::Plain,
            HostState::Active(_) => HostRuntimeMode::Active,
        }
    }

    /// Return `true` when running in inert `--plain` or plain-fallback mode.
    #[must_use]
    pub const fn is_plain(&self) -> bool {
        matches!(self.state, HostState::Plain)
    }

    /// Return `true` when the Ourio host subsystems are active.
    #[must_use]
    pub const fn is_active(&self) -> bool {
        matches!(self.state, HostState::Active(_))
    }

    fn active(&self) -> Option<&ActiveHostState> {
        match &self.state {
            HostState::Plain => None,
            HostState::Active(active) => Some(active),
        }
    }

    fn active_mut(&mut self) -> Option<&mut ActiveHostState> {
        match &mut self.state {
            HostState::Plain => None,
            HostState::Active(active) => Some(active),
        }
    }

    /// Return a shared reference to the RenderFrame host bridge when active.
    #[must_use]
    pub fn renderframe(&self) -> Option<&RenderFrameHostBridge> {
        self.active().map(|a| &a.renderframe)
    }

    /// Return a mutable reference to the RenderFrame host bridge when active.
    pub fn renderframe_mut(&mut self) -> Option<&mut RenderFrameHostBridge> {
        self.active_mut().map(|a| &mut a.renderframe)
    }

    /// Return a shared reference to the workspace/switcher/history controller when active.
    #[must_use]
    pub fn workspace(&self) -> Option<&WorkspaceHostController> {
        self.active().map(|a| &a.workspace)
    }

    /// Return a mutable reference to the workspace/switcher/history controller when active.
    pub fn workspace_mut(&mut self) -> Option<&mut WorkspaceHostController> {
        self.active_mut().map(|a| &mut a.workspace)
    }

    /// Apply a decoded `RenderFrame` when active; strict no-op in plain mode.
    ///
    /// # Errors
    ///
    /// Returns [`HostError::RenderFrameDecode`] if frame application fails.
    pub fn apply_render_frame(
        &mut self,
        frame: &DecodedFrame<'_>,
    ) -> Result<(), HostError> {
        let Some(active) = self.active_mut() else {
            return Ok(());
        };
        let _ = active.renderframe.apply_frame(frame)?;
        Ok(())
    }

    /// Notify the host of a terminal grid resize; strict no-op in plain mode.
    pub fn on_resize(&mut self, cols: u16, rows: u16) {
        if let Some(active) = self.active_mut() {
            active.renderframe.on_resize(cols, rows);
        }
    }

    /// Notify the host of a window visibility change; strict no-op in plain mode.
    pub fn on_visibility(&mut self, visibility: WindowVisibility) {
        if let Some(active) = self.active_mut() {
            let _ = active.renderframe.on_visibility(visibility);
        }
    }

    /// Route a keyboard event through the RenderFrame bridge when active.
    #[must_use]
    pub fn on_key(&self, event: &KeyEvent) -> Option<RoutedKeyInput> {
        self.active()?.renderframe.route_key(event)
    }

    /// Route a mouse event through the RenderFrame bridge when active.
    pub fn on_mouse(&mut self, event: &MouseInputEvent) -> Option<RoutedMouseInput> {
        self.active_mut()?.renderframe.route_mouse(event)
    }

    /// Toggle the workspace switcher sidebar; returns `false` in plain mode.
    pub fn toggle_switcher(&mut self) -> bool {
        let Some(active) = self.active_mut() else {
            return false;
        };
        active.workspace.toggle_sidebar() != SidebarMode::Hidden
    }

    /// Toggle the workspace fuzzy overview overlay; returns `false` in plain mode.
    pub fn toggle_overview(&mut self) -> bool {
        let Some(active) = self.active_mut() else {
            return false;
        };
        active.workspace.toggle_overview()
    }

    /// Toggle the scoped history search palette; returns `false` in plain mode.
    pub fn toggle_history_palette(&mut self) -> bool {
        let Some(active) = self.active_mut() else {
            return false;
        };
        active.workspace.toggle_history_palette()
    }

    /// Return `true` if any Ourio visual layer (RenderFrame surface, sidebar,
    /// overview, or history palette) should be painted this frame.
    #[must_use]
    pub fn has_visual_overlay(&self) -> bool {
        let Some(active) = self.active() else {
            return false;
        };
        let renderframe_ready = active.renderframe.has_rendered_frame()
            && active.renderframe.integration_mode()
                == IntegrationMode::NativeRenderFrame;
        renderframe_ready
            || active.workspace.sidebar_mode() != SidebarMode::Hidden
            || active.workspace.is_overview_open()
            || active.workspace.is_history_palette_open()
    }

    /// Build a [`SugarloafDrawList`] when active and a RenderFrame surface is
    /// present; always returns `None` in plain mode.
    #[must_use]
    pub fn build_overlay_draw_list(
        &self,
        cell_w: f32,
        cell_h: f32,
        font_size: f32,
    ) -> Option<SugarloafDrawList> {
        let active = self.active()?;
        if !active.renderframe.has_rendered_frame()
            || active.renderframe.integration_mode() != IntegrationMode::NativeRenderFrame
        {
            return None;
        }
        Some(
            active
                .renderframe
                .build_draw_list(cell_w, cell_h, font_size),
        )
    }

    /// Validate a workspace deep link against the host's [`DeepLinkPolicy`].
    ///
    /// # Errors
    ///
    /// Returns [`DeepLinkError`] if `uri` is rejected by policy.
    pub fn validate_deep_link(&self, uri: &str) -> Result<DeepLink, DeepLinkError> {
        if let Some(active) = self.active() {
            parse_deep_link(uri, &active.deep_link_policy)
        } else {
            parse_deep_link(uri, &DeepLinkPolicy::default())
        }
    }

    /// Return a shared reference to the live Zellij bridge state when active.
    #[must_use]
    pub fn zellij_bridge(&self) -> Option<&BridgeState> {
        self.active().map(|a| &a.zellij_bridge)
    }

    /// Return a shared reference to the Zellij bridge recovery controller when active.
    #[must_use]
    pub fn zellij_recovery(&self) -> Option<&BridgeRecoveryController> {
        self.active()?.zellij_recovery.as_ref()
    }

    /// Return the active Ourio theme palette when active.
    #[must_use]
    pub fn theme_palette(&self) -> Option<&OurioThemePalette> {
        self.active().map(|a| &a.theme_palette)
    }

    /// Return the pane transition animation engine when active and initialized.
    #[must_use]
    pub fn pane_transitions(&self) -> Option<&PaneTransitionEngine> {
        self.active()?.pane_transitions.as_ref()
    }

    /// Return the Linux AccessKit accessibility tree builder when active.
    #[must_use]
    pub fn a11y_builder(&self) -> Option<&A11yTreeBuilder> {
        self.active().map(|a| &a.a11y_builder)
    }

    /// Return the typed Ourio settings model when active.
    #[must_use]
    pub fn settings(&self) -> Option<&OurioSettings> {
        self.active().map(|a| &a.settings)
    }

    /// Return the Wayland StatusNotifierItem tray controller when active.
    #[must_use]
    pub fn tray(&self) -> Option<&TrayController<NoopSniTransport>> {
        self.active().map(|a| &a.tray)
    }

    /// Return the Wayland/Hyprland Quake dropdown controller when active and initialized.
    #[must_use]
    pub fn quake(&self) -> Option<&QuakeController> {
        self.active()?.quake.as_ref()
    }

    /// Return the Linux OuroSearch runner provider when active.
    #[must_use]
    pub fn runner(&self) -> Option<&OuroSearchProvider> {
        self.active().map(|a| &a.runner)
    }

    /// Return the Ourio widgets configuration when active.
    #[must_use]
    pub fn widgets_config(&self) -> Option<&WidgetsConfig> {
        self.active().map(|a| &a.widgets_config)
    }
}
