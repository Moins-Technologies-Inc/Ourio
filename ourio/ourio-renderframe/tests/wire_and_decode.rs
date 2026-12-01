//! Wire codec, binary `RenderFrame` decoder, and `RenderSurface` integration tests.

use std::io::Cursor;

use ourio_renderframe::error::{DecodeError, ProtoError};
use ourio_renderframe::frame::{
    CELL_LEN, FLAG_CLEAR, FLAG_FULL_REPAINT, FrameEncoder, HEADER_LEN,
    OLDEST_WIRE_VERSION, WIRE_VERSION, decode_frame,
};
use ourio_renderframe::proto::{
    CliAssets, ClientToServerMsg, DEFAULT_MAX_IPC_FRAME_BYTES, ExitReason, MirrorAttach,
    MirrorCloseReason, MirrorInput, PaneId, PaneMirrorSourceMessage,
    PaneMirrorViewerMessage, PaneReference, ServerToClientMsg, Size,
    decode_client_to_server, decode_pane_mirror_source, decode_pane_mirror_viewer,
    decode_server_to_client, encode_client_to_server, encode_pane_mirror_source,
    encode_pane_mirror_viewer, encode_server_to_client, read_framed_message,
    write_framed_message,
};
use ourio_renderframe::records::{
    ATTR_BOLD, CLUSTER_CH_BASE, ClusterEntry, ClusterRecord, CursorShape, CursorState,
    GeometryRecord, GraphicsMedium, GraphicsRecord, LINK_NONE, LinkEntry, LinkRecord,
    MAX_CLUSTER_ENTRY_LEN, MAX_LINK_URI_LEN, PANE_FOCUSED, PANE_FRAMED, PaneRect,
    ScrollEntry, ScrollRecord, ShiftEntry, ShiftRecord, TypedRecord, WireCell, WireColor,
};
use ourio_renderframe::surface::{MAX_UNACKED_FRAMES, RenderSurface};

#[test]
fn proto_roundtrip_client_to_server_variants() {
    let cases = vec![
        ClientToServerMsg::FirstClientConnected {
            cli_assets: CliAssets {
                terminal_window_size: Some(Size {
                    cols: 120,
                    rows: 40,
                }),
            },
            is_web_client: false,
        },
        ClientToServerMsg::AttachClient {
            cli_assets: CliAssets {
                terminal_window_size: Some(Size { cols: 80, rows: 24 }),
            },
            tab_position_to_focus: Some(2),
            pane_to_focus: Some(PaneReference {
                pane_id: 7,
                is_plugin: false,
            }),
            is_web_client: true,
        },
        ClientToServerMsg::TerminalResize {
            new_size: Some(Size {
                cols: 160,
                rows: 50,
            }),
        },
        ClientToServerMsg::ClientExited,
        ClientToServerMsg::KittyGraphicsSupport {
            supported: true,
            local_media: true,
        },
        ClientToServerMsg::SixelSupport { supported: true },
        ClientToServerMsg::KittyZlibSupport { supported: true },
        ClientToServerMsg::StructuredRenderSupport {
            supported: true,
            row_shifts: true,
        },
        ClientToServerMsg::RenderFrameAck { seq: 42_000 },
        ClientToServerMsg::PaneMirror {
            payload: vec![1, 2, 3, 4],
        },
    ];

    for msg in cases {
        let mut buf = Vec::new();
        encode_client_to_server(&msg, &mut buf);
        let decoded =
            decode_client_to_server(&buf).expect("round-trip decode must succeed");
        assert_eq!(decoded, msg);
    }
}

#[test]
fn proto_roundtrip_server_to_client_variants() {
    let cases = vec![
        ServerToClientMsg::Render {
            content: "hello".to_string(),
        },
        ServerToClientMsg::Exit {
            exit_reason: ExitReason::NormalDetached,
            payload: Some("bye".to_string()),
        },
        ServerToClientMsg::Connected,
        ServerToClientMsg::RenderFrame {
            frame: vec![4, 3, 80, 0, 24, 0],
        },
        ServerToClientMsg::PaneMirror {
            payload: vec![9, 8, 7],
        },
    ];

    for msg in cases {
        let mut buf = Vec::new();
        encode_server_to_client(&msg, &mut buf);
        let decoded =
            decode_server_to_client(&buf).expect("round-trip decode must succeed");
        assert_eq!(decoded, msg);
    }
}

#[test]
fn proto_roundtrip_pane_mirror_messages() {
    let viewer_cases = vec![
        PaneMirrorViewerMessage::Attach(MirrorAttach {
            version: 1,
            capabilities: vec!["structured-frame".to_string(), "bytes".to_string()],
            target_pane_id: PaneId::Terminal(3),
            viewer_size: Size {
                cols: 100,
                rows: 30,
            },
            focused: true,
            resize_allowed: false,
            view_only: false,
            viewer_sessions: vec!["sess-a".to_string()],
        }),
        PaneMirrorViewerMessage::Input(MirrorInput::Bytes(b"ls\r".to_vec())),
        PaneMirrorViewerMessage::Input(MirrorInput::Paste(b"pasted text".to_vec())),
        PaneMirrorViewerMessage::Resize {
            size: Size {
                cols: 120,
                rows: 40,
            },
            focused: true,
            resize_allowed: true,
        },
        PaneMirrorViewerMessage::FrameAck { seq: 99 },
        PaneMirrorViewerMessage::Detach,
        PaneMirrorViewerMessage::Park,
        PaneMirrorViewerMessage::Unpark {
            resize_allowed: true,
        },
    ];

    for msg in viewer_cases {
        let mut buf = Vec::new();
        encode_pane_mirror_viewer(&msg, &mut buf);
        let decoded =
            decode_pane_mirror_viewer(&buf).expect("viewer round-trip must succeed");
        assert_eq!(decoded, msg);
    }

    let source_cases = vec![
        PaneMirrorSourceMessage::Attached {
            version: 1,
            capabilities: vec!["structured-frame".to_string()],
            pane_size: Size { cols: 80, rows: 24 },
        },
        PaneMirrorSourceMessage::Frame {
            frame: vec![4, 0, 80, 0],
            alternate_screen: true,
        },
        PaneMirrorSourceMessage::Closed {
            reason: MirrorCloseReason::PaneClosed,
            detail: "closed".to_string(),
        },
        PaneMirrorSourceMessage::PinState {
            pinned: true,
            pane_size: Size { cols: 80, rows: 24 },
        },
    ];

    for msg in source_cases {
        let mut buf = Vec::new();
        encode_pane_mirror_source(&msg, &mut buf);
        let decoded =
            decode_pane_mirror_source(&buf).expect("source round-trip must succeed");
        assert_eq!(decoded, msg);
    }
}

#[test]
fn proto_rejects_malformed_varint_wire_type_and_oversized_frame() {
    // Unterminated varint (all high bits set, > 10 bytes)
    let bad_varint = [0x80u8; 12];
    assert!(matches!(
        decode_server_to_client(&bad_varint),
        Err(ProtoError::MalformedVarint)
    ));

    // Invalid wire type 6 (tag = 1, wire_type = 6 -> (1 << 3) | 6 = 0x0e)
    let bad_wire_type = [0x0eu8, 0x00];
    assert!(matches!(
        decode_server_to_client(&bad_wire_type),
        Err(ProtoError::InvalidWireType(6))
    ));

    // Truncated length-delimited field: tag 20 (RenderFrame), wire type 2, len 100, only 2 bytes
    let truncated = [(20u8 << 3) | 2, 100, 0xaa, 0xbb];
    assert!(matches!(
        decode_server_to_client(&truncated),
        Err(ProtoError::UnexpectedEof)
    ));

    // Bounded IPC framing rejects frame > max_ipc_frame_bytes
    let mut framed = Vec::new();
    framed.extend_from_slice(&(1024u32).to_le_bytes());
    framed.extend_from_slice(&[0u8; 1024]);
    let mut cursor = Cursor::new(framed);
    let mut scratch = Vec::new();
    let err = read_framed_message(&mut cursor, &mut scratch, 256)
        .expect_err("frame over limit must fail");
    assert!(matches!(
        err,
        ProtoError::FrameTooLarge {
            len: 1024,
            max: 256
        }
    ));

    // Valid framed write/read round-trip
    let mut wire = Vec::new();
    write_framed_message(&mut wire, b"abc", DEFAULT_MAX_IPC_FRAME_BYTES)
        .expect("write framed must succeed");
    let mut reader = Cursor::new(wire);
    let mut out = Vec::new();
    read_framed_message(&mut reader, &mut out, DEFAULT_MAX_IPC_FRAME_BYTES)
        .expect("read framed must succeed");
    assert_eq!(out, b"abc");
}

#[test]
fn decode_renderframe_versions_and_all_typed_records() {
    for version in OLDEST_WIRE_VERSION..=WIRE_VERSION {
        let mut enc = FrameEncoder::new(10, 4, 7);
        enc.set_version(version);
        enc.set_flags(FLAG_FULL_REPAINT | FLAG_CLEAR);
        enc.set_cursor(CursorState {
            x: 3,
            y: 1,
            shape: CursorShape::Beam,
            blinking: true,
            visible: true,
        });
        let cell = WireCell {
            ch: 'A' as u32,
            fg: WireColor::Rgb(0x11, 0x22, 0x33).encode(),
            bg: WireColor::Indexed(196).encode(),
            underline_color: WireColor::Named(4).encode(),
            attrs: ATTR_BOLD,
            width: 1,
            link: 1,
        };
        enc.push_row(0, 0, &[cell, WireCell::BLANK]);
        enc.push_typed_record(TypedRecord::Graphics(GraphicsRecord::Residency {
            id: 10,
            width: 2,
            height: 2,
            format: 0,
            medium: GraphicsMedium::Inline,
            byte_len: 4,
            data: vec![1, 2, 3, 4],
        }));
        enc.push_typed_record(TypedRecord::Graphics(GraphicsRecord::Placement {
            image_id: 10,
            placement_id: 1,
            cell_x: 0,
            cell_y: 0,
            offset_x: 0,
            offset_y: 0,
            source_x: 0,
            source_y: 0,
            source_w: 2,
            source_h: 2,
            z: -1,
        }));
        enc.push_typed_record(TypedRecord::Graphics(GraphicsRecord::DeleteImage {
            id: 10,
        }));
        enc.push_typed_record(TypedRecord::Graphics(GraphicsRecord::DeletePlacement {
            image_id: 10,
            placement_id: 1,
        }));
        enc.push_typed_record(TypedRecord::Graphics(GraphicsRecord::Clear));
        enc.push_typed_record(TypedRecord::Graphics(GraphicsRecord::SixelChunk {
            cell_x: 1,
            cell_y: 1,
            pixel_x: 0,
            pixel_y: 0,
            pixel_w: 8,
            pixel_h: 8,
            payload: b"#0;2;100;0;0".to_vec(),
        }));
        enc.push_typed_record(TypedRecord::Geometry(GeometryRecord {
            panes: vec![PaneRect {
                x: 0,
                y: 0,
                cols: 10,
                rows: 4,
                top: 0,
                bottom: 0,
                left: 0,
                right: 0,
                flags: PANE_FRAMED | PANE_FOCUSED,
            }],
        }));
        enc.push_typed_record(TypedRecord::Links(LinkRecord {
            entries: vec![LinkEntry {
                id: 1,
                uri: "https://example.org".to_string(),
            }],
        }));
        let mut expected_records = 9usize;
        if version >= 3 {
            enc.push_typed_record(TypedRecord::Scroll(ScrollRecord {
                entries: vec![ScrollEntry { pane: 0, lines: -2 }],
            }));
            expected_records += 1;
        }
        if version >= 4 {
            enc.push_typed_record(TypedRecord::Clusters(ClusterRecord {
                entries: vec![ClusterEntry {
                    id: 0,
                    text: "👨‍👩‍👧‍👦".to_string(),
                }],
            }));
            expected_records += 1;
        }
        enc.push_typed_record(TypedRecord::Shifts(ShiftRecord {
            entries: vec![ShiftEntry {
                x: 0,
                y: 0,
                cols: 10,
                rows: 4,
                lines: 1,
            }],
        }));
        enc.set_sideband(b"\x1b]0;title\x07");

        let bytes = enc.finish();
        let frame = decode_frame(&bytes).expect("valid frame must decode");
        assert_eq!(frame.header.version, version);
        assert_eq!(frame.header.cols, 10);
        assert_eq!(frame.header.rows, 4);
        assert_eq!(frame.header.seq, 7);
        assert_eq!(frame.header.cursor.shape, CursorShape::Beam);
        assert!(frame.header.cursor.blinking);
        assert!(frame.header.cursor.visible);
        assert_eq!(frame.rows.len(), 1);
        assert_eq!(frame.cells.len(), 2);
        assert_eq!(frame.typed_records.len(), expected_records);
        assert_eq!(frame.sideband, b"\x1b]0;title\x07");
    }
}

#[test]
fn decode_renderframe_rejects_malformed_headers_and_records() {
    // Too short
    assert!(matches!(
        decode_frame(&[0u8; HEADER_LEN - 1]),
        Err(DecodeError::TooShort)
    ));

    // Unsupported version 1 and 5
    for bad_ver in [1u8, 5u8] {
        let mut buf = vec![0u8; HEADER_LEN];
        buf[0] = bad_ver;
        assert!(matches!(
            decode_frame(&buf),
            Err(DecodeError::UnsupportedVersion(v)) if v == bad_ver
        ));
    }

    // Misaligned cells_offset
    let mut enc = FrameEncoder::new(4, 2, 1);
    enc.push_row(0, 0, &[WireCell::BLANK]);
    let mut bytes = enc.finish();
    // Corrupt cells_offset (bytes 24..28) to odd value
    let bad_off = (HEADER_LEN as u32 + 9).to_le_bytes();
    bytes[24..28].copy_from_slice(&bad_off);
    assert!(matches!(
        decode_frame(&bytes),
        Err(DecodeError::MisalignedSection { .. })
    ));

    // cells_len not divisible by CELL_LEN (20)
    let mut bytes = FrameEncoder::new(4, 2, 1).finish();
    bytes.extend_from_slice(&[0u8; 24]);
    let off = (HEADER_LEN as u32).to_le_bytes();
    let bad_len = (CELL_LEN as u32 - 1).to_le_bytes();
    bytes[24..28].copy_from_slice(&off);
    bytes[28..32].copy_from_slice(&bad_len);
    assert!(matches!(
        decode_frame(&bytes),
        Err(DecodeError::InvalidCellsLength(_))
    ));

    // RowRecord out of bounds (x0 + len > cols)
    let mut enc = FrameEncoder::new(4, 2, 1);
    enc.push_row(0, 3, &[WireCell::BLANK, WireCell::BLANK]);
    let bytes = enc.finish();
    assert!(matches!(
        decode_frame(&bytes),
        Err(DecodeError::RowOutOfBounds { .. })
    ));

    // LinkRecord with URI > MAX_LINK_URI_LEN rejected
    let mut enc = FrameEncoder::new(4, 2, 1);
    enc.push_typed_record(TypedRecord::Links(LinkRecord {
        entries: vec![LinkEntry {
            id: 1,
            uri: "a".repeat(MAX_LINK_URI_LEN + 1),
        }],
    }));
    let bytes = enc.finish();
    assert!(matches!(
        decode_frame(&bytes),
        Err(DecodeError::InvalidRecord { kind: 7, .. })
    ));

    // LinkRecord with LINK_NONE (0) rejected
    let mut enc = FrameEncoder::new(4, 2, 1);
    enc.push_typed_record(TypedRecord::Links(LinkRecord {
        entries: vec![LinkEntry {
            id: LINK_NONE,
            uri: "https://example.org".to_string(),
        }],
    }));
    let bytes = enc.finish();
    assert!(matches!(
        decode_frame(&bytes),
        Err(DecodeError::InvalidRecord { kind: 7, .. })
    ));

    // ClusterRecord with entry > MAX_CLUSTER_ENTRY_LEN rejected
    let mut enc = FrameEncoder::new(4, 2, 1);
    enc.push_typed_record(TypedRecord::Clusters(ClusterRecord {
        entries: vec![ClusterEntry {
            id: 0,
            text: "x".repeat(MAX_CLUSTER_ENTRY_LEN + 1),
        }],
    }));
    let bytes = enc.finish();
    assert!(matches!(
        decode_frame(&bytes),
        Err(DecodeError::InvalidRecord { kind: 9, .. })
    ));
}

#[test]
fn render_surface_reuses_allocation_and_applies_shifts_clusters_links_and_pacing() {
    let mut surface = RenderSurface::new(4, 3);
    let initial_ptr = surface.snapshot().cells().as_ptr();
    let initial_cap = surface.buffer_capacity();

    // Frame 0: full repaint with row 0 = "ABCD", row 1 = "EFGH", cluster on (0,2), link on (0,0)
    let mut enc0 = FrameEncoder::new(4, 3, 10);
    enc0.set_flags(FLAG_FULL_REPAINT | FLAG_CLEAR);
    let mk = |ch: char, link: u8| WireCell {
        ch: ch as u32,
        link,
        ..WireCell::BLANK
    };
    enc0.push_row(0, 0, &[mk('A', 1), mk('B', 0), mk('C', 0), mk('D', 0)]);
    enc0.push_row(1, 0, &[mk('E', 0), mk('F', 0), mk('G', 0), mk('H', 0)]);
    enc0.push_row(
        2,
        0,
        &[WireCell {
            ch: CLUSTER_CH_BASE,
            ..WireCell::BLANK
        }],
    );
    enc0.push_typed_record(TypedRecord::Links(LinkRecord {
        entries: vec![LinkEntry {
            id: 1,
            uri: "https://example.org/doc".to_string(),
        }],
    }));
    enc0.push_typed_record(TypedRecord::Clusters(ClusterRecord {
        entries: vec![ClusterEntry {
            id: 0,
            text: "e\u{0301}".to_string(),
        }],
    }));
    let f0 = enc0.finish();
    let d0 = decode_frame(&f0).expect("f0 decode");
    surface.apply(&d0).expect("f0 apply");

    // Verify no reallocation on matching dimensions
    assert_eq!(surface.snapshot().cells().as_ptr(), initial_ptr);
    assert_eq!(surface.buffer_capacity(), initial_cap);
    assert_eq!(surface.last_seq(), Some(10));
    assert_eq!(surface.unacked_frames(), 1);
    assert_eq!(
        surface
            .snapshot()
            .cell(0, 0)
            .expect("0,0")
            .link_uri
            .as_deref(),
        Some("https://example.org/doc")
    );
    assert_eq!(
        surface
            .snapshot()
            .cell(0, 2)
            .expect("0,2")
            .cluster
            .as_deref(),
        Some("e\u{0301}")
    );

    // Frame 1: shift up 1 line inside (0..4, 0..3), then write "ZZZZ" on bottom row 2
    let mut enc1 = FrameEncoder::new(4, 3, 11);
    enc1.push_typed_record(TypedRecord::Shifts(ShiftRecord {
        entries: vec![ShiftEntry {
            x: 0,
            y: 0,
            cols: 4,
            rows: 3,
            lines: 1,
        }],
    }));
    enc1.push_row(2, 0, &[mk('Z', 0), mk('Z', 0), mk('Z', 0), mk('Z', 0)]);
    let f1 = enc1.finish();
    let d1 = decode_frame(&f1).expect("f1 decode");
    surface.apply(&d1).expect("f1 apply");

    assert_eq!(surface.snapshot().cells().as_ptr(), initial_ptr);
    assert_eq!(surface.snapshot().cell(0, 0).expect("0,0").ch, 'E');
    assert_eq!(
        surface
            .snapshot()
            .cell(0, 1)
            .expect("0,1")
            .cluster
            .as_deref(),
        Some("e\u{0301}")
    );
    assert_eq!(surface.snapshot().cell(0, 2).expect("0,2").ch, 'Z');

    assert_eq!(surface.unacked_frames(), 2);
    assert!(surface.needs_ack());
    surface.ack_frame(11);
    assert_eq!(surface.unacked_frames(), 0);
    assert!(!surface.needs_ack());
    assert_eq!(MAX_UNACKED_FRAMES, 1);
}

#[test]
fn decode_renderframe_rejects_version_invalid_records() {
    // v2 rejects ScrollRecord (kind=8)
    let mut enc_v2 = FrameEncoder::new(4, 2, 1);
    enc_v2.set_version(2);
    enc_v2.push_typed_record(TypedRecord::Scroll(ScrollRecord {
        entries: vec![ScrollEntry { pane: 0, lines: 1 }],
    }));
    let bytes = enc_v2.finish();
    assert!(matches!(
        decode_frame(&bytes),
        Err(DecodeError::InvalidRecord { kind: 8, .. })
    ));

    // v3 rejects ClusterRecord (kind=9)
    let mut enc_v3 = FrameEncoder::new(4, 2, 1);
    enc_v3.set_version(3);
    enc_v3.push_typed_record(TypedRecord::Clusters(ClusterRecord {
        entries: vec![ClusterEntry {
            id: 0,
            text: "e\u{0301}".to_string(),
        }],
    }));
    let bytes = enc_v3.finish();
    assert!(matches!(
        decode_frame(&bytes),
        Err(DecodeError::InvalidRecord { kind: 9, .. })
    ));

    // v3 rejects WireCell referencing CLUSTER_CH_BASE
    let mut enc_v3_cell = FrameEncoder::new(4, 2, 1);
    enc_v3_cell.set_version(3);
    enc_v3_cell.push_row(
        0,
        0,
        &[WireCell {
            ch: CLUSTER_CH_BASE,
            ..WireCell::BLANK
        }],
    );
    let bytes = enc_v3_cell.finish();
    assert!(matches!(
        decode_frame(&bytes),
        Err(DecodeError::InvalidRecord { kind: 9, .. })
    ));
}

#[test]
fn decode_renderframe_rejects_duplicate_and_dangling_clusters() {
    // Duplicate cluster ID within a single ClusterRecord
    let mut enc_dup1 = FrameEncoder::new(4, 2, 1);
    enc_dup1.push_typed_record(TypedRecord::Clusters(ClusterRecord {
        entries: vec![
            ClusterEntry {
                id: 5,
                text: "a\u{0301}".to_string(),
            },
            ClusterEntry {
                id: 5,
                text: "e\u{0301}".to_string(),
            },
        ],
    }));
    let bytes = enc_dup1.finish();
    assert!(matches!(
        decode_frame(&bytes),
        Err(DecodeError::InvalidRecord { kind: 9, .. })
    ));

    // Duplicate cluster ID across two ClusterRecords in the same frame
    let mut enc_dup2 = FrameEncoder::new(4, 2, 1);
    enc_dup2.push_typed_record(TypedRecord::Clusters(ClusterRecord {
        entries: vec![ClusterEntry {
            id: 2,
            text: "a\u{0301}".to_string(),
        }],
    }));
    enc_dup2.push_typed_record(TypedRecord::Clusters(ClusterRecord {
        entries: vec![ClusterEntry {
            id: 2,
            text: "o\u{0301}".to_string(),
        }],
    }));
    let bytes = enc_dup2.finish();
    assert!(matches!(
        decode_frame(&bytes),
        Err(DecodeError::InvalidRecord { kind: 9, .. })
    ));

    // Dangling cluster ID in WireCell
    let mut enc_dangling = FrameEncoder::new(4, 2, 1);
    enc_dangling.push_row(
        0,
        0,
        &[WireCell {
            ch: CLUSTER_CH_BASE + 7,
            ..WireCell::BLANK
        }],
    );
    let bytes = enc_dangling.finish();
    assert!(matches!(
        decode_frame(&bytes),
        Err(DecodeError::InvalidRecord { kind: 9, .. })
    ));

    // Overflow cluster ID (> u16::MAX)
    let mut enc_overflow = FrameEncoder::new(4, 2, 1);
    enc_overflow.push_row(
        0,
        0,
        &[WireCell {
            ch: CLUSTER_CH_BASE + u32::from(u16::MAX) + 1,
            ..WireCell::BLANK
        }],
    );
    let bytes = enc_overflow.finish();
    assert!(matches!(
        decode_frame(&bytes),
        Err(DecodeError::InvalidRecord { kind: 9, .. })
    ));
}

#[test]
fn decode_renderframe_rejects_overlapping_sections() {
    let mut enc = FrameEncoder::new(4, 2, 1);
    enc.push_row(0, 0, &[WireCell::BLANK]);
    enc.push_typed_record(TypedRecord::Graphics(GraphicsRecord::Clear));
    enc.set_sideband(b"ok");
    let valid = enc.finish();

    // 1. cells_offset overlaps rows (HEADER_LEN instead of HEADER_LEN + 8)
    let mut bad_cells = valid.clone();
    bad_cells[24..28].copy_from_slice(&(HEADER_LEN as u32).to_le_bytes());
    assert!(decode_frame(&bad_cells).is_err());

    // 2. graphics_offset overlaps cells
    let mut bad_gfx = valid.clone();
    let cells_off = u32::from_le_bytes([valid[24], valid[25], valid[26], valid[27]]);
    bad_gfx[32..36].copy_from_slice(&cells_off.to_le_bytes());
    assert!(decode_frame(&bad_gfx).is_err());

    // 3. sideband_offset overlaps graphics
    let mut bad_sb = valid.clone();
    let gfx_off = u32::from_le_bytes([valid[32], valid[33], valid[34], valid[35]]);
    bad_sb[40..44].copy_from_slice(&gfx_off.to_le_bytes());
    assert!(decode_frame(&bad_sb).is_err());
}

#[test]
fn proto_skips_unknown_trailing_fields_and_preserves_known_variant() {
    // Unknown varint field: tag 99, wire 0, value 42
    // tag 99 << 3 | 0 = 792 = 0x318 -> varint [0x98, 0x06], value [42]
    let unknown_varint: [u8; 3] = [0x98, 0x06, 42];
    // Unknown length-delimited field: tag 100, wire 2, len 3, payload "xyz"
    // tag 100 << 3 | 2 = 802 = 0x322 -> varint [0xa2, 0x06], len [3], b"xyz"
    let unknown_len: [u8; 6] = [0xa2, 0x06, 3, b'x', b'y', b'z'];

    // ServerToClientMsg::RenderFrame + unknown varint + unknown len-delimited
    let s2c = ServerToClientMsg::RenderFrame {
        frame: vec![4, 0, 80, 0],
    };
    let mut s2c_buf = Vec::new();
    encode_server_to_client(&s2c, &mut s2c_buf);
    s2c_buf.extend_from_slice(&unknown_varint);
    s2c_buf.extend_from_slice(&unknown_len);
    assert_eq!(
        decode_server_to_client(&s2c_buf).expect("must preserve RenderFrame"),
        s2c
    );

    // PaneMirrorSourceMessage::Frame + unknown varint + unknown len-delimited
    let src = PaneMirrorSourceMessage::Frame {
        frame: vec![4, 1, 20, 0],
        alternate_screen: true,
    };
    let mut src_buf = Vec::new();
    encode_pane_mirror_source(&src, &mut src_buf);
    src_buf.extend_from_slice(&unknown_varint);
    src_buf.extend_from_slice(&unknown_len);
    assert_eq!(
        decode_pane_mirror_source(&src_buf).expect("must preserve mirror Frame"),
        src
    );

    // PaneMirrorViewerMessage::FrameAck + unknown varint + unknown len-delimited
    let viewer = PaneMirrorViewerMessage::FrameAck { seq: 55 };
    let mut viewer_buf = Vec::new();
    encode_pane_mirror_viewer(&viewer, &mut viewer_buf);
    viewer_buf.extend_from_slice(&unknown_varint);
    viewer_buf.extend_from_slice(&unknown_len);
    assert_eq!(
        decode_pane_mirror_viewer(&viewer_buf).expect("must preserve viewer FrameAck"),
        viewer
    );
}
