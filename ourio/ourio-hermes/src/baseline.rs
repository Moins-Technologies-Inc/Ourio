//! Breadcrumb identities and the baseline rule of `OUR-041` (plan section
//! 1.5 A3): a breadcrumb counts only when it changed after the last moment
//! the shell was known to be idle.

use std::collections::BTreeMap;
use std::fs::Metadata;
use std::os::unix::fs::MetadataExt;
use std::time::{Duration, SystemTime};

use crate::tty_key::ProfileName;

/// Identity of one breadcrumb file: its inode and its modification time.
///
/// Hermes replaces the file on every write, so either value changes when a
/// new session id is recorded. No clock is read to compare identities.
///
/// # Examples
///
/// ```
/// use std::time::{Duration, SystemTime};
/// use ourio_hermes::BreadcrumbIdentity;
///
/// let when = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
/// let first = BreadcrumbIdentity::new(41, when);
/// assert_eq!(first.inode(), 41);
/// assert_eq!(first.modified(), when);
/// assert_ne!(first, BreadcrumbIdentity::new(42, when));
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BreadcrumbIdentity {
    inode: u64,
    mtime_secs: i64,
    mtime_nanos: i64,
}

impl BreadcrumbIdentity {
    /// Builds an identity from an inode number and a modification time.
    #[must_use]
    pub fn new(inode: u64, modified: SystemTime) -> Self {
        let (mtime_secs, mtime_nanos) =
            match modified.duration_since(SystemTime::UNIX_EPOCH) {
                Ok(after) => (
                    i64::try_from(after.as_secs()).unwrap_or(i64::MAX),
                    i64::from(after.subsec_nanos()),
                ),
                Err(before) => {
                    let gap = before.duration();
                    let whole = i64::try_from(gap.as_secs()).unwrap_or(i64::MAX);
                    if gap.subsec_nanos() == 0 {
                        (whole.saturating_neg(), 0)
                    } else {
                        (
                            whole.saturating_neg().saturating_sub(1),
                            1_000_000_000 - i64::from(gap.subsec_nanos()),
                        )
                    }
                }
            };
        Self {
            inode,
            mtime_secs,
            mtime_nanos,
        }
    }

    /// Reads the identity from file metadata without any further system call.
    pub(crate) fn from_metadata(meta: &Metadata) -> Self {
        Self {
            inode: meta.ino(),
            mtime_secs: meta.mtime(),
            mtime_nanos: meta.mtime_nsec(),
        }
    }

    /// Returns the inode number.
    #[must_use]
    pub const fn inode(&self) -> u64 {
        self.inode
    }

    /// Returns the modification time.
    #[must_use]
    pub fn modified(&self) -> SystemTime {
        let nanos = Duration::from_nanos(self.mtime_nanos.unsigned_abs());
        let moved = if self.mtime_secs >= 0 {
            SystemTime::UNIX_EPOCH
                .checked_add(Duration::from_secs(self.mtime_secs.unsigned_abs()))
        } else {
            SystemTime::UNIX_EPOCH
                .checked_sub(Duration::from_secs(self.mtime_secs.unsigned_abs()))
        };
        moved
            .and_then(|base| base.checked_add(nanos))
            .unwrap_or(SystemTime::UNIX_EPOCH)
    }

    /// Orders identities by modification time, newest last.
    fn age_key(&self) -> (i64, i64) {
        (self.mtime_secs, self.mtime_nanos)
    }
}

/// The breadcrumb identities of one terminal across the Hermes home root and
/// its profiles, taken at one moment.
///
/// # Examples
///
/// ```
/// use std::time::SystemTime;
/// use ourio_hermes::{BreadcrumbIdentity, BreadcrumbSnapshot, ProfileName};
///
/// let mut snapshot = BreadcrumbSnapshot::new();
/// assert!(snapshot.is_empty());
/// let identity = BreadcrumbIdentity::new(7, SystemTime::UNIX_EPOCH);
/// snapshot.insert(ProfileName::default_profile(), identity);
/// assert_eq!(snapshot.len(), 1);
/// assert_eq!(snapshot.get(&ProfileName::default_profile()), Some(&identity));
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BreadcrumbSnapshot {
    entries: BTreeMap<ProfileName, BreadcrumbIdentity>,
}

impl BreadcrumbSnapshot {
    /// Creates an empty snapshot.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Records the identity of the breadcrumb in `profile`.
    pub fn insert(&mut self, profile: ProfileName, identity: BreadcrumbIdentity) {
        self.entries.insert(profile, identity);
    }

    /// Returns the identity recorded for `profile`, if its breadcrumb existed.
    #[must_use]
    pub fn get(&self, profile: &ProfileName) -> Option<&BreadcrumbIdentity> {
        self.entries.get(profile)
    }

    /// Returns the number of breadcrumbs in the snapshot.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns `true` when no breadcrumb existed.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Iterates over the recorded breadcrumbs in profile-name order.
    pub fn iter(&self) -> impl Iterator<Item = (&ProfileName, &BreadcrumbIdentity)> {
        self.entries.iter()
    }
}

/// The last record taken while the shell was known to be idle.
///
/// The watcher takes the start record before anything else and a new record
/// at every idle tick. While a job runs in the foreground, a breadcrumb is
/// accepted only when its identity differs from that record: it was written
/// after the shell was last seen idle. A breadcrumb left behind on a reused
/// terminal number never differs, and a write that lands before the watcher
/// first sees the job still does.
///
/// # Examples
///
/// ```
/// use std::time::{Duration, SystemTime};
/// use ourio_hermes::{
///     BreadcrumbBaseline, BreadcrumbIdentity, BreadcrumbSnapshot, ProfileName,
/// };
///
/// let profile = ProfileName::default_profile();
/// let old = BreadcrumbIdentity::new(10, SystemTime::UNIX_EPOCH);
/// let mut at_start = BreadcrumbSnapshot::new();
/// at_start.insert(profile.clone(), old);
/// let mut baseline = BreadcrumbBaseline::start(at_start.clone());
/// assert!(baseline.changed(&at_start).is_none());
///
/// let new = BreadcrumbIdentity::new(11, SystemTime::UNIX_EPOCH + Duration::from_secs(3));
/// let mut later = BreadcrumbSnapshot::new();
/// later.insert(profile.clone(), new);
/// assert_eq!(baseline.changed(&later), Some((profile, new)));
///
/// baseline.record_idle(later.clone());
/// assert!(baseline.changed(&later).is_none());
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BreadcrumbBaseline {
    last_idle: BreadcrumbSnapshot,
}

impl BreadcrumbBaseline {
    /// Creates the baseline from the start record.
    #[must_use]
    pub fn start(start_record: BreadcrumbSnapshot) -> Self {
        Self {
            last_idle: start_record,
        }
    }

    /// Replaces the baseline with a record taken while the shell is idle.
    pub fn record_idle(&mut self, idle_record: BreadcrumbSnapshot) {
        self.last_idle = idle_record;
    }

    /// Returns the breadcrumb that changed since the last idle record.
    ///
    /// A breadcrumb changed when it exists in `current` and its identity is
    /// not the recorded one (or none was recorded). When several changed, the
    /// one with the newest modification time wins. A breadcrumb that
    /// disappeared is not a change.
    #[must_use]
    pub fn changed(
        &self,
        current: &BreadcrumbSnapshot,
    ) -> Option<(ProfileName, BreadcrumbIdentity)> {
        current
            .iter()
            .filter(|(profile, identity)| self.last_idle.get(profile) != Some(*identity))
            .max_by_key(|(_, identity)| identity.age_key())
            .map(|(profile, identity)| (profile.clone(), *identity))
    }
}
