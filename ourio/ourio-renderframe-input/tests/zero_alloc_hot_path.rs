//! Dedicated single-test binary proving 0 heap allocations on the keyboard and mouse
//! encoding hot paths using `#[global_allocator]`.

use std::alloc::System;

use ourio_renderframe_input::{
    KeyEvent, KeyEventKind, KeyModifiers, KittyKeyboardFlags, LogicalKey, MouseButton,
    MouseEncoding, MouseEventKind, MouseInputEvent, MouseTrackingMode, TerminalModeState,
    encode_key_into, encode_mouse_into,
};
use stats_alloc::{INSTRUMENTED_SYSTEM, Region, StatsAlloc};

#[global_allocator]
static GLOBAL: &StatsAlloc<System> = &INSTRUMENTED_SYSTEM;

#[test]
fn hot_path_key_and_mouse_encoding_performs_zero_heap_allocations() {
    let modes = TerminalModeState {
        kitty_flags: KittyKeyboardFlags::DISAMBIGUATE
            .union(KittyKeyboardFlags::REPORT_EVENTS)
            .union(KittyKeyboardFlags::REPORT_ALTERNATES)
            .union(KittyKeyboardFlags::REPORT_TEXT),
        mouse_tracking: MouseTrackingMode::AnyEvent,
        mouse_encoding: MouseEncoding::Sgr,
        ..Default::default()
    };

    let key = KeyEvent {
        key: LogicalKey::Char('k'),
        modifiers: KeyModifiers::CTRL.union(KeyModifiers::SHIFT),
        kind: KeyEventKind::Press,
        shifted_key: Some('K'),
        base_key: Some('k'),
        text: Some("K"),
    };
    let mouse = MouseInputEvent {
        kind: MouseEventKind::Drag,
        button: MouseButton::Left,
        modifiers: KeyModifiers::ALT,
        col: 42,
        row: 19,
    };

    let mut key_buf = [0u8; 64];
    let mut mouse_buf = [0u8; 32];

    let reg = Region::new(GLOBAL);
    for _ in 0..1_000 {
        let kn = encode_key_into(&key, &modes, &mut key_buf).expect("encode key");
        let mn = encode_mouse_into(&mouse, &modes, &mut mouse_buf).expect("encode mouse");
        assert!(kn > 0);
        assert!(mn > 0);
    }
    let stats = reg.change();
    assert_eq!(
        stats.allocations, 0,
        "expected 0 heap allocations on hot path, got {}",
        stats.allocations
    );
    assert_eq!(
        stats.reallocations, 0,
        "expected 0 heap reallocations on hot path, got {}",
        stats.reallocations
    );
}
