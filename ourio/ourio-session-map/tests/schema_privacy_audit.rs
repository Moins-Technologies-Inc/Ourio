//! Automated DB schema, privacy, permission, and path-hardening audit tests.

use ourio_session_map::{BindingInput, SessionMapError, SessionMapStore};
use std::ffi::OsStr;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;

const UUID_SAMPLE: &str = "0190a1b2-aaaa-7000-8000-000000000001";

const FORBIDDEN_COLUMN_TOKENS: &[&str] = &[
    "command",
    "cmd",
    "output",
    "stdout",
    "stderr",
    "scrollback",
    "secret",
    "token",
    "password",
    "passwd",
    "env",
    "payload",
    "cwd_contents",
];

#[test]
fn schema_has_zero_forbidden_columns_and_enforces_wal_pragmas() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("state").join("session-map.db");
    let mut store = SessionMapStore::open(&db_path).expect("open store");

    // Write a binding to ensure WAL sidecar files are created.
    store
        .record_binding(&BindingInput {
            atuin_session_id: UUID_SAMPLE.to_owned(),
            ourio_window_id: "win-1".to_owned(),
            ourio_workspace_id: "ws-1".to_owned(),
            zellij_session: "zj-1".to_owned(),
            zellij_tab_id: "tab-1".to_owned(),
            zellij_pane_id: "pane-1".to_owned(),
            created_at_ms: 1_000,
            last_seen_at_ms: 1_000,
        })
        .expect("record binding");

    let columns = store
        .inspect_schema_columns()
        .expect("inspect_schema_columns");
    assert!(!columns.is_empty(), "schema must contain metadata tables");

    let mut tables: Vec<&str> = columns.iter().map(|c| c.table_name.as_str()).collect();
    tables.sort_unstable();
    tables.dedup();
    assert_eq!(
        tables,
        vec!["resurrection_links", "schema_meta", "session_bindings"]
    );

    for col in &columns {
        let lower = col.column_name.to_ascii_lowercase();
        for forbidden in FORBIDDEN_COLUMN_TOKENS {
            assert!(
                !lower.contains(forbidden),
                "forbidden privacy column detected: {}.{} (matched '{forbidden}')",
                col.table_name,
                col.column_name
            );
        }
    }

    // Verify parent dir 0700 and DB + sidecar files 0600.
    let parent_mode = fs::symlink_metadata(db_path.parent().expect("parent"))
        .expect("parent meta")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(parent_mode, 0o700, "parent directory must be 0700");

    let db_mode = fs::symlink_metadata(&db_path)
        .expect("db meta")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(db_mode, 0o600, "database file must be 0600");

    for suffix in ["-wal", "-shm"] {
        let mut raw = db_path.as_os_str().to_os_string();
        raw.push(suffix);
        let sidecar = std::path::PathBuf::from(raw);
        if let Ok(meta) = fs::symlink_metadata(&sidecar) {
            let mode = meta.permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "sidecar {suffix} must be 0600");
        }
    }

    // Verify all 4 required SQLite PRAGMAs.
    assert_eq!(store.journal_mode().expect("journal_mode"), "wal");
    assert!(store.foreign_keys_enabled().expect("foreign_keys"));
    assert!(store.secure_delete_enabled().expect("secure_delete"));
    assert_eq!(store.busy_timeout_ms().expect("busy_timeout_ms"), 5_000);
}

#[test]
fn rejects_relative_traversal_nul_and_symlink_paths() {
    // Relative path
    assert!(matches!(
        SessionMapStore::open(Path::new("relative/session-map.db")),
        Err(SessionMapError::UnsafePath { .. })
    ));

    // Parent traversal
    let dir = tempfile::tempdir().expect("tempdir");
    let traversal = dir.path().join("a").join("..").join("session-map.db");
    assert!(matches!(
        SessionMapStore::open(&traversal),
        Err(SessionMapError::UnsafePath { .. })
    ));

    // Embedded NUL byte
    let nul_os = OsStr::from_bytes(b"/srv/ourio/session\0map.db");
    assert!(matches!(
        SessionMapStore::open(Path::new(nul_os)),
        Err(SessionMapError::UnsafePath { .. })
    ));

    // Symlinked ancestor directory
    let real_dir = dir.path().join("real");
    fs::create_dir(&real_dir).expect("create real_dir");
    let sym_dir = dir.path().join("sym_dir");
    symlink(&real_dir, &sym_dir).expect("symlink dir");
    assert!(matches!(
        SessionMapStore::open(&sym_dir.join("session-map.db")),
        Err(SessionMapError::UnsafePath { .. })
    ));

    // Symlinked target DB file (including dangling symlink)
    let sym_db = dir.path().join("dangling.db");
    symlink(dir.path().join("nonexistent.db"), &sym_db).expect("dangling symlink");
    assert!(matches!(
        SessionMapStore::open(&sym_db),
        Err(SessionMapError::UnsafePath { .. })
    ));

    // Symlinked -wal sidecar
    let clean_db = dir.path().join("clean.db");
    let mut wal_raw = clean_db.as_os_str().to_os_string();
    wal_raw.push("-wal");
    symlink(dir.path().join("elsewhere.wal"), Path::new(&wal_raw)).expect("symlink wal");
    assert!(matches!(
        SessionMapStore::open(&clean_db),
        Err(SessionMapError::UnsafePath { .. })
    ));

    // Raw '.' segment
    let dot_segment = dir.path().join(".").join("session-map.db");
    assert!(matches!(
        SessionMapStore::open(&dot_segment),
        Err(SessionMapError::UnsafePath { .. })
    ));

    // Trailing slash
    let trailing_slash = format!("{}/session-map.db/", dir.path().display());
    assert!(matches!(
        SessionMapStore::open(Path::new(&trailing_slash)),
        Err(SessionMapError::UnsafePath { .. })
    ));

    // Root parent '/'
    assert!(matches!(
        SessionMapStore::open(Path::new("/session-map.db")),
        Err(SessionMapError::UnsafePath { .. })
    ));
}

#[test]
fn tightens_existing_sidecar_permissions_before_open() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("state").join("session-map.db");
    fs::create_dir_all(db_path.parent().expect("parent")).expect("mkdir");

    for suffix in ["-wal", "-shm", "-journal"] {
        let mut raw = db_path.as_os_str().to_os_string();
        raw.push(suffix);
        let sidecar = std::path::PathBuf::from(raw);
        fs::write(&sidecar, b"").expect("create sidecar");
        fs::set_permissions(&sidecar, fs::Permissions::from_mode(0o644)).expect("chmod 0644");
    }

    let _store = SessionMapStore::open(&db_path).expect("open store");

    for suffix in ["-wal", "-shm", "-journal"] {
        let mut raw = db_path.as_os_str().to_os_string();
        raw.push(suffix);
        let sidecar = std::path::PathBuf::from(raw);
        if let Ok(meta) = fs::symlink_metadata(&sidecar) {
            let mode = meta.permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "sidecar {suffix} must be tightened to 0600");
        }
    }
}

#[test]
fn concurrent_open_and_record_binding_across_connections() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("concurrent").join("session-map.db");
    let thread_count = 8usize;
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(thread_count));

    let mut handles = Vec::with_capacity(thread_count);
    for idx in 0..thread_count {
        let path = db_path.clone();
        let bar = std::sync::Arc::clone(&barrier);
        handles.push(std::thread::spawn(move || {
            bar.wait();
            let mut store = SessionMapStore::open(&path).expect("concurrent open");
            let uuid = format!("0190a1b2-cc{:02x}-7000-8000-0000000000{:02x}", idx, idx);
            store
                .record_binding(&BindingInput {
                    atuin_session_id: uuid,
                    ourio_window_id: "win-concurrent".to_owned(),
                    ourio_workspace_id: "ws-concurrent".to_owned(),
                    zellij_session: format!("zj-{idx}"),
                    zellij_tab_id: "tab-1".to_owned(),
                    zellij_pane_id: "pane-1".to_owned(),
                    created_at_ms: 1_000 + i64::try_from(idx).expect("idx"),
                    last_seen_at_ms: 1_000 + i64::try_from(idx).expect("idx"),
                })
                .expect("concurrent record_binding");
        }));
    }

    for handle in handles {
        handle.join().expect("thread join");
    }

    let store = SessionMapStore::open(&db_path).expect("verify open");
    let sessions = store
        .sessions_for_window("win-concurrent")
        .expect("sessions_for_window");
    assert_eq!(sessions.len(), thread_count);
}
