//! Read side of the Ourio settings file: guarded load, layering and reload.
//!
//! [`SettingsStore`] reads `settings.toml` (and `stack.toml` as the fallback
//! for `terminal.ourio.stack.mode`) from the Ourio configuration directory.
//! It never takes a lock, never writes, and never creates, rewrites or deletes
//! a file.

use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::error::{SettingsError, ValidationDiagnostic};
use crate::explain::{ConfigLayer, LayerKind, resolve_layers};
use crate::extract::setting_values_equal;
use crate::fs_guard::{GuardedRead, read_guarded};
use crate::model::{
    OurioNamespacePatch, OurioSettings, OurioSettingsPatch, StackMode,
    StackSettingsPatch, TerminalNamespacePatch,
};
use crate::preview::{SettingChange, diff_settings};
use crate::schema::{ApplyScope, SecurityImpact};
use crate::validate::validate;

/// File name of the primary settings file inside the configuration directory.
///
/// # Examples
///
/// ```
/// use ourio_settings_adapter::{SETTINGS_FILE_NAME, SettingsStore};
///
/// let store = SettingsStore::new("/tmp/xdg/ourio");
/// assert!(store.path().ends_with(SETTINGS_FILE_NAME));
/// ```
pub const SETTINGS_FILE_NAME: &str = "settings.toml";
/// File name of the stack file that supplies `stack.mode` when the settings
/// file does not set it. It is only ever read.
///
/// # Examples
///
/// ```
/// use ourio_settings_adapter::{STACK_FALLBACK_FILE_NAME, SettingsStore};
///
/// let store = SettingsStore::new("/tmp/xdg/ourio");
/// assert!(store.stack_fallback_path().ends_with(STACK_FALLBACK_FILE_NAME));
/// ```
pub const STACK_FALLBACK_FILE_NAME: &str = "stack.toml";
/// Largest accepted settings file (256 KiB); a larger file is rejected unparsed.
///
/// # Examples
///
/// ```
/// use ourio_settings_adapter::MAX_SETTINGS_FILE_BYTES;
///
/// assert_eq!(MAX_SETTINGS_FILE_BYTES, 262_144);
/// ```
pub const MAX_SETTINGS_FILE_BYTES: u64 = 256 * 1024;

/// Returns `true` when `key` is forbidden from plaintext settings file storage
/// (for example `terminal.ourio.atuin.sync_token`, E615).
///
/// # Examples
///
/// ```
/// use ourio_settings_adapter::is_forbidden_file_setting;
///
/// assert!(is_forbidden_file_setting("terminal.ourio.atuin.sync_token"));
/// assert!(!is_forbidden_file_setting("terminal.ourio.ui.overview_grid"));
/// ```
#[must_use]
pub fn is_forbidden_file_setting(key: &str) -> bool {
    key == FORBIDDEN_FILE_SETTING
}

pub(crate) const FORBIDDEN_FILE_SETTING: &str = "terminal.ourio.atuin.sync_token";
const SYNC_TOKEN_FIELD: &str = "sync_token";

/// Result of a successful [`SettingsStore::load`] or [`SettingsStore::reload`].
///
/// # Examples
///
/// ```
/// use ourio_settings_adapter::{OurioSettings, ReloadOutcome, SettingsStore};
///
/// let mut previous = OurioSettings::default();
/// previous.terminal.ourio.zellij.default_layout = "dev".to_owned();
/// let outcome: ReloadOutcome = SettingsStore::new("/nonexistent/ourio-doc-example")
///     .reload(&previous)
///     .expect("missing files are not an error");
/// assert!(!outcome.file_present);
/// assert_eq!(outcome.changed.len(), 1);
/// assert_eq!(
///     outcome.restart_required_keys,
///     vec!["terminal.ourio.zellij.default_layout".to_owned()]
/// );
/// assert!(outcome.elevated_off_default_keys.is_empty());
/// assert!(!outcome.writable_by_others.any());
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReloadOutcome {
    /// The validated effective settings.
    pub settings: OurioSettings,
    /// Keys whose value differs from the previous settings, sorted by key
    /// (sensitive values redacted).
    pub changed: Vec<SettingChange>,
    /// Non-blocking warnings and security notices.
    pub diagnostics: Vec<ValidationDiagnostic>,
    /// Changed keys that only take effect in a new window or session.
    pub restart_required_keys: Vec<String>,
    /// Changed keys with an elevated security impact whose new value is not
    /// the safe default (key names only).
    pub elevated_off_default_keys: Vec<String>,
    /// `false` when `settings.toml` does not exist (defaults are in force).
    pub file_present: bool,
    /// Which of the two files are group- or world-writable: such a file is
    /// accepted and a warning is logged.
    pub writable_by_others: WritableByOthers,
}

/// Which settings files are writable by their group or by everyone.
///
/// # Examples
///
/// ```
/// use ourio_settings_adapter::WritableByOthers;
///
/// assert!(!WritableByOthers::default().any());
/// let stack_only = WritableByOthers { settings: false, stack: true };
/// assert!(stack_only.any());
/// ```
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct WritableByOthers {
    /// `settings.toml` is writable by others.
    pub settings: bool,
    /// `stack.toml` is writable by others.
    pub stack: bool,
}

impl WritableByOthers {
    /// `true` when either file is writable by others.
    #[must_use]
    pub const fn any(self) -> bool {
        self.settings || self.stack
    }
}

/// Reader for the Ourio settings file and its `stack.toml` fallback.
///
/// # Examples
///
/// ```
/// use ourio_settings_adapter::{OurioSettings, SettingsStore};
///
/// // A directory that does not exist yields the built-in defaults.
/// let store = SettingsStore::new("/nonexistent/ourio-doc-example");
/// let loaded = store.load().expect("missing files are not an error");
/// assert_eq!(loaded.settings, OurioSettings::default());
/// assert!(!loaded.file_present);
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingsStore {
    config_dir: PathBuf,
    path: PathBuf,
    stack_fallback_path: PathBuf,
}

impl SettingsStore {
    /// Creates a store for the Ourio configuration directory
    /// (`$XDG_CONFIG_HOME/ourio`). Nothing is read or created.
    ///
    /// # Examples
    ///
    /// ```
    /// use std::path::Path;
    /// use ourio_settings_adapter::SettingsStore;
    ///
    /// let store = SettingsStore::new("/tmp/xdg/ourio");
    /// assert_eq!(store.path(), Path::new("/tmp/xdg/ourio/settings.toml"));
    /// assert_eq!(store.stack_fallback_path(), Path::new("/tmp/xdg/ourio/stack.toml"));
    /// ```
    #[must_use]
    pub fn new(config_dir: impl Into<PathBuf>) -> Self {
        let config_dir = config_dir.into();
        Self {
            path: config_dir.join(SETTINGS_FILE_NAME),
            stack_fallback_path: config_dir.join(STACK_FALLBACK_FILE_NAME),
            config_dir,
        }
    }

    /// The watched configuration directory.
    ///
    /// # Examples
    ///
    /// ```
    /// use std::path::Path;
    /// use ourio_settings_adapter::SettingsStore;
    ///
    /// assert_eq!(SettingsStore::new("/tmp/x").config_dir(), Path::new("/tmp/x"));
    /// ```
    #[must_use]
    pub fn config_dir(&self) -> &Path {
        &self.config_dir
    }

    /// Path of `settings.toml`.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_settings_adapter::SettingsStore;
    ///
    /// assert!(SettingsStore::new("/tmp/x").path().ends_with("settings.toml"));
    /// ```
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Path of the read-only `stack.toml` fallback.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_settings_adapter::SettingsStore;
    ///
    /// assert!(SettingsStore::new("/tmp/x").stack_fallback_path().ends_with("stack.toml"));
    /// ```
    #[must_use]
    pub fn stack_fallback_path(&self) -> &Path {
        &self.stack_fallback_path
    }

    /// Reads the configuration layers, lowest precedence first.
    ///
    /// `settings.toml` becomes the [`LayerKind::User`] layer. `stack.toml`
    /// contributes a [`LayerKind::User`] layer for `stack.mode` only when
    /// `settings.toml` does not set that key, so there is at most one user
    /// layer per key. `cli_override` is appended last. No lock is taken.
    ///
    /// # Errors
    ///
    /// - [`SettingsError::UnsafePath`] when the directory, `settings.toml` or
    ///   `stack.toml` is a symlink or not a regular file;
    /// - [`SettingsError::OwnerOrMode`] when one of them is owned by another
    ///   user, or when the directory is group- or world-writable;
    /// - [`SettingsError::TooLarge`], [`SettingsError::InvalidUtf8`],
    ///   [`SettingsError::Io`] or [`SettingsError::FileParse`] for an
    ///   unreadable or malformed `settings.toml`;
    /// - [`SettingsError::Validation`] with code
    ///   `atuin_sync_token_file_forbidden` when `settings.toml` contains
    ///   `atuin.sync_token` in any form (E615).
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_settings_adapter::SettingsStore;
    ///
    /// let layers = SettingsStore::new("/nonexistent/ourio-doc-example")
    ///     .load_layers(None)
    ///     .expect("missing files are not an error");
    /// assert!(layers.is_empty());
    /// ```
    pub fn load_layers(
        &self,
        cli_override: Option<ConfigLayer>,
    ) -> Result<Vec<ConfigLayer>, SettingsError> {
        Ok(self.read_layers(cli_override)?.layers)
    }

    /// Reads only the `stack.toml` fallback layer, for a start-up that had to
    /// refuse `settings.toml`.
    ///
    /// A missing, unreadable or malformed `stack.toml` yields `Ok(None)`.
    ///
    /// # Errors
    ///
    /// Returns [`SettingsError::UnsafePath`] when the directory or
    /// `stack.toml` is a symlink or not a regular file, and
    /// [`SettingsError::OwnerOrMode`] when one of them is owned by another
    /// user or the directory is group- or world-writable.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_settings_adapter::SettingsStore;
    ///
    /// let layer = SettingsStore::new("/nonexistent/ourio-doc-example")
    ///     .stack_fallback_layer()
    ///     .expect("missing file is not an error");
    /// assert!(layer.is_none());
    /// ```
    pub fn stack_fallback_layer(&self) -> Result<Option<ConfigLayer>, SettingsError> {
        Ok(self.read_stack_fallback()?.0)
    }

    /// The `stack.toml` layer and whether that file is writable by others.
    pub(crate) fn read_stack_fallback(
        &self,
    ) -> Result<(Option<ConfigLayer>, bool), SettingsError> {
        let (content, writable) = match read_guarded(
            &self.config_dir,
            STACK_FALLBACK_FILE_NAME,
            MAX_SETTINGS_FILE_BYTES,
        ) {
            Ok(GuardedRead::Missing) => return Ok((None, false)),
            Ok(GuardedRead::Content {
                text,
                writable_by_others,
            }) => (
                text,
                warn_if_writable_by_others(STACK_FALLBACK_FILE_NAME, writable_by_others),
            ),
            Err(err) if err.is_unsafe_path() => return Err(err),
            Err(err) => {
                tracing::warn!(
                    component = "settings-store",
                    file = STACK_FALLBACK_FILE_NAME,
                    error_code = err.code(),
                    "ourio_settings_stack_fallback_ignored"
                );
                return Ok((None, false));
            }
        };
        let Ok(parsed) = toml::from_str::<StackFile>(&content) else {
            tracing::warn!(
                component = "settings-store",
                file = STACK_FALLBACK_FILE_NAME,
                error_code = "settings_parse",
                "ourio_settings_stack_fallback_ignored"
            );
            return Ok((None, writable));
        };
        let mode = match parsed.stack.mode {
            StackFileMode::Default => StackMode::Default,
            StackFileMode::Plain => StackMode::Plain,
        };
        let layer = ConfigLayer::new(
            LayerKind::User,
            STACK_FALLBACK_FILE_NAME,
            stack_mode_patch(mode),
        );
        Ok((Some(layer), writable))
    }

    /// Loads and validates the effective settings.
    ///
    /// Equivalent to [`SettingsStore::reload`] against the built-in defaults,
    /// so [`ReloadOutcome::changed`] lists every key the files move away from
    /// its default.
    ///
    /// # Errors
    ///
    /// See [`SettingsStore::reload`].
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_settings_adapter::SettingsStore;
    ///
    /// let loaded = SettingsStore::new("/nonexistent/ourio-doc-example")
    ///     .load()
    ///     .expect("missing files are not an error");
    /// assert!(loaded.changed.is_empty());
    /// ```
    pub fn load(&self) -> Result<ReloadOutcome, SettingsError> {
        self.reload(&OurioSettings::default())
    }

    /// Reads, resolves and validates the settings again and reports what
    /// changed relative to `previous`.
    ///
    /// A missing `settings.toml` is not an error: the outcome then carries the
    /// defaults (plus the `stack.toml` fallback) and `file_present == false`.
    /// On any error the caller keeps `previous`.
    ///
    /// # Errors
    ///
    /// Everything [`SettingsStore::load_layers`] returns, plus
    /// [`SettingsError::Validation`] when the resolved settings break a
    /// validation rule.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_settings_adapter::{OurioSettings, SettingsStore};
    ///
    /// let mut previous = OurioSettings::default();
    /// previous.terminal.ourio.ui.sidebar_width_px = 400;
    /// let outcome = SettingsStore::new("/nonexistent/ourio-doc-example")
    ///     .reload(&previous)
    ///     .expect("missing files are not an error");
    /// assert_eq!(outcome.settings, OurioSettings::default());
    /// assert_eq!(outcome.changed.len(), 1);
    /// ```
    pub fn reload(
        &self,
        previous: &OurioSettings,
    ) -> Result<ReloadOutcome, SettingsError> {
        let span = tracing::debug_span!("ourio_settings_load_and_validate");
        let _entered = span.enter();

        let LayersRead {
            layers,
            file_present,
            writable_by_others,
        } = self.read_layers(None)?;
        let settings = resolve_layers(&layers);
        let diagnostics = validate(&settings)?;
        let changed = diff_settings(previous, &settings);
        let restart_required_keys: Vec<String> = changed
            .iter()
            .filter(|change| change.apply_scope != ApplyScope::Live)
            .map(|change| change.key.clone())
            .collect();

        let defaults = OurioSettings::default();
        let elevated_off_default_keys: Vec<String> = changed
            .iter()
            .filter(|change| {
                change.security_impact == SecurityImpact::Elevated
                    && !setting_values_equal(&defaults, &settings, &change.key)
            })
            .map(|change| change.key.clone())
            .collect();
        if !elevated_off_default_keys.is_empty() {
            // Key names only: a value never reaches the log.
            tracing::warn!(
                component = "settings-store",
                elevated_key_count = elevated_off_default_keys.len(),
                keys = %elevated_off_default_keys.join(","),
                "ourio_settings_elevated_keys_changed"
            );
        }

        tracing::debug!(
            component = "settings-store",
            changed_count = changed.len(),
            restart_key_count = restart_required_keys.len(),
            diagnostic_count = diagnostics.len(),
            file_present,
            "ourio_settings_resolved"
        );

        Ok(ReloadOutcome {
            settings,
            changed,
            diagnostics,
            restart_required_keys,
            elevated_off_default_keys,
            file_present,
            writable_by_others,
        })
    }

    fn read_layers(
        &self,
        cli_override: Option<ConfigLayer>,
    ) -> Result<LayersRead, SettingsError> {
        let mut writable_by_others = WritableByOthers::default();
        let user_patch = match read_guarded(
            &self.config_dir,
            SETTINGS_FILE_NAME,
            MAX_SETTINGS_FILE_BYTES,
        )? {
            GuardedRead::Missing => None,
            GuardedRead::Content {
                text,
                writable_by_others: writable,
            } => {
                writable_by_others.settings =
                    warn_if_writable_by_others(SETTINGS_FILE_NAME, writable);
                Some(parse_settings_file(&text)?)
            }
        };
        // Always read: a symlinked `stack.toml` is refused even when
        // `settings.toml` sets the mode itself.
        let (stack_layer, stack_writable) = self.read_stack_fallback()?;
        writable_by_others.stack = stack_writable;

        let file_present = user_patch.is_some();
        let settings_sets_mode = user_patch.as_ref().is_some_and(patch_sets_stack_mode);

        let mut layers = Vec::new();
        if let Some(layer) = stack_layer
            && !settings_sets_mode
        {
            layers.push(layer);
        }
        if let Some(patch) = user_patch {
            layers.push(ConfigLayer::new(LayerKind::User, SETTINGS_FILE_NAME, patch));
        }
        if let Some(layer) = cli_override {
            layers.push(layer);
        }
        Ok(LayersRead {
            layers,
            file_present,
            writable_by_others,
        })
    }
}

struct LayersRead {
    layers: Vec<ConfigLayer>,
    file_present: bool,
    writable_by_others: WritableByOthers,
}

/// Q1: a group- or world-writable file in an acceptable directory is read,
/// with a warning that names the file by its fixed name only (no path).
fn warn_if_writable_by_others(file: &'static str, writable: bool) -> bool {
    if writable {
        tracing::warn!(
            component = "settings-store",
            file,
            error_code = "settings_file_writable_by_others",
            "ourio_settings_file_writable_by_others"
        );
    }
    writable
}

#[derive(Deserialize)]
struct StackFile {
    #[serde(default)]
    stack: StackFileSection,
}

#[derive(Deserialize, Default)]
struct StackFileSection {
    #[serde(default)]
    mode: StackFileMode,
}

#[derive(Deserialize, Default, Clone, Copy)]
#[serde(rename_all = "lowercase")]
enum StackFileMode {
    #[default]
    Default,
    Plain,
}

fn stack_mode_patch(mode: StackMode) -> OurioSettingsPatch {
    OurioSettingsPatch {
        terminal: Some(TerminalNamespacePatch {
            ourio: Some(OurioNamespacePatch {
                stack: Some(StackSettingsPatch {
                    mode: Some(mode),
                    ..StackSettingsPatch::default()
                }),
                ..OurioNamespacePatch::default()
            }),
        }),
    }
}

pub(crate) fn patch_sets_stack_mode(patch: &OurioSettingsPatch) -> bool {
    patch
        .terminal
        .as_ref()
        .and_then(|terminal| terminal.ourio.as_ref())
        .and_then(|ourio| ourio.stack.as_ref())
        .is_some_and(|stack| stack.mode.is_some())
}

/// Parses `settings.toml` content (one parse for a valid file). Errors carry
/// a position only, never the parser message or the source line, because both
/// can echo a credential.
pub(crate) fn parse_settings_file(
    content: &str,
) -> Result<OurioSettingsPatch, SettingsError> {
    match toml::from_str::<OurioSettingsPatch>(content) {
        Ok(patch) if patch_touches_sync_token(&patch) => Err(sync_token_forbidden()),
        Ok(patch) => Ok(patch),
        // A file that names the credential key is reported as a credential
        // file, whatever else is wrong with it.
        Err(_) if names_sync_token(content) => Err(sync_token_forbidden()),
        Err(err) => Err(file_parse_error(content, &err)),
    }
}

/// E615: the whole file is rejected until the token is removed.
fn sync_token_forbidden() -> SettingsError {
    SettingsError::Validation(vec![ValidationDiagnostic::error(
        "atuin_sync_token_file_forbidden",
        FORBIDDEN_FILE_SETTING,
        "credentials cannot be stored in settings.toml; remove atuin.sync_token and use Secret Service / Bitwarden",
    )])
}

/// `true` unless the typed patch leaves `atuin.sync_token` unchanged (a value
/// and the `{ clear = true }` form both count).
fn patch_touches_sync_token(patch: &OurioSettingsPatch) -> bool {
    patch
        .terminal
        .as_ref()
        .and_then(|terminal| terminal.ourio.as_ref())
        .and_then(|ourio| ourio.atuin.as_ref())
        .is_some_and(|atuin| !atuin.sync_token.is_unchanged())
}

/// `true` when any table of the document, at any depth and inside any array,
/// has a key named `sync_token`. Only used for a file the typed parse refused.
fn names_sync_token(content: &str) -> bool {
    let Ok(root) = content.parse::<toml::Table>() else {
        return false;
    };
    let mut pending: Vec<&toml::Value> = root.values().collect();
    if root.contains_key(SYNC_TOKEN_FIELD) {
        return true;
    }
    while let Some(value) = pending.pop() {
        match value {
            toml::Value::Table(table) => {
                if table.contains_key(SYNC_TOKEN_FIELD) {
                    return true;
                }
                pending.extend(table.values());
            }
            toml::Value::Array(items) => pending.extend(items),
            _ => {}
        }
    }
    false
}

fn file_parse_error(content: &str, err: &toml::de::Error) -> SettingsError {
    let (line, column) = err.span().map_or((0, 0), |span| {
        let prefix = content.get(..span.start).unwrap_or(content);
        let line = prefix.matches('\n').count().saturating_add(1);
        let column = prefix
            .rsplit('\n')
            .next()
            .map_or(0, |tail| tail.chars().count())
            .saturating_add(1);
        (line, column)
    });
    SettingsError::FileParse { line, column }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{AtuinSettingsPatch, PatchField};

    fn atuin_patch(sync_token: PatchField<String>) -> OurioSettingsPatch {
        OurioSettingsPatch {
            terminal: Some(TerminalNamespacePatch {
                ourio: Some(OurioNamespacePatch {
                    atuin: Some(AtuinSettingsPatch {
                        sync_token,
                        ..AtuinSettingsPatch::default()
                    }),
                    ..OurioNamespacePatch::default()
                }),
            }),
        }
    }

    #[test]
    fn typed_patch_with_a_set_or_cleared_token_is_a_credential_patch() {
        assert!(patch_touches_sync_token(&atuin_patch(PatchField::Set(
            "t".to_owned()
        ))));
        assert!(patch_touches_sync_token(&atuin_patch(PatchField::Clear)));
        assert!(!patch_touches_sync_token(&atuin_patch(
            PatchField::Unchanged
        )));
        assert!(!patch_touches_sync_token(&OurioSettingsPatch::default()));
    }

    #[test]
    fn a_valid_file_is_checked_on_the_typed_patch_alone() {
        // The raw scan is only reached when the typed parse fails.
        let err = parse_settings_file("[terminal.ourio.atuin]\nsync_token = \"t\"\n")
            .expect_err("typed check");
        assert_eq!(err.code(), "atuin_sync_token_file_forbidden");
        let err = parse_settings_file(
            "[terminal.ourio.atuin]\nsync_token = { clear = true }\n",
        )
        .expect_err("clear form");
        assert_eq!(err.code(), "atuin_sync_token_file_forbidden");
    }

    #[test]
    fn raw_scan_finds_the_key_at_any_depth_and_inside_arrays() {
        assert!(names_sync_token("sync_token = 1\n"));
        assert!(names_sync_token("[a.b.c]\nsync_token = 1\n"));
        assert!(names_sync_token(
            "a = [ [ 1, { b = [ { sync_token = 1 } ] } ] ]\n"
        ));
        assert!(!names_sync_token("a = \"sync_token\"\n"));
        assert!(!names_sync_token(
            "[a]\nsync_tokens = 1\nb = [ { c = 1 } ]\n"
        ));
        assert!(!names_sync_token("not toml = = sync_token"));
    }

    #[test]
    fn deeply_nested_keys_are_refused_without_exhausting_the_stack() {
        // About 200 KiB of dotted key: one table nested 100 000 deep.
        let mut body = "a.".repeat(100_000);
        body.push_str("sync_token = 1\n");
        let err = parse_settings_file(&body).expect_err("not a settings file");
        assert!(
            matches!(
                err.code(),
                "settings_parse" | "atuin_sync_token_file_forbidden"
            ),
            "{err:?}"
        );
    }
}
