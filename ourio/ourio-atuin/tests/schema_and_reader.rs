//! Integration tests for OD-3 Option C DB schema-version skew guard, embedded
//! `atuin-client` reader, and WAL-safe concurrent read-only SQLite access.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use atuin_client::database::{Context, DbSearchMode, OptFilters, Sqlite};
use atuin_client::history::History;
use atuin_client::settings::FilterMode;
use ourio_atuin::error::AtuinError;
use ourio_atuin::reader::{EmbeddedAtuinReader, QueryFilter, ReadOnlyAtuinReader};
use ourio_atuin::schema::{
    EMBEDDED_ATUIN_VERSION, EXPECTED_MIGRATIONS, SchemaStatus, inspect_history_db,
};
use rusqlite::{Connection, OpenFlags};
use tempfile::tempdir;

async fn create_synthetic_exact_db(db_path: &Path) -> Sqlite {
    let db = Sqlite::new(db_path, Duration::from_secs(5))
        .await
        .expect("create synthetic atuin history.db");

    let mut h1: History = History::capture()
        .timestamp(jiff::Timestamp::now())
        .command("cargo test --workspace")
        .cwd("/tmp/synthetic-workspace")
        .build()
        .into();
    h1.session = "sess-0001".to_owned();
    let mut h2: History = History::capture()
        .timestamp(jiff::Timestamp::now())
        .command("git status -sb")
        .cwd("/tmp/synthetic-workspace")
        .build()
        .into();
    h2.session = "sess-0002".to_owned();

    db.save(&h1).await.expect("save h1");
    db.save(&h2).await.expect("save h2");
    db
}

#[tokio::test]
async fn exact_match_db_passes_guard_and_reads_via_embedded_and_readonly_readers() {
    let dir = tempdir().expect("tempdir");
    let db_path = dir.path().join("history.db");
    let _seed = create_synthetic_exact_db(&db_path).await;

    let report = inspect_history_db(&db_path).expect("inspect exact db");
    assert!(report.is_exact_match());
    assert_eq!(report.status, SchemaStatus::ExactMatch);
    assert_eq!(report.expected_version, EMBEDDED_ATUIN_VERSION);
    assert_eq!(report.applied_versions.len(), EXPECTED_MIGRATIONS.len());

    let embedded = EmbeddedAtuinReader::open(&db_path, Duration::from_secs(5))
        .await
        .expect("open embedded reader on exact match");
    assert_eq!(
        embedded.history_count(false).await.expect("history count"),
        2
    );

    let ctx = Context {
        session: "sess-0001".to_owned(),
        cwd: "/tmp/synthetic-workspace".to_owned(),
        cmd_origin: Default::default(),
        host_id: "synthetic-host".to_owned(),
        vcs_root: None,
    };
    let found = embedded
        .search(
            DbSearchMode::Prefix,
            FilterMode::Global,
            &ctx,
            "cargo",
            OptFilters::default(),
        )
        .await
        .expect("embedded search");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].command, "cargo test --workspace");

    let ro = ReadOnlyAtuinReader::open(&db_path).expect("open readonly reader");
    let rows = ro
        .query(&QueryFilter {
            query: Some("git".to_owned()),
            ..QueryFilter::default()
        })
        .expect("readonly query");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].command, "git status -sb");
}

#[tokio::test]
async fn older_system_db_fails_closed_without_running_migrations() {
    let dir = tempdir().expect("tempdir");
    let db_path = dir.path().join("history.db");
    let seed = create_synthetic_exact_db(&db_path).await;
    drop(seed);

    // Simulate an older system `atuin` by removing the newest migration row.
    let newest_migration = *EXPECTED_MIGRATIONS.last().expect("non-empty migrations");
    {
        let conn = Connection::open(&db_path).expect("open rw for fixture");
        conn.execute(
            "DELETE FROM _sqlx_migrations WHERE version = ?1",
            [newest_migration],
        )
        .expect("delete newest migration");
        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
            .expect("checkpoint");
    }
    let before_bytes = std::fs::read(&db_path).expect("read db before");

    let report = inspect_history_db(&db_path).expect("inspect older db");
    assert!(!report.is_exact_match());
    assert_eq!(
        report.status,
        SchemaStatus::OlderSystemDb {
            missing_versions: vec![newest_migration],
        }
    );

    let embedded_err = EmbeddedAtuinReader::open(&db_path, Duration::from_secs(2))
        .await
        .err()
        .expect("older db must be refused by embedded reader");
    assert!(matches!(embedded_err, AtuinError::SchemaSkew(_)));

    let ro_err = ReadOnlyAtuinReader::open(&db_path)
        .err()
        .expect("older db must be refused by readonly reader");
    assert!(matches!(ro_err, AtuinError::SchemaSkew(_)));

    // Verify zero mutation occurred on disk.
    let after_bytes = std::fs::read(&db_path).expect("read db after");
    assert_eq!(
        before_bytes, after_bytes,
        "schema guard must never mutate an older system history.db"
    );
}

#[tokio::test]
async fn newer_system_db_fails_closed_without_mutating() {
    let dir = tempdir().expect("tempdir");
    let db_path = dir.path().join("history.db");
    let seed = create_synthetic_exact_db(&db_path).await;
    drop(seed);

    let future_version: i64 = 20270101000000;
    {
        let conn = Connection::open(&db_path).expect("open rw for fixture");
        conn.execute(
            "INSERT INTO _sqlx_migrations (version, description, installed_on, success, checksum, execution_time) \
             VALUES (?1, 'future_migration', CURRENT_TIMESTAMP, 1, X'00', 1)",
            [future_version],
        )
        .expect("insert future migration");
        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
            .expect("checkpoint");
    }
    let before_bytes = std::fs::read(&db_path).expect("read db before");

    let report = inspect_history_db(&db_path).expect("inspect newer db");
    assert_eq!(
        report.status,
        SchemaStatus::NewerSystemDb {
            unknown_versions: vec![future_version],
        }
    );

    assert!(matches!(
        EmbeddedAtuinReader::open(&db_path, Duration::from_secs(2)).await,
        Err(AtuinError::SchemaSkew(_))
    ));
    assert!(matches!(
        ReadOnlyAtuinReader::open(&db_path),
        Err(AtuinError::SchemaSkew(_))
    ));

    let after_bytes = std::fs::read(&db_path).expect("read db after");
    assert_eq!(before_bytes, after_bytes);
}

#[tokio::test]
async fn missing_db_fails_closed_and_never_creates_file() {
    let dir = tempdir().expect("tempdir");
    let missing_path = dir.path().join("does-not-exist.db");

    let report = inspect_history_db(&missing_path).expect("inspect missing db");
    assert_eq!(report.status, SchemaStatus::MissingDatabase);
    assert!(!missing_path.exists());

    assert!(matches!(
        EmbeddedAtuinReader::open(&missing_path, Duration::from_secs(2)).await,
        Err(AtuinError::SchemaSkew(_))
    ));
    assert!(!missing_path.exists());
}

#[tokio::test]
async fn concurrent_wal_writes_and_readonly_queries_succeed_without_sqlite_busy() {
    let dir = tempdir().expect("tempdir");
    let db_path = dir.path().join("history.db");
    let seed = create_synthetic_exact_db(&db_path).await;
    drop(seed);

    let done = Arc::new(AtomicBool::new(false));
    let writer_done = Arc::clone(&done);
    let writer_path = db_path.clone();

    let writer = thread::spawn(move || {
        let conn = Connection::open_with_flags(
            &writer_path,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .expect("open writer");
        conn.busy_timeout(Duration::from_secs(5))
            .expect("busy timeout");
        conn.execute_batch("PRAGMA journal_mode = WAL;")
            .expect("enable WAL");

        for i in 0..40_i64 {
            conn.execute(
                "INSERT INTO history (id, timestamp, duration, exit, command, cwd, session, hostname, author) \
                 VALUES (?1, ?2, 100, 0, ?3, '/tmp/wal', 'sess-wal', 'host:user', '')",
                rusqlite::params![
                    format!("wal-id-{i}"),
                    1_700_000_000_000_000_000_i64 + i,
                    format!("echo synthetic-wal-{i}")
                ],
            )
            .expect("concurrent writer insert must not hit SQLITE_BUSY");
        }
        writer_done.store(true, Ordering::Release);
    });

    let ro = ReadOnlyAtuinReader::open(&db_path).expect("open readonly reader");
    let mut query_runs = 0_usize;
    while !done.load(Ordering::Acquire) || query_runs < 10 {
        let rows = ro
            .query(&QueryFilter {
                limit: 50,
                ..QueryFilter::default()
            })
            .expect("readonly WAL query must succeed concurrently");
        assert!(rows.len() >= 2);
        query_runs += 1;
        if query_runs > 100 {
            break;
        }
    }

    writer.join().expect("writer thread join");
    let final_rows = ro
        .query(&QueryFilter {
            sessions: Some(vec!["sess-wal".to_owned()]),
            limit: 100,
            ..QueryFilter::default()
        })
        .expect("final readonly query");
    assert_eq!(final_rows.len(), 40);
}

#[tokio::test]
async fn embedded_reader_leaves_delete_mode_readonly_db_byte_identical_with_no_sidecars() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempdir().expect("tempdir");
    let seed_path = dir.path().join("seed.db");
    let seed = create_synthetic_exact_db(&seed_path).await;
    drop(seed);

    // Checkpoint seed DB and copy to an isolated directory so no background
    // pool connection from `Sqlite::new` can hold a lock on the test DB.
    {
        let conn = Connection::open(&seed_path).expect("open seed rw");
        conn.busy_timeout(Duration::from_secs(5))
            .expect("busy timeout");
        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
            .expect("checkpoint seed");
    }

    let locked_dir = dir.path().join("readonly-dir");
    std::fs::create_dir(&locked_dir).expect("create dir");
    let db_path = locked_dir.join("history.db");
    std::fs::copy(&seed_path, &db_path).expect("copy checkpointed db");

    // Switch isolated copy to journal_mode=DELETE and ensure zero sidecars exist.
    {
        let conn = Connection::open(&db_path).expect("open rw to set delete journal mode");
        conn.busy_timeout(Duration::from_secs(5))
            .expect("busy timeout");
        conn.execute_batch("PRAGMA journal_mode = DELETE;")
            .expect("switch to DELETE journal mode");
    }
    for suffix in ["-wal", "-shm", "-journal"] {
        let sidecar = db_path.with_file_name(format!("history.db{suffix}"));
        if sidecar.exists() {
            std::fs::remove_file(&sidecar).expect("remove sidecar");
        }
    }

    let before_bytes = std::fs::read(&db_path).expect("read db before");

    // Lock down permissions: 0400 file, 0500 dir.
    std::fs::set_permissions(&db_path, std::fs::Permissions::from_mode(0o400))
        .expect("chmod 0400 db");
    std::fs::set_permissions(&locked_dir, std::fs::Permissions::from_mode(0o500))
        .expect("chmod 0500 dir");

    let open_res = EmbeddedAtuinReader::open(&db_path, Duration::from_secs(5)).await;
    let search_res = match &open_res {
        Ok(reader) => {
            let ctx = Context {
                session: "sess-0001".to_owned(),
                cwd: "/tmp/synthetic-workspace".to_owned(),
                cmd_origin: Default::default(),
                host_id: "synthetic-host".to_owned(),
                vcs_root: None,
            };
            Some(
                reader
                    .search(
                        DbSearchMode::Prefix,
                        FilterMode::Global,
                        &ctx,
                        "cargo",
                        OptFilters::default(),
                    )
                    .await,
            )
        }
        Err(_) => None,
    };
    drop(open_res);

    // Restore permissions so tempdir cleanup always succeeds even on assertion failure.
    let _ = std::fs::set_permissions(&locked_dir, std::fs::Permissions::from_mode(0o700));
    let _ = std::fs::set_permissions(&db_path, std::fs::Permissions::from_mode(0o600));

    let rows = search_res
        .expect("EmbeddedAtuinReader::open must succeed on 0400/0500 DELETE-mode DB")
        .expect("EmbeddedAtuinReader::search must succeed on 0400/0500 DELETE-mode DB");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].command, "cargo test --workspace");

    let after_bytes = std::fs::read(&db_path).expect("read db after");
    assert_eq!(
        before_bytes, after_bytes,
        "EmbeddedAtuinReader must leave history.db byte-for-byte identical"
    );
    for suffix in ["-wal", "-shm", "-journal"] {
        let sidecar = db_path.with_file_name(format!("history.db{suffix}"));
        assert!(
            !sidecar.exists(),
            "EmbeddedAtuinReader must not create sidecar {suffix}"
        );
    }
}

#[tokio::test]
async fn embedded_reader_search_emits_zero_secret_logs_under_trace() {
    use std::io;
    use std::sync::Mutex;
    use tracing_subscriber::fmt::MakeWriter;

    #[derive(Clone, Default)]
    struct Buf(Arc<Mutex<Vec<u8>>>);
    struct W(Arc<Mutex<Vec<u8>>>);
    impl io::Write for W {
        fn write(&mut self, b: &[u8]) -> io::Result<usize> {
            self.0.lock().expect("lock").extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    impl<'a> MakeWriter<'a> for Buf {
        type Writer = W;
        fn make_writer(&'a self) -> Self::Writer {
            W(Arc::clone(&self.0))
        }
    }

    let dir = tempdir().expect("tempdir");
    let db_path = dir.path().join("history.db");
    let synthetic_secret = "OURIO_SYNTHETIC_EMBEDDED_SECRET_991122";
    {
        let db = create_synthetic_exact_db(&db_path).await;
        let mut h: History = History::capture()
            .timestamp(jiff::Timestamp::now())
            .command(format!("export TOKEN={synthetic_secret}"))
            .cwd("/tmp/synthetic-workspace")
            .build()
            .into();
        h.session = "sess-secret".to_owned();
        db.save(&h).await.expect("save secret");
    }

    let buf = Buf::default();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_ansi(false)
        .with_writer(buf.clone())
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);

    let reader = EmbeddedAtuinReader::open(&db_path, Duration::from_secs(5))
        .await
        .expect("open embedded reader");
    let ctx = Context {
        session: "sess-secret".to_owned(),
        cwd: "/tmp/synthetic-workspace".to_owned(),
        cmd_origin: Default::default(),
        host_id: "synthetic-host".to_owned(),
        vcs_root: None,
    };
    let rows = reader
        .search(
            DbSearchMode::FullText,
            FilterMode::Global,
            &ctx,
            synthetic_secret,
            OptFilters::default(),
        )
        .await
        .expect("embedded search");
    assert_eq!(rows.len(), 1);

    let logs = String::from_utf8(buf.0.lock().expect("lock").clone()).expect("utf8");
    assert!(
        !logs.contains(synthetic_secret),
        "TRACE logs from EmbeddedAtuinReader::search leaked synthetic secret:\n{logs}"
    );
}

#[tokio::test]
async fn schema_and_readers_reject_parent_dir_and_symlinks() {
    use std::os::unix::fs::symlink;

    let dir = tempdir().expect("tempdir");
    let real_dir = dir.path().join("real");
    std::fs::create_dir(&real_dir).expect("create real dir");
    let real_db = real_dir.join("history.db");
    let seed = create_synthetic_exact_db(&real_db).await;
    drop(seed);

    // 1. ParentDir (`..`)
    let parent_dir_path = real_dir.join("..").join("real").join("history.db");
    assert!(
        inspect_history_db(&parent_dir_path).is_err(),
        "must reject '..' path"
    );

    // 2. Leaf symlink
    let leaf_link = dir.path().join("leaf-link.db");
    symlink(&real_db, &leaf_link).expect("create leaf symlink");
    assert!(
        inspect_history_db(&leaf_link).is_err(),
        "must reject leaf symlink"
    );
    assert!(ReadOnlyAtuinReader::open(&leaf_link).is_err());
    assert!(
        EmbeddedAtuinReader::open(&leaf_link, Duration::from_secs(2))
            .await
            .is_err()
    );

    // 3. Dangling symlink
    let dangling_link = dir.path().join("dangling.db");
    symlink(dir.path().join("does-not-exist.db"), &dangling_link).expect("dangling symlink");
    assert!(
        inspect_history_db(&dangling_link).is_err(),
        "must reject dangling symlink"
    );

    // 4. Symlinked parent directory
    let linked_dir = dir.path().join("linked-dir");
    symlink(&real_dir, &linked_dir).expect("symlink parent dir");
    let via_linked_dir = linked_dir.join("history.db");
    assert!(
        inspect_history_db(&via_linked_dir).is_err(),
        "must reject symlinked parent dir"
    );

    // 5. Symlinked -wal and -shm sidecars
    let decoy = dir.path().join("decoy");
    std::fs::write(&decoy, b"decoy").expect("write decoy");
    for suffix in ["-wal", "-shm"] {
        let sidecar = real_dir.join(format!("history.db{suffix}"));
        if sidecar.exists() {
            std::fs::remove_file(&sidecar).expect("remove existing sidecar");
        }
        symlink(&decoy, &sidecar).expect("symlink sidecar");
        assert!(
            inspect_history_db(&real_db).is_err(),
            "must reject symlinked {suffix} sidecar"
        );
        std::fs::remove_file(&sidecar).expect("cleanup symlink sidecar");
    }
}

#[tokio::test]
async fn readonly_reader_handles_over_1100_sessions_without_sqlite_variable_limit() {
    let dir = tempdir().expect("tempdir");
    let db_path = dir.path().join("history.db");
    let seed = create_synthetic_exact_db(&db_path).await;
    drop(seed);

    let mut sessions: Vec<String> = (0..1_150).map(|i| format!("sess-many-{i:04}")).collect();
    sessions.push("sess-0001".to_owned());
    sessions.push("sess-0002".to_owned());

    let reader = ReadOnlyAtuinReader::open(&db_path).expect("open readonly reader");
    let rows = reader
        .query(&QueryFilter {
            sessions: Some(sessions),
            limit: 50,
            ..QueryFilter::default()
        })
        .expect("query with >1100 sessions must not exceed SQLite variable limit");
    assert_eq!(rows.len(), 2);

    // Explicitly empty Some(vec![]) must return 0 rows.
    let empty_rows = reader
        .query(&QueryFilter {
            sessions: Some(Vec::new()),
            limit: 50,
            ..QueryFilter::default()
        })
        .expect("empty sessions filter must succeed");
    assert!(empty_rows.is_empty());
}

#[tokio::test]
async fn tampered_migration_checksum_fails_closed() {
    let dir = tempdir().expect("tempdir");
    let db_path = dir.path().join("history.db");
    let seed = create_synthetic_exact_db(&db_path).await;
    drop(seed);

    let target_version = EXPECTED_MIGRATIONS[0];
    {
        let conn = Connection::open(&db_path).expect("open rw");
        conn.busy_timeout(Duration::from_secs(5))
            .expect("busy timeout");
        conn.execute(
            "UPDATE _sqlx_migrations SET checksum = X'00010203' WHERE version = ?1",
            [target_version],
        )
        .expect("corrupt checksum");
    }

    let report = inspect_history_db(&db_path).expect("inspect corrupted checksum");
    assert_eq!(
        report.status,
        SchemaStatus::ChecksumMismatch {
            mismatched_versions: vec![target_version],
        }
    );
    assert!(matches!(
        ReadOnlyAtuinReader::open(&db_path),
        Err(AtuinError::SchemaSkew(_))
    ));
    assert!(matches!(
        EmbeddedAtuinReader::open(&db_path, Duration::from_secs(2)).await,
        Err(AtuinError::SchemaSkew(_))
    ));
}

#[tokio::test]
async fn embedded_reader_blocks_percent_encoded_symlink_and_traversal_bypass_attempts() {
    use std::os::unix::fs::symlink;

    let dir = tempdir().expect("tempdir");
    let plain_seed = dir.path().join("plain-seed.db");
    {
        let seed = create_synthetic_exact_db(&plain_seed).await;
        drop(seed);
        let conn = Connection::open(&plain_seed).expect("open plain seed");
        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
            .expect("checkpoint plain seed");
    }

    let target_dir = dir.path().join("secret-target");
    std::fs::create_dir(&target_dir).expect("create target dir");
    let target_db = target_dir.join("target.db");
    {
        let db = create_synthetic_exact_db(&target_db).await;
        let mut h: History = History::capture()
            .timestamp(jiff::Timestamp::now())
            .command("echo SYMLINK_TARGET_SECRET_ROW")
            .cwd("/tmp/secret")
            .build()
            .into();
        h.session = "sess-target".to_owned();
        db.save(&h).await.expect("save target row");
        drop(db);
        let conn = Connection::open(&target_db).expect("open target");
        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
            .expect("checkpoint target");
    }

    // 1. `%73ymlink.db` decoy-vs-symlink bypass:
    //    `symlink.db` points to `target.db` (3 rows including SYMLINK_TARGET_SECRET_ROW).
    //    `%73ymlink.db` is a regular file decoy (2 rows).
    //    Before B2 fix, `SqliteConnectOptions::from_str` percent-decoded `%73` -> `s`
    //    and opened `symlink.db` instead of literal `%73ymlink.db`.
    let symlink_path = dir.path().join("symlink.db");
    symlink(&target_db, &symlink_path).expect("create symlink.db");
    let decoy_path = dir.path().join("%73ymlink.db");
    std::fs::copy(&plain_seed, &decoy_path).expect("copy decoy");

    let embedded = EmbeddedAtuinReader::open(&decoy_path, Duration::from_secs(5))
        .await
        .expect("literal %73ymlink.db regular file must open cleanly without following symlink.db");
    assert_eq!(
        embedded.history_count(false).await.expect("count"),
        2,
        "must read literal %73ymlink.db (2 rows), never symlink.db (3 rows)"
    );

    // When `%73ymlink.db` does NOT exist, it must fail closed rather than opening `symlink.db`.
    std::fs::remove_file(&decoy_path).expect("remove decoy");
    assert!(
        EmbeddedAtuinReader::open(&decoy_path, Duration::from_secs(2))
            .await
            .is_err(),
        "missing %73ymlink.db must fail closed and never resolve symlink.db"
    );

    // 2. `%2f..%2f` traversal decoy bypass:
    //    `sub/x%2f..%2f..%2fsecret-target%2ftarget.db` is a regular file decoy (2 rows)
    //    inside `sub/`. Without percent-encoding, `%2f..%2f` decodes to `/../` and escapes.
    let sub_dir = dir.path().join("sub");
    std::fs::create_dir(&sub_dir).expect("create sub dir");
    let traversal_decoy = sub_dir.join("x%2f..%2f..%2fsecret-target%2ftarget.db");
    std::fs::copy(&plain_seed, &traversal_decoy).expect("copy traversal decoy");
    let embedded2 = EmbeddedAtuinReader::open(&traversal_decoy, Duration::from_secs(5))
        .await
        .expect("literal %2f filename must open itself without decoding traversal");
    assert_eq!(
        embedded2.history_count(false).await.expect("count"),
        2,
        "must read literal decoy (2 rows), never escaped target.db (3 rows)"
    );

    // 3. Relative `sqlite:` / `file:` scheme-prefixed tricks must fail closed with UnsafePath.
    for trick in ["sqlite:history.db", "file:history.db", ":memory:"] {
        let err = EmbeddedAtuinReader::open(Path::new(trick), Duration::from_secs(2))
            .await
            .err()
            .expect("URI scheme trick must be rejected");
        assert!(
            matches!(err, AtuinError::UnsafePath { .. }),
            "expected UnsafePath for {trick}, got: {err:?}"
        );
    }
}

#[tokio::test]
async fn embedded_reader_opens_literal_percent_and_question_mark_directory_matching_readonly() {
    let dir = tempdir().expect("tempdir");
    let plain_seed = dir.path().join("plain-seed.db");
    {
        let seed = create_synthetic_exact_db(&plain_seed).await;
        drop(seed);
        let conn = Connection::open(&plain_seed).expect("open plain seed");
        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
            .expect("checkpoint plain seed");
    }

    let special_dir = dir.path().join("literal %20 dir?q=1#frag");
    std::fs::create_dir(&special_dir).expect("create special dir");
    let db_path = special_dir.join("history.db");
    std::fs::copy(&plain_seed, &db_path).expect("copy into special dir");

    let ro = ReadOnlyAtuinReader::open(&db_path).expect("readonly open on %20/?/# dir");
    let ro_rows = ro
        .query(&QueryFilter {
            limit: 10,
            ..QueryFilter::default()
        })
        .expect("readonly query");
    assert_eq!(ro_rows.len(), 2);

    let embedded = EmbeddedAtuinReader::open(&db_path, Duration::from_secs(5))
        .await
        .expect("embedded reader must open literal %20/?/# dir cleanly");
    assert_eq!(
        embedded.history_count(false).await.expect("embedded count"),
        i64::try_from(ro_rows.len()).expect("len fits i64")
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn embedded_reader_multithread_pool_drain_emits_zero_sqlx_query_logs() {
    use std::io;
    use std::sync::Mutex;
    use tracing_subscriber::fmt::MakeWriter;

    #[derive(Clone, Default)]
    struct Buf(Arc<Mutex<Vec<u8>>>);
    struct W(Arc<Mutex<Vec<u8>>>);
    impl io::Write for W {
        fn write(&mut self, b: &[u8]) -> io::Result<usize> {
            self.0.lock().expect("lock").extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    impl<'a> MakeWriter<'a> for Buf {
        type Writer = W;
        fn make_writer(&'a self) -> Self::Writer {
            W(Arc::clone(&self.0))
        }
    }

    let dir = tempdir().expect("tempdir");
    let db_path = dir.path().join("history.db");
    let synthetic_secret = "OURIO_MT_POOL_DRAIN_SECRET_778899";
    {
        let db = create_synthetic_exact_db(&db_path).await;
        let mut h: History = History::capture()
            .timestamp(jiff::Timestamp::now())
            .command(format!("export SECRET={synthetic_secret}"))
            .cwd("/tmp/synthetic-workspace")
            .build()
            .into();
        h.session = "sess-mt".to_owned();
        db.save(&h).await.expect("save secret");
    }

    let buf = Buf::default();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_ansi(false)
        .with_writer(buf.clone())
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);

    for _ in 0..8 {
        let reader = EmbeddedAtuinReader::open(&db_path, Duration::from_secs(5))
            .await
            .expect("open embedded reader on multi-thread runtime");
        // Clear any pre-hardening logs emitted during eager `common.info()` probe
        // so we strictly assert zero SQLx query logs after `open()` returns.
        buf.0.lock().expect("lock").clear();

        let ctx = Context {
            session: "sess-mt".to_owned(),
            cwd: "/tmp/synthetic-workspace".to_owned(),
            cmd_origin: Default::default(),
            host_id: "synthetic-host".to_owned(),
            vcs_root: None,
        };
        let rows = reader
            .search(
                DbSearchMode::FullText,
                FilterMode::Global,
                &ctx,
                synthetic_secret,
                OptFilters::default(),
            )
            .await
            .expect("search on multi-thread runtime");
        assert_eq!(rows.len(), 1);
        let count = reader.history_count(false).await.expect("count");
        assert_eq!(count, 3);

        let logs = String::from_utf8(buf.0.lock().expect("lock").clone()).expect("utf8");
        assert!(
            !logs.contains(synthetic_secret),
            "multi-thread TRACE logs leaked synthetic secret:\n{logs}"
        );
        assert!(
            !logs.contains("sqlx::query"),
            "multi-thread TRACE logs emitted sqlx::query statement log:\n{logs}"
        );
    }
}
