//! Cursor, alternate screen, Kitty keyboard flag stack, `modifyOtherKeys`,
//! mouse reporting mode, and bracketed paste state synchronization for `RenderFrame`.
//!
//! # Example
//!
//! ```
//! use ourio_renderframe_input::{CursorAltScreenTracker, KittyKeyboardFlags};
//!
//! let mut tracker = CursorAltScreenTracker::new();
//! tracker.apply_sideband(b"\x1b[?1049h\x1b[>1u");
//! assert!(tracker.state().alternate_screen);
//! assert_eq!(tracker.state().kitty_flags, KittyKeyboardFlags::DISAMBIGUATE);
//! ```

use ourio_renderframe::frame::DecodedFrame;
use ourio_renderframe::records::{CursorShape, CursorState};

use crate::keyboard::{KittyKeyboardFlags, ModifyOtherKeysMode};

/// Maximum per-screen Kitty keyboard flag stack depth.
pub const MAX_KITTY_STACK_DEPTH: usize = 16;

/// Active terminal mouse tracking mode (`DECSET 1000/1002/1003`).
///
/// # Example
///
/// ```
/// use ourio_renderframe_input::MouseTrackingMode;
///
/// assert_eq!(MouseTrackingMode::default(), MouseTrackingMode::Off);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MouseTrackingMode {
    /// Mouse reporting disabled.
    #[default]
    Off,
    /// Normal / X10 button press, release, and wheel reporting (`1000`).
    X10,
    /// Button-event reporting including drag (`1002`).
    ButtonEvent,
    /// Any-event reporting including hover motion (`1003`).
    AnyEvent,
}

/// Active mouse coordinate wire encoding (`DECSET 1006`).
///
/// # Example
///
/// ```
/// use ourio_renderframe_input::MouseEncoding;
///
/// assert_eq!(MouseEncoding::default(), MouseEncoding::X10);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MouseEncoding {
    /// Legacy 6-byte X10/normal mouse encoding.
    #[default]
    X10,
    /// Extended SGR (`CSI < cb ; x ; y M/m`) encoding (`1006`).
    Sgr,
}

/// Bounded fixed-capacity Kitty keyboard flag stack (zero heap allocation).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct KittyFlagStack {
    entries: [KittyKeyboardFlags; MAX_KITTY_STACK_DEPTH],
    len: usize,
}

impl KittyFlagStack {
    fn current(&self) -> KittyKeyboardFlags {
        self.len
            .checked_sub(1)
            .and_then(|idx| self.entries.get(idx).copied())
            .unwrap_or(KittyKeyboardFlags::NONE)
    }

    const fn depth(&self) -> usize {
        self.len
    }

    fn push(&mut self, flags: KittyKeyboardFlags) {
        if self.len < MAX_KITTY_STACK_DEPTH {
            if let Some(slot) = self.entries.get_mut(self.len) {
                *slot = flags;
                self.len += 1;
            }
        } else {
            self.entries.copy_within(1..MAX_KITTY_STACK_DEPTH, 0);
            if let Some(last) = self.entries.last_mut() {
                *last = flags;
            }
        }
    }

    fn pop(&mut self, count: usize) {
        self.len = self.len.saturating_sub(count);
    }

    fn set(&mut self, flags: KittyKeyboardFlags, mode: u16) {
        let current = self.current();
        let next = match mode {
            1 => flags,
            2 => current.union(flags),
            3 => current.difference(flags),
            _ => return,
        };
        if self.len == 0 {
            self.push(next);
        } else if let Some(top) = self.entries.get_mut(self.len - 1) {
            *top = next;
        }
    }
}

/// Snapshot of active terminal cursor and input protocol modes.
///
/// # Example
///
/// ```
/// use ourio_renderframe_input::TerminalModeState;
///
/// let state = TerminalModeState::default();
/// assert!(!state.alternate_screen);
/// assert!(!state.bracketed_paste);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TerminalModeState {
    /// Whether the alternate screen buffer is active.
    pub alternate_screen: bool,
    /// Active cursor position, shape, blink, and visibility.
    pub cursor: CursorState,
    /// Active Kitty keyboard flags for the current screen buffer.
    pub kitty_flags: KittyKeyboardFlags,
    /// Active xterm `modifyOtherKeys` level.
    pub modify_other_keys: ModifyOtherKeysMode,
    /// Active mouse tracking mode (`1000`/`1002`/`1003`).
    pub mouse_tracking: MouseTrackingMode,
    /// Active mouse wire encoding (`X10` vs SGR `1006`).
    pub mouse_encoding: MouseEncoding,
    /// Whether bracketed paste (`2004`) is enabled.
    pub bracketed_paste: bool,
}

const MAX_CSI_BODY_LEN: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum ParserState {
    #[default]
    Ground,
    Escape,
    Csi,
    CsiIgnore,
    StringBody,
    StringEscape,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SidebandParser {
    state: ParserState,
    buf: [u8; MAX_CSI_BODY_LEN],
    len: u8,
}

impl SidebandParser {
    const fn new() -> Self {
        Self {
            state: ParserState::Ground,
            buf: [0u8; MAX_CSI_BODY_LEN],
            len: 0,
        }
    }
}

impl Default for SidebandParser {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Param {
    Omitted,
    Value(u16),
    Invalid,
}

/// Synchronizes cursor, alternate screen, and input protocol modes across
/// `RenderFrame` headers, sideband CSI/DECSET sequences, and `PaneMirror` updates.
///
/// Maintains separate saved primary/alternate cursor states and per-screen bounded
/// Kitty keyboard flag stacks (`MAX_KITTY_STACK_DEPTH = 16`).
///
/// # Example
///
/// ```
/// use ourio_renderframe::frame::{FrameEncoder, decode_frame};
/// use ourio_renderframe_input::CursorAltScreenTracker;
///
/// let mut enc = FrameEncoder::new(80, 24, 1);
/// enc.set_sideband(b"\x1b[?2004h");
/// let bytes = enc.finish();
/// let frame = decode_frame(&bytes).unwrap();
///
/// let mut tracker = CursorAltScreenTracker::new();
/// let state = tracker.sync_frame(&frame);
/// assert!(state.bracketed_paste);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CursorAltScreenTracker {
    alternate_screen: bool,
    primary_cursor: CursorState,
    alternate_cursor: CursorState,
    saved_primary_cursor: Option<CursorState>,
    dectcem_visible: Option<bool>,
    decscusr_override: Option<(CursorShape, bool)>,
    primary_kitty_stack: KittyFlagStack,
    alternate_kitty_stack: KittyFlagStack,
    modify_other_keys: ModifyOtherKeysMode,
    mouse_tracking: MouseTrackingMode,
    mouse_encoding: MouseEncoding,
    bracketed_paste: bool,
    last_seq: Option<u64>,
    parser: SidebandParser,
}

impl Default for CursorAltScreenTracker {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug, Default)]
struct SidebandCursorOverrides {
    decscusr: Option<(CursorShape, bool)>,
    dectcem_visible: Option<bool>,
}

impl CursorAltScreenTracker {
    /// Create a new tracker initialized on the primary screen with default modes.
    pub const fn new() -> Self {
        Self {
            alternate_screen: false,
            primary_cursor: CursorState {
                x: 0,
                y: 0,
                shape: CursorShape::Default,
                blinking: false,
                visible: true,
            },
            alternate_cursor: CursorState {
                x: 0,
                y: 0,
                shape: CursorShape::Default,
                blinking: false,
                visible: true,
            },
            saved_primary_cursor: None,
            dectcem_visible: None,
            decscusr_override: None,
            primary_kitty_stack: KittyFlagStack {
                entries: [KittyKeyboardFlags::NONE; MAX_KITTY_STACK_DEPTH],
                len: 0,
            },
            alternate_kitty_stack: KittyFlagStack {
                entries: [KittyKeyboardFlags::NONE; MAX_KITTY_STACK_DEPTH],
                len: 0,
            },
            modify_other_keys: ModifyOtherKeysMode::Off,
            mouse_tracking: MouseTrackingMode::Off,
            mouse_encoding: MouseEncoding::X10,
            bracketed_paste: false,
            last_seq: None,
            parser: SidebandParser::new(),
        }
    }

    /// Return the current [`TerminalModeState`] snapshot.
    pub fn state(&self) -> TerminalModeState {
        TerminalModeState {
            alternate_screen: self.alternate_screen,
            cursor: self.active_cursor(),
            kitty_flags: self.active_kitty_stack().current(),
            modify_other_keys: self.modify_other_keys,
            mouse_tracking: self.mouse_tracking,
            mouse_encoding: self.mouse_encoding,
            bracketed_paste: self.bracketed_paste,
        }
    }

    /// Return the saved or current primary-screen [`CursorState`].
    pub const fn primary_cursor(&self) -> CursorState {
        self.primary_cursor
    }

    /// Return the alternate-screen [`CursorState`].
    pub const fn alternate_cursor(&self) -> CursorState {
        self.alternate_cursor
    }

    /// Return the active screen's Kitty keyboard stack depth (`0..=16`).
    pub const fn kitty_stack_depth(&self) -> usize {
        self.active_kitty_stack().depth()
    }

    /// Return the last synchronized `FrameHeader::seq`, if any.
    pub const fn last_seq(&self) -> Option<u64> {
        self.last_seq
    }

    /// Synchronize state from a decoded `RenderFrame` header and sideband bytes.
    pub fn sync_frame(&mut self, frame: &DecodedFrame<'_>) -> TerminalModeState {
        let overrides = self.apply_sideband_inner(frame.sideband);
        let mut cursor = frame.header.cursor;
        if cursor.shape == CursorShape::Default {
            if let Some((shape, blinking)) = self.decscusr_override {
                cursor.shape = shape;
                cursor.blinking = blinking;
            }
        } else if let Some((shape, blinking)) = overrides.decscusr {
            cursor.shape = shape;
            cursor.blinking = blinking;
        }
        if let Some(visible) = overrides.dectcem_visible {
            cursor.visible = visible;
        }
        *self.active_cursor_mut() = cursor;
        self.last_seq = Some(frame.header.seq);
        tracing::trace!(
            seq = frame.header.seq,
            alternate_screen = self.alternate_screen,
            kitty_flags = self.active_kitty_stack().current().bits(),
            "synchronized RenderFrame cursor and mode state"
        );
        self.state()
    }

    /// Synchronize state from a `PaneMirrorSourceMessage::Frame` payload and its
    /// explicit `alternate_screen` flag.
    pub fn sync_mirror_frame(
        &mut self,
        frame: &DecodedFrame<'_>,
        alternate_screen: bool,
    ) -> TerminalModeState {
        if alternate_screen != self.alternate_screen {
            self.set_alternate_screen(alternate_screen, true);
        }
        self.sync_frame(frame)
    }

    /// Parse and apply raw ANSI/CSI sideband bytes without heap allocation.
    pub fn apply_sideband(&mut self, sideband: &[u8]) {
        let _ = self.apply_sideband_inner(sideband);
    }

    fn apply_sideband_inner(&mut self, sideband: &[u8]) -> SidebandCursorOverrides {
        let mut overrides = SidebandCursorOverrides::default();
        for &byte in sideband {
            match self.parser.state {
                ParserState::Ground => {
                    if byte == 0x1b {
                        self.parser.state = ParserState::Escape;
                    }
                }
                ParserState::Escape => match byte {
                    0x1b => {
                        self.parser.state = ParserState::Escape;
                    }
                    b'[' => {
                        self.parser.state = ParserState::Csi;
                        self.parser.len = 0;
                    }
                    b']' | b'P' | b'_' | b'^' | b'X' => {
                        self.parser.state = ParserState::StringBody;
                    }
                    _ => {
                        self.parser.state = ParserState::Ground;
                    }
                },
                ParserState::Csi => match byte {
                    0x18 | 0x1a => {
                        self.parser.state = ParserState::Ground;
                        self.parser.len = 0;
                    }
                    0x1b => {
                        self.parser.state = ParserState::Escape;
                        self.parser.len = 0;
                    }
                    0x7f => {}
                    0x20..=0x3f => {
                        let idx = usize::from(self.parser.len);
                        if let Some(slot) = self.parser.buf.get_mut(idx) {
                            *slot = byte;
                            self.parser.len += 1;
                        } else {
                            self.parser.state = ParserState::CsiIgnore;
                            self.parser.len = 0;
                        }
                    }
                    0x40..=0x7e => {
                        let buf = self.parser.buf;
                        let len = usize::from(self.parser.len);
                        self.parser.state = ParserState::Ground;
                        self.parser.len = 0;
                        if let Some(body) = buf.get(..len) {
                            self.handle_csi(body, byte, &mut overrides);
                        }
                    }
                    _ => {
                        self.parser.state = ParserState::Ground;
                        self.parser.len = 0;
                    }
                },
                ParserState::CsiIgnore => match byte {
                    0x1b => self.parser.state = ParserState::Escape,
                    0x7f | 0x20..=0x3f => {}
                    _ => self.parser.state = ParserState::Ground,
                },
                ParserState::StringBody => match byte {
                    0x07 | 0x18 | 0x1a => self.parser.state = ParserState::Ground,
                    0x1b => self.parser.state = ParserState::StringEscape,
                    _ => {}
                },
                ParserState::StringEscape => match byte {
                    b'\\' | 0x07 | 0x18 | 0x1a => {
                        self.parser.state = ParserState::Ground;
                    }
                    0x1b => self.parser.state = ParserState::StringEscape,
                    _ => self.parser.state = ParserState::StringBody,
                },
            }
        }
        overrides
    }

    fn handle_csi(
        &mut self,
        body: &[u8],
        final_byte: u8,
        overrides: &mut SidebandCursorOverrides,
    ) {
        let Some(&first) = body.first() else {
            return;
        };

        match (first, final_byte) {
            (b'?', b'h') => {
                if let Some(params) = body.get(1..) {
                    self.handle_decset(params, true, overrides);
                }
            }
            (b'?', b'l') => {
                if let Some(params) = body.get(1..) {
                    self.handle_decset(params, false, overrides);
                }
            }
            (b'>', b'u') => {
                let Some(rest) = body.get(1..) else {
                    return;
                };
                let flags_raw = match parse_param(rest) {
                    Param::Omitted => 0,
                    Param::Value(v) => v,
                    Param::Invalid => return,
                };
                let flags = KittyKeyboardFlags::from_bits_truncate(flags_raw as u8);
                self.active_kitty_stack_mut().push(flags);
            }
            (b'<', b'u') => {
                let Some(rest) = body.get(1..) else {
                    return;
                };
                let count = match parse_param(rest) {
                    Param::Omitted => 1,
                    Param::Value(v) => usize::from(v),
                    Param::Invalid => return,
                };
                self.active_kitty_stack_mut().pop(count);
            }
            (b'=', b'u') => {
                let Some(rest) = body.get(1..) else {
                    return;
                };
                let (p1, p2) = parse_two_params(rest);
                let flags_raw = match p1 {
                    Param::Omitted => 0,
                    Param::Value(v) => v,
                    Param::Invalid => return,
                };
                let mode = match p2 {
                    Param::Omitted => 1,
                    Param::Value(v) => v,
                    Param::Invalid => return,
                };
                let flags = KittyKeyboardFlags::from_bits_truncate(flags_raw as u8);
                self.active_kitty_stack_mut().set(flags, mode);
            }
            (b'>', b'm') => {
                let Some(rest) = body.get(1..) else {
                    return;
                };
                let (p1, p2) = parse_two_params(rest);
                if p1 == Param::Value(4) {
                    self.modify_other_keys = match p2 {
                        Param::Omitted | Param::Value(0) => ModifyOtherKeysMode::Off,
                        Param::Value(1) => ModifyOtherKeysMode::Mode1,
                        Param::Value(2) => ModifyOtherKeysMode::Mode2,
                        Param::Value(_) | Param::Invalid => self.modify_other_keys,
                    };
                }
            }
            (_, b'q') if body.last() == Some(&b' ') => {
                let Some(prefix) = body.get(..body.len().saturating_sub(1)) else {
                    return;
                };
                let ps = match parse_param(prefix) {
                    Param::Omitted => 0,
                    Param::Value(v) => v,
                    Param::Invalid => return,
                };
                self.apply_decscusr(ps, overrides);
            }
            _ => {}
        }
    }

    fn handle_decset(
        &mut self,
        params: &[u8],
        enable: bool,
        overrides: &mut SidebandCursorOverrides,
    ) {
        if params.iter().any(|&b| !b.is_ascii_digit() && b != b';') {
            return;
        }
        let mut idx = 0usize;
        while idx <= params.len() {
            let mut end = idx;
            while let Some(&b) = params.get(end) {
                if b == b';' {
                    break;
                }
                end += 1;
            }
            if let Some(part) = params.get(idx..end)
                && let Param::Value(code) = parse_param(part)
            {
                match code {
                    1049 => self.set_alternate_screen(enable, true),
                    1047 | 47 => self.set_alternate_screen(enable, false),
                    1000 => {
                        if enable {
                            self.mouse_tracking = MouseTrackingMode::X10;
                        } else if self.mouse_tracking == MouseTrackingMode::X10 {
                            self.mouse_tracking = MouseTrackingMode::Off;
                        }
                    }
                    1002 => {
                        if enable {
                            self.mouse_tracking = MouseTrackingMode::ButtonEvent;
                        } else if self.mouse_tracking == MouseTrackingMode::ButtonEvent {
                            self.mouse_tracking = MouseTrackingMode::Off;
                        }
                    }
                    1003 => {
                        if enable {
                            self.mouse_tracking = MouseTrackingMode::AnyEvent;
                        } else if self.mouse_tracking == MouseTrackingMode::AnyEvent {
                            self.mouse_tracking = MouseTrackingMode::Off;
                        }
                    }
                    1006 => {
                        self.mouse_encoding = if enable {
                            MouseEncoding::Sgr
                        } else {
                            MouseEncoding::X10
                        };
                    }
                    2004 => self.bracketed_paste = enable,
                    25 => {
                        self.dectcem_visible = Some(enable);
                        self.primary_cursor.visible = enable;
                        self.alternate_cursor.visible = enable;
                        overrides.dectcem_visible = Some(enable);
                    }
                    _ => {}
                }
            }
            if end >= params.len() {
                break;
            }
            idx = end + 1;
        }
    }

    fn set_alternate_screen(&mut self, enable: bool, save_restore_cursor: bool) {
        if enable {
            if !self.alternate_screen {
                if save_restore_cursor {
                    self.saved_primary_cursor = Some(self.primary_cursor);
                }
                self.alternate_screen = true;
            }
        } else if self.alternate_screen {
            self.alternate_screen = false;
            if save_restore_cursor && let Some(saved) = self.saved_primary_cursor.take() {
                self.primary_cursor = CursorState {
                    visible: self.dectcem_visible.unwrap_or(saved.visible),
                    ..saved
                };
            }
        }
    }

    fn apply_decscusr(&mut self, ps: u16, overrides: &mut SidebandCursorOverrides) {
        if ps == 0 {
            self.decscusr_override = None;
            let cursor = self.active_cursor_mut();
            cursor.shape = CursorShape::Default;
            cursor.blinking = false;
            overrides.decscusr = Some((CursorShape::Default, false));
            return;
        }
        let (shape, blinking) = match ps {
            1 => (CursorShape::Block, true),
            2 => (CursorShape::Block, false),
            3 => (CursorShape::Underline, true),
            4 => (CursorShape::Underline, false),
            5 => (CursorShape::Beam, true),
            6 => (CursorShape::Beam, false),
            _ => return,
        };
        self.decscusr_override = Some((shape, blinking));
        let cursor = self.active_cursor_mut();
        cursor.shape = shape;
        cursor.blinking = blinking;
        overrides.decscusr = Some((shape, blinking));
    }

    const fn active_cursor(&self) -> CursorState {
        if self.alternate_screen {
            self.alternate_cursor
        } else {
            self.primary_cursor
        }
    }

    fn active_cursor_mut(&mut self) -> &mut CursorState {
        if self.alternate_screen {
            &mut self.alternate_cursor
        } else {
            &mut self.primary_cursor
        }
    }

    const fn active_kitty_stack(&self) -> &KittyFlagStack {
        if self.alternate_screen {
            &self.alternate_kitty_stack
        } else {
            &self.primary_kitty_stack
        }
    }

    fn active_kitty_stack_mut(&mut self) -> &mut KittyFlagStack {
        if self.alternate_screen {
            &mut self.alternate_kitty_stack
        } else {
            &mut self.primary_kitty_stack
        }
    }
}

fn parse_param(bytes: &[u8]) -> Param {
    if bytes.is_empty() {
        return Param::Omitted;
    }
    let mut acc = 0u16;
    for &b in bytes {
        if !b.is_ascii_digit() {
            return Param::Invalid;
        }
        let Some(next) = acc
            .checked_mul(10)
            .and_then(|v| v.checked_add(u16::from(b - b'0')))
        else {
            return Param::Invalid;
        };
        acc = next;
    }
    Param::Value(acc)
}

fn parse_two_params(bytes: &[u8]) -> (Param, Param) {
    match bytes.iter().position(|&b| b == b';') {
        Some(sep) => {
            let p1 = bytes.get(..sep).map_or(Param::Invalid, parse_param);
            let p2 = bytes.get(sep + 1..).map_or(Param::Invalid, parse_param);
            (p1, p2)
        }
        None => (parse_param(bytes), Param::Omitted),
    }
}
