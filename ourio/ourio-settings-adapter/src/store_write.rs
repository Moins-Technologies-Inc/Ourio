//! Comment-preserving atomic write API for [`SettingsStore`] (OUR-037 Slice B).
//!
//! Uses `toml_edit::DocumentMut` to mutate only target keys in place while
//! preserving user comments, blank lines, and ordering. Enforces `OD-S5 A`
//! confirmation gating on both `set` and layered `unset`, and always refuses
//! `terminal.ourio.atuin.sync_token` with [`SettingsError::CredentialStorageForbidden`].

use std::path::Path;

use crate::error::{DiagnosticSeverity, SettingsError, ValidationDiagnostic};
use crate::explain::{ConfigLayer, LayerKind, resolve_layers};
use crate::extract::setting_values_equal;
use crate::fs_guard::{GuardedRead, read_guarded, read_guarded_single_file};
use crate::fs_write::WriterLock;
use crate::model::OurioSettings;
use crate::preview::{PreviewResult, diff_settings, render_redacted_toml};
use crate::schema::{SecurityImpact, descriptor_for};
use crate::store::{
    FORBIDDEN_FILE_SETTING, MAX_SETTINGS_FILE_BYTES, SETTINGS_FILE_NAME, SettingsStore,
    parse_settings_file, patch_sets_stack_mode,
};
use crate::validate::validate;
use crate::value_parse::parse_cli_value;

/// Single edit operation applied atomically by [`SettingsStore::apply_batch`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SettingEditOp {
    /// Set `key` to the typed value parsed from `raw_value`.
    Set {
        /// Canonical setting key path.
        key: String,
        /// Raw CLI or panel input string.
        raw_value: String,
    },
    /// Remove `key` from `settings.toml` so lower layers or built-in defaults apply.
    Unset {
        /// Canonical setting key path.
        key: String,
    },
}

/// Outcome of a validated write or `--dry-run` operation on [`SettingsStore`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WriteOutcome {
    /// Diff preview and diagnostics for the edit.
    pub preview: PreviewResult,
    /// `true` when `settings.toml` was atomically written; `false` on dry run.
    pub wrote: bool,
}

enum PreparedOp {
    Set {
        section: String,
        field: String,
        item: toml_edit::Item,
    },
    Unset {
        section: String,
        field: String,
    },
}

impl SettingsStore {
    /// Sets a single key in `settings.toml`, preserving comments and formatting.
    ///
    /// # Errors
    ///
    /// Returns [`SettingsError::UnknownKey`], [`SettingsError::CredentialStorageForbidden`],
    /// [`SettingsError::InvalidValue`], [`SettingsError::Validation`],
    /// [`SettingsError::ElevatedConfirmationRequired`], or guarded I/O errors.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_settings_adapter::SettingsStore;
    ///
    /// let store = SettingsStore::new("/nonexistent/ourio-doc-dry-run");
    /// let out = store
    ///     .set_key("terminal.ourio.ui.sidebar_width_px", "300", false, true)
    ///     .expect("dry run succeeds without touching disk");
    /// assert!(!out.wrote);
    /// assert_eq!(out.preview.changes.len(), 1);
    /// ```
    pub fn set_key(
        &self,
        key: &str,
        raw_value: &str,
        confirm_elevated: bool,
        dry_run: bool,
    ) -> Result<WriteOutcome, SettingsError> {
        let op = SettingEditOp::Set {
            key: key.to_owned(),
            raw_value: raw_value.to_owned(),
        };
        self.apply_batch(&[op], confirm_elevated, dry_run)
    }

    /// Removes a single key from `settings.toml`, preserving comments and formatting.
    ///
    /// # Errors
    ///
    /// Returns [`SettingsError::UnknownKey`], [`SettingsError::CredentialStorageForbidden`],
    /// [`SettingsError::Validation`], [`SettingsError::ElevatedConfirmationRequired`],
    /// or guarded I/O errors.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_settings_adapter::SettingsStore;
    ///
    /// let store = SettingsStore::new("/nonexistent/ourio-doc-dry-run");
    /// let out = store
    ///     .unset_key("terminal.ourio.ui.sidebar_width_px", false, true)
    ///     .expect("dry run unset succeeds");
    /// assert!(!out.wrote);
    /// ```
    pub fn unset_key(
        &self,
        key: &str,
        confirm_elevated: bool,
        dry_run: bool,
    ) -> Result<WriteOutcome, SettingsError> {
        let op = SettingEditOp::Unset {
            key: key.to_owned(),
        };
        self.apply_batch(&[op], confirm_elevated, dry_run)
    }

    /// Applies one or more edits atomically under the writer lock.
    ///
    /// When `dry_run` is `true`, no directory, lockfile, or settings file is
    /// created or modified.
    ///
    /// # Errors
    ///
    /// Returns an error if any op is invalid, forbidden, unconfirmed elevated,
    /// or fails guarded I/O.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_settings_adapter::{SettingEditOp, SettingsStore};
    ///
    /// let store = SettingsStore::new("/nonexistent/ourio-doc-dry-run");
    /// let out = store
    ///     .apply_batch(
    ///         &[SettingEditOp::Set {
    ///             key: "terminal.ourio.ui.overview_grid".to_owned(),
    ///             raw_value: "false".to_owned(),
    ///         }],
    ///         false,
    ///         true,
    ///     )
    ///     .expect("dry run batch");
    /// assert!(!out.wrote);
    /// ```
    pub fn apply_batch(
        &self,
        ops: &[SettingEditOp],
        confirm_elevated: bool,
        dry_run: bool,
    ) -> Result<WriteOutcome, SettingsError> {
        let span = tracing::debug_span!("ourio_settings_atomic_write");
        let _entered = span.enter();

        let prepared = prepare_ops(ops)?;

        let lock = if dry_run {
            None
        } else {
            Some(WriterLock::acquire(self.config_dir())?)
        };

        let current_read = match &lock {
            Some(writer) => {
                writer.read_target(SETTINGS_FILE_NAME, MAX_SETTINGS_FILE_BYTES)?
            }
            None => read_guarded(
                self.config_dir(),
                SETTINGS_FILE_NAME,
                MAX_SETTINGS_FILE_BYTES,
            )?,
        };
        let current_text = match current_read {
            GuardedRead::Missing => String::new(),
            GuardedRead::Content { text, .. } => text,
        };

        let (stack_layer, _) = self.read_stack_fallback()?;
        let base_layers: Vec<ConfigLayer> = stack_layer.into_iter().collect();

        let (candidate_text, preview) =
            compute_batch_edit(&current_text, &base_layers, &prepared, confirm_elevated)?;

        if let Some(writer) = lock {
            writer.write_atomic(SETTINGS_FILE_NAME, candidate_text.as_bytes())?;
            tracing::info!(
                component = "settings-store",
                changed_count = preview.changes.len(),
                diagnostic_count = preview.diagnostics.len(),
                "ourio_settings_written"
            );
            Ok(WriteOutcome {
                preview,
                wrote: true,
            })
        } else {
            Ok(WriteOutcome {
                preview,
                wrote: false,
            })
        }
    }

    /// Validates an explicit settings TOML file opened with `O_NOFOLLOW` and the
    /// 256 KiB size cap.
    ///
    /// # Errors
    ///
    /// Returns [`SettingsError::UnsafePath`], [`SettingsError::TooLarge`],
    /// [`SettingsError::InvalidUtf8`], [`SettingsError::Io`],
    /// [`SettingsError::FileParse`], or [`SettingsError::Validation`].
    ///
    /// # Examples
    ///
    /// ```
    /// use std::path::Path;
    /// use ourio_settings_adapter::SettingsStore;
    ///
    /// assert!(SettingsStore::validate_file(Path::new("/nonexistent/ourio-file.toml")).is_err());
    /// ```
    pub fn validate_file(
        path: &Path,
    ) -> Result<Vec<ValidationDiagnostic>, SettingsError> {
        let text = match read_guarded_single_file(path, MAX_SETTINGS_FILE_BYTES)? {
            GuardedRead::Missing => {
                return Err(SettingsError::Io(std::io::ErrorKind::NotFound));
            }
            GuardedRead::Content { text, .. } => text,
        };
        let patch = parse_settings_file(&text)?;
        let settings = resolve_layers(&[ConfigLayer::new(
            LayerKind::User,
            SETTINGS_FILE_NAME,
            patch,
        )]);
        validate(&settings)
    }
}

fn prepare_ops(ops: &[SettingEditOp]) -> Result<Vec<PreparedOp>, SettingsError> {
    let mut prepared = Vec::with_capacity(ops.len());
    for op in ops {
        match op {
            SettingEditOp::Set { key, raw_value } => {
                if key == FORBIDDEN_FILE_SETTING {
                    return Err(SettingsError::CredentialStorageForbidden);
                }
                let (section, field) = split_canonical_key(key)?;
                let item = parse_cli_value(key, raw_value)?;
                prepared.push(PreparedOp::Set {
                    section,
                    field,
                    item,
                });
            }
            SettingEditOp::Unset { key } => {
                if key == FORBIDDEN_FILE_SETTING {
                    return Err(SettingsError::CredentialStorageForbidden);
                }
                let (section, field) = split_canonical_key(key)?;
                prepared.push(PreparedOp::Unset { section, field });
            }
        }
    }
    Ok(prepared)
}

fn split_canonical_key(key: &str) -> Result<(String, String), SettingsError> {
    if descriptor_for(key).is_none() {
        return Err(SettingsError::UnknownKey(key.to_owned()));
    }
    let Some(rest) = key.strip_prefix("terminal.ourio.") else {
        return Err(SettingsError::UnknownKey(key.to_owned()));
    };
    let Some((section, field)) = rest.split_once('.') else {
        return Err(SettingsError::UnknownKey(key.to_owned()));
    };
    Ok((section.to_owned(), field.to_owned()))
}

fn compute_batch_edit(
    current_text: &str,
    lower_layers: &[ConfigLayer],
    ops: &[PreparedOp],
    confirm_elevated: bool,
) -> Result<(String, PreviewResult), SettingsError> {
    let before_patch = if current_text.is_empty() {
        None
    } else {
        Some(parse_settings_file(current_text)?)
    };
    let before = resolve_with_user_patch(lower_layers, before_patch);
    let before_diagnostics = validate(&before).unwrap_or_default();

    let mut doc = current_text
        .parse::<toml_edit::DocumentMut>()
        .map_err(|_| SettingsError::FileParse { line: 0, column: 0 })?;

    for op in ops {
        match op {
            PreparedOp::Set {
                section,
                field,
                item,
            } => apply_set_in_doc(&mut doc, section, field, item.clone()),
            PreparedOp::Unset { section, field } => {
                apply_unset_in_doc(&mut doc, section, field);
            }
        }
    }

    let candidate_text = doc.to_string();
    if u64::try_from(candidate_text.len()).unwrap_or(u64::MAX) > MAX_SETTINGS_FILE_BYTES {
        return Err(SettingsError::TooLarge);
    }

    let candidate_patch = parse_settings_file(&candidate_text)?;
    let after = resolve_with_user_patch(lower_layers, Some(candidate_patch));
    let after_diagnostics = validate(&after)?;
    let changes = diff_settings(&before, &after);

    check_elevated_confirmation(
        &after,
        &changes,
        &before_diagnostics,
        &after_diagnostics,
        confirm_elevated,
    )?;

    let rendered_toml = render_redacted_toml(&after)?;
    Ok((
        candidate_text,
        PreviewResult {
            changes,
            diagnostics: after_diagnostics,
            rendered_toml,
        },
    ))
}

fn resolve_with_user_patch(
    lower_layers: &[ConfigLayer],
    user_patch: Option<crate::model::OurioSettingsPatch>,
) -> OurioSettings {
    let settings_sets_mode = user_patch.as_ref().is_some_and(patch_sets_stack_mode);
    let mut layers = Vec::with_capacity(lower_layers.len() + 1);
    for layer in lower_layers {
        if layer.kind == LayerKind::User && settings_sets_mode {
            continue;
        }
        layers.push(layer.clone());
    }
    if let Some(patch) = user_patch {
        layers.push(ConfigLayer::new(LayerKind::User, SETTINGS_FILE_NAME, patch));
    }
    resolve_layers(&layers)
}

/// In-memory preview of a batch of [`SettingEditOp`] applied to a baseline
/// [`OurioSettings`], including `OD-S5 A` elevation detection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InMemoryBatchPreview {
    /// Resulting effective settings after applying all ops.
    pub after: OurioSettings,
    /// Deterministically sorted effective changes.
    pub changes: Vec<crate::preview::SettingChange>,
    /// Elevated keys moved off their safe default by this batch.
    pub elevated_keys: Vec<String>,
    /// New `SecurityNotice` diagnostics introduced by this batch.
    pub new_security_notices: Vec<ValidationDiagnostic>,
}

/// Computes an in-memory validated preview of `ops` applied on top of `current`,
/// applying the exact same `OD-S5 A` elevation and `SecurityNotice` checks as
/// [`SettingsStore::apply_batch`] without touching disk.
///
/// # Errors
///
/// Returns [`SettingsError`] if any op is invalid, forbidden, or fails validation.
///
/// # Examples
///
/// ```
/// use ourio_settings_adapter::{OurioSettings, SettingEditOp, preview_in_memory_ops};
///
/// let current = OurioSettings::default();
/// let ops = vec![SettingEditOp::Set {
///     key: "terminal.ourio.zellij.osc52_read".to_owned(),
///     raw_value: "true".to_owned(),
/// }];
/// let res = preview_in_memory_ops(&current, &ops).expect("preview");
/// assert_eq!(res.elevated_keys, vec!["terminal.ourio.zellij.osc52_read"]);
/// ```
pub fn preview_in_memory_ops(
    current: &OurioSettings,
    ops: &[SettingEditOp],
) -> Result<InMemoryBatchPreview, SettingsError> {
    let prepared = prepare_ops(ops)?;
    let before_diagnostics = validate(current).unwrap_or_default();
    let baseline_toml = render_redacted_toml(current)?;
    let mut doc = baseline_toml
        .parse::<toml_edit::DocumentMut>()
        .map_err(|_| SettingsError::FileParse { line: 0, column: 0 })?;

    for op in &prepared {
        match op {
            PreparedOp::Set {
                section,
                field,
                item,
            } => apply_set_in_doc(&mut doc, section, field, item.clone()),
            PreparedOp::Unset { section, field } => {
                apply_unset_in_doc(&mut doc, section, field);
            }
        }
    }

    let candidate_text = doc.to_string();
    let candidate_patch = parse_settings_file(&candidate_text)?;
    let after = resolve_layers(&[ConfigLayer::new(
        LayerKind::User,
        SETTINGS_FILE_NAME,
        candidate_patch,
    )]);
    let after_diagnostics = validate(&after)?;
    let changes = diff_settings(current, &after);
    let (elevated_keys, new_security_notices) = collect_elevated_requirements(
        &after,
        &changes,
        &before_diagnostics,
        &after_diagnostics,
    );

    Ok(InMemoryBatchPreview {
        after,
        changes,
        elevated_keys,
        new_security_notices,
    })
}

fn collect_elevated_requirements(
    after: &OurioSettings,
    changes: &[crate::preview::SettingChange],
    before_diagnostics: &[ValidationDiagnostic],
    after_diagnostics: &[ValidationDiagnostic],
) -> (Vec<String>, Vec<ValidationDiagnostic>) {
    let defaults = OurioSettings::default();
    let elevated_keys: Vec<String> = changes
        .iter()
        .filter(|change| {
            change.security_impact == SecurityImpact::Elevated
                && !setting_values_equal(&defaults, after, &change.key)
        })
        .map(|change| change.key.clone())
        .collect();

    let new_notices: Vec<ValidationDiagnostic> = after_diagnostics
        .iter()
        .filter(|diag| {
            diag.severity == DiagnosticSeverity::SecurityNotice
                && !before_diagnostics.iter().any(|prev| {
                    prev.severity == DiagnosticSeverity::SecurityNotice
                        && prev.code == diag.code
                        && prev.key == diag.key
                })
        })
        .cloned()
        .collect();

    (elevated_keys, new_notices)
}

fn check_elevated_confirmation(
    after: &OurioSettings,
    changes: &[crate::preview::SettingChange],
    before_diagnostics: &[ValidationDiagnostic],
    after_diagnostics: &[ValidationDiagnostic],
    confirm_elevated: bool,
) -> Result<(), SettingsError> {
    let (elevated_keys, new_notices) = collect_elevated_requirements(
        after,
        changes,
        before_diagnostics,
        after_diagnostics,
    );

    if !confirm_elevated && (!elevated_keys.is_empty() || !new_notices.is_empty()) {
        return Err(SettingsError::ElevatedConfirmationRequired {
            keys: elevated_keys,
            notices: new_notices,
        });
    }
    Ok(())
}

fn apply_set_in_doc(
    doc: &mut toml_edit::DocumentMut,
    section: &str,
    field: &str,
    item: toml_edit::Item,
) {
    let Some((terminal_table, terminal_inline)) =
        ensure_table_like_mut(doc.as_table_mut(), false, "terminal", true)
    else {
        return;
    };
    let Some((ourio_table, ourio_inline)) =
        ensure_table_like_mut(terminal_table, terminal_inline, "ourio", true)
    else {
        return;
    };
    if let Some((sec_table, _)) =
        ensure_table_like_mut(ourio_table, ourio_inline, section, false)
    {
        sec_table.insert(field, item);
    }
}

fn ensure_table_like_mut<'a>(
    parent: &'a mut dyn toml_edit::TableLike,
    parent_is_inline: bool,
    key: &str,
    implicit: bool,
) -> Option<(&'a mut dyn toml_edit::TableLike, bool)> {
    if !parent.get(key).is_some_and(toml_edit::Item::is_table_like) {
        let child = if parent_is_inline {
            toml_edit::Item::Value(toml_edit::Value::InlineTable(
                toml_edit::InlineTable::new(),
            ))
        } else {
            let mut table = toml_edit::Table::new();
            table.set_implicit(implicit);
            toml_edit::Item::Table(table)
        };
        parent.insert(key, child);
    }
    let child_item = parent.get_mut(key)?;
    let child_is_inline = child_item.is_inline_table();
    child_item
        .as_table_like_mut()
        .map(|table| (table, child_is_inline))
}

fn apply_unset_in_doc(doc: &mut toml_edit::DocumentMut, section: &str, field: &str) {
    if let Some(terminal) = doc
        .get_mut("terminal")
        .and_then(toml_edit::Item::as_table_like_mut)
        && let Some(ourio) = terminal
            .get_mut("ourio")
            .and_then(toml_edit::Item::as_table_like_mut)
        && let Some(sec) = ourio
            .get_mut(section)
            .and_then(toml_edit::Item::as_table_like_mut)
    {
        sec.remove(field);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::parse_patch_toml;

    #[test]
    fn layered_unset_exposing_lower_elevated_setting_requires_confirmation() {
        // Suppose a System layer sets `osc52_read = true` and the User layer
        // safely overrode it to `false`. Unsetting it in User exposes `true`!
        let system_patch =
            parse_patch_toml("[terminal.ourio.zellij]\nosc52_read = true\n")
                .expect("system patch");
        let lower = vec![ConfigLayer::new(
            LayerKind::System,
            "system.toml",
            system_patch,
        )];
        let current_user = "[terminal.ourio.zellij]\nosc52_read = false\n";
        let ops = prepare_ops(&[SettingEditOp::Unset {
            key: "terminal.ourio.zellij.osc52_read".to_owned(),
        }])
        .expect("prepare");

        let err = compute_batch_edit(current_user, &lower, &ops, false)
            .expect_err("exposing elevated value via unset must require confirmation");
        assert!(
            matches!(err, SettingsError::ElevatedConfirmationRequired { .. }),
            "{err:?}"
        );

        let (_text, preview) = compute_batch_edit(current_user, &lower, &ops, true)
            .expect("confirmed layered unset succeeds");
        assert_eq!(preview.changes.len(), 1);
    }
}
