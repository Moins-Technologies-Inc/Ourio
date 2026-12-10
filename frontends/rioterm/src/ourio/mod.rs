//! Thin Linux-only Ourio frontend host bridge for `frontends/rioterm`.
//!
//! All methods are strict zero-overhead no-ops when running in `--plain` or
//! `PlainFallback` recovery mode.

pub mod panel_input;
#[cfg(test)]
#[path = "panel_tests.rs"]
mod panel_tests;
pub mod render;
pub mod render_settings;
pub mod settings_cli;
pub mod settings_live;
pub mod settings_notice;
pub mod settings_tui;
pub mod settings_tui_render;
#[cfg(test)]
#[path = "settings_tui_tests.rs"]
mod settings_tui_tests;
pub mod startup;
pub mod startup_trace;
#[cfg(test)]
mod test_support;
pub mod theme_tokens;
pub mod watcher;

#[cfg(test)]
use crate::mouse::{calculate_mouse_position, Mouse};
use crate::ourio::panel_input::HostKeyOutcome;
use ourio_host::{
    KeyEvent as OurioKeyEvent, KeyModifiers, LogicalKey, MouseButton as OurioMouseButton,
    MouseEventKind, MouseInputEvent, OurioHostRuntime, OverviewKey, WindowVisibility,
};
#[cfg(test)]
use ourio_stack::EffectiveStackMode;
use rio_backend::crosswords::pos::Pos;
use rio_window::event::{
    ElementState, KeyEvent as WinitKeyEvent, MouseButton as WinitMouseButton,
};
use rio_window::keyboard::{Key, ModifiersState, NamedKey, PhysicalKey};
use std::sync::LazyLock;

/// Version text built once: the Ourio release followed by the upstream Rio
/// version this build is based on.
static VERSION_TEXT: LazyLock<String> = LazyLock::new(|| {
    format!(
        "{} (rioterm {})",
        ourio_host::OURIO_VERSION,
        env!("CARGO_PKG_VERSION")
    )
});

/// Version text printed after the program name by `ourio --version`.
///
/// The Ourio release version comes from the `ourio-host` manifest; the
/// upstream Rio workspace version is reported next to it, unchanged.
#[must_use]
pub fn version_string() -> &'static str {
    VERSION_TEXT.as_str()
}

/// Map winit [`ModifiersState`] to Ourio [`KeyModifiers`].
#[must_use]
pub fn map_winit_modifiers(modifiers: ModifiersState) -> KeyModifiers {
    let mut out = KeyModifiers::NONE;
    if modifiers.shift_key() {
        out = out.union(KeyModifiers::SHIFT);
    }
    if modifiers.control_key() {
        out = out.union(KeyModifiers::CTRL);
    }
    if modifiers.alt_key() {
        out = out.union(KeyModifiers::ALT);
    }
    if modifiers.super_key() {
        out = out.union(KeyModifiers::SUPER);
    }
    out
}

/// Convert a Rio terminal grid [`Pos`] into 0-based `(col, row)` coordinates.
#[must_use]
pub fn pos_to_cell(pos: Pos) -> (u16, u16) {
    let col = u16::try_from(pos.col.0).unwrap_or(u16::MAX);
    let row = u16::try_from(pos.row.0.max(0)).unwrap_or(u16::MAX);
    (col, row)
}

/// Convert physical pixel coordinates `(x, y)` to 0-based grid `(col, row)`
/// using Rio's canonical cell stride and pre-scaled physical margins.
#[cfg(test)]
#[must_use]
pub fn pixel_to_cell(
    x: f64,
    y: f64,
    columns_rows: (usize, usize),
    margin_x_left: f32,
    margin_y_top: f32,
    cell: (u32, u32),
) -> (u16, u16) {
    if columns_rows.0 == 0 || columns_rows.1 == 0 {
        return (0, 0);
    }
    let mouse = Mouse {
        x,
        y,
        ..Mouse::default()
    };
    let pos = calculate_mouse_position(
        &mouse,
        0,
        columns_rows,
        margin_x_left,
        margin_y_top,
        cell,
    );
    pos_to_cell(pos)
}

/// Thin Linux frontend wrapper around [`OurioHostRuntime`].
pub struct OurioFrontendHost {
    runtime: OurioHostRuntime,
    is_focused: bool,
    is_occluded: bool,
    /// Settings store and directory watch; `None` in plain mode.
    live_settings: Option<settings_live::LiveSettings>,
    /// Resolved semantic overlay colour palette (OuroTheme).
    overlay_palette: theme_tokens::OverlayPalette,
}

impl OurioFrontendHost {
    /// Initialize the Linux frontend host from the resolved [`EffectiveStackMode`]
    /// with default settings and no settings store (start-up uses
    /// [`OurioFrontendHost::from_startup`]).
    #[cfg(test)]
    #[must_use]
    pub fn new(stack_mode: EffectiveStackMode) -> Self {
        Self {
            runtime: OurioHostRuntime::from_stack_mode(stack_mode),
            is_focused: true,
            is_occluded: false,
            live_settings: None,
            overlay_palette: theme_tokens::OverlayPalette::moinstech(),
        }
    }

    /// Return the active semantic [`theme_tokens::OverlayPalette`].
    #[must_use]
    pub const fn overlay_palette(&self) -> &theme_tokens::OverlayPalette {
        &self.overlay_palette
    }

    /// Return `true` when running in inert `--plain` or plain-fallback mode.
    #[must_use]
    pub const fn is_plain(&self) -> bool {
        self.runtime.is_plain()
    }

    /// Return `true` when the Ourio host runtime is active.
    #[must_use]
    pub const fn is_active(&self) -> bool {
        self.runtime.is_active()
    }

    /// Return a shared reference to the underlying [`OurioHostRuntime`].
    #[must_use]
    pub const fn runtime(&self) -> &OurioHostRuntime {
        &self.runtime
    }

    /// Return a mutable reference to the underlying [`OurioHostRuntime`].
    #[cfg(test)]
    pub fn runtime_mut(&mut self) -> &mut OurioHostRuntime {
        &mut self.runtime
    }

    /// Forward a window resize in logical grid cells (`cols, rows`).
    pub fn on_resize(&mut self, cols: u16, rows: u16) {
        if self.runtime.is_plain() {
            return;
        }
        self.runtime.on_resize(cols, rows);
    }

    /// Forward a window occlusion transition for viewport auto-parking.
    pub fn on_occluded(&mut self, occluded: bool) {
        if self.runtime.is_plain() {
            return;
        }
        self.is_occluded = occluded;
        self.sync_visibility();
    }

    /// Forward a window focus transition for viewport auto-parking.
    pub fn on_focused(&mut self, focused: bool) {
        if self.runtime.is_plain() {
            return;
        }
        self.is_focused = focused;
        self.sync_visibility();
    }

    /// Forward a keyboard event to active Ourio modal overlays or the RenderFrame
    /// host bridge.
    pub fn on_keyboard_input(
        &mut self,
        key_event: &WinitKeyEvent,
        modifiers: ModifiersState,
    ) -> HostKeyOutcome {
        self.handle_key(
            key_event.state,
            &key_event.logical_key,
            key_event.physical_key,
            modifiers,
        )
    }

    /// Dispatch a logical + physical key state and modifier set to active Ourio
    /// overlays or the RenderFrame host bridge.
    pub fn handle_key(
        &mut self,
        state: ElementState,
        logical_key: &Key,
        physical_key: PhysicalKey,
        modifiers: ModifiersState,
    ) -> HostKeyOutcome {
        if self.runtime.is_plain() {
            return HostKeyOutcome::Ignored;
        }
        // Q4: any key press dismisses the settings notice line; the key is
        // still handled and delivered as usual.
        if state == ElementState::Pressed {
            let _ = self.dismiss_settings_notice();
        }

        if state == ElementState::Pressed
            && panel_input::is_settings_panel_shortcut(
                logical_key,
                physical_key,
                modifiers,
            )
        {
            let _ = self.toggle_settings_panel();
            return HostKeyOutcome::Consumed;
        }

        if self.is_settings_panel_open() {
            if state != ElementState::Pressed {
                return HostKeyOutcome::Consumed;
            }
            return panel_input::dispatch_settings_panel_key(
                self,
                logical_key,
                modifiers,
            );
        }

        if state == ElementState::Pressed
            && modifiers.control_key()
            && modifiers.shift_key()
            && !modifiers.alt_key()
            && !modifiers.super_key()
        {
            if let Key::Character(text) = logical_key {
                match text.as_str().to_ascii_lowercase().as_str() {
                    "b" => {
                        let _ = self.toggle_switcher();
                        return HostKeyOutcome::Consumed;
                    }
                    "o" => {
                        let _ = self.toggle_overview();
                        return HostKeyOutcome::Consumed;
                    }
                    "h" => {
                        let _ = self.toggle_history_palette();
                        return HostKeyOutcome::Consumed;
                    }
                    _ => {}
                }
            }
        }

        let overlay_open = self
            .runtime
            .workspace()
            .is_some_and(|ws| ws.is_overview_open() || ws.is_history_palette_open());
        if overlay_open {
            if state != ElementState::Pressed {
                return HostKeyOutcome::Consumed;
            }
            self.dispatch_overlay_key(logical_key, modifiers);
            return HostKeyOutcome::Consumed;
        }

        if state != ElementState::Pressed {
            return HostKeyOutcome::Ignored;
        }

        let Some(logical) = map_winit_key(logical_key) else {
            return HostKeyOutcome::Ignored;
        };
        let ev = OurioKeyEvent::press(logical, map_winit_modifiers(modifiers));
        let _routed = self.runtime.on_key(&ev);
        HostKeyOutcome::Ignored
    }

    fn dispatch_overlay_key(&mut self, logical_key: &Key, modifiers: ModifiersState) {
        let Some(ws) = self.runtime.workspace_mut() else {
            return;
        };
        let has_chord_mod =
            modifiers.control_key() || modifiers.alt_key() || modifiers.super_key();

        if ws.is_overview_open() {
            match logical_key {
                Key::Named(NamedKey::Escape) => {
                    let _ = ws.handle_overview_key(OverviewKey::Cancel);
                }
                Key::Named(NamedKey::Enter) => {
                    let _ = ws.handle_overview_key(OverviewKey::Confirm);
                }
                Key::Named(NamedKey::ArrowUp) => {
                    let _ = ws.handle_overview_key(OverviewKey::MoveUp);
                }
                Key::Named(NamedKey::ArrowDown) => {
                    let _ = ws.handle_overview_key(OverviewKey::MoveDown);
                }
                Key::Named(NamedKey::Backspace) => {
                    let mut q = ws.overview_filter_query().to_owned();
                    let _ = q.pop();
                    ws.set_overview_filter_query(q);
                }
                Key::Character(text) if !has_chord_mod => {
                    let mut q = ws.overview_filter_query().to_owned();
                    q.push_str(text.as_str());
                    ws.set_overview_filter_query(q);
                }
                _ => {}
            }
        } else if ws.is_history_palette_open() {
            match logical_key {
                Key::Named(NamedKey::Escape) | Key::Named(NamedKey::Enter) => {
                    let _ = ws.toggle_history_palette();
                }
                Key::Named(NamedKey::ArrowUp) => {
                    ws.history_ui_mut().select_previous();
                }
                Key::Named(NamedKey::ArrowDown) => {
                    ws.history_ui_mut().select_next();
                }
                Key::Named(NamedKey::Backspace) => {
                    let mut q = ws.history_ui().query().to_owned();
                    let _ = q.pop();
                    ws.set_history_query(q);
                }
                Key::Character(text) if !has_chord_mod => {
                    let mut q = ws.history_ui().query().to_owned();
                    q.push_str(text.as_str());
                    ws.set_history_query(q);
                }
                _ => {}
            }
        }
    }

    /// Forward a mouse input event (in 0-based grid cells) to the active
    /// RenderFrame host bridge when active.
    ///
    /// Returns `true` when the open settings panel swallowed the mouse event
    /// (`OD-C1` / `E649`) so nothing leaks to the terminal PTY.
    pub fn on_mouse_input(
        &mut self,
        state: ElementState,
        button: WinitMouseButton,
        col: u16,
        row: u16,
        modifiers: ModifiersState,
    ) -> bool {
        if self.runtime.is_plain() {
            return false;
        }
        if self.is_settings_panel_open() {
            return true;
        }
        let kind = match state {
            ElementState::Pressed => MouseEventKind::Press,
            ElementState::Released => MouseEventKind::Release,
        };
        let mapped_button = match button {
            WinitMouseButton::Left => OurioMouseButton::Left,
            WinitMouseButton::Middle => OurioMouseButton::Middle,
            WinitMouseButton::Right => OurioMouseButton::Right,
            _ => return false,
        };
        let ev = MouseInputEvent {
            kind,
            button: mapped_button,
            col,
            row,
            modifiers: map_winit_modifiers(modifiers),
        };
        let _routed = self.runtime.on_mouse(&ev);
        false
    }

    /// Drain queued live `RenderFrame` payloads from the socket transport.
    ///
    /// Strict no-op returning `0` in `--plain` mode or when disconnected.
    ///
    /// A dismissed settings notice counts as one more, once, so the frame
    /// that follows the key press is repainted without the line.
    pub fn drain_live_frames(&mut self) -> usize {
        self.runtime.drain_live_frames() + usize::from(self.take_notice_redraw())
    }

    /// Toggle the workspace switcher sidebar; no-op returning `false` in plain mode.
    pub fn toggle_switcher(&mut self) -> bool {
        self.runtime.toggle_switcher()
    }

    /// Toggle the workspace fuzzy overview overlay; no-op returning `false` in plain mode.
    pub fn toggle_overview(&mut self) -> bool {
        self.runtime.toggle_overview()
    }

    /// Toggle the scoped history search palette; no-op returning `false` in plain mode.
    pub fn toggle_history_palette(&mut self) -> bool {
        self.runtime.toggle_history_palette()
    }

    fn sync_visibility(&mut self) {
        let vis = if self.is_occluded {
            WindowVisibility::Hidden
        } else if self.is_focused {
            WindowVisibility::VisibleFocused
        } else {
            WindowVisibility::VisibleUnfocused
        };
        self.runtime.on_visibility(vis);
    }
}

fn map_winit_key(key: &Key) -> Option<LogicalKey> {
    match key {
        Key::Character(text) => text.chars().next().map(LogicalKey::Char),
        Key::Named(named) => match named {
            NamedKey::Enter => Some(LogicalKey::Enter),
            NamedKey::Tab => Some(LogicalKey::Tab),
            NamedKey::Backspace => Some(LogicalKey::Backspace),
            NamedKey::Escape => Some(LogicalKey::Escape),
            NamedKey::ArrowUp => Some(LogicalKey::Up),
            NamedKey::ArrowDown => Some(LogicalKey::Down),
            NamedKey::ArrowLeft => Some(LogicalKey::Left),
            NamedKey::ArrowRight => Some(LogicalKey::Right),
            NamedKey::Home => Some(LogicalKey::Home),
            NamedKey::End => Some(LogicalKey::End),
            NamedKey::PageUp => Some(LogicalKey::PageUp),
            NamedKey::PageDown => Some(LogicalKey::PageDown),
            NamedKey::Insert => Some(LogicalKey::Insert),
            NamedKey::Delete => Some(LogicalKey::Delete),
            _ => None,
        },
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_output_names_ourio_release_and_upstream_rio() {
        use clap::CommandFactory;

        let rendered = crate::cli::Cli::command().render_version();
        assert_eq!(
            rendered,
            format!(
                "ourio {} (rioterm {})\n",
                ourio_host::OURIO_VERSION,
                env!("CARGO_PKG_VERSION")
            )
        );
    }

    #[test]
    fn plain_frontend_host_is_strictly_inert() {
        let mut host = OurioFrontendHost::new(EffectiveStackMode::Plain);
        assert!(host.is_plain());
        assert!(!host.is_active());
        assert!(!host.toggle_switcher());
        assert!(!host.toggle_overview());
        assert!(!host.toggle_history_palette());
        host.on_resize(100, 30);
        host.on_occluded(true);
        host.on_focused(false);
        assert!(!host.runtime().has_visual_overlay());
    }

    #[test]
    fn active_frontend_host_toggles_overlays() {
        let mut host = OurioFrontendHost::new(EffectiveStackMode::FullStack);
        assert!(!host.is_plain());
        assert!(host.is_active());
        assert!(host.toggle_switcher());
        assert!(host.runtime().has_visual_overlay());
        assert!(host.toggle_history_palette());
        assert!(host
            .runtime()
            .workspace()
            .expect("active workspace")
            .is_history_palette_open());
    }

    #[test]
    fn pixel_to_cell_maps_physical_pixels_with_margins_and_cell_stride() {
        // Cell stride (10, 20), pre-scaled margins (12, 30), grid 80x24.
        // Click before margin clamps to (0, 0).
        assert_eq!(
            pixel_to_cell(4.0, 10.0, (80, 24), 12.0, 30.0, (10, 20)),
            (0, 0)
        );
        // x = 12 + 3*10 + 5 = 47 -> col 3; y = 30 + 2*20 + 7 = 77 -> row 2.
        assert_eq!(
            pixel_to_cell(47.0, 77.0, (80, 24), 12.0, 30.0, (10, 20)),
            (3, 2)
        );
        // Out-of-bounds clamps to (cols - 1, rows - 1).
        assert_eq!(
            pixel_to_cell(9999.0, 9999.0, (80, 24), 12.0, 30.0, (10, 20)),
            (79, 23)
        );
    }

    #[test]
    fn map_winit_modifiers_maps_all_four_modifier_bits() {
        assert_eq!(
            map_winit_modifiers(ModifiersState::empty()),
            KeyModifiers::NONE
        );
        let all = ModifiersState::SHIFT
            | ModifiersState::CONTROL
            | ModifiersState::ALT
            | ModifiersState::SUPER;
        let mapped = map_winit_modifiers(all);
        assert!(mapped.contains(KeyModifiers::SHIFT));
        assert!(mapped.contains(KeyModifiers::CTRL));
        assert!(mapped.contains(KeyModifiers::ALT));
        assert!(mapped.contains(KeyModifiers::SUPER));
    }

    #[test]
    fn open_overlays_consume_keys_and_closed_overlays_return_false() {
        let mut host = OurioFrontendHost::new(EffectiveStackMode::FullStack);
        let no_phys =
            PhysicalKey::Unidentified(rio_window::keyboard::NativeKeyCode::Unidentified);

        // Closed overlays: fast Ignored path so PTY receives keys.
        assert!(!host
            .handle_key(
                ElementState::Pressed,
                &Key::Character("a".into()),
                no_phys,
                ModifiersState::empty(),
            )
            .is_consumed());

        // Open history palette: printable chars edit query and consume event; Escape closes.
        assert!(host.toggle_history_palette());
        assert!(host
            .handle_key(
                ElementState::Pressed,
                &Key::Character("g".into()),
                no_phys,
                ModifiersState::empty(),
            )
            .is_consumed());
        assert!(host
            .handle_key(
                ElementState::Pressed,
                &Key::Character("i".into()),
                no_phys,
                ModifiersState::empty(),
            )
            .is_consumed());
        assert_eq!(
            host.runtime()
                .workspace()
                .expect("active workspace")
                .history_ui()
                .query(),
            "gi"
        );
        assert!(host
            .handle_key(
                ElementState::Pressed,
                &Key::Named(NamedKey::Backspace),
                no_phys,
                ModifiersState::empty(),
            )
            .is_consumed());
        assert_eq!(
            host.runtime()
                .workspace()
                .expect("active workspace")
                .history_ui()
                .query(),
            "g"
        );
        assert!(host
            .handle_key(
                ElementState::Pressed,
                &Key::Named(NamedKey::Escape),
                no_phys,
                ModifiersState::empty(),
            )
            .is_consumed());
        assert!(!host
            .runtime()
            .workspace()
            .expect("active workspace")
            .is_history_palette_open());

        // Open workspace overview: printable chars update filter and Escape dismisses.
        assert!(host.toggle_overview());
        assert!(host
            .handle_key(
                ElementState::Pressed,
                &Key::Character("d".into()),
                no_phys,
                ModifiersState::empty(),
            )
            .is_consumed());
        assert_eq!(
            host.runtime()
                .workspace()
                .expect("active workspace")
                .overview_filter_query(),
            "d"
        );
        assert!(host
            .handle_key(
                ElementState::Pressed,
                &Key::Named(NamedKey::Escape),
                no_phys,
                ModifiersState::empty(),
            )
            .is_consumed());
        assert!(!host
            .runtime()
            .workspace()
            .expect("active workspace")
            .is_overview_open());
    }

    #[test]
    fn ctrl_shift_overlay_keybinds_toggle_overlays_when_active_and_are_noop_in_plain() {
        let ctrl_shift = ModifiersState::CONTROL | ModifiersState::SHIFT;
        let no_phys =
            PhysicalKey::Unidentified(rio_window::keyboard::NativeKeyCode::Unidentified);

        let mut plain = OurioFrontendHost::new(EffectiveStackMode::Plain);
        assert!(!plain
            .handle_key(
                ElementState::Pressed,
                &Key::Character("B".into()),
                no_phys,
                ctrl_shift,
            )
            .is_consumed());
        assert!(!plain
            .handle_key(
                ElementState::Pressed,
                &Key::Character("O".into()),
                no_phys,
                ctrl_shift,
            )
            .is_consumed());
        assert!(!plain
            .handle_key(
                ElementState::Pressed,
                &Key::Character("H".into()),
                no_phys,
                ctrl_shift,
            )
            .is_consumed());

        let mut active = OurioFrontendHost::new(EffectiveStackMode::FullStack);
        // Ctrl+Shift+B toggles sidebar
        assert!(active
            .handle_key(
                ElementState::Pressed,
                &Key::Character("B".into()),
                no_phys,
                ctrl_shift,
            )
            .is_consumed());
        assert_eq!(
            active
                .runtime()
                .workspace()
                .expect("active workspace")
                .sidebar_mode(),
            ourio_host::SidebarMode::Expanded
        );

        // Ctrl+Shift+O opens workspace overview, pressing Ctrl+Shift+O again closes it
        assert!(active
            .handle_key(
                ElementState::Pressed,
                &Key::Character("O".into()),
                no_phys,
                ctrl_shift,
            )
            .is_consumed());
        assert!(active
            .runtime()
            .workspace()
            .expect("active workspace")
            .is_overview_open());
        assert!(active
            .handle_key(
                ElementState::Pressed,
                &Key::Character("O".into()),
                no_phys,
                ctrl_shift,
            )
            .is_consumed());
        assert!(!active
            .runtime()
            .workspace()
            .expect("active workspace")
            .is_overview_open());

        // Ctrl+Shift+O then Ctrl+Shift+H switches directly to history palette without Escape
        assert!(active
            .handle_key(
                ElementState::Pressed,
                &Key::Character("O".into()),
                no_phys,
                ctrl_shift,
            )
            .is_consumed());
        assert!(active
            .runtime()
            .workspace()
            .expect("active workspace")
            .is_overview_open());
        assert!(active
            .handle_key(
                ElementState::Pressed,
                &Key::Character("H".into()),
                no_phys,
                ctrl_shift,
            )
            .is_consumed());
        assert!(!active
            .runtime()
            .workspace()
            .expect("active workspace")
            .is_overview_open());
        assert!(active
            .runtime()
            .workspace()
            .expect("active workspace")
            .is_history_palette_open());

        // Ctrl+Shift+B toggles sidebar even while an overlay is open
        assert!(active
            .handle_key(
                ElementState::Pressed,
                &Key::Character("B".into()),
                no_phys,
                ctrl_shift,
            )
            .is_consumed());
        assert_eq!(
            active
                .runtime()
                .workspace()
                .expect("active workspace")
                .sidebar_mode(),
            ourio_host::SidebarMode::Compact
        );
    }
}
