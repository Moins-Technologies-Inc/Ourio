//! Strictly opt-in, strictly read-only SQLite reader for local Hermes agent
//! transcripts (`SQLITE_OPEN_READ_ONLY | SQLITE_OPEN_NOFOLLOW`, `PRAGMA query_only = ON`,
//! symlink/traversal rejection, and `(dev, ino)` identity verification).

#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
compile_error!("ourio-history-search hermes reader requires Linux x86_64");

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use rusqlite::types::{Value, ValueRef};
use rusqlite::{Connection, OpenFlags};

use crate::error::HistorySearchError;
use crate::model::{HistoryHit, HistorySource, effective_limit};
use crate::sanitize::sanitize_and_truncate;
use crate::scrollback::DEFAULT_MAX_LINE_BYTES;

/// Linux `O_NOFOLLOW` open flag.
const O_NOFOLLOW: i32 = 0o400_000;
/// SQLite sidecar suffixes validated against symlinks before opening.
const SIDECAR_SUFFIXES: [&str; 3] = ["-wal", "-shm", "-journal"];
/// Maximum session IDs bound in a single SQL `IN`/`NOT IN` clause.
const SESSION_CHUNK_SIZE: usize = 500;
/// Largest `f64` strictly representable below `i64::MAX`.
const MAX_SAFE_I64_F64: f64 = 9_223_372_036_854_774_784.0;
/// Exact `f64` representation of `i64::MIN`.
const MIN_SAFE_I64_F64: f64 = -9_223_372_036_854_775_808.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FileIdentity {
    dev: u64,
    ino: u64,
}

/// Strictly read-only reader for local Hermes transcript SQLite databases.
///
/// Opens the database with `SQLITE_OPEN_READ_ONLY | SQLITE_OPEN_NOFOLLOW` and
/// `PRAGMA query_only = ON`, after validating that the path is absolute,
/// traversal-free, and symlink-free (including SQLite sidecars).
///
/// Its [`fmt::Debug`] implementation intentionally redacts the underlying
/// database path.
///
/// # Examples
///
/// ```rust
/// use std::path::Path;
/// use ourio_history_search::{HermesTranscriptReader, HistorySearchError};
///
/// let err = HermesTranscriptReader::open(Path::new("relative/state.db"));
/// assert!(matches!(err, Err(HistorySearchError::UnsafePath { .. })));
/// ```
pub struct HermesTranscriptReader {
    conn: Connection,
}

impl fmt::Debug for HermesTranscriptReader {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HermesTranscriptReader")
            .field("read_only", &true)
            .finish()
    }
}

impl HermesTranscriptReader {
    /// Validate path safety and open a local Hermes SQLite transcript database
    /// strictly read-only.
    ///
    /// # Errors
    ///
    /// Returns [`HistorySearchError::UnsafePath`] on relative, traversal, or
    /// symlinked paths; [`HistorySearchError::InvalidHermesSchema`] if the
    /// `messages` table is absent; or [`HistorySearchError::Sqlite`] /
    /// [`HistorySearchError::Io`] on open failure.
    pub fn open(db_path: &Path) -> Result<Self, HistorySearchError> {
        let pre_id = validate_readonly_db_path(db_path)?;

        let flags = OpenFlags::SQLITE_OPEN_READ_ONLY
            | OpenFlags::SQLITE_OPEN_NO_MUTEX
            | OpenFlags::SQLITE_OPEN_NOFOLLOW;
        let conn = Connection::open_with_flags(db_path, flags)?;
        conn.busy_timeout(Duration::from_millis(500))?;
        conn.execute_batch("PRAGMA query_only = ON;")?;

        let post_id = validate_readonly_db_path(db_path)?;
        if post_id != pre_id {
            return Err(HistorySearchError::UnsafePath {
                reason: "Hermes database file identity changed during read-only open",
            });
        }

        let has_messages: i64 = conn.query_row(
            "SELECT COUNT(1) FROM sqlite_master WHERE type = 'table' AND name = 'messages'",
            [],
            |row| row.get(0),
        )?;
        if has_messages == 0 {
            return Err(HistorySearchError::InvalidHermesSchema);
        }

        tracing::debug!("opened strictly read-only Hermes transcript reader");
        Ok(Self { conn })
    }

    /// Query Hermes transcript messages strictly read-only, filtering by
    /// correlated `included_sessions` (when `Some`) and excluding incognito
    /// `excluded_sessions`, skipping `NULL` content rows, decoding mixed
    /// SQLite timestamp types safely, and sanitizing/capping display snippets
    /// to [`DEFAULT_MAX_LINE_BYTES`].
    ///
    /// When `included_sessions` is `Some(&[])`, returns `0` rows immediately.
    ///
    /// # Errors
    ///
    /// Returns [`HistorySearchError::Sqlite`] if querying SQLite fails.
    pub fn query(
        &self,
        query: Option<&str>,
        included_sessions: Option<&[String]>,
        excluded_sessions: &BTreeSet<String>,
        limit: usize,
    ) -> Result<Vec<HistoryHit>, HistorySearchError> {
        let cap = effective_limit(limit);

        let mut rows: Vec<(i64, i64, HistoryHit)> = match included_sessions {
            Some(ids) => {
                let allowed: Vec<String> = ids
                    .iter()
                    .filter(|id| !excluded_sessions.contains(id.as_str()))
                    .cloned()
                    .collect();
                if allowed.is_empty() {
                    return Ok(Vec::new());
                }
                let mut merged = Vec::new();
                for chunk in allowed.chunks(SESSION_CHUNK_SIZE) {
                    let mut batch = self.query_chunk(query, Some(chunk), None, cap)?;
                    merged.append(&mut batch);
                }
                merged
            }
            None => {
                if excluded_sessions.is_empty() {
                    self.query_chunk(query, None, None, cap)?
                } else if excluded_sessions.len() <= SESSION_CHUNK_SIZE {
                    let excluded_vec: Vec<String> =
                        excluded_sessions.iter().cloned().collect();
                    self.query_chunk(query, None, Some(&excluded_vec), cap)?
                } else {
                    self.query_all_filtering_excluded(query, excluded_sessions, cap)?
                }
            }
        };

        rows.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
        rows.truncate(cap);
        let hits: Vec<HistoryHit> = rows.into_iter().map(|(_, _, hit)| hit).collect();

        tracing::debug!(
            result_count = hits.len(),
            "completed read-only Hermes transcript query"
        );
        Ok(hits)
    }

    fn query_chunk(
        &self,
        query: Option<&str>,
        included_chunk: Option<&[String]>,
        excluded_chunk: Option<&[String]>,
        cap: usize,
    ) -> Result<Vec<(i64, i64, HistoryHit)>, HistorySearchError> {
        let mut sql = String::from(
            "SELECT id, session_id, role, content, timestamp FROM messages \
             WHERE content IS NOT NULL",
        );
        let mut params: Vec<Value> = Vec::new();

        if let Some(q) = query
            && !q.is_empty()
        {
            sql.push_str(" AND instr(lower(content), lower(?)) > 0");
            params.push(Value::Text(q.to_owned()));
        }

        if let Some(ids) = included_chunk {
            sql.push_str(" AND session_id IN (");
            for (idx, id) in ids.iter().enumerate() {
                if idx > 0 {
                    sql.push_str(", ");
                }
                sql.push('?');
                params.push(Value::Text(id.clone()));
            }
            sql.push(')');
        }

        if let Some(ids) = excluded_chunk {
            sql.push_str(" AND (session_id IS NULL OR session_id NOT IN (");
            for (idx, id) in ids.iter().enumerate() {
                if idx > 0 {
                    sql.push_str(", ");
                }
                sql.push('?');
                params.push(Value::Text(id.clone()));
            }
            sql.push_str("))");
        }

        let limit_i64 = i64::try_from(cap).unwrap_or(i64::MAX);
        sql.push_str(" ORDER BY CAST(timestamp AS REAL) DESC, id DESC LIMIT ?");
        params.push(Value::Integer(limit_i64));

        let mut stmt = self.conn.prepare(&sql)?;
        let mapped =
            stmt.query_map(rusqlite::params_from_iter(params.iter()), decode_hermes_row)?;

        let mut out = Vec::new();
        for item in mapped {
            if let Some(row) = item? {
                out.push(row);
            }
        }
        Ok(out)
    }

    fn query_all_filtering_excluded(
        &self,
        query: Option<&str>,
        excluded: &BTreeSet<String>,
        cap: usize,
    ) -> Result<Vec<(i64, i64, HistoryHit)>, HistorySearchError> {
        let mut sql = String::from(
            "SELECT id, session_id, role, content, timestamp FROM messages \
             WHERE content IS NOT NULL",
        );
        let mut params: Vec<Value> = Vec::new();

        if let Some(q) = query
            && !q.is_empty()
        {
            sql.push_str(" AND instr(lower(content), lower(?)) > 0");
            params.push(Value::Text(q.to_owned()));
        }
        sql.push_str(" ORDER BY CAST(timestamp AS REAL) DESC, id DESC");

        let mut stmt = self.conn.prepare(&sql)?;
        let mapped =
            stmt.query_map(rusqlite::params_from_iter(params.iter()), decode_hermes_row)?;

        let mut out = Vec::with_capacity(cap);
        for item in mapped {
            let Some((ts_nanos, id, hit)) = item? else {
                continue;
            };
            if let Some(ref sid) = hit.session_id
                && excluded.contains(sid.as_str())
            {
                continue;
            }
            out.push((ts_nanos, id, hit));
            if out.len() >= cap {
                break;
            }
        }
        Ok(out)
    }
}

fn decode_hermes_row(
    row: &rusqlite::Row<'_>,
) -> rusqlite::Result<Option<(i64, i64, HistoryHit)>> {
    let id: i64 = row.get(0)?;
    let session_id: Option<String> = row.get(1)?;
    let role: Option<String> = row.get(2)?;
    let content: Option<String> = row.get(3)?;
    let Some(content) = content else {
        return Ok(None);
    };
    let ts_ref = row.get_ref(4)?;
    let timestamp_nanos = decode_timestamp_value(ts_ref);
    let display_snippet = sanitize_and_truncate(&content, DEFAULT_MAX_LINE_BYTES);
    Ok(Some((
        timestamp_nanos,
        id,
        HistoryHit {
            id: format!("hermes-{id}"),
            source: HistorySource::HermesTranscripts,
            timestamp_nanos,
            display_snippet,
            cwd: None,
            session_id,
            exit_code: None,
            role,
        },
    )))
}

fn decode_timestamp_value(value: ValueRef<'_>) -> i64 {
    match value {
        ValueRef::Integer(i) => normalize_timestamp_to_nanos(i),
        ValueRef::Real(f) if f.is_finite() => normalize_float_timestamp_to_nanos(f),
        ValueRef::Text(bytes) => {
            if let Ok(s) = std::str::from_utf8(bytes) {
                let trimmed = s.trim();
                if let Ok(i) = trimmed.parse::<i64>() {
                    return normalize_timestamp_to_nanos(i);
                }
                if let Ok(f) = trimmed.parse::<f64>()
                    && f.is_finite()
                {
                    return normalize_float_timestamp_to_nanos(f);
                }
            }
            0
        }
        ValueRef::Real(_) | ValueRef::Null | ValueRef::Blob(_) => 0,
    }
}

fn normalize_float_timestamp_to_nanos(f: f64) -> i64 {
    let abs = f.abs();
    let nanos = if abs < 100_000_000_000.0 {
        f * 1_000_000_000.0
    } else if abs < 100_000_000_000_000.0 {
        f * 1_000_000.0
    } else {
        f
    };
    if !nanos.is_finite() {
        return 0;
    }
    if nanos >= MAX_SAFE_I64_F64 {
        i64::MAX
    } else if nanos <= MIN_SAFE_I64_F64 {
        i64::MIN
    } else {
        nanos.round() as i64
    }
}

fn normalize_timestamp_to_nanos(ts: i64) -> i64 {
    // Heuristic: seconds (< 1e11) -> nanos, millis (< 1e14) -> nanos, else already nanos.
    if ts.abs() < 100_000_000_000 {
        ts.saturating_mul(1_000_000_000)
    } else if ts.abs() < 100_000_000_000_000 {
        ts.saturating_mul(1_000_000)
    } else {
        ts
    }
}

fn validate_readonly_db_path(path: &Path) -> Result<FileIdentity, HistorySearchError> {
    let raw_bytes = path.as_os_str().as_bytes();
    if raw_bytes.is_empty() {
        return Err(HistorySearchError::UnsafePath {
            reason: "path must not be empty",
        });
    }
    if raw_bytes.contains(&0) {
        return Err(HistorySearchError::UnsafePath {
            reason: "path must not contain NUL bytes",
        });
    }
    if !path.is_absolute() {
        return Err(HistorySearchError::UnsafePath {
            reason: "path must be absolute",
        });
    }
    if raw_bytes.ends_with(b"/") {
        return Err(HistorySearchError::UnsafePath {
            reason: "path must not have a trailing slash",
        });
    }

    for segment in raw_bytes.split(|&b| b == b'/') {
        if segment == b"." {
            return Err(HistorySearchError::UnsafePath {
                reason: "current directory segment ('.') is forbidden",
            });
        }
        if segment == b".." {
            return Err(HistorySearchError::UnsafePath {
                reason: "parent directory traversal ('..') is forbidden",
            });
        }
    }

    let mut prefix = PathBuf::new();
    for component in path.components() {
        match component {
            Component::ParentDir => {
                return Err(HistorySearchError::UnsafePath {
                    reason: "parent directory traversal ('..') is forbidden",
                });
            }
            Component::CurDir => {
                return Err(HistorySearchError::UnsafePath {
                    reason: "current directory segment ('.') is forbidden",
                });
            }
            Component::RootDir => prefix.push(component.as_os_str()),
            Component::Prefix(p) => prefix.push(p.as_os_str()),
            Component::Normal(part) => {
                prefix.push(part);
                let meta = fs::symlink_metadata(&prefix).map_err(|source| {
                    HistorySearchError::Io {
                        operation: "symlink_metadata_prefix",
                        source,
                    }
                })?;
                if meta.file_type().is_symlink() {
                    return Err(HistorySearchError::UnsafePath {
                        reason: "symbolic links are forbidden in path",
                    });
                }
            }
        }
    }

    // Reject symlinked or non-regular SQLite sidecar files.
    for suffix in SIDECAR_SUFFIXES {
        let mut raw = OsString::from(path.as_os_str());
        raw.push(suffix);
        let sidecar = PathBuf::from(raw);
        match fs::symlink_metadata(&sidecar) {
            Ok(meta) => {
                if meta.file_type().is_symlink() || !meta.file_type().is_file() {
                    return Err(HistorySearchError::UnsafePath {
                        reason: "SQLite sidecar file must be a regular non-symlink file",
                    });
                }
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(source) => {
                return Err(HistorySearchError::Io {
                    operation: "symlink_metadata_sidecar",
                    source,
                });
            }
        }
    }

    let file = OpenOptions::new()
        .read(true)
        .custom_flags(O_NOFOLLOW)
        .open(path)
        .map_err(|source| HistorySearchError::Io {
            operation: "open_readonly_nofollow",
            source,
        })?;
    let meta = file.metadata().map_err(|source| HistorySearchError::Io {
        operation: "fstat_readonly_db",
        source,
    })?;
    if !meta.file_type().is_file() {
        return Err(HistorySearchError::UnsafePath {
            reason: "Hermes database path must be a regular file",
        });
    }

    Ok(FileIdentity {
        dev: meta.dev(),
        ino: meta.ino(),
    })
}
