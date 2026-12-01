//! Cursor, alternate screen, zero-allocation Kitty keyboard, SGR mouse,
//! and pane-routing parity for Ourio `RenderFrame` mode.
//!
//! # Example
//!
//! ```
//! use ourio_renderframe_input::{
//!     CursorAltScreenTracker, KeyEvent, KeyModifiers, LogicalKey, encode_key,
//! };
//!
//! let mut tracker = CursorAltScreenTracker::new();
//! tracker.apply_sideband(b"\x1b[>1u");
//! let ev = KeyEvent::press(LogicalKey::Escape, KeyModifiers::NONE);
//! let encoded = encode_key(&ev, &tracker.state()).unwrap();
//! assert_eq!(encoded.as_bytes(), b"\x1b[27u");
//! ```

pub mod cursor_state;
pub mod error;
pub mod keyboard;
pub mod mouse;
pub mod router;
pub(crate) mod stack_writer;

pub use cursor_state::{
    CursorAltScreenTracker, MAX_KITTY_STACK_DEPTH, MouseEncoding, MouseTrackingMode,
    TerminalModeState,
};
pub use error::InputError;
pub use keyboard::{
    KeyEvent, KeyEventKind, KeyModifiers, KittyKeyboardFlags, LogicalKey,
    MAX_KEY_ENCODED_LEN, ModifyOtherKeysMode, StackEncodedInput, encode_key,
    encode_key_into,
};
pub use mouse::{
    MAX_MOUSE_ENCODED_LEN, MouseButton, MouseEventKind, MouseInputEvent,
    StackEncodedMouse, encode_mouse, encode_mouse_into,
};
pub use router::{IdleWaitPolicy, PaneInputRouter, RoutedKeyTarget, RoutedMouseTarget};
