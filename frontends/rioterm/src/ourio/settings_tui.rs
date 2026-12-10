//! Interactive 2-pane `ratatui` + `crossterm` TUI for `ourio settings` /
//! `ourio settings tui` (Moins-Technologies-Inc/Ourio#116).
//!
//! Reuses [`ourio_host::settings_panel::SettingsPanelState`] directly and commits
//! edits atomically via [`SettingsStore::apply_batch`] so running Ourio windows
//! pick up changes live.

use std::io::{self, IsTerminal, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use crossterm::execute;
use crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
};
use ourio_host::ourio_settings_adapter::{
    redact_personal_paths, sanitize_parse_error, SettingEditOp, SettingsError,
    SettingsStore,
};
use ourio_host::settings_panel::{
    PanelInputMode, PanelKey, PanelOutcome, SettingsPanelState,
};
use ratatui::backend::CrosstermBackend;
use ratatui::Terminal;

use crate::ourio::settings_tui_render;

const RIO_CONFIG_TUI_NOTICE: &str =
    "Edit ~/.config/rio/config.toml directly or press 'o' inside Ourio";

/// Action returned by [`handle_tui_key`] to drive the TUI event loop cleanly.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TuiAction {
    /// Keep running the event loop.
    Continue,
    /// Exit the TUI cleanly with status 0.
    Quit,
    /// Commit staged edits through `SettingsStore::apply_batch`.
    Commit {
        /// Ordered batch of staged edits.
        ops: Vec<SettingEditOp>,
        /// `true` once the user explicitly confirmed `ConfirmElevated`.
        confirm_elevated: bool,
    },
    /// Show a non-blocking TUI-local status notice without closing the TUI.
    StatusMessage(&'static str),
}

/// Map a `crossterm` [`KeyEvent`] to a renderer-agnostic [`PanelKey`].
#[must_use]
pub(crate) fn map_crossterm_key(event: KeyEvent) -> Option<PanelKey> {
    if !matches!(event.kind, KeyEventKind::Press | KeyEventKind::Repeat) {
        return None;
    }
    if event.modifiers.contains(KeyModifiers::CONTROL)
        && !event.modifiers.contains(KeyModifiers::ALT)
    {
        return match event.code {
            KeyCode::Char('s' | 'S') => Some(PanelKey::CtrlS),
            _ => None,
        };
    }
    if event.modifiers.contains(KeyModifiers::ALT) {
        return None;
    }
    match event.code {
        KeyCode::Tab => {
            if event.modifiers.contains(KeyModifiers::SHIFT) {
                Some(PanelKey::BackTab)
            } else {
                Some(PanelKey::Tab)
            }
        }
        KeyCode::BackTab => Some(PanelKey::BackTab),
        KeyCode::Up => Some(PanelKey::Up),
        KeyCode::Down => Some(PanelKey::Down),
        KeyCode::PageUp => Some(PanelKey::PageUp),
        KeyCode::PageDown => Some(PanelKey::PageDown),
        KeyCode::Home => Some(PanelKey::Home),
        KeyCode::End => Some(PanelKey::End),
        KeyCode::Enter => Some(PanelKey::Enter),
        KeyCode::Esc => Some(PanelKey::Escape),
        KeyCode::Backspace => Some(PanelKey::Backspace),
        KeyCode::Char(ch) => Some(PanelKey::Char(ch)),
        _ => None,
    }
}

/// Dispatch a `crossterm` [`KeyEvent`] into `panel` and return the resulting
/// [`TuiAction`] for the event loop.
pub(crate) fn handle_tui_key(
    panel: &mut SettingsPanelState,
    event: KeyEvent,
) -> TuiAction {
    if !matches!(event.kind, KeyEventKind::Press | KeyEventKind::Repeat) {
        return TuiAction::Continue;
    }
    // Ctrl+C always exits cleanly.
    if event.modifiers.contains(KeyModifiers::CONTROL)
        && matches!(event.code, KeyCode::Char('c' | 'C'))
    {
        panel.close();
        return TuiAction::Quit;
    }

    if panel.mode() == PanelInputMode::Browse
        && !event.modifiers.contains(KeyModifiers::CONTROL)
        && !event.modifiers.contains(KeyModifiers::ALT)
    {
        match event.code {
            KeyCode::Char('q') => {
                panel.close();
                return TuiAction::Quit;
            }
            KeyCode::Char('o') => {
                return TuiAction::StatusMessage(RIO_CONFIG_TUI_NOTICE);
            }
            _ => {}
        }
    }

    let Some(panel_key) = map_crossterm_key(event) else {
        return TuiAction::Continue;
    };

    match panel.handle_key(panel_key) {
        PanelOutcome::Ignored | PanelOutcome::Consumed => TuiAction::Continue,
        PanelOutcome::Closed => TuiAction::Quit,
        PanelOutcome::OpenRioConfigEditor => {
            TuiAction::StatusMessage(RIO_CONFIG_TUI_NOTICE)
        }
        PanelOutcome::CommitRequested {
            ops,
            confirm_elevated,
        } => TuiAction::Commit {
            ops,
            confirm_elevated,
        },
    }
}

/// Process a single `crossterm` key event for the TUI loop: ignores
/// [`KeyEventKind::Release`] without clearing `tui_notice`, and clears/updates
/// `tui_notice` on [`KeyEventKind::Press`] and [`KeyEventKind::Repeat`].
pub(crate) fn process_tui_key_event(
    panel: &mut SettingsPanelState,
    tui_notice: &mut Option<&'static str>,
    key_ev: KeyEvent,
) -> TuiAction {
    if !matches!(key_ev.kind, KeyEventKind::Press | KeyEventKind::Repeat) {
        return TuiAction::Continue;
    }
    *tui_notice = None;
    let action = handle_tui_key(panel, key_ev);
    if let TuiAction::StatusMessage(msg) = action {
        *tui_notice = Some(msg);
    }
    action
}

/// RAII terminal guard that ALWAYS restores raw mode and leaves the alternate
/// screen on normal exit, error, or panic.
struct TerminalGuard {
    restored: Arc<AtomicBool>,
}

impl TerminalGuard {
    fn enter() -> io::Result<Self> {
        enable_raw_mode()?;
        let mut stdout = io::stdout();
        if let Err(err) = execute!(stdout, EnterAlternateScreen) {
            let _ = disable_raw_mode();
            return Err(err);
        }

        let restored = Arc::new(AtomicBool::new(false));
        let panic_flag = Arc::clone(&restored);
        let prev_hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            restore_terminal_once(&panic_flag);
            prev_hook(info);
        }));

        Ok(Self { restored })
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        restore_terminal_once(&self.restored);
    }
}

fn restore_terminal_once(restored: &AtomicBool) {
    if !restored.swap(true, Ordering::SeqCst) {
        let _ = disable_raw_mode();
        let mut stdout = io::stdout();
        let _ = execute!(stdout, LeaveAlternateScreen);
        let _ = stdout.flush();
    }
}

/// Launch the interactive 2-pane settings TUI against `store`.
///
/// Refuses to run when stdin or stdout is not a TTY (returns exit code `2`
/// without touching terminal state).
pub fn run_tui(store: &SettingsStore, err: &mut dyn Write) -> i32 {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        let _ = writeln!(
            err,
            "error [settings_tui_requires_tty]: interactive settings TUI requires a terminal (TTY) on stdin and stdout."
        );
        return 2;
    }

    let initial_settings = match store.load() {
        Ok(outcome) => outcome.settings,
        Err(error) => {
            let msg = redact_personal_paths(&sanitize_parse_error(&error));
            let _ = writeln!(err, "error [{}]: {msg}", error.code());
            return tui_exit_code_for_error(&error);
        }
    };

    let _guard = match TerminalGuard::enter() {
        Ok(guard) => guard,
        Err(io_err) => {
            let _ = writeln!(
                err,
                "error [settings_tui_io]: failed to initialize terminal ({io_err})"
            );
            return 1;
        }
    };

    let backend = CrosstermBackend::new(io::stdout());
    let mut terminal = match Terminal::new(backend) {
        Ok(term) => term,
        Err(io_err) => {
            let _ = writeln!(
                err,
                "error [settings_tui_io]: failed to create TUI backend ({io_err})"
            );
            return 1;
        }
    };

    let theme_result = crate::ourio::theme_tokens::load_overlay_theme(store.config_dir());
    let mut panel = SettingsPanelState::new(&initial_settings);
    panel.open(&initial_settings);
    let mut tui_notice: Option<&'static str> = theme_result.notice;
    let palette = theme_result.palette;
    loop {
        if let Err(io_err) = terminal.draw(|frame| {
            settings_tui_render::render(frame, &mut panel, tui_notice, &palette)
        }) {
            drop(terminal);
            drop(_guard);
            let _ = writeln!(err, "error [settings_tui_io]: draw failed ({io_err})");
            return 1;
        }

        let ev = match event::read() {
            Ok(ev) => ev,
            Err(io_err) => {
                drop(terminal);
                drop(_guard);
                let _ = writeln!(
                    err,
                    "error [settings_tui_io]: input read failed ({io_err})"
                );
                return 1;
            }
        };

        if let Event::Key(key_ev) = ev {
            match process_tui_key_event(&mut panel, &mut tui_notice, key_ev) {
                TuiAction::Continue | TuiAction::StatusMessage(_) => {}
                TuiAction::Quit => break,
                TuiAction::Commit {
                    ops,
                    confirm_elevated,
                } => match store.apply_batch(&ops, confirm_elevated, false) {
                    Ok(_) => match store.load() {
                        Ok(outcome) => panel.on_commit_succeeded(&outcome.settings),
                        Err(load_err) => panel.on_commit_failed(&load_err),
                    },
                    Err(save_err) => panel.on_commit_failed(&save_err),
                },
            }
        }
    }

    0
}

fn tui_exit_code_for_error(error: &SettingsError) -> i32 {
    match error {
        SettingsError::UnsafePath
        | SettingsError::OwnerOrMode
        | SettingsError::TooLarge
        | SettingsError::InvalidUtf8
        | SettingsError::Io(_) => 1,
        _ => 2,
    }
}
