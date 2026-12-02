//! Integration tests for `ourio-host` runtime facade (RED-before-GREEN TDD).

use ourio_host::{
    HostRuntimeMode, OurioHostRuntime, RenderFrameHostBridge, SearchOptions,
    SelectionMode, SugarloafDrawList, WorkspaceHostController,
};
use ourio_renderframe::frame::{FLAG_CLEAR, FrameEncoder, decode_frame};
use ourio_renderframe::records::{
    ATTR_BOLD, ATTR_HIDDEN, CursorShape, CursorState, GeometryRecord, GraphicsMedium,
    GraphicsRecord, PANE_FLOATING, PANE_FOCUSED, PANE_SELECTABLE, PANE_WANTS_MOUSE,
    PaneRect, ScrollEntry, ScrollRecord, TypedRecord, WireCell, WireColor,
};
use ourio_renderframe::resize::IntegrationMode;
use ourio_renderframe_input::{
    KeyEvent, KeyModifiers, LogicalKey, MouseButton, MouseEventKind, MouseInputEvent,
};
use ourio_stack::EffectiveStackMode;
use ourio_switcher::{
    AttentionCounts, OverviewKey, SidebarMode, SwitcherSnapshot, WorkspaceSnapshot,
};
use ourio_viewport_policy::WindowVisibility;
use ourio_workspace::WorkspaceId;

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn sample_frame_bytes() -> Vec<u8> {
    let mut enc = FrameEncoder::new(10, 4, 1);
    enc.set_cursor(CursorState {
        x: 2,
        y: 1,
        shape: CursorShape::Beam,
        visible: true,
        blinking: false,
    });
    enc.push_row(
        0,
        0,
        &[
            WireCell {
                ch: 'H' as u32,
                fg: WireColor::Rgb(0xEE, 0xFF, 0xCC).encode(),
                bg: WireColor::Rgb(0x11, 0x22, 0x33).encode(),
                attrs: ATTR_BOLD,
                ..WireCell::BLANK
            },
            WireCell {
                ch: 'i' as u32,
                fg: WireColor::Rgb(0xEE, 0xFF, 0xCC).encode(),
                bg: WireColor::Rgb(0x11, 0x22, 0x33).encode(),
                attrs: ATTR_BOLD,
                ..WireCell::BLANK
            },
        ],
    );
    enc.push_typed_record(TypedRecord::Geometry(GeometryRecord {
        panes: vec![
            PaneRect {
                x: 0,
                y: 0,
                cols: 10,
                rows: 4,
                top: 0,
                bottom: 0,
                left: 0,
                right: 0,
                flags: PANE_FOCUSED | PANE_WANTS_MOUSE,
            },
            PaneRect {
                x: 2,
                y: 1,
                cols: 6,
                rows: 2,
                top: 0,
                bottom: 0,
                left: 0,
                right: 0,
                flags: PANE_FLOATING | PANE_WANTS_MOUSE,
            },
        ],
    }));
    enc.finish()
}

#[test]
fn renderframe_bridge_builds_sugarloaf_draw_list_from_decoded_frame() -> TestResult {
    let mut bridge = RenderFrameHostBridge::new(10, 4);
    let bytes = sample_frame_bytes();
    let frame = decode_frame(&bytes)?;
    bridge.apply_frame(&frame)?;

    let draw_list: SugarloafDrawList = bridge.build_draw_list(8.0, 16.0, 13.0);
    assert_eq!(draw_list.active_mode, IntegrationMode::NativeRenderFrame);
    assert!(!draw_list.bg_rects.is_empty());
    let first_run = draw_list
        .text_runs
        .first()
        .ok_or("expected at least one text run")?;
    assert_eq!(first_run.text, "Hi");
    assert!(first_run.bold);
    assert_eq!(draw_list.pane_borders.len(), 8);

    let cursor = draw_list.cursor.ok_or("expected visible cursor")?;
    assert!(cursor.visible);
    assert_eq!(cursor.shape, CursorShape::Beam);
    assert_eq!(cursor.x, 16.0);
    assert_eq!(cursor.y, 16.0);
    Ok(())
}

#[test]
fn renderframe_bridge_routes_resize_visibility_and_input_with_side_channel_fallback()
-> TestResult {
    let mut bridge = RenderFrameHostBridge::new(10, 4);
    let bytes = sample_frame_bytes();
    let frame = decode_frame(&bytes)?;
    bridge.apply_frame(&frame)?;

    bridge.on_resize(80, 24);
    let pending = bridge
        .take_pending_resize()
        .ok_or("expected coalesced resize")?;
    assert_eq!(pending.size.cols, 80);
    assert_eq!(pending.size.rows, 24);

    let transition = bridge.on_visibility(WindowVisibility::Minimized)?;
    assert!(!transition.actions.is_empty());

    let key = KeyEvent::press(LogicalKey::Char('a'), KeyModifiers::NONE);
    let routed_key = bridge.route_key(&key).ok_or("expected routed key")?;
    assert_eq!(routed_key.encoded.as_bytes(), b"a");

    let mouse = MouseInputEvent {
        kind: MouseEventKind::Press,
        button: MouseButton::Left,
        col: 3,
        row: 1,
        modifiers: KeyModifiers::NONE,
    };
    let routed_mouse = bridge.route_mouse(&mouse).ok_or("expected routed mouse")?;
    assert_eq!(routed_mouse.target.pane_index, 1);

    bridge.fallback_to_side_channel("legacy server");
    assert_eq!(bridge.integration_mode(), IntegrationMode::SideChannel);

    // S5: post-fallback SideChannel must remain sticky across subsequent apply_frame,
    // and route_key / route_mouse must return None.
    let _ = bridge.apply_frame(&frame)?;
    assert_eq!(bridge.integration_mode(), IntegrationMode::SideChannel);
    assert!(bridge.route_key(&key).is_none());
    assert!(bridge.route_mouse(&mouse).is_none());
    Ok(())
}

#[test]
fn workspace_host_toggles_sidebar_overview_and_history_palette() -> TestResult {
    let mut ws = WorkspaceHostController::new();
    assert_eq!(ws.sidebar_mode(), SidebarMode::Hidden);
    assert_eq!(ws.toggle_sidebar(), SidebarMode::Expanded);
    assert_eq!(ws.toggle_sidebar(), SidebarMode::Compact);
    assert_eq!(ws.toggle_sidebar(), SidebarMode::Hidden);

    let core_id = WorkspaceId::new("core")?;
    ws.apply_switcher_snapshot(SwitcherSnapshot {
        revision: 1,
        workspaces: vec![WorkspaceSnapshot::new(
            core_id.clone(),
            "Core",
            None,
            None,
            Some("main".to_owned()),
            1,
            AttentionCounts::default(),
        )],
        sessions: Vec::new(),
        active_workspace: Some(core_id),
        active_session: Some("main".to_owned()),
    });
    assert_eq!(ws.sidebar_entries().len(), 1);

    assert!(!ws.is_overview_open());
    assert!(ws.toggle_overview());
    assert!(!ws.overview_items().is_empty());
    assert_eq!(ws.overview_selected_index(), Some(0));
    let _ = ws.handle_overview_key(OverviewKey::Cancel);
    assert!(!ws.is_overview_open());

    assert!(!ws.is_history_palette_open());
    assert!(ws.toggle_history_palette());
    ws.set_history_query("cargo test");
    assert_eq!(ws.history_ui().query(), "cargo test");
    assert!(
        ws.hermes_policy()
            .to_kdl()
            .contains("serialize_pane_viewport false")
    );
    Ok(())
}

#[test]
fn host_runtime_is_completely_inert_in_plain_modes_and_active_in_stack_modes() {
    let mut plain = OurioHostRuntime::from_stack_mode(EffectiveStackMode::Plain);
    assert_eq!(plain.mode(), HostRuntimeMode::Plain);
    assert!(plain.is_plain());
    assert!(!plain.is_active());
    assert!(!plain.toggle_switcher());
    assert!(!plain.toggle_history_palette());
    assert!(plain.renderframe().is_none());
    assert!(plain.workspace().is_none());
    plain.on_resize(120, 40);
    plain.on_visibility(WindowVisibility::Minimized);
    assert!(plain.build_overlay_draw_list(8.0, 16.0, 13.0).is_none());

    let fallback = OurioHostRuntime::from_stack_mode(EffectiveStackMode::PlainFallback);
    assert!(fallback.is_plain());
    assert!(fallback.renderframe().is_none());

    let mut active = OurioHostRuntime::from_stack_mode(EffectiveStackMode::FullStack);
    assert_eq!(active.mode(), HostRuntimeMode::Active);
    assert!(active.is_active());
    assert!(active.renderframe().is_some());
    assert!(active.workspace().is_some());
    assert!(active.toggle_switcher());
    assert!(active.toggle_history_palette());
    assert!(active.validate_deep_link("ourio://workspace/dev").is_ok());
}

#[test]
fn apply_frame_ingests_pre_apply_scrollback_drains_queues_and_reconciles_clear_graphics()
-> TestResult {
    let mut bridge = RenderFrameHostBridge::new(10, 4);

    // Frame 1: populate row 0 with "LINE0" and upload + place an inline 4x4 RGBA8 image.
    let mut enc1 = FrameEncoder::new(10, 4, 1);
    enc1.push_typed_record(TypedRecord::Geometry(GeometryRecord {
        panes: vec![PaneRect {
            x: 0,
            y: 0,
            cols: 10,
            rows: 4,
            top: 0,
            bottom: 0,
            left: 0,
            right: 0,
            flags: PANE_FOCUSED | PANE_SELECTABLE,
        }],
    }));
    let row0: Vec<WireCell> = "LINE0"
        .chars()
        .map(|c| WireCell {
            ch: c as u32,
            ..WireCell::BLANK
        })
        .collect();
    enc1.push_row(0, 0, &row0);
    enc1.push_typed_record(TypedRecord::Graphics(GraphicsRecord::Residency {
        id: 1,
        width: 4,
        height: 4,
        format: 0,
        medium: GraphicsMedium::Inline,
        byte_len: 4 * 4 * 4,
        data: vec![0xAA; 4 * 4 * 4],
    }));
    enc1.push_typed_record(TypedRecord::Graphics(GraphicsRecord::Placement {
        image_id: 1,
        placement_id: 1,
        cell_x: 0,
        cell_y: 0,
        offset_x: 0,
        offset_y: 0,
        source_x: 0,
        source_y: 0,
        source_w: 0,
        source_h: 0,
        z: 0,
    }));
    let f1_bytes = enc1.finish();
    bridge.apply_frame(&decode_frame(&f1_bytes)?)?;

    assert_eq!(bridge.graphics_compositor().image_count(), 1);
    assert_eq!(bridge.graphics_compositor().placement_count(), 1);
    assert!(bridge.surface_snapshot().graphics().is_empty());

    // Frame 2: scroll pane 0 by 1 line and overwrite row 0 with "LINE1".
    let mut enc2 = FrameEncoder::new(10, 4, 2);
    enc2.push_typed_record(TypedRecord::Scroll(ScrollRecord {
        entries: vec![ScrollEntry { pane: 0, lines: 1 }],
    }));
    let row0_new: Vec<WireCell> = "LINE1"
        .chars()
        .map(|c| WireCell {
            ch: c as u32,
            ..WireCell::BLANK
        })
        .collect();
    enc2.push_row(0, 0, &row0_new);
    let f2_bytes = enc2.finish();
    bridge.apply_frame(&decode_frame(&f2_bytes)?)?;

    assert!(bridge.surface_snapshot().scrolls().is_empty());
    let sb = bridge
        .scrollback()
        .ok_or("expected scrollback store")?
        .pane(0)
        .ok_or("expected pane 0 scrollback")?;
    assert_eq!(sb.len(), 1);
    assert_eq!(
        sb.line(0).ok_or("expected evicted line 0")?.plain_text(),
        "LINE0"
    );

    // Frame 3: FLAG_CLEAR clears resident images & placements in compositor.
    let mut enc3 = FrameEncoder::new(10, 4, 3);
    enc3.set_flags(FLAG_CLEAR);
    let f3_bytes = enc3.finish();
    bridge.apply_frame(&decode_frame(&f3_bytes)?)?;

    assert_eq!(bridge.graphics_compositor().image_count(), 0);
    assert_eq!(bridge.graphics_compositor().placement_count(), 0);
    Ok(())
}

#[test]
fn route_mouse_encodes_pane_local_sgr_coordinates_for_offset_floating_pane() -> TestResult
{
    let mut bridge = RenderFrameHostBridge::new(10, 4);
    let mut enc = FrameEncoder::new(10, 4, 1);
    enc.set_sideband(b"\x1b[?1000h\x1b[?1006h");
    enc.push_typed_record(TypedRecord::Geometry(GeometryRecord {
        panes: vec![
            PaneRect {
                x: 0,
                y: 0,
                cols: 10,
                rows: 4,
                top: 0,
                bottom: 0,
                left: 0,
                right: 0,
                flags: PANE_FOCUSED | PANE_WANTS_MOUSE,
            },
            PaneRect {
                x: 2,
                y: 1,
                cols: 6,
                rows: 2,
                top: 0,
                bottom: 0,
                left: 0,
                right: 0,
                flags: PANE_FLOATING | PANE_WANTS_MOUSE,
            },
        ],
    }));
    let bytes = enc.finish();
    bridge.apply_frame(&decode_frame(&bytes)?)?;

    let mouse = MouseInputEvent {
        kind: MouseEventKind::Press,
        button: MouseButton::Left,
        col: 3,
        row: 1,
        modifiers: KeyModifiers::NONE,
    };
    let routed = bridge.route_mouse(&mouse).ok_or("expected routed mouse")?;
    assert_eq!(routed.target.pane_index, 1);
    assert_eq!(routed.target.local_col, 1);
    assert_eq!(routed.target.local_row, 0);
    // 1-based SGR coordinates for pane-local (1, 0) are (2, 1), NOT viewport (4, 2).
    assert_eq!(routed.encoded.as_bytes(), b"\x1b[<0;2;1M");
    Ok(())
}

#[test]
fn build_draw_list_emits_hollow_four_edge_pane_borders() -> TestResult {
    let mut bridge = RenderFrameHostBridge::new(10, 4);
    let bytes = sample_frame_bytes();
    bridge.apply_frame(&decode_frame(&bytes)?)?;

    let draw_list = bridge.build_draw_list(8.0, 16.0, 13.0);
    assert_eq!(draw_list.pane_borders.len(), 8);
    for edge in &draw_list.pane_borders {
        assert!(
            edge.width <= 2.0 || edge.height <= 2.0,
            "expected thin border edge, got {}x{}",
            edge.width,
            edge.height
        );
    }
    Ok(())
}

#[test]
fn build_draw_list_skips_wide_continuations_hides_hidden_text_and_resolves_full_image_size()
-> TestResult {
    let mut bridge = RenderFrameHostBridge::new(10, 4);
    let mut enc = FrameEncoder::new(10, 4, 1);
    enc.push_row(
        0,
        0,
        &[
            WireCell {
                ch: '漢' as u32,
                fg: WireColor::Rgb(0xFF, 0xFF, 0xFF).encode(),
                bg: WireColor::Rgb(0x10, 0x20, 0x30).encode(),
                attrs: 0,
                width: 2,
                ..WireCell::BLANK
            },
            WireCell {
                ch: 0,
                fg: WireColor::Rgb(0xFF, 0xFF, 0xFF).encode(),
                bg: WireColor::Rgb(0x10, 0x20, 0x30).encode(),
                attrs: 0,
                width: 0,
                ..WireCell::BLANK
            },
            WireCell {
                ch: 'A' as u32,
                fg: WireColor::Rgb(0xFF, 0xFF, 0xFF).encode(),
                bg: WireColor::Default.encode(),
                attrs: 0,
                width: 1,
                ..WireCell::BLANK
            },
        ],
    );
    enc.push_row(
        1,
        0,
        &[WireCell {
            ch: 'S' as u32,
            fg: WireColor::Rgb(0xFF, 0x00, 0x00).encode(),
            bg: WireColor::Default.encode(),
            attrs: ATTR_HIDDEN,
            width: 1,
            ..WireCell::BLANK
        }],
    );
    enc.push_typed_record(TypedRecord::Graphics(GraphicsRecord::Residency {
        id: 7,
        width: 32,
        height: 24,
        format: 0,
        medium: GraphicsMedium::Inline,
        byte_len: 32 * 24 * 4,
        data: vec![0x55; 32 * 24 * 4],
    }));
    enc.push_typed_record(TypedRecord::Graphics(GraphicsRecord::Placement {
        image_id: 7,
        placement_id: 1,
        cell_x: 1,
        cell_y: 2,
        offset_x: 0,
        offset_y: 0,
        source_x: 0,
        source_y: 0,
        source_w: 0,
        source_h: 0,
        z: 0,
    }));
    let bytes = enc.finish();
    bridge.apply_frame(&decode_frame(&bytes)?)?;

    let draw_list = bridge.build_draw_list(8.0, 16.0, 13.0);
    // Only one 16px-wide bg rect for the wide CJK cell, not a second rect for the continuation cell.
    assert_eq!(draw_list.bg_rects.len(), 1);
    assert_eq!(
        draw_list.bg_rects.first().ok_or("expected bg rect")?.width,
        16.0
    );
    // Text runs contain "漢A" and do NOT contain hidden 'S' or continuation NUL.
    assert_eq!(draw_list.text_runs.len(), 1);
    assert_eq!(
        draw_list.text_runs.first().ok_or("expected text run")?.text,
        "漢A"
    );
    // Graphics placement substitutes LoadedImage::{width, height} when source_w/h == 0.
    assert_eq!(draw_list.graphics.len(), 1);
    let gfx = draw_list.graphics.first().ok_or("expected graphics")?;
    assert_eq!(gfx.width, 32.0);
    assert_eq!(gfx.height, 24.0);
    Ok(())
}

#[test]
fn build_draw_list_populates_selection_and_cross_pane_search_rects() -> TestResult {
    let mut bridge = RenderFrameHostBridge::new(12, 3);
    let mut enc = FrameEncoder::new(12, 3, 1);
    enc.push_typed_record(TypedRecord::Geometry(GeometryRecord {
        panes: vec![PaneRect {
            x: 0,
            y: 0,
            cols: 12,
            rows: 3,
            top: 0,
            bottom: 0,
            left: 0,
            right: 0,
            flags: PANE_FOCUSED | PANE_SELECTABLE,
        }],
    }));
    let row0: Vec<WireCell> = "hello ourio!"
        .chars()
        .map(|c| WireCell {
            ch: c as u32,
            ..WireCell::BLANK
        })
        .collect();
    enc.push_row(0, 0, &row0);
    let bytes = enc.finish();
    bridge.apply_frame(&decode_frame(&bytes)?)?;

    assert!(
        bridge
            .start_selection(0, 0, SelectionMode::Character)
            .is_some()
    );
    assert!(bridge.update_selection(4, 0).is_some());
    assert_eq!(
        bridge.set_search_query("ourio", SearchOptions::default()),
        1
    );

    let draw_list = bridge.build_draw_list(8.0, 16.0, 13.0);
    assert_eq!(draw_list.selection_rects.len(), 1);
    let sel_rect = draw_list
        .selection_rects
        .first()
        .ok_or("expected selection rect")?;
    assert_eq!(sel_rect.x, 0.0);
    assert_eq!(sel_rect.width, 40.0);

    assert_eq!(draw_list.search_rects.len(), 1);
    let search_rect = draw_list
        .search_rects
        .first()
        .ok_or("expected search rect")?;
    assert_eq!(search_rect.x, 48.0);
    assert_eq!(search_rect.width, 40.0);

    bridge.clear_selection();
    bridge.clear_search();
    let cleared = bridge.build_draw_list(8.0, 16.0, 13.0);
    assert!(cleared.selection_rects.is_empty());
    assert!(cleared.search_rects.is_empty());
    Ok(())
}
