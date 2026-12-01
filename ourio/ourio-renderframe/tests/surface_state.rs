//! `RenderSurface` ack pacing, hyperlink upsert, cluster merge, geometry, and graphics state tests.

use ourio_renderframe::frame::{
    FLAG_CLEAR, FLAG_FULL_REPAINT, FrameEncoder, decode_frame,
};
use ourio_renderframe::records::{
    CLUSTER_CH_BASE, ClusterEntry, ClusterRecord, GeometryRecord, GraphicsMedium,
    GraphicsRecord, LinkEntry, LinkRecord, PANE_FOCUSED, PaneRect, ScrollEntry,
    ScrollRecord, TypedRecord, WireCell,
};
use ourio_renderframe::surface::RenderSurface;

fn blank_frame(cols: u16, rows: u16, seq: u64) -> Vec<u8> {
    let enc = FrameEncoder::new(cols, rows, seq);
    enc.finish()
}

#[test]
fn render_surface_needs_ack_after_single_frame_and_ignores_duplicate_ack() {
    let mut surface = RenderSurface::new(4, 2);
    assert!(!surface.needs_ack());

    let b1 = blank_frame(4, 2, 1);
    let f1 = decode_frame(&b1).expect("decode f1");
    surface.apply(&f1).expect("apply f1");
    assert_eq!(surface.unacked_frames(), 1);
    assert!(
        surface.needs_ack(),
        "Zellij v0.46.1 allows only 1 in-flight frame; needs_ack must be true after 1 frame"
    );

    surface.ack_frame(1);
    assert_eq!(surface.unacked_frames(), 0);
    assert!(!surface.needs_ack());

    // Apply two more frames (seq 2 and 3), then send a duplicate/stale ack for seq 1.
    let b2 = blank_frame(4, 2, 2);
    let b3 = blank_frame(4, 2, 3);
    let f2 = decode_frame(&b2).expect("decode f2");
    let f3 = decode_frame(&b3).expect("decode f3");
    surface.apply(&f2).expect("apply f2");
    surface.apply(&f3).expect("apply f3");
    assert_eq!(surface.unacked_frames(), 2);

    surface.ack_frame(1);
    assert_eq!(
        surface.unacked_frames(),
        2,
        "stale/duplicate ack (seq <= last_acked_seq) must not decrement unacked_frames"
    );
    assert!(surface.needs_ack());

    surface.ack_frame(2);
    assert_eq!(surface.unacked_frames(), 1);
    surface.ack_frame(2);
    assert_eq!(
        surface.unacked_frames(),
        1,
        "duplicate ack for seq 2 must be ignored"
    );

    surface.ack_frame(3);
    assert_eq!(surface.unacked_frames(), 0);
    assert!(!surface.needs_ack());
}

#[test]
fn render_surface_upserts_links_merges_clusters_and_clears_panes_on_resize() {
    let mut surface = RenderSurface::new(4, 2);

    // Frame 1: link id=1, pane geometry, two separate ClusterRecords (id=0 and id=1)
    let mut enc1 = FrameEncoder::new(4, 2, 1);
    enc1.set_flags(FLAG_FULL_REPAINT);
    enc1.push_typed_record(TypedRecord::Links(LinkRecord {
        entries: vec![LinkEntry {
            id: 1,
            uri: "https://example.org/one".to_string(),
        }],
    }));
    enc1.push_typed_record(TypedRecord::Geometry(GeometryRecord {
        panes: vec![PaneRect {
            x: 0,
            y: 0,
            cols: 4,
            rows: 2,
            top: 0,
            bottom: 0,
            left: 0,
            right: 0,
            flags: PANE_FOCUSED,
        }],
    }));
    enc1.push_typed_record(TypedRecord::Clusters(ClusterRecord {
        entries: vec![ClusterEntry {
            id: 0,
            text: "a\u{0301}".to_string(),
        }],
    }));
    enc1.push_typed_record(TypedRecord::Clusters(ClusterRecord {
        entries: vec![ClusterEntry {
            id: 1,
            text: "e\u{0301}".to_string(),
        }],
    }));
    enc1.push_row(
        0,
        0,
        &[
            WireCell {
                ch: CLUSTER_CH_BASE,
                link: 1,
                ..WireCell::BLANK
            },
            WireCell {
                ch: CLUSTER_CH_BASE + 1,
                link: 1,
                ..WireCell::BLANK
            },
        ],
    );
    let b1 = enc1.finish();
    let d1 = decode_frame(&b1).expect("decode f1");
    surface.apply(&d1).expect("apply f1");

    // Both ClusterRecords must be merged (earlier record must not be overwritten)
    assert_eq!(
        surface
            .snapshot()
            .cell(0, 0)
            .expect("0,0")
            .cluster
            .as_deref(),
        Some("a\u{0301}")
    );
    assert_eq!(
        surface
            .snapshot()
            .cell(1, 0)
            .expect("1,0")
            .cluster
            .as_deref(),
        Some("e\u{0301}")
    );
    assert_eq!(surface.snapshot().panes().len(), 1);

    // Frame 2: incremental LinkRecord adding id=2; cell referencing id=1 must still resolve!
    let mut enc2 = FrameEncoder::new(4, 2, 2);
    enc2.push_typed_record(TypedRecord::Links(LinkRecord {
        entries: vec![LinkEntry {
            id: 2,
            uri: "https://example.org/two".to_string(),
        }],
    }));
    enc2.push_row(
        1,
        0,
        &[
            WireCell {
                ch: 'A' as u32,
                link: 1,
                ..WireCell::BLANK
            },
            WireCell {
                ch: 'B' as u32,
                link: 2,
                ..WireCell::BLANK
            },
        ],
    );
    let b2 = enc2.finish();
    let d2 = decode_frame(&b2).expect("decode f2");
    surface.apply(&d2).expect("apply f2");

    assert_eq!(
        surface
            .snapshot()
            .cell(0, 1)
            .expect("0,1")
            .link_uri
            .as_deref(),
        Some("https://example.org/one"),
        "incremental LinkRecord must upsert without clearing existing live link IDs"
    );
    assert_eq!(
        surface
            .snapshot()
            .cell(1, 1)
            .expect("1,1")
            .link_uri
            .as_deref(),
        Some("https://example.org/two")
    );

    // Frame 3: FLAG_CLEAR clears link table so old link id=1 no longer resolves
    let mut enc3 = FrameEncoder::new(4, 2, 3);
    enc3.set_flags(FLAG_CLEAR);
    enc3.push_row(
        0,
        0,
        &[WireCell {
            ch: 'C' as u32,
            link: 1,
            ..WireCell::BLANK
        }],
    );
    let b3 = enc3.finish();
    let d3 = decode_frame(&b3).expect("decode f3");
    surface.apply(&d3).expect("apply f3");
    assert_eq!(
        surface.snapshot().cell(0, 0).expect("0,0").link_uri,
        None,
        "FLAG_CLEAR must clear prior link table"
    );

    // Frame 4: resized frame without GeometryRecord must clear stale panes
    let b4 = blank_frame(6, 3, 4);
    let d4 = decode_frame(&b4).expect("decode f4");
    surface.apply(&d4).expect("apply f4");
    assert!(
        surface.snapshot().panes().is_empty(),
        "resized frame without GeometryRecord must clear stale panes"
    );
}

#[test]
fn render_surface_pending_ack_seq_and_stateful_graphics_and_drainable_queues() {
    let mut surface = RenderSurface::new(4, 2);
    assert_eq!(surface.pending_ack_seq(), None);

    // Frame 1: upload image 10, place (10, 1) and (10, 2), scroll delta pane 0 by -2
    let mut enc1 = FrameEncoder::new(4, 2, 100);
    enc1.push_typed_record(TypedRecord::Graphics(GraphicsRecord::Residency {
        id: 10,
        width: 4,
        height: 4,
        format: 0,
        medium: GraphicsMedium::Inline,
        byte_len: 4,
        data: vec![1, 2, 3, 4],
    }));
    enc1.push_typed_record(TypedRecord::Graphics(GraphicsRecord::Placement {
        image_id: 10,
        placement_id: 1,
        cell_x: 0,
        cell_y: 0,
        offset_x: 0,
        offset_y: 0,
        source_x: 0,
        source_y: 0,
        source_w: 4,
        source_h: 4,
        z: 0,
    }));
    enc1.push_typed_record(TypedRecord::Graphics(GraphicsRecord::Placement {
        image_id: 10,
        placement_id: 2,
        cell_x: 1,
        cell_y: 0,
        offset_x: 0,
        offset_y: 0,
        source_x: 0,
        source_y: 0,
        source_w: 4,
        source_h: 4,
        z: 1,
    }));
    enc1.push_typed_record(TypedRecord::Scroll(ScrollRecord {
        entries: vec![ScrollEntry { pane: 0, lines: -2 }],
    }));
    let b1 = enc1.finish();
    let d1 = decode_frame(&b1).expect("decode f1");
    surface.apply(&d1).expect("apply f1");

    assert_eq!(surface.pending_ack_seq(), Some(100));
    surface.ack_frame(100);
    assert_eq!(surface.pending_ack_seq(), None);

    assert!(surface.resident_images().contains_key(&10));
    assert_eq!(surface.live_placements().len(), 2);

    // Frame 2: delete placement (10, 1) and add another scroll delta WITHOUT draining yet
    let mut enc2 = FrameEncoder::new(4, 2, 101);
    enc2.push_typed_record(TypedRecord::Graphics(GraphicsRecord::DeletePlacement {
        image_id: 10,
        placement_id: 1,
    }));
    enc2.push_typed_record(TypedRecord::Scroll(ScrollRecord {
        entries: vec![ScrollEntry { pane: 0, lines: -3 }],
    }));
    let b2 = enc2.finish();
    let d2 = decode_frame(&b2).expect("decode f2");
    surface.apply(&d2).expect("apply f2");

    assert_eq!(surface.pending_ack_seq(), Some(101));
    assert_eq!(surface.live_placements().len(), 1);
    assert!(surface.live_placements().contains_key(&(10, 2)));

    // Events and scroll deltas must have accumulated across both apply() calls
    let events = surface.take_graphics_events();
    assert_eq!(events.len(), 4);
    assert!(surface.take_graphics_events().is_empty());

    let scrolls = surface.take_scroll_deltas();
    assert_eq!(
        scrolls,
        vec![
            ScrollEntry { pane: 0, lines: -2 },
            ScrollEntry { pane: 0, lines: -3 }
        ]
    );
    assert!(surface.take_scroll_deltas().is_empty());

    // Frame 3: DeleteImage(10) removes both resident image and remaining placement (10, 2)
    let mut enc3 = FrameEncoder::new(4, 2, 102);
    enc3.push_typed_record(TypedRecord::Graphics(GraphicsRecord::DeleteImage {
        id: 10,
    }));
    let b3 = enc3.finish();
    let d3 = decode_frame(&b3).expect("decode f3");
    surface.apply(&d3).expect("apply f3");
    assert!(surface.resident_images().is_empty());
    assert!(surface.live_placements().is_empty());

    // Frame 4: upload image 20 + placement, then Frame 5: GraphicsRecord::Clear clears placements
    let mut enc4 = FrameEncoder::new(4, 2, 103);
    enc4.push_typed_record(TypedRecord::Graphics(GraphicsRecord::Residency {
        id: 20,
        width: 2,
        height: 2,
        format: 0,
        medium: GraphicsMedium::Inline,
        byte_len: 4,
        data: vec![9, 9, 9, 9],
    }));
    enc4.push_typed_record(TypedRecord::Graphics(GraphicsRecord::Placement {
        image_id: 20,
        placement_id: 1,
        cell_x: 0,
        cell_y: 0,
        offset_x: 0,
        offset_y: 0,
        source_x: 0,
        source_y: 0,
        source_w: 2,
        source_h: 2,
        z: 0,
    }));
    let b4 = enc4.finish();
    let d4 = decode_frame(&b4).expect("decode f4");
    surface.apply(&d4).expect("apply f4");
    assert_eq!(surface.resident_images().len(), 1);
    assert_eq!(surface.live_placements().len(), 1);

    let mut enc5 = FrameEncoder::new(4, 2, 104);
    enc5.push_typed_record(TypedRecord::Graphics(GraphicsRecord::Clear));
    let b5 = enc5.finish();
    let d5 = decode_frame(&b5).expect("decode f5");
    surface.apply(&d5).expect("apply f5");
    assert!(surface.live_placements().is_empty());
    assert_eq!(surface.resident_images().len(), 1);

    // Frame 6: FLAG_CLEAR clears resident images too
    let mut enc6 = FrameEncoder::new(4, 2, 105);
    enc6.set_flags(FLAG_CLEAR);
    let b6 = enc6.finish();
    let d6 = decode_frame(&b6).expect("decode f6");
    surface.apply(&d6).expect("apply f6");
    assert!(surface.resident_images().is_empty());
    assert!(surface.live_placements().is_empty());
}
