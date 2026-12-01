//! Integration tests for hierarchical scoped history search and Zellij
//! resurrection continuity backed by `SessionMapStore` and `ReadOnlyAtuinReader`.

use std::path::Path;
use std::time::Duration;

use atuin_client::database::Sqlite;
use atuin_client::history::History;
use ourio_atuin::ReadOnlyAtuinReader;
use ourio_history_search::{
    HistoryScope, HistorySearchConfig, HistorySearchEngine, HistorySearchQuery,
    HistorySearchUiState, HistorySource, ScrollbackStore,
};
use ourio_session_map::{BindingInput, PredecessorRef, SessionMapStore};
use tempfile::tempdir;

const SESS_P1_OLD: &str = "0190a1b2-0001-7000-8000-000000000001";
const SESS_P1_NEW: &str = "0190a1b2-0002-7000-8000-000000000002";
const SESS_P2: &str = "0190a1b2-0003-7000-8000-000000000003";
const SESS_TAB2: &str = "0190a1b2-0004-7000-8000-000000000004";
const SESS_WS2: &str = "0190a1b2-0005-7000-8000-000000000005";
const SESS_WIN2: &str = "0190a1b2-0006-7000-8000-000000000006";

async fn seed_atuin_db(db_path: &Path) {
    let db = Sqlite::new(db_path, Duration::from_secs(5))
        .await
        .expect("create synthetic atuin history.db");

    let rows = [
        (SESS_P1_OLD, "cargo build --bin alpha-old", 1_700_000_001),
        (SESS_P1_NEW, "cargo build --bin alpha-new", 1_700_000_002),
        (SESS_P2, "cargo build --bin beta-pane", 1_700_000_003),
        (SESS_TAB2, "cargo build --bin gamma-tab", 1_700_000_004),
        (SESS_WS2, "cargo build --bin delta-ws", 1_700_000_005),
        (SESS_WIN2, "cargo build --bin epsilon-win", 1_700_000_006),
    ];

    for (session, cmd, secs) in rows {
        let ts = jiff::Timestamp::from_second(secs).expect("valid timestamp");
        let mut h: History = History::capture()
            .timestamp(ts)
            .command(cmd)
            .cwd("/tmp/ourio-test-project")
            .build()
            .into();
        h.session = session.to_owned();
        db.save(&h).await.expect("save synthetic history row");
    }
}

fn seed_session_map(db_path: &Path) -> SessionMapStore {
    let mut store = SessionMapStore::open(db_path).expect("open session map");

    // Pre-resurrection pane-1 in win-1 / ws-1 / zj-main / tab-1.
    store
        .record_binding(&BindingInput {
            atuin_session_id: SESS_P1_OLD.to_owned(),
            ourio_window_id: "win-1".to_owned(),
            ourio_workspace_id: "ws-1".to_owned(),
            zellij_session: "zj-main".to_owned(),
            zellij_tab_id: "tab-1".to_owned(),
            zellij_pane_id: "pane-1-old".to_owned(),
            created_at_ms: 1_000,
            last_seen_at_ms: 1_000,
        })
        .expect("record pane-1-old");

    // Resurrected pane-1 in same tab with a new pane id and new ATUIN_SESSION.
    store
        .record_resurrection(
            &PredecessorRef::Pane {
                zellij_session: "zj-main".to_owned(),
                zellij_tab_id: "tab-1".to_owned(),
                zellij_pane_id: "pane-1-old".to_owned(),
            },
            &BindingInput {
                atuin_session_id: SESS_P1_NEW.to_owned(),
                ourio_window_id: "win-1".to_owned(),
                ourio_workspace_id: "ws-1".to_owned(),
                zellij_session: "zj-main".to_owned(),
                zellij_tab_id: "tab-1".to_owned(),
                zellij_pane_id: "pane-1-new".to_owned(),
                created_at_ms: 2_000,
                last_seen_at_ms: 2_000,
            },
        )
        .expect("record pane-1 resurrection");

    // Sibling pane-2 in same tab-1.
    store
        .record_binding(&BindingInput {
            atuin_session_id: SESS_P2.to_owned(),
            ourio_window_id: "win-1".to_owned(),
            ourio_workspace_id: "ws-1".to_owned(),
            zellij_session: "zj-main".to_owned(),
            zellij_tab_id: "tab-1".to_owned(),
            zellij_pane_id: "pane-2".to_owned(),
            created_at_ms: 3_000,
            last_seen_at_ms: 3_000,
        })
        .expect("record pane-2");

    // Sibling tab-2 in same zj-main.
    store
        .record_binding(&BindingInput {
            atuin_session_id: SESS_TAB2.to_owned(),
            ourio_window_id: "win-1".to_owned(),
            ourio_workspace_id: "ws-1".to_owned(),
            zellij_session: "zj-main".to_owned(),
            zellij_tab_id: "tab-2".to_owned(),
            zellij_pane_id: "pane-1".to_owned(),
            created_at_ms: 4_000,
            last_seen_at_ms: 4_000,
        })
        .expect("record tab-2");

    // Different workspace ws-2 in same win-1.
    store
        .record_binding(&BindingInput {
            atuin_session_id: SESS_WS2.to_owned(),
            ourio_window_id: "win-1".to_owned(),
            ourio_workspace_id: "ws-2".to_owned(),
            zellij_session: "zj-ws2".to_owned(),
            zellij_tab_id: "tab-1".to_owned(),
            zellij_pane_id: "pane-1".to_owned(),
            created_at_ms: 5_000,
            last_seen_at_ms: 5_000,
        })
        .expect("record ws-2");

    // Different window win-2.
    store
        .record_binding(&BindingInput {
            atuin_session_id: SESS_WIN2.to_owned(),
            ourio_window_id: "win-2".to_owned(),
            ourio_workspace_id: "ws-9".to_owned(),
            zellij_session: "zj-win2".to_owned(),
            zellij_tab_id: "tab-1".to_owned(),
            zellij_pane_id: "pane-1".to_owned(),
            created_at_ms: 6_000,
            last_seen_at_ms: 6_000,
        })
        .expect("record win-2");

    store
}

#[tokio::test]
async fn hierarchical_scopes_and_resurrected_pane_continuity() {
    let dir = tempdir().expect("tempdir");
    let atuin_path = dir.path().join("history.db");
    let map_path = dir.path().join("session-map.db");

    seed_atuin_db(&atuin_path).await;
    let session_map = seed_session_map(&map_path);
    let atuin = ReadOnlyAtuinReader::open(&atuin_path).expect("open readonly atuin");

    let engine = HistorySearchEngine::new(
        atuin,
        session_map,
        ScrollbackStore::default(),
        HistorySearchConfig::default(),
    );

    // 1. Pane scope includes resurrected predecessor + successor only.
    let pane_res = engine
        .search(&HistorySearchQuery {
            scope: HistoryScope::Pane {
                session: "zj-main".to_owned(),
                tab_id: "tab-1".to_owned(),
                pane_id: "pane-1-new".to_owned(),
            },
            source: HistorySource::AtuinCommands,
            query: Some("cargo build".to_owned()),
            limit: 50,
        })
        .expect("pane search");
    let pane_cmds: Vec<&str> = pane_res
        .hits
        .iter()
        .map(|h| h.display_snippet.as_str())
        .collect();
    assert_eq!(
        pane_cmds,
        vec!["cargo build --bin alpha-new", "cargo build --bin alpha-old"]
    );

    // 2. Tab scope includes resurrected pane-1 + sibling pane-2, excludes tab-2.
    let tab_res = engine
        .search(&HistorySearchQuery {
            scope: HistoryScope::Tab {
                session: "zj-main".to_owned(),
                tab_id: "tab-1".to_owned(),
            },
            source: HistorySource::AtuinCommands,
            query: Some("cargo build".to_owned()),
            limit: 50,
        })
        .expect("tab search");
    assert_eq!(tab_res.hits.len(), 3);
    assert!(
        tab_res
            .hits
            .iter()
            .all(|h| !h.display_snippet.contains("gamma-tab"))
    );

    // 3. ZellijSession scope includes tab-1 + tab-2, excludes ws-2 and win-2.
    let zj_res = engine
        .search(&HistorySearchQuery {
            scope: HistoryScope::ZellijSession("zj-main".to_owned()),
            source: HistorySource::AtuinCommands,
            query: Some("cargo build".to_owned()),
            limit: 50,
        })
        .expect("zellij session search");
    assert_eq!(zj_res.hits.len(), 4);

    // 4. Workspace scope matches ws-1 (4 rows) vs ws-2 (1 row).
    let ws1_res = engine
        .search(&HistorySearchQuery {
            scope: HistoryScope::Workspace("ws-1".to_owned()),
            source: HistorySource::AtuinCommands,
            query: None,
            limit: 50,
        })
        .expect("ws-1 search");
    assert_eq!(ws1_res.hits.len(), 4);

    let ws2_res = engine
        .search(&HistorySearchQuery {
            scope: HistoryScope::Workspace("ws-2".to_owned()),
            source: HistorySource::AtuinCommands,
            query: None,
            limit: 50,
        })
        .expect("ws-2 search");
    assert_eq!(ws2_res.hits.len(), 1);
    assert_eq!(
        ws2_res.hits[0].display_snippet,
        "cargo build --bin delta-ws"
    );

    // 5. Window scope matches win-1 (5 rows) vs win-2 (1 row).
    let win1_res = engine
        .search(&HistorySearchQuery {
            scope: HistoryScope::Window("win-1".to_owned()),
            source: HistorySource::AtuinCommands,
            query: None,
            limit: 50,
        })
        .expect("win-1 search");
    assert_eq!(win1_res.hits.len(), 5);

    // 6. All (combined) returns all 6 rows across both windows.
    let all_res = engine
        .search(&HistorySearchQuery {
            scope: HistoryScope::All,
            source: HistorySource::AtuinCommands,
            query: None,
            limit: 50,
        })
        .expect("all search");
    assert_eq!(all_res.hits.len(), 6);

    // 7. UI state controller drives per-tab and combined queries cleanly.
    let mut ui = HistorySearchUiState::new(
        HistoryScope::Tab {
            session: "zj-main".to_owned(),
            tab_id: "tab-1".to_owned(),
        },
        HistorySource::AtuinCommands,
    );
    ui.set_query("cargo build");
    let first = ui.execute(&engine).expect("ui tab search");
    assert_eq!(first.hits.len(), 3);
    assert_eq!(ui.selected_index(), Some(0));
    ui.select_next();
    assert_eq!(ui.selected_index(), Some(1));

    ui.set_scope(HistoryScope::All);
    // Changing scope must reset last_hit_count so select_next() cannot select stale indices.
    ui.select_next();
    assert_eq!(ui.selected_index(), None);

    let combined = ui.execute(&engine).expect("ui combined search");
    assert_eq!(combined.hits.len(), 6);
    assert_eq!(ui.selected_index(), Some(0));

    // Failed execute (e.g., disabled Hermes) must clear last_hit_count.
    ui.set_source(HistorySource::HermesTranscripts);
    assert!(ui.execute(&engine).is_err());
    ui.select_next();
    assert_eq!(ui.selected_index(), None);
}

#[tokio::test]
async fn scrollback_scope_follows_resurrected_pane_lineage() {
    let dir = tempdir().expect("tempdir");
    let atuin_path = dir.path().join("history.db");
    let map_path = dir.path().join("session-map.db");

    seed_atuin_db(&atuin_path).await;
    let session_map = seed_session_map(&map_path);
    let atuin = ReadOnlyAtuinReader::open(&atuin_path).expect("open atuin");

    let mut scrollback = ScrollbackStore::default();
    scrollback.push_line(
        &ourio_history_search::ScrollbackCoordinate {
            window_id: "win-1".to_owned(),
            workspace_id: "ws-1".to_owned(),
            zellij_session: "zj-main".to_owned(),
            tab_id: "tab-1".to_owned(),
            pane_id: "pane-1-old".to_owned(),
        },
        "pre-resurrection scrollback line",
        100,
    );
    scrollback.push_line(
        &ourio_history_search::ScrollbackCoordinate {
            window_id: "win-1".to_owned(),
            workspace_id: "ws-1".to_owned(),
            zellij_session: "zj-main".to_owned(),
            tab_id: "tab-1".to_owned(),
            pane_id: "pane-1-new".to_owned(),
        },
        "post-resurrection scrollback line",
        200,
    );

    let engine = HistorySearchEngine::new(
        atuin,
        session_map,
        scrollback,
        HistorySearchConfig::default(),
    );

    let res = engine
        .search(&HistorySearchQuery {
            scope: HistoryScope::Pane {
                session: "zj-main".to_owned(),
                tab_id: "tab-1".to_owned(),
                pane_id: "pane-1-new".to_owned(),
            },
            source: HistorySource::TerminalScrollback,
            query: None,
            limit: 10,
        })
        .expect("resurrected pane scrollback search");
    let lines: Vec<&str> = res
        .hits
        .iter()
        .map(|h| h.display_snippet.as_str())
        .collect();
    assert_eq!(
        lines,
        vec![
            "post-resurrection scrollback line",
            "pre-resurrection scrollback line",
        ]
    );
}
