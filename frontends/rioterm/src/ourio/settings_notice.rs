//! The settings banner: what is currently true about the settings file,
//! rendered as one line (OUR-037).
//!
//! The text is derived from the current state only, on every load and
//! reload. It is built in one function, [`NoticeState::text`], from static
//! strings, counts, schema key names and static error codes: never a setting
//! value, a path or file content.
//!
//! Rule. Conditions: the watch (unavailable at start, or stopped because the
//! directory was lost), a rejection (code, optional schema key), a removed
//! file, and the number N of elevated keys off their safe defaults. The
//! primary text is the first that applies in that order. When the watch is
//! primary and a rejection also stands, the rejection is appended in short
//! form. Whenever N is above zero and elevated keys are not the primary
//! text, the count is appended. A condition goes when it stops being true;
//! the watch condition never does for the process.

use ourio_host::ourio_settings_adapter::{
    elevated_keys_off_default, OurioSettings, SettingsError,
};

/// Longest banner line, in characters. The longest primary text (a rejection
/// naming the longest schema key and code) plus the elevated count fits; only
/// the short rejection appended to a watch condition can be cut.
pub const NOTICE_MAX_CHARS: usize = 200;

const UNSAFE_PATH_CODE: &str = "settings_path_unsafe";
const ELEVATED_TAIL: &str = " elevated key(s) off safe defaults.";

/// Why live reload is not running. Never cleared for the process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WatchCondition {
    /// The directory watch could not be started.
    Unavailable {
        /// `true` when the `inotify` watch limit was the cause.
        watch_limit: bool,
    },
    /// The watched directory was removed or moved away.
    Stopped,
}

/// A refused settings file: a static error code and, for a validation
/// error, the schema key it is about. Never a value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rejection {
    /// Schema key of a validation error (a fixed name).
    pub key: Option<String>,
    /// Stable, value-free error code.
    pub code: String,
}

impl Rejection {
    /// The rejection a load error stands for.
    #[must_use]
    pub fn of(err: &SettingsError) -> Self {
        Self {
            key: err.key().map(str::to_owned),
            code: err.code().to_owned(),
        }
    }

    fn is_unsafe_path(&self) -> bool {
        self.code == UNSAFE_PATH_CODE
    }

    /// `<key> <code>`, or the code alone.
    fn key_and_code(&self) -> String {
        self.key
            .as_deref()
            .map_or_else(|| self.code.clone(), |key| format!("{key} {}", self.code))
    }
}

/// Everything that is currently true about the settings file and worth
/// telling the user.
///
/// A dismissal flag or an expiry time for the banner (an open owner question)
/// belongs here as one field, checked at the top of [`NoticeState::text`].
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct NoticeState {
    /// Live reload is not running.
    pub(crate) watch: Option<WatchCondition>,
    /// The last load or reload was refused; cleared by the next successful one.
    pub(crate) rejection: Option<Rejection>,
    /// The built-in defaults are in force because no file has loaded
    /// successfully since start (refused, or absent).
    pub(crate) defaults_in_force: bool,
    /// The file existed and was deleted while running, and is still absent.
    pub(crate) file_removed: bool,
    /// Elevated keys whose in-memory value is off its safe default now.
    pub(crate) elevated_count: usize,
}

impl NoticeState {
    /// The state right after the start-up load: `rejection` is what that
    /// load refused, `file_present` whether it found the file, `settings`
    /// what is in force.
    #[must_use]
    pub fn at_startup(
        rejection: Option<Rejection>,
        file_present: bool,
        settings: Option<&OurioSettings>,
    ) -> Self {
        Self {
            defaults_in_force: rejection.is_some() || !file_present,
            rejection,
            elevated_count: settings
                .map_or(0, |settings| elevated_keys_off_default(settings).len()),
            ..Self::default()
        }
    }

    /// Records a refused reload.
    pub(crate) fn reject(&mut self, err: &SettingsError) {
        self.rejection = Some(Rejection::of(err));
    }

    /// Records a successful load: the rejection ends, the loaded settings are
    /// in force, and the removed-file state follows the present-to-absent
    /// transition only.
    pub(crate) fn loaded(
        &mut self,
        was_present: bool,
        is_present: bool,
        elevated_count: usize,
    ) {
        self.rejection = None;
        // Only a load that found and accepted a file ends the defaults.
        self.defaults_in_force &= !is_present;
        if is_present {
            self.file_removed = false;
        } else if was_present {
            self.file_removed = true;
        }
        self.elevated_count = elevated_count;
    }

    fn watch_text(watch: WatchCondition) -> &'static str {
        match watch {
            WatchCondition::Unavailable { watch_limit: true } => {
                "Live settings reload unavailable (watcher limit reached)"
            }
            WatchCondition::Unavailable { watch_limit: false } => {
                "Live settings reload unavailable (directory watch failed)"
            }
            WatchCondition::Stopped => {
                "Live settings reload stopped (config directory removed)"
            }
        }
    }

    fn rejection_text(&self, rejection: &Rejection) -> String {
        if rejection.is_unsafe_path() {
            "Refusing symlinked or non-regular Ourio settings path".to_owned()
        } else if self.defaults_in_force {
            format!(
                "Ourio settings file rejected: {} (using defaults)",
                rejection.key_and_code()
            )
        } else {
            format!(
                "Ourio settings reload rejected: {} (kept previous settings)",
                rejection.key_and_code()
            )
        }
    }

    /// The banner line, or `None` when nothing is true. The one place a
    /// notice becomes text.
    #[must_use]
    pub fn text(&self) -> Option<String> {
        let mut elevated_is_primary = false;
        let mut line = if let Some(watch) = self.watch {
            let mut line = Self::watch_text(watch).to_owned();
            if let Some(rejection) = &self.rejection {
                line.push_str("; last file rejected: ");
                line.push_str(&rejection.key_and_code());
            }
            line
        } else if let Some(rejection) = &self.rejection {
            self.rejection_text(rejection)
        } else if self.file_removed {
            "Ourio settings file removed; using defaults".to_owned()
        } else if self.elevated_count > 0 {
            elevated_is_primary = true;
            format!(
                "Ourio settings: {} elevated key(s) off safe defaults (names in the log)",
                self.elevated_count
            )
        } else {
            return None;
        };
        if self.elevated_count > 0 && !elevated_is_primary {
            line.push_str("; ");
            line.push_str(&self.elevated_count.to_string());
            line.push_str(ELEVATED_TAIL);
        } else {
            line.push('.');
        }
        Some(fit_notice(&line, NOTICE_MAX_CHARS))
    }
}

/// Shortens a banner line to `max_chars` characters with an ellipsis.
///
/// The appended elevated-key count is kept whole and the text before it is
/// cut from its end, so neither an over-long line nor a narrow window can
/// hide the count while the start of the primary text stays readable.
#[must_use]
pub fn fit_notice(line: &str, max_chars: usize) -> String {
    if line.chars().count() <= max_chars {
        return line.to_owned();
    }
    let (head, tail) = match line.rsplit_once("; ") {
        Some((head, tail)) if tail.ends_with(ELEVATED_TAIL) => (head, Some(tail)),
        _ => (line, None),
    };
    let tail_chars = tail.map_or(0, |tail| tail.chars().count() + 2);
    let keep = max_chars.saturating_sub(tail_chars + 1);
    let mut fitted: String = head.chars().take(keep).collect();
    fitted.push('…');
    if let Some(tail) = tail {
        fitted.push_str("; ");
        fitted.push_str(tail);
    }
    fitted
}

#[cfg(test)]
#[path = "settings_notice_unit_tests.rs"]
mod tests;
