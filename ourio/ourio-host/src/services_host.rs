//! Unified Linux host runtime composing Ourio stack mode, RenderFrame bridge,
//! workspace/switcher/history controllers, and auxiliary Linux services.

use std::sync::Arc;

use ourio_a11y_keymap::a11y::A11yTreeBuilder;
use ourio_links::{DeepLink, DeepLinkError, DeepLinkPolicy, parse_deep_link};
use ourio_renderframe::client::ClientConfig;
use ourio_renderframe::frame::{DecodedFrame, decode_frame};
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
use crate::settings_panel::SettingsPanelState;
use crate::transport::RenderFrameTransportHandle;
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

pub(crate) struct ActiveHostState {
    renderframe: RenderFrameHostBridge,
    transport: Option<RenderFrameTransportHandle>,
    pub(crate) workspace: WorkspaceHostController,
    zellij_bridge: BridgeState,
    zellij_recovery: Option<BridgeRecoveryController>,
    theme_palette: OurioThemePalette,
    pub(crate) pane_transitions: Option<PaneTransitionEngine>,
    a11y_builder: A11yTreeBuilder,
    pub(crate) settings: OurioSettings,
    tray: TrayController<NoopSniTransport>,
    quake: Option<QuakeController>,
    pub(crate) runner: OuroSearchProvider,
    widgets_config: WidgetsConfig,
    pub(crate) deep_link_policy: DeepLinkPolicy,
    settings_notice: Option<String>,
    pub(crate) settings_panel: SettingsPanelState,
}

impl ActiveHostState {
    fn flush_pending_resize(&mut self) {
        if let Some(transport) = self.transport.as_ref()
            && let Some(pending) = self.renderframe.take_pending_resize()
            && let Err(err) = transport.send_resize(pending.size)
        {
            tracing::warn!(
                %err,
                "failed to send live RenderFrame resize; falling back to SideChannel"
            );
            let _ = self
                .renderframe
                .fallback_to_side_channel(&format!("live resize send failed: {err}"));
            if let Some(mut handle) = self.transport.take() {
                handle.disconnect();
            }
        }
    }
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
    /// Construct a unified Linux host runtime from [`EffectiveStackMode`] with
    /// the built-in default settings.
    #[must_use]
    pub fn from_stack_mode(stack_mode: EffectiveStackMode) -> Self {
        Self::build(stack_mode, None)
    }

    /// Construct a unified Linux host runtime from [`EffectiveStackMode`] and
    /// the settings loaded at start-up.
    ///
    /// The live keys are applied at once; the sidebar still starts hidden. In
    /// `Plain` and `PlainFallback` the settings are dropped unused.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_host::OurioHostRuntime;
    /// use ourio_settings_adapter::OurioSettings;
    /// use ourio_stack::EffectiveStackMode;
    ///
    /// let mut settings = OurioSettings::default();
    /// settings.terminal.ourio.ui.sidebar_width_px = 320;
    /// let runtime = OurioHostRuntime::from_stack_mode_with_settings(
    ///     EffectiveStackMode::FullStack,
    ///     settings,
    /// );
    /// assert_eq!(runtime.workspace().map(|ws| ws.sidebar_width_px()), Some(320));
    /// ```
    #[must_use]
    pub fn from_stack_mode_with_settings(
        stack_mode: EffectiveStackMode,
        settings: OurioSettings,
    ) -> Self {
        Self::build(stack_mode, Some(settings))
    }

    /// `settings == None` means the built-in defaults; they are only built
    /// when the stack is active, so plain mode allocates no settings.
    fn build(stack_mode: EffectiveStackMode, settings: Option<OurioSettings>) -> Self {
        let state = if stack_mode.uses_zellij() {
            let zellij_recovery =
                BridgeRecoveryController::new("default", BackoffPolicy::default()).ok();
            let pane_transitions =
                PaneTransitionEngine::new(AnimationConfig::default()).ok();
            let quake = QuakeController::new(QuakeConfig::default()).ok();
            let resolved_settings = settings.unwrap_or_default();
            let settings_panel = SettingsPanelState::new(&resolved_settings);
            let mut active = Box::new(ActiveHostState {
                renderframe: RenderFrameHostBridge::new(80, 24),
                transport: None,
                workspace: WorkspaceHostController::new(),
                zellij_bridge: BridgeState::new(),
                zellij_recovery,
                theme_palette: OurioThemePalette::moinstech_dark(),
                pane_transitions,
                a11y_builder: A11yTreeBuilder::new(),
                settings: resolved_settings,
                tray: TrayController::new(NoopSniTransport),
                quake,
                runner: OuroSearchProvider::new(RunnerPrivacyConfig::default()),
                widgets_config: WidgetsConfig::default(),
                deep_link_policy: DeepLinkPolicy::default(),
                settings_notice: None,
                settings_panel,
            });
            crate::settings_apply::apply_wired_keys(&mut active);
            HostState::Active(active)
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

    pub(crate) fn active_mut(&mut self) -> Option<&mut ActiveHostState> {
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

    /// Connect a live event-driven `RenderFrame` Unix socket transport.
    ///
    /// Strict no-op returning `Ok(())` in `--plain` or `PlainFallback` mode
    /// (zero threads spawned).
    ///
    /// # Errors
    ///
    /// Returns [`HostError::RenderFrameIpc`] if connecting to the session socket
    /// or spawning the reader thread fails.
    pub fn connect_live_renderframe(
        &mut self,
        config: ClientConfig,
        wake_fn: Arc<dyn Fn() + Send + Sync>,
    ) -> Result<(), HostError> {
        let Some(active) = self.active_mut() else {
            return Ok(());
        };
        if let Some(mut existing) = active.transport.take() {
            existing.disconnect();
        }
        let handle = RenderFrameTransportHandle::connect(&config, wake_fn)?;
        active.transport = Some(handle);
        Ok(())
    }

    /// Drain queued raw `RenderFrame` payloads from the live socket transport,
    /// decode and apply them to [`RenderFrameHostBridge`], and fall back to
    /// [`IntegrationMode::SideChannel`] on any transport or protocol error.
    ///
    /// Returns the number of frames applied. Always returns `0` in plain mode
    /// or when disconnected.
    pub fn drain_live_frames(&mut self) -> usize {
        let Some(active) = self.active_mut() else {
            return 0;
        };
        let Some(transport) = active.transport.as_ref() else {
            return 0;
        };

        let frames = transport.drain_frames();
        let transport_error = transport.take_error();
        let still_running = transport.is_running();

        let mut applied = 0usize;
        let mut protocol_error: Option<String> = None;

        for raw in frames {
            match decode_frame(&raw) {
                Ok(decoded) => match active.renderframe.apply_frame(&decoded) {
                    Ok(_) => applied = applied.saturating_add(1),
                    Err(err) => {
                        protocol_error = Some(format!("apply live frame failed: {err}"));
                        break;
                    }
                },
                Err(err) => {
                    protocol_error = Some(format!("decode live frame failed: {err}"));
                    break;
                }
            }
        }

        if let Some(detail) = protocol_error.or(transport_error) {
            tracing::warn!(%detail, "live RenderFrame transport error; falling back to SideChannel");
            let _ = active.renderframe.fallback_to_side_channel(&detail);
            if let Some(mut handle) = active.transport.take() {
                handle.disconnect();
            }
        } else if !still_running {
            if let Some(mut handle) = active.transport.take() {
                handle.disconnect();
            }
        } else {
            active.flush_pending_resize();
        }

        applied
    }

    /// Cleanly shut down the live `RenderFrame` socket transport and join its
    /// reader thread. Strict no-op in plain mode or when already disconnected.
    pub fn disconnect_live_renderframe(&mut self) {
        let Some(active) = self.active_mut() else {
            return;
        };
        if let Some(mut handle) = active.transport.take() {
            handle.disconnect();
        }
    }

    /// Return `true` when a live `RenderFrame` socket transport is connected.
    #[must_use]
    pub fn is_live_transport_connected(&self) -> bool {
        self.active()
            .and_then(|a| a.transport.as_ref())
            .is_some_and(RenderFrameTransportHandle::is_running)
    }

    /// Notify the host of a terminal grid resize; strict no-op in plain mode.
    pub fn on_resize(&mut self, cols: u16, rows: u16) {
        if let Some(active) = self.active_mut() {
            active.renderframe.on_resize(cols, rows);
            active.flush_pending_resize();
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

    /// Return `true` when the workspace overview modal overlay is open.
    #[must_use]
    pub fn is_overview_open(&self) -> bool {
        self.active()
            .is_some_and(|a| a.workspace.is_overview_open())
    }

    /// Return `true` when the scoped history search palette modal overlay is open.
    #[must_use]
    pub fn is_history_palette_open(&self) -> bool {
        self.active()
            .is_some_and(|a| a.workspace.is_history_palette_open())
    }

    /// Toggle the in-terminal live settings panel; returns `false` in plain mode.
    pub fn toggle_settings_panel(&mut self) -> bool {
        let Some(active) = self.active_mut() else {
            return false;
        };
        let open = active.settings_panel.toggle(&active.settings);
        tracing::debug!(
            component = "settings-panel",
            open,
            "ourio_settings_panel_toggled"
        );
        open
    }

    /// Return `true` when the in-terminal live settings panel modal overlay is open.
    #[must_use]
    pub fn is_settings_panel_open(&self) -> bool {
        self.active().is_some_and(|a| a.settings_panel.is_open())
    }

    /// Return a shared reference to [`SettingsPanelState`] when active.
    #[must_use]
    pub fn settings_panel(&self) -> Option<&SettingsPanelState> {
        self.active().map(|a| &a.settings_panel)
    }

    /// Return a mutable reference to [`SettingsPanelState`] when active.
    pub fn settings_panel_mut(&mut self) -> Option<&mut SettingsPanelState> {
        self.active_mut().map(|a| &mut a.settings_panel)
    }

    /// Return `true` if any Ourio visual layer (RenderFrame surface, sidebar,
    /// overview, history palette, settings panel, or settings notice) should be
    /// painted this frame.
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
            || active.settings_panel.is_open()
            || active.settings_notice.is_some()
    }

    /// Show or clear the settings status notice (already redacted by the
    /// caller); strict no-op in plain mode.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_host::OurioHostRuntime;
    /// use ourio_stack::EffectiveStackMode;
    ///
    /// let mut runtime = OurioHostRuntime::from_stack_mode(EffectiveStackMode::FullStack);
    /// runtime.set_settings_notice(Some("settings reloaded".to_owned()));
    /// assert!(runtime.has_visual_overlay());
    /// runtime.set_settings_notice(None);
    /// assert!(!runtime.has_visual_overlay());
    /// ```
    pub fn set_settings_notice(&mut self, notice: Option<String>) {
        if let Some(active) = self.active_mut() {
            active.settings_notice = notice;
        }
    }

    /// Return the settings status notice to paint, if any.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_host::OurioHostRuntime;
    /// use ourio_stack::EffectiveStackMode;
    ///
    /// let mut runtime = OurioHostRuntime::from_stack_mode(EffectiveStackMode::FullStack);
    /// assert_eq!(runtime.settings_notice(), None);
    /// runtime.set_settings_notice(Some("notice".to_owned()));
    /// assert_eq!(runtime.settings_notice(), Some("notice"));
    ///
    /// let mut plain = OurioHostRuntime::from_stack_mode(EffectiveStackMode::Plain);
    /// plain.set_settings_notice(Some("ignored".to_owned()));
    /// assert_eq!(plain.settings_notice(), None);
    /// ```
    #[must_use]
    pub fn settings_notice(&self) -> Option<&str> {
        self.active()?.settings_notice.as_deref()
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

    /// Return a mutable reference to the pane transition animation engine when
    /// active and initialized; always `None` in plain mode.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_host::OurioHostRuntime;
    /// use ourio_stack::EffectiveStackMode;
    ///
    /// let mut runtime = OurioHostRuntime::from_stack_mode(EffectiveStackMode::FullStack);
    /// assert!(runtime.pane_transitions_mut().is_some());
    ///
    /// let mut plain = OurioHostRuntime::from_stack_mode(EffectiveStackMode::Plain);
    /// assert!(plain.pane_transitions_mut().is_none());
    /// ```
    pub fn pane_transitions_mut(&mut self) -> Option<&mut PaneTransitionEngine> {
        self.active_mut()?.pane_transitions.as_mut()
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
