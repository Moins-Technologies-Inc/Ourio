//! Floating, popup, and WASM plugin pane overlays with multi-client isolation.
//!
//! Coordinates concurrent attached [`ClientId`]s, each with an independent
//! [`RenderSurface`], viewport size, focus target, and [`ScrollbackStore`], while
//! ensuring client-scoped overlays are purged on detach and never leak or corrupt
//! other attached clients.
//!
//! # Examples
//!
//! ```
//! use ourio_renderframe_parity::multiclient::{ClientId, MultiClientParityCoordinator};
//! use ourio_renderframe_parity::scrollback::ScrollbackLimits;
//!
//! let mut coord = MultiClientParityCoordinator::new(ScrollbackLimits::default()).unwrap();
//! coord.attach_client(ClientId(1), 80, 24).unwrap();
//! coord.attach_client(ClientId(2), 120, 40).unwrap();
//! assert_eq!(coord.client_count(), 2);
//! coord.detach_client(ClientId(1)).unwrap();
//! assert_eq!(coord.client_count(), 1);
//! ```

use std::collections::BTreeMap;

use ourio_renderframe::frame::DecodedFrame;
use ourio_renderframe::records::{
    PANE_FLOATING, PANE_PLUGIN_UI, PANE_POPUP, PANE_UNDER_FLOATING, PaneRect, TypedRecord,
};
use ourio_renderframe::surface::{RenderSurface, SurfaceSnapshot};

use crate::error::ParityError;
use crate::scrollback::{ScrollbackLimits, ScrollbackStore};

/// Unique identifier for an attached `RenderFrame` client.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ClientId(pub u64);

/// Classification of an overlay pane managed by [`MultiClientParityCoordinator`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum OverlayKind {
    /// Floating pane (`PANE_FLOATING`).
    Floating,
    /// WASM plugin UI pane (`PANE_PLUGIN_UI`).
    PluginUi,
    /// Modal popup overlay (`PANE_POPUP`).
    Popup,
}

impl OverlayKind {
    /// Corresponding `PANE_*` geometry flag bit.
    pub const fn flag_bit(self) -> u8 {
        match self {
            Self::Floating => PANE_FLOATING,
            Self::PluginUi => PANE_PLUGIN_UI,
            Self::Popup => PANE_POPUP,
        }
    }
}

/// Active floating, popup, or WASM plugin overlay pane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OverlayPane {
    /// Stable overlay pane identifier.
    pub pane_id: u32,
    /// Overlay z-class (`Floating`, `PluginUi`, or `Popup`).
    pub kind: OverlayKind,
    /// Unclamped overlay rectangle.
    pub rect: PaneRect,
    /// `None` for session-shared overlays, or `Some(client_id)` for client-scoped overlays.
    pub owner_client: Option<ClientId>,
    /// Optional plugin identifier for `OverlayKind::PluginUi` WASM plugin panes.
    pub plugin_name: Option<String>,
}

/// Isolated per-client render state (surface, scrollback, dimensions, focus).
#[derive(Debug, Clone)]
pub struct ClientViewport {
    client_id: ClientId,
    viewport_cols: u16,
    viewport_rows: u16,
    surface: RenderSurface,
    scrollbacks: ScrollbackStore,
    focused_pane: Option<usize>,
}

impl ClientViewport {
    /// Client identifier.
    pub const fn client_id(&self) -> ClientId {
        self.client_id
    }

    /// Current viewport width in columns.
    pub const fn cols(&self) -> u16 {
        self.viewport_cols
    }

    /// Current viewport height in rows.
    pub const fn rows(&self) -> u16 {
        self.viewport_rows
    }

    /// Read-only snapshot of this client's [`RenderSurface`].
    pub fn snapshot(&self) -> SurfaceSnapshot<'_> {
        self.surface.snapshot()
    }

    /// Mutable access to this client's [`RenderSurface`].
    pub fn surface_mut(&mut self) -> &mut RenderSurface {
        &mut self.surface
    }

    /// Read-only access to this client's [`ScrollbackStore`].
    pub const fn scrollbacks(&self) -> &ScrollbackStore {
        &self.scrollbacks
    }

    /// Currently focused pane index for this client, if any.
    pub const fn focused_pane(&self) -> Option<usize> {
        self.focused_pane
    }
}

/// Multi-client coordinator managing isolated client viewports and floating,
/// popup, and WASM plugin (`PANE_PLUGIN_UI`) overlay lifecycles.
#[derive(Debug, Clone)]
pub struct MultiClientParityCoordinator {
    scrollback_limits: ScrollbackLimits,
    clients: BTreeMap<ClientId, ClientViewport>,
    overlays: BTreeMap<u32, OverlayPane>,
}

impl MultiClientParityCoordinator {
    /// Create a new coordinator with validated per-client scrollback limits.
    ///
    /// # Errors
    ///
    /// Returns [`ParityError::InvalidLimit`] if `scrollback_limits` is invalid.
    pub fn new(scrollback_limits: ScrollbackLimits) -> Result<Self, ParityError> {
        let _ = ScrollbackStore::new(scrollback_limits)?;
        Ok(Self {
            scrollback_limits,
            clients: BTreeMap::new(),
            overlays: BTreeMap::new(),
        })
    }

    /// Attach a new client with its own `(cols, rows)` [`RenderSurface`].
    ///
    /// # Errors
    ///
    /// Returns [`ParityError::DuplicateClient`] if `client_id` is already attached.
    pub fn attach_client(
        &mut self,
        client_id: ClientId,
        cols: u16,
        rows: u16,
    ) -> Result<(), ParityError> {
        if self.clients.contains_key(&client_id) {
            return Err(ParityError::DuplicateClient {
                client_id: client_id.0,
            });
        }
        let scrollbacks = ScrollbackStore::new(self.scrollback_limits)?;
        self.clients.insert(
            client_id,
            ClientViewport {
                client_id,
                viewport_cols: cols,
                viewport_rows: rows,
                surface: RenderSurface::new(cols, rows),
                scrollbacks,
                focused_pane: None,
            },
        );
        tracing::debug!(
            client_id = client_id.0,
            cols,
            rows,
            "attached render client"
        );
        Ok(())
    }

    /// Detach `client_id`, releasing its viewport and purging any client-scoped
    /// overlays owned by `client_id` to prevent stale overlay leaks.
    ///
    /// # Errors
    ///
    /// Returns [`ParityError::UnknownClient`] if `client_id` is not attached.
    pub fn detach_client(&mut self, client_id: ClientId) -> Result<(), ParityError> {
        if self.clients.remove(&client_id).is_none() {
            return Err(ParityError::UnknownClient {
                client_id: client_id.0,
            });
        }
        let before = self.overlays.len();
        self.overlays
            .retain(|_, ov| ov.owner_client != Some(client_id));
        let purged = before.saturating_sub(self.overlays.len());
        tracing::debug!(
            client_id = client_id.0,
            purged_overlays = purged,
            "detached render client"
        );
        Ok(())
    }

    /// Resize a single client's target viewport dimensions without affecting any
    /// other attached client and without wiping surface sequence, ack pacing, or
    /// resident graphics state.
    ///
    /// # Errors
    ///
    /// Returns [`ParityError::UnknownClient`] if `client_id` is not attached.
    pub fn resize_client(
        &mut self,
        client_id: ClientId,
        cols: u16,
        rows: u16,
    ) -> Result<(), ParityError> {
        let viewport =
            self.clients
                .get_mut(&client_id)
                .ok_or(ParityError::UnknownClient {
                    client_id: client_id.0,
                })?;
        viewport.viewport_cols = cols;
        viewport.viewport_rows = rows;
        tracing::debug!(client_id = client_id.0, cols, rows, "resized render client");
        Ok(())
    }

    /// Update the focused pane index for `client_id` without affecting other clients.
    ///
    /// # Errors
    ///
    /// Returns [`ParityError::UnknownClient`] if `client_id` is not attached.
    pub fn set_client_focus(
        &mut self,
        client_id: ClientId,
        pane_index: Option<usize>,
    ) -> Result<(), ParityError> {
        let viewport =
            self.clients
                .get_mut(&client_id)
                .ok_or(ParityError::UnknownClient {
                    client_id: client_id.0,
                })?;
        viewport.focused_pane = pane_index;
        Ok(())
    }

    /// Apply a decoded `RenderFrame` strictly to `client_id`'s surface, capturing
    /// evicted scroll rows from the pre-apply snapshot, draining scroll deltas, and
    /// pruning scrollback/focus state if pane geometry shrinks.
    ///
    /// # Errors
    ///
    /// Returns [`ParityError::UnknownClient`] or [`ParityError::FrameDecode`].
    pub fn apply_frame_for_client(
        &mut self,
        client_id: ClientId,
        frame: &DecodedFrame<'_>,
    ) -> Result<(), ParityError> {
        let viewport =
            self.clients
                .get_mut(&client_id)
                .ok_or(ParityError::UnknownClient {
                    client_id: client_id.0,
                })?;

        let prev_cols = viewport.surface.snapshot().cols();
        let prev_rows = viewport.surface.snapshot().rows();
        let surface_resized =
            frame.header.cols != prev_cols || frame.header.rows != prev_rows;
        let has_geometry = frame
            .typed_records
            .iter()
            .any(|rec| matches!(rec, TypedRecord::Geometry(_)));

        // Capture evicted top rows BEFORE surface.apply() shifts or overwrites them.
        {
            let pre_snapshot = viewport.surface.snapshot();
            let _ = viewport
                .scrollbacks
                .ingest_frame_scrolls(&pre_snapshot, frame);
        }

        viewport.surface.apply(frame)?;
        viewport.viewport_cols = frame.header.cols;
        viewport.viewport_rows = frame.header.rows;
        let _ = viewport.surface.take_scroll_deltas();

        if has_geometry || surface_resized {
            let pane_count = viewport.surface.snapshot().panes().len();
            viewport.scrollbacks.prune_panes_from(pane_count);
            if let Some(focused) = viewport.focused_pane
                && focused >= pane_count
            {
                viewport.focused_pane = pane_count.checked_sub(1);
            }
        }
        Ok(())
    }

    /// Insert or update a floating, popup, or WASM plugin (`PANE_PLUGIN_UI`) overlay.
    ///
    /// Ensures the overlay's `PaneRect::flags` carries the matching `PANE_*` flag bit.
    ///
    /// # Errors
    ///
    /// Returns [`ParityError::UnknownClient`] if `overlay.owner_client` refers to
    /// an unattached client.
    pub fn upsert_overlay(
        &mut self,
        mut overlay: OverlayPane,
    ) -> Result<(), ParityError> {
        if let Some(owner) = overlay.owner_client
            && !self.clients.contains_key(&owner)
        {
            return Err(ParityError::UnknownClient { client_id: owner.0 });
        }
        overlay.rect.flags |= overlay.kind.flag_bit();
        self.overlays.insert(overlay.pane_id, overlay);
        Ok(())
    }

    /// Close and remove an overlay pane by `pane_id`. Returns `true` if it existed.
    pub fn close_overlay(&mut self, pane_id: u32) -> bool {
        self.overlays.remove(&pane_id).is_some()
    }

    /// Return all overlays visible to `client_id`, clamped to `client_id`'s viewport
    /// dimensions and ordered back-to-front (`Floating` -> `PluginUi` -> `Popup`).
    ///
    /// # Errors
    ///
    /// Returns [`ParityError::UnknownClient`] if `client_id` is not attached.
    pub fn visible_overlays_for_client(
        &self,
        client_id: ClientId,
    ) -> Result<Vec<OverlayPane>, ParityError> {
        let viewport =
            self.clients
                .get(&client_id)
                .ok_or(ParityError::UnknownClient {
                    client_id: client_id.0,
                })?;
        let cols = viewport.cols();
        let rows = viewport.rows();

        let mut visible: Vec<OverlayPane> = self
            .overlays
            .values()
            .filter(|ov| ov.owner_client.is_none() || ov.owner_client == Some(client_id))
            .filter_map(|ov| {
                let clamped = clamp_rect_to_viewport(ov.rect, cols, rows)?;
                let mut copy = ov.clone();
                copy.rect = clamped;
                Some(copy)
            })
            .collect();

        visible.sort_by_key(|ov| (ov.kind, ov.pane_id));
        Ok(visible)
    }

    /// Build the full pane list for `client_id` combining its tiled panes and
    /// clamped visible overlays, marking tiled panes overlapped by any overlay
    /// with `PANE_UNDER_FLOATING`.
    ///
    /// # Errors
    ///
    /// Returns [`ParityError::UnknownClient`] if `client_id` is not attached.
    pub fn composite_panes_for_client(
        &self,
        client_id: ClientId,
    ) -> Result<Vec<PaneRect>, ParityError> {
        let viewport =
            self.clients
                .get(&client_id)
                .ok_or(ParityError::UnknownClient {
                    client_id: client_id.0,
                })?;
        let overlays = self.visible_overlays_for_client(client_id)?;
        let mut panes: Vec<PaneRect> = viewport.snapshot().panes().to_vec();

        for pane in &mut panes {
            let is_overlay =
                (pane.flags & (PANE_FLOATING | PANE_POPUP | PANE_PLUGIN_UI)) != 0;
            if !is_overlay && overlays.iter().any(|ov| rects_overlap(*pane, ov.rect)) {
                pane.flags |= PANE_UNDER_FLOATING;
            }
        }
        for ov in overlays {
            panes.push(ov.rect);
        }
        Ok(panes)
    }

    /// Borrow an attached client's viewport state.
    pub fn client(&self, client_id: ClientId) -> Option<&ClientViewport> {
        self.clients.get(&client_id)
    }

    /// Number of currently attached clients.
    pub fn client_count(&self) -> usize {
        self.clients.len()
    }

    /// Number of currently active overlays across all clients.
    pub fn overlay_count(&self) -> usize {
        self.overlays.len()
    }
}

fn clamp_rect_to_viewport(rect: PaneRect, cols: u16, rows: u16) -> Option<PaneRect> {
    if cols == 0 || rows == 0 || rect.x >= cols || rect.y >= rows {
        return None;
    }
    let max_w = cols.saturating_sub(rect.x);
    let max_h = rows.saturating_sub(rect.y);
    let clamped_cols = rect.cols.min(max_w);
    let clamped_rows = rect.rows.min(max_h);
    if clamped_cols == 0 || clamped_rows == 0 {
        return None;
    }
    Some(PaneRect {
        cols: clamped_cols,
        rows: clamped_rows,
        ..rect
    })
}

fn rects_overlap(a: PaneRect, b: PaneRect) -> bool {
    let a_x2 = u32::from(a.x) + u32::from(a.cols);
    let a_y2 = u32::from(a.y) + u32::from(a.rows);
    let b_x2 = u32::from(b.x) + u32::from(b.cols);
    let b_y2 = u32::from(b.y) + u32::from(b.rows);
    u32::from(a.x) < b_x2
        && u32::from(b.x) < a_x2
        && u32::from(a.y) < b_y2
        && u32::from(b.y) < a_y2
}
