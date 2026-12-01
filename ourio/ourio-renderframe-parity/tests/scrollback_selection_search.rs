//! Integration tests for bounded native scrollback, selection across tiled/floating panes,
//! and cross-pane search.

use ourio_renderframe::frame::{FrameEncoder, decode_frame};
use ourio_renderframe::records::{
    CLUSTER_CH_BASE, ClusterEntry, ClusterRecord, GeometryRecord, PANE_FLOATING,
    PANE_POPUP, PANE_SELECTABLE, PANE_UNDER_FLOATING, PaneRect, ScrollEntry,
    ScrollRecord, TypedRecord, WireCell,
};
use ourio_renderframe::surface::{RenderSurface, SurfaceCell};
use ourio_renderframe_parity::scrollback::{
    PaneScrollback, ScrollbackLimits, ScrollbackLine, ScrollbackStore,
};
use ourio_renderframe_parity::search::{
    CrossPaneSearcher, PaneLayer, PaneTarget, SearchOptions,
};
use ourio_renderframe_parity::selection::{GridPoint, SelectionEngine, SelectionMode};

fn ascii_cells(text: &str) -> Vec<WireCell> {
    text.chars()
        .map(|ch| WireCell {
            ch: ch as u32,
            ..WireCell::BLANK
        })
        .collect()
}

fn surface_line(text: &str, wrapped: bool) -> ScrollbackLine {
    let cells = text
        .chars()
        .map(|ch| SurfaceCell {
            ch,
            ..SurfaceCell::blank()
        })
        .collect();
    ScrollbackLine::from_cells(cells, wrapped)
}

#[test]
fn scrollback_enforces_max_lines_and_max_bytes_caps() {
    let line_sample = surface_line("abcdefghij", false);
    let one_line_bytes = line_sample.approx_bytes();

    // Line-count cap: max_lines = 3, generous max_bytes
    let mut by_lines = PaneScrollback::new(ScrollbackLimits {
        max_lines: 3,
        max_bytes: one_line_bytes * 100,
    })
    .unwrap();
    for i in 0..5 {
        let pushed = by_lines.push_line(surface_line(&format!("line-{i:04}-x"), false));
        assert!(pushed);
    }
    assert_eq!(by_lines.len(), 3);
    assert_eq!(by_lines.evicted_lines(), 2);
    assert_eq!(by_lines.line(0).unwrap().plain_text(), "line-0002-x");
    assert_eq!(by_lines.line(2).unwrap().plain_text(), "line-0004-x");

    // Memory-byte cap: allow at most 2 lines worth of bytes even though max_lines = 100
    let mut by_bytes = PaneScrollback::new(ScrollbackLimits {
        max_lines: 100,
        max_bytes: one_line_bytes * 2,
    })
    .unwrap();
    for i in 0..5 {
        let pushed = by_bytes.push_line(surface_line(&format!("mem-{i:04}-x"), false));
        assert!(pushed);
        assert!(by_bytes.total_bytes() <= by_bytes.limits().max_bytes);
    }
    assert_eq!(by_bytes.len(), 2);
    assert_eq!(by_bytes.evicted_lines(), 3);
    assert_eq!(by_bytes.line(0).unwrap().plain_text(), "mem-0003-x");
    assert_eq!(by_bytes.line(1).unwrap().plain_text(), "mem-0004-x");

    // Oversized single line larger than max_bytes is rejected without exceeding cap
    let huge = surface_line(&"Z".repeat(200), false);
    assert!(!by_bytes.push_line(huge));
    assert!(by_bytes.total_bytes() <= by_bytes.limits().max_bytes);
}

#[test]
fn scrollback_ingests_scroll_record_with_cluster_grapheme_fidelity() {
    let mut enc = FrameEncoder::new(10, 4, 1);
    let pane = PaneRect {
        x: 0,
        y: 0,
        cols: 10,
        rows: 4,
        top: 0,
        bottom: 0,
        left: 0,
        right: 0,
        flags: PANE_SELECTABLE,
    };
    enc.push_typed_record(TypedRecord::Geometry(GeometryRecord { panes: vec![pane] }));
    enc.push_typed_record(TypedRecord::Clusters(ClusterRecord {
        entries: vec![ClusterEntry {
            id: 0,
            text: "e\u{0301}".to_owned(),
        }],
    }));
    enc.push_typed_record(TypedRecord::Scroll(ScrollRecord {
        entries: vec![ScrollEntry { pane: 0, lines: 2 }],
    }));

    // Row 0: "caf" + cluster("e\u{0301}")
    let mut row0 = ascii_cells("caf");
    row0.push(WireCell {
        ch: CLUSTER_CH_BASE,
        width: 1,
        ..WireCell::BLANK
    });
    enc.push_row(0, 0, &row0);
    enc.push_row(1, 0, &ascii_cells("second-row"));

    let bytes = enc.finish();
    let decoded = decode_frame(&bytes).unwrap();
    let mut surface = RenderSurface::new(10, 4);
    surface.apply(&decoded).unwrap();

    let mut store = ScrollbackStore::new(ScrollbackLimits::default()).unwrap();
    let ingested = store.ingest_snapshot_scrolls(&surface.snapshot());
    assert_eq!(ingested, 2);

    let sb = store.pane(0).unwrap();
    assert_eq!(sb.len(), 2);
    assert_eq!(sb.line(0).unwrap().plain_text(), "cafe\u{0301}");
    assert_eq!(sb.line(1).unwrap().plain_text(), "second-row");
}

#[test]
fn selection_character_word_line_block_and_normalization() {
    let mut enc = FrameEncoder::new(12, 4, 1);
    let pane = PaneRect {
        x: 0,
        y: 0,
        cols: 12,
        rows: 4,
        top: 0,
        bottom: 0,
        left: 0,
        right: 0,
        flags: PANE_SELECTABLE,
    };
    enc.push_typed_record(TypedRecord::Geometry(GeometryRecord { panes: vec![pane] }));

    // Row 0: "hello_world " (wrapped = true)
    enc.push_row(0, 0, &ascii_cells("hello_world!"));
    // Row 1: "wide:" + wide CJK '界' (width=2) + continuation (width=0) + "ok"
    let mut row1 = ascii_cells("wide:");
    row1.push(WireCell {
        ch: '界' as u32,
        width: 2,
        ..WireCell::BLANK
    });
    row1.push(WireCell {
        ch: ' ' as u32,
        width: 0,
        ..WireCell::BLANK
    });
    row1.extend(ascii_cells("ok"));
    enc.push_row(1, 0, &row1);
    // Row 2: "alpha beta  "
    enc.push_row(2, 0, &ascii_cells("alpha beta"));

    let bytes = enc.finish();
    let decoded = decode_frame(&bytes).unwrap();
    let mut surface = RenderSurface::new(12, 4);
    surface.apply(&decoded).unwrap();
    let snap = surface.snapshot();

    // Character selection with reverse drag + soft-wrap join between row 0 and row 1
    let mut engine = SelectionEngine::new();
    engine.start_at(&snap, 8, 1, SelectionMode::Character);
    engine.update_end(&snap, 6, 0);
    let wrapped = [true, false, false, false];
    let text = engine.extract_text(&snap, Some(&wrapped));
    assert_eq!(text, "world!wide:界ok");

    // Word selection on row 0 col 2 -> "hello_world"
    engine.start_at(&snap, 2, 0, SelectionMode::Word);
    assert_eq!(engine.extract_text(&snap, None), "hello_world");

    // Line selection on row 2
    engine.start_at(&snap, 3, 2, SelectionMode::Line);
    assert_eq!(engine.extract_text(&snap, None), "alpha beta");

    // Block selection (reverse diagonal drag) across rows 0..=2, cols 0..=4
    engine.start_at(&snap, 4, 2, SelectionMode::Block);
    engine.update_end(&snap, 0, 0);
    assert_eq!(engine.extract_text(&snap, None), "hello\nwide:\nalpha");

    // Keyboard extend clamps cleanly to pane bounds
    engine.start_at(&snap, 0, 2, SelectionMode::Character);
    let norm = engine.extend_by(&snap, 50, 50).unwrap();
    assert_eq!(norm.end, GridPoint { col: 11, row: 3 });
}

#[test]
fn selection_respects_floating_pane_over_tiled_pane() {
    let mut enc = FrameEncoder::new(20, 6, 1);
    let tiled = PaneRect {
        x: 0,
        y: 0,
        cols: 20,
        rows: 6,
        top: 0,
        bottom: 0,
        left: 0,
        right: 0,
        flags: PANE_SELECTABLE | PANE_UNDER_FLOATING,
    };
    let floating = PaneRect {
        x: 4,
        y: 1,
        cols: 10,
        rows: 3,
        top: 0,
        bottom: 0,
        left: 0,
        right: 0,
        flags: PANE_SELECTABLE | PANE_FLOATING,
    };
    enc.push_typed_record(TypedRecord::Geometry(GeometryRecord {
        panes: vec![tiled, floating],
    }));
    enc.push_row(0, 0, &ascii_cells("TILED_BACKGROUND_ROW"));
    enc.push_row(1, 4, &ascii_cells("FLOAT_TEXT"));

    let bytes = enc.finish();
    let decoded = decode_frame(&bytes).unwrap();
    let mut surface = RenderSurface::new(20, 6);
    surface.apply(&decoded).unwrap();
    let snap = surface.snapshot();

    let mut engine = SelectionEngine::new();
    engine.start_at(&snap, 4, 1, SelectionMode::Line);
    let sel = engine.current().unwrap();
    assert_eq!(sel.pane_index, 1);
    assert_eq!(engine.extract_text(&snap, None), "FLOAT_TEXT");
}

#[test]
fn cross_pane_search_orders_by_z_layer_pane_and_recency_with_navigation() {
    let mut enc = FrameEncoder::new(20, 6, 1);
    let tiled = PaneRect {
        x: 0,
        y: 0,
        cols: 20,
        rows: 2,
        top: 0,
        bottom: 0,
        left: 0,
        right: 0,
        flags: PANE_SELECTABLE,
    };
    let floating = PaneRect {
        x: 0,
        y: 2,
        cols: 20,
        rows: 2,
        top: 0,
        bottom: 0,
        left: 0,
        right: 0,
        flags: PANE_SELECTABLE | PANE_FLOATING,
    };
    let popup = PaneRect {
        x: 0,
        y: 4,
        cols: 20,
        rows: 2,
        top: 0,
        bottom: 0,
        left: 0,
        right: 0,
        flags: PANE_SELECTABLE | PANE_POPUP,
    };
    enc.push_typed_record(TypedRecord::Geometry(GeometryRecord {
        panes: vec![tiled, floating, popup],
    }));
    enc.push_row(0, 0, &ascii_cells("tiled needle one"));
    enc.push_row(2, 0, &ascii_cells("float NEEDLE two"));
    enc.push_row(4, 0, &ascii_cells("popup Needle pop"));

    let bytes = enc.finish();
    let decoded = decode_frame(&bytes).unwrap();
    let mut surface = RenderSurface::new(20, 6);
    surface.apply(&decoded).unwrap();
    let snap = surface.snapshot();

    let mut store = ScrollbackStore::new(ScrollbackLimits::default()).unwrap();
    store
        .pane_mut(0)
        .push_line(surface_line("older needle history", false));
    store
        .pane_mut(0)
        .push_line(surface_line("newer needle history", false));

    let mut searcher = CrossPaneSearcher::new();
    let count = searcher.search(
        &snap,
        &store,
        "needle",
        SearchOptions {
            case_sensitive: false,
            max_matches: 16,
            include_scrollback: true,
        },
    );
    assert_eq!(count, 5);
    assert!(!searcher.is_truncated());

    let matches = searcher.matches();
    // Order: Popup -> Floating -> Tiled visible -> Tiled scrollback (newest first)
    assert_eq!(
        matches[0].target,
        PaneTarget::Visible {
            pane_index: 2,
            layer: PaneLayer::Popup
        }
    );
    assert_eq!((matches[0].col_start, matches[0].col_end), (6, 12));
    assert_eq!(
        matches[1].target,
        PaneTarget::Visible {
            pane_index: 1,
            layer: PaneLayer::Floating
        }
    );
    assert_eq!(
        matches[2].target,
        PaneTarget::Visible {
            pane_index: 0,
            layer: PaneLayer::Tiled
        }
    );
    assert_eq!(
        matches[3].target,
        PaneTarget::Scrollback {
            pane_index: 0,
            layer: PaneLayer::Tiled
        }
    );
    // Newest scrollback line (index 1) precedes older scrollback line (index 0)
    assert_eq!(matches[3].line_index, 1);
    assert_eq!(matches[4].line_index, 0);
    let first_target = matches[0].target;

    // Cursor navigation wraps cleanly forward and backward
    assert_eq!(searcher.current_index(), Some(0));
    assert_eq!(searcher.prev_match().unwrap().line_index, 0);
    assert_eq!(searcher.current_index(), Some(4));
    assert_eq!(searcher.next_match().unwrap().target, first_target);
    assert_eq!(searcher.current_index(), Some(0));

    // Exact-case + max_matches truncation
    let exact_count = searcher.search(
        &snap,
        &store,
        "needle",
        SearchOptions {
            case_sensitive: true,
            max_matches: 2,
            include_scrollback: true,
        },
    );
    assert_eq!(exact_count, 2);
    assert!(searcher.is_truncated());
}

#[test]
fn scrollback_multiple_scroll_entries_advance_row_offsets() {
    let mut enc = FrameEncoder::new(10, 4, 1);
    let pane = PaneRect {
        x: 0,
        y: 0,
        cols: 10,
        rows: 4,
        top: 0,
        bottom: 0,
        left: 0,
        right: 0,
        flags: PANE_SELECTABLE,
    };
    enc.push_typed_record(TypedRecord::Geometry(GeometryRecord { panes: vec![pane] }));
    enc.push_row(0, 0, &ascii_cells("ROW_00"));
    enc.push_row(1, 0, &ascii_cells("ROW_01"));
    enc.push_row(2, 0, &ascii_cells("ROW_02"));
    enc.push_row(3, 0, &ascii_cells("ROW_03"));

    let bytes = enc.finish();
    let decoded = decode_frame(&bytes).unwrap();
    let mut surface = RenderSurface::new(10, 4);
    surface.apply(&decoded).unwrap();

    let scroll = ScrollRecord {
        entries: vec![
            ScrollEntry { pane: 0, lines: 1 },
            ScrollEntry { pane: 0, lines: 2 },
        ],
    };
    let mut sb = PaneScrollback::new(ScrollbackLimits::default()).unwrap();
    let ingested = sb.ingest_scroll_record(&surface.snapshot(), 0, &scroll);
    assert_eq!(ingested, 3);
    assert_eq!(sb.line(0).unwrap().plain_text(), "ROW_00");
    assert_eq!(sb.line(1).unwrap().plain_text(), "ROW_01");
    assert_eq!(sb.line(2).unwrap().plain_text(), "ROW_02");
}

#[test]
fn selection_requires_selectable_flag_and_handles_wide_char_continuations() {
    let mut enc = FrameEncoder::new(12, 3, 1);
    let selectable_bg = PaneRect {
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
    let non_selectable_overlay = PaneRect {
        x: 0,
        y: 0,
        cols: 12,
        rows: 3,
        top: 0,
        bottom: 0,
        left: 0,
        right: 0,
        flags: PANE_POPUP, // deliberately lacks PANE_SELECTABLE
    };
    enc.push_typed_record(TypedRecord::Geometry(GeometryRecord {
        panes: vec![selectable_bg, non_selectable_overlay],
    }));

    // Row 0: "a" + '界'(w=2) + cont(w=0) + '。'(w=2) + cont(w=0) + "b" + '\u{3000}'(w=2) + cont(w=0) + "c"
    let row0 = vec![
        WireCell {
            ch: 'a' as u32,
            width: 1,
            ..WireCell::BLANK
        },
        WireCell {
            ch: '界' as u32,
            width: 2,
            ..WireCell::BLANK
        },
        WireCell {
            ch: ' ' as u32,
            width: 0,
            ..WireCell::BLANK
        },
        WireCell {
            ch: '。' as u32,
            width: 2,
            ..WireCell::BLANK
        },
        WireCell {
            ch: ' ' as u32,
            width: 0,
            ..WireCell::BLANK
        },
        WireCell {
            ch: 'b' as u32,
            width: 1,
            ..WireCell::BLANK
        },
        WireCell {
            ch: '\u{3000}' as u32,
            width: 2,
            ..WireCell::BLANK
        },
        WireCell {
            ch: ' ' as u32,
            width: 0,
            ..WireCell::BLANK
        },
        WireCell {
            ch: 'c' as u32,
            width: 1,
            ..WireCell::BLANK
        },
    ];
    enc.push_row(0, 0, &row0);

    let bytes = enc.finish();
    let decoded = decode_frame(&bytes).unwrap();
    let mut surface = RenderSurface::new(12, 3);
    surface.apply(&decoded).unwrap();
    let snap = surface.snapshot();

    // Hit-test must skip non-selectable popup and land on pane 0
    let mut engine = SelectionEngine::new();
    let sel = engine
        .start_at(&snap, 0, 0, SelectionMode::Character)
        .unwrap();
    assert_eq!(sel.pane_index, 0);

    // Word selection on 'b' (col 5) must NOT swallow '。' (col 3..=4) or U+3000 (col 6..=7)
    engine.start_at(&snap, 5, 0, SelectionMode::Word);
    assert_eq!(engine.extract_text(&snap, None), "b");

    // Word selection on continuation of '。' (col 4) must NOT treat it as a word char
    engine.start_at(&snap, 4, 0, SelectionMode::Word);
    assert_eq!(engine.extract_text(&snap, None), "。");

    // Character selection starting on right half (col 2, width == 0) of '界' must snap to col 1
    engine.start_at(&snap, 2, 0, SelectionMode::Character);
    assert_eq!(engine.extract_text(&snap, None), "界");

    // Block selection starting on right half (col 2, width == 0) of '界' must snap to col 1
    engine.start_at(&snap, 2, 0, SelectionMode::Block);
    assert_eq!(engine.extract_text(&snap, None), "界");

    // extract_scrollback_text starting on right half (col 2) of '界' must snap to col 1
    let mut sb = PaneScrollback::new(ScrollbackLimits::default()).unwrap();
    sb.push_line(
        ScrollbackLine::from_snapshot_row(&snap, &selectable_bg, 0, false).unwrap(),
    );
    let sb_text = ourio_renderframe_parity::selection::extract_scrollback_text(
        &sb,
        0,
        2,
        0,
        2,
        SelectionMode::Character,
    );
    assert_eq!(sb_text, "界");
}

#[test]
fn search_orders_plugin_ui_above_floating_and_enforces_cell_boundaries() {
    use ourio_renderframe::records::PANE_PLUGIN_UI;

    let mut enc = FrameEncoder::new(20, 4, 1);
    let floating = PaneRect {
        x: 0,
        y: 0,
        cols: 20,
        rows: 1,
        top: 0,
        bottom: 0,
        left: 0,
        right: 0,
        flags: PANE_SELECTABLE | PANE_FLOATING,
    };
    let plugin_ui = PaneRect {
        x: 0,
        y: 1,
        cols: 20,
        rows: 1,
        top: 0,
        bottom: 0,
        left: 0,
        right: 0,
        flags: PANE_SELECTABLE | PANE_PLUGIN_UI,
    };
    let tiled = PaneRect {
        x: 0,
        y: 2,
        cols: 20,
        rows: 2,
        top: 0,
        bottom: 0,
        left: 0,
        right: 0,
        flags: PANE_SELECTABLE,
    };
    enc.push_typed_record(TypedRecord::Geometry(GeometryRecord {
        panes: vec![floating, plugin_ui, tiled],
    }));
    enc.push_typed_record(TypedRecord::Clusters(ClusterRecord {
        entries: vec![ClusterEntry {
            id: 0,
            text: "e\u{0301}".to_owned(),
        }],
    }));
    enc.push_row(0, 0, &ascii_cells("tag float"));
    enc.push_row(1, 0, &ascii_cells("tag plug"));

    // Row 2: "caf" + Cluster("e\u{0301}") + " cafe"
    let mut row2 = ascii_cells("caf");
    row2.push(WireCell {
        ch: CLUSTER_CH_BASE,
        width: 1,
        ..WireCell::BLANK
    });
    row2.extend(ascii_cells(" cafe"));
    enc.push_row(2, 0, &row2);

    // Row 3: 'İ' + " i"
    let mut row3 = vec![WireCell {
        ch: 'İ' as u32,
        width: 1,
        ..WireCell::BLANK
    }];
    row3.extend(ascii_cells(" i"));
    enc.push_row(3, 0, &row3);

    let bytes = enc.finish();
    let decoded = decode_frame(&bytes).unwrap();
    let mut surface = RenderSurface::new(20, 4);
    surface.apply(&decoded).unwrap();
    let snap = surface.snapshot();
    let store = ScrollbackStore::new(ScrollbackLimits::default()).unwrap();

    // F4: PluginUi must rank above Floating (Popup > PluginUi > Floating > Tiled)
    let mut searcher = CrossPaneSearcher::new();
    assert_eq!(
        searcher.search(&snap, &store, "tag", SearchOptions::default()),
        2
    );
    assert_eq!(
        searcher.matches()[0].target,
        PaneTarget::Visible {
            pane_index: 1,
            layer: PaneLayer::PluginUi,
        }
    );
    assert_eq!(
        searcher.matches()[1].target,
        PaneTarget::Visible {
            pane_index: 0,
            layer: PaneLayer::Floating,
        }
    );
    assert_eq!(
        PaneLayer::from_flags(PANE_FLOATING | PANE_PLUGIN_UI),
        PaneLayer::PluginUi
    );

    // F5: "cafe" must NOT match "caf" + Cluster("e\u{0301}"), ONLY the whole-cell "cafe" at cols 5..9
    assert_eq!(
        searcher.search(&snap, &store, "cafe", SearchOptions::default()),
        1
    );
    assert_eq!(
        (
            searcher.matches()[0].col_start,
            searcher.matches()[0].col_end
        ),
        (5, 9)
    );

    // F5: case-insensitive "i" must NOT match 'İ' (col 0), ONLY the whole-cell 'i' at col 2..3
    assert_eq!(
        searcher.search(&snap, &store, "i", SearchOptions::default()),
        1
    );
    assert_eq!(
        (
            searcher.matches()[0].col_start,
            searcher.matches()[0].col_end
        ),
        (2, 3)
    );
}
