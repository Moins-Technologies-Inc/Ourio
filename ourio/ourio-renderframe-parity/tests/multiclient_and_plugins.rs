//! Integration tests for floating/popup/WASM-plugin panes and multi-client parity.

use ourio_renderframe::frame::{FrameEncoder, decode_frame};
use ourio_renderframe::records::{
    GeometryRecord, PANE_FLOATING, PANE_PLUGIN_UI, PANE_POPUP, PANE_SELECTABLE,
    PANE_UNDER_FLOATING, PaneRect, TypedRecord, WireCell,
};
use ourio_renderframe_parity::error::ParityError;
use ourio_renderframe_parity::multiclient::{
    ClientId, MultiClientParityCoordinator, OverlayKind, OverlayPane,
};
use ourio_renderframe_parity::scrollback::ScrollbackLimits;

fn ascii_cells(text: &str) -> Vec<WireCell> {
    text.chars()
        .map(|ch| WireCell {
            ch: ch as u32,
            ..WireCell::BLANK
        })
        .collect()
}

#[test]
fn multiclient_independent_viewports_resize_and_focus_isolation() {
    let mut coord =
        MultiClientParityCoordinator::new(ScrollbackLimits::default()).unwrap();
    let c1 = ClientId(1);
    let c2 = ClientId(2);

    coord.attach_client(c1, 80, 24).unwrap();
    coord.attach_client(c2, 40, 12).unwrap();
    assert_eq!(coord.client_count(), 2);

    // Apply distinct frames to c1 and c2
    let mut enc1 = FrameEncoder::new(80, 24, 1);
    enc1.push_row(0, 0, &ascii_cells("CLIENT_ONE"));
    let b1 = enc1.finish();
    let f1 = decode_frame(&b1).unwrap();
    coord.apply_frame_for_client(c1, &f1).unwrap();

    let mut enc2 = FrameEncoder::new(40, 12, 1);
    enc2.push_row(0, 0, &ascii_cells("CLIENT_TWO"));
    let b2 = enc2.finish();
    let f2 = decode_frame(&b2).unwrap();
    coord.apply_frame_for_client(c2, &f2).unwrap();

    coord.set_client_focus(c1, Some(0)).unwrap();
    coord.set_client_focus(c2, Some(1)).unwrap();

    // Resize c1; verify c2 is completely unaffected
    coord.resize_client(c1, 100, 30).unwrap();
    assert_eq!(coord.client(c1).unwrap().cols(), 100);
    assert_eq!(coord.client(c1).unwrap().rows(), 30);
    assert_eq!(coord.client(c2).unwrap().cols(), 40);
    assert_eq!(coord.client(c2).unwrap().rows(), 12);
    assert_eq!(
        coord.client(c2).unwrap().snapshot().cell(7, 0).unwrap().ch,
        'T'
    );
    assert_eq!(coord.client(c1).unwrap().focused_pane(), Some(0));
    assert_eq!(coord.client(c2).unwrap().focused_pane(), Some(1));
}

#[test]
fn floating_popup_and_wasm_plugin_pane_lifecycle_without_stale_artifacts() {
    let mut coord =
        MultiClientParityCoordinator::new(ScrollbackLimits::default()).unwrap();
    let c1 = ClientId(10);
    let c2 = ClientId(20);
    coord.attach_client(c1, 80, 24).unwrap();
    coord.attach_client(c2, 30, 10).unwrap();

    // Tiled base pane on c2
    let mut enc2 = FrameEncoder::new(30, 10, 1);
    enc2.push_typed_record(TypedRecord::Geometry(GeometryRecord {
        panes: vec![PaneRect {
            x: 0,
            y: 0,
            cols: 30,
            rows: 10,
            top: 0,
            bottom: 0,
            left: 0,
            right: 0,
            flags: PANE_SELECTABLE,
        }],
    }));
    coord
        .apply_frame_for_client(c2, &decode_frame(&enc2.finish()).unwrap())
        .unwrap();

    // Shared floating pane, shared WASM plugin pane, and c1-scoped popup
    coord
        .upsert_overlay(OverlayPane {
            pane_id: 100,
            kind: OverlayKind::Floating,
            rect: PaneRect {
                x: 5,
                y: 2,
                cols: 50,
                rows: 15,
                top: 1,
                bottom: 1,
                left: 1,
                right: 1,
                flags: 0,
            },
            owner_client: None,
            plugin_name: None,
        })
        .unwrap();

    coord
        .upsert_overlay(OverlayPane {
            pane_id: 200,
            kind: OverlayKind::PluginUi,
            rect: PaneRect {
                x: 2,
                y: 1,
                cols: 20,
                rows: 6,
                top: 0,
                bottom: 0,
                left: 0,
                right: 0,
                flags: 0,
            },
            owner_client: None,
            plugin_name: Some("wasm:status-bar".to_owned()),
        })
        .unwrap();

    coord
        .upsert_overlay(OverlayPane {
            pane_id: 300,
            kind: OverlayKind::Popup,
            rect: PaneRect {
                x: 10,
                y: 4,
                cols: 20,
                rows: 5,
                top: 1,
                bottom: 1,
                left: 1,
                right: 1,
                flags: 0,
            },
            owner_client: Some(c1),
            plugin_name: None,
        })
        .unwrap();

    // c1 sees all 3 overlays in z-order (Floating -> PluginUi -> Popup)
    let c1_overlays = coord.visible_overlays_for_client(c1).unwrap();
    assert_eq!(c1_overlays.len(), 3);
    assert_ne!(c1_overlays[0].rect.flags & PANE_FLOATING, 0);
    assert_ne!(c1_overlays[1].rect.flags & PANE_PLUGIN_UI, 0);
    assert_ne!(c1_overlays[2].rect.flags & PANE_POPUP, 0);

    // c2 sees only the 2 shared overlays, clamped to c2's 30x10 viewport
    let c2_overlays = coord.visible_overlays_for_client(c2).unwrap();
    assert_eq!(c2_overlays.len(), 2);
    assert!(c2_overlays.iter().all(|o| o.pane_id != 300));
    for ov in &c2_overlays {
        assert!(ov.rect.fits_in(30, 10));
    }

    // Composite panes for c2 mark the overlapped tiled pane with PANE_UNDER_FLOATING
    let c2_panes = coord.composite_panes_for_client(c2).unwrap();
    assert_ne!(c2_panes[0].flags & PANE_UNDER_FLOATING, 0);

    // Detaching c1 must purge c1's client-scoped popup without affecting shared overlays
    coord.detach_client(c1).unwrap();
    assert_eq!(coord.client_count(), 1);
    assert_eq!(coord.overlay_count(), 2);

    // Closing the WASM plugin pane leaves zero stale PANE_PLUGIN_UI artifacts
    assert!(coord.close_overlay(200));
    let remaining = coord.visible_overlays_for_client(c2).unwrap();
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].pane_id, 100);
    assert!(
        remaining
            .iter()
            .all(|o| (o.rect.flags & PANE_PLUGIN_UI) == 0)
    );
}

#[test]
fn multiclient_rejects_duplicate_attach_and_unknown_client_ops() {
    let mut coord =
        MultiClientParityCoordinator::new(ScrollbackLimits::default()).unwrap();
    let c1 = ClientId(7);
    coord.attach_client(c1, 80, 24).unwrap();

    let dup = coord.attach_client(c1, 80, 24).unwrap_err();
    assert!(matches!(dup, ParityError::DuplicateClient { client_id: 7 }));

    let unk = coord.resize_client(ClientId(99), 80, 24).unwrap_err();
    assert!(matches!(unk, ParityError::UnknownClient { client_id: 99 }));

    let unk_detach = coord.detach_client(ClientId(99)).unwrap_err();
    assert!(matches!(
        unk_detach,
        ParityError::UnknownClient { client_id: 99 }
    ));
}

#[test]
fn multiclient_apply_frame_captures_pre_shift_evicted_rows() {
    use ourio_renderframe::records::{
        ScrollEntry, ScrollRecord, ShiftEntry, ShiftRecord,
    };

    let mut coord =
        MultiClientParityCoordinator::new(ScrollbackLimits::default()).unwrap();
    let c1 = ClientId(1);
    coord.attach_client(c1, 12, 3).unwrap();

    let pane = PaneRect {
        x: 0,
        y: 0,
        cols: 12,
        rows: 3,
        top: 0,
        bottom: 0,
        left: 0,
        right: 0,
        flags: PANE_SELECTABLE,
    };

    // Frame 1: populate initial 3 rows
    let mut enc1 = FrameEncoder::new(12, 3, 1);
    enc1.push_typed_record(TypedRecord::Geometry(GeometryRecord { panes: vec![pane] }));
    enc1.push_row(0, 0, &ascii_cells("EVICTED_00"));
    enc1.push_row(1, 0, &ascii_cells("VISIBLE_01"));
    enc1.push_row(2, 0, &ascii_cells("VISIBLE_02"));
    coord
        .apply_frame_for_client(c1, &decode_frame(&enc1.finish()).unwrap())
        .unwrap();

    // Frame 2: scroll up by 1 row (shift + scroll delta + new bottom row)
    let mut enc2 = FrameEncoder::new(12, 3, 2);
    enc2.push_typed_record(TypedRecord::Geometry(GeometryRecord { panes: vec![pane] }));
    enc2.push_typed_record(TypedRecord::Scroll(ScrollRecord {
        entries: vec![ScrollEntry { pane: 0, lines: 1 }],
    }));
    enc2.push_typed_record(TypedRecord::Shifts(ShiftRecord {
        entries: vec![ShiftEntry {
            x: 0,
            y: 0,
            cols: 12,
            rows: 3,
            lines: 1,
        }],
    }));
    enc2.push_row(2, 0, &ascii_cells("NEW_ROW_03"));
    coord
        .apply_frame_for_client(c1, &decode_frame(&enc2.finish()).unwrap())
        .unwrap();

    let viewport = coord.client(c1).unwrap();
    let sb = viewport.scrollbacks().pane(0).unwrap();
    assert_eq!(sb.len(), 1);
    assert_eq!(sb.line(0).unwrap().plain_text(), "EVICTED_00");
    assert_eq!(viewport.snapshot().cell(0, 0).unwrap().ch, 'V');
}

#[test]
fn multiclient_resize_preserves_surface_state_and_prunes_shrunk_panes() {
    use ourio_renderframe::records::{
        GraphicsMedium, GraphicsRecord, ScrollEntry, ScrollRecord,
    };

    let mut coord =
        MultiClientParityCoordinator::new(ScrollbackLimits::default()).unwrap();
    let c1 = ClientId(1);
    coord.attach_client(c1, 20, 6).unwrap();

    let p0 = PaneRect {
        x: 0,
        y: 0,
        cols: 10,
        rows: 6,
        top: 0,
        bottom: 0,
        left: 0,
        right: 0,
        flags: PANE_SELECTABLE,
    };
    let p1 = PaneRect {
        x: 10,
        y: 0,
        cols: 10,
        rows: 6,
        top: 0,
        bottom: 0,
        left: 0,
        right: 0,
        flags: PANE_SELECTABLE,
    };

    // Frame 1: 2 panes + resident image 7
    let mut enc1 = FrameEncoder::new(20, 6, 1);
    enc1.push_typed_record(TypedRecord::Geometry(GeometryRecord {
        panes: vec![p0, p1],
    }));
    enc1.push_typed_record(TypedRecord::Graphics(GraphicsRecord::Residency {
        id: 7,
        width: 1,
        height: 1,
        format: 0,
        medium: GraphicsMedium::Inline,
        byte_len: 4,
        data: vec![0xFF; 4],
    }));
    enc1.push_row(0, 10, &ascii_cells("PANE1_ROW0"));
    coord
        .apply_frame_for_client(c1, &decode_frame(&enc1.finish()).unwrap())
        .unwrap();

    // Frame 2: scroll pane 1 so pane 1 has scrollback
    let mut enc2 = FrameEncoder::new(20, 6, 2);
    enc2.push_typed_record(TypedRecord::Geometry(GeometryRecord {
        panes: vec![p0, p1],
    }));
    enc2.push_typed_record(TypedRecord::Scroll(ScrollRecord {
        entries: vec![ScrollEntry { pane: 1, lines: 1 }],
    }));
    coord
        .apply_frame_for_client(c1, &decode_frame(&enc2.finish()).unwrap())
        .unwrap();
    assert!(coord.client(c1).unwrap().scrollbacks().pane(1).is_some());

    coord.set_client_focus(c1, Some(1)).unwrap();

    // F7: resize_client must preserve last_seq, needs_ack(), and resident_images
    coord.resize_client(c1, 30, 10).unwrap();
    let vp = coord.client(c1).unwrap();
    assert_eq!(vp.cols(), 30);
    assert_eq!(vp.rows(), 10);
    assert_eq!(vp.snapshot().last_seq(), Some(2));
    assert!(vp.snapshot().resident_images().contains_key(&7));

    // F7: shrinking to 1 pane must prune pane 1 scrollback and clamp focused_pane
    let mut enc3 = FrameEncoder::new(30, 10, 3);
    enc3.push_typed_record(TypedRecord::Geometry(GeometryRecord { panes: vec![p0] }));
    coord
        .apply_frame_for_client(c1, &decode_frame(&enc3.finish()).unwrap())
        .unwrap();
    let vp_after = coord.client(c1).unwrap();
    assert!(vp_after.scrollbacks().pane(1).is_none());
    assert_eq!(vp_after.focused_pane(), Some(0));
}
