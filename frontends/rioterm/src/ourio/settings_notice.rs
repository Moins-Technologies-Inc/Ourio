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
//! A settings file that is writable by other users is the last primary text
//! and is never appended. A key press dismisses the line as it reads; it is
//! shown again when its text changes, on any refused save, or when a reload
//! newly moves an elevated key off its safe default.

use ourio_host::ourio_settings_adapter::{
    elevated_keys_off_default, OurioSettings, SettingsError, WritableByOthers,
};

/// Longest banner line, in characters. The longest primary text (a rejection
/// naming the longest schema key and code) plus the elevated count fits; only
/// the short rejection appended to a watch condition can be cut.
pub const NOTICE_MAX_CHARS: usize = 200;

const UNSAFE_PATH_CODE: &str = "settings_path_unsafe";
const OWNER_OR_MODE_CODE: &str = "settings_path_owner_or_mode";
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
/// [`NoticeState::text`] is the full line; [`NoticeState::visible_text`] is
/// what is shown once a key press has dismissed a line (Q4).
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
    /// Which of `settings.toml` and `stack.toml` are group- or
    /// world-writable (Q1).
    pub(crate) writable_by_others: WritableByOthers,
    /// Non-blocking notice when a local `theme.toml` was refused or invalid.
    pub(crate) theme_notice: Option<&'static str>,
    /// The line a key press dismissed; hidden until the text changes, a save
    /// is refused, or an elevated key newly moves off its safe default (Q4, P2).
    pub(crate) dismissed: Option<String>,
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

    /// Records a refused reload and clears any prior dismissal so a repeated
    /// refusal with the same error code and text is shown again.
    pub(crate) fn reject(&mut self, err: &SettingsError) {
        self.rejection = Some(Rejection::of(err));
        self.dismissed = None;
    }

    /// Clears any prior dismissal so the current line is shown again even if
    /// its rendered text did not change.
    pub(crate) fn clear_dismissal(&mut self) {
        self.dismissed = None;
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

    /// Q4: hides the line as it reads now. The conditions are untouched.
    /// Returns `true` when a visible line was hidden.
    pub(crate) fn dismiss(&mut self) -> bool {
        let Some(text) = self.text() else {
            return false;
        };
        if self.dismissed.as_deref() == Some(text.as_str()) {
            return false;
        }
        self.dismissed = Some(text);
        true
    }

    /// The line to show: [`Self::text`], unless that exact text was
    /// dismissed. A different text (a new condition, a changed count, another
    /// rejection) ends the dismissal.
    pub(crate) fn visible_text(&mut self) -> Option<String> {
        let text = self.text();
        if self.dismissed != text {
            self.dismissed = None;
        }
        if self.dismissed.is_some() {
            None
        } else {
            text
        }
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

    fn writable_text(writable: WritableByOthers) -> &'static str {
        match (writable.settings, writable.stack) {
            (true, true) => {
                "Ourio settings.toml and stack.toml are writable by other users"
            }
            (false, true) => "Ourio stack.toml is writable by other users",
            (true, false) | (false, false) => {
                "Ourio settings.toml is writable by other users"
            }
        }
    }

    fn rejection_text(&self, rejection: &Rejection) -> String {
        if rejection.is_unsafe_path() {
            "Refusing symlinked or non-regular Ourio settings path".to_owned()
        } else if rejection.code == OWNER_OR_MODE_CODE {
            "Refusing Ourio settings path: wrong owner, or directory writable by others"
                .to_owned()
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
        } else if self.writable_by_others.any() {
            Self::writable_text(self.writable_by_others).to_owned()
        } else {
            self.theme_notice?.to_owned()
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
