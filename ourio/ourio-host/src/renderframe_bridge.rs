//! RenderFrame bridge translating `ourio-renderframe` surfaces, input routing,
//! parity state, OSC tracking, and viewport policies into renderer-agnostic
//! [`SugarloafDrawList`] primitives.

use ourio_osc_parity::{ParityLimits, ParityTracker};
use ourio_renderframe::client::CONTRACT_VERSION;
use ourio_renderframe::error::DecodeError;
use ourio_renderframe::frame::DecodedFrame;
use ourio_renderframe::proto::Size;
use ourio_renderframe::resize::{
    FallbackDecision, IntegrationMode, IntegrationSession, PendingResize,
    ResizeCoordinator, ResizeOutcome,
};
use ourio_renderframe::surface::{RenderSurface, SurfaceSnapshot};
use ourio_renderframe_input::{
    CursorAltScreenTracker, IdleWaitPolicy, KeyEvent, MouseInputEvent, PaneInputRouter,
    RoutedKeyTarget, RoutedMouseTarget, StackEncodedInput, StackEncodedMouse, encode_key,
    encode_mouse,
};
use ourio_renderframe_parity::{
    CrossPaneSearcher, GraphicsCompositor, GraphicsLimits, NormalizedSelection,
    ScrollbackLimits, ScrollbackStore, SearchMatch, SearchOptions, SelectionEngine,
    SelectionMode,
};
use ourio_viewport_policy::{
    CellSize, ClientAttachment, ClientId, PolicyTransition, ViewportPolicyController,
    ViewportPolicyError, WindowVisibility,
};

use crate::draw_list::build_draw_list_from_state;
pub use crate::draw_list::{
    DrawCursor, DrawGraphicsPlacement, DrawRect, DrawTextRun, SugarloafDrawList,
};

/// Routed and stack-encoded keyboard input ready for zero-alloc IPC dispatch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoutedKeyInput {
    /// Target pane and routing epoch.
    pub target: RoutedKeyTarget,
    /// Stack-allocated encoded wire bytes.
    pub encoded: StackEncodedInput,
}

/// Routed and stack-encoded mouse input ready for zero-alloc IPC dispatch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoutedMouseInput {
    /// Hit-tested pane and routing epoch.
    pub target: RoutedMouseTarget,
    /// Stack-allocated encoded SGR mouse bytes.
    pub encoded: StackEncodedMouse,
}

/// Unified RenderFrame host bridge composing surface state, input routing,
/// parity stores, OSC tracking, and viewport parking policies.
///
/// # Examples
///
/// ```
/// use ourio_host::RenderFrameHostBridge;
/// use ourio_renderframe::resize::IntegrationMode;
///
/// let bridge = RenderFrameHostBridge::new(80, 24);
/// assert_eq!(bridge.integration_mode(), IntegrationMode::NativeRenderFrame);
/// assert!(!bridge.has_rendered_frame());
/// ```
pub struct RenderFrameHostBridge {
    surface: RenderSurface,
    cursor_tracker: CursorAltScreenTracker,
    input_router: PaneInputRouter,
    graphics_compositor: GraphicsCompositor,
    scrollback: Option<ScrollbackStore>,
    selection: SelectionEngine,
    searcher: CrossPaneSearcher,
    resize: ResizeCoordinator,
    integration: IntegrationSession,
    viewport_policy: ViewportPolicyController,
    osc_tracker: ParityTracker,
    primary_client_id: Option<ClientId>,
    has_frame: bool,
}

impl RenderFrameHostBridge {
    /// Construct a new RenderFrame bridge sized to `(cols, rows)`.
    #[must_use]
    pub fn new(cols: u16, rows: u16) -> Self {
        let safe_cols = cols.max(1);
        let safe_rows = rows.max(1);
        let mut viewport_policy = ViewportPolicyController::new();
        let primary_client_id = ClientId::new("ourio-primary").ok();
        if let (Some(cid), Ok(cell_size)) = (
            primary_client_id.clone(),
            CellSize::new(safe_cols, safe_rows),
        ) {
            let _ = viewport_policy.attach(ClientAttachment {
                client_id: cid,
                session_name: "default".to_owned(),
                active_tab_id: 1,
                size: cell_size,
                visibility: WindowVisibility::VisibleFocused,
            });
        }

        let graphics_compositor = GraphicsCompositor::new(GraphicsLimits::default());
        let scrollback = ScrollbackStore::new(ScrollbackLimits::default()).ok();

        Self {
            surface: RenderSurface::new(safe_cols, safe_rows),
            cursor_tracker: CursorAltScreenTracker::new(),
            input_router: PaneInputRouter::new(),
            graphics_compositor,
            scrollback,
            selection: SelectionEngine::new(),
            searcher: CrossPaneSearcher::new(),
            resize: ResizeCoordinator::new(Size {
                cols: u32::from(safe_cols),
                rows: u32::from(safe_rows),
            }),
            integration: IntegrationSession::new_native(CONTRACT_VERSION),
            viewport_policy,
            osc_tracker: ParityTracker::new(ParityLimits::default()),
            primary_client_id,
            has_frame: false,
        }
    }

    /// Return the currently active [`IntegrationMode`].
    #[must_use]
    pub const fn integration_mode(&self) -> IntegrationMode {
        self.integration.mode()
    }

    /// Return the idle-wait contract verifying zero background wakeups.
    #[must_use]
    pub const fn idle_policy(&self) -> IdleWaitPolicy {
        self.input_router.idle_policy()
    }

    /// Return `true` after at least one decoded `RenderFrame` has been applied.
    #[must_use]
    pub const fn has_rendered_frame(&self) -> bool {
        self.has_frame
    }

    /// Apply a decoded binary `RenderFrame`, updating surface cells, scrollback,
    /// graphics compositor state, cursor, sideband modes, pane routing layout,
    /// and resize reconciliation.
    ///
    /// # Errors
    ///
    /// Returns [`DecodeError`] if the surface fails to apply `frame`.
    pub fn apply_frame(
        &mut self,
        frame: &DecodedFrame<'_>,
    ) -> Result<ResizeOutcome, DecodeError> {
        if self.integration.mode() != IntegrationMode::NativeRenderFrame {
            return Ok(ResizeOutcome::Steady);
        }
        let decision = self.integration.evaluate_wire_version(frame.header.version);
        if matches!(decision, FallbackDecision::FallbackToSideChannel(_)) {
            return Ok(ResizeOutcome::Steady);
        }

        // Capture evicted rows into per-pane scrollback BEFORE overwriting surface cells.
        if !frame.header.clear()
            && let Some(scrollback) = self.scrollback.as_mut()
        {
            let pre_snap = self.surface.snapshot();
            let _ = scrollback.ingest_frame_scrolls(&pre_snap, frame);
        }

        self.surface.apply(frame)?;

        // Drain scroll deltas and prune closed panes so surface queues stay bounded.
        let _ = self.surface.take_scroll_deltas();
        let pane_count = self.surface.snapshot().panes().len();
        if let Some(scrollback) = self.scrollback.as_mut() {
            scrollback.prune_panes_from(pane_count);
        }

        if frame.header.clear() {
            self.graphics_compositor.clear_all();
        }
        if let Err(err) = self
            .graphics_compositor
            .apply_surface_events(&mut self.surface)
        {
            tracing::warn!(%err, "graphics compositor reported error while draining surface events");
        }

        if !frame.sideband.is_empty() {
            self.cursor_tracker.apply_sideband(frame.sideband);
        }
        let outcome = self.resize.observe_frame(
            Size {
                cols: u32::from(frame.header.cols),
                rows: u32::from(frame.header.rows),
            },
            frame.header.seq,
        );
        let panes = self.surface.snapshot().panes();
        let _epoch = self.input_router.update_layout(panes);
        self.has_frame = true;

        tracing::trace!(
            cols = frame.header.cols,
            rows = frame.header.rows,
            seq = frame.header.seq,
            "applied RenderFrame to host bridge"
        );
        Ok(outcome)
    }

    /// Queue a coalesced native window resize request.
    pub fn on_resize(&mut self, cols: u16, rows: u16) {
        let safe_cols = cols.max(1);
        let safe_rows = rows.max(1);
        self.resize.request_window_resize(Size {
            cols: u32::from(safe_cols),
            rows: u32::from(safe_rows),
        });
        if let (Some(cid), Ok(cell_size)) = (
            self.primary_client_id.as_ref(),
            CellSize::new(safe_cols, safe_rows),
        ) {
            let _ = self.viewport_policy.update_size(cid, cell_size);
        }
    }

    /// Take the coalesced pending window resize ready to send over IPC.
    pub fn take_pending_resize(&mut self) -> Option<PendingResize> {
        self.resize.take_pending_resize()
    }

    /// Notify the viewport policy controller of a window visibility change
    /// (focus, occlusion, minimization) to drive zero-clamping auto-parking.
    ///
    /// # Errors
    ///
    /// Returns [`ViewportPolicyError`] if the client is not attached.
    pub fn on_visibility(
        &mut self,
        visibility: WindowVisibility,
    ) -> Result<PolicyTransition, ViewportPolicyError> {
        let Some(cid) = self.primary_client_id.as_ref() else {
            return Ok(PolicyTransition {
                actions: Vec::new(),
                audit_events: Vec::new(),
            });
        };
        self.viewport_policy.update_visibility(cid, visibility)
    }

    /// Route and encode a keyboard event against the active pane layout.
    #[must_use]
    pub fn route_key(&self, event: &KeyEvent) -> Option<RoutedKeyInput> {
        if self.integration.mode() != IntegrationMode::NativeRenderFrame {
            return None;
        }
        let target = self
            .input_router
            .route_key(self.surface.snapshot().panes())?;
        let encoded = encode_key(event, &self.cursor_tracker.state()).ok()?;
        Some(RoutedKeyInput { target, encoded })
    }

    /// Route and encode a mouse event against the active pane layout using
    /// pane-local coordinates for the hit-tested target pane.
    pub fn route_mouse(&mut self, event: &MouseInputEvent) -> Option<RoutedMouseInput> {
        if self.integration.mode() != IntegrationMode::NativeRenderFrame {
            return None;
        }
        let target = self
            .input_router
            .route_mouse(self.surface.snapshot().panes(), event)?;
        let local_event = MouseInputEvent {
            col: target.local_col,
            row: target.local_row,
            ..*event
        };
        let encoded = encode_mouse(&local_event, &self.cursor_tracker.state()).ok()?;
        Some(RoutedMouseInput { target, encoded })
    }

    /// Start a native surface selection at viewport `(col, row)`.
    pub fn start_selection(
        &mut self,
        col: u16,
        row: u16,
        mode: SelectionMode,
    ) -> Option<NormalizedSelection> {
        let snap = self.surface.snapshot();
        self.selection.start_at(&snap, col, row, mode).copied()
    }

    /// Update the active native surface selection endpoint to viewport `(col, row)`.
    pub fn update_selection(
        &mut self,
        col: u16,
        row: u16,
    ) -> Option<NormalizedSelection> {
        let snap = self.surface.snapshot();
        self.selection.update_end(&snap, col, row).copied()
    }

    /// Clear any active native surface selection.
    pub fn clear_selection(&mut self) {
        self.selection.clear();
    }

    /// Return a shared reference to the native selection engine.
    #[must_use]
    pub const fn selection(&self) -> &SelectionEngine {
        &self.selection
    }

    /// Execute a cross-pane search across visible panes and retained scrollback.
    pub fn set_search_query(&mut self, query: &str, options: SearchOptions) -> usize {
        let snap = self.surface.snapshot();
        if let Some(sb) = self.scrollback.as_ref() {
            self.searcher.search(&snap, sb, query, options)
        } else {
            self.searcher.clear();
            0
        }
    }

    /// Clear all cross-pane search matches and reset the navigation cursor.
    pub fn clear_search(&mut self) {
        self.searcher.clear();
    }

    /// Advance the cross-pane search cursor to the next match.
    pub fn next_search_match(&mut self) -> Option<&SearchMatch> {
        self.searcher.next_match()
    }

    /// Move the cross-pane search cursor to the previous match.
    pub fn prev_search_match(&mut self) -> Option<&SearchMatch> {
        self.searcher.prev_match()
    }

    /// Return a shared reference to the cross-pane searcher.
    #[must_use]
    pub const fn searcher(&self) -> &CrossPaneSearcher {
        &self.searcher
    }

    /// Cleanly degrade from native `RenderFrame` mode to Phase 1 `SideChannel` mode.
    pub fn fallback_to_side_channel(&mut self, detail: &str) -> FallbackDecision {
        self.integration.record_handshake_failure(detail)
    }

    /// Return a read-only snapshot of the active `RenderSurface`.
    #[must_use]
    pub fn surface_snapshot(&self) -> SurfaceSnapshot<'_> {
        self.surface.snapshot()
    }

    /// Return a shared reference to the graphics compositor.
    #[must_use]
    pub const fn graphics_compositor(&self) -> &GraphicsCompositor {
        &self.graphics_compositor
    }

    /// Return a shared reference to the parity scrollback store, if initialized.
    #[must_use]
    pub const fn scrollback(&self) -> Option<&ScrollbackStore> {
        self.scrollback.as_ref()
    }

    /// Return a shared reference to the OSC parity tracker.
    #[must_use]
    pub const fn osc_tracker(&self) -> &ParityTracker {
        &self.osc_tracker
    }

    /// Build a renderer-agnostic [`SugarloafDrawList`] from the current surface
    /// snapshot, graphics compositor, selection, and search state using logical
    /// cell metrics `(cell_w, cell_h, font_size)`.
    #[must_use]
    pub fn build_draw_list(
        &self,
        cell_w: f32,
        cell_h: f32,
        font_size: f32,
    ) -> SugarloafDrawList {
        let snap = self.surface.snapshot();
        build_draw_list_from_state(
            &snap,
            &self.graphics_compositor,
            &self.selection,
            &self.searcher,
            self.integration.mode(),
            cell_w,
            cell_h,
            font_size,
        )
    }
}
