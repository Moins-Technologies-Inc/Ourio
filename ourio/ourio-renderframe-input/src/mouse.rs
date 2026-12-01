//! Allocation-free SGR (`1006`) and X10/normal mouse input encoder.
//!
//! # Example
//!
//! ```
//! use ourio_renderframe_input::{
//!     KeyModifiers, MouseButton, MouseEncoding, MouseEventKind, MouseInputEvent,
//!     MouseTrackingMode, TerminalModeState, encode_mouse,
//! };
//!
//! let mut modes = TerminalModeState::default();
//! modes.mouse_tracking = MouseTrackingMode::ButtonEvent;
//! modes.mouse_encoding = MouseEncoding::Sgr;
//! let ev = MouseInputEvent {
//!     kind: MouseEventKind::Press,
//!     button: MouseButton::Left,
//!     modifiers: KeyModifiers::NONE,
//!     col: 0,
//!     row: 0,
//! };
//! let encoded = encode_mouse(&ev, &modes).unwrap();
//! assert_eq!(encoded.as_bytes(), b"\x1b[<0;1;1M");
//! ```

use crate::cursor_state::{MouseEncoding, MouseTrackingMode, TerminalModeState};
use crate::error::InputError;
use crate::keyboard::KeyModifiers;
use crate::stack_writer::StackWriter;

/// Maximum encoded byte length stored in [`StackEncodedMouse`].
pub const MAX_MOUSE_ENCODED_LEN: usize = 32;

/// Mouse button identifier.
///
/// # Example
///
/// ```
/// use ourio_renderframe_input::MouseButton;
///
/// assert_eq!(MouseButton::Left, MouseButton::Left);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MouseButton {
    /// Primary / left button (`0`).
    Left,
    /// Middle / wheel button (`1`).
    Middle,
    /// Secondary / right button (`2`).
    Right,
    /// No button held (`3`).
    #[default]
    None,
}

impl MouseButton {
    const fn base_code(self) -> u8 {
        match self {
            Self::Left => 0,
            Self::Middle => 1,
            Self::Right => 2,
            Self::None => 3,
        }
    }
}

/// Mouse input transition or wheel action.
///
/// # Example
///
/// ```
/// use ourio_renderframe_input::MouseEventKind;
///
/// assert_ne!(MouseEventKind::Press, MouseEventKind::Release);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseEventKind {
    /// Button pressed.
    Press,
    /// Button released.
    Release,
    /// Pointer moved while a button is held.
    Drag,
    /// Pointer moved with no button held.
    Motion,
    /// Vertical scroll wheel up.
    WheelUp,
    /// Vertical scroll wheel down.
    WheelDown,
    /// Horizontal scroll wheel left.
    WheelLeft,
    /// Horizontal scroll wheel right.
    WheelRight,
}

/// Mouse event in 0-based cell coordinates.
///
/// # Example
///
/// ```
/// use ourio_renderframe_input::{
///     KeyModifiers, MouseButton, MouseEventKind, MouseInputEvent,
/// };
///
/// let ev = MouseInputEvent {
///     kind: MouseEventKind::WheelDown,
///     button: MouseButton::None,
///     modifiers: KeyModifiers::NONE,
///     col: 4,
///     row: 2,
/// };
/// assert_eq!(ev.col, 4);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MouseInputEvent {
    /// Event kind (press, release, drag, motion, or wheel).
    pub kind: MouseEventKind,
    /// Associated mouse button.
    pub button: MouseButton,
    /// Active keyboard modifiers.
    pub modifiers: KeyModifiers,
    /// 0-based column coordinate.
    pub col: u16,
    /// 0-based row coordinate.
    pub row: u16,
}

/// Fixed 32-byte stack buffer holding an encoded mouse sequence.
///
/// # Example
///
/// ```
/// use ourio_renderframe_input::StackEncodedMouse;
///
/// let empty = StackEncodedMouse::empty();
/// assert!(empty.is_empty());
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StackEncodedMouse {
    buf: [u8; MAX_MOUSE_ENCODED_LEN],
    len: u8,
}

impl StackEncodedMouse {
    /// Return an empty mouse sequence buffer.
    pub const fn empty() -> Self {
        Self {
            buf: [0u8; MAX_MOUSE_ENCODED_LEN],
            len: 0,
        }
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

/// Encode `event` into a [`StackEncodedMouse`] without heap allocation.
///
/// # Example
///
/// ```
/// use ourio_renderframe_input::{
///     KeyModifiers, MouseButton, MouseEncoding, MouseEventKind, MouseInputEvent,
///     MouseTrackingMode, TerminalModeState, encode_mouse,
/// };
///
/// let mut modes = TerminalModeState::default();
/// modes.mouse_tracking = MouseTrackingMode::X10;
/// modes.mouse_encoding = MouseEncoding::Sgr;
/// let ev = MouseInputEvent {
///     kind: MouseEventKind::Release,
///     button: MouseButton::Left,
///     modifiers: KeyModifiers::NONE,
///     col: 2,
///     row: 3,
/// };
/// assert_eq!(encode_mouse(&ev, &modes).unwrap().as_bytes(), b"\x1b[<0;3;4m");
/// ```
pub fn encode_mouse(
    event: &MouseInputEvent,
    modes: &TerminalModeState,
) -> Result<StackEncodedMouse, InputError> {
    let mut out = StackEncodedMouse::empty();
    let len = encode_mouse_into(event, modes, &mut out.buf)?;
    out.len = len as u8;
    Ok(out)
}

/// Encode `event` directly into `out` without any heap allocation.
///
/// Returns `Ok(0)` when mouse tracking is off or the event kind is filtered out by
/// the active [`MouseTrackingMode`]. Coordinates are converted to clamped 1-based cells.
///
/// # Example
///
/// ```
/// use ourio_renderframe_input::{
///     KeyModifiers, MouseButton, MouseEncoding, MouseEventKind, MouseInputEvent,
///     MouseTrackingMode, TerminalModeState, encode_mouse_into,
/// };
///
/// let mut modes = TerminalModeState::default();
/// modes.mouse_tracking = MouseTrackingMode::AnyEvent;
/// modes.mouse_encoding = MouseEncoding::Sgr;
/// let ev = MouseInputEvent {
///     kind: MouseEventKind::Motion,
///     button: MouseButton::None,
///     modifiers: KeyModifiers::NONE,
///     col: 1,
///     row: 1,
/// };
/// let mut buf = [0u8; 32];
/// let n = encode_mouse_into(&ev, &modes, &mut buf).unwrap();
/// assert_eq!(&buf[..n], b"\x1b[<35;2;2M");
/// ```
pub fn encode_mouse_into(
    event: &MouseInputEvent,
    modes: &TerminalModeState,
    out: &mut [u8; MAX_MOUSE_ENCODED_LEN],
) -> Result<usize, InputError> {
    if !mode_allows_event(modes.mouse_tracking, event.kind) {
        return Ok(0);
    }

    let mod_bits = modifier_bits(event.modifiers);
    let mut w = StackWriter::new(out);

    match modes.mouse_encoding {
        MouseEncoding::Sgr => {
            let cb = button_code(event, true) | mod_bits;
            let x = u32::from(event.col) + 1;
            let y = u32::from(event.row) + 1;
            let final_byte = if event.kind == MouseEventKind::Release {
                b'm'
            } else {
                b'M'
            };
            w.push_bytes(b"\x1b[<")?;
            w.push_u32(u32::from(cb))?;
            w.push_byte(b';')?;
            w.push_u32(x)?;
            w.push_byte(b';')?;
            w.push_u32(y)?;
            w.push_byte(final_byte)?;
        }
        MouseEncoding::X10 => {
            let cb = button_code(event, false) | mod_bits;
            let x = event.col.saturating_add(1).clamp(1, 223) as u8;
            let y = event.row.saturating_add(1).clamp(1, 223) as u8;
            w.push_bytes(&[
                0x1b,
                b'[',
                b'M',
                cb.saturating_add(32),
                x.saturating_add(32),
                y.saturating_add(32),
            ])?;
        }
    }

    Ok(w.len())
}

const fn mode_allows_event(mode: MouseTrackingMode, kind: MouseEventKind) -> bool {
    match mode {
        MouseTrackingMode::Off => false,
        MouseTrackingMode::X10 => matches!(
            kind,
            MouseEventKind::Press
                | MouseEventKind::Release
                | MouseEventKind::WheelUp
                | MouseEventKind::WheelDown
                | MouseEventKind::WheelLeft
                | MouseEventKind::WheelRight
        ),
        MouseTrackingMode::ButtonEvent => !matches!(kind, MouseEventKind::Motion),
        MouseTrackingMode::AnyEvent => true,
    }
}

const fn modifier_bits(mods: KeyModifiers) -> u8 {
    let mut bits = 0u8;
    if mods.contains(KeyModifiers::SHIFT) {
        bits |= 4;
    }
    if mods.contains(KeyModifiers::ALT) {
        bits |= 8;
    }
    if mods.contains(KeyModifiers::CTRL) {
        bits |= 16;
    }
    bits
}

const fn button_code(event: &MouseInputEvent, is_sgr: bool) -> u8 {
    match event.kind {
        MouseEventKind::Press => event.button.base_code(),
        MouseEventKind::Release => {
            if is_sgr {
                event.button.base_code()
            } else {
                3
            }
        }
        MouseEventKind::Drag => event.button.base_code() | 32,
        MouseEventKind::Motion => 3 | 32,
        MouseEventKind::WheelUp => 64,
        MouseEventKind::WheelDown => 65,
        MouseEventKind::WheelLeft => 66,
        MouseEventKind::WheelRight => 67,
    }
}
