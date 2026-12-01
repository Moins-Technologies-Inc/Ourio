//! Bounded, non-blocking event channel between background discovery threads and the
//! UI render thread.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TrySendError};

use ourio_workspace::WorkspaceId;

use crate::error::SwitcherError;
use crate::model::{AttentionCounts, SwitcherSnapshot};
use crate::sanitize::sanitize_label;

/// Incremental or full update emitted by background Zellij/workspace workers.
///
/// # Examples
///
/// ```
/// use ourio_switcher::{SwitcherEvent, SwitcherSnapshot};
///
/// let event = SwitcherEvent::Snapshot(SwitcherSnapshot::default());
/// assert!(matches!(event, SwitcherEvent::Snapshot(_)));
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SwitcherEvent {
    /// Complete workspace and session snapshot.
    Snapshot(SwitcherSnapshot),
    /// Incremental attention badge update for a workspace or session.
    AttentionUpdated {
        /// Optional target workspace identifier.
        workspace_id: Option<WorkspaceId>,
        /// Optional target session name.
        session_name: Option<String>,
        /// Updated attention counters.
        attention: AttentionCounts,
    },
    /// Active workspace or session changed.
    ActiveChanged {
        /// New active workspace identifier, if any.
        workspace_id: Option<WorkspaceId>,
        /// New active session name, if any.
        session_name: Option<String>,
    },
    /// Non-fatal background discovery error (sanitized before display).
    DiscoveryError {
        /// Sanitized error summary.
        message: String,
    },
}

impl SwitcherEvent {
    /// Builds a sanitized [`SwitcherEvent::DiscoveryError`].
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_switcher::SwitcherEvent;
    ///
    /// let ev = SwitcherEvent::discovery_error("\x1b[31msocket failed\x1b[0m");
    /// assert_eq!(ev, SwitcherEvent::DiscoveryError { message: "socket failed".to_owned() });
    /// ```
    #[must_use]
    pub fn discovery_error(message: impl AsRef<str>) -> Self {
        Self::DiscoveryError {
            message: sanitize_label(message.as_ref()),
        }
    }
}

/// Factory for bounded, non-blocking switcher update channels.
///
/// # Examples
///
/// ```
/// use ourio_switcher::{SwitcherEvent, SwitcherEventChannel, SwitcherSnapshot};
///
/// let (tx, rx) = SwitcherEventChannel::bounded(4)?;
/// tx.try_send(SwitcherEvent::Snapshot(SwitcherSnapshot::default()))?;
/// assert_eq!(rx.drain_pending().len(), 1);
/// # Ok::<(), ourio_switcher::SwitcherError>(())
/// ```
#[derive(Debug, Clone, Copy)]
pub struct SwitcherEventChannel;

impl SwitcherEventChannel {
    /// Creates a bounded non-blocking `(SwitcherEventSender, SwitcherEventReceiver)` pair.
    ///
    /// # Errors
    ///
    /// Returns [`SwitcherError::InvalidChannelCapacity`] if `capacity == 0`.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_switcher::{SwitcherError, SwitcherEventChannel};
    ///
    /// assert_eq!(
    ///     SwitcherEventChannel::bounded(0).unwrap_err(),
    ///     SwitcherError::InvalidChannelCapacity
    /// );
    /// assert!(SwitcherEventChannel::bounded(8).is_ok());
    /// ```
    pub fn bounded(
        capacity: usize,
    ) -> Result<(SwitcherEventSender, SwitcherEventReceiver), SwitcherError> {
        if capacity == 0 {
            return Err(SwitcherError::InvalidChannelCapacity);
        }
        let (sender, receiver) = mpsc::sync_channel(capacity);
        let dropped = Arc::new(AtomicU64::new(0));
        Ok((
            SwitcherEventSender {
                sender,
                capacity,
                dropped: Arc::clone(&dropped),
            },
            SwitcherEventReceiver {
                receiver,
                capacity,
                dropped,
            },
        ))
    }
}

/// Non-blocking producer handle used by background discovery workers.
///
/// # Examples
///
/// ```
/// use ourio_switcher::{SwitcherEvent, SwitcherEventChannel, SwitcherSnapshot};
///
/// let (tx, _rx) = SwitcherEventChannel::bounded(1)?;
/// tx.try_send(SwitcherEvent::Snapshot(SwitcherSnapshot::default()))?;
/// assert!(tx.try_send(SwitcherEvent::Snapshot(SwitcherSnapshot::default())).is_err());
/// assert_eq!(tx.dropped_count(), 1);
/// # Ok::<(), ourio_switcher::SwitcherError>(())
/// ```
#[derive(Debug, Clone)]
pub struct SwitcherEventSender {
    sender: SyncSender<SwitcherEvent>,
    capacity: usize,
    dropped: Arc<AtomicU64>,
}

impl SwitcherEventSender {
    /// Attempts to enqueue `event` without ever blocking the caller.
    ///
    /// # Errors
    ///
    /// Returns [`SwitcherError::ChannelFull`] when the bounded queue is full (and
    /// increments [`Self::dropped_count`]), or [`SwitcherError::ChannelDisconnected`]
    /// if the receiver has been dropped.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_switcher::{SwitcherEvent, SwitcherEventChannel, SwitcherSnapshot};
    ///
    /// let (tx, rx) = SwitcherEventChannel::bounded(2)?;
    /// tx.try_send(SwitcherEvent::Snapshot(SwitcherSnapshot::default()))?;
    /// assert_eq!(rx.drain_pending().len(), 1);
    /// # Ok::<(), ourio_switcher::SwitcherError>(())
    /// ```
    pub fn try_send(&self, event: SwitcherEvent) -> Result<(), SwitcherError> {
        match self.sender.try_send(event) {
            Ok(()) => Ok(()),
            Err(TrySendError::Full(_)) => {
                let total_dropped = self
                    .dropped
                    .fetch_add(1, Ordering::Relaxed)
                    .saturating_add(1);
                tracing::warn!(
                    capacity = self.capacity,
                    total_dropped,
                    "switcher event dropped due to bounded channel backpressure"
                );
                Err(SwitcherError::ChannelFull {
                    capacity: self.capacity,
                })
            }
            Err(TrySendError::Disconnected(_)) => Err(SwitcherError::ChannelDisconnected),
        }
    }

    /// Returns the configured queue capacity.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_switcher::SwitcherEventChannel;
    ///
    /// let (tx, _rx) = SwitcherEventChannel::bounded(16)?;
    /// assert_eq!(tx.capacity(), 16);
    /// # Ok::<(), ourio_switcher::SwitcherError>(())
    /// ```
    #[must_use]
    pub const fn capacity(&self) -> usize {
        self.capacity
    }

    /// Returns the total number of events dropped due to full-channel backpressure.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_switcher::SwitcherEventChannel;
    ///
    /// let (tx, _rx) = SwitcherEventChannel::bounded(4)?;
    /// assert_eq!(tx.dropped_count(), 0);
    /// # Ok::<(), ourio_switcher::SwitcherError>(())
    /// ```
    #[must_use]
    pub fn dropped_count(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }
}

/// Non-blocking consumer handle polled on the render thread.
///
/// # Examples
///
/// ```
/// use ourio_switcher::{SwitcherEvent, SwitcherEventChannel, SwitcherSnapshot};
///
/// let (tx, rx) = SwitcherEventChannel::bounded(4)?;
/// tx.try_send(SwitcherEvent::Snapshot(SwitcherSnapshot::default()))?;
/// assert!(rx.try_recv().is_some());
/// assert!(rx.try_recv().is_none());
/// # Ok::<(), ourio_switcher::SwitcherError>(())
/// ```
#[derive(Debug)]
pub struct SwitcherEventReceiver {
    receiver: Receiver<SwitcherEvent>,
    capacity: usize,
    dropped: Arc<AtomicU64>,
}

impl SwitcherEventReceiver {
    /// Receives a single pending event without blocking, or `None` if empty.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_switcher::SwitcherEventChannel;
    ///
    /// let (_tx, rx) = SwitcherEventChannel::bounded(4)?;
    /// assert!(rx.try_recv().is_none());
    /// # Ok::<(), ourio_switcher::SwitcherError>(())
    /// ```
    #[must_use]
    pub fn try_recv(&self) -> Option<SwitcherEvent> {
        self.receiver.try_recv().ok()
    }

    /// Drains up to `capacity` currently queued events without blocking the render
    /// thread, bounding per-frame work even under continuous background traffic.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_switcher::{SwitcherEvent, SwitcherEventChannel, SwitcherSnapshot};
    ///
    /// let (tx, rx) = SwitcherEventChannel::bounded(4)?;
    /// tx.try_send(SwitcherEvent::Snapshot(SwitcherSnapshot::default()))?;
    /// tx.try_send(SwitcherEvent::Snapshot(SwitcherSnapshot::default()))?;
    /// assert_eq!(rx.drain_pending().len(), 2);
    /// # Ok::<(), ourio_switcher::SwitcherError>(())
    /// ```
    #[must_use]
    pub fn drain_pending(&self) -> Vec<SwitcherEvent> {
        let mut events = Vec::new();
        while events.len() < self.capacity {
            let Some(ev) = self.try_recv() else {
                break;
            };
            events.push(ev);
        }
        events
    }

    /// Returns the total number of events dropped by senders due to backpressure.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_switcher::SwitcherEventChannel;
    ///
    /// let (_tx, rx) = SwitcherEventChannel::bounded(4)?;
    /// assert_eq!(rx.dropped_count(), 0);
    /// # Ok::<(), ourio_switcher::SwitcherError>(())
    /// ```
    #[must_use]
    pub fn dropped_count(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }
}
