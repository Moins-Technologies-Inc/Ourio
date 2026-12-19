//! The foreground groups one job of a pane has shown (plan `OUR-041`,
//! section 1.5 A5).
//!
//! A job ends when the terminal is back with the shell and none of the
//! groups seen in the foreground since the job began has a member left. The
//! list of those groups is bounded: a shell loop that starts one short
//! command after another shows a new group at every tick, and none of them
//! lives for long.
//!
//! - When the list has grown to a threshold, one walk over `/proc` removes
//!   the groups that have ended. The threshold then moves to twice what is
//!   left, so a walk happens once per several new groups, not at every tick.
//! - The list never holds more than [`MAX_GROUPS`] groups. If that many
//!   groups are alive at once (suspended jobs), the oldest is forgotten and
//!   the job is marked: such a job is never taken as ended, because a group
//!   that is no longer remembered may still live. Nothing is cleared on a
//!   guess.

use std::collections::{BTreeSet, VecDeque};

/// Most groups remembered for one job.
pub(crate) const MAX_GROUPS: usize = 64;
/// Length of the list at which it is pruned for the first time.
pub(crate) const FIRST_PRUNE_AT: usize = 16;

/// The foreground groups seen since a job began that may still live.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct JobGroups {
    /// Oldest first.
    groups: VecDeque<i32>,
    /// Length at which the next prune happens.
    prune_at: usize,
    /// A group that may still live was forgotten.
    forgot_one: bool,
}

impl JobGroups {
    /// A job that begins with `group` in the foreground.
    pub(crate) fn new(group: i32) -> Self {
        Self {
            groups: VecDeque::from([group]),
            prune_at: FIRST_PRUNE_AT,
            forgot_one: false,
        }
    }

    /// Number of groups remembered.
    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.groups.len()
    }

    /// Remembers `group`, seen in the foreground. `live` does one walk over
    /// `/proc` and returns the groups that have a live member (`None` when
    /// that cannot be read); it is called only when the list has grown to
    /// its threshold.
    pub(crate) fn remember(
        &mut self,
        group: i32,
        live: impl FnOnce() -> Option<BTreeSet<i32>>,
    ) {
        if self.groups.contains(&group) {
            return;
        }
        if self.groups.len() >= self.prune_at {
            if let Some(live) = live() {
                self.groups.retain(|known| live.contains(known));
            }
            self.prune_at = self
                .groups
                .len()
                .saturating_mul(2)
                .clamp(FIRST_PRUNE_AT, MAX_GROUPS);
        }
        if self.groups.len() >= MAX_GROUPS {
            self.groups.pop_front();
            self.forgot_one = true;
        }
        self.groups.push_back(group);
    }

    /// Called at the moment the terminal returns to the shell, with the
    /// result of one walk over `/proc`. Drops the groups that have ended and
    /// returns `true` when the job has ended: no remembered group lives and
    /// none was forgotten. Without a walk result every group counts as alive.
    pub(crate) fn ended(&mut self, live: Option<&BTreeSet<i32>>) -> bool {
        let Some(live) = live else {
            return false;
        };
        self.groups.retain(|known| live.contains(known));
        self.groups.is_empty() && !self.forgot_one
    }
}
