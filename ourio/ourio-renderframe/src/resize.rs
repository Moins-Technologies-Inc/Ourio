//! Native window/pane resize ownership, burst coalescing, and clean fallback to Phase 1
//! side-channel integration.
//!
//! # Example
//!
//! ```
//! use ourio_renderframe::proto::Size;
//! use ourio_renderframe::resize::{ResizeCoordinator, ResizeOutcome};
//!
//! let mut coord = ResizeCoordinator::new(Size { cols: 80, rows: 24 });
//! coord.request_window_resize(Size { cols: 100, rows: 30 });
//! let req = coord.take_pending_resize().unwrap();
//! assert_eq!(req.size, Size { cols: 100, rows: 30 });
//! assert_eq!(
//!     coord.observe_frame(Size { cols: 100, rows: 30 }, 1),
//!     ResizeOutcome::Settled { generation: req.generation }
//! );
//! ```

use std::collections::HashMap;

use crate::error::FallbackReason;
use crate::frame::{OLDEST_WIRE_VERSION, WIRE_VERSION};
use crate::proto::Size;

/// Dispatched resize request tagged with a monotonic generation counter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PendingResize {
    /// Target viewport or pane size.
    pub size: Size,
    /// Monotonic generation assigned when the resize was requested.
    pub generation: u64,
}

/// Result of reconciling an incoming `RenderFrame` size against in-flight resize state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResizeOutcome {
    /// No resize was in flight; frame matches steady state.
    Steady,
    /// Incoming frame still carries pre-resize dimensions while a newer generation is in flight.
    StaleWhileResizing {
        /// Generation currently awaiting confirmation from the server.
        pending_generation: u64,
    },
    /// Incoming frame confirmed the in-flight resize target dimensions.
    Settled {
        /// Settled generation counter.
        generation: u64,
    },
}

/// Owns native window and per-pane resize bursts, coalescing rapid requests to prevent
/// flicker and dimension desynchronization.
#[derive(Debug, Clone)]
pub struct ResizeCoordinator {
    active_size: Size,
    generation: u64,
    queued_window_resize: Option<PendingResize>,
    in_flight_window_resize: Option<PendingResize>,
    last_observed_seq: Option<u64>,
    queued_pane_resizes: HashMap<u32, PendingResize>,
}

fn clamp_size(size: Size) -> Size {
    let max = u32::from(u16::MAX);
    Size {
        cols: size.cols.clamp(1, max),
        rows: size.rows.clamp(1, max),
    }
}

impl ResizeCoordinator {
    /// Create a coordinator initialized at `initial_size` (clamped to `1..=u16::MAX`).
    pub fn new(initial_size: Size) -> Self {
        Self {
            active_size: clamp_size(initial_size),
            generation: 0,
            queued_window_resize: None,
            in_flight_window_resize: None,
            last_observed_seq: None,
            queued_pane_resizes: HashMap::new(),
        }
    }

    /// Active settled viewport size.
    pub const fn active_size(&self) -> Size {
        self.active_size
    }

    /// Latest monotonic resize generation.
    pub const fn generation(&self) -> u64 {
        self.generation
    }

    /// Returns `true` while a dispatched window resize has not yet been confirmed by a frame.
    pub const fn has_in_flight_resize(&self) -> bool {
        self.in_flight_window_resize.is_some()
    }

    /// Queue a native window resize request; rapid calls coalesce to the latest target size.
    ///
    /// Requested dimensions are clamped to `1..=u16::MAX`.
    pub fn request_window_resize(&mut self, target: Size) {
        if target.cols == 0 || target.rows == 0 {
            return;
        }
        let target = clamp_size(target);
        let same_as_active = self.in_flight_window_resize.is_none()
            && self.queued_window_resize.is_none()
            && target == self.active_size;
        if same_as_active {
            return;
        }
        self.generation = self.generation.saturating_add(1);
        self.queued_window_resize = Some(PendingResize {
            size: target,
            generation: self.generation,
        });
    }

    /// Take the coalesced window resize ready to be sent over IPC, marking it in-flight.
    ///
    /// Holds at most one dispatched `in_flight` resize on the wire at a time; returns `None`
    /// while a previous resize has not yet been confirmed by [`Self::observe_frame`].
    pub fn take_pending_resize(&mut self) -> Option<PendingResize> {
        if self.in_flight_window_resize.is_some() {
            return None;
        }
        let req = self.queued_window_resize.take()?;
        self.in_flight_window_resize = Some(req);
        tracing::debug!(
            cols = req.size.cols,
            rows = req.size.rows,
            generation = req.generation,
            "dispatching coalesced window resize"
        );
        Some(req)
    }

    /// Queue a per-pane resize request (e.g. for a mirrored pane), coalescing rapid bursts.
    ///
    /// Requested dimensions are clamped to `1..=u16::MAX`.
    pub fn request_pane_resize(&mut self, pane_id: u32, target: Size) {
        if target.cols == 0 || target.rows == 0 {
            return;
        }
        let target = clamp_size(target);
        self.generation = self.generation.saturating_add(1);
        self.queued_pane_resizes.insert(
            pane_id,
            PendingResize {
                size: target,
                generation: self.generation,
            },
        );
    }

    /// Take the coalesced pending resize for `pane_id`, if any.
    pub fn take_pending_pane_resize(&mut self, pane_id: u32) -> Option<PendingResize> {
        self.queued_pane_resizes.remove(&pane_id)
    }

    /// Reconcile an incoming `RenderFrame`'s `(cols, rows)` and `seq` with in-flight resize state.
    pub fn observe_frame(&mut self, frame_size: Size, seq: u64) -> ResizeOutcome {
        self.last_observed_seq = Some(seq);
        if let Some(in_flight) = self.in_flight_window_resize {
            if frame_size == in_flight.size {
                self.active_size = frame_size;
                self.in_flight_window_resize = None;
                if let Some(queued) = self.queued_window_resize {
                    if queued.size == frame_size {
                        self.queued_window_resize = None;
                        return ResizeOutcome::Settled {
                            generation: queued.generation,
                        };
                    }
                    return ResizeOutcome::StaleWhileResizing {
                        pending_generation: queued.generation,
                    };
                }
                return ResizeOutcome::Settled {
                    generation: in_flight.generation,
                };
            }
            let pending_generation = self
                .queued_window_resize
                .map_or(in_flight.generation, |q| q.generation);
            return ResizeOutcome::StaleWhileResizing { pending_generation };
        }
        if let Some(queued) = self.queued_window_resize {
            return ResizeOutcome::StaleWhileResizing {
                pending_generation: queued.generation,
            };
        }
        self.active_size = frame_size;
        ResizeOutcome::Steady
    }
}

/// Active Zellij integration transport mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IntegrationMode {
    /// Phase 2 native binary `RenderFrame` IPC over `contract_version_1`.
    NativeRenderFrame,
    /// Phase 1 side-channel fallback (CLI/PTY/ANSI path).
    SideChannel,
}

/// Decision returned when evaluating contract/wire compatibility or handshake health.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FallbackDecision {
    /// Continue operating in native `RenderFrame` mode.
    StayNative,
    /// Transition cleanly to [`IntegrationMode::SideChannel`] with a typed reason.
    FallbackToSideChannel(FallbackReason),
}

/// Tracks integration mode and transitions cleanly to [`IntegrationMode::SideChannel`]
/// on contract version mismatch, unsupported wire version, or handshake failure.
#[derive(Debug, Clone)]
pub struct IntegrationSession {
    expected_contract_version: u32,
    mode: IntegrationMode,
    fallback_reason: Option<FallbackReason>,
}

impl IntegrationSession {
    /// Create a new session starting in [`IntegrationMode::NativeRenderFrame`].
    pub const fn new_native(expected_contract_version: u32) -> Self {
        Self {
            expected_contract_version,
            mode: IntegrationMode::NativeRenderFrame,
            fallback_reason: None,
        }
    }

    /// Current integration mode.
    pub const fn mode(&self) -> IntegrationMode {
        self.mode
    }

    /// Typed reason if this session fell back to side-channel mode.
    pub fn fallback_reason(&self) -> Option<&FallbackReason> {
        self.fallback_reason.as_ref()
    }

    /// Validate the server's IPC contract version (expected `1`).
    pub fn evaluate_contract_version(&mut self, observed: u32) -> FallbackDecision {
        if observed == self.expected_contract_version {
            return FallbackDecision::StayNative;
        }
        let reason = FallbackReason::ContractVersionMismatch {
            expected: self.expected_contract_version,
            observed,
        };
        self.transition_to_side_channel(reason)
    }

    /// Validate a decoded `RenderFrame` wire version (`2..=4`).
    pub fn evaluate_wire_version(&mut self, version: u8) -> FallbackDecision {
        if (OLDEST_WIRE_VERSION..=WIRE_VERSION).contains(&version) {
            return FallbackDecision::StayNative;
        }
        let reason = FallbackReason::UnsupportedWireVersion { version };
        self.transition_to_side_channel(reason)
    }

    /// Record a handshake failure (e.g. timeout or legacy ANSI-only server) and fall back cleanly.
    pub fn record_handshake_failure(
        &mut self,
        detail: impl Into<String>,
    ) -> FallbackDecision {
        let reason = FallbackReason::HandshakeFailed {
            detail: detail.into(),
        };
        self.transition_to_side_channel(reason)
    }

    fn transition_to_side_channel(&mut self, reason: FallbackReason) -> FallbackDecision {
        tracing::warn!(%reason, "falling back to Phase 1 SideChannel integration mode");
        self.mode = IntegrationMode::SideChannel;
        self.fallback_reason = Some(reason.clone());
        FallbackDecision::FallbackToSideChannel(reason)
    }
}
