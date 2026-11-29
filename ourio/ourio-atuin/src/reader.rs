//! Embedded `atuin-client` and read-only SQLite history readers guarded by
//! [`crate::schema::inspect_history_db`] (OD-3 Option C).
//!
//! # Example
//!
//! ```rust
//! use std::path::Path;
//! use ourio_atuin::reader::ReadOnlyAtuinReader;
//! use ourio_atuin::AtuinError;
//!
//! let err = ReadOnlyAtuinReader::open(Path::new("/nonexistent/ourio-atuin-example.db"));
//! assert!(matches!(err, Err(AtuinError::SchemaSkew(_))));
//! ```

use std::collections::HashSet;
use std::ffi::OsStr;
use std::fmt;
use std::path::Path;
use std::str::FromStr as _;
use std::time::{Duration, Instant};

use atuin_client::database::{Context, DbSearchMode, OptFilters, Sqlite};
use atuin_client::history::History;
use atuin_client::settings::FilterMode;
use atuin_common::db::sqlite::{Access, Sqlite as CommonSqlite};
use rusqlite::types::Value;
use sqlx::ConnectOptions as _;
use sqlx::sqlite::SqliteConnectOptions;

use crate::error::AtuinError;
use crate::fs_atomic::validate_readonly_db_path;
use crate::schema::{
    classify_migration_rows, inspect_history_db_with_identity, inspect_open_connection,
    open_readonly_connection,
};
use crate::session_map::{HistoryScope, SessionMap};

const DEFAULT_QUERY_LIMIT: usize = 200;
const SESSION_CHUNK_SIZE: usize = 500;
const POOL_DRAIN_DEADLINE: Duration = Duration::from_secs(2);

/// Percent-encode URI-significant bytes (`%`, `?`, `#`) so `SqliteConnectOptions::from_str`
/// resolves the exact literal `db_path`, rejecting `sqlite:`/`file:`/`:memory:` tricks
/// and verifying the parsed filename matches `db_path` before opening.
fn encode_literal_sqlite_uri(db_path: &Path) -> Result<String, AtuinError> {
    let Some(raw) = db_path.to_str() else {
        return Err(AtuinError::UnsafePath {
            path: db_path.to_path_buf(),
            reason: "database path must be valid UTF-8 for embedded SQLite",
        });
    };

    let lower = raw.to_ascii_lowercase();
    if lower.starts_with("sqlite:") || lower.starts_with("file:") || raw == ":memory:" {
        return Err(AtuinError::UnsafePath {
            path: db_path.to_path_buf(),
            reason: "database path must not use SQLite URI scheme or in-memory syntax",
        });
    }

    let mut encoded = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '%' => encoded.push_str("%25"),
            '?' => encoded.push_str("%3F"),
            '#' => encoded.push_str("%23"),
            other => encoded.push(other),
        }
    }

    let parsed = SqliteConnectOptions::from_str(&encoded).map_err(|_| AtuinError::UnsafePath {
        path: db_path.to_path_buf(),
        reason: "database path failed literal SQLite connect-options parsing",
    })?;
    if parsed.get_filename() != db_path {
        return Err(AtuinError::UnsafePath {
            path: db_path.to_path_buf(),
            reason: "embedded SQLite connect options resolved a different path than requested",
        });
    }

    Ok(encoded)
}

/// A single shell history entry returned by [`EmbeddedAtuinReader`] or
/// [`ReadOnlyAtuinReader`].
///
/// Its [`fmt::Debug`] implementation intentionally redacts [`Self::command`] so
/// command text and secrets cannot leak into debug logs or `tracing` fields.
#[derive(Clone, PartialEq, Eq)]
pub struct HistoryEntry {
    /// Atuin history row identifier.
    pub id: String,
    /// Execution timestamp in nanoseconds since the Unix epoch.
    pub timestamp_nanos: i64,
    /// Command duration in nanoseconds (`-1` if still running or unknown).\n
    pub duration_nanos: i64,
    /// Exit status code (`-1` if still running or unknown).
    pub exit: i64,
    /// Command text. Never logged by this crate.
    pub command: String,
    /// Working directory where the command was executed.
    pub cwd: String,
    /// `ATUIN_SESSION` UUID recorded for this command.
    pub session: String,
    /// Recorded hostname/origin string.
    pub hostname: String,
    /// Recorded shell name, if present.
    pub shell: Option<String>,
}

impl From<History> for HistoryEntry {
    fn from(h: History) -> Self {
        let timestamp_nanos = i64::try_from(h.timestamp.as_nanosecond()).unwrap_or(i64::MAX);
        Self {
            id: h.id.to_string(),
            timestamp_nanos,
            duration_nanos: h.duration,
            exit: h.exit,
            command: h.command,
            cwd: h.cwd,
            session: h.session,
            hostname: h.cmd_origin.as_str().to_owned(),
            shell: h.shell,
        }
    }
}

impl fmt::Debug for HistoryEntry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HistoryEntry")
            .field("id", &self.id)
            .field("timestamp_nanos", &self.timestamp_nanos)
            .field("duration_nanos", &self.duration_nanos)
            .field("exit", &self.exit)
            .field("command", &"<redacted>")
            .field("cwd", &self.cwd)
            .field("session", &self.session)
            .field("hostname", &self.hostname)
            .field("shell", &self.shell)
            .finish()
    }
}

/// Filter parameters for [`ReadOnlyAtuinReader::query`].
#[derive(Clone, Default)]
pub struct QueryFilter {
    /// Optional substring matched against `command`.
    ///
    /// Note on case folding: SQLite's built-in `lower()` folds ASCII `A-Z`
    /// only; non-ASCII Unicode letters are matched case-sensitively unless an
    /// ICU collation is loaded.
    pub query: Option<String>,
    /// Optional exact working directory filter.
    pub cwd: Option<String>,
    /// Optional restriction to specific `ATUIN_SESSION` UUIDs:
    /// - `None`: unrestricted across all sessions in `history.db`.
    /// - `Some(empty)`: matches zero rows.
    /// - `Some(non_empty)`: restricts results to the listed sessions (chunked
    ///   automatically in batches of `500` to stay well below SQLite's variable limit).
    pub sessions: Option<Vec<String>>,
    /// Maximum number of entries to return (`0` uses default limit of `200`).
    pub limit: usize,
    /// Whether soft-deleted rows (`deleted_at IS NOT NULL`) are included.
    pub include_deleted: bool,
}

impl fmt::Debug for QueryFilter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("QueryFilter")
            .field("has_query", &self.query.is_some())
            .field("has_cwd", &self.cwd.is_some())
            .field("session_count", &self.sessions.as_ref().map(Vec::len))
            .field("limit", &self.limit)
            .field("include_deleted", &self.include_deleted)
            .finish()
    }
}

/// Strictly read-only embedded `atuin-client` database adapter guarded by
/// [`crate::schema::inspect_history_db`].
///
/// Opens `history.db` via `atuin_common::db::sqlite::Sqlite::builder` with
/// `Access::ReadOnly` (zero `create_if_missing`, zero `optimize_on_close`, zero
/// journal-mode mutation, zero `Compactor`, zero `sqlx::migrate!`) and disables
/// SQLx statement and slow-statement logging so query strings and secrets never
/// appear in `tracing` output.
pub struct EmbeddedAtuinReader {
    db: Sqlite,
}

impl EmbeddedAtuinReader {
    /// Verify path safety and schema compatibility read-only, then open a
    /// strictly read-only embedded `atuin-client` SQLite handle with SQLx
    /// statement logging disabled.
    ///
    /// # Errors
    ///
    /// Returns [`AtuinError::UnsafePath`] if the path or sidecars fail symlink
    /// or `(dev, ino)` identity checks, [`AtuinError::SchemaSkew`] if the
    /// database schema or migration checksums do not match
    /// [`crate::schema::EMBEDDED_ATUIN_VERSION`] exactly, or
    /// [`AtuinError::EmbeddedClient`] if opening the read-only pool fails.
    pub async fn open(db_path: &Path, timeout: Duration) -> Result<Self, AtuinError> {
        let encoded_uri = encode_literal_sqlite_uri(db_path)?;

        let (report, expected_id) = inspect_history_db_with_identity(db_path)?;
        if !report.is_exact_match() {
            return Err(AtuinError::SchemaSkew(Box::new(report)));
        }

        let pre_open_id = validate_readonly_db_path(db_path)?;
        if pre_open_id != expected_id || expected_id.is_none() {
            return Err(AtuinError::UnsafePath {
                path: db_path.to_path_buf(),
                reason: "database file identity changed before embedded read-only open",
            });
        }

        let common = CommonSqlite::builder(OsStr::new(&encoded_uri))
            .access(Access::ReadOnly)
            .timeout(timeout)
            .regexp()
            .open()
            .await
            .map_err(|err| AtuinError::EmbeddedClient(err.to_string()))?;

        if common.pool().connect_options().get_filename() != db_path {
            common.pool().close().await;
            return Err(AtuinError::UnsafePath {
                path: db_path.to_path_buf(),
                reason: "embedded SQLite pool resolved a different path than requested",
            });
        }

        // Wait for the eager metadata probe (SQLite version / compile options)
        // to complete before replacing pool connect options and recycling idle
        // connections.
        let _ = common.info().await;

        let silent_opts = (*common.pool().connect_options())
            .clone()
            .disable_statement_logging()
            .log_slow_statements(log::LevelFilter::Off, Duration::MAX)
            .pragma("query_only", "ON");
        common.pool().set_connect_options(silent_opts);

        let drain_started = Instant::now();
        while common.pool().size() > 0 {
            if let Some(conn) = common.pool().try_acquire() {
                let _ = conn.close().await;
                continue;
            }
            if drain_started.elapsed() >= POOL_DRAIN_DEADLINE {
                common.pool().close().await;
                return Err(AtuinError::EmbeddedClient(
                    "timed out draining pre-hardening embedded SQLite pool connections".to_owned(),
                ));
            }
            tokio::task::yield_now().await;
            tokio::time::sleep(Duration::from_millis(1)).await;
        }

        // Re-verify `(dev, ino)` and `_sqlx_migrations` versions + checksums on
        // the open read-only pool connection (now silent and query_only).
        let post_open_id = match validate_readonly_db_path(db_path) {
            Ok(id) => id,
            Err(err) => {
                common.pool().close().await;
                return Err(err);
            }
        };
        if post_open_id != expected_id {
            common.pool().close().await;
            return Err(AtuinError::UnsafePath {
                path: db_path.to_path_buf(),
                reason: "database file identity changed after embedded read-only open",
            });
        }

        let migration_rows: Vec<(i64, i64, Vec<u8>)> = match sqlx::query_as(
            "SELECT version, success, checksum FROM _sqlx_migrations ORDER BY version ASC",
        )
        .fetch_all(common.pool())
        .await
        {
            Ok(rows) => rows,
            Err(err) => {
                common.pool().close().await;
                return Err(AtuinError::EmbeddedClient(err.to_string()));
            }
        };
        let recheck = classify_migration_rows(&migration_rows);
        if !recheck.is_exact_match() {
            common.pool().close().await;
            return Err(AtuinError::SchemaSkew(Box::new(recheck)));
        }

        let db = Sqlite::from(common);
        tracing::debug!("opened strictly read-only embedded atuin-client reader");
        Ok(Self { db })
    }

    /// Count history entries via the embedded `atuin-client` handle.
    ///
    /// # Errors
    ///
    /// Returns [`AtuinError::EmbeddedClient`] if the query fails.
    pub async fn history_count(&self, include_deleted: bool) -> Result<i64, AtuinError> {
        let count = self
            .db
            .history_count(include_deleted)
            .await
            .map_err(|err| AtuinError::EmbeddedClient(err.to_string()))?;
        tracing::debug!(
            include_deleted,
            result_count = count,
            "counted embedded atuin history"
        );
        Ok(count)
    }

    /// Search history via the embedded `atuin-client` search engine.
    ///
    /// # Errors
    ///
    /// Returns [`AtuinError::EmbeddedClient`] if the query fails.
    pub async fn search(
        &self,
        search_mode: DbSearchMode,
        filter_mode: FilterMode,
        context: &Context,
        query: &str,
        opts: OptFilters<'_>,
    ) -> Result<Vec<HistoryEntry>, AtuinError> {
        let rows = self
            .db
            .search(search_mode, filter_mode, context, query, opts)
            .await
            .map_err(|err| AtuinError::EmbeddedClient(err.to_string()))?;
        let entries: Vec<HistoryEntry> = rows.into_iter().map(HistoryEntry::from).collect();
        tracing::debug!(
            result_count = entries.len(),
            "completed embedded atuin history search"
        );
        Ok(entries)
    }
}

/// Strictly read-only, WAL-safe SQLite reader guarded by [`crate::schema::inspect_history_db`].
///
/// Opens `history.db` with `SQLITE_OPEN_READ_ONLY` and `PRAGMA query_only = ON`,
/// ensuring Ourio never writes to or locks Atuin's database during concurrent
/// `atuin-daemon` writes.
pub struct ReadOnlyAtuinReader {
    conn: rusqlite::Connection,
}

impl ReadOnlyAtuinReader {
    /// Verify path safety and schema compatibility, then open `history.db`
    /// strictly read-only and re-verify `(dev, ino)` and migrations on the open
    /// connection.
    ///
    /// # Errors
    ///
    /// Returns [`AtuinError::UnsafePath`] on symlink/traversal/identity failure,
    /// [`AtuinError::SchemaSkew`] if the schema does not match, or
    /// [`AtuinError::Sqlite`] if the file cannot be opened read-only.
    pub fn open(db_path: &Path) -> Result<Self, AtuinError> {
        let (report, expected_id) = inspect_history_db_with_identity(db_path)?;
        if !report.is_exact_match() {
            return Err(AtuinError::SchemaSkew(Box::new(report)));
        }

        let pre_open_id = validate_readonly_db_path(db_path)?;
        if pre_open_id != expected_id || expected_id.is_none() {
            return Err(AtuinError::UnsafePath {
                path: db_path.to_path_buf(),
                reason: "database file identity changed before read-only open",
            });
        }

        let conn = open_readonly_connection(db_path)?;

        let post_open_id = validate_readonly_db_path(db_path)?;
        if post_open_id != expected_id {
            return Err(AtuinError::UnsafePath {
                path: db_path.to_path_buf(),
                reason: "database file identity changed after read-only open",
            });
        }

        let recheck = inspect_open_connection(&conn)?;
        if !recheck.is_exact_match() {
            return Err(AtuinError::SchemaSkew(Box::new(recheck)));
        }

        tracing::debug!("opened strictly read-only atuin history reader");
        Ok(Self { conn })
    }

    /// Query history entries strictly read-only using [`QueryFilter`].
    ///
    /// Substring matching uses SQLite's built-in `lower()`, which folds ASCII
    /// `A-Z` only (non-ASCII Unicode letters are matched case-sensitively).
    /// When `filter.sessions` contains more than `500` session IDs, the query
    /// is automatically batched into chunks of `<= 500` and merged by
    /// `(timestamp_nanos DESC, id DESC)`.
    ///
    /// # Errors
    ///
    /// Returns [`AtuinError::Sqlite`] if the query fails.
    pub fn query(&self, filter: &QueryFilter) -> Result<Vec<HistoryEntry>, AtuinError> {
        let effective_limit = if filter.limit == 0 {
            DEFAULT_QUERY_LIMIT
        } else {
            filter.limit
        };

        let entries = match filter.sessions.as_deref() {
            None => self.query_chunk(filter, None, effective_limit)?,
            Some([]) => Vec::new(),
            Some(sessions) if sessions.len() <= SESSION_CHUNK_SIZE => {
                self.query_chunk(filter, Some(sessions), effective_limit)?
            }
            Some(sessions) => {
                let mut merged = Vec::new();
                for chunk in sessions.chunks(SESSION_CHUNK_SIZE) {
                    let mut batch = self.query_chunk(filter, Some(chunk), effective_limit)?;
                    merged.append(&mut batch);
                }
                merged.sort_by(|a, b| {
                    b.timestamp_nanos
                        .cmp(&a.timestamp_nanos)
                        .then_with(|| b.id.cmp(&a.id))
                });
                let mut seen = HashSet::with_capacity(merged.len());
                merged.retain(|entry| seen.insert(entry.id.clone()));
                merged.truncate(effective_limit);
                merged
            }
        };

        tracing::debug!(
            session_count = filter.sessions.as_ref().map(Vec::len),
            result_count = entries.len(),
            "completed read-only atuin history query"
        );
        Ok(entries)
    }

    fn query_chunk(
        &self,
        filter: &QueryFilter,
        session_chunk: Option<&[String]>,
        effective_limit: usize,
    ) -> Result<Vec<HistoryEntry>, AtuinError> {
        let mut sql = String::from(
            "SELECT id, timestamp, duration, exit, command, cwd, session, hostname, shell \
             FROM history WHERE 1 = 1",
        );
        let mut params: Vec<Value> = Vec::new();

        if !filter.include_deleted {
            sql.push_str(" AND deleted_at IS NULL");
        }

        if let Some(q) = filter.query.as_deref()
            && !q.is_empty()
        {
            sql.push_str(" AND instr(lower(command), lower(?)) > 0");
            params.push(Value::Text(q.to_owned()));
        }

        if let Some(cwd) = filter.cwd.as_deref()
            && !cwd.is_empty()
        {
            sql.push_str(" AND cwd = ?");
            params.push(Value::Text(cwd.to_owned()));
        }

        if let Some(sessions) = session_chunk {
            sql.push_str(" AND session IN (");
            for (idx, session) in sessions.iter().enumerate() {
                if idx > 0 {
                    sql.push_str(", ");
                }
                sql.push('?');
                params.push(Value::Text(session.clone()));
            }
            sql.push(')');
        }

        let limit_i64 = i64::try_from(effective_limit).unwrap_or(i64::MAX);
        sql.push_str(" ORDER BY timestamp DESC, id DESC LIMIT ?");
        params.push(Value::Integer(limit_i64));

        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(params.iter()), |row| {
            Ok(HistoryEntry {
                id: row.get(0)?,
                timestamp_nanos: row.get(1)?,
                duration_nanos: row.get(2)?,
                exit: row.get(3)?,
                command: row.get(4)?,
                cwd: row.get(5)?,
                session: row.get(6)?,
                hostname: row.get(7)?,
                shell: row.get(8)?,
            })
        })?;

        let mut entries = Vec::new();
        for row in rows {
            entries.push(row?);
        }
        Ok(entries)
    }

    /// Query history entries scoped by an Ourio [`SessionMap`] and [`HistoryScope`].
    ///
    /// - [`HistoryScope::Global`] queries all sessions in `history.db` (`sessions: None`).
    /// - [`HistoryScope::Combined`] queries only sessions correlated in `session_map`
    ///   (returning 0 rows if `session_map` is empty).
    /// - All other scopes restrict to correlated sessions matching `scope`.
    ///
    /// # Errors
    ///
    /// Returns [`AtuinError::Sqlite`] if the query fails.
    pub fn query_scoped(
        &self,
        session_map: &SessionMap,
        scope: &HistoryScope,
        query: Option<&str>,
        limit: usize,
    ) -> Result<Vec<HistoryEntry>, AtuinError> {
        let sessions = if *scope == HistoryScope::Global {
            None
        } else {
            let matched = session_map.sessions_for_scope(scope);
            if matched.is_empty() {
                tracing::debug!(
                    session_count = 0_usize,
                    result_count = 0_usize,
                    "scoped query matched zero correlated sessions"
                );
                return Ok(Vec::new());
            }
            Some(matched)
        };

        let filter = QueryFilter {
            query: query.map(str::to_owned),
            cwd: None,
            sessions,
            limit,
            include_deleted: false,
        };
        self.query(&filter)
    }
}
