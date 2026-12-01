//! Integration tests for strict source separation, opt-in read-only Hermes
//! transcript querying, symlink/traversal rejection, and scrollback ring-buffer
//! ANSI/C1/Bidi sanitization.

use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::time::Duration;

use atuin_client::database::Sqlite;
use atuin_client::history::History;
use ourio_atuin::ReadOnlyAtuinReader;
use ourio_history_search::{
    HistoryScope, HistorySearchConfig, HistorySearchEngine, HistorySearchError,
    HistorySearchQuery, HistorySource, MultiSourceSearchQuery, ScrollbackCoordinate,
    ScrollbackStore, sanitize_display_snippet,
};
use ourio_session_map::SessionMapStore;
use rusqlite::Connection;
use tempfile::tempdir;

async fn seed_atuin_db(db_path: &Path) {
    let db = Sqlite::new(db_path, Duration::from_secs(5))
        .await
        .expect("create atuin db");
    let ts = jiff::Timestamp::from_second(1_700_000_100).expect("ts");
    let mut h: History = History::capture()
        .timestamp(ts)
        .command("echo shared-needle-atuin")
        .cwd("/tmp/work")
        .build()
        .into();
    h.session = "0190a1b2-0010-7000-8000-000000000010".to_owned();
    db.save(&h).await.expect("save atuin row");
}

fn seed_hermes_db(db_path: &Path) {
    let conn = Connection::open(db_path).expect("create hermes db");
    conn.execute_batch(
        "CREATE TABLE messages (
            id INTEGER PRIMARY KEY,
            session_id TEXT NOT NULL,
            role TEXT NOT NULL,
            content TEXT NOT NULL,
            timestamp INTEGER NOT NULL
        );
        CREATE INDEX idx_messages_timestamp ON messages(timestamp DESC, id DESC);
        INSERT INTO messages (id, session_id, role, content, timestamp)
        VALUES
            (1, 'hermes-s1', 'user', 'explain shared-needle-hermes please', 1700000200),
            (2, 'hermes-s1', 'assistant', 'here is \x1b[31mred\x1b[0m shared-needle-hermes\u{202e}spoof', 1700000201);",
    )
    .expect("seed hermes rows");
}

#[tokio::test]
async fn sources_are_strictly_separated_and_hermes_is_opt_in() {
    let dir = tempdir().expect("tempdir");
    let atuin_path = dir.path().join("history.db");
    let map_path = dir.path().join("session-map.db");
    let hermes_path = dir.path().join("hermes-state.db");

    seed_atuin_db(&atuin_path).await;
    seed_hermes_db(&hermes_path);
    let hermes_bytes_before = std::fs::read(&hermes_path).expect("read hermes bytes");

    let session_map = SessionMapStore::open(&map_path).expect("open session map");
    let atuin = ReadOnlyAtuinReader::open(&atuin_path).expect("open atuin");

    let mut scrollback = ScrollbackStore::new(4, 1024);
    let coord = ScrollbackCoordinate {
        window_id: "win-1".to_owned(),
        workspace_id: "ws-1".to_owned(),
        zellij_session: "zj-1".to_owned(),
        tab_id: "tab-1".to_owned(),
        pane_id: "pane-1".to_owned(),
    };
    scrollback.push_line(&coord, "line-0 evicted", 10);
    scrollback.push_line(&coord, "line-1 kept", 20);
    scrollback.push_line(&coord, "line-2 kept", 30);
    scrollback.push_line(&coord, "line-3 kept", 40);
    scrollback.push_line(
        &coord,
        "\x1b[32mshared-needle-scrollback\x1b[0m\x1b]0;evil-title\x07\u{202e}\u{0085}clean",
        50,
    );

    // Default config MUST disable Hermes transcripts.
    let default_cfg = HistorySearchConfig::default();
    assert!(!default_cfg.allow_hermes_transcripts);

    let engine = HistorySearchEngine::new(atuin, session_map, scrollback, default_cfg);

    // 1. Atuin query never leaks scrollback or Hermes hits.
    let atuin_res = engine
        .search(&HistorySearchQuery {
            scope: HistoryScope::All,
            source: HistorySource::AtuinCommands,
            query: Some("shared-needle".to_owned()),
            limit: 50,
        })
        .expect("atuin search");
    assert_eq!(atuin_res.source, HistorySource::AtuinCommands);
    assert_eq!(atuin_res.hits.len(), 1);
    assert_eq!(atuin_res.hits[0].source, HistorySource::AtuinCommands);
    assert_eq!(
        atuin_res.hits[0].display_snippet,
        "echo shared-needle-atuin"
    );

    // 2. Scrollback query returns only bounded, sanitized scrollback lines.
    let sb_res = engine
        .search(&HistorySearchQuery {
            scope: HistoryScope::All,
            source: HistorySource::TerminalScrollback,
            query: Some("shared-needle".to_owned()),
            limit: 50,
        })
        .expect("scrollback search");
    assert_eq!(sb_res.source, HistorySource::TerminalScrollback);
    assert_eq!(sb_res.hits.len(), 1);
    assert_eq!(sb_res.hits[0].source, HistorySource::TerminalScrollback);
    assert_eq!(
        sb_res.hits[0].display_snippet,
        "shared-needle-scrollbackclean"
    );

    // Ring buffer evicted line-0 (capacity = 4).
    let evicted = engine
        .search(&HistorySearchQuery {
            scope: HistoryScope::All,
            source: HistorySource::TerminalScrollback,
            query: Some("evicted".to_owned()),
            limit: 50,
        })
        .expect("evicted search");
    assert!(evicted.hits.is_empty());

    // 3. Hermes transcripts fail closed when not opted in (single & multi-source).
    let hermes_err = engine.search(&HistorySearchQuery {
        scope: HistoryScope::All,
        source: HistorySource::HermesTranscripts,
        query: Some("shared-needle".to_owned()),
        limit: 50,
    });
    assert!(matches!(
        hermes_err,
        Err(HistorySearchError::HermesTranscriptsDisabled)
    ));

    let multi_err = engine.search_multi(&MultiSourceSearchQuery {
        scope: HistoryScope::All,
        sources: vec![
            HistorySource::AtuinCommands,
            HistorySource::HermesTranscripts,
        ],
        query: Some("shared-needle".to_owned()),
        limit_per_source: 50,
    });
    assert!(matches!(
        multi_err,
        Err(HistorySearchError::HermesTranscriptsDisabled)
    ));

    // 4. Multi-source query keeps Atuin and Scrollback in strictly separate sections.
    let multi_ok = engine
        .search_multi(&MultiSourceSearchQuery {
            scope: HistoryScope::All,
            sources: vec![
                HistorySource::AtuinCommands,
                HistorySource::TerminalScrollback,
            ],
            query: Some("shared-needle".to_owned()),
            limit_per_source: 50,
        })
        .expect("multi-source search");
    assert_eq!(multi_ok.sections.len(), 2);
    assert_eq!(multi_ok.sections[0].source, HistorySource::AtuinCommands);
    assert_eq!(multi_ok.sections[0].hits.len(), 1);
    assert_eq!(
        multi_ok.sections[1].source,
        HistorySource::TerminalScrollback
    );
    assert_eq!(multi_ok.sections[1].hits.len(), 1);

    // 5. Opting into Hermes transcripts reads strictly read-only and sanitizes output.
    let opted_in_cfg = HistorySearchConfig {
        allow_hermes_transcripts: true,
        hermes_db_path: Some(hermes_path.clone()),
    };
    let atuin2 = ReadOnlyAtuinReader::open(&atuin_path).expect("open atuin 2");
    let session_map2 = SessionMapStore::open(&map_path).expect("open session map 2");
    let engine_hermes = HistorySearchEngine::new(
        atuin2,
        session_map2,
        ScrollbackStore::default(),
        opted_in_cfg,
    );
    let hermes_res = engine_hermes
        .search(&HistorySearchQuery {
            scope: HistoryScope::All,
            source: HistorySource::HermesTranscripts,
            query: Some("shared-needle-hermes".to_owned()),
            limit: 50,
        })
        .expect("hermes search");
    assert_eq!(hermes_res.source, HistorySource::HermesTranscripts);
    assert_eq!(hermes_res.hits.len(), 2);
    assert_eq!(
        hermes_res.hits[0].display_snippet,
        "here is red shared-needle-hermesspoof"
    );

    // Verify Hermes DB file was never mutated.
    let hermes_bytes_after =
        std::fs::read(&hermes_path).expect("read hermes bytes after");
    assert_eq!(hermes_bytes_before, hermes_bytes_after);
}

#[tokio::test]
async fn hermes_rejects_relative_traversal_and_symlink_paths() {
    let dir = tempdir().expect("tempdir");
    let atuin_path = dir.path().join("history.db");
    let map_path = dir.path().join("session-map.db");
    let real_hermes = dir.path().join("real-hermes.db");
    let symlink_hermes = dir.path().join("link-hermes.db");

    seed_atuin_db(&atuin_path).await;
    seed_hermes_db(&real_hermes);
    symlink(&real_hermes, &symlink_hermes).expect("create symlink");

    let bad_paths = [
        PathBuf::from("relative/hermes.db"),
        dir.path().join("..").join("hermes.db"),
        symlink_hermes,
    ];

    for bad in bad_paths {
        let atuin = ReadOnlyAtuinReader::open(&atuin_path).expect("open atuin");
        let session_map = SessionMapStore::open(&map_path).expect("open session map");
        let engine = HistorySearchEngine::new(
            atuin,
            session_map,
            ScrollbackStore::default(),
            HistorySearchConfig {
                allow_hermes_transcripts: true,
                hermes_db_path: Some(bad),
            },
        );
        let err = engine.search(&HistorySearchQuery {
            scope: HistoryScope::All,
            source: HistorySource::HermesTranscripts,
            query: None,
            limit: 10,
        });
        assert!(
            matches!(err, Err(HistorySearchError::UnsafePath { .. })),
            "expected UnsafePath, got {err:?}"
        );
    }
}

#[test]
fn sanitizer_strips_ansi_c1_and_bidi_controls() {
    let dirty = "\x1b[1;31mhello\x1b[0m \x1b]8;;https://example.test\x1b\\world\u{009b}2J\u{202e}evil\u{2066}iso\u{200f}!";
    let clean = sanitize_display_snippet(dirty);
    assert_eq!(clean, "hello worldeviliso!");
}

#[test]
fn sanitizer_ecma48_state_machine_and_zero_width_stripping() {
    // ESC inside unclosed CSI aborts and restarts dispatch for the next CSI.
    let nested = "\x1b[31\x1b[32mgreen\x1b[0m";
    assert_eq!(sanitize_display_snippet(nested), "green");

    // 8-bit C1 CSI inside an unclosed ESC aborts and dispatches cleanly.
    let c1_restart = "\x1b\u{009b}1;34mblue\u{009b}0m";
    assert_eq!(sanitize_display_snippet(c1_restart), "blue");

    // Unclosed OSC/DCS terminates at newline/CR rather than swallowing the next line.
    let unclosed_osc = "\x1b]0;unclosed-title\nvisible-after-newline";
    assert_eq!(
        sanitize_display_snippet(unclosed_osc),
        " visible-after-newline"
    );
    let unclosed_dcs = "\x1bPunclosed-dcs\rafter-cr";
    assert_eq!(sanitize_display_snippet(unclosed_dcs), " after-cr");

    // Zero-width, ignorable, variation selectors, interlinear annotations, and tag chars.
    let invisibles = "a\u{00AD}b\u{034F}c\u{180E}d\u{200B}e\u{200C}f\u{200D}g\u{2060}h\u{2064}i\u{FE0F}j\u{FFF9}k\u{FFFB}l\u{E0001}m\u{E007F}n";
    assert_eq!(sanitize_display_snippet(invisibles), "abcdefghijklmn");
}

#[test]
fn scrollback_strips_escapes_before_truncating_visible_bytes() {
    let mut store = ScrollbackStore::new(4, 16);
    let coord = ScrollbackCoordinate {
        window_id: "win-1".to_owned(),
        workspace_id: "ws-1".to_owned(),
        zellij_session: "zj-1".to_owned(),
        tab_id: "tab-1".to_owned(),
        pane_id: "pane-1".to_owned(),
    };
    let padded = format!("{}{}", "\x1b[31m".repeat(20), "hello-visible-text");
    store.push_line(&coord, &padded, 100);
    let hits = store.search(
        &HistoryScope::All,
        None,
        10,
        &ourio_history_search::IncognitoRegistry::default(),
    );
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].display_snippet, "hello-visible-te");
    assert!(hits[0].display_snippet.len() <= 16);
}

#[tokio::test]
async fn hermes_handles_null_content_real_timestamps_and_caps_snippet_bytes() {
    let dir = tempdir().expect("tempdir");
    let atuin_path = dir.path().join("history.db");
    let map_path = dir.path().join("session-map.db");
    let hermes_path = dir.path().join("hermes-edge.db");

    seed_atuin_db(&atuin_path).await;
    let conn = Connection::open(&hermes_path).expect("create hermes edge db");
    let long_text = "x".repeat(ourio_history_search::DEFAULT_MAX_LINE_BYTES + 500);
    conn.execute_batch(
        "CREATE TABLE messages (
            id INTEGER PRIMARY KEY,
            session_id TEXT NOT NULL,
            role TEXT NOT NULL,
            content TEXT,
            timestamp
        );",
    )
    .expect("create schema");
    conn.execute(
        "INSERT INTO messages (id, session_id, role, content, timestamp) VALUES (1, 'hs-1', 'assistant', NULL, 1700000100)",
        [],
    )
    .expect("insert null content");
    conn.execute(
        "INSERT INTO messages (id, session_id, role, content, timestamp) VALUES (2, 'hs-1', 'user', ?1, 1700000200.5)",
        rusqlite::params![long_text],
    )
    .expect("insert real ts and long content");
    conn.execute(
        "INSERT INTO messages (id, session_id, role, content, timestamp) VALUES (3, 'hs-1', 'user', 'text-ts-msg', '1700000150')",
        [],
    )
    .expect("insert text ts");
    drop(conn);

    let atuin = ReadOnlyAtuinReader::open(&atuin_path).expect("open atuin");
    let session_map = SessionMapStore::open(&map_path).expect("open session map");
    let engine = HistorySearchEngine::new(
        atuin,
        session_map,
        ScrollbackStore::default(),
        HistorySearchConfig {
            allow_hermes_transcripts: true,
            hermes_db_path: Some(hermes_path),
        },
    );
    let res = engine
        .search(&HistorySearchQuery {
            scope: HistoryScope::All,
            source: HistorySource::HermesTranscripts,
            query: None,
            limit: 10,
        })
        .expect("hermes edge query");
    assert_eq!(res.hits.len(), 2);
    assert_eq!(res.hits[0].timestamp_nanos, 1_700_000_200_500_000_000);
    assert_eq!(
        res.hits[0].display_snippet.len(),
        ourio_history_search::DEFAULT_MAX_LINE_BYTES
    );
    assert_eq!(res.hits[1].timestamp_nanos, 1_700_000_150_000_000_000);
}

#[tokio::test]
async fn hermes_scoped_correlation_across_resurrections_and_incognito_exclusions() {
    let dir = tempdir().expect("tempdir");
    let atuin_path = dir.path().join("history.db");
    let map_path = dir.path().join("session-map.db");
    let hermes_path = dir.path().join("hermes-scoped.db");

    seed_atuin_db(&atuin_path).await;

    let conn = Connection::open(&hermes_path).expect("create hermes scoped db");
    conn.execute_batch(
        "CREATE TABLE messages (
            id INTEGER PRIMARY KEY,
            session_id TEXT NOT NULL,
            role TEXT NOT NULL,
            content TEXT,
            timestamp INTEGER NOT NULL
        );
        INSERT INTO messages (id, session_id, role, content, timestamp) VALUES
            (1, 'h-pane-old', 'user', 'msg from resurrected predecessor pane', 1700000100),
            (2, 'h-pane-new', 'user', 'msg from resurrected successor pane', 1700000200),
            (3, 'h-other-tab', 'user', 'msg from unrelated tab', 1700000300),
            (4, 'h-incog-pane', 'user', 'msg from incognito pane', 1700000400);",
    )
    .expect("seed hermes scoped rows");
    drop(conn);

    let mut session_map = SessionMapStore::open(&map_path).expect("open session map");
    session_map
        .record_binding(&ourio_session_map::BindingInput {
            atuin_session_id: "0190a1b2-0031-7000-8000-000000000031".to_owned(),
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
            &ourio_session_map::BindingInput {
                atuin_session_id: "0190a1b2-0032-7000-8000-000000000032".to_owned(),
                ourio_window_id: "win-1".to_owned(),
                ourio_workspace_id: "ws-1".to_owned(),
                zellij_session: "zj-1".to_owned(),
                zellij_tab_id: "tab-1".to_owned(),
                zellij_pane_id: "pane-new".to_owned(),
                created_at_ms: 2_000,
                last_seen_at_ms: 2_000,
            },
        )
        .expect("record pane resurrection");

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

    // Unbound non-All scope must return 0 rows.
    let unbound = engine
        .search(&HistorySearchQuery {
            scope: HistoryScope::Tab {
                session: "zj-1".to_owned(),
                tab_id: "tab-unbound".to_owned(),
            },
            source: HistorySource::HermesTranscripts,
            query: None,
            limit: 10,
        })
        .expect("unbound hermes scope");
    assert!(unbound.hits.is_empty());

    // Bind Hermes sessions to coordinates.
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
    let coord_other = ScrollbackCoordinate {
        window_id: "win-1".to_owned(),
        workspace_id: "ws-1".to_owned(),
        zellij_session: "zj-1".to_owned(),
        tab_id: "tab-2".to_owned(),
        pane_id: "pane-other".to_owned(),
    };
    let coord_incog = ScrollbackCoordinate {
        window_id: "win-1".to_owned(),
        workspace_id: "ws-1".to_owned(),
        zellij_session: "zj-1".to_owned(),
        tab_id: "tab-1".to_owned(),
        pane_id: "pane-incog".to_owned(),
    };

    engine.bind_hermes_session(coord_old, "h-pane-old");
    engine.bind_hermes_session(coord_new, "h-pane-new");
    engine.bind_hermes_session(coord_other, "h-other-tab");
    engine.bind_hermes_session(coord_incog, "h-incog-pane");
    engine
        .set_pane_incognito("zj-1", "tab-1", "pane-incog", true)
        .expect("set incognito");

    // Pane scope on resurrected successor includes predecessor + successor only.
    let pane_hits = engine
        .search(&HistorySearchQuery {
            scope: HistoryScope::Pane {
                session: "zj-1".to_owned(),
                tab_id: "tab-1".to_owned(),
                pane_id: "pane-new".to_owned(),
            },
            source: HistorySource::HermesTranscripts,
            query: None,
            limit: 10,
        })
        .expect("pane hermes search");
    let pane_ids: Vec<Option<&str>> = pane_hits
        .hits
        .iter()
        .map(|h| h.session_id.as_deref())
        .collect();
    assert_eq!(pane_ids, vec![Some("h-pane-new"), Some("h-pane-old")]);

    // All scope excludes incognito Hermes session.
    let all_hits = engine
        .search(&HistorySearchQuery {
            scope: HistoryScope::All,
            source: HistorySource::HermesTranscripts,
            query: None,
            limit: 10,
        })
        .expect("all hermes search");
    assert_eq!(all_hits.hits.len(), 3);
    assert!(
        all_hits
            .hits
            .iter()
            .all(|h| h.session_id.as_deref() != Some("h-incog-pane"))
    );
}

#[test]
fn scrollback_remove_pane_and_max_panes_cap() {
    let mut store = ScrollbackStore::with_max_panes(4, 64, 2);
    let mk = |pane: &str| ScrollbackCoordinate {
        window_id: "win-1".to_owned(),
        workspace_id: "ws-1".to_owned(),
        zellij_session: "zj-1".to_owned(),
        tab_id: "tab-1".to_owned(),
        pane_id: pane.to_owned(),
    };
    store.push_line(&mk("p1"), "line-p1", 10);
    store.push_line(&mk("p2"), "line-p2", 20);
    assert_eq!(store.pane_count(), 2);

    // Pushing a 3rd pane evicts LRU pane p1.
    store.push_line(&mk("p3"), "line-p3", 30);
    assert_eq!(store.pane_count(), 2);
    let hits = store.search(
        &HistoryScope::All,
        None,
        10,
        &ourio_history_search::IncognitoRegistry::default(),
    );
    let snippets: Vec<&str> = hits.iter().map(|h| h.display_snippet.as_str()).collect();
    assert_eq!(snippets, vec!["line-p3", "line-p2"]);

    assert!(store.remove_pane("zj-1", "tab-1", "p2"));
    assert!(!store.remove_pane("zj-1", "tab-1", "p2"));
    assert_eq!(store.pane_count(), 1);
}

#[tokio::test]
async fn hermes_resume_across_two_tabs_matches_both_and_excludes_if_either_incognito() {
    let dir = tempdir().expect("tempdir");
    let atuin_path = dir.path().join("history.db");
    let map_path = dir.path().join("session-map.db");
    let hermes_path = dir.path().join("hermes-resume.db");

    seed_atuin_db(&atuin_path).await;
    {
        let conn = Connection::open(&hermes_path).expect("create hermes db");
        conn.execute_batch(
            "CREATE TABLE messages (
                id INTEGER PRIMARY KEY,
                session_id TEXT,
                role TEXT NOT NULL,
                content TEXT,
                timestamp INTEGER NOT NULL
            );
            INSERT INTO messages (id, session_id, role, content, timestamp) VALUES
                (1, 'h-resumed', 'user', 'resumed across tab-a and tab-b', 1700000100),
                (2, 'h-clean-b', 'user', 'clean tab-b only message', 1700000200);",
        )
        .expect("seed hermes");
    }

    let atuin = ReadOnlyAtuinReader::open(&atuin_path).expect("open atuin");
    let session_map = SessionMapStore::open(&map_path).expect("open session map");
    let mut engine = HistorySearchEngine::new(
        atuin,
        session_map,
        ScrollbackStore::default(),
        HistorySearchConfig {
            allow_hermes_transcripts: true,
            hermes_db_path: Some(hermes_path),
        },
    );

    let coord_a = ScrollbackCoordinate {
        window_id: "win-1".to_owned(),
        workspace_id: "ws-1".to_owned(),
        zellij_session: "zj-1".to_owned(),
        tab_id: "tab-a".to_owned(),
        pane_id: "pane-a".to_owned(),
    };
    let coord_b = ScrollbackCoordinate {
        window_id: "win-1".to_owned(),
        workspace_id: "ws-1".to_owned(),
        zellij_session: "zj-1".to_owned(),
        tab_id: "tab-b".to_owned(),
        pane_id: "pane-b".to_owned(),
    };

    // Bind resumed session to both tab-a (twice for dedup) and tab-b.
    engine.bind_hermes_session(coord_a.clone(), "h-resumed");
    engine.bind_hermes_session(coord_a, "h-resumed");
    engine.bind_hermes_session(coord_b.clone(), "h-resumed");
    engine.bind_hermes_session(coord_b, "h-clean-b");

    // Both tab-a and tab-b scopes include h-resumed before incognito.
    let tab_a_hits = engine
        .search(&HistorySearchQuery {
            scope: HistoryScope::Tab {
                session: "zj-1".to_owned(),
                tab_id: "tab-a".to_owned(),
            },
            source: HistorySource::HermesTranscripts,
            query: None,
            limit: 10,
        })
        .expect("tab-a search");
    assert_eq!(tab_a_hits.hits.len(), 1);
    assert_eq!(tab_a_hits.hits[0].session_id.as_deref(), Some("h-resumed"));

    let tab_b_hits = engine
        .search(&HistorySearchQuery {
            scope: HistoryScope::Tab {
                session: "zj-1".to_owned(),
                tab_id: "tab-b".to_owned(),
            },
            source: HistorySource::HermesTranscripts,
            query: None,
            limit: 10,
        })
        .expect("tab-b search");
    let tab_b_ids: Vec<Option<&str>> = tab_b_hits
        .hits
        .iter()
        .map(|h| h.session_id.as_deref())
        .collect();
    assert_eq!(tab_b_ids, vec![Some("h-clean-b"), Some("h-resumed")]);

    // Marking tab-a incognito MUST exclude h-resumed from tab-b and All as well.
    engine
        .set_tab_incognito("zj-1", "tab-a", true)
        .expect("set tab-a incognito");

    let tab_b_after = engine
        .search(&HistorySearchQuery {
            scope: HistoryScope::Tab {
                session: "zj-1".to_owned(),
                tab_id: "tab-b".to_owned(),
            },
            source: HistorySource::HermesTranscripts,
            query: None,
            limit: 10,
        })
        .expect("tab-b search after tab-a incognito");
    let tab_b_after_ids: Vec<Option<&str>> = tab_b_after
        .hits
        .iter()
        .map(|h| h.session_id.as_deref())
        .collect();
    assert_eq!(tab_b_after_ids, vec![Some("h-clean-b")]);

    let all_after = engine
        .search(&HistorySearchQuery {
            scope: HistoryScope::All,
            source: HistorySource::HermesTranscripts,
            query: None,
            limit: 10,
        })
        .expect("all search after tab-a incognito");
    let all_after_ids: Vec<Option<&str>> = all_after
        .hits
        .iter()
        .map(|h| h.session_id.as_deref())
        .collect();
    assert_eq!(all_after_ids, vec![Some("h-clean-b")]);
}

#[tokio::test]
async fn hermes_null_session_id_preserved_when_excluded_sessions_non_empty() {
    let dir = tempdir().expect("tempdir");
    let atuin_path = dir.path().join("history.db");
    let map_path = dir.path().join("session-map.db");
    let hermes_path = dir.path().join("hermes-null-sid.db");

    seed_atuin_db(&atuin_path).await;
    {
        let conn = Connection::open(&hermes_path).expect("create hermes db");
        conn.execute_batch(
            "CREATE TABLE messages (
                id INTEGER PRIMARY KEY,
                session_id TEXT,
                role TEXT NOT NULL,
                content TEXT,
                timestamp INTEGER NOT NULL
            );
            INSERT INTO messages (id, session_id, role, content, timestamp) VALUES
                (1, NULL, 'assistant', 'null-session-msg', 1700000100),
                (2, 'h-excluded', 'user', 'excluded-msg', 1700000200),
                (3, 'h-kept', 'user', 'kept-msg', 1700000300);",
        )
        .expect("seed hermes");
    }

    let atuin = ReadOnlyAtuinReader::open(&atuin_path).expect("open atuin");
    let session_map = SessionMapStore::open(&map_path).expect("open session map");
    let mut engine = HistorySearchEngine::new(
        atuin,
        session_map,
        ScrollbackStore::default(),
        HistorySearchConfig {
            allow_hermes_transcripts: true,
            hermes_db_path: Some(hermes_path),
        },
    );
    engine
        .incognito_mut()
        .mark_hermes_session_incognito("h-excluded");

    let res = engine
        .search(&HistorySearchQuery {
            scope: HistoryScope::All,
            source: HistorySource::HermesTranscripts,
            query: None,
            limit: 10,
        })
        .expect("hermes query with excluded session");
    let snippets: Vec<&str> = res
        .hits
        .iter()
        .map(|h| h.display_snippet.as_str())
        .collect();
    assert_eq!(snippets, vec!["kept-msg", "null-session-msg"]);
}

#[tokio::test]
async fn sanitizer_normalizes_unicode_line_separators_and_ui_set_limit_resets_selection()
{
    assert_eq!(
        sanitize_display_snippet("line1\u{2028}line2\u{2029}line3"),
        "line1 line2 line3"
    );

    let dir = tempdir().expect("tempdir");
    let atuin_path = dir.path().join("history.db");
    let map_path = dir.path().join("session-map.db");
    seed_atuin_db(&atuin_path).await;
    let atuin = ReadOnlyAtuinReader::open(&atuin_path).expect("open atuin");
    let session_map = SessionMapStore::open(&map_path).expect("open session map");
    let engine = HistorySearchEngine::new(
        atuin,
        session_map,
        ScrollbackStore::default(),
        HistorySearchConfig::default(),
    );

    let mut ui = ourio_history_search::HistorySearchUiState::new(
        HistoryScope::All,
        HistorySource::AtuinCommands,
    );
    let res = ui.execute(&engine).expect("execute ui search");
    assert_eq!(res.hits.len(), 1);
    assert_eq!(ui.selected_index(), Some(0));

    ui.set_limit(5);
    assert_eq!(ui.limit(), 5);
    assert_eq!(ui.selected_index(), None);
    ui.select_next();
    assert_eq!(ui.selected_index(), None);
}
