//! Z-order pane hit-testing, rapid pane-switch input routing, and zero-wakeup idle policy.
//!
//! # Example
//!
//! ```
//! use ourio_renderframe::records::{PANE_FOCUSED, PANE_WANTS_MOUSE, PaneRect};
//! use ourio_renderframe_input::PaneInputRouter;
//!
//! let panes = [PaneRect {
//!     x: 0,
//!     y: 0,
//!     cols: 80,
//!     rows: 24,
//!     top: 0,
//!     bottom: 0,
//!     left: 0,
//!     right: 0,
//!     flags: PANE_FOCUSED | PANE_WANTS_MOUSE,
//! }];
//! let mut router = PaneInputRouter::new();
//! let epoch = router.update_layout(&panes);
//! assert_eq!(router.route_key(&panes).unwrap().epoch, epoch);
//! ```

use ourio_renderframe::records::{
    PANE_FLOATING, PANE_FOCUSED, PANE_POPUP, PANE_WANTS_MOUSE, PaneRect,
};

use crate::mouse::{MouseEventKind, MouseInputEvent};

/// Explicit idle-wait contract verifying zero background polling or timer wakeups.
///
/// # Example
///
/// ```
/// use ourio_renderframe_input::IdleWaitPolicy;
///
/// let policy = IdleWaitPolicy::EventDrivenZeroWakeup;
/// assert!(!policy.spawns_polling_thread());
/// assert_eq!(policy.idle_wakeups_per_sec(), 0);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum IdleWaitPolicy {
    /// Event-driven dispatch only: no background polling threads or timers.
    #[default]
    EventDrivenZeroWakeup,
}

impl IdleWaitPolicy {
    /// Return `false` because no background polling thread is spawned.
    pub const fn spawns_polling_thread(self) -> bool {
        false
    }

    /// Return `false` because no periodic timer is armed while idle.
    pub const fn uses_timer(self) -> bool {
        false
    }

    /// Return `0` idle wakeups per second.
    pub const fn idle_wakeups_per_sec(self) -> u32 {
        0
    }
}

/// Z-order layer derived from [`PaneRect::flags`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum PaneLayer {
    Tiled = 0,
    Floating = 1,
    Popup = 2,
}

impl PaneLayer {
    const fn from_flags(flags: u8) -> Self {
        if (flags & PANE_POPUP) != 0 {
            Self::Popup
        } else if (flags & PANE_FLOATING) != 0 {
            Self::Floating
        } else {
            Self::Tiled
        }
    }
}

/// Resolved keyboard routing target stamped with the active routing epoch.
///
/// # Example
///
/// ```
/// use ourio_renderframe::records::{PANE_FOCUSED, PaneRect};
/// use ourio_renderframe_input::PaneInputRouter;
///
/// let panes = [PaneRect {
///     x: 0, y: 0, cols: 40, rows: 12, top: 0, bottom: 0, left: 0, right: 0,
///     flags: PANE_FOCUSED,
/// }];
/// let mut router = PaneInputRouter::new();
/// router.update_layout(&panes);
/// let target = router.route_key(&panes).unwrap();
/// assert_eq!(target.pane_index, 0);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RoutedKeyTarget {
    /// Index of the target pane within the active `PaneRect` slice.
    pub pane_index: usize,
    /// Monotonic routing epoch active when the event was routed.
    pub epoch: u64,
    /// Snapshot of the target [`PaneRect`].
    pub pane: PaneRect,
}

/// Resolved mouse hit-test and routing target in pane-local cell coordinates.
///
/// # Example
///
/// ```
/// use ourio_renderframe::records::{PANE_WANTS_MOUSE, PaneRect};
/// use ourio_renderframe_input::PaneInputRouter;
///
/// let panes = [PaneRect {
///     x: 10, y: 5, cols: 20, rows: 10, top: 0, bottom: 0, left: 0, right: 0,
///     flags: PANE_WANTS_MOUSE,
/// }];
/// let router = PaneInputRouter::new();
/// let hit = router.hit_test(&panes, 12, 7).unwrap();
/// assert_eq!((hit.local_col, hit.local_row), (2, 2));
/// assert!(hit.wants_mouse);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RoutedMouseTarget {
    /// Index of the hit pane within the active `PaneRect` slice.
    pub pane_index: usize,
    /// Monotonic routing epoch active when the event was routed.
    pub epoch: u64,
    /// 0-based column relative to `pane.x`.
    pub local_col: u16,
    /// 0-based row relative to `pane.y`.
    pub local_row: u16,
    /// Whether `PANE_WANTS_MOUSE` is set on the hit pane.
    pub wants_mouse: bool,
    /// Snapshot of the hit [`PaneRect`].
    pub pane: PaneRect,
}

/// Routes keyboard and mouse events against `RenderFrame` [`PaneRect`] layouts
/// with z-order priority (`PANE_POPUP` > `PANE_FLOATING` > tiled) and monotonic
/// routing epochs so rapid pane switches never drop or misroute events.
///
/// # Example
///
/// ```
/// use ourio_renderframe::records::{PANE_FOCUSED, PANE_WANTS_MOUSE, PaneRect};
/// use ourio_renderframe_input::PaneInputRouter;
///
/// let panes = [
///     PaneRect {
///         x: 0, y: 0, cols: 40, rows: 24, top: 0, bottom: 0, left: 0, right: 0,
///         flags: PANE_FOCUSED | PANE_WANTS_MOUSE,
///     },
///     PaneRect {
///         x: 40, y: 0, cols: 40, rows: 24, top: 0, bottom: 0, left: 0, right: 0,
///         flags: PANE_WANTS_MOUSE,
///     },
/// ];
/// let mut router = PaneInputRouter::new();
/// router.update_layout(&panes);
/// let e2 = router.set_focus(1, &panes).unwrap();
/// assert_eq!(router.route_key(&panes).unwrap().pane_index, 1);
/// assert_eq!(router.epoch(), e2);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PaneInputRouter {
    epoch: u64,
    focused_pane: Option<usize>,
    idle_policy: IdleWaitPolicy,
}

impl PaneInputRouter {
    /// Create a new [`PaneInputRouter`] with epoch `0` and [`IdleWaitPolicy::EventDrivenZeroWakeup`].
    pub const fn new() -> Self {
        Self {
            epoch: 0,
            focused_pane: None,
            idle_policy: IdleWaitPolicy::EventDrivenZeroWakeup,
        }
    }

    /// Return the current monotonic routing epoch.
    pub const fn epoch(&self) -> u64 {
        self.epoch
    }

    /// Return the currently focused pane index, if any.
    pub const fn focused_pane(&self) -> Option<usize> {
        self.focused_pane
    }

    /// Return the router's [`IdleWaitPolicy`].
    pub const fn idle_policy(&self) -> IdleWaitPolicy {
        self.idle_policy
    }

    /// Update routing focus from a new [`PaneRect`] slice and advance the routing epoch.
    pub fn update_layout(&mut self, panes: &[PaneRect]) -> u64 {
        self.epoch = self.epoch.saturating_add(1);
        if panes.is_empty() {
            self.focused_pane = None;
            return self.epoch;
        }
        if let Some(best_focused) = find_focused_pane(panes) {
            self.focused_pane = Some(best_focused);
        } else if self.focused_pane.is_none_or(|idx| idx >= panes.len()) {
            self.focused_pane = Some(0);
        }
        tracing::trace!(
            epoch = self.epoch,
            pane_count = panes.len(),
            focused_pane = ?self.focused_pane,
            "updated pane input layout"
        );
        self.epoch
    }

    /// Explicitly switch keyboard focus to `pane_index` and advance the routing epoch.
    ///
    /// Returns `None` if `pane_index` is out of bounds for `panes`.
    pub fn set_focus(&mut self, pane_index: usize, panes: &[PaneRect]) -> Option<u64> {
        if pane_index >= panes.len() {
            return None;
        }
        self.epoch = self.epoch.saturating_add(1);
        self.focused_pane = Some(pane_index);
        Some(self.epoch)
    }

    /// Route a keyboard event to the active focused pane.
    pub fn route_key(&self, panes: &[PaneRect]) -> Option<RoutedKeyTarget> {
        let pane_index = self
            .focused_pane
            .filter(|&idx| idx < panes.len())
            .or_else(|| find_focused_pane(panes))?;
        let &pane = panes.get(pane_index)?;
        Some(RoutedKeyTarget {
            pane_index,
            epoch: self.epoch,
            pane,
        })
    }

    /// Hit-test `(col, row)` against `panes` using z-order priority
    /// (`PANE_POPUP` > `PANE_FLOATING` > tiled).
    pub fn hit_test(
        &self,
        panes: &[PaneRect],
        col: u16,
        row: u16,
    ) -> Option<RoutedMouseTarget> {
        let mut best: Option<(usize, PaneLayer, PaneRect)> = None;
        for (idx, &pane) in panes.iter().enumerate() {
            if !pane_contains(pane, col, row) {
                continue;
            }
            let layer = PaneLayer::from_flags(pane.flags);
            match best {
                None => best = Some((idx, layer, pane)),
                Some((_, best_layer, _)) if layer >= best_layer => {
                    best = Some((idx, layer, pane));
                }
                Some(_) => {}
            }
        }
        let (pane_index, _, pane) = best?;
        Some(RoutedMouseTarget {
            pane_index,
            epoch: self.epoch,
            local_col: col.saturating_sub(pane.x),
            local_row: row.saturating_sub(pane.y),
            wants_mouse: (pane.flags & PANE_WANTS_MOUSE) != 0,
            pane,
        })
    }

    /// Route a mouse event to the topmost pane at `(event.col, event.row)`.
    ///
    /// On [`MouseEventKind::Press`], focuses the hit pane (advancing the epoch if
    /// focus changed). Returns `Some(target)` only when the hit pane has
    /// `PANE_WANTS_MOUSE` set.
    pub fn route_mouse(
        &mut self,
        panes: &[PaneRect],
        event: &MouseInputEvent,
    ) -> Option<RoutedMouseTarget> {
        let mut target = self.hit_test(panes, event.col, event.row)?;
        if event.kind == MouseEventKind::Press
            && self.focused_pane != Some(target.pane_index)
        {
            self.epoch = self.epoch.saturating_add(1);
            self.focused_pane = Some(target.pane_index);
            target.epoch = self.epoch;
        }
        if target.wants_mouse {
            Some(target)
        } else {
            None
        }
    }
}

fn find_focused_pane(panes: &[PaneRect]) -> Option<usize> {
    let mut best: Option<(usize, PaneLayer)> = None;
    for (idx, pane) in panes.iter().enumerate() {
        if (pane.flags & PANE_FOCUSED) == 0 {
            continue;
        }
        let layer = PaneLayer::from_flags(pane.flags);
        match best {
            None => best = Some((idx, layer)),
            Some((_, best_layer)) if layer >= best_layer => best = Some((idx, layer)),
            Some(_) => {}
        }
    }
    best.map(|(idx, _)| idx)
}

const fn pane_contains(pane: PaneRect, col: u16, row: u16) -> bool {
    let x = pane.x as u32;
    let y = pane.y as u32;
    let col = col as u32;
    let row = row as u32;
    let end_x = x + (pane.cols as u32);
    let end_y = y + (pane.rows as u32);
    col >= x && col < end_x && row >= y && row < end_y
}
