//! Breadcrumb identities and the baseline rule of `OUR-041` (plan section
//! 1.5 A3): a breadcrumb counts only when it changed after the last moment
//! the shell was known to be idle.

use std::collections::{BTreeMap, BTreeSet};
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
    ///
    /// # Examples
    ///
    /// ```
    /// use std::time::SystemTime;
    /// use ourio_hermes::BreadcrumbIdentity;
    ///
    /// let identity = BreadcrumbIdentity::new(7, SystemTime::UNIX_EPOCH);
    /// assert_eq!(identity, BreadcrumbIdentity::new(7, SystemTime::UNIX_EPOCH));
    /// ```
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
    ///
    /// # Examples
    ///
    /// ```
    /// use std::time::SystemTime;
    /// use ourio_hermes::BreadcrumbIdentity;
    ///
    /// assert_eq!(BreadcrumbIdentity::new(41, SystemTime::UNIX_EPOCH).inode(), 41);
    /// ```
    #[must_use]
    pub const fn inode(&self) -> u64 {
        self.inode
    }

    /// Returns the modification time.
    ///
    /// # Examples
    ///
    /// ```
    /// use std::time::{Duration, SystemTime};
    /// use ourio_hermes::BreadcrumbIdentity;
    ///
    /// let when = SystemTime::UNIX_EPOCH + Duration::from_millis(1_500);
    /// assert_eq!(BreadcrumbIdentity::new(1, when).modified(), when);
    /// ```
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
/// A home is in one of three states: its breadcrumb exists (an identity is
/// recorded), it has none (nothing is recorded), or it could not be looked
/// at (it is marked unreadable). The third state matters for the baseline
/// rule: a breadcrumb in a home that was unreadable when the shell was last
/// idle cannot be told from an old one, so it is not accepted.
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
/// assert!(snapshot.is_complete());
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BreadcrumbSnapshot {
    entries: BTreeMap<ProfileName, BreadcrumbIdentity>,
    /// Homes whose breadcrumb could not be looked at.
    unreadable: BTreeSet<ProfileName>,
    /// The named profiles could not be listed: every one of them is unknown.
    profiles_unlisted: bool,
}

impl BreadcrumbSnapshot {
    /// Creates an empty snapshot: every home was looked at and none holds a
    /// breadcrumb.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_hermes::BreadcrumbSnapshot;
    ///
    /// let snapshot = BreadcrumbSnapshot::new();
    /// assert!(snapshot.is_empty() && snapshot.is_complete());
    /// ```
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates the snapshot of a moment at which nothing could be read: the
    /// root and every named profile are unreadable.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_hermes::{BreadcrumbSnapshot, ProfileName};
    ///
    /// let blind = BreadcrumbSnapshot::unreadable();
    /// assert!(!blind.is_complete());
    /// assert!(blind.is_unreadable(&ProfileName::default_profile()));
    /// assert!(blind.is_unreadable(&ProfileName::new("work").expect("valid name")));
    /// ```
    #[must_use]
    pub fn unreadable() -> Self {
        let mut snapshot = Self::default();
        snapshot.mark_unreadable(ProfileName::default_profile());
        snapshot.mark_profiles_unlisted();
        snapshot
    }

    /// Records the identity of the breadcrumb in `profile`.
    ///
    /// # Examples
    ///
    /// ```
    /// use std::time::SystemTime;
    /// use ourio_hermes::{BreadcrumbIdentity, BreadcrumbSnapshot, ProfileName};
    ///
    /// let mut snapshot = BreadcrumbSnapshot::new();
    /// let work = ProfileName::new("work").expect("valid name");
    /// snapshot.insert(work.clone(), BreadcrumbIdentity::new(3, SystemTime::UNIX_EPOCH));
    /// assert!(snapshot.get(&work).is_some());
    /// ```
    pub fn insert(&mut self, profile: ProfileName, identity: BreadcrumbIdentity) {
        self.unreadable.remove(&profile);
        self.entries.insert(profile, identity);
    }

    /// Marks the home of `profile` as one that could not be looked at. An
    /// identity recorded for it is dropped.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_hermes::{BreadcrumbSnapshot, ProfileName};
    ///
    /// let mut snapshot = BreadcrumbSnapshot::new();
    /// let work = ProfileName::new("work").expect("valid name");
    /// snapshot.mark_unreadable(work.clone());
    /// assert!(snapshot.is_unreadable(&work));
    /// assert!(!snapshot.is_unreadable(&ProfileName::default_profile()));
    /// ```
    pub fn mark_unreadable(&mut self, profile: ProfileName) {
        self.entries.remove(&profile);
        self.unreadable.insert(profile);
    }

    /// Marks every named profile as unknown: the profile directory could not
    /// be listed. Identities recorded for named profiles are dropped; the
    /// root (`default`) is not affected.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_hermes::{BreadcrumbSnapshot, ProfileName};
    ///
    /// let mut snapshot = BreadcrumbSnapshot::new();
    /// snapshot.mark_profiles_unlisted();
    /// assert!(snapshot.is_unreadable(&ProfileName::new("any").expect("valid name")));
    /// assert!(!snapshot.is_unreadable(&ProfileName::default_profile()));
    /// ```
    pub fn mark_profiles_unlisted(&mut self) {
        self.entries.retain(|profile, _| profile.is_default());
        self.unreadable.retain(ProfileName::is_default);
        self.profiles_unlisted = true;
    }

    /// Returns `true` when the home of `profile` could not be looked at.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_hermes::{BreadcrumbSnapshot, ProfileName};
    ///
    /// let snapshot = BreadcrumbSnapshot::new();
    /// assert!(!snapshot.is_unreadable(&ProfileName::default_profile()));
    /// ```
    #[must_use]
    pub fn is_unreadable(&self, profile: &ProfileName) -> bool {
        self.unreadable.contains(profile)
            || (self.profiles_unlisted && !profile.is_default())
    }

    /// Returns `true` when the named profiles could not be listed.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_hermes::BreadcrumbSnapshot;
    ///
    /// let mut snapshot = BreadcrumbSnapshot::new();
    /// assert!(!snapshot.profiles_unlisted());
    /// snapshot.mark_profiles_unlisted();
    /// assert!(snapshot.profiles_unlisted());
    /// ```
    #[must_use]
    pub fn profiles_unlisted(&self) -> bool {
        self.profiles_unlisted
    }

    /// Returns `true` when every home was looked at.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_hermes::BreadcrumbSnapshot;
    ///
    /// assert!(BreadcrumbSnapshot::new().is_complete());
    /// assert!(!BreadcrumbSnapshot::unreadable().is_complete());
    /// ```
    #[must_use]
    pub fn is_complete(&self) -> bool {
        self.unreadable.is_empty() && !self.profiles_unlisted
    }

    /// Returns the number of homes marked unreadable one by one; an unlisted
    /// profile directory counts as one.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_hermes::BreadcrumbSnapshot;
    ///
    /// assert_eq!(BreadcrumbSnapshot::new().unreadable_count(), 0);
    /// assert_eq!(BreadcrumbSnapshot::unreadable().unreadable_count(), 2);
    /// ```
    #[must_use]
    pub fn unreadable_count(&self) -> usize {
        self.unreadable.len() + usize::from(self.profiles_unlisted)
    }

    /// Returns the identity recorded for `profile`, if its breadcrumb existed.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_hermes::{BreadcrumbSnapshot, ProfileName};
    ///
    /// assert!(BreadcrumbSnapshot::new().get(&ProfileName::default_profile()).is_none());
    /// ```
    #[must_use]
    pub fn get(&self, profile: &ProfileName) -> Option<&BreadcrumbIdentity> {
        self.entries.get(profile)
    }

    /// Returns the number of breadcrumbs in the snapshot.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_hermes::BreadcrumbSnapshot;
    ///
    /// assert_eq!(BreadcrumbSnapshot::new().len(), 0);
    /// ```
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns `true` when no breadcrumb was seen.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_hermes::BreadcrumbSnapshot;
    ///
    /// assert!(BreadcrumbSnapshot::new().is_empty());
    /// ```
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Iterates over the recorded breadcrumbs in profile-name order.
    ///
    /// # Examples
    ///
    /// ```
    /// use std::time::SystemTime;
    /// use ourio_hermes::{BreadcrumbIdentity, BreadcrumbSnapshot, ProfileName};
    ///
    /// let mut snapshot = BreadcrumbSnapshot::new();
    /// snapshot.insert(
    ///     ProfileName::default_profile(),
    ///     BreadcrumbIdentity::new(9, SystemTime::UNIX_EPOCH),
    /// );
    /// let inodes: Vec<u64> = snapshot.iter().map(|(_, identity)| identity.inode()).collect();
    /// assert_eq!(inodes, [9]);
    /// ```
    pub fn iter(&self) -> impl Iterator<Item = (&ProfileName, &BreadcrumbIdentity)> {
        self.entries.iter()
    }

    /// Takes over from `current` the state of every home that is unreadable
    /// here and was looked at there.
    fn fill_unreadable_from(&mut self, current: &Self) {
        let learned: Vec<ProfileName> = self
            .unreadable
            .iter()
            .filter(|profile| !current.is_unreadable(profile))
            .cloned()
            .collect();
        for profile in learned {
            self.unreadable.remove(&profile);
            if let Some(identity) = current.get(&profile) {
                self.entries.insert(profile, *identity);
            }
        }
        if self.profiles_unlisted && !current.profiles_unlisted {
            self.profiles_unlisted = false;
            for (profile, identity) in current.iter().filter(|(p, _)| !p.is_default()) {
                self.entries.insert(profile.clone(), *identity);
            }
            self.unreadable.extend(
                current
                    .unreadable
                    .iter()
                    .filter(|profile| !profile.is_default())
                    .cloned(),
            );
        }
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
/// A home that was unreadable in the record has no known state, so nothing
/// in it is accepted until one record of it has been taken (see
/// [`BreadcrumbBaseline::adopt_unreadable`]).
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
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_hermes::{BreadcrumbBaseline, BreadcrumbSnapshot};
    ///
    /// let baseline = BreadcrumbBaseline::start(BreadcrumbSnapshot::new());
    /// assert!(baseline.changed(&BreadcrumbSnapshot::new()).is_none());
    /// ```
    #[must_use]
    pub fn start(start_record: BreadcrumbSnapshot) -> Self {
        Self {
            last_idle: start_record,
        }
    }

    /// Replaces the baseline with a record taken while the shell is idle.
    ///
    /// A record with unreadable homes replaces the older one all the same:
    /// what the older record said about such a home may be out of date.
    ///
    /// # Examples
    ///
    /// ```
    /// use std::time::SystemTime;
    /// use ourio_hermes::{
    ///     BreadcrumbBaseline, BreadcrumbIdentity, BreadcrumbSnapshot, ProfileName,
    /// };
    ///
    /// let mut seen = BreadcrumbSnapshot::new();
    /// seen.insert(
    ///     ProfileName::default_profile(),
    ///     BreadcrumbIdentity::new(5, SystemTime::UNIX_EPOCH),
    /// );
    /// let mut baseline = BreadcrumbBaseline::start(BreadcrumbSnapshot::new());
    /// assert!(baseline.changed(&seen).is_some());
    /// baseline.record_idle(seen.clone());
    /// assert!(baseline.changed(&seen).is_none());
    /// ```
    pub fn record_idle(&mut self, idle_record: BreadcrumbSnapshot) {
        self.last_idle = idle_record;
    }

    /// Completes the baseline while a job runs: a home that was unreadable
    /// in the last idle record takes the state it has in `current`, when
    /// `current` could look at it.
    ///
    /// Whatever is found there at that moment counts as old: only a later
    /// change of that home is accepted. So a stale breadcrumb is never
    /// accepted, at the price of missing a write that landed before the
    /// first record of its home.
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
    /// let mut baseline = BreadcrumbBaseline::start(BreadcrumbSnapshot::unreadable());
    ///
    /// let mut first_look = BreadcrumbSnapshot::new();
    /// first_look.insert(profile.clone(), BreadcrumbIdentity::new(1, SystemTime::UNIX_EPOCH));
    /// assert!(baseline.changed(&first_look).is_none(), "unknown, so not accepted");
    /// baseline.adopt_unreadable(&first_look);
    /// assert!(baseline.changed(&first_look).is_none(), "what was found is old");
    ///
    /// let newer = BreadcrumbIdentity::new(2, SystemTime::UNIX_EPOCH + Duration::from_secs(1));
    /// let mut rewritten = BreadcrumbSnapshot::new();
    /// rewritten.insert(profile.clone(), newer);
    /// assert_eq!(baseline.changed(&rewritten), Some((profile, newer)));
    /// ```
    pub fn adopt_unreadable(&mut self, current: &BreadcrumbSnapshot) {
        self.last_idle.fill_unreadable_from(current);
    }

    /// Returns the breadcrumb that changed since the last idle record.
    ///
    /// A breadcrumb changed when it exists in `current` and its identity is
    /// not the recorded one (or none was recorded). A breadcrumb in a home
    /// that the last idle record could not look at is never a change. When
    /// several changed, the one with the newest modification time wins. A
    /// breadcrumb that disappeared is not a change.
    ///
    /// # Examples
    ///
    /// ```
    /// use std::time::SystemTime;
    /// use ourio_hermes::{
    ///     BreadcrumbBaseline, BreadcrumbIdentity, BreadcrumbSnapshot, ProfileName,
    /// };
    ///
    /// let mut current = BreadcrumbSnapshot::new();
    /// current.insert(
    ///     ProfileName::default_profile(),
    ///     BreadcrumbIdentity::new(1, SystemTime::UNIX_EPOCH),
    /// );
    /// let known = BreadcrumbBaseline::start(BreadcrumbSnapshot::new());
    /// assert!(known.changed(&current).is_some());
    /// let blind = BreadcrumbBaseline::start(BreadcrumbSnapshot::unreadable());
    /// assert!(blind.changed(&current).is_none());
    /// ```
    #[must_use]
    pub fn changed(
        &self,
        current: &BreadcrumbSnapshot,
    ) -> Option<(ProfileName, BreadcrumbIdentity)> {
        current
            .iter()
            .filter(|(profile, _)| !self.last_idle.is_unreadable(profile))
            .filter(|(profile, identity)| self.last_idle.get(profile) != Some(*identity))
            .max_by_key(|(_, identity)| identity.age_key())
            .map(|(profile, identity)| (profile.clone(), *identity))
    }
}
