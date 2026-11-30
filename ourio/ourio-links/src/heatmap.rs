//! Pure local-timestamp session activity heatmap aggregation.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Number of seconds in one hour.
const SECS_PER_HOUR: i128 = 3_600;

/// Number of seconds in one day.
const SECS_PER_DAY: i128 = 86_400;

/// Maximum supported rolling window length in days.
pub const MAX_ROLLING_WINDOW_DAYS: u32 = 366;

/// Maximum supported daily bucket count.
pub const MAX_DAILY_BUCKETS: usize = 366;

/// Maximum supported hourly bucket count (366 days * 24 hours).
pub const MAX_HOURLY_BUCKETS: usize = 366 * 24;

/// A single local-timestamp activity metadata event.
///
/// Contains only opaque identifiers and a Unix epoch timestamp in seconds:
/// zero command text, zero filesystem paths, and zero network fields.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActivityEvent {
    /// Logical workspace identifier.
    pub workspace_id: String,
    /// Logical session identifier.
    pub session_id: String,
    /// Local event timestamp in Unix epoch seconds.
    pub timestamp_secs: i64,
}

/// Bucket time resolution for heatmap aggregation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BucketResolution {
    /// One-hour (3,600-second) buckets.
    Hourly,
    /// One-day (86,400-second) buckets.
    Daily,
    /// Daily buckets spanning a rolling window of `days` days.
    RollingWindow {
        /// Number of days in the rolling window (`1..=MAX_ROLLING_WINDOW_DAYS`).
        days: u32,
    },
}

/// Configuration for [`aggregate_heatmap`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeatmapConfig {
    /// Bucket resolution and window mode.
    pub resolution: BucketResolution,
    /// Number of buckets to allocate for [`BucketResolution::Hourly`] and
    /// [`BucketResolution::Daily`]. For [`BucketResolution::RollingWindow`],
    /// `days` defines the bucket count.
    pub window_buckets: usize,
    /// Inclusive upper-bound reference timestamp in Unix epoch seconds.
    pub anchor_timestamp_secs: i64,
}

impl HeatmapConfig {
    /// Creates an hourly heatmap configuration ending at `anchor_timestamp_secs`.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_links::{BucketResolution, HeatmapConfig};
    ///
    /// let cfg = HeatmapConfig::hourly(24, 1_700_000_000);
    /// assert_eq!(cfg.resolution, BucketResolution::Hourly);
    /// assert_eq!(cfg.window_buckets, 24);
    /// ```
    #[must_use]
    pub const fn hourly(hours: usize, anchor_timestamp_secs: i64) -> Self {
        Self {
            resolution: BucketResolution::Hourly,
            window_buckets: hours,
            anchor_timestamp_secs,
        }
    }

    /// Creates a daily heatmap configuration ending at `anchor_timestamp_secs`.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_links::{BucketResolution, HeatmapConfig};
    ///
    /// let cfg = HeatmapConfig::daily(7, 1_700_000_000);
    /// assert_eq!(cfg.resolution, BucketResolution::Daily);
    /// assert_eq!(cfg.window_buckets, 7);
    /// ```
    #[must_use]
    pub const fn daily(days: usize, anchor_timestamp_secs: i64) -> Self {
        Self {
            resolution: BucketResolution::Daily,
            window_buckets: days,
            anchor_timestamp_secs,
        }
    }

    /// Creates a rolling-window daily heatmap configuration ending at `anchor_timestamp_secs`.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_links::{BucketResolution, HeatmapConfig};
    ///
    /// let cfg = HeatmapConfig::rolling_window(30, 1_700_000_000);
    /// assert_eq!(cfg.resolution, BucketResolution::RollingWindow { days: 30 });
    /// assert_eq!(cfg.window_buckets, 30);
    /// ```
    #[must_use]
    pub const fn rolling_window(days: u32, anchor_timestamp_secs: i64) -> Self {
        Self {
            resolution: BucketResolution::RollingWindow { days },
            window_buckets: days as usize,
            anchor_timestamp_secs,
        }
    }
}

/// Aggregated statistics for a single time bucket.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeatmapBucket {
    /// Inclusive bucket start timestamp in Unix epoch seconds (saturated to `i64`).
    pub start_secs: i64,
    /// Exclusive bucket end timestamp in Unix epoch seconds (saturated to `i64`).
    pub end_secs: i64,
    /// Number of activity events in this bucket.
    pub count: u64,
    /// Normalized intensity level in `0..=4`.
    pub intensity: u8,
    /// Count of distinct sessions active in this bucket.
    pub unique_sessions: usize,
}

/// Summary of the bucket with the highest event count.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PeakBucket {
    /// Index into [`HeatmapReport::buckets`].
    pub bucket_index: usize,
    /// Inclusive start timestamp of the peak bucket.
    pub start_secs: i64,
    /// Event count in the peak bucket.
    pub count: u64,
}

/// Per-workspace activity breakdown within the heatmap window.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceActivity {
    /// Total in-window events for this workspace.
    pub total_events: u64,
    /// Distinct sessions observed for this workspace within the window.
    pub unique_sessions: usize,
    /// Number of non-empty buckets containing events for this workspace.
    pub active_buckets: usize,
    /// Maximum event count for this workspace in any single bucket.
    pub peak_bucket_count: u64,
}

/// Complete heatmap aggregation output.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeatmapReport {
    /// The resolution used to build this report.
    pub resolution: BucketResolution,
    /// Ordered buckets from oldest (`0`) to latest (`len - 1`).
    pub buckets: Vec<HeatmapBucket>,
    /// Total events included within the window.
    pub total_events: u64,
    /// Events older than the earliest bucket start.
    pub ignored_before_window: u64,
    /// Events with timestamps strictly greater than `anchor_timestamp_secs`.
    pub ignored_future: u64,
    /// The bucket with the highest activity count, or `None` if all buckets are empty.
    pub peak_bucket: Option<PeakBucket>,
    /// Consecutive non-empty buckets ending at the latest bucket.
    pub current_streak: usize,
    /// Longest run of consecutive non-empty buckets anywhere in the window.
    pub longest_streak: usize,
    /// Per-workspace summary keyed by `workspace_id`.
    pub workspaces: BTreeMap<String, WorkspaceActivity>,
}

/// Errors returned when validating heatmap configuration.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum HeatmapError {
    /// The requested bucket count or rolling window days was zero.
    #[error("heatmap window must contain at least one bucket")]
    ZeroWindow,
    /// The requested bucket count exceeded the safe upper bound.
    #[error("heatmap window size {requested} exceeds maximum {max} buckets")]
    WindowTooLarge {
        /// Requested number of buckets.
        requested: usize,
        /// Maximum permitted buckets for the selected resolution.
        max: usize,
    },
}

struct WorkspaceAccumulator<'a> {
    total_events: u64,
    sessions: BTreeSet<&'a str>,
    per_bucket_counts: BTreeMap<usize, u64>,
}

/// Aggregates local-timestamp activity events into a bounded heatmap report.
///
/// # Examples
///
/// ```
/// use ourio_links::{ActivityEvent, HeatmapConfig, aggregate_heatmap};
///
/// let anchor = 1_700_000_000;
/// let events = [ActivityEvent {
///     workspace_id: "core".to_owned(),
///     session_id: "sess-1".to_owned(),
///     timestamp_secs: anchor,
/// }];
/// let report = aggregate_heatmap(&events, &HeatmapConfig::rolling_window(7, anchor))?;
/// assert_eq!(report.total_events, 1);
/// assert_eq!(report.current_streak, 1);
/// # Ok::<(), ourio_links::HeatmapError>(())
/// ```
///
/// # Errors
///
/// Returns [`HeatmapError`] if the configured window size is zero or exceeds the
/// maximum bucket limit.
pub fn aggregate_heatmap(
    events: &[ActivityEvent],
    config: &HeatmapConfig,
) -> Result<HeatmapReport, HeatmapError> {
    let (bucket_count, step) = resolve_window(config)?;

    let anchor = i128::from(config.anchor_timestamp_secs);
    let end_bucket_start = anchor.div_euclid(step) * step;
    let span_before_end = i128::try_from(bucket_count.saturating_sub(1)).unwrap_or(0) * step;
    let window_start = end_bucket_start - span_before_end;

    let mut counts = vec![0_u64; bucket_count];
    let mut bucket_sessions: Vec<BTreeSet<&str>> =
        (0..bucket_count).map(|_| BTreeSet::new()).collect();
    let mut workspace_acc: BTreeMap<&str, WorkspaceAccumulator<'_>> = BTreeMap::new();

    let mut total_events = 0_u64;
    let mut ignored_before_window = 0_u64;
    let mut ignored_future = 0_u64;

    for event in events {
        let ts = i128::from(event.timestamp_secs);
        if ts < window_start {
            ignored_before_window = ignored_before_window.saturating_add(1);
            continue;
        }
        if ts > anchor {
            ignored_future = ignored_future.saturating_add(1);
            continue;
        }

        let offset = (ts - window_start) / step;
        let Ok(idx) = usize::try_from(offset) else {
            ignored_before_window = ignored_before_window.saturating_add(1);
            continue;
        };

        if let Some(slot) = counts.get_mut(idx) {
            *slot = slot.saturating_add(1);
        } else {
            ignored_future = ignored_future.saturating_add(1);
            continue;
        }
        if let Some(sessions) = bucket_sessions.get_mut(idx) {
            sessions.insert(event.session_id.as_str());
        }

        total_events = total_events.saturating_add(1);

        let ws = workspace_acc
            .entry(event.workspace_id.as_str())
            .or_insert_with(|| WorkspaceAccumulator {
                total_events: 0,
                sessions: BTreeSet::new(),
                per_bucket_counts: BTreeMap::new(),
            });
        ws.total_events = ws.total_events.saturating_add(1);
        ws.sessions.insert(event.session_id.as_str());
        let bucket_entry = ws.per_bucket_counts.entry(idx).or_insert(0);
        *bucket_entry = bucket_entry.saturating_add(1);
    }

    let mut peak_bucket: Option<PeakBucket> = None;
    for (idx, &count) in counts.iter().enumerate() {
        if count == 0 {
            continue;
        }
        let replace = match peak_bucket {
            None => true,
            Some(current_peak) => count > current_peak.count,
        };
        if replace {
            let start =
                saturate_i128_to_i64(window_start + i128::try_from(idx).unwrap_or(0) * step);
            peak_bucket = Some(PeakBucket {
                bucket_index: idx,
                start_secs: start,
                count,
            });
        }
    }

    let peak_count = peak_bucket.map_or(0, |p| p.count);

    let mut buckets = Vec::with_capacity(bucket_count);
    for (idx, (&count, sessions)) in counts.iter().zip(bucket_sessions.iter()).enumerate() {
        let start_i128 = window_start + i128::try_from(idx).unwrap_or(0) * step;
        let end_i128 = start_i128 + step;
        buckets.push(HeatmapBucket {
            start_secs: saturate_i128_to_i64(start_i128),
            end_secs: saturate_i128_to_i64(end_i128),
            count,
            intensity: normalize_intensity(count, peak_count),
            unique_sessions: sessions.len(),
        });
    }

    let current_streak = buckets
        .iter()
        .rev()
        .take_while(|bucket| bucket.count > 0)
        .count();

    let mut longest_streak = 0_usize;
    let mut running = 0_usize;
    for bucket in &buckets {
        if bucket.count > 0 {
            running += 1;
            if running > longest_streak {
                longest_streak = running;
            }
        } else {
            running = 0;
        }
    }

    let workspaces = workspace_acc
        .into_iter()
        .map(|(ws_id, acc)| {
            let peak_bucket_count = acc.per_bucket_counts.values().copied().max().unwrap_or(0);
            (
                ws_id.to_owned(),
                WorkspaceActivity {
                    total_events: acc.total_events,
                    unique_sessions: acc.sessions.len(),
                    active_buckets: acc.per_bucket_counts.len(),
                    peak_bucket_count,
                },
            )
        })
        .collect();

    if ignored_before_window > 0 || ignored_future > 0 {
        tracing::debug!(
            ignored_before_window,
            ignored_future,
            "ignored out-of-window heatmap events"
        );
    }

    Ok(HeatmapReport {
        resolution: config.resolution,
        buckets,
        total_events,
        ignored_before_window,
        ignored_future,
        peak_bucket,
        current_streak,
        longest_streak,
        workspaces,
    })
}

fn resolve_window(config: &HeatmapConfig) -> Result<(usize, i128), HeatmapError> {
    let (requested, max, step) = match config.resolution {
        BucketResolution::Hourly => (config.window_buckets, MAX_HOURLY_BUCKETS, SECS_PER_HOUR),
        BucketResolution::Daily => (config.window_buckets, MAX_DAILY_BUCKETS, SECS_PER_DAY),
        BucketResolution::RollingWindow { days } => (
            days as usize,
            MAX_ROLLING_WINDOW_DAYS as usize,
            SECS_PER_DAY,
        ),
    };

    if requested == 0 {
        return Err(HeatmapError::ZeroWindow);
    }
    if requested > max {
        return Err(HeatmapError::WindowTooLarge { requested, max });
    }
    Ok((requested, step))
}

fn normalize_intensity(count: u64, peak: u64) -> u8 {
    if count == 0 || peak == 0 {
        return 0;
    }
    let scaled = (u128::from(count) * 4 + (u128::from(peak) - 1)) / u128::from(peak);
    u8::try_from(scaled.clamp(1, 4)).unwrap_or(4)
}

fn saturate_i128_to_i64(value: i128) -> i64 {
    if value < i128::from(i64::MIN) {
        i64::MIN
    } else if value > i128::from(i64::MAX) {
        i64::MAX
    } else {
        i64::try_from(value).unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::normalize_intensity;

    #[test]
    fn normalize_intensity_handles_u64_max_without_overflow() {
        assert_eq!(normalize_intensity(0, u64::MAX), 0);
        assert_eq!(normalize_intensity(1, u64::MAX), 1);
        assert_eq!(normalize_intensity(u64::MAX / 4, u64::MAX), 1);
        assert_eq!(normalize_intensity(u64::MAX / 2, u64::MAX), 2);
        assert_eq!(normalize_intensity((u64::MAX / 4) * 3, u64::MAX), 3);
        assert_eq!(normalize_intensity(u64::MAX, u64::MAX), 4);
    }
}
