//! Real 100,000-row SQLite fixture latency benchmark asserting p95 < 15 ms
//! for indexed scoped and combined history queries returning top 200 results.

use std::time::{Duration, Instant};

use atuin_client::database::Sqlite;
use ourio_atuin::ReadOnlyAtuinReader;
use ourio_history_search::{
    HistoryScope, HistorySearchConfig, HistorySearchEngine, HistorySearchQuery,
    HistorySource, ScrollbackStore,
};
use ourio_session_map::{BindingInput, SessionMapStore};
use rusqlite::{Connection, params};
use tempfile::tempdir;

const TOTAL_ROWS: usize = 100_000;
const ITERATIONS: usize = 30;
const P95_BUDGET: Duration = Duration::from_millis(15);

#[tokio::test]
async fn p95_latency_under_15ms_over_100k_rows() {
    let dir = tempdir().expect("tempdir");
    let atuin_path = dir.path().join("history-100k.db");
    let map_path = dir.path().join("session-map-100k.db");

    // Create an exact-schema Atuin history.db via embedded migrations, then close.
    let seed = Sqlite::new(&atuin_path, Duration::from_secs(5))
        .await
        .expect("create atuin schema");
    drop(seed);

    // Bulk-insert 100,000 synthetic history rows across 50 sessions in one transaction
    // WITHOUT mutating stock Atuin 18.25.1 schema or adding custom indexes.
    let target_session = "0190a1b2-0000-7000-8000-000000000007";
    let stock_indexes_before: Vec<String>;
    {
        let mut conn = Connection::open(&atuin_path).expect("open fixture rw");
        conn.execute_batch(
            "PRAGMA synchronous = OFF;
             PRAGMA journal_mode = WAL;",
        )
        .expect("configure fixture");

        let tx = conn.transaction().expect("begin tx");
        {
            let mut stmt = tx
                .prepare(
                    "INSERT INTO history
                        (id, timestamp, duration, exit, command, cwd, session, hostname,
                         author, intent, deleted_at, shell, author_kind)
                     VALUES
                        (?1, ?2, 12000, 0, ?3, '/tmp/workspace', ?4, 'workstation',
                         '', '', NULL, 'fish', '')",
                )
                .expect("prepare insert");

            for idx in 0..TOTAL_ROWS {
                let id = format!("row-{idx:06}");
                let ts: i64 = 1_700_000_000_000_000_000 + (idx as i64) * 1_000_000;
                let sess_num = idx % 50;
                let session = format!("0190a1b2-0000-7000-8000-{sess_num:012}");
                let cmd = if idx == 7 {
                    "echo rare-selective-needle-target-7".to_owned()
                } else if idx == 12 {
                    "echo rare-selective-needle-global-12".to_owned()
                } else {
                    match (idx / 50 + idx) % 5 {
                        0 => format!("cargo test --package crate-{idx}"),
                        1 => format!("git status --short --branch #{idx}"),
                        2 => format!("rg --line-number pattern_{idx} src/"),
                        3 => format!("just check-target-{idx}"),
                        _ => format!("ls -la /tmp/dir-{idx}"),
                    }
                };
                stmt.execute(params![id, ts, cmd, session])
                    .expect("insert row");
            }
        }
        tx.commit().expect("commit 100k rows");
        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE); ANALYZE;")
            .expect("checkpoint and analyze");

        let mut idx_stmt = conn
            .prepare(
                "SELECT name FROM sqlite_master
                 WHERE type = 'index' AND tbl_name = 'history' AND sql IS NOT NULL
                 ORDER BY name ASC",
            )
            .expect("prepare sqlite_master index query");
        stock_indexes_before = idx_stmt
            .query_map([], |r| r.get::<_, String>(0))
            .expect("query indexes")
            .map(|r| r.expect("index name"))
            .collect();
        assert!(
            !stock_indexes_before
                .iter()
                .any(|name| name == "idx_history_session_ts"),
            "custom benchmark index must not exist in stock Atuin 18.25.1 schema"
        );
        assert!(
            stock_indexes_before
                .iter()
                .any(|name| name == "idx_history_session_timestamp"),
            "expected stock Atuin 18.25.1 idx_history_session_timestamp, got {stock_indexes_before:?}"
        );
    }

    let mut session_map = SessionMapStore::open(&map_path).expect("open session map");
    session_map
        .record_binding(&BindingInput {
            atuin_session_id: target_session.to_owned(),
            ourio_window_id: "win-bench".to_owned(),
            ourio_workspace_id: "ws-bench".to_owned(),
            zellij_session: "zj-bench".to_owned(),
            zellij_tab_id: "tab-bench".to_owned(),
            zellij_pane_id: "pane-bench".to_owned(),
            created_at_ms: 1_000,
            last_seen_at_ms: 1_000,
        })
        .expect("record bench binding");

    let atuin = ReadOnlyAtuinReader::open(&atuin_path).expect("open readonly atuin");
    let engine = HistorySearchEngine::new(
        atuin,
        session_map,
        ScrollbackStore::default(),
        HistorySearchConfig::default(),
    );

    let scoped_query = HistorySearchQuery {
        scope: HistoryScope::Tab {
            session: "zj-bench".to_owned(),
            tab_id: "tab-bench".to_owned(),
        },
        source: HistorySource::AtuinCommands,
        query: Some("cargo test".to_owned()),
        limit: 200,
    };

    let combined_query = HistorySearchQuery {
        scope: HistoryScope::All,
        source: HistorySource::AtuinCommands,
        query: Some("cargo test".to_owned()),
        limit: 200,
    };

    let selective_scoped_query = HistorySearchQuery {
        scope: HistoryScope::Tab {
            session: "zj-bench".to_owned(),
            tab_id: "tab-bench".to_owned(),
        },
        source: HistorySource::AtuinCommands,
        query: Some("rare-selective-needle".to_owned()),
        limit: 200,
    };

    let selective_combined_query = HistorySearchQuery {
        scope: HistoryScope::All,
        source: HistorySource::AtuinCommands,
        query: Some("rare-selective-needle".to_owned()),
        limit: 200,
    };

    // Warmup one query of each kind so caches are populated.
    assert_eq!(
        engine
            .search(&scoped_query)
            .expect("warmup scoped")
            .hits
            .len(),
        200
    );
    assert_eq!(
        engine
            .search(&combined_query)
            .expect("warmup combined")
            .hits
            .len(),
        200
    );
    assert_eq!(
        engine
            .search(&selective_scoped_query)
            .expect("warmup selective scoped")
            .hits
            .len(),
        1
    );
    assert_eq!(
        engine
            .search(&selective_combined_query)
            .expect("warmup selective combined")
            .hits
            .len(),
        2
    );

    let mut scoped_samples = Vec::with_capacity(ITERATIONS);
    let mut combined_samples = Vec::with_capacity(ITERATIONS);
    let mut selective_scoped_samples = Vec::with_capacity(ITERATIONS);
    let mut selective_combined_samples = Vec::with_capacity(ITERATIONS);

    for _ in 0..ITERATIONS {
        let t0 = Instant::now();
        let res = engine.search(&scoped_query).expect("scoped query");
        let elapsed = t0.elapsed();
        assert_eq!(res.hits.len(), 200);
        scoped_samples.push(elapsed);

        let t1 = Instant::now();
        let res_all = engine.search(&combined_query).expect("combined query");
        let elapsed_all = t1.elapsed();
        assert_eq!(res_all.hits.len(), 200);
        combined_samples.push(elapsed_all);

        let t2 = Instant::now();
        let res_sel_scoped = engine
            .search(&selective_scoped_query)
            .expect("selective scoped query");
        let elapsed_sel_scoped = t2.elapsed();
        assert_eq!(res_sel_scoped.hits.len(), 1);
        selective_scoped_samples.push(elapsed_sel_scoped);

        let t3 = Instant::now();
        let res_sel_all = engine
            .search(&selective_combined_query)
            .expect("selective combined query");
        let elapsed_sel_all = t3.elapsed();
        assert_eq!(res_sel_all.hits.len(), 2);
        selective_combined_samples.push(elapsed_sel_all);
    }

    scoped_samples.sort();
    combined_samples.sort();
    selective_scoped_samples.sort();
    selective_combined_samples.sort();

    let p95_idx = ((ITERATIONS as f64) * 0.95).ceil() as usize - 1;
    let scoped_p95 = scoped_samples[p95_idx];
    let combined_p95 = combined_samples[p95_idx];
    let selective_scoped_p95 = selective_scoped_samples[p95_idx];
    let selective_combined_p95 = selective_combined_samples[p95_idx];

    eprintln!(
        "100k-row latency (30 iters, stock Atuin 18.25.1): dense scoped p95 = {scoped_p95:?}, dense combined p95 = {combined_p95:?}, selective scoped p95 = {selective_scoped_p95:?}, selective combined p95 = {selective_combined_p95:?}"
    );

    assert!(
        scoped_p95 < P95_BUDGET,
        "dense scoped p95 {scoped_p95:?} exceeded {P95_BUDGET:?}"
    );
    assert!(
        combined_p95 < P95_BUDGET,
        "dense combined p95 {combined_p95:?} exceeded {P95_BUDGET:?}"
    );
    assert!(
        selective_scoped_p95 < P95_BUDGET,
        "selective scoped p95 {selective_scoped_p95:?} exceeded {P95_BUDGET:?}"
    );
    assert!(
        selective_combined_p95 < P95_BUDGET,
        "selective combined p95 {selective_combined_p95:?} exceeded {P95_BUDGET:?}"
    );

    // Assert stock sqlite_master indexes remained completely untouched.
    let conn_after = Connection::open(&atuin_path).expect("open after");
    let mut idx_stmt = conn_after
        .prepare(
            "SELECT name FROM sqlite_master
             WHERE type = 'index' AND tbl_name = 'history' AND sql IS NOT NULL
             ORDER BY name ASC",
        )
        .expect("prepare sqlite_master after");
    let stock_indexes_after: Vec<String> = idx_stmt
        .query_map([], |r| r.get::<_, String>(0))
        .expect("query indexes after")
        .map(|r| r.expect("index name"))
        .collect();
    assert_eq!(stock_indexes_before, stock_indexes_after);
}
