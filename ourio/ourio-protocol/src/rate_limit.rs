//! Rate-limited drop counters and structured warning emission (zero payload logging).

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use crate::error::{DropReason, ProtocolKind};

/// Drop counters tracked per [`ProtocolKind`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DropStats {
    /// Total number of dropped sequences for this protocol.
    pub total_drops: u64,
    /// Number of rate-limited `tracing::warn!` events emitted.
    pub warnings_emitted: u64,
    /// Number of drops whose warning was suppressed by the rate limiter.
    pub warnings_suppressed: u64,
}

#[derive(Debug, Clone, Copy)]
struct WindowState {
    window_start: Instant,
    emitted_in_window: u32,
    suppressed_since_last_emit: u64,
}

/// Tracks per-protocol drop counts and rate-limits `tracing::warn!` emissions.
#[derive(Debug, Clone)]
pub(crate) struct DropLogger {
    window: Duration,
    burst: u32,
    stats: BTreeMap<ProtocolKind, DropStats>,
    windows: BTreeMap<(ProtocolKind, DropReason), WindowState>,
}

impl DropLogger {
    pub(crate) const fn new(window: Duration, burst: u32) -> Self {
        Self {
            window,
            burst,
            stats: BTreeMap::new(),
            windows: BTreeMap::new(),
        }
    }

    pub(crate) fn record_drop(
        &mut self,
        protocol: ProtocolKind,
        reason: DropReason,
        byte_len: usize,
    ) {
        self.record_drop_at(protocol, reason, byte_len, Instant::now());
    }

    pub(crate) fn record_drop_at(
        &mut self,
        protocol: ProtocolKind,
        reason: DropReason,
        byte_len: usize,
        now: Instant,
    ) {
        let entry = self.stats.entry(protocol).or_default();
        entry.total_drops = entry.total_drops.saturating_add(1);

        let key = (protocol, reason);
        let state = self.windows.entry(key).or_insert(WindowState {
            window_start: now,
            emitted_in_window: 0,
            suppressed_since_last_emit: 0,
        });

        if now.saturating_duration_since(state.window_start) >= self.window {
            state.window_start = now;
            state.emitted_in_window = 0;
        }

        if state.emitted_in_window < self.burst {
            let suppressed = state.suppressed_since_last_emit;
            state.suppressed_since_last_emit = 0;
            state.emitted_in_window = state.emitted_in_window.saturating_add(1);
            entry.warnings_emitted = entry.warnings_emitted.saturating_add(1);

            // SECURITY: Never log raw untrusted payload bytes — only metadata fields.
            tracing::warn!(
                protocol = protocol.as_str(),
                reason = reason.as_str(),
                byte_len = byte_len as u64,
                suppressed = suppressed,
                "dropped untrusted terminal protocol sequence"
            );
        } else {
            state.suppressed_since_last_emit =
                state.suppressed_since_last_emit.saturating_add(1);
            entry.warnings_suppressed = entry.warnings_suppressed.saturating_add(1);
        }
    }

    pub(crate) fn stats_for(&self, protocol: ProtocolKind) -> DropStats {
        self.stats.get(&protocol).copied().unwrap_or_default()
    }

    pub(crate) fn total_drops(&self) -> u64 {
        self.stats
            .values()
            .map(|s| s.total_drops)
            .fold(0u64, u64::saturating_add)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rate_limiter_resets_after_window_elapsed() {
        let mut logger = DropLogger::new(Duration::from_secs(5), 2);
        let t0 = Instant::now();

        logger.record_drop_at(ProtocolKind::Osc7, DropReason::ForeignHost, 12, t0);
        logger.record_drop_at(ProtocolKind::Osc7, DropReason::ForeignHost, 12, t0);
        logger.record_drop_at(ProtocolKind::Osc7, DropReason::ForeignHost, 12, t0);

        let mid = logger.stats_for(ProtocolKind::Osc7);
        assert_eq!(mid.total_drops, 3);
        assert_eq!(mid.warnings_emitted, 2);
        assert_eq!(mid.warnings_suppressed, 1);

        let t1 = t0 + Duration::from_secs(6);
        logger.record_drop_at(ProtocolKind::Osc7, DropReason::ForeignHost, 12, t1);
        let after = logger.stats_for(ProtocolKind::Osc7);
        assert_eq!(after.total_drops, 4);
        assert_eq!(after.warnings_emitted, 3);
        assert_eq!(after.warnings_suppressed, 1);
    }
}
