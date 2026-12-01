//! Allocation-free keyboard encoder supporting the Kitty keyboard protocol,
//! xterm `modifyOtherKeys`, and legacy VT/xterm escape sequences.
//!
//! # Example
//!
//! ```
//! use ourio_renderframe_input::{
//!     KeyEvent, KeyModifiers, KittyKeyboardFlags, LogicalKey, TerminalModeState,
//!     encode_key,
//! };
//!
//! let mut modes = TerminalModeState::default();
//! modes.kitty_flags = KittyKeyboardFlags::DISAMBIGUATE;
//! let ev = KeyEvent::press(LogicalKey::Char('a'), KeyModifiers::CTRL);
//! let encoded = encode_key(&ev, &modes).unwrap();
//! assert_eq!(encoded.as_bytes(), b"\x1b[97;5u");
//! ```

use crate::cursor_state::TerminalModeState;
use crate::error::InputError;
use crate::stack_writer::StackWriter;

/// Maximum encoded byte length stored in [`StackEncodedInput`].
pub const MAX_KEY_ENCODED_LEN: usize = 64;

/// Keyboard modifier bitflags matching the Kitty keyboard protocol bit layout.
///
/// # Example
///
/// ```
/// use ourio_renderframe_input::KeyModifiers;
///
/// let mods = KeyModifiers::CTRL.union(KeyModifiers::SHIFT);
/// assert!(mods.contains(KeyModifiers::CTRL));
/// assert_eq!(mods.kitty_param(), 6);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct KeyModifiers(u8);

impl KeyModifiers {
    /// No modifiers active.
    pub const NONE: Self = Self(0);
    /// Shift modifier (`1 << 0`).
    pub const SHIFT: Self = Self(1 << 0);
    /// Alt / Meta modifier (`1 << 1`).
    pub const ALT: Self = Self(1 << 1);
    /// Control modifier (`1 << 2`).
    pub const CTRL: Self = Self(1 << 2);
    /// Super / Logo modifier (`1 << 3`).
    pub const SUPER: Self = Self(1 << 3);
    /// Caps Lock state (`1 << 6`, Kitty bit 6).
    pub const CAPS_LOCK: Self = Self(1 << 6);
    /// Num Lock state (`1 << 7`, Kitty bit 7).
    pub const NUM_LOCK: Self = Self(1 << 7);

    /// Construct modifiers from raw bits, masking unknown bits.
    pub const fn from_bits_truncate(bits: u8) -> Self {
        Self(bits & 0b1100_1111)
    }

    /// Return the raw modifier bitmask.
    pub const fn bits(self) -> u8 {
        self.0
    }

    /// Return `true` when no modifiers are set.
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// Return `true` when all bits in `other` are present in `self`.
    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    /// Return the bitwise union of `self` and `other`.
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    /// Return the Kitty protocol modifier parameter (`1 + bits`).
    pub const fn kitty_param(self) -> u16 {
        1 + (self.0 as u16)
    }

    /// Return the legacy/xterm modifier parameter (`1 + (SHIFT|ALT|CTRL|SUPER)`).
    pub const fn xterm_param(self) -> u8 {
        1 + (self.0 & 0x0f)
    }

    /// Return `true` if `CTRL`, `ALT`, or `SUPER` is held.
    pub const fn has_non_shift_mods(self) -> bool {
        (self.0 & (Self::ALT.0 | Self::CTRL.0 | Self::SUPER.0)) != 0
    }

    /// Return `self` with lock state bits (`CAPS_LOCK`, `NUM_LOCK`) cleared.
    pub const fn without_locks(self) -> Self {
        Self(self.0 & 0x0f)
    }

    /// Return `true` if any action modifier (`SHIFT`, `ALT`, `CTRL`, or `SUPER`) is held.
    pub const fn has_action_mods(self) -> bool {
        (self.0 & 0x0f) != 0
    }
}

/// Keyboard event transition kind.
///
/// # Example
///
/// ```
/// use ourio_renderframe_input::KeyEventKind;
///
/// assert_eq!(KeyEventKind::Press.kitty_event_type(), 1);
/// assert_eq!(KeyEventKind::Repeat.kitty_event_type(), 2);
/// assert_eq!(KeyEventKind::Release.kitty_event_type(), 3);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum KeyEventKind {
    /// Initial key press (`1`).
    #[default]
    Press,
    /// Auto-repeat key event (`2`).
    Repeat,
    /// Key release event (`3`).
    Release,
}

impl KeyEventKind {
    /// Return the Kitty keyboard protocol event type integer (`1`, `2`, or `3`).
    pub const fn kitty_event_type(self) -> u8 {
        match self {
            Self::Press => 1,
            Self::Repeat => 2,
            Self::Release => 3,
        }
    }
}

/// Logical key identifier independent of physical scancode.
///
/// # Example
///
/// ```
/// use ourio_renderframe_input::LogicalKey;
///
/// assert_eq!(LogicalKey::Enter.kitty_codepoint(), Some(13));
/// assert_eq!(LogicalKey::Char('a').kitty_codepoint(), Some(97));
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogicalKey {
    /// Unicode character key.
    Char(char),
    /// Enter / Return key.
    Enter,
    /// Tab key.
    Tab,
    /// Backspace key.
    Backspace,
    /// Escape key.
    Escape,
    /// Up arrow.
    Up,
    /// Down arrow.
    Down,
    /// Left arrow.
    Left,
    /// Right arrow.
    Right,
    /// Home key.
    Home,
    /// End key.
    End,
    /// Insert key.
    Insert,
    /// Delete key.
    Delete,
    /// Page Up key.
    PageUp,
    /// Page Down key.
    PageDown,
    /// Function key (`1..=12`).
    F(u8),
}

impl LogicalKey {
    /// Return the Kitty/CSI-u Unicode codepoint for keys encoded with terminator `u`.
    pub const fn kitty_codepoint(self) -> Option<u32> {
        match self {
            Self::Char(ch) => Some(ch as u32),
            Self::Enter => Some(13),
            Self::Tab => Some(9),
            Self::Backspace => Some(127),
            Self::Escape => Some(27),
            _ => None,
        }
    }
}

/// Keyboard input event to encode for a terminal pane.
///
/// # Example
///
/// ```
/// use ourio_renderframe_input::{KeyEvent, KeyEventKind, KeyModifiers, LogicalKey};
///
/// let ev = KeyEvent::press(LogicalKey::Tab, KeyModifiers::SHIFT);
/// assert_eq!(ev.kind, KeyEventKind::Press);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyEvent<'a> {
    /// Logical key pressed, repeated, or released.
    pub key: LogicalKey,
    /// Active modifier bitmask.
    pub modifiers: KeyModifiers,
    /// Press, repeat, or release transition.
    pub kind: KeyEventKind,
    /// Optional shifted key representation for `REPORT_ALTERNATES`.
    pub shifted_key: Option<char>,
    /// Optional base-layout key representation for `REPORT_ALTERNATES`.
    pub base_key: Option<char>,
    /// Optional UTF-8 text produced by the key event.
    pub text: Option<&'a str>,
}

impl<'a> KeyEvent<'a> {
    /// Construct a [`KeyEventKind::Press`] event with no alternate keys or text.
    pub const fn press(key: LogicalKey, modifiers: KeyModifiers) -> Self {
        Self {
            key,
            modifiers,
            kind: KeyEventKind::Press,
            shifted_key: None,
            base_key: None,
            text: None,
        }
    }
}

/// Kitty keyboard protocol progressive enhancement flags.
///
/// # Example
///
/// ```
/// use ourio_renderframe_input::KittyKeyboardFlags;
///
/// let flags = KittyKeyboardFlags::DISAMBIGUATE.union(KittyKeyboardFlags::REPORT_EVENTS);
/// assert_eq!(flags.bits(), 3);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct KittyKeyboardFlags(u8);

impl KittyKeyboardFlags {
    /// Legacy keyboard mode (`0`).
    pub const NONE: Self = Self(0);
    /// Disambiguate escape codes (`1 << 0`).
    pub const DISAMBIGUATE: Self = Self(1 << 0);
    /// Report key repeat and release event types (`1 << 1`).
    pub const REPORT_EVENTS: Self = Self(1 << 1);
    /// Report shifted and base-layout alternate keys (`1 << 2`).
    pub const REPORT_ALTERNATES: Self = Self(1 << 2);
    /// Report all keys as escape codes (`1 << 3`).
    pub const REPORT_ALL_KEYS: Self = Self(1 << 3);
    /// Report associated UTF-8 text codepoints (`1 << 4`).
    pub const REPORT_TEXT: Self = Self(1 << 4);

    /// Construct flags from raw bits, masking to bits `0..=4`.
    pub const fn from_bits_truncate(bits: u8) -> Self {
        Self(bits & 0x1f)
    }

    /// Return the raw flag bits.
    pub const fn bits(self) -> u8 {
        self.0
    }

    /// Return `true` when no Kitty keyboard flags are enabled.
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// Return `true` when all bits in `other` are set in `self`.
    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    /// Return the bitwise union of `self` and `other`.
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    /// Return `self` with all bits in `other` cleared.
    pub const fn difference(self, other: Self) -> Self {
        Self(self.0 & !other.0)
    }
}

/// xterm `modifyOtherKeys` mode (`CSI > 4 ; mode m`).
///
/// # Example
///
/// ```
/// use ourio_renderframe_input::ModifyOtherKeysMode;
///
/// assert_eq!(ModifyOtherKeysMode::default(), ModifyOtherKeysMode::Off);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ModifyOtherKeysMode {
    /// Disabled (`0`).
    #[default]
    Off,
    /// Mode 1: encode modified keys that lack standard legacy encodings (`1`).
    Mode1,
    /// Mode 2: encode all modified keys via `CSI 27 ; mod ; code ~` (`2`).
    Mode2,
}

/// Fixed 64-byte stack buffer holding an encoded keyboard input sequence.
///
/// # Example
///
/// ```
/// use ourio_renderframe_input::StackEncodedInput;
///
/// let input = StackEncodedInput::from_slice(b"\x1b[27u").unwrap();
/// assert_eq!(input.as_bytes(), b"\x1b[27u");
/// assert_eq!(input.len(), 5);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StackEncodedInput {
    buf: [u8; MAX_KEY_ENCODED_LEN],
    len: u8,
}

impl StackEncodedInput {
    /// Return an empty encoded input buffer.
    pub const fn empty() -> Self {
        Self {
            buf: [0u8; MAX_KEY_ENCODED_LEN],
            len: 0,
        }
    }

    /// Copy `bytes` into a fixed inline stack buffer.
    pub fn from_slice(bytes: &[u8]) -> Result<Self, InputError> {
        if bytes.len() > MAX_KEY_ENCODED_LEN {
            return Err(InputError::BufferTooSmall {
                required: bytes.len(),
                capacity: MAX_KEY_ENCODED_LEN,
            });
        }
        let mut out = Self::empty();
        if let Some(dst) = out.buf.get_mut(..bytes.len()) {
            dst.copy_from_slice(bytes);
            out.len = bytes.len() as u8;
        }
        Ok(out)
    }

    /// Return the encoded byte slice.
    pub fn as_bytes(&self) -> &[u8] {
        self.buf.get(..usize::from(self.len)).unwrap_or(&[])
    }

    /// Return the number of encoded bytes.
    pub const fn len(&self) -> usize {
        self.len as usize
    }

    /// Return `true` when zero bytes were encoded.
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }
}

/// Encode `event` into a [`StackEncodedInput`] without heap allocation.
///
/// # Example
///
/// ```
/// use ourio_renderframe_input::{
///     KeyEvent, KeyModifiers, LogicalKey, TerminalModeState, encode_key,
/// };
///
/// let ev = KeyEvent::press(LogicalKey::Char('c'), KeyModifiers::CTRL);
/// let out = encode_key(&ev, &TerminalModeState::default()).unwrap();
/// assert_eq!(out.as_bytes(), b"\x03");
/// ```
pub fn encode_key(
    event: &KeyEvent<'_>,
    modes: &TerminalModeState,
) -> Result<StackEncodedInput, InputError> {
    let mut out = StackEncodedInput::empty();
    let len = encode_key_into(event, modes, &mut out.buf)?;
    out.len = len as u8;
    Ok(out)
}

/// Encode `event` directly into `out` without any heap allocation.
///
/// Returns the number of bytes written (`0` if the event is suppressed, such as
/// a key release when [`KittyKeyboardFlags::REPORT_EVENTS`] is not enabled).
///
/// # Example
///
/// ```
/// use ourio_renderframe_input::{
///     KeyEvent, KeyModifiers, LogicalKey, TerminalModeState, encode_key_into,
/// };
///
/// let mut buf = [0u8; 64];
/// let ev = KeyEvent::press(LogicalKey::Enter, KeyModifiers::NONE);
/// let n = encode_key_into(&ev, &TerminalModeState::default(), &mut buf).unwrap();
/// assert_eq!(&buf[..n], b"\r");
/// ```
pub fn encode_key_into(
    event: &KeyEvent<'_>,
    modes: &TerminalModeState,
    out: &mut [u8; MAX_KEY_ENCODED_LEN],
) -> Result<usize, InputError> {
    let kitty = modes.kitty_flags;
    if event.kind == KeyEventKind::Release {
        if !kitty.contains(KittyKeyboardFlags::REPORT_EVENTS) {
            return Ok(0);
        }
        if !kitty.contains(KittyKeyboardFlags::REPORT_ALL_KEYS)
            && !event.modifiers.has_action_mods()
            && matches!(
                event.key,
                LogicalKey::Enter | LogicalKey::Tab | LogicalKey::Backspace
            )
        {
            return Ok(0);
        }
    }

    let mut w = StackWriter::new(out);
    if !kitty.is_empty() && should_use_kitty(event, kitty) {
        encode_kitty(event, kitty, &mut w)?;
        return Ok(w.len());
    }

    if kitty.is_empty() && should_use_modify_other_keys(event, modes.modify_other_keys) {
        encode_modify_other_keys(event, &mut w)?;
        return Ok(w.len());
    }

    encode_legacy(event, &mut w)?;
    Ok(w.len())
}

fn should_use_kitty(event: &KeyEvent<'_>, flags: KittyKeyboardFlags) -> bool {
    if flags.contains(KittyKeyboardFlags::REPORT_ALL_KEYS) {
        return true;
    }
    if flags.contains(KittyKeyboardFlags::REPORT_EVENTS)
        && event.kind == KeyEventKind::Release
    {
        return true;
    }
    if flags.contains(KittyKeyboardFlags::REPORT_EVENTS)
        && event.kind == KeyEventKind::Repeat
        && event.key.kitty_codepoint().is_none()
    {
        return true;
    }
    if !flags.contains(KittyKeyboardFlags::DISAMBIGUATE) {
        return false;
    }
    match event.key {
        LogicalKey::Escape | LogicalKey::F(1..=4) => true,
        LogicalKey::Enter | LogicalKey::Tab | LogicalKey::Backspace => {
            event.modifiers.has_action_mods()
        }
        LogicalKey::Char(_) => event.modifiers.has_non_shift_mods(),
        _ => event.modifiers.has_action_mods(),
    }
}

fn is_kitty_text_char(c: char) -> bool {
    !(c < '\x20' || ('\x7f'..='\u{9f}').contains(&c))
}

fn encode_kitty(
    event: &KeyEvent<'_>,
    flags: KittyKeyboardFlags,
    w: &mut StackWriter<'_>,
) -> Result<(), InputError> {
    let report_all = flags.contains(KittyKeyboardFlags::REPORT_ALL_KEYS);
    let report_events = flags.contains(KittyKeyboardFlags::REPORT_EVENTS);
    let report_alternates = flags.contains(KittyKeyboardFlags::REPORT_ALTERNATES);
    let report_text = flags.contains(KittyKeyboardFlags::REPORT_TEXT)
        && event.kind != KeyEventKind::Release;
    let has_event_type = report_events && event.kind != KeyEventKind::Press;
    let effective_mods =
        if report_all || event.modifiers.has_action_mods() || has_event_type {
            event.modifiers
        } else {
            event.modifiers.without_locks()
        };
    let has_mods = !effective_mods.is_empty() || has_event_type;
    let has_text = report_text
        && event
            .text
            .is_some_and(|t| t.chars().any(is_kitty_text_char));

    if let Some(cp) = event.key.kitty_codepoint() {
        let base_cp = match event.key {
            LogicalKey::Char(ch) => ch.to_lowercase().next().unwrap_or(ch) as u32,
            _ => cp,
        };
        w.push_bytes(b"\x1b[")?;
        w.push_u32(base_cp)?;
        if report_alternates {
            let shifted = if event.modifiers.contains(KeyModifiers::SHIFT) {
                event.shifted_key.filter(|&s| (s as u32) != base_cp)
            } else {
                None
            };
            if let Some(shifted) = shifted {
                w.push_byte(b':')?;
                w.push_u32(shifted as u32)?;
                if let Some(base) = event.base_key {
                    w.push_byte(b':')?;
                    w.push_u32(base as u32)?;
                }
            } else if let Some(base) = event.base_key {
                w.push_bytes(b"::")?;
                w.push_u32(base as u32)?;
            }
        }
        if has_mods || has_text {
            w.push_byte(b';')?;
            w.push_u32(u32::from(effective_mods.kitty_param()))?;
            if has_event_type {
                w.push_byte(b':')?;
                w.push_u32(u32::from(event.kind.kitty_event_type()))?;
            }
        }
        if has_text && let Some(text) = event.text {
            w.push_byte(b';')?;
            let mut first = true;
            for ch in text.chars().filter(|&c| is_kitty_text_char(c)) {
                if !first {
                    w.push_byte(b':')?;
                }
                first = false;
                w.push_u32(ch as u32)?;
            }
        }
        w.push_byte(b'u')
    } else {
        encode_functional_csi(
            event.key,
            effective_mods.kitty_param(),
            has_mods,
            has_event_type.then(|| event.kind.kitty_event_type()),
            true,
            w,
        )
    }
}

fn should_use_modify_other_keys(event: &KeyEvent<'_>, mode: ModifyOtherKeysMode) -> bool {
    if mode == ModifyOtherKeysMode::Off || !event.modifiers.has_action_mods() {
        return false;
    }
    match (mode, event.key) {
        (ModifyOtherKeysMode::Mode1, LogicalKey::Enter | LogicalKey::Tab) => true,
        (ModifyOtherKeysMode::Mode1, LogicalKey::Backspace | LogicalKey::Escape) => true,
        (ModifyOtherKeysMode::Mode1, LogicalKey::Char(ch)) => {
            event.modifiers.contains(KeyModifiers::CTRL)
                && (event.modifiers.contains(KeyModifiers::SHIFT)
                    || !ch.is_ascii_alphabetic())
        }
        (ModifyOtherKeysMode::Mode2, LogicalKey::Char(_)) => {
            event.modifiers.has_non_shift_mods()
        }
        (
            ModifyOtherKeysMode::Mode2,
            LogicalKey::Enter
            | LogicalKey::Tab
            | LogicalKey::Backspace
            | LogicalKey::Escape,
        ) => true,
        _ => false,
    }
}

fn encode_modify_other_keys(
    event: &KeyEvent<'_>,
    w: &mut StackWriter<'_>,
) -> Result<(), InputError> {
    let cp = match event.key {
        LogicalKey::Char(ch) if event.modifiers.contains(KeyModifiers::SHIFT) => {
            u32::from(event.shifted_key.unwrap_or(ch))
        }
        other => other.kitty_codepoint().ok_or(InputError::UnsupportedKey)?,
    };
    w.push_bytes(b"\x1b[27;")?;
    w.push_u32(u32::from(event.modifiers.xterm_param()))?;
    w.push_byte(b';')?;
    w.push_u32(cp)?;
    w.push_byte(b'~')
}

fn encode_legacy(
    event: &KeyEvent<'_>,
    w: &mut StackWriter<'_>,
) -> Result<(), InputError> {
    let mods = event.modifiers.without_locks();
    match event.key {
        LogicalKey::Char(ch) => {
            if mods.contains(KeyModifiers::CTRL) {
                let ctrl_byte = mods
                    .contains(KeyModifiers::SHIFT)
                    .then_some(event.shifted_key)
                    .flatten()
                    .and_then(ascii_ctrl_byte)
                    .or_else(|| ascii_ctrl_byte(ch));
                if let Some(byte) = ctrl_byte {
                    if mods.contains(KeyModifiers::ALT) {
                        w.push_byte(0x1b)?;
                    }
                    return w.push_byte(byte);
                }
            }
            if mods.contains(KeyModifiers::ALT) {
                w.push_byte(0x1b)?;
            }
            if !mods.contains(KeyModifiers::CTRL)
                && !mods.contains(KeyModifiers::SUPER)
                && let Some(text) = event.text.filter(|t| !t.is_empty())
            {
                return w.push_bytes(text.as_bytes());
            }
            let out_ch = if mods.contains(KeyModifiers::SHIFT) {
                event.shifted_key.unwrap_or(ch)
            } else {
                ch
            };
            let mut utf8 = [0u8; 4];
            let s = out_ch.encode_utf8(&mut utf8);
            w.push_bytes(s.as_bytes())
        }
        LogicalKey::Enter => {
            if mods.contains(KeyModifiers::ALT) {
                w.push_byte(0x1b)?;
            }
            w.push_byte(b'\r')
        }
        LogicalKey::Tab => {
            if mods.contains(KeyModifiers::SHIFT) {
                w.push_bytes(b"\x1b[Z")
            } else {
                if mods.contains(KeyModifiers::ALT) {
                    w.push_byte(0x1b)?;
                }
                w.push_byte(b'\t')
            }
        }
        LogicalKey::Backspace => {
            if mods.contains(KeyModifiers::ALT) {
                w.push_byte(0x1b)?;
            }
            if mods.contains(KeyModifiers::CTRL) {
                w.push_byte(0x08)
            } else {
                w.push_byte(0x7f)
            }
        }
        LogicalKey::Escape => w.push_byte(0x1b),
        other => encode_functional_csi(
            other,
            u16::from(mods.xterm_param()),
            !mods.is_empty(),
            None,
            false,
            w,
        ),
    }
}

fn encode_functional_csi(
    key: LogicalKey,
    mod_param: u16,
    has_mods: bool,
    event_type: Option<u8>,
    kitty_mode: bool,
    w: &mut StackWriter<'_>,
) -> Result<(), InputError> {
    enum FuncSeq {
        Letter(u8),
        Tilde(u8),
        Ss3OrCsi(u8),
    }
    let seq = match key {
        LogicalKey::Up => FuncSeq::Letter(b'A'),
        LogicalKey::Down => FuncSeq::Letter(b'B'),
        LogicalKey::Right => FuncSeq::Letter(b'C'),
        LogicalKey::Left => FuncSeq::Letter(b'D'),
        LogicalKey::Home => FuncSeq::Letter(b'H'),
        LogicalKey::End => FuncSeq::Letter(b'F'),
        LogicalKey::Insert => FuncSeq::Tilde(2),
        LogicalKey::Delete => FuncSeq::Tilde(3),
        LogicalKey::PageUp => FuncSeq::Tilde(5),
        LogicalKey::PageDown => FuncSeq::Tilde(6),
        LogicalKey::F(1) if kitty_mode => FuncSeq::Letter(b'P'),
        LogicalKey::F(2) if kitty_mode => FuncSeq::Letter(b'Q'),
        LogicalKey::F(3) if kitty_mode => FuncSeq::Tilde(13),
        LogicalKey::F(4) if kitty_mode => FuncSeq::Letter(b'S'),
        LogicalKey::F(1) => FuncSeq::Ss3OrCsi(b'P'),
        LogicalKey::F(2) => FuncSeq::Ss3OrCsi(b'Q'),
        LogicalKey::F(3) => FuncSeq::Ss3OrCsi(b'R'),
        LogicalKey::F(4) => FuncSeq::Ss3OrCsi(b'S'),
        LogicalKey::F(5) => FuncSeq::Tilde(15),
        LogicalKey::F(6) => FuncSeq::Tilde(17),
        LogicalKey::F(7) => FuncSeq::Tilde(18),
        LogicalKey::F(8) => FuncSeq::Tilde(19),
        LogicalKey::F(9) => FuncSeq::Tilde(20),
        LogicalKey::F(10) => FuncSeq::Tilde(21),
        LogicalKey::F(11) => FuncSeq::Tilde(23),
        LogicalKey::F(12) => FuncSeq::Tilde(24),
        _ => return Err(InputError::UnsupportedKey),
    };

    match seq {
        FuncSeq::Letter(final_b) => {
            w.push_bytes(b"\x1b[")?;
            if has_mods {
                w.push_bytes(b"1;")?;
                w.push_u32(u32::from(mod_param))?;
                if let Some(et) = event_type {
                    w.push_byte(b':')?;
                    w.push_u32(u32::from(et))?;
                }
            }
            w.push_byte(final_b)
        }
        FuncSeq::Ss3OrCsi(final_b) => {
            if has_mods {
                w.push_bytes(b"\x1b[1;")?;
                w.push_u32(u32::from(mod_param))?;
                if let Some(et) = event_type {
                    w.push_byte(b':')?;
                    w.push_u32(u32::from(et))?;
                }
                w.push_byte(final_b)
            } else {
                w.push_bytes(b"\x1bO")?;
                w.push_byte(final_b)
            }
        }
        FuncSeq::Tilde(num) => {
            w.push_bytes(b"\x1b[")?;
            w.push_u32(u32::from(num))?;
            if has_mods {
                w.push_byte(b';')?;
                w.push_u32(u32::from(mod_param))?;
                if let Some(et) = event_type {
                    w.push_byte(b':')?;
                    w.push_u32(u32::from(et))?;
                }
            }
            w.push_byte(b'~')
        }
    }
}

const fn ascii_ctrl_byte(ch: char) -> Option<u8> {
    match ch {
        'a'..='z' => Some((ch as u8) - b'a' + 1),
        'A'..='Z' => Some((ch as u8) - b'A' + 1),
        '@' | ' ' | '2' => Some(0x00),
        '[' | '3' => Some(0x1b),
        '\\' | '4' => Some(0x1c),
        ']' | '5' => Some(0x1d),
        '^' | '~' | '6' => Some(0x1e),
        '_' | '/' | '7' => Some(0x1f),
        '?' | '8' => Some(0x7f),
        _ => None,
    }
}
