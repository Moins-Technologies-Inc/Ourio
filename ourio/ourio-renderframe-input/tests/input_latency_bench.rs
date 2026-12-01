//! High-frequency 50,000-event keyboard + mouse dispatch latency benchmark.

use std::time::{Duration, Instant};

use ourio_renderframe::records::{
    PANE_FLOATING, PANE_FOCUSED, PANE_WANTS_MOUSE, PaneRect,
};
use ourio_renderframe_input::{
    KeyEvent, KeyEventKind, KeyModifiers, KittyKeyboardFlags, LogicalKey, MouseButton,
    MouseEncoding, MouseEventKind, MouseInputEvent, MouseTrackingMode, PaneInputRouter,
    TerminalModeState, encode_key_into, encode_mouse_into,
};

#[test]
fn fifty_thousand_event_dispatch_p95_latency_under_budget() {
    let modes = TerminalModeState {
        kitty_flags: KittyKeyboardFlags::DISAMBIGUATE
            .union(KittyKeyboardFlags::REPORT_EVENTS)
            .union(KittyKeyboardFlags::REPORT_ALL_KEYS),
        mouse_tracking: MouseTrackingMode::AnyEvent,
        mouse_encoding: MouseEncoding::Sgr,
        ..Default::default()
    };

    let panes = [
        PaneRect {
            x: 0,
            y: 0,
            cols: 80,
            rows: 24,
            top: 0,
            bottom: 0,
            left: 0,
            right: 0,
            flags: PANE_WANTS_MOUSE | PANE_FOCUSED,
        },
        PaneRect {
            x: 10,
            y: 4,
            cols: 40,
            rows: 12,
            top: 0,
            bottom: 0,
            left: 0,
            right: 0,
            flags: PANE_FLOATING | PANE_WANTS_MOUSE,
        },
    ];

    let mut router = PaneInputRouter::new();
    router.update_layout(&panes);

    const TOTAL_EVENTS: usize = 50_000;
    let mut latencies_ns = Vec::with_capacity(TOTAL_EVENTS);
    let mut key_buf = [0u8; 64];
    let mut mouse_buf = [0u8; 32];
    let mut total_bytes = 0usize;

    for i in 0..TOTAL_EVENTS {
        let start = Instant::now();
        if i % 2 == 0 {
            let key = KeyEvent {
                key: LogicalKey::Char((b'a' + ((i / 2) % 26) as u8) as char),
                modifiers: if i % 4 == 0 {
                    KeyModifiers::CTRL
                } else {
                    KeyModifiers::NONE
                },
                kind: KeyEventKind::Press,
                shifted_key: None,
                base_key: None,
                text: None,
            };
            let target = router.route_key(&panes).expect("route key");
            let n = encode_key_into(&key, &modes, &mut key_buf).expect("encode key");
            total_bytes += n + target.pane_index;
        } else {
            let mouse = MouseInputEvent {
                kind: MouseEventKind::Drag,
                button: MouseButton::Left,
                modifiers: KeyModifiers::NONE,
                col: (i % 80) as u16,
                row: (i % 24) as u16,
            };
            let target = router.route_mouse(&panes, &mouse).expect("route mouse");
            let n =
                encode_mouse_into(&mouse, &modes, &mut mouse_buf).expect("encode mouse");
            total_bytes += n + target.pane_index;
        }
        latencies_ns.push(start.elapsed().as_nanos() as u64);
    }

    assert!(total_bytes > 0);
    latencies_ns.sort_unstable();
    let p95_idx = (TOTAL_EVENTS * 95) / 100;
    let p95 = Duration::from_nanos(latencies_ns[p95_idx]);
    assert!(
        p95 < Duration::from_millis(8),
        "p95 latency {p95:?} exceeded 8 ms budget"
    );
    assert!(
        p95 < Duration::from_micros(100),
        "p95 latency {p95:?} exceeded 100 us target"
    );
}
