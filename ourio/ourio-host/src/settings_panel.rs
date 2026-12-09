//! Renderer-agnostic in-terminal live settings panel state machine (OUR-037 Slice C).
//!
//! Pure Rust state machine with zero `winit`, `sugarloaf`, or `iced` dependencies
//! (`OD-C2` / `E650`). Backed by [`ourio_settings_adapter::schema()`] (8 sections,
//! 52 keys) and [`OurioSettings`].
//!
//! # Examples
//!
//! ```
//! use ourio_host::settings_panel::{PanelInputMode, PanelKey, SettingsPanelState};
//! use ourio_settings_adapter::OurioSettings;
//!
//! let settings = OurioSettings::default();
//! let mut panel = SettingsPanelState::new(&settings);
//! panel.open(&settings);
//! assert!(panel.is_open());
//! assert_eq!(panel.mode(), PanelInputMode::Browse);
//! let _ = panel.handle_key(PanelKey::Escape);
//! assert!(!panel.is_open());
//! ```

use std::collections::BTreeMap;

use ourio_a11y_keymap::a11y::{
    SettingsDialogNode, SettingsItemNode, SettingsSectionTabNode,
};
use ourio_settings_adapter::{
    BREADCRUMB_STACK, OurioSettings, SecurityImpact, SettingDescriptor, SettingEditOp,
    SettingsError, ValueType, extract_setting_value, format_setting_value_text,
    is_forbidden_file_setting, preview_in_memory_ops, redact_personal_paths, schema,
    validate_raw_setting_value,
};

use crate::settings_panel_types::{
    EXTERNAL_RELOAD_DIRTY_BANNER, READ_ONLY_CREDENTIAL_MSG, build_setting_detail,
    format_panel_error, section_label_for_breadcrumb,
};
pub use crate::settings_panel_types::{
    ElevatedConfirmPrompt, PanelInputMode, PanelKey, PanelOutcome, PanelSettingDetail,
    SECTIONS, SectionTab, SettingsRowView,
};

/// Pure Rust state machine for the in-terminal live settings panel.
#[derive(Debug, Clone)]
pub struct SettingsPanelState {
    is_open: bool,
    mode: PanelInputMode,
    active_section: usize,
    selected_row: usize,
    scroll_offset: usize,
    filter_query: String,
    inline_buffer: String,
    inline_key: Option<String>,
    status_message: Option<String>,
    error_message: Option<String>,
    external_change_banner: Option<String>,
    baseline: OurioSettings,
    staged_ops: BTreeMap<String, SettingEditOp>,
    pending_confirm: Option<ElevatedConfirmPrompt>,
    descriptors: Vec<SettingDescriptor>,
}

impl SettingsPanelState {
    /// Create a closed panel state initialized with `baseline` and the full 52-key schema.
    #[must_use]
    pub fn new(baseline: &OurioSettings) -> Self {
        Self {
            is_open: false,
            mode: PanelInputMode::Browse,
            active_section: 0,
            selected_row: 0,
            scroll_offset: 0,
            filter_query: String::new(),
            inline_buffer: String::new(),
            inline_key: None,
            status_message: None,
            error_message: None,
            external_change_banner: None,
            baseline: baseline.clone(),
            staged_ops: BTreeMap::new(),
            pending_confirm: None,
            descriptors: schema().settings,
        }
    }

    /// Return `true` when the panel overlay is currently open.
    #[must_use]
    pub const fn is_open(&self) -> bool {
        self.is_open
    }

    /// Return the current modal input mode.
    #[must_use]
    pub const fn mode(&self) -> PanelInputMode {
        self.mode
    }

    /// Return the active section tab index (`0..8`).
    #[must_use]
    pub const fn active_section_index(&self) -> usize {
        self.active_section
    }

    /// Return the currently selected row index within [`Self::visible_rows`].
    #[must_use]
    pub const fn selected_row_index(&self) -> usize {
        self.selected_row
    }

    /// Return the current scroll offset for list rendering.
    #[must_use]
    pub const fn scroll_offset(&self) -> usize {
        self.scroll_offset
    }

    /// Return the current filter query text.
    #[must_use]
    pub fn filter_query(&self) -> &str {
        &self.filter_query
    }

    /// Return the active inline edit buffer text.
    #[must_use]
    pub fn inline_buffer(&self) -> &str {
        &self.inline_buffer
    }

    /// Return the canonical key currently being edited inline, if any.
    #[must_use]
    pub fn inline_key(&self) -> Option<&str> {
        self.inline_key.as_deref()
    }

    /// Return the non-error status message, if any.
    #[must_use]
    pub fn status_message(&self) -> Option<&str> {
        self.status_message.as_deref()
    }

    /// Return the redacted/sanitized inline or commit error message, if any.
    #[must_use]
    pub fn error_message(&self) -> Option<&str> {
        self.error_message.as_deref()
    }

    /// Return the non-blocking external-reload banner when dirty drafts were preserved (`OD-C1`).
    #[must_use]
    pub fn external_change_banner(&self) -> Option<&str> {
        self.external_change_banner.as_deref()
    }

    /// Return the staged edit map (`canonical_key -> SettingEditOp`).
    #[must_use]
    pub const fn staged_ops(&self) -> &BTreeMap<String, SettingEditOp> {
        &self.staged_ops
    }

    /// Return the pending elevated confirmation prompt, if in [`PanelInputMode::ConfirmElevated`].
    #[must_use]
    pub const fn pending_confirm(&self) -> Option<&ElevatedConfirmPrompt> {
        self.pending_confirm.as_ref()
    }

    /// Open the panel against a fresh `current` settings snapshot.
    pub fn open(&mut self, current: &OurioSettings) {
        self.is_open = true;
        self.mode = PanelInputMode::Browse;
        self.selected_row = 0;
        self.scroll_offset = 0;
        self.filter_query.clear();
        self.inline_buffer.clear();
        self.inline_key = None;
        self.status_message = None;
        self.error_message = None;
        self.external_change_banner = None;
        self.baseline = current.clone();
        self.staged_ops.clear();
        self.pending_confirm = None;
    }

    /// Close the panel and discard any unsaved local drafts.
    pub fn close(&mut self) {
        self.is_open = false;
        self.mode = PanelInputMode::Browse;
        self.inline_buffer.clear();
        self.inline_key = None;
        self.status_message = None;
        self.error_message = None;
        self.external_change_banner = None;
        self.staged_ops.clear();
        self.pending_confirm = None;
    }

    /// Toggle the panel open/closed; returns the new open state.
    pub fn toggle(&mut self, current: &OurioSettings) -> bool {
        if self.is_open {
            self.close();
            false
        } else {
            self.open(current);
            true
        }
    }

    /// Handle an external `settings.toml` reload (`OD-C1` / `E649`).
    ///
    /// When the panel is closed or has no staged edits, `baseline` refreshes
    /// silently. When local staged edits are present while open, drafts are
    /// preserved and a non-blocking banner is shown.
    pub fn on_external_reload(&mut self, next: &OurioSettings) {
        self.baseline = next.clone();
        if !self.is_open {
            self.external_change_banner = None;
            return;
        }
        if self.staged_ops.is_empty() {
            self.external_change_banner = None;
            self.clamp_selection();
        } else {
            self.external_change_banner = Some(EXTERNAL_RELOAD_DIRTY_BANNER.to_owned());
        }
    }

    /// Mark a panel commit as succeeded: clear staged edits, update baseline,
    /// and clear any stale error or external-change banner.
    pub fn on_commit_succeeded(&mut self, updated: &OurioSettings) {
        self.baseline = updated.clone();
        self.staged_ops.clear();
        self.pending_confirm = None;
        self.error_message = None;
        self.external_change_banner = None;
        self.mode = PanelInputMode::Browse;
        self.status_message = Some("Settings saved.".to_owned());
        self.clamp_selection();
    }

    /// Mark a panel commit as failed: preserve staged edits and display a
    /// redacted/sanitized error message (or open `ConfirmElevated` if disk state
    /// requires confirmation).
    pub fn on_commit_failed(&mut self, err: &SettingsError) {
        self.status_message = None;
        match err {
            SettingsError::ElevatedConfirmationRequired { keys, notices } => {
                self.pending_confirm = Some(ElevatedConfirmPrompt {
                    keys: keys.clone(),
                    notices: notices.clone(),
                });
                self.mode = PanelInputMode::ConfirmElevated;
                self.error_message = None;
            }
            _ => {
                self.mode = PanelInputMode::Browse;
                self.pending_confirm = None;
                self.error_message = Some(format_panel_error(err));
            }
        }
    }

    /// Adjust `scroll_offset` so `selected_row` stays visible in a viewport of `max_visible_rows`.
    pub fn ensure_selection_visible(&mut self, max_visible_rows: usize) {
        if max_visible_rows == 0 {
            self.scroll_offset = 0;
            return;
        }
        if self.selected_row < self.scroll_offset {
            self.scroll_offset = self.selected_row;
        } else if self.selected_row >= self.scroll_offset.saturating_add(max_visible_rows)
        {
            self.scroll_offset = self
                .selected_row
                .saturating_add(1)
                .saturating_sub(max_visible_rows);
        }
    }

    /// Build the ordered list of visible rows for the active section (or across all
    /// sections when `filter_query` is non-empty).
    #[must_use]
    pub fn visible_rows(&self) -> Vec<SettingsRowView> {
        let query = self.filter_query.trim().to_ascii_lowercase();
        let active_breadcrumb = SECTIONS
            .get(self.active_section)
            .map_or(BREADCRUMB_STACK, |s| s.breadcrumb);

        let mut rows = Vec::new();
        for desc in &self.descriptors {
            let matches = if query.is_empty() {
                desc.breadcrumb == active_breadcrumb
            } else {
                desc.key.to_ascii_lowercase().contains(&query)
                    || desc.description.to_ascii_lowercase().contains(&query)
                    || desc.breadcrumb.to_ascii_lowercase().contains(&query)
            };
            if !matches {
                continue;
            }
            let is_read_only = is_forbidden_file_setting(&desc.key);
            let is_dirty = self.staged_ops.contains_key(&desc.key);
            let display_value = self.effective_display_value(desc);
            let default_display = if desc.sensitive {
                "<redacted>".to_owned()
            } else {
                format_setting_value_text(&desc.default_value)
            };
            let short_key = desc
                .key
                .strip_prefix("terminal.ourio.")
                .unwrap_or(&desc.key)
                .to_owned();
            let section_label = section_label_for_breadcrumb(&desc.breadcrumb);
            let is_selected = rows.len() == self.selected_row;

            rows.push(SettingsRowView {
                key: desc.key.clone(),
                short_key,
                section_label,
                description: desc.description.clone(),
                display_value,
                default_display,
                apply_scope: desc.apply_scope,
                security_impact: desc.security_impact,
                is_sensitive: desc.sensitive,
                is_read_only,
                is_dirty,
                is_selected,
            });
        }
        rows
    }

    /// Return rich explanation metadata for the currently selected visible row,
    /// or `None` when the panel is closed or the current filter matches no settings.
    #[must_use]
    pub fn selected_detail(&self) -> Option<PanelSettingDetail> {
        if !self.is_open {
            return None;
        }
        let row = self.visible_rows().into_iter().nth(self.selected_row)?;
        let desc = self.descriptors.iter().find(|d| d.key == row.key)?;
        Some(build_setting_detail(
            desc,
            row.display_value,
            self.staged_ops.get(&desc.key),
        ))
    }

    /// Project the current panel state into an AccessKit [`SettingsDialogNode`]
    /// snapshot (returns `None` when closed).
    #[must_use]
    pub fn to_a11y_node(&self) -> Option<SettingsDialogNode> {
        if !self.is_open {
            return None;
        }
        let sections = SECTIONS
            .iter()
            .enumerate()
            .map(|(idx, tab)| SettingsSectionTabNode {
                index: idx,
                label: tab.label.to_owned(),
                is_selected: idx == self.active_section,
            })
            .collect();
        let items = self
            .visible_rows()
            .into_iter()
            .enumerate()
            .map(|(idx, row)| SettingsItemNode {
                id: idx as u64,
                key: row.key,
                description: row.description,
                value: row.display_value,
                is_sensitive: row.is_sensitive,
                is_read_only: row.is_read_only,
                is_dirty: row.is_dirty,
                is_elevated: row.security_impact == SecurityImpact::Elevated,
                is_selected: row.is_selected,
            })
            .collect();
        let confirm_prompt = self.pending_confirm.as_ref().map(|p| {
            format!(
                "Confirm elevated settings change ({} key(s), {} notice(s))",
                p.keys.len(),
                p.notices.len()
            )
        });
        let status_banner = self
            .error_message
            .clone()
            .or_else(|| self.external_change_banner.clone())
            .or_else(|| self.status_message.clone());

        Some(SettingsDialogNode {
            is_open: true,
            title: "Ourio Settings".to_owned(),
            filter_query: self.filter_query.clone(),
            sections,
            items,
            confirm_prompt,
            status_banner,
        })
    }

    /// Handle a logical key press inside the panel.
    pub fn handle_key(&mut self, key: PanelKey) -> PanelOutcome {
        if !self.is_open {
            return PanelOutcome::Ignored;
        }
        match self.mode {
            PanelInputMode::Browse => self.handle_browse_key(key),
            PanelInputMode::FilterInput => self.handle_filter_key(key),
            PanelInputMode::InlineValueEdit => self.handle_inline_key(key),
            PanelInputMode::ConfirmElevated => self.handle_confirm_key(key),
        }
    }

    /// Handle an IME committed string while the panel is open.
    pub fn handle_ime_commit(&mut self, text: &str) -> PanelOutcome {
        if !self.is_open {
            return PanelOutcome::Ignored;
        }
        match self.mode {
            PanelInputMode::FilterInput => {
                for ch in text.chars().filter(|c| !c.is_control()) {
                    self.filter_query.push(ch);
                }
                self.selected_row = 0;
                self.scroll_offset = 0;
                PanelOutcome::Consumed
            }
            PanelInputMode::InlineValueEdit => {
                for ch in text.chars().filter(|c| !c.is_control()) {
                    self.inline_buffer.push(ch);
                }
                PanelOutcome::Consumed
            }
            PanelInputMode::Browse | PanelInputMode::ConfirmElevated => {
                PanelOutcome::Consumed
            }
        }
    }

    fn handle_browse_key(&mut self, key: PanelKey) -> PanelOutcome {
        self.status_message = None;
        match key {
            PanelKey::Tab => {
                self.active_section = (self.active_section + 1) % SECTIONS.len();
                self.selected_row = 0;
                self.scroll_offset = 0;
                self.error_message = None;
                PanelOutcome::Consumed
            }
            PanelKey::BackTab => {
                self.active_section =
                    (self.active_section + SECTIONS.len() - 1) % SECTIONS.len();
                self.selected_row = 0;
                self.scroll_offset = 0;
                self.error_message = None;
                PanelOutcome::Consumed
            }
            PanelKey::Up | PanelKey::Char('k') => {
                self.selected_row = self.selected_row.saturating_sub(1);
                PanelOutcome::Consumed
            }
            PanelKey::Down | PanelKey::Char('j') => {
                let len = self.visible_rows().len();
                if len > 0 {
                    self.selected_row = (self.selected_row + 1).min(len - 1);
                }
                PanelOutcome::Consumed
            }
            PanelKey::PageUp => {
                self.selected_row = self.selected_row.saturating_sub(8);
                PanelOutcome::Consumed
            }
            PanelKey::PageDown => {
                let len = self.visible_rows().len();
                if len > 0 {
                    self.selected_row = self.selected_row.saturating_add(8).min(len - 1);
                }
                PanelOutcome::Consumed
            }
            PanelKey::Home => {
                self.selected_row = 0;
                self.scroll_offset = 0;
                PanelOutcome::Consumed
            }
            PanelKey::End => {
                let len = self.visible_rows().len();
                self.selected_row = len.saturating_sub(1);
                PanelOutcome::Consumed
            }
            PanelKey::Char('/') => {
                self.mode = PanelInputMode::FilterInput;
                self.error_message = None;
                PanelOutcome::Consumed
            }
            PanelKey::Enter | PanelKey::Char(' ') => {
                self.activate_selected_row();
                PanelOutcome::Consumed
            }
            PanelKey::Char('r') | PanelKey::Backspace => {
                self.stage_unset_selected_row();
                PanelOutcome::Consumed
            }
            PanelKey::CtrlS => self.request_commit(),
            PanelKey::Char('o') => {
                self.close();
                PanelOutcome::OpenRioConfigEditor
            }
            PanelKey::Escape => {
                self.close();
                PanelOutcome::Closed
            }
            PanelKey::Char(_) => PanelOutcome::Consumed,
        }
    }

    fn handle_filter_key(&mut self, key: PanelKey) -> PanelOutcome {
        match key {
            PanelKey::Escape | PanelKey::Enter => {
                self.mode = PanelInputMode::Browse;
                self.clamp_selection();
                PanelOutcome::Consumed
            }
            PanelKey::Backspace => {
                let _ = self.filter_query.pop();
                self.selected_row = 0;
                self.scroll_offset = 0;
                PanelOutcome::Consumed
            }
            PanelKey::Char(ch) if !ch.is_control() => {
                self.filter_query.push(ch);
                self.selected_row = 0;
                self.scroll_offset = 0;
                PanelOutcome::Consumed
            }
            _ => PanelOutcome::Consumed,
        }
    }

    fn handle_inline_key(&mut self, key: PanelKey) -> PanelOutcome {
        match key {
            PanelKey::Escape => {
                self.inline_buffer.clear();
                self.inline_key = None;
                self.error_message = None;
                self.mode = PanelInputMode::Browse;
                PanelOutcome::Consumed
            }
            PanelKey::Backspace => {
                let _ = self.inline_buffer.pop();
                PanelOutcome::Consumed
            }
            PanelKey::Char(ch) if !ch.is_control() => {
                self.inline_buffer.push(ch);
                PanelOutcome::Consumed
            }
            PanelKey::Enter => {
                if let Some(key) = self.inline_key.clone() {
                    match validate_raw_setting_value(&key, &self.inline_buffer) {
                        Ok(()) => {
                            self.staged_ops.insert(
                                key.clone(),
                                SettingEditOp::Set {
                                    key,
                                    raw_value: self.inline_buffer.clone(),
                                },
                            );
                            self.inline_buffer.clear();
                            self.inline_key = None;
                            self.error_message = None;
                            self.mode = PanelInputMode::Browse;
                        }
                        Err(err) => {
                            self.error_message = Some(format_panel_error(&err));
                        }
                    }
                } else {
                    self.mode = PanelInputMode::Browse;
                }
                PanelOutcome::Consumed
            }
            _ => PanelOutcome::Consumed,
        }
    }

    fn handle_confirm_key(&mut self, key: PanelKey) -> PanelOutcome {
        match key {
            PanelKey::Char('y' | 'Y') | PanelKey::Enter => {
                let ops: Vec<SettingEditOp> = self.staged_ops.values().cloned().collect();
                self.pending_confirm = None;
                self.mode = PanelInputMode::Browse;
                if ops.is_empty() {
                    PanelOutcome::Consumed
                } else {
                    PanelOutcome::CommitRequested {
                        ops,
                        confirm_elevated: true,
                    }
                }
            }
            PanelKey::Char('n' | 'N') | PanelKey::Escape => {
                self.pending_confirm = None;
                self.mode = PanelInputMode::Browse;
                self.status_message =
                    Some("Elevated change confirmation cancelled.".to_owned());
                PanelOutcome::Consumed
            }
            _ => PanelOutcome::Consumed,
        }
    }

    fn activate_selected_row(&mut self) {
        let Some(row) = self.visible_rows().get(self.selected_row).cloned() else {
            return;
        };
        if row.is_read_only || is_forbidden_file_setting(&row.key) {
            self.error_message = Some(READ_ONLY_CREDENTIAL_MSG.to_owned());
            return;
        }
        let Some(desc) = self.descriptors.iter().find(|d| d.key == row.key).cloned()
        else {
            return;
        };
        self.error_message = None;
        match &desc.value_type {
            ValueType::Bool => {
                let current_bool = row.display_value == "true";
                let next = if current_bool { "false" } else { "true" };
                self.staged_ops.insert(
                    desc.key.clone(),
                    SettingEditOp::Set {
                        key: desc.key,
                        raw_value: next.to_owned(),
                    },
                );
            }
            ValueType::Enum(variants) => {
                if variants.is_empty() {
                    return;
                }
                let cur_idx = variants
                    .iter()
                    .position(|v| v == &row.display_value)
                    .unwrap_or(0);
                let next_idx = (cur_idx + 1) % variants.len();
                if let Some(next) = variants.get(next_idx) {
                    self.staged_ops.insert(
                        desc.key.clone(),
                        SettingEditOp::Set {
                            key: desc.key,
                            raw_value: next.clone(),
                        },
                    );
                }
            }
            ValueType::Integer
            | ValueType::String
            | ValueType::OptionalString
            | ValueType::StringList => {
                let initial = match row.display_value.as_str() {
                    "<unset>" | "[]" => String::new(),
                    other => other.to_owned(),
                };
                self.inline_buffer = initial;
                self.inline_key = Some(desc.key);
                self.mode = PanelInputMode::InlineValueEdit;
            }
        }
    }

    fn stage_unset_selected_row(&mut self) {
        let Some(row) = self.visible_rows().get(self.selected_row).cloned() else {
            return;
        };
        if row.is_read_only || is_forbidden_file_setting(&row.key) {
            self.error_message = Some(READ_ONLY_CREDENTIAL_MSG.to_owned());
            return;
        }
        self.error_message = None;
        self.staged_ops
            .insert(row.key.clone(), SettingEditOp::Unset { key: row.key });
    }

    fn request_commit(&mut self) -> PanelOutcome {
        if self.staged_ops.is_empty() {
            self.status_message = Some("No staged changes to save.".to_owned());
            return PanelOutcome::Consumed;
        }
        let ops: Vec<SettingEditOp> = self.staged_ops.values().cloned().collect();
        match preview_in_memory_ops(&self.baseline, &ops) {
            Ok(preview) => {
                if !preview.elevated_keys.is_empty()
                    || !preview.new_security_notices.is_empty()
                {
                    self.pending_confirm = Some(ElevatedConfirmPrompt {
                        keys: preview.elevated_keys,
                        notices: preview.new_security_notices,
                    });
                    self.mode = PanelInputMode::ConfirmElevated;
                    self.error_message = None;
                    PanelOutcome::Consumed
                } else {
                    PanelOutcome::CommitRequested {
                        ops,
                        confirm_elevated: false,
                    }
                }
            }
            Err(err) => {
                self.error_message = Some(format_panel_error(&err));
                PanelOutcome::Consumed
            }
        }
    }

    fn effective_display_value(&self, desc: &SettingDescriptor) -> String {
        if desc.sensitive || is_forbidden_file_setting(&desc.key) {
            return "<redacted>".to_owned();
        }
        match self.staged_ops.get(&desc.key) {
            Some(SettingEditOp::Set { raw_value, .. }) => {
                if matches!(desc.value_type, ValueType::StringList)
                    && raw_value.is_empty()
                {
                    "[]".to_owned()
                } else {
                    redact_personal_paths(raw_value)
                }
            }
            Some(SettingEditOp::Unset { .. }) => {
                format_setting_value_text(&desc.default_value)
            }
            None => {
                let val = extract_setting_value(&self.baseline, &desc.key)
                    .unwrap_or_else(|| desc.default_value.clone());
                format_setting_value_text(&val)
            }
        }
    }

    fn clamp_selection(&mut self) {
        let len = self.visible_rows().len();
        if len == 0 {
            self.selected_row = 0;
            self.scroll_offset = 0;
        } else if self.selected_row >= len {
            self.selected_row = len - 1;
        }
    }
}
