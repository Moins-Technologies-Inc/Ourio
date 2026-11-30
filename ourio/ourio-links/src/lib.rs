//! Safe workspace deep links, desktop MIME handler generation, and
//! local-timestamp session activity heatmaps for Ourio.
//!
//! # Examples
//!
//! ```
//! use ourio_links::{
//!     ActivityEvent, DeepLinkPolicy, HeatmapConfig, aggregate_heatmap, parse_deep_link,
//!     render_desktop_entry,
//! };
//!
//! let policy = DeepLinkPolicy::default();
//! let link = parse_deep_link("ourio://workspace/dev?tab=logs&focus=true", &policy)?;
//! assert_eq!(link.scheme.as_str(), "ourio");
//!
//! let desktop = render_desktop_entry(&policy)?;
//! assert!(desktop.contains("MimeType=x-scheme-handler/ourio;"));
//!
//! let events = [ActivityEvent {
//!     workspace_id: "dev".to_owned(),
//!     session_id: "s1".to_owned(),
//!     timestamp_secs: 1_700_000_000,
//! }];
//! let report = aggregate_heatmap(&events, &HeatmapConfig::daily(7, 1_700_000_000))?;
//! assert_eq!(report.total_events, 1);
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

pub mod deeplink;
pub mod desktop;
pub mod heatmap;

pub use deeplink::{
    DeepLink, DeepLinkError, DeepLinkPolicy, DeepLinkRoute, DeepLinkScheme, MAX_SLUG_LEN,
    MAX_URI_BYTES, parse_deep_link,
};
pub use desktop::{
    DEFAULT_APP_NAME, DEFAULT_DESKTOP_EXEC, DesktopEntryConfig, DesktopEntryError,
    render_desktop_entry, render_desktop_entry_with_config,
};
pub use heatmap::{
    ActivityEvent, BucketResolution, HeatmapBucket, HeatmapConfig, HeatmapError, HeatmapReport,
    MAX_DAILY_BUCKETS, MAX_HOURLY_BUCKETS, MAX_ROLLING_WINDOW_DAYS, PeakBucket, WorkspaceActivity,
    aggregate_heatmap,
};
