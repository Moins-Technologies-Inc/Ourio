//! Multi-pane streaming parity tracker coordinating OSC 7, OSC 133, OSC 7501, and Kitty.

use std::collections::BTreeMap;

use crate::error::ParityError;
use crate::kitty::{KittyAction, KittyAssembler, KittyImage};
use crate::limits::ParityLimits;
use crate::osc7::{ValidatedCwd, parse_osc7};
use crate::osc133::{CommandLifecycleState, Osc133Event, parse_osc133};
use crate::osc7501::{
    AttentionBadge, Osc7501Update, ProgressState, aggregate_badges, parse_osc7501,
};
use crate::stream::{RawFrame, StreamParser};

/// Unique identifier for a Zellij/Ourio pane scoped by `(session, tab, pane)`.
///
/// # Examples
///
/// ```
/// use ourio_osc_parity::PaneId;
///
/// let id = PaneId::new("work", "editor", 42);
/// assert_eq!(id.session(), "work");
/// assert_eq!(id.tab(), "editor");
/// assert_eq!(id.pane(), 42);
/// ```
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PaneId {
    session: String,
    tab: String,
    pane: u64,
}

impl PaneId {
    /// Creates a new pane identifier for `(session, tab, pane)`.
    #[must_use]
    pub fn new(session: impl Into<String>, tab: impl Into<String>, pane: u64) -> Self {
        Self {
            session: session.into(),
            tab: tab.into(),
            pane,
        }
    }

    /// Returns the session/workspace name.
    #[must_use]
    pub fn session(&self) -> &str {
        &self.session
    }

    /// Returns the tab name.
    #[must_use]
    pub fn tab(&self) -> &str {
        &self.tab
    }

    /// Returns the numeric pane ID.
    #[must_use]
    pub const fn pane(&self) -> u64 {
        self.pane
    }
}

/// Structured parity event emitted by [`ParityTracker::feed`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParityEvent {
    /// Validated OSC 7 working directory update for `pane`.
    Osc7Cwd {
        /// Pane that emitted the OSC 7 sequence.
        pane: PaneId,
        /// Validated working directory.
        cwd: ValidatedCwd,
    },
    /// Validated OSC 133 shell integration transition for `pane`.
    Osc133 {
        /// Pane that emitted the OSC 133 sequence.
        pane: PaneId,
        /// Parsed shell integration event.
        event: Osc133Event,
    },
    /// Validated OSC 7501 progress/attention update for `pane`.
    Osc7501 {
        /// Pane that emitted the OSC 7501 sequence.
        pane: PaneId,
        /// Parsed progress/attention update.
        update: Osc7501Update,
    },
    /// Completed, validated, and stored Kitty graphics image for `pane`.
    KittyImage {
        /// Pane that transmitted the image.
        pane: PaneId,
        /// Decoded Kitty image.
        image: KittyImage,
    },
}

/// Per-pane parity state maintained by [`ParityTracker`].
#[derive(Debug, Clone)]
pub struct PaneParityState {
    cwd: Option<ValidatedCwd>,
    command_lifecycle: CommandLifecycleState,
    badge: AttentionBadge,
    images: Vec<KittyImage>,
    image_bytes: usize,
    parser: StreamParser,
    kitty: KittyAssembler,
}

impl PaneParityState {
    fn new(limits: ParityLimits) -> Self {
        Self {
            cwd: None,
            command_lifecycle: CommandLifecycleState::default(),
            badge: AttentionBadge::default(),
            images: Vec::new(),
            image_bytes: 0,
            parser: StreamParser::new(limits.max_sequence_bytes),
            kitty: KittyAssembler::new(limits),
        }
    }

    /// Returns the pane's latest validated working directory, if any.
    #[must_use]
    pub fn cwd(&self) -> Option<&ValidatedCwd> {
        self.cwd.as_ref()
    }

    /// Returns the pane's deterministic OSC 133 command lifecycle state.
    #[must_use]
    pub fn command_lifecycle(&self) -> &CommandLifecycleState {
        &self.command_lifecycle
    }

    /// Returns the pane's current OSC 7501 attention/progress badge.
    #[must_use]
    pub const fn badge(&self) -> AttentionBadge {
        self.badge
    }

    /// Returns the stored Kitty images owned by this pane.
    #[must_use]
    pub fn images(&self) -> &[KittyImage] {
        &self.images
    }

    /// Returns the total decoded Kitty image bytes stored for this pane.
    #[must_use]
    pub const fn image_bytes(&self) -> usize {
        self.image_bytes
    }

    fn bytes_for_id(&self, id: u32) -> usize {
        self.images
            .iter()
            .filter(|img| img.id == Some(id))
            .fold(0usize, |acc, img| acc.saturating_add(img.payload.len()))
    }
}

/// Streaming multi-pane conformance tracker for OSC 7, OSC 133, OSC 7501, and Kitty graphics.
///
/// # Examples
///
/// ```
/// use std::path::Path;
/// use ourio_osc_parity::{PaneId, ParityLimits, ParityTracker};
///
/// let mut tracker = ParityTracker::new(ParityLimits::default());
/// let pane = PaneId::new("main", "dev", 1);
/// tracker.focus_pane(&pane);
/// let results = tracker.feed(&pane, b"\x1b]7;file:///tmp/demo\x07");
/// assert_eq!(results.len(), 1);
/// assert_eq!(tracker.focused_cwd().map(|c| c.as_path()), Some(Path::new("/tmp/demo")));
/// ```
#[derive(Debug, Clone)]
pub struct ParityTracker {
    limits: ParityLimits,
    panes: BTreeMap<PaneId, PaneParityState>,
    focused_pane: Option<PaneId>,
    total_image_bytes: usize,
    total_pending_bytes: usize,
}

impl ParityTracker {
    /// Creates a new tracker enforcing `limits`.
    #[must_use]
    pub fn new(limits: ParityLimits) -> Self {
        Self {
            limits,
            panes: BTreeMap::new(),
            focused_pane: None,
            total_image_bytes: 0,
            total_pending_bytes: 0,
        }
    }

    /// Switches focus to `pane`, updating [`Self::focused_cwd`] accordingly.
    pub fn focus_pane(&mut self, pane: &PaneId) {
        self.focused_pane = Some(pane.clone());
    }

    /// Returns the currently focused [`PaneId`], if any.
    #[must_use]
    pub fn focused_pane(&self) -> Option<&PaneId> {
        self.focused_pane.as_ref()
    }

    /// Returns the validated working directory of the currently focused pane, if known.
    #[must_use]
    pub fn focused_cwd(&self) -> Option<&ValidatedCwd> {
        let focused = self.focused_pane.as_ref()?;
        self.panes.get(focused).and_then(PaneParityState::cwd)
    }

    /// Returns the state of a specific pane, if it has been seen.
    #[must_use]
    pub fn pane_state(&self, pane: &PaneId) -> Option<&PaneParityState> {
        self.panes.get(pane)
    }

    /// Returns the total decoded Kitty image bytes currently held across all panes.
    #[must_use]
    pub const fn total_image_bytes(&self) -> usize {
        self.total_image_bytes
    }

    /// Feeds an arbitrary chunk of raw PTY bytes for `pane`.
    ///
    /// Returns every validated [`ParityEvent`] or [`ParityError`] produced by frames
    /// completed during this chunk. Unknown OSC/APC codes are ignored.
    pub fn feed(
        &mut self,
        pane: &PaneId,
        bytes: &[u8],
    ) -> Vec<Result<ParityEvent, ParityError>> {
        let limits = self.limits;
        let frames = {
            let entry = self
                .panes
                .entry(pane.clone())
                .or_insert_with(|| PaneParityState::new(limits));
            entry.parser.push(bytes)
        };

        let mut results = Vec::new();
        for frame_res in frames {
            match frame_res {
                Ok(RawFrame::Osc(payload)) => {
                    if let Some(outcome) = self.handle_osc(pane, &payload) {
                        results.push(outcome);
                    }
                }
                Ok(RawFrame::Apc(payload)) => {
                    if let Some(outcome) = self.handle_apc(pane, &payload) {
                        results.push(outcome);
                    }
                }
                Err(err) => results.push(Err(err)),
            }
        }
        results
    }

    /// Returns the OSC 7501 attention/progress badge for a single pane.
    #[must_use]
    pub fn pane_badge(&self, pane: &PaneId) -> AttentionBadge {
        self.panes
            .get(pane)
            .map_or_else(AttentionBadge::default, PaneParityState::badge)
    }

    /// Aggregates OSC 7501 attention/progress badges across all panes in `(session, tab)`.
    #[must_use]
    pub fn tab_badge(&self, session: &str, tab: &str) -> AttentionBadge {
        let badges = self
            .panes
            .iter()
            .filter(|(id, _)| id.session() == session && id.tab() == tab)
            .map(|(_, state)| state.badge());
        aggregate_badges(badges)
    }

    /// Aggregates OSC 7501 attention/progress badges across all panes in `session`.
    #[must_use]
    pub fn workspace_badge(&self, session: &str) -> AttentionBadge {
        let badges = self
            .panes
            .iter()
            .filter(|(id, _)| id.session() == session)
            .map(|(_, state)| state.badge());
        aggregate_badges(badges)
    }

    /// Clears all stored Kitty images for `pane`, immediately releasing memory quota.
    pub fn clear_pane_images(&mut self, pane: &PaneId) {
        if let Some(state) = self.panes.get_mut(pane) {
            self.total_image_bytes =
                self.total_image_bytes.saturating_sub(state.image_bytes);
            self.total_pending_bytes = self
                .total_pending_bytes
                .saturating_sub(state.kitty.pending_bytes());
            state.images.clear();
            state.image_bytes = 0;
            state.kitty.reset();
        }
    }

    /// Removes `pane` from the tracker, evicting its Kitty images and releasing all quota.
    pub fn close_pane(&mut self, pane: &PaneId) {
        if let Some(removed) = self.panes.remove(pane) {
            self.total_image_bytes =
                self.total_image_bytes.saturating_sub(removed.image_bytes);
            self.total_pending_bytes = self
                .total_pending_bytes
                .saturating_sub(removed.kitty.pending_bytes());
        }
        if self.focused_pane.as_ref() == Some(pane) {
            self.focused_pane = None;
        }
    }

    fn handle_osc(
        &mut self,
        pane: &PaneId,
        payload: &[u8],
    ) -> Option<Result<ParityEvent, ParityError>> {
        let (code, body) = match payload.iter().position(|&b| b == b';') {
            Some(sep) => (payload.get(..sep)?, payload.get(sep + 1..)?),
            None => (payload, &[][..]),
        };

        match code {
            b"7" => match parse_osc7(body) {
                Ok(cwd) => {
                    if let Some(state) = self.panes.get_mut(pane) {
                        state.cwd = Some(cwd.clone());
                    }
                    Some(Ok(ParityEvent::Osc7Cwd {
                        pane: pane.clone(),
                        cwd,
                    }))
                }
                Err(err) => Some(Err(err)),
            },
            b"133" => match parse_osc133(body, self.limits.max_metadata_pairs) {
                Ok(event) => {
                    if let Some(state) = self.panes.get_mut(pane) {
                        state.command_lifecycle.apply(&event);
                    }
                    Some(Ok(ParityEvent::Osc133 {
                        pane: pane.clone(),
                        event,
                    }))
                }
                Err(err) => Some(Err(err)),
            },
            b"7501" => match parse_osc7501(body) {
                Ok(update) => {
                    let badge = AttentionBadge::from_pane(
                        update.state,
                        update.percent,
                        update.attention,
                    );
                    if let Some(state) = self.panes.get_mut(pane) {
                        state.badge = if update.state == ProgressState::Hidden
                            && !update.attention
                        {
                            AttentionBadge::default()
                        } else {
                            badge
                        };
                    }
                    Some(Ok(ParityEvent::Osc7501 {
                        pane: pane.clone(),
                        update,
                    }))
                }
                Err(err) => Some(Err(err)),
            },
            _ => None,
        }
    }

    fn handle_apc(
        &mut self,
        pane: &PaneId,
        payload: &[u8],
    ) -> Option<Result<ParityEvent, ParityError>> {
        if !payload.starts_with(b"G") {
            return None;
        }
        let (assembled, new_pending, other_pending) = {
            let state = self.panes.get_mut(pane)?;
            let old_pending = state.kitty.pending_bytes();
            let other_pending = self.total_pending_bytes.saturating_sub(old_pending);
            let pending_budget = self
                .limits
                .max_total_bytes
                .saturating_sub(self.total_image_bytes)
                .saturating_sub(other_pending);
            let replaced_hint = state
                .kitty
                .target_id_hint(payload)
                .map_or(0, |id| state.bytes_for_id(id));
            let finalize_budget = pending_budget.saturating_add(replaced_hint);
            let res = state.kitty.push_apc_with_budget(
                payload,
                pending_budget,
                finalize_budget,
            );
            (res, state.kitty.pending_bytes(), other_pending)
        };
        self.total_pending_bytes = other_pending.saturating_add(new_pending);

        match assembled {
            Ok(Some(image)) => {
                match image.action {
                    KittyAction::Delete => {
                        if let Some(state) = self.panes.get_mut(pane) {
                            let evicted = match image.id {
                                Some(target_id) => {
                                    let mut removed_bytes = 0usize;
                                    state.images.retain(|img| {
                                        if img.id == Some(target_id) {
                                            removed_bytes = removed_bytes
                                                .saturating_add(img.payload.len());
                                            false
                                        } else {
                                            true
                                        }
                                    });
                                    removed_bytes
                                }
                                None => {
                                    let all = state.image_bytes;
                                    state.images.clear();
                                    all
                                }
                            };
                            state.image_bytes = state.image_bytes.saturating_sub(evicted);
                            self.total_image_bytes =
                                self.total_image_bytes.saturating_sub(evicted);
                        }
                    }
                    KittyAction::Query | KittyAction::Place => {}
                    KittyAction::Transmit
                    | KittyAction::TransmitAndDisplay
                    | KittyAction::Animate => {
                        let bytes = image.payload.len();
                        let state = self.panes.get_mut(pane)?;
                        let (replaced_bytes, will_replace) = match image.id {
                            Some(id) => {
                                let mut sum = 0usize;
                                let mut found = false;
                                for existing in &state.images {
                                    if existing.id == Some(id) {
                                        sum = sum.saturating_add(existing.payload.len());
                                        found = true;
                                    }
                                }
                                (sum, found)
                            }
                            None => (0, false),
                        };

                        if !will_replace && state.images.len() >= self.limits.max_images {
                            return Some(Err(ParityError::ImageCountLimitExceeded {
                                limit: self.limits.max_images,
                            }));
                        }

                        let next_total_images = self
                            .total_image_bytes
                            .saturating_sub(replaced_bytes)
                            .saturating_add(bytes);
                        if next_total_images.saturating_add(self.total_pending_bytes)
                            > self.limits.max_total_bytes
                        {
                            return Some(Err(ParityError::TotalMemoryLimitExceeded {
                                limit: self.limits.max_total_bytes,
                            }));
                        }

                        if will_replace && let Some(id) = image.id {
                            state.images.retain(|existing| existing.id != Some(id));
                            state.image_bytes =
                                state.image_bytes.saturating_sub(replaced_bytes);
                        }
                        self.total_image_bytes = next_total_images;
                        state.image_bytes = state.image_bytes.saturating_add(bytes);
                        state.images.push(image.clone());
                    }
                }
                Some(Ok(ParityEvent::KittyImage {
                    pane: pane.clone(),
                    image,
                }))
            }
            Ok(None) => None,
            Err(err) => Some(Err(err)),
        }
    }
}
