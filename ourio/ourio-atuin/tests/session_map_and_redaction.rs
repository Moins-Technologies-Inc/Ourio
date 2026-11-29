//! Integration tests for OD-4 Option A sidecar session correlation across Zellij
//! resurrection and synthetic-secret redaction in `tracing` / `Debug`.

use std::io;
use std::os::unix::fs::PermissionsExt;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use atuin_client::database::Sqlite;
use atuin_client::history::History;
use ourio_atuin::error::AtuinError;
use ourio_atuin::reader::{QueryFilter, ReadOnlyAtuinReader};
use ourio_atuin::session_map::{HistoryScope, PaneCoordinate, SessionMap};
use tempfile::tempdir;
use tracing_subscriber::fmt::MakeWriter;

#[derive(Clone, Default)]
struct CaptureBuffer(Arc<Mutex<Vec<u8>>>);

struct CaptureWriter(Arc<Mutex<Vec<u8>>>);

impl io::Write for CaptureWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let mut guard = self.0.lock().expect("lock capture buffer");
        guard.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for CaptureBuffer {
    type Writer = CaptureWriter;

    fn make_writer(&'a self) -> Self::Writer {
        CaptureWriter(Arc::clone(&self.0))
    }
}

fn coord(win: &str, ws: &str, zj: &str, tab: &str, pane: &str) -> PaneCoordinate {
    PaneCoordinate {
        window_id: win.to_owned(),
        workspace_id: ws.to_owned(),
        zellij_session: zj.to_owned(),
        tab_id: tab.to_owned(),
        pane_id: pane.to_owned(),
    }
}

#[tokio::test]
async fn sidecar_session_map_preserves_resurrected_sessions_and_filters_scopes() {
    let dir = tempdir().expect("tempdir");
    let sidecar_dir = dir.path().join("ourio-sidecar");
    let sidecar_path = sidecar_dir.join("session-map.json");
    let db_path = dir.path().join("history.db");

    // 1. Register sessions across Zellij resurrection in the same logical pane, plus sibling panes/tabs/windows.
    let mut map = SessionMap::open_or_create(&sidecar_path).expect("init sidecar");
    let pane_a = coord("win-1", "ws-dev", "zj-main", "tab-1", "pane-1");
    let pane_b = coord("win-1", "ws-dev", "zj-main", "tab-1", "pane-2");
    let tab_2_pane = coord("win-1", "ws-dev", "zj-main", "tab-2", "pane-1");
    let other_win_pane = coord("win-2", "ws-ops", "zj-ops", "tab-1", "pane-1");

    map.register_session("atuin-sess-before-resurrect", pane_a.clone(), 1_700_000_001)
        .expect("register before resurrect");
    map.register_session("atuin-sess-after-resurrect", pane_a.clone(), 1_700_000_050)
        .expect("register after resurrect");
    map.register_session("atuin-sess-pane-b", pane_b, 1_700_000_060)
        .expect("register pane b");
    map.register_session("atuin-sess-tab-2", tab_2_pane, 1_700_000_070)
        .expect("register tab 2");
    map.register_session("atuin-sess-win-2", other_win_pane, 1_700_000_080)
        .expect("register win 2");
    map.save().expect("save sidecar atomically");

    // Verify 0700 directory and 0600 file permissions.
    let dir_mode = std::fs::metadata(&sidecar_dir)
        .expect("dir meta")
        .permissions()
        .mode()
        & 0o777;
    let file_mode = std::fs::metadata(&sidecar_path)
        .expect("file meta")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(dir_mode, 0o700);
    assert_eq!(file_mode, 0o600);

    // Reload from disk and verify scopes.
    let reloaded = SessionMap::open_or_create(&sidecar_path).expect("reload sidecar");
    assert_eq!(
        reloaded.sessions_for_scope(&HistoryScope::Pane(pane_a.clone())),
        vec![
            "atuin-sess-after-resurrect".to_owned(),
            "atuin-sess-before-resurrect".to_owned(),
        ]
    );
    assert_eq!(
        reloaded
            .sessions_for_scope(&HistoryScope::Tab {
                window_id: "win-1".to_owned(),
                workspace_id: "ws-dev".to_owned(),
                zellij_session: "zj-main".to_owned(),
                tab_id: "tab-1".to_owned(),
            })
            .len(),
        3
    );
    assert_eq!(
        reloaded
            .sessions_for_scope(&HistoryScope::ZellijSession {
                window_id: "win-1".to_owned(),
                workspace_id: "ws-dev".to_owned(),
                zellij_session: "zj-main".to_owned(),
            })
            .len(),
        4
    );
    assert_eq!(
        reloaded
            .sessions_for_scope(&HistoryScope::Window {
                window_id: "win-1".to_owned(),
            })
            .len(),
        4
    );
    assert_eq!(
        reloaded.sessions_for_scope(&HistoryScope::Combined).len(),
        5
    );

    // 2. Seed synthetic Atuin DB with one command per session and verify scoped queries.
    let db = Sqlite::new(&db_path, Duration::from_secs(5))
        .await
        .expect("seed db");
    for (sess, cmd) in [
        ("atuin-sess-before-resurrect", "echo before-resurrect"),
        ("atuin-sess-after-resurrect", "echo after-resurrect"),
        ("atuin-sess-pane-b", "echo sibling-pane"),
        ("atuin-sess-tab-2", "echo tab-two"),
        ("atuin-sess-win-2", "echo window-two"),
    ] {
        let mut h: History = History::capture()
            .timestamp(jiff::Timestamp::now())
            .command(cmd)
            .cwd("/tmp/scoped")
            .build()
            .into();
        h.session = sess.to_owned();
        db.save(&h).await.expect("save history");
    }
    drop(db);

    let reader = ReadOnlyAtuinReader::open(&db_path).expect("open readonly reader");
    let pane_history = reader
        .query_scoped(&reloaded, &HistoryScope::Pane(pane_a), None, 20)
        .expect("pane scoped query");
    let pane_cmds: Vec<&str> = pane_history.iter().map(|h| h.command.as_str()).collect();
    assert_eq!(pane_cmds.len(), 2);
    assert!(pane_cmds.contains(&"echo before-resurrect"));
    assert!(pane_cmds.contains(&"echo after-resurrect"));

    let combined_history = reader
        .query_scoped(&reloaded, &HistoryScope::Combined, None, 20)
        .expect("combined scoped query");
    assert_eq!(combined_history.len(), 5);
}

#[test]
fn sidecar_rejects_unknown_future_schema_version_and_empty_identifiers() {
    let dir = tempdir().expect("tempdir");
    let future_path = dir.path().join("future-map.json");
    std::fs::write(&future_path, r#"{"schema_version":999,"records":[]}"#).expect("write future");

    let err = SessionMap::open_or_create(&future_path)
        .expect_err("future schema version must fail closed");
    assert!(matches!(
        err,
        AtuinError::UnsupportedSidecarVersion { found: 999, .. }
    ));

    let valid_path = dir.path().join("valid-map.json");
    let mut map = SessionMap::open_or_create(&valid_path).expect("open valid");
    let err = map
        .register_session("   ", coord("w", "ws", "z", "t", "p"), 1)
        .expect_err("blank session must be rejected");
    assert!(matches!(err, AtuinError::InvalidIdentifier { .. }));
}

#[tokio::test]
async fn tracing_and_debug_never_log_command_strings_or_synthetic_secrets() {
    let dir = tempdir().expect("tempdir");
    let db_path = dir.path().join("history.db");

    let synthetic_secret = "sk_test_SYNTHETIC_OURIO_SECRET_9999";
    let secret_cmd =
        format!("curl -H 'Authorization: Bearer {synthetic_secret}' https://example.invalid");

    let db = Sqlite::new(&db_path, Duration::from_secs(5))
        .await
        .expect("seed db");
    let mut h: History = History::capture()
        .timestamp(jiff::Timestamp::now())
        .command(&secret_cmd)
        .cwd("/tmp/redaction")
        .build()
        .into();
    h.session = "sess-redact".to_owned();
    db.save(&h).await.expect("save secret row");
    drop(db);

    let buffer = CaptureBuffer::default();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_ansi(false)
        .with_writer(buffer.clone())
        .finish();

    let entries = tracing::subscriber::with_default(subscriber, || {
        let reader = ReadOnlyAtuinReader::open(&db_path).expect("open reader");
        let filter = QueryFilter {
            query: Some(synthetic_secret.to_owned()),
            sessions: Some(vec!["sess-redact".to_owned()]),
            limit: 10,
            ..QueryFilter::default()
        };
        tracing::trace!(?filter, "exercising filter debug");
        let rows = reader.query(&filter).expect("query secret row");
        tracing::trace!(?rows, "exercising entry debug");
        rows
    });

    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].command, secret_cmd);

    let debug_entry = format!("{:?}", entries[0]);
    assert!(
        !debug_entry.contains(synthetic_secret),
        "HistoryEntry Debug must redact command text: {debug_entry}"
    );
    assert!(debug_entry.contains("<redacted>"));

    let captured_logs =
        String::from_utf8(buffer.0.lock().expect("lock").clone()).expect("utf8 logs");
    assert!(
        !captured_logs.contains(synthetic_secret),
        "tracing output must never contain synthetic secret: {captured_logs}"
    );
    assert!(
        !captured_logs.contains("curl -H"),
        "tracing output must never contain command text: {captured_logs}"
    );
}

#[test]
fn resurrected_pane_moving_across_windows_and_workspaces_keeps_pane_tab_zellij_continuity() {
    let dir = tempdir().expect("tempdir");
    let sidecar_path = dir.path().join("session-map.json");
    let mut map = SessionMap::open_or_create(&sidecar_path).expect("init sidecar");

    let before_resurrect = coord("win-1", "ws-1", "zj-main", "tab-1", "pane-1");
    let after_resurrect = coord("win-2", "ws-2", "zj-main", "tab-1", "pane-1");

    map.register_session("sess-before", before_resurrect, 1_700_000_001)
        .expect("register before");
    map.register_session("sess-after", after_resurrect.clone(), 1_700_000_100)
        .expect("register after");

    let expected = vec!["sess-after".to_owned(), "sess-before".to_owned()];
    assert_eq!(
        map.sessions_for_scope(&HistoryScope::Pane(after_resurrect)),
        expected,
        "Pane scope must follow (zellij_session, tab_id, pane_id) across window/workspace moves"
    );
    assert_eq!(
        map.sessions_for_scope(&HistoryScope::Tab {
            window_id: "win-2".to_owned(),
            workspace_id: "ws-2".to_owned(),
            zellij_session: "zj-main".to_owned(),
            tab_id: "tab-1".to_owned(),
        }),
        expected,
        "Tab scope must follow (zellij_session, tab_id) across window/workspace moves"
    );
    assert_eq!(
        map.sessions_for_scope(&HistoryScope::ZellijSession {
            window_id: "win-2".to_owned(),
            workspace_id: "ws-2".to_owned(),
            zellij_session: "zj-main".to_owned(),
        }),
        expected,
        "ZellijSession scope must follow zellij_session across window/workspace moves"
    );
    assert_eq!(
        map.sessions_for_scope(&HistoryScope::Window {
            window_id: "win-2".to_owned(),
        }),
        vec!["sess-after".to_owned()],
        "Window scope must remain restricted to window_id"
    );
    assert_eq!(
        map.sessions_for_scope(&HistoryScope::Workspace {
            window_id: "win-2".to_owned(),
            workspace_id: "ws-2".to_owned(),
        }),
        vec!["sess-after".to_owned()],
        "Workspace scope must remain restricted to (window_id, workspace_id)"
    );
}

#[tokio::test]
async fn empty_combined_scope_returns_zero_rows_even_with_foreign_history() {
    let dir = tempdir().expect("tempdir");
    let db_path = dir.path().join("history.db");
    let sidecar_path = dir.path().join("empty-session-map.json");

    let db = Sqlite::new(&db_path, Duration::from_secs(5))
        .await
        .expect("seed db");
    let mut h: History = History::capture()
        .timestamp(jiff::Timestamp::now())
        .command("echo foreign-session-cmd")
        .cwd("/tmp/foreign")
        .build()
        .into();
    h.session = "foreign-sess-999".to_owned();
    db.save(&h).await.expect("save foreign row");
    drop(db);

    let empty_map = SessionMap::open_or_create(&sidecar_path).expect("empty map");
    let reader = ReadOnlyAtuinReader::open(&db_path).expect("open readonly reader");
    let rows = reader
        .query_scoped(&empty_map, &HistoryScope::Combined, None, 20)
        .expect("combined query on empty map");
    assert!(
        rows.is_empty(),
        "HistoryScope::Combined on empty SessionMap must return 0 rows, not leak foreign history"
    );

    let global_rows = reader
        .query_scoped(&empty_map, &HistoryScope::Global, None, 20)
        .expect("global query on empty map");
    assert_eq!(
        global_rows.len(),
        1,
        "HistoryScope::Global must explicitly return unfiltered history"
    );
}

#[test]
fn session_map_validates_records_on_load_and_enforces_one_to_one_session_mapping() {
    let dir = tempdir().expect("tempdir");

    // 1. Corrupt record with blank session on disk must fail validation on load.
    let bad_path = dir.path().join("bad-map.json");
    std::fs::write(
        &bad_path,
        r#"{"schema_version":1,"records":[{"atuin_session":"   ","coordinate":{"window_id":"w","workspace_id":"ws","zellij_session":"z","tab_id":"t","pane_id":"p"},"registered_at_unix_s":1}]}"#,
    )
    .expect("write bad map");
    let err = SessionMap::open_or_create(&bad_path)
        .expect_err("blank atuin_session on disk must be rejected on load");
    assert!(matches!(err, AtuinError::InvalidIdentifier { .. }));

    // 2. Same atuin_session registered to a second pane must update in place (1-to-1).
    let one_to_one_path = dir.path().join("one-to-one.json");
    let mut map = SessionMap::open_or_create(&one_to_one_path).expect("init");
    let pane_1 = coord("win-1", "ws-1", "zj-1", "tab-1", "pane-1");
    let pane_2 = coord("win-1", "ws-1", "zj-1", "tab-1", "pane-2");
    map.register_session("shared-uuid", pane_1.clone(), 100)
        .expect("register pane 1");
    map.register_session("shared-uuid", pane_2.clone(), 200)
        .expect("re-register pane 2");
    assert_eq!(
        map.records().len(),
        1,
        "one atuin_session UUID must never map to two panes simultaneously"
    );
    assert!(
        map.sessions_for_scope(&HistoryScope::Pane(pane_1))
            .is_empty()
    );
    assert_eq!(
        map.sessions_for_scope(&HistoryScope::Pane(pane_2)),
        vec!["shared-uuid".to_owned()]
    );
}

#[test]
fn session_map_rejects_symlinks_and_parent_dir_on_load_and_save() {
    use std::os::unix::fs::symlink;

    let dir = tempdir().expect("tempdir");
    let real_dir = dir.path().join("real");
    std::fs::create_dir(&real_dir).expect("create real dir");
    let target = real_dir.join("session-map.json");
    std::fs::write(&target, r#"{"schema_version":1,"records":[]}"#).expect("write target");

    let with_parent = real_dir.join("..").join("real").join("session-map.json");
    assert!(SessionMap::open_or_create(&with_parent).is_err());

    let leaf_link = dir.path().join("leaf-link.json");
    symlink(&target, &leaf_link).expect("leaf symlink");
    assert!(SessionMap::open_or_create(&leaf_link).is_err());

    let dangling = dir.path().join("dangling.json");
    symlink(dir.path().join("missing.json"), &dangling).expect("dangling symlink");
    assert!(SessionMap::open_or_create(&dangling).is_err());

    let linked_dir = dir.path().join("linked-dir");
    symlink(&real_dir, &linked_dir).expect("linked dir");
    assert!(SessionMap::open_or_create(&linked_dir.join("session-map.json")).is_err());
}
