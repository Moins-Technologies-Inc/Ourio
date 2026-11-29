//! Integration tests for local-timestamp session activity heatmap aggregation.

use ourio_links::{
    ActivityEvent, BucketResolution, HeatmapConfig, HeatmapError, MAX_DAILY_BUCKETS,
    MAX_HOURLY_BUCKETS, MAX_ROLLING_WINDOW_DAYS, aggregate_heatmap,
};

fn ev(ws: &str, sess: &str, ts: i64) -> ActivityEvent {
    ActivityEvent {
        workspace_id: ws.to_owned(),
        session_id: sess.to_owned(),
        timestamp_secs: ts,
    }
}

#[test]
fn empty_events_produces_zeroed_buckets_and_no_peak() {
    let anchor = 1_700_000_000;
    let report = aggregate_heatmap(&[], &HeatmapConfig::daily(7, anchor))
        .expect("empty events should succeed");
    assert_eq!(report.buckets.len(), 7);
    assert_eq!(report.total_events, 0);
    assert_eq!(report.ignored_before_window, 0);
    assert_eq!(report.ignored_future, 0);
    assert_eq!(report.peak_bucket, None);
    assert_eq!(report.current_streak, 0);
    assert_eq!(report.longest_streak, 0);
    assert!(report.workspaces.is_empty());
    assert!(
        report
            .buckets
            .iter()
            .all(|b| b.count == 0 && b.intensity == 0)
    );
}

#[test]
fn rejects_zero_and_oversized_windows() {
    let anchor = 1_700_000_000;
    assert_eq!(
        aggregate_heatmap(&[], &HeatmapConfig::hourly(0, anchor)),
        Err(HeatmapError::ZeroWindow)
    );
    assert_eq!(
        aggregate_heatmap(&[], &HeatmapConfig::daily(0, anchor)),
        Err(HeatmapError::ZeroWindow)
    );
    assert_eq!(
        aggregate_heatmap(&[], &HeatmapConfig::rolling_window(0, anchor)),
        Err(HeatmapError::ZeroWindow)
    );
    assert_eq!(
        aggregate_heatmap(&[], &HeatmapConfig::hourly(MAX_HOURLY_BUCKETS + 1, anchor)),
        Err(HeatmapError::WindowTooLarge {
            requested: MAX_HOURLY_BUCKETS + 1,
            max: MAX_HOURLY_BUCKETS,
        })
    );
    assert_eq!(
        aggregate_heatmap(&[], &HeatmapConfig::daily(MAX_DAILY_BUCKETS + 1, anchor)),
        Err(HeatmapError::WindowTooLarge {
            requested: MAX_DAILY_BUCKETS + 1,
            max: MAX_DAILY_BUCKETS,
        })
    );
    assert_eq!(
        aggregate_heatmap(
            &[],
            &HeatmapConfig::rolling_window(MAX_ROLLING_WINDOW_DAYS + 1, anchor)
        ),
        Err(HeatmapError::WindowTooLarge {
            requested: (MAX_ROLLING_WINDOW_DAYS + 1) as usize,
            max: MAX_ROLLING_WINDOW_DAYS as usize,
        })
    );
}

#[test]
fn aggregates_multi_workspace_intensity_peak_and_streaks() {
    // Anchor on exact day boundary + 100s
    let day = 86_400_i64;
    let anchor = 20_000 * day + 100;
    let events = vec![
        // Out-of-order events across 4-day rolling window (days -3, -2, -1, 0)
        // Day 0 (latest, bucket 3): 4 events (peak -> intensity 4)
        ev("ws-a", "s1", anchor),
        ev("ws-a", "s1", anchor - 10),
        ev("ws-a", "s2", anchor - 20),
        ev("ws-b", "s3", anchor - 30),
        // Day -1 (bucket 2): 2 events (2/4 -> intensity 2)
        ev("ws-a", "s1", anchor - day),
        ev("ws-b", "s4", anchor - day - 50),
        // Day -2 (bucket 1): 0 events (breaks current streak at 2)
        // Day -3 (bucket 0): 1 event (1/4 -> intensity 1)
        ev("ws-b", "s3", anchor - 3 * day),
    ];

    let report = aggregate_heatmap(&events, &HeatmapConfig::rolling_window(4, anchor))
        .expect("rolling window aggregation");

    assert_eq!(
        report.resolution,
        BucketResolution::RollingWindow { days: 4 }
    );
    assert_eq!(report.total_events, 7);
    assert_eq!(report.buckets.len(), 4);

    assert_eq!(report.buckets[0].count, 1);
    assert_eq!(report.buckets[0].intensity, 1);
    assert_eq!(report.buckets[1].count, 0);
    assert_eq!(report.buckets[1].intensity, 0);
    assert_eq!(report.buckets[2].count, 2);
    assert_eq!(report.buckets[2].intensity, 2);
    assert_eq!(report.buckets[3].count, 4);
    assert_eq!(report.buckets[3].intensity, 4);
    assert_eq!(report.buckets[3].unique_sessions, 3);

    let peak = report.peak_bucket.expect("peak bucket present");
    assert_eq!(peak.bucket_index, 3);
    assert_eq!(peak.count, 4);

    assert_eq!(report.current_streak, 2);
    assert_eq!(report.longest_streak, 2);

    let ws_a = report.workspaces.get("ws-a").expect("ws-a present");
    assert_eq!(ws_a.total_events, 4);
    assert_eq!(ws_a.unique_sessions, 2);
    assert_eq!(ws_a.active_buckets, 2);
    assert_eq!(ws_a.peak_bucket_count, 3);

    let ws_b = report.workspaces.get("ws-b").expect("ws-b present");
    assert_eq!(ws_b.total_events, 3);
    assert_eq!(ws_b.unique_sessions, 2);
    assert_eq!(ws_b.active_buckets, 3);
    assert_eq!(ws_b.peak_bucket_count, 1);
}

#[test]
fn handles_out_of_window_future_and_extreme_i64_timestamps_without_panic() {
    let hour = 3_600_i64;
    let anchor = 500_000 * hour + 120;
    let events = vec![
        ev("ws", "s1", i64::MIN),
        ev("ws", "s1", anchor - 10 * hour),
        ev("ws", "s1", anchor),
        ev("ws", "s1", anchor + 1),
        ev("ws", "s1", i64::MAX),
    ];

    let report = aggregate_heatmap(&events, &HeatmapConfig::hourly(3, anchor))
        .expect("extreme timestamps must not panic or underflow");
    assert_eq!(report.total_events, 1);
    assert_eq!(report.ignored_before_window, 2);
    assert_eq!(report.ignored_future, 2);
    assert_eq!(report.buckets[2].count, 1);
    assert_eq!(report.buckets[2].intensity, 4);

    // Extreme anchors also must not panic
    let min_report = aggregate_heatmap(
        &[ev("ws", "s1", i64::MIN)],
        &HeatmapConfig::hourly(2, i64::MIN),
    )
    .expect("i64::MIN anchor must not panic");
    assert_eq!(min_report.total_events, 1);

    let max_report = aggregate_heatmap(
        &[ev("ws", "s1", i64::MAX)],
        &HeatmapConfig::hourly(2, i64::MAX),
    )
    .expect("i64::MAX anchor must not panic");
    assert_eq!(max_report.total_events, 1);
}

#[test]
fn computes_pre_1970_epoch_crossing_streaks() {
    let day = 86_400_i64;
    // Anchor on 1970-01-02 00:01:40 UTC; 4-day window covers days -2, -1, 0, +1.
    let anchor = day + 100;
    let events = vec![
        ev("ws", "s1", -2 * day + 10),
        ev("ws", "s1", -day + 10),
        ev("ws", "s1", 10),
        ev("ws", "s1", day + 10),
    ];

    let report = aggregate_heatmap(&events, &HeatmapConfig::daily(4, anchor))
        .expect("epoch-crossing timestamps should aggregate cleanly");
    assert_eq!(report.total_events, 4);
    assert_eq!(report.buckets.len(), 4);
    assert_eq!(report.buckets[0].start_secs, -2 * day);
    assert_eq!(report.buckets[1].start_secs, -day);
    assert_eq!(report.buckets[2].start_secs, 0);
    assert_eq!(report.buckets[3].start_secs, day);
    assert_eq!(report.current_streak, 4);
    assert_eq!(report.longest_streak, 4);
}

#[test]
fn tracks_longest_streak_greater_than_current_streak() {
    let day = 86_400_i64;
    let anchor = 20_000 * day + 50;
    let events = vec![
        // Earlier 3-day streak: buckets 0, 1, 2
        ev("ws", "s1", anchor - 4 * day),
        ev("ws", "s1", anchor - 3 * day),
        ev("ws", "s1", anchor - 2 * day),
        // Bucket 3 empty
        // Bucket 4 active -> current streak = 1, longest streak = 3
        ev("ws", "s1", anchor),
    ];

    let report = aggregate_heatmap(&events, &HeatmapConfig::daily(5, anchor))
        .expect("streak aggregation should succeed");
    assert_eq!(report.current_streak, 1);
    assert_eq!(report.longest_streak, 3);
}
