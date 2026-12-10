//! Live reload of `settings.toml` through the frontend host (OUR-037).
//!
//! Pipeline: a file event sets `pending` and posts one signal; the event
//! loop receives it, calls [`OurioFrontendHost::arm_settings_reload`] (which
//! clears `pending`) and schedules the debounce timer unless one is already
//! scheduled; the timer calls [`OurioFrontendHost::reload_settings`]. Every
//! save is therefore either absorbed by a scheduled timer, whose reload reads
//! it, or schedules a new one: a save during a reload, or after a lost
//! timer, is never lost.
//! A valid file is applied to the runtime at once; an
//! invalid, oversized, symlinked or credential-bearing file leaves the
//! previous settings in force and shows a redacted notice. Nothing here logs
//! or displays a setting value, a file path or file content.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use ourio_host::ourio_settings_adapter::{
    elevated_keys_off_default, OurioSettings, SettingEditOp, SettingsError,
    SettingsStore, WritableByOthers,
};
use ourio_host::OurioHostRuntime;
use rio_backend::event::WindowId;

use crate::event::{EventListener, RioEvent};
use crate::ourio::settings_notice::{NoticeState, WatchCondition};
use crate::ourio::startup::OurioStartup;
use crate::ourio::theme_tokens::{load_overlay_theme, OverlayPalette};
use crate::ourio::watcher::{error_label, OurioSettingsWatcher, WatchSignal};
use crate::ourio::OurioFrontendHost;

const COMPONENT: &str = "ourio-settings";

/// Delay between the first file event and the reload it triggers.
pub const RELOAD_DEBOUNCE: Duration = Duration::from_millis(250);

/// Settings state of an active host: the store and the directory watch.
pub(crate) struct LiveSettings {
    store: SettingsStore,
    watcher: Option<OurioSettingsWatcher>,
    /// Set on the watcher thread when the watched directory disappears.
    dir_lost: Arc<AtomicBool>,
    /// Set when a reload signal is posted; cleared when the event loop
    /// receives it. At most one signal is queued however many file events
    /// arrive.
    pending: Arc<AtomicBool>,
    /// Whether `settings.toml` existed at the last successful load.
    file_present: bool,
    /// What the banner is derived from.
    notices: NoticeState,
    /// A notice visibility change altered the overlay: the next frame must be repainted.
    redraw_owed: bool,
    /// Deterministic fingerprint of the currently applied overlay theme.
    theme_fingerprint: u64,
}

/// What a successful reload writes to the log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReloadLog {
    /// `settings.toml` was read.
    Reloaded,
    /// A file that had been read is gone: the defaults are back in force.
    RevertedDefaults,
    /// There was no file before and there is none now: nothing reverted.
    Quiet,
}

fn reload_log(was_present: bool, is_present: bool) -> ReloadLog {
    match (was_present, is_present) {
        (_, true) => ReloadLog::Reloaded,
        (true, false) => ReloadLog::RevertedDefaults,
        (false, false) => ReloadLog::Quiet,
    }
}

/// Post one reload signal unless one is already queued for the event loop.
fn queue_reload<T: EventListener>(pending: &AtomicBool, event_proxy: &T) {
    if !pending.swap(true, Ordering::AcqRel) {
        tracing::trace!(component = COMPONENT, "ourio_settings_fs_event_debounced");
        event_proxy.send_event(RioEvent::PrepareUpdateOurioSettings, WindowId::from(0));
    }
}

/// Start the directory watch for `host` and post
/// [`RioEvent::PrepareUpdateOurioSettings`] to the event loop when the file
/// changes (at most one signal queued, however many events arrive). Once the
/// watch runs, one signal is posted for an edit made between the start-up
/// load and the watch start. Does nothing in plain mode.
pub fn start_watch<T: EventListener + Clone + Send + 'static>(
    host: &mut OurioFrontendHost,
    event_proxy: T,
) {
    let Some((dir_lost, pending)) = host
        .live_settings
        .as_ref()
        .map(|live| (Arc::clone(&live.dir_lost), Arc::clone(&live.pending)))
    else {
        return;
    };
    let watcher_pending = Arc::clone(&pending);
    let watcher_proxy = event_proxy.clone();
    let started = host.start_settings_watcher(move |signal| {
        if signal == WatchSignal::DirectoryLost && !dir_lost.swap(true, Ordering::AcqRel)
        {
            tracing::warn!(
                component = COMPONENT,
                error_code = "settings_dir_lost",
                "ourio_settings_dir_lost"
            );
        }
        queue_reload(&watcher_pending, &watcher_proxy);
    });
    if started {
        queue_reload(&pending, &event_proxy);
    }
}

impl OurioFrontendHost {
    /// Initialize the frontend host from the resolved start-up state.
    ///
    /// In `Plain` and `PlainFallback` the settings, the store and the notice
    /// are dropped: the host stays inert.
    #[must_use]
    pub fn from_startup(startup: OurioStartup) -> Self {
        let runtime = match startup.settings {
            Some(settings) if startup.mode.uses_zellij() => {
                OurioHostRuntime::from_stack_mode_with_settings(startup.mode, settings)
            }
            _ => OurioHostRuntime::from_stack_mode(startup.mode),
        };
        let mut overlay_palette = OverlayPalette::moinstech();
        let live_settings = if runtime.is_active() {
            let mut notices = NoticeState::at_startup(
                startup.rejection,
                startup.file_present,
                runtime.settings(),
            );
            notices.writable_by_others = startup.file_writable_by_others;
            startup.store.map(|store| {
                let loaded_theme = load_overlay_theme(store.config_dir());
                overlay_palette = loaded_theme.palette;
                notices.theme_notice = loaded_theme.notice;
                LiveSettings {
                    store,
                    watcher: None,
                    dir_lost: Arc::new(AtomicBool::new(false)),
                    pending: Arc::new(AtomicBool::new(false)),
                    file_present: startup.file_present,
                    notices,
                    redraw_owed: false,
                    theme_fingerprint: loaded_theme.fingerprint,
                }
            })
        } else {
            None
        };
        let mut host = Self {
            runtime,
            is_focused: true,
            is_occluded: false,
            live_settings,
            overlay_palette,
        };
        let _ = host.publish_notice();
        host
    }

    /// Derive the banner from the notice state. Returns `true` when the text
    /// shown changed.
    fn publish_notice(&mut self) -> bool {
        let Some(live) = self.live_settings.as_mut() else {
            return false;
        };
        let text = live.notices.visible_text();
        let changed = self.runtime.settings_notice() != text.as_deref();
        self.runtime.set_settings_notice(text);
        changed
    }

    /// Q4: a key press dismisses the notice line as it reads now; the line
    /// comes back when its text changes, on any refused save, or when a reload
    /// newly moves an elevated key off its safe default. The conditions behind
    /// it are not touched. Returns `true` when a visible line was hidden;
    /// `false` in plain mode and when no line is shown.
    pub fn dismiss_settings_notice(&mut self) -> bool {
        let Some(live) = self.live_settings.as_mut() else {
            return false;
        };
        if !live.notices.dismiss() {
            return false;
        }
        live.redraw_owed = true;
        self.publish_notice()
    }

    /// `true` once after a dismissal: the frame being drawn must be repainted
    /// although no overlay is left to mark it dirty.
    pub(crate) fn take_notice_redraw(&mut self) -> bool {
        self.live_settings
            .as_mut()
            .is_some_and(|live| std::mem::take(&mut live.redraw_owed))
    }

    /// Start the directory watch; `on_signal` runs on the watcher thread.
    ///
    /// Returns `false` without starting anything in plain mode, and `false`
    /// with a notice when the watch cannot be created (start-up settings
    /// still apply).
    pub fn start_settings_watcher(
        &mut self,
        on_signal: impl Fn(WatchSignal) + Send + 'static,
    ) -> bool {
        let Some(live) = self.live_settings.as_mut() else {
            return false;
        };
        match OurioSettingsWatcher::start(live.store.config_dir(), on_signal) {
            Ok(watcher) => {
                live.watcher = Some(watcher);
                true
            }
            Err(err) => {
                tracing::warn!(
                    component = COMPONENT,
                    error_kind = error_label(&err),
                    "ourio_settings_watcher_failed"
                );
                let watch_limit = matches!(err.kind, notify::ErrorKind::MaxFilesWatch);
                live.notices.watch = Some(WatchCondition::Unavailable { watch_limit });
                let _ = self.publish_notice();
                false
            }
        }
    }

    /// Return `true` while the directory watch is running.
    #[cfg(test)]
    #[must_use]
    pub fn has_settings_watcher(&self) -> bool {
        self.live_settings
            .as_ref()
            .is_some_and(|live| live.watcher.is_some())
    }

    /// Return the settings notice to paint, if any.
    #[must_use]
    pub fn settings_notice(&self) -> Option<&str> {
        self.runtime.settings_notice()
    }

    /// The event loop received a reload signal. Clears the queued-signal flag
    /// (so the next file event posts a new signal) and returns the delay
    /// after which the caller must call [`Self::reload_settings`], or `None`
    /// when the caller's debounce timer is already scheduled (its reload will
    /// read this change too) and in plain mode.
    ///
    /// `timer_scheduled` is whether the caller's debounce timer is pending.
    pub fn arm_settings_reload(&mut self, timer_scheduled: bool) -> Option<Duration> {
        let live = self.live_settings.as_ref()?;
        // Cleared on every received signal, also an absorbed one. Skipping it
        // needs the reload to clear before its read, and the pipeline tests.
        live.pending.store(false, Ordering::Release);
        (!timer_scheduled).then_some(RELOAD_DEBOUNCE)
    }

    /// Read `settings.toml` again and apply it. Returns `true` when the
    /// windows need a redraw. Strict no-op returning `false` in plain mode
    /// and once live reload has stopped (the directory is gone: the defaults
    /// are in force).
    pub fn reload_settings(&mut self) -> bool {
        self.reload_settings_with(|| {}, || {})
    }

    /// [`Self::reload_settings`] with hooks that run right before and right
    /// after the file is read, for tests of a save that lands while a reload
    /// is running.
    fn reload_settings_with(
        &mut self,
        before_read: impl FnOnce(),
        after_read: impl FnOnce(),
    ) -> bool {
        let Some(live) = self.live_settings.as_ref() else {
            return false;
        };
        if live.notices.watch == Some(WatchCondition::Stopped) {
            return false;
        }
        if live.dir_lost.load(Ordering::Acquire) {
            return self.on_settings_dir_lost();
        }
        let Some(previous) = self.runtime.settings() else {
            return false;
        };
        before_read();
        let result = live.store.reload(previous);
        after_read();
        let settings_redraw = match result {
            Ok(outcome) => {
                let restart_key_count = outcome.restart_required_keys.len();
                let changed_count = outcome.changed.len();
                let live_applied_count = changed_count.saturating_sub(restart_key_count);
                if restart_key_count > 0 {
                    tracing::warn!(
                        component = COMPONENT,
                        restart_key_count,
                        "ourio_settings_restart_required"
                    );
                }
                match reload_log(live.file_present, outcome.file_present) {
                    ReloadLog::Reloaded => tracing::info!(
                        component = COMPONENT,
                        changed_count,
                        live_applied_count,
                        restart_key_count,
                        source_kind = "file",
                        "ourio_settings_reloaded"
                    ),
                    ReloadLog::RevertedDefaults => tracing::info!(
                        component = COMPONENT,
                        changed_count,
                        live_applied_count,
                        restart_key_count,
                        source_kind = "defaults",
                        "ourio_settings_reverted_defaults"
                    ),
                    ReloadLog::Quiet => tracing::debug!(
                        component = COMPONENT,
                        changed_count,
                        "ourio_settings_no_file"
                    ),
                }
                let newly_elevated = !outcome.elevated_off_default_keys.is_empty();
                let file_present = outcome.file_present;
                let writable_by_others = outcome.writable_by_others;
                let applied = self.runtime.apply_settings_update(outcome.settings);
                // Counted on the in-memory settings: a next-session key
                // counts as soon as it is stored.
                let elevated_count = self
                    .runtime
                    .settings()
                    .map_or(0, |settings| elevated_keys_off_default(settings).len());
                if let Some(live) = self.live_settings.as_mut() {
                    if newly_elevated {
                        live.notices.clear_dismissal();
                    }
                    live.notices
                        .loaded(live.file_present, file_present, elevated_count);
                    live.notices.writable_by_others = writable_by_others;
                    live.file_present = file_present;
                }
                let notice_changed = self.publish_notice();
                if notice_changed {
                    if let Some(live) = self.live_settings.as_mut() {
                        live.redraw_owed = true;
                    }
                }
                !applied.is_empty() || notice_changed
            }
            Err(err) => {
                if err.is_unsafe_path() {
                    tracing::warn!(
                        component = COMPONENT,
                        error_code = err.code(),
                        "ourio_settings_path_refused"
                    );
                } else {
                    tracing::warn!(
                        component = COMPONENT,
                        error_code = err.code(),
                        "ourio_settings_reload_rejected"
                    );
                }
                if let Some(live) = self.live_settings.as_mut() {
                    live.notices.reject(&err);
                }
                if self.publish_notice() {
                    if let Some(live) = self.live_settings.as_mut() {
                        live.redraw_owed = true;
                    }
                }
                true
            }
        };
        let theme_redraw = self.reload_theme_inner();
        settings_redraw || theme_redraw
    }

    /// Reload local `theme.toml` (falling back to `$XDG_CONFIG_HOME/ouro/theme.toml`
    /// then embedded `moinstech()`) and return `true` when the resolved palette
    /// or notice changed so windows repaint.
    fn reload_theme_inner(&mut self) -> bool {
        let Some(config_dir) = self
            .live_settings
            .as_ref()
            .map(|live| live.store.config_dir().to_path_buf())
        else {
            return false;
        };
        let loaded = load_overlay_theme(&config_dir);
        let palette_changed = self.live_settings.as_ref().is_some_and(|live| {
            live.theme_fingerprint != loaded.fingerprint
                || self.overlay_palette != loaded.palette
        });
        let notice_text_changed = self
            .live_settings
            .as_ref()
            .is_some_and(|live| live.notices.theme_notice != loaded.notice);
        self.overlay_palette = loaded.palette;
        if let Some(live) = self.live_settings.as_mut() {
            live.theme_fingerprint = loaded.fingerprint;
            if loaded.notice.is_some() && notice_text_changed {
                live.notices.clear_dismissal();
            }
            live.notices.theme_notice = loaded.notice;
        }
        let notice_changed = self.publish_notice();
        if notice_changed {
            if let Some(live) = self.live_settings.as_mut() {
                live.redraw_owed = true;
            }
        }
        palette_changed || notice_changed
    }

    /// Commit staged settings panel edits via [`SettingsStore::apply_batch`]
    /// and immediately refresh live settings on success (`OUR-037` Slice C).
    pub(crate) fn commit_settings_panel_ops(
        &mut self,
        ops: &[SettingEditOp],
        confirm_elevated: bool,
    ) {
        let Some(live) = self.live_settings.as_ref() else {
            if let Some(panel) = self.runtime.settings_panel_mut() {
                panel.on_commit_failed(&SettingsError::Io(
                    std::io::ErrorKind::NotConnected,
                ));
            }
            return;
        };
        match live.store.apply_batch(ops, confirm_elevated, false) {
            Ok(_) => {
                // Clear staged edits before reloading so our own save does not
                // trigger the OD-C1 dirty external-reload banner.
                if let Some(current) = self.runtime.settings().cloned() {
                    if let Some(panel) = self.runtime.settings_panel_mut() {
                        panel.on_commit_succeeded(&current);
                    }
                }
                let _ = self.reload_settings();
                if let Some(updated) = self.runtime.settings().cloned() {
                    if let Some(panel) = self.runtime.settings_panel_mut() {
                        panel.on_commit_succeeded(&updated);
                    }
                }
            }
            Err(err) => {
                if let Some(panel) = self.runtime.settings_panel_mut() {
                    panel.on_commit_failed(&err);
                }
            }
        }
    }

    /// The watched directory is gone: stop the watch for the process, say
    /// so, and return the live keys to the defaults. Returns `true` when the windows
    /// need a redraw; `false` in plain mode and when already stopped.
    pub fn on_settings_dir_lost(&mut self) -> bool {
        let Some(live) = self.live_settings.as_mut() else {
            return false;
        };
        if live.notices.watch == Some(WatchCondition::Stopped) {
            return false;
        }
        live.watcher = None;
        live.notices.watch = Some(WatchCondition::Stopped);
        // Q5: with the directory gone the live keys return to the defaults,
        // as they do for a deleted file.
        live.file_present = false;
        live.notices.elevated_count = 0;
        live.notices.writable_by_others = WritableByOthers::default();
        live.notices.theme_notice = None;
        let default_theme = ouro_theme::moinstech();
        live.theme_fingerprint = default_theme.fingerprint();
        self.overlay_palette = OverlayPalette::from_theme(&default_theme);
        let _ = self.runtime.apply_settings_update(OurioSettings::default());
        let _ = self.publish_notice();
        true
    }
}

#[cfg(test)]
#[path = "settings_live_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "settings_notice_tests.rs"]
mod notice_tests;

#[cfg(test)]
#[path = "settings_pipeline_tests.rs"]
mod pipeline_tests;

#[cfg(test)]
#[path = "settings_owner_tests.rs"]
mod owner_tests;

#[cfg(test)]
#[path = "settings_refusal_tests.rs"]
mod refusal_tests;
