//! Read-only Atuin SQLite schema-version skew guard (OD-3 Option C).
//!
//! Inspects `_sqlx_migrations` (versions and SHA-384 checksums) and the `history`
//! table strictly read-only (`SQLITE_OPEN_READ_ONLY`, `PRAGMA query_only = ON`)
//! after validating path and sidecar symlink safety.
//!
//! # Example
//!
//! ```rust
//! use std::path::Path;
//! use ourio_atuin::schema::{SchemaStatus, inspect_history_db};
//!
//! let report = inspect_history_db(Path::new("/nonexistent/ourio-atuin-example.db"))?;
//! assert_eq!(report.status, SchemaStatus::MissingDatabase);
//! assert!(!report.is_exact_match());
//! # Ok::<(), ourio_atuin::AtuinError>(())
//! ```

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::Duration;

use rusqlite::{Connection, OpenFlags};

use crate::error::AtuinError;
use crate::fs_atomic::validate_readonly_db_path;

/// Exact `atuin-client` crate version embedded in this build.
pub const EMBEDDED_ATUIN_VERSION: &str = "18.25.1";

/// Exact SQLx migration versions expected by `atuin-client` `18.25.1`.
pub const EXPECTED_MIGRATIONS: &[i64] = &[
    20210422143411,
    20220505083406,
    20220806155627,
    20230315220114,
    20230319185725,
    20260224000100,
    20260709214605,
    20260723000000,
    20260723000001,
    20260723000002,
    20260723000003,
    20260818000000,
];

/// Exact SHA-384 checksums for each migration in `atuin-client` `18.25.1`.
const EXPECTED_MIGRATION_CHECKSUMS: &[(i64, [u8; 48])] = &[
    (
        20210422143411,
        [
            0xde, 0x04, 0x6d, 0x5b, 0xca, 0x11, 0x54, 0x9e, 0xb2, 0x99, 0x1f, 0x94, 0x67, 0xf0,
            0x6b, 0x58, 0x2d, 0x30, 0x29, 0xc5, 0x4b, 0xea, 0x15, 0x1d, 0xfa, 0xaf, 0x7a, 0x65,
            0xf5, 0x5a, 0x8c, 0x78, 0x63, 0x0f, 0x3b, 0x89, 0x99, 0x2d, 0x3c, 0xa3, 0x0d, 0x14,
            0x7b, 0x0f, 0x42, 0x90, 0x29, 0x4d,
        ],
    ),
    (
        20220505083406,
        [
            0x55, 0x4f, 0x5d, 0xb8, 0x26, 0x78, 0x14, 0x96, 0x48, 0x68, 0x9c, 0xcd, 0xca, 0xea,
            0xd3, 0xfa, 0x6f, 0x7c, 0x8a, 0xec, 0x82, 0x2e, 0x8e, 0x4b, 0xab, 0x1d, 0x08, 0x03,
            0x09, 0xc5, 0xa1, 0xa2, 0x2f, 0x0a, 0x04, 0xd2, 0xb0, 0xcc, 0x1c, 0xc5, 0x2b, 0xb1,
            0xa5, 0x9d, 0x1b, 0x50, 0x14, 0xec,
        ],
    ),
    (
        20220806155627,
        [
            0xf0, 0xc7, 0x41, 0xa0, 0x33, 0xa0, 0x36, 0xe5, 0x41, 0xb1, 0xf4, 0xd2, 0x73, 0x24,
            0x8f, 0x1a, 0x34, 0x1f, 0x09, 0x6b, 0xa3, 0x69, 0xcf, 0x5d, 0x28, 0xfe, 0x5f, 0x12,
            0xcd, 0x9c, 0xbc, 0xd8, 0x96, 0x7d, 0x5b, 0x6f, 0x31, 0x2b, 0x94, 0x2f, 0xe4, 0xc2,
            0x06, 0xbd, 0x33, 0x24, 0x29, 0xec,
        ],
    ),
    (
        20230315220114,
        [
            0xc6, 0x87, 0x1d, 0xaf, 0x29, 0xc4, 0xa4, 0x7c, 0x3c, 0x43, 0x95, 0x2b, 0xba, 0x53,
            0xa0, 0xc1, 0x71, 0x8c, 0xb9, 0xb1, 0x91, 0x91, 0x85, 0x93, 0x29, 0x48, 0xe0, 0x4f,
            0x60, 0x5d, 0xb1, 0xd1, 0x74, 0x60, 0x79, 0x98, 0x91, 0x73, 0xf2, 0x6b, 0x73, 0x20,
            0x70, 0x71, 0x3c, 0x54, 0x68, 0xf1,
        ],
    ),
    (
        20230319185725,
        [
            0x5c, 0xf1, 0xd5, 0x43, 0x50, 0xc7, 0x31, 0xc5, 0x76, 0x5a, 0xf8, 0x25, 0x0e, 0x1b,
            0x5f, 0x16, 0xdc, 0x10, 0x56, 0x37, 0xa9, 0x51, 0xdb, 0xd7, 0xef, 0xfd, 0x5c, 0x23,
            0xd3, 0x69, 0x5e, 0x8c, 0x3d, 0x94, 0x42, 0xfa, 0x43, 0x75, 0x23, 0x47, 0x84, 0xd7,
            0xd3, 0xd8, 0xc7, 0x68, 0x9d, 0x93,
        ],
    ),
    (
        20260224000100,
        [
            0x6a, 0xf5, 0x18, 0xb6, 0xec, 0xe5, 0xb9, 0x8f, 0xd5, 0xc9, 0x02, 0x69, 0xdc, 0xac,
            0x37, 0x9d, 0xfa, 0x67, 0xe7, 0x03, 0xb9, 0xd4, 0xc9, 0xa7, 0x8c, 0x4f, 0x8e, 0x35,
            0xb4, 0x01, 0xa7, 0xe3, 0x54, 0x74, 0x28, 0x2c, 0xb1, 0x5c, 0x46, 0xcd, 0x11, 0x5d,
            0x39, 0x26, 0x23, 0x6e, 0xea, 0xb4,
        ],
    ),
    (
        20260709214605,
        [
            0x53, 0x76, 0xbb, 0x3d, 0xdc, 0x6a, 0x99, 0x56, 0x65, 0x2b, 0xff, 0x2b, 0x98, 0x07,
            0xb6, 0x4a, 0x83, 0x21, 0x9a, 0x42, 0x01, 0xd1, 0xf1, 0xe7, 0xde, 0x9f, 0x77, 0x60,
            0xf2, 0x50, 0x7f, 0x19, 0x18, 0x56, 0xae, 0x5f, 0x54, 0x9a, 0x76, 0x13, 0x25, 0x3d,
            0x12, 0x84, 0xc9, 0xa1, 0xb9, 0x88,
        ],
    ),
    (
        20260723000000,
        [
            0x6b, 0xc4, 0x34, 0x45, 0xbd, 0xe5, 0xd1, 0x0e, 0x5f, 0xc6, 0x7c, 0xd6, 0x55, 0x82,
            0x90, 0x92, 0x52, 0xe7, 0x7a, 0xec, 0xb8, 0x24, 0x75, 0x2b, 0x6e, 0x56, 0x24, 0x4f,
            0x9c, 0x98, 0xf8, 0xca, 0x6e, 0xd0, 0xf4, 0x0e, 0x0e, 0xb2, 0xaf, 0xcd, 0x46, 0x0f,
            0x3e, 0xab, 0x5b, 0x3f, 0x08, 0xcc,
        ],
    ),
    (
        20260723000001,
        [
            0x55, 0x02, 0x67, 0x9a, 0x72, 0x3d, 0xed, 0x41, 0xb3, 0x18, 0x95, 0x6c, 0xb1, 0xea,
            0x77, 0x07, 0x59, 0x42, 0x2b, 0xe8, 0x5b, 0x6e, 0x70, 0xd8, 0x7a, 0x0e, 0x55, 0x16,
            0x83, 0x43, 0x5d, 0xca, 0xa4, 0xe3, 0x30, 0xfd, 0xca, 0xed, 0x52, 0xe8, 0x44, 0x2e,
            0x31, 0xae, 0x50, 0x5a, 0xdb, 0xab,
        ],
    ),
    (
        20260723000002,
        [
            0xe3, 0x71, 0xc1, 0x94, 0xb8, 0xf4, 0xcd, 0x51, 0x36, 0xc0, 0xb2, 0xd3, 0xb3, 0xe2,
            0xf1, 0x5e, 0xc5, 0x1e, 0xa2, 0xfc, 0x81, 0x71, 0x27, 0x02, 0x7a, 0xab, 0x01, 0xba,
            0x74, 0xb7, 0xce, 0xd6, 0xc9, 0xbe, 0x50, 0xda, 0xb3, 0x6f, 0xda, 0xcb, 0xa0, 0x8a,
            0xd9, 0xa6, 0xcc, 0x77, 0x90, 0x9a,
        ],
    ),
    (
        20260723000003,
        [
            0xc5, 0xc7, 0x0a, 0xc4, 0x4a, 0x0a, 0xb9, 0x42, 0xf4, 0xea, 0x0a, 0xe2, 0x3a, 0x6a,
            0x99, 0x83, 0x05, 0x93, 0x69, 0x51, 0xf1, 0x78, 0xcb, 0x24, 0x84, 0x67, 0xe7, 0x22,
            0xad, 0x73, 0x5c, 0xb7, 0x84, 0x6b, 0x89, 0xf5, 0x15, 0x7e, 0x25, 0x4a, 0x54, 0x6f,
            0x80, 0xe0, 0x16, 0xfb, 0x7a, 0x65,
        ],
    ),
    (
        20260818000000,
        [
            0x68, 0x94, 0xb1, 0xfd, 0x1e, 0x7f, 0x1a, 0x79, 0x22, 0xbe, 0x6f, 0x93, 0xd2, 0xb5,
            0xdf, 0x3b, 0x4e, 0xe0, 0x22, 0xba, 0x46, 0x7a, 0xb0, 0xaf, 0x40, 0x92, 0x94, 0xf1,
            0x9b, 0x64, 0xea, 0xeb, 0x63, 0x23, 0x4c, 0xb9, 0xc7, 0xbc, 0x22, 0x88, 0x77, 0x33,
            0x11, 0x21, 0xf4, 0xf0, 0x58, 0x96,
        ],
    ),
];

const REQUIRED_HISTORY_COLUMNS: &[&str] = &[
    "id",
    "timestamp",
    "duration",
    "exit",
    "command",
    "cwd",
    "session",
    "hostname",
    "author",
    "intent",
    "deleted_at",
    "shell",
    "author_kind",
];

/// Classification of an inspected Atuin `history.db` schema relative to
/// [`EMBEDDED_ATUIN_VERSION`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SchemaStatus {
    /// Applied migrations, checksums, and `history` table columns match the embedded client exactly.
    ExactMatch,
    /// The database file does not exist on disk.
    MissingDatabase,
    /// The `_sqlx_migrations` or `history` table is absent.
    MissingSchemaTable,
    /// The database is older than the embedded client (missing migrations).
    OlderSystemDb {
        /// Migration versions expected by the embedded client but absent on disk.
        missing_versions: Vec<i64>,
    },
    /// The database is newer than the embedded client (unknown migrations present).
    NewerSystemDb {
        /// Migration versions present on disk but unknown to the embedded client.
        unknown_versions: Vec<i64>,
    },
    /// One or more migrations in `_sqlx_migrations` have `success != 1`.
    IncompleteMigration {
        /// Migration versions recorded with `success != 1`.
        failed_versions: Vec<i64>,
    },
    /// One or more applied migrations have a checksum different from `atuin-client` `18.25.1`.
    ChecksumMismatch {
        /// Migration versions whose stored SHA-384 checksum diverged.
        mismatched_versions: Vec<i64>,
    },
    /// Required columns are missing from the `history` table.
    MissingColumns {
        /// Column names missing from `history`.
        missing: Vec<String>,
    },
}

/// Diagnostic report produced by [`inspect_history_db`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchemaReport {
    /// Overall schema compatibility classification.
    pub status: SchemaStatus,
    /// Migration versions found in `_sqlx_migrations` (empty if absent).
    pub applied_versions: Vec<i64>,
    /// Embedded `atuin-client` version this guard targets.
    pub expected_version: &'static str,
}

impl SchemaReport {
    /// Return `true` only when the database matches the embedded client schema exactly.
    #[must_use]
    pub fn is_exact_match(&self) -> bool {
        self.status == SchemaStatus::ExactMatch
    }
}

/// Open a SQLite connection strictly read-only with `PRAGMA query_only = ON`
/// and a WAL-friendly busy timeout.
pub(crate) fn open_readonly_connection(path: &Path) -> Result<Connection, AtuinError> {
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    conn.busy_timeout(Duration::from_millis(500))?;
    conn.execute_batch("PRAGMA query_only = ON;")?;
    Ok(conn)
}

/// Classify raw `(version, success, checksum)` rows from `_sqlx_migrations`.
pub(crate) fn classify_migration_rows(rows: &[(i64, i64, Vec<u8>)]) -> SchemaReport {
    let mut applied = BTreeSet::new();
    let mut checksums: BTreeMap<i64, &[u8]> = BTreeMap::new();
    let mut failed_versions = Vec::new();

    for (version, success, checksum) in rows {
        if *success == 1 {
            applied.insert(*version);
            checksums.insert(*version, checksum.as_slice());
        } else {
            failed_versions.push(*version);
        }
    }

    let applied_versions: Vec<i64> = applied.iter().copied().collect();

    if !failed_versions.is_empty() {
        return SchemaReport {
            status: SchemaStatus::IncompleteMigration { failed_versions },
            applied_versions,
            expected_version: EMBEDDED_ATUIN_VERSION,
        };
    }

    let expected: BTreeSet<i64> = EXPECTED_MIGRATIONS.iter().copied().collect();
    let unknown_versions: Vec<i64> = applied.difference(&expected).copied().collect();
    if !unknown_versions.is_empty() {
        return SchemaReport {
            status: SchemaStatus::NewerSystemDb { unknown_versions },
            applied_versions,
            expected_version: EMBEDDED_ATUIN_VERSION,
        };
    }

    let missing_versions: Vec<i64> = expected.difference(&applied).copied().collect();
    if !missing_versions.is_empty() {
        return SchemaReport {
            status: SchemaStatus::OlderSystemDb { missing_versions },
            applied_versions,
            expected_version: EMBEDDED_ATUIN_VERSION,
        };
    }

    let mut mismatched_versions = Vec::new();
    for (version, expected_sum) in EXPECTED_MIGRATION_CHECKSUMS {
        match checksums.get(version) {
            Some(actual) if *actual == expected_sum.as_slice() => {}
            _ => mismatched_versions.push(*version),
        }
    }
    if !mismatched_versions.is_empty() {
        return SchemaReport {
            status: SchemaStatus::ChecksumMismatch {
                mismatched_versions,
            },
            applied_versions,
            expected_version: EMBEDDED_ATUIN_VERSION,
        };
    }

    SchemaReport {
        status: SchemaStatus::ExactMatch,
        applied_versions,
        expected_version: EMBEDDED_ATUIN_VERSION,
    }
}

/// Inspect an already-open read-only `rusqlite::Connection`.
pub(crate) fn inspect_open_connection(conn: &Connection) -> Result<SchemaReport, AtuinError> {
    if !table_exists(conn, "_sqlx_migrations")? || !table_exists(conn, "history")? {
        return Ok(SchemaReport {
            status: SchemaStatus::MissingSchemaTable,
            applied_versions: Vec::new(),
            expected_version: EMBEDDED_ATUIN_VERSION,
        });
    }

    let mut stmt = conn
        .prepare("SELECT version, success, checksum FROM _sqlx_migrations ORDER BY version ASC")?;
    let raw_rows = stmt.query_map([], |row| {
        let version: i64 = row.get(0)?;
        let success: i64 = row.get(1)?;
        let checksum: Vec<u8> = row.get(2)?;
        Ok((version, success, checksum))
    })?;

    let mut rows = Vec::new();
    for row in raw_rows {
        rows.push(row?);
    }

    let report = classify_migration_rows(&rows);
    if !report.is_exact_match() {
        return Ok(report);
    }

    let present_columns = history_columns(conn)?;
    let missing_columns: Vec<String> = REQUIRED_HISTORY_COLUMNS
        .iter()
        .filter(|col| !present_columns.contains(**col))
        .map(|col| (*col).to_owned())
        .collect();
    if !missing_columns.is_empty() {
        return Ok(SchemaReport {
            status: SchemaStatus::MissingColumns {
                missing: missing_columns,
            },
            applied_versions: report.applied_versions,
            expected_version: EMBEDDED_ATUIN_VERSION,
        });
    }

    Ok(report)
}

/// Inspect `path` and return both the [`SchemaReport`] and the verified `(dev, ino)`
/// identity of the database file if it existed.
pub(crate) fn inspect_history_db_with_identity(
    path: &Path,
) -> Result<(SchemaReport, Option<(u64, u64)>), AtuinError> {
    let Some(pre_id) = validate_readonly_db_path(path)? else {
        tracing::debug!(
            schema_status = "missing_database",
            "atuin history.db absent"
        );
        return Ok((
            SchemaReport {
                status: SchemaStatus::MissingDatabase,
                applied_versions: Vec::new(),
                expected_version: EMBEDDED_ATUIN_VERSION,
            },
            None,
        ));
    };

    let conn = open_readonly_connection(path)?;

    let post_id = validate_readonly_db_path(path)?;
    if post_id != Some(pre_id) {
        return Err(AtuinError::UnsafePath {
            path: path.to_path_buf(),
            reason: "database file identity changed during read-only inspection",
        });
    }

    let report = inspect_open_connection(&conn)?;
    tracing::debug!(
        is_exact_match = report.is_exact_match(),
        migration_count = report.applied_versions.len(),
        "completed read-only atuin schema inspection"
    );
    Ok((report, Some(pre_id)))
}

/// Inspect an Atuin `history.db` file strictly read-only without creating files,
/// acquiring write locks, or running migrations.
///
/// # Errors
///
/// Returns [`AtuinError::UnsafePath`] if the path or its sidecars contain `..`,
/// symlinks, or non-regular files, or [`AtuinError::Sqlite`] if an existing
/// database file cannot be opened or queried read-only.
pub fn inspect_history_db(path: &Path) -> Result<SchemaReport, AtuinError> {
    let (report, _) = inspect_history_db_with_identity(path)?;
    Ok(report)
}

fn table_exists(conn: &Connection, table_name: &str) -> Result<bool, AtuinError> {
    let exists: i64 = conn.query_row(
        "SELECT COUNT(1) FROM sqlite_master WHERE type = 'table' AND name = ?1",
        [table_name],
        |row| row.get(0),
    )?;
    Ok(exists > 0)
}

fn history_columns(conn: &Connection) -> Result<BTreeSet<String>, AtuinError> {
    let mut stmt = conn.prepare("PRAGMA table_info(history)")?;
    let rows = stmt.query_map([], |row| row.get::<_, String>(1))?;
    let mut cols = BTreeSet::new();
    for col in rows {
        cols.insert(col?);
    }
    Ok(cols)
}
