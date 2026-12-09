//! Keyboard, IME, and shortcut routing for the in-terminal Ourio live settings
//! panel (`OUR-037` Slice C, `OD-C1` / `E649`).

use ourio_host::settings_panel::{PanelKey, PanelOutcome};
use rio_window::keyboard::{Key, KeyCode, ModifiersState, NamedKey, PhysicalKey};

use crate::ourio::OurioFrontendHost;

/// Outcome of routing a keyboard event through [`OurioFrontendHost`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostKeyOutcome {
    /// Event was not consumed by any Ourio overlay; deliver to Rio / PTY.
    Ignored,
    /// Event was consumed by an Ourio overlay or shortcut.
    Consumed,
    /// Settings panel closed itself and requested opening Rio's `config.toml` editor.
    OpenRioConfigEditor,
}

impl HostKeyOutcome {
    /// Return `true` when the key event should not be forwarded to the terminal PTY.
    #[cfg(test)]
    #[must_use]
    pub const fn is_consumed(self) -> bool {
        !matches!(self, Self::Ignored)
    }
}

/// Match `Ctrl+Shift+,` across logical `,` / `<` and physical `KeyCode::Comma`
/// so non-US keyboard layouts work reliably (`OD-S2 B`).
#[must_use]
pub(crate) fn is_settings_panel_shortcut(
    logical_key: &Key,
    physical_key: PhysicalKey,
    modifiers: ModifiersState,
) -> bool {
    if !modifiers.control_key()
        || !modifiers.shift_key()
        || modifiers.alt_key()
        || modifiers.super_key()
    {
        return false;
    }
    if matches!(physical_key, PhysicalKey::Code(KeyCode::Comma)) {
        return true;
    }
    matches!(logical_key, Key::Character(c) if matches!(c.as_str(), "," | "<"))
}

/// Map a winit logical key + modifiers to a renderer-agnostic [`PanelKey`].
#[must_use]
pub(crate) fn map_winit_panel_key(
    logical_key: &Key,
    modifiers: ModifiersState,
) -> Option<PanelKey> {
    if modifiers.control_key() && !modifiers.alt_key() && !modifiers.super_key() {
        if let Key::Character(text) = logical_key {
            if text.as_str().eq_ignore_ascii_case("s") {
                return Some(PanelKey::CtrlS);
            }
        }
        return None;
    }
    if modifiers.alt_key() || modifiers.super_key() {
        return None;
    }
    match logical_key {
        Key::Named(NamedKey::Tab) => {
            if modifiers.shift_key() {
                Some(PanelKey::BackTab)
            } else {
                Some(PanelKey::Tab)
            }
        }
        Key::Named(NamedKey::ArrowUp) => Some(PanelKey::Up),
        Key::Named(NamedKey::ArrowDown) => Some(PanelKey::Down),
        Key::Named(NamedKey::PageUp) => Some(PanelKey::PageUp),
        Key::Named(NamedKey::PageDown) => Some(PanelKey::PageDown),
        Key::Named(NamedKey::Home) => Some(PanelKey::Home),
        Key::Named(NamedKey::End) => Some(PanelKey::End),
        Key::Named(NamedKey::Enter) => Some(PanelKey::Enter),
        Key::Named(NamedKey::Escape) => Some(PanelKey::Escape),
        Key::Named(NamedKey::Backspace) => Some(PanelKey::Backspace),
        Key::Named(NamedKey::Space) => Some(PanelKey::Char(' ')),
        Key::Character(text) => text.chars().next().map(PanelKey::Char),
        _ => None,
    }
}

/// Dispatch a pressed key into the open settings panel and execute any commit
/// or Rio-editor handoff outcome.
pub(crate) fn dispatch_settings_panel_key(
    host: &mut OurioFrontendHost,
    logical_key: &Key,
    modifiers: ModifiersState,
) -> HostKeyOutcome {
    let Some(panel_key) = map_winit_panel_key(logical_key, modifiers) else {
        return HostKeyOutcome::Consumed;
    };
    let outcome = match host.runtime.settings_panel_mut() {
        Some(panel) => panel.handle_key(panel_key),
        None => return HostKeyOutcome::Ignored,
    };
    match outcome {
        PanelOutcome::Ignored => HostKeyOutcome::Ignored,
        PanelOutcome::Consumed | PanelOutcome::Closed => HostKeyOutcome::Consumed,
        PanelOutcome::OpenRioConfigEditor => HostKeyOutcome::OpenRioConfigEditor,
        PanelOutcome::CommitRequested {
            ops,
            confirm_elevated,
        } => {
            host.commit_settings_panel_ops(&ops, confirm_elevated);
            HostKeyOutcome::Consumed
        }
    }
}

impl OurioFrontendHost {
    /// Route an IME commit string into the open settings panel (`OD-C1`).
    ///
    /// Returns `true` when the settings panel is open and consumed/swallowed the commit.
    pub fn on_ime_commit(&mut self, text: &str) -> bool {
        if !self.is_settings_panel_open() {
            return false;
        }
        if let Some(panel) = self.runtime.settings_panel_mut() {
            let _ = panel.handle_ime_commit(text);
        }
        true
    }

    /// Toggle the in-terminal live settings panel; no-op returning `false` in plain mode.
    pub fn toggle_settings_panel(&mut self) -> bool {
        if self.runtime.is_plain() {
            return false;
        }
        if let Some(ws) = self.runtime.workspace_mut() {
            if ws.is_overview_open() {
                let _ = ws.toggle_overview();
            }
            if ws.is_history_palette_open() {
                let _ = ws.toggle_history_palette();
            }
        }
        self.runtime.toggle_settings_panel()
    }

    /// Return `true` when the in-terminal live settings panel is open.
    #[must_use]
    pub fn is_settings_panel_open(&self) -> bool {
        self.runtime.is_settings_panel_open()
    }

    /// Return `true` when pointer motion, touch, or file-drop events must be
    /// confined away from the terminal PTY (for example while the settings
    /// panel modal is open).
    #[must_use]
    pub fn on_pointer_or_drop_event(&self) -> bool {
        self.is_settings_panel_open()
    }
}
