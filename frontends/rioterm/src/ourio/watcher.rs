//! Directory watch on `$XDG_CONFIG_HOME/ourio` for live settings (OUR-037).
//!
//! One `inotify` watch per process on the directory (not the file, so atomic
//! rename saves and deletions are seen). Events are filtered on the watcher
//! thread: only `settings.toml`, `stack.toml` and a change of the directory's
//! own owner or mode wake the event loop, so an idle terminal has zero
//! wake-ups. The watch is started only when the Ourio stack is active.

use std::ffi::OsStr;
use std::path::Path;

use notify::event::{AccessKind, AccessMode, ModifyKind};
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use ourio_host::ourio_settings_adapter::{SETTINGS_FILE_NAME, STACK_FALLBACK_FILE_NAME};

use crate::ourio::theme_tokens::THEME_FILE_NAME;

/// What the watcher thread reports to the event loop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WatchSignal {
    /// `settings.toml` or `stack.toml` was created, written, renamed into
    /// place, removed or had its mode changed, or the mode of the directory
    /// changed.
    SettingsChanged,
    /// `theme.toml` in `$XDG_CONFIG_HOME/ourio` or `$XDG_CONFIG_HOME/ouro` was
    /// created, written, renamed into place, removed or had its mode changed.
    ThemeChanged,
    /// The watched directory itself was removed or moved away.
    DirectoryLost,
}

/// Keeps the directory watch alive; dropping it stops the watcher thread.
pub struct OurioSettingsWatcher {
    _watcher: RecommendedWatcher,
}

impl OurioSettingsWatcher {
    /// Start watching `dir` (non-recursive) and call `on_signal` on the
    /// watcher thread for every relevant event.
    ///
    /// Also watches sibling `$XDG_CONFIG_HOME/ouro` when it exists so edits to
    /// the shared `ouro/theme.toml` fallback live-reload too.
    ///
    /// # Errors
    ///
    /// Returns the `notify` error when the watch cannot be created (for
    /// example the `inotify` watch limit is reached or `dir` is missing).
    pub fn start(
        dir: &Path,
        on_signal: impl Fn(WatchSignal) + Send + 'static,
    ) -> notify::Result<Self> {
        let watched = dir.to_path_buf();
        let shared_ouro = dir.parent().map(|parent| parent.join("ouro"));
        let shared_for_cb = shared_ouro.clone();
        let mut watcher = notify::recommended_watcher(
            move |result: notify::Result<Event>| match result {
                Ok(event) => {
                    // No log line here: a burst of events must stay cheap.
                    if let Some(signal) =
                        classify_with_shared(&event, &watched, shared_for_cb.as_deref())
                    {
                        on_signal(signal);
                    }
                }
                Err(err) => tracing::error!(
                    component = "ourio-settings-watcher",
                    error_kind = error_label(&err),
                    "ourio_settings_watcher_failed"
                ),
            },
        )?;
        watcher.watch(dir, RecursiveMode::NonRecursive)?;
        if let Some(ouro_dir) = shared_ouro {
            if ouro_dir.is_dir() {
                let _ = watcher.watch(&ouro_dir, RecursiveMode::NonRecursive);
            }
        }
        Ok(Self { _watcher: watcher })
    }
}

/// A fixed label for a watcher error: the error text can contain a path.
pub(crate) fn error_label(err: &notify::Error) -> &'static str {
    match err.kind {
        notify::ErrorKind::MaxFilesWatch => "watch_limit",
        notify::ErrorKind::PathNotFound => "path_not_found",
        notify::ErrorKind::WatchNotFound => "watch_not_found",
        notify::ErrorKind::InvalidConfig(_) => "invalid_config",
        notify::ErrorKind::Io(_) => "io",
        notify::ErrorKind::Generic(_) => "other",
    }
}

/// Decide whether a file-system event concerns the settings file, theme file,
/// or the watched directory itself. Everything else is dropped on the watcher
/// thread.
#[cfg(test)]
pub(crate) fn classify(event: &Event, dir: &Path) -> Option<WatchSignal> {
    classify_with_shared(event, dir, None)
}

/// Like [`classify`], also matching `theme.toml` inside `shared_ouro_dir`.
pub(crate) fn classify_with_shared(
    event: &Event,
    dir: &Path,
    shared_ouro_dir: Option<&Path>,
) -> Option<WatchSignal> {
    if event.need_rescan() {
        // The kernel queue overflowed and events were dropped: the settings
        // file may have changed without an event of its own.
        return Some(WatchSignal::SettingsChanged);
    }
    let is_write = matches!(
        event.kind,
        EventKind::Create(_)
            | EventKind::Modify(_)
            | EventKind::Remove(_)
            | EventKind::Access(AccessKind::Close(AccessMode::Write))
    );
    if !is_write {
        return None;
    }
    // `stack.toml` is read on every load too (its mode, owner and content).
    let is_settings_file = |path: &std::path::PathBuf| {
        path.parent() == Some(dir)
            && [SETTINGS_FILE_NAME, STACK_FALLBACK_FILE_NAME]
                .iter()
                .any(|name| path.file_name() == Some(OsStr::new(name)))
    };
    if event.paths.iter().any(is_settings_file) {
        return Some(WatchSignal::SettingsChanged);
    }
    let is_theme_file = |path: &std::path::PathBuf| {
        let in_watched = path.parent() == Some(dir)
            || shared_ouro_dir.is_some_and(|ouro| path.parent() == Some(ouro));
        in_watched && path.file_name() == Some(OsStr::new(THEME_FILE_NAME))
    };
    if event.paths.iter().any(is_theme_file) {
        return Some(WatchSignal::ThemeChanged);
    }
    let dir_gone = matches!(
        event.kind,
        EventKind::Remove(_) | EventKind::Modify(ModifyKind::Name(_))
    );
    if dir_gone && event.paths.iter().any(|path| path == dir) {
        return Some(WatchSignal::DirectoryLost);
    }
    // The owner or mode of the directory itself changed: the guard may now
    // refuse it, or accept it again.
    let dir_metadata = matches!(event.kind, EventKind::Modify(ModifyKind::Metadata(_)));
    if dir_metadata && event.paths.iter().any(|path| path == dir) {
        return Some(WatchSignal::SettingsChanged);
    }
    None
}

#[cfg(test)]
#[path = "watcher_tests.rs"]
mod tests;
