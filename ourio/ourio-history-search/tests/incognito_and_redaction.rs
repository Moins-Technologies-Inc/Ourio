//! Integration tests for per-pane and per-tab incognito controls, recording
//! suppression, combined-search exclusion, and zero-leak Debug/tracing redaction.

use std::io;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use atuin_client::database::Sqlite;
use atuin_client::history::History;
use ourio_atuin::ReadOnlyAtuinReader;
use ourio_history_search::{
    HistoryScope, HistorySearchConfig, HistorySearchEngine, HistorySearchQuery,
    HistorySource, IncognitoRegistry, ScrollbackCoordinate, ScrollbackStore,
};
use ourio_session_map::{BindingInput, SessionMapStore};
use tempfile::tempdir;
use tracing_subscriber::fmt::MakeWriter;

const SESS_NORMAL: &str = "0190a1b2-0021-7000-8000-000000000021";
const SESS_INCOG_PANE: &str = "0190a1b2-0022-7000-8000-000000000022";
const SESS_INCOG_TAB: &str = "0190a1b2-0023-7000-8000-000000000023";

const SECRET_CMD: &str = "export TOP_SECRET_CANARY_9911=super-sensitive-value";
const SECRET_SCROLLBACK: &str = "SCROLLBACK_SECRET_CANARY_8822";
const SECRET_QUERY: &str = "TOP_SECRET_CANARY_9911";

#[derive(Clone, Default)]
struct SharedLogBuffer {
    bytes: Arc<Mutex<Vec<u8>>>,
}

struct BufWriter {
    bytes: Arc<Mutex<Vec<u8>>>,
}

impl io::Write for BufWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let mut guard = self.bytes.lock().expect("lock log buffer");
        guard.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for SharedLogBuffer {
    type Writer = BufWriter;

    fn make_writer(&'a self) -> Self::Writer {
        BufWriter {
            bytes: Arc::clone(&self.bytes),
        }
    }
}

async fn seed_atuin_db(db_path: &Path) {
    let db = Sqlite::new(db_path, Duration::from_secs(5))
        .await
        .expect("create atuin db");

    for (session, cmd, secs) in [
        (SESS_NORMAL, "cargo clippy --all-targets", 1_700_000_010),
        (SESS_INCOG_PANE, SECRET_CMD, 1_700_000_020),
        (SESS_INCOG_TAB, "echo tab-incognito-secret", 1_700_000_030),
    ] {
        let ts = jiff::Timestamp::from_second(secs).expect("ts");
        let mut h: History = History::capture()
            .timestamp(ts)
            .command(cmd)
            .cwd("/tmp/work")
            .build()
            .into();
        h.session = session.to_owned();
        db.save(&h).await.expect("save row");
    }
}

#[tokio::test]
async fn incognito_suppresses_recording_and_excludes_from_combined_search() {
    let dir = tempdir().expect("tempdir");
    let atuin_path = dir.path().join("history.db");
    let map_path = dir.path().join("session-map.db");

    seed_atuin_db(&atuin_path).await;
    let mut session_map = SessionMapStore::open(&map_path).expect("open session map");
    for (sess, tab, pane) in [
        (SESS_NORMAL, "tab-1", "pane-normal"),
        (SESS_INCOG_PANE, "tab-1", "pane-secret"),
        (SESS_INCOG_TAB, "tab-secret", "pane-a"),
    ] {
        session_map
            .record_binding(&BindingInput {
                atuin_session_id: sess.to_owned(),
                ourio_window_id: "win-1".to_owned(),
                ourio_workspace_id: "ws-1".to_owned(),
                zellij_session: "zj-1".to_owned(),
                zellij_tab_id: tab.to_owned(),
                zellij_pane_id: pane.to_owned(),
                created_at_ms: 1_000,
                last_seen_at_ms: 1_000,
            })
            .expect("record binding");
    }

    let mut incognito = IncognitoRegistry::default();
    assert!(!incognito.is_pane_incognito("zj-1", "tab-1", "pane-secret"));
    assert!(incognito.should_record_command("zj-1", "tab-1", "pane-secret"));

    incognito.set_pane_incognito("zj-1", "tab-1", "pane-secret", true);
    incognito.set_tab_incognito("zj-1", "tab-secret", true);

    assert!(incognito.is_pane_incognito("zj-1", "tab-1", "pane-secret"));
    assert!(!incognito.should_record_command("zj-1", "tab-1", "pane-secret"));
    assert!(incognito.is_pane_incognito("zj-1", "tab-secret", "pane-a"));
    assert!(!incognito.should_record_command("zj-1", "tab-secret", "pane-a"));
    assert!(incognito.should_record_command("zj-1", "tab-1", "pane-normal"));

    let mut scrollback = ScrollbackStore::default();
    let normal_coord = ScrollbackCoordinate {
        window_id: "win-1".to_owned(),
        workspace_id: "ws-1".to_owned(),
        zellij_session: "zj-1".to_owned(),
        tab_id: "tab-1".to_owned(),
        pane_id: "pane-normal".to_owned(),
    };
    let secret_coord = ScrollbackCoordinate {
        window_id: "win-1".to_owned(),
        workspace_id: "ws-1".to_owned(),
        zellij_session: "zj-1".to_owned(),
        tab_id: "tab-1".to_owned(),
        pane_id: "pane-secret".to_owned(),
    };
    assert!(scrollback.push_line_respecting_incognito(
        &normal_coord,
        "normal scrollback line",
        100,
        &incognito
    ));
    assert!(!scrollback.push_line_respecting_incognito(
        &secret_coord,
        SECRET_SCROLLBACK,
        200,
        &incognito
    ));

    let atuin = ReadOnlyAtuinReader::open(&atuin_path).expect("open atuin");
    let mut engine = HistorySearchEngine::new(
        atuin,
        session_map,
        scrollback,
        HistorySearchConfig::default(),
    );
    *engine.incognito_mut() = incognito;

    // Combined (`All`) search excludes both the incognito pane and incognito tab.
    let combined = engine
        .search(&HistorySearchQuery {
            scope: HistoryScope::All,
            source: HistorySource::AtuinCommands,
            query: None,
            limit: 50,
        })
        .expect("combined search");
    assert_eq!(combined.hits.len(), 1);
    assert_eq!(
        combined.hits[0].display_snippet,
        "cargo clippy --all-targets"
    );

    // Scrollback search also excludes incognito pane.
    let sb = engine
        .search(&HistorySearchQuery {
            scope: HistoryScope::All,
            source: HistorySource::TerminalScrollback,
            query: None,
            limit: 50,
        })
        .expect("scrollback search");
    assert_eq!(sb.hits.len(), 1);
    assert_eq!(sb.hits[0].display_snippet, "normal scrollback line");
}

#[tokio::test]
async fn debug_and_tracing_never_leak_commands_queries_or_scrollback() {
    let dir = tempdir().expect("tempdir");
    let atuin_path = dir.path().join("history.db");
    let map_path = dir.path().join("session-map.db");

    seed_atuin_db(&atuin_path).await;
    let session_map = SessionMapStore::open(&map_path).expect("open session map");
    let atuin = ReadOnlyAtuinReader::open(&atuin_path).expect("open atuin");

    let mut scrollback = ScrollbackStore::default();
    scrollback.push_line(
        &ScrollbackCoordinate {
            window_id: "win-1".to_owned(),
            workspace_id: "ws-1".to_owned(),
            zellij_session: "zj-1".to_owned(),
            tab_id: "tab-1".to_owned(),
            pane_id: "pane-1".to_owned(),
        },
        SECRET_SCROLLBACK,
        100,
    );

    let engine = HistorySearchEngine::new(
        atuin,
        session_map,
        scrollback,
        HistorySearchConfig::default(),
    );

    let buffer = SharedLogBuffer::default();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_writer(buffer.clone())
        .with_ansi(false)
        .finish();

    let query = HistorySearchQuery {
        scope: HistoryScope::All,
        source: HistorySource::AtuinCommands,
        query: Some(SECRET_QUERY.to_owned()),
        limit: 10,
    };

    let (atuin_res, sb_res) = tracing::subscriber::with_default(subscriber, || {
        let a = engine.search(&query).expect("atuin search");
        let s = engine
            .search(&HistorySearchQuery {
                scope: HistoryScope::All,
                source: HistorySource::TerminalScrollback,
                query: Some(SECRET_SCROLLBACK.to_owned()),
                limit: 10,
            })
            .expect("scrollback search");
        (a, s)
    });

    assert_eq!(atuin_res.hits.len(), 1);
    assert_eq!(sb_res.hits.len(), 1);

    let query_dbg = format!("{query:?}");
    let hit_dbg = format!("{:?}", atuin_res.hits[0]);
    let sb_hit_dbg = format!("{:?}", sb_res.hits[0]);
    let logs =
        String::from_utf8(buffer.bytes.lock().expect("lock").clone()).expect("utf8 logs");

    for text in [&query_dbg, &hit_dbg, &sb_hit_dbg, &logs] {
        assert!(!text.contains(SECRET_CMD), "leaked SECRET_CMD in: {text}");
        assert!(
            !text.contains(SECRET_QUERY),
            "leaked SECRET_QUERY in: {text}"
        );
        assert!(
            !text.contains(SECRET_SCROLLBACK),
            "leaked SECRET_SCROLLBACK in: {text}"
        );
    }

    // F9: HistorySearchConfig and HermesTranscriptReader Debug must not expose hermes_db_path.
    let secret_hermes_path = dir.path().join("private-hermes-canary-path.db");
    let conn = rusqlite::Connection::open(&secret_hermes_path).expect("create hermes db");
    conn.execute_batch(
        "CREATE TABLE messages (id INTEGER PRIMARY KEY, session_id TEXT, role TEXT, content TEXT, timestamp INTEGER);",
    )
    .expect("create schema");
    drop(conn);

    let cfg = HistorySearchConfig {
        allow_hermes_transcripts: true,
        hermes_db_path: Some(secret_hermes_path.clone()),
    };
    let reader = ourio_history_search::HermesTranscriptReader::open(&secret_hermes_path)
        .expect("open hermes reader");
    let cfg_dbg = format!("{cfg:?}");
    let reader_dbg = format!("{reader:?}");
    assert!(
        !cfg_dbg.contains("private-hermes-canary-path"),
        "HistorySearchConfig Debug leaked path: {cfg_dbg}"
    );
    assert!(
        !reader_dbg.contains("private-hermes-canary-path"),
        "HermesTranscriptReader Debug leaked path: {reader_dbg}"
    );
}

#[tokio::test]
async fn incognito_toggle_latches_sessions_and_resurrected_scrollback_push_suppressed() {
    let dir = tempdir().expect("tempdir");
    let atuin_path = dir.path().join("history.db");
    let map_path = dir.path().join("session-map.db");

    // Seed an Atuin DB with >10_000 incognito rows newer than 1 normal row
    // to prove zero 10_000-row backfill starvation AND toggle latching.
    let seed = Sqlite::new(&atuin_path, Duration::from_secs(5))
        .await
        .expect("create atuin db");
    drop(seed);

    let long_normal_cmd = format!(
        "echo normal-survivor-{}",
        "a".repeat(ourio_history_search::DEFAULT_MAX_LINE_BYTES + 256)
    );
    {
        let mut conn = rusqlite::Connection::open(&atuin_path).expect("open rw");
        conn.execute_batch("PRAGMA synchronous = OFF; PRAGMA journal_mode = WAL;")
            .expect("pragmas");
        let tx = conn.transaction().expect("tx");
        {
            let mut stmt = tx
                .prepare(
                    "INSERT INTO history
                        (id, timestamp, duration, exit, command, cwd, session, hostname,
                         author, intent, deleted_at, shell, author_kind)
                     VALUES
                        (?1, ?2, 1000, 0, ?3, '/tmp/work', ?4, 'workstation',
                         '', '', NULL, 'fish', '')",
                )
                .expect("prepare");
            // Row 0: oldest normal row (capped to DEFAULT_MAX_LINE_BYTES on output).
            stmt.execute(rusqlite::params![
                "normal-0",
                1_700_000_000_000_000_000_i64,
                long_normal_cmd,
                SESS_NORMAL
            ])
            .expect("insert normal");
            // 10_500 newer incognito rows in SESS_INCOG_PANE.
            for idx in 1..=10_500_i64 {
                let id = format!("incog-{idx:05}");
                let ts = 1_700_000_000_000_000_000_i64 + idx * 1_000;
                stmt.execute(rusqlite::params![id, ts, SECRET_CMD, SESS_INCOG_PANE])
                    .expect("insert incog");
            }
        }
        tx.commit().expect("commit");
    }

    let mut session_map = SessionMapStore::open(&map_path).expect("open session map");
    session_map
        .record_binding(&BindingInput {
            atuin_session_id: SESS_INCOG_PANE.to_owned(),
            ourio_window_id: "win-1".to_owned(),
            ourio_workspace_id: "ws-1".to_owned(),
            zellij_session: "zj-1".to_owned(),
            zellij_tab_id: "tab-1".to_owned(),
            zellij_pane_id: "pane-incog-old".to_owned(),
            created_at_ms: 1_000,
            last_seen_at_ms: 1_000,
        })
        .expect("record incog old");
    session_map
        .record_resurrection(
            &ourio_session_map::PredecessorRef::Pane {
                zellij_session: "zj-1".to_owned(),
                zellij_tab_id: "tab-1".to_owned(),
                zellij_pane_id: "pane-incog-old".to_owned(),
            },
            &BindingInput {
                atuin_session_id: SESS_INCOG_TAB.to_owned(),
                ourio_window_id: "win-1".to_owned(),
                ourio_workspace_id: "ws-1".to_owned(),
                zellij_session: "zj-1".to_owned(),
                zellij_tab_id: "tab-1".to_owned(),
                zellij_pane_id: "pane-incog-new".to_owned(),
                created_at_ms: 2_000,
                last_seen_at_ms: 2_000,
            },
        )
        .expect("record incog resurrection");

    let atuin = ReadOnlyAtuinReader::open(&atuin_path).expect("open atuin");
    let mut engine = HistorySearchEngine::new(
        atuin,
        session_map,
        ScrollbackStore::default(),
        HistorySearchConfig::default(),
    );

    // Toggle incognito ON -> then OFF: active ATUIN_SESSIONs MUST stay latched!
    engine
        .set_pane_incognito("zj-1", "tab-1", "pane-incog-old", true)
        .expect("enable incognito");
    let resurrected_coord = ScrollbackCoordinate {
        window_id: "win-1".to_owned(),
        workspace_id: "ws-1".to_owned(),
        zellij_session: "zj-1".to_owned(),
        tab_id: "tab-1".to_owned(),
        pane_id: "pane-incog-new".to_owned(),
    };
    // F2: push_scrollback_line suppresses resurrected successor of an incognito pane.
    assert!(!engine.push_scrollback_line(&resurrected_coord, SECRET_SCROLLBACK, 500));

    engine
        .set_pane_incognito("zj-1", "tab-1", "pane-incog-old", false)
        .expect("disable incognito");

    // Combined search across 10,501 rows MUST NOT starve and MUST still exclude
    // SESS_INCOG_PANE after toggling incognito back to false!
    let res = engine
        .search(&HistorySearchQuery {
            scope: HistoryScope::All,
            source: HistorySource::AtuinCommands,
            query: None,
            limit: 10,
        })
        .expect("all search after toggle");
    assert_eq!(res.hits.len(), 1);
    assert_eq!(res.hits[0].id, "normal-0");
    assert_eq!(
        res.hits[0].display_snippet.len(),
        ourio_history_search::DEFAULT_MAX_LINE_BYTES
    );
}

#[tokio::test]
async fn incognito_toggle_off_restores_scrollback_and_future_hermes_while_keeping_window_latched()
 {
    let dir = tempdir().expect("tempdir");
    let atuin_path = dir.path().join("history.db");
    let map_path = dir.path().join("session-map.db");
    let hermes_path = dir.path().join("hermes-toggle.db");

    seed_atuin_db(&atuin_path).await;
    {
        let conn = rusqlite::Connection::open(&hermes_path).expect("create hermes db");
        conn.execute_batch(
            "CREATE TABLE messages (
                id INTEGER PRIMARY KEY,
                session_id TEXT,
                role TEXT NOT NULL,
                content TEXT,
                timestamp INTEGER NOT NULL
            );
            INSERT INTO messages (id, session_id, role, content, timestamp) VALUES
                (1, 'h-during-incog', 'user', 'secret hermes during incognito', 1700000100),
                (2, 'h-after-incog', 'user', 'public hermes after incognito off', 1700000200);",
        )
        .expect("seed hermes");
    }

    let mut session_map = SessionMapStore::open(&map_path).expect("open session map");
    session_map
        .record_binding(&BindingInput {
            atuin_session_id: SESS_INCOG_PANE.to_owned(),
            ourio_window_id: "win-1".to_owned(),
            ourio_workspace_id: "ws-1".to_owned(),
            zellij_session: "zj-1".to_owned(),
            zellij_tab_id: "tab-1".to_owned(),
            zellij_pane_id: "pane-toggle".to_owned(),
            created_at_ms: 1_000,
            last_seen_at_ms: 1_000,
        })
        .expect("record binding");

    let atuin = ReadOnlyAtuinReader::open(&atuin_path).expect("open atuin");
    let mut engine = HistorySearchEngine::new(
        atuin,
        session_map,
        ScrollbackStore::default(),
        HistorySearchConfig {
            allow_hermes_transcripts: true,
            hermes_db_path: Some(hermes_path),
        },
    );

    let coord = ScrollbackCoordinate {
        window_id: "win-1".to_owned(),
        workspace_id: "ws-1".to_owned(),
        zellij_session: "zj-1".to_owned(),
        tab_id: "tab-1".to_owned(),
        pane_id: "pane-toggle".to_owned(),
    };

    engine
        .set_pane_incognito("zj-1", "tab-1", "pane-toggle", true)
        .expect("enable incognito");
    assert!(!engine.push_scrollback_line(&coord, SECRET_SCROLLBACK, 100));
    engine.bind_hermes_session(coord.clone(), "h-during-incog");

    engine
        .set_pane_incognito("zj-1", "tab-1", "pane-toggle", false)
        .expect("disable incognito");

    // Post-off scrollback capture and search MUST work again.
    assert!(engine.push_scrollback_line(&coord, "post-off scrollback line", 200));
    let sb_hits = engine
        .search(&HistorySearchQuery {
            scope: HistoryScope::Pane {
                session: "zj-1".to_owned(),
                tab_id: "tab-1".to_owned(),
                pane_id: "pane-toggle".to_owned(),
            },
            source: HistorySource::TerminalScrollback,
            query: None,
            limit: 10,
        })
        .expect("scrollback after toggle off");
    assert_eq!(sb_hits.hits.len(), 1);
    assert_eq!(sb_hits.hits[0].display_snippet, "post-off scrollback line");

    // Post-off Hermes session MUST be searchable, while incognito-window Hermes stays latched.
    engine.bind_hermes_session(coord, "h-after-incog");
    let hermes_hits = engine
        .search(&HistorySearchQuery {
            scope: HistoryScope::Pane {
                session: "zj-1".to_owned(),
                tab_id: "tab-1".to_owned(),
                pane_id: "pane-toggle".to_owned(),
            },
            source: HistorySource::HermesTranscripts,
            query: None,
            limit: 10,
        })
        .expect("hermes after toggle off");
    let hermes_ids: Vec<Option<&str>> = hermes_hits
        .hits
        .iter()
        .map(|h| h.session_id.as_deref())
        .collect();
    assert_eq!(hermes_ids, vec![Some("h-after-incog")]);

    // Atuin session from the incognito window MUST remain latched/excluded.
    let atuin_hits = engine
        .search(&HistorySearchQuery {
            scope: HistoryScope::All,
            source: HistorySource::AtuinCommands,
            query: Some(SECRET_QUERY.to_owned()),
            limit: 10,
        })
        .expect("atuin after toggle off");
    assert!(atuin_hits.hits.is_empty());
}

#[tokio::test]
async fn incognito_disable_on_resurrected_successor_exits_incognito_and_latches_lineage()
{
    let dir = tempdir().expect("tempdir");
    let atuin_path = dir.path().join("history.db");
    let map_path = dir.path().join("session-map.db");
    let hermes_path = dir.path().join("hermes-resurrect.db");

    seed_atuin_db(&atuin_path).await;
    {
        let conn = rusqlite::Connection::open(&hermes_path).expect("create hermes db");
        conn.execute_batch(
            "CREATE TABLE messages (
                id INTEGER PRIMARY KEY,
                session_id TEXT,
                role TEXT NOT NULL,
                content TEXT,
                timestamp INTEGER NOT NULL
            );
            INSERT INTO messages (id, session_id, role, content, timestamp) VALUES
                (1, 'h-predecessor-incog', 'user', 'predecessor secret', 1700000100),
                (2, 'h-successor-post-off', 'user', 'successor public after off', 1700000200);",
        )
        .expect("seed hermes");
    }

    let mut session_map = SessionMapStore::open(&map_path).expect("open session map");
    session_map
        .record_binding(&BindingInput {
            atuin_session_id: SESS_INCOG_PANE.to_owned(),
            ourio_window_id: "win-1".to_owned(),
            ourio_workspace_id: "ws-1".to_owned(),
            zellij_session: "zj-1".to_owned(),
            zellij_tab_id: "tab-1".to_owned(),
            zellij_pane_id: "pane-old".to_owned(),
            created_at_ms: 1_000,
            last_seen_at_ms: 1_000,
        })
        .expect("record pane-old");
    session_map
        .record_resurrection(
            &ourio_session_map::PredecessorRef::Pane {
                zellij_session: "zj-1".to_owned(),
                zellij_tab_id: "tab-1".to_owned(),
                zellij_pane_id: "pane-old".to_owned(),
            },
            &BindingInput {
                atuin_session_id: SESS_INCOG_TAB.to_owned(),
                ourio_window_id: "win-1".to_owned(),
                ourio_workspace_id: "ws-1".to_owned(),
                zellij_session: "zj-1".to_owned(),
                zellij_tab_id: "tab-1".to_owned(),
                zellij_pane_id: "pane-new".to_owned(),
                created_at_ms: 2_000,
                last_seen_at_ms: 2_000,
            },
        )
        .expect("record resurrection");

    let atuin = ReadOnlyAtuinReader::open(&atuin_path).expect("open atuin");
    let mut engine = HistorySearchEngine::new(
        atuin,
        session_map,
        ScrollbackStore::default(),
        HistorySearchConfig {
            allow_hermes_transcripts: true,
            hermes_db_path: Some(hermes_path),
        },
    );

    let coord_old = ScrollbackCoordinate {
        window_id: "win-1".to_owned(),
        workspace_id: "ws-1".to_owned(),
        zellij_session: "zj-1".to_owned(),
        tab_id: "tab-1".to_owned(),
        pane_id: "pane-old".to_owned(),
    };
    let coord_new = ScrollbackCoordinate {
        window_id: "win-1".to_owned(),
        workspace_id: "ws-1".to_owned(),
        zellij_session: "zj-1".to_owned(),
        tab_id: "tab-1".to_owned(),
        pane_id: "pane-new".to_owned(),
    };

    engine.bind_hermes_session(coord_old, "h-predecessor-incog");
    engine
        .set_pane_incognito("zj-1", "tab-1", "pane-old", true)
        .expect("enable incognito on predecessor");
    assert!(!engine.push_scrollback_line(&coord_new, SECRET_SCROLLBACK, 100));

    // Disable incognito on the resurrected successor pane.
    engine
        .set_pane_incognito("zj-1", "tab-1", "pane-new", false)
        .expect("disable incognito on successor");

    assert!(engine.push_scrollback_line(&coord_new, "successor post-off line", 200));
    let sb = engine
        .search(&HistorySearchQuery {
            scope: HistoryScope::Pane {
                session: "zj-1".to_owned(),
                tab_id: "tab-1".to_owned(),
                pane_id: "pane-new".to_owned(),
            },
            source: HistorySource::TerminalScrollback,
            query: None,
            limit: 10,
        })
        .expect("successor scrollback");
    assert_eq!(sb.hits.len(), 1);
    assert_eq!(sb.hits[0].display_snippet, "successor post-off line");

    engine.bind_hermes_session(coord_new, "h-successor-post-off");
    let hermes = engine
        .search(&HistorySearchQuery {
            scope: HistoryScope::All,
            source: HistorySource::HermesTranscripts,
            query: None,
            limit: 10,
        })
        .expect("hermes after successor disable");
    let hermes_ids: Vec<Option<&str>> = hermes
        .hits
        .iter()
        .map(|h| h.session_id.as_deref())
        .collect();
    assert_eq!(hermes_ids, vec![Some("h-successor-post-off")]);

    // Both predecessor and successor Atuin sessions remain latched/excluded.
    let atuin_res = engine
        .search(&HistorySearchQuery {
            scope: HistoryScope::All,
            source: HistorySource::AtuinCommands,
            query: None,
            limit: 10,
        })
        .expect("atuin after successor disable");
    assert_eq!(atuin_res.hits.len(), 1);
    assert_eq!(
        atuin_res.hits[0].display_snippet,
        "cargo clippy --all-targets"
    );
}
