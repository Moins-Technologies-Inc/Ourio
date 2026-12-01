//! Read-only in-memory index over Atuin `history.db` rows for sub-millisecond
//! dense and selective scoped/combined queries without mutating Atuin's stock
//! SQLite schema or starving on large incognito exclusion sets.

use std::collections::{BTreeSet, HashMap, HashSet};

use ourio_atuin::{QueryFilter, ReadOnlyAtuinReader};

use crate::error::HistorySearchError;
use crate::model::{HistoryHit, HistorySource};
use crate::sanitize::sanitize_and_truncate;
use crate::scrollback::DEFAULT_MAX_LINE_BYTES;

struct CachedRow {
    id: String,
    timestamp_nanos: i64,
    command: String,
    command_lower: String,
    char_mask: u64,
    cwd: String,
    session_idx: u32,
    exit: i64,
}

/// Strictly read-only in-memory index warmed from [`ReadOnlyAtuinReader`].
pub(crate) struct AtuinMemoryIndex {
    rows: Vec<CachedRow>,
    sessions: Vec<String>,
    session_to_idx: HashMap<String, u32>,
    by_session: Vec<Vec<usize>>,
}

impl AtuinMemoryIndex {
    /// Load all non-deleted rows from `atuin` strictly read-only and build the
    /// newest-first `(timestamp_nanos DESC, id DESC)` in-memory index.
    pub(crate) fn build(atuin: &ReadOnlyAtuinReader) -> Result<Self, HistorySearchError> {
        let mut entries = atuin.query(&QueryFilter {
            query: None,
            cwd: None,
            sessions: None,
            limit: usize::MAX,
            include_deleted: false,
        })?;

        // Tie-break equal timestamps deterministically on `id DESC` in Rust.
        entries.sort_by(|a, b| {
            b.timestamp_nanos
                .cmp(&a.timestamp_nanos)
                .then_with(|| b.id.cmp(&a.id))
        });

        let mut rows = Vec::with_capacity(entries.len());
        let mut sessions: Vec<String> = Vec::new();
        let mut session_to_idx: HashMap<String, u32> = HashMap::new();
        let mut by_session: Vec<Vec<usize>> = Vec::new();

        for entry in entries {
            let row_idx = rows.len();
            let sess_lower = entry.session.to_ascii_lowercase();
            let session_idx = match session_to_idx.get(&sess_lower) {
                Some(&idx) => idx,
                None => {
                    let idx = u32::try_from(sessions.len()).unwrap_or(u32::MAX);
                    sessions.push(entry.session);
                    session_to_idx.insert(sess_lower, idx);
                    by_session.push(Vec::new());
                    idx
                }
            };
            if let Some(bucket) = by_session.get_mut(session_idx as usize) {
                bucket.push(row_idx);
            }

            let command_lower = entry.command.to_ascii_lowercase();
            let char_mask = ascii_char_mask(&command_lower);
            rows.push(CachedRow {
                id: entry.id,
                timestamp_nanos: entry.timestamp_nanos,
                command: entry.command,
                command_lower,
                char_mask,
                cwd: entry.cwd,
                session_idx,
                exit: entry.exit,
            });
        }

        tracing::debug!(
            row_count = rows.len(),
            session_count = sessions.len(),
            "warmed read-only in-memory atuin index"
        );

        Ok(Self {
            rows,
            sessions,
            session_to_idx,
            by_session,
        })
    }

    /// Search across all non-excluded sessions in newest-first order without
    /// backfill starvation.
    pub(crate) fn search_all(
        &self,
        query: Option<&str>,
        excluded: &BTreeSet<String>,
        limit: usize,
    ) -> Vec<HistoryHit> {
        let needle = query.filter(|q| !q.is_empty()).map(str::to_ascii_lowercase);
        let needle_mask = needle.as_deref().map_or(0, ascii_char_mask);
        let excluded_idxs =
            self.resolve_session_indices(excluded.iter().map(String::as_str));

        let mut hits = Vec::with_capacity(limit.min(self.rows.len()));
        for row in &self.rows {
            if !excluded_idxs.is_empty() && excluded_idxs.contains(&row.session_idx) {
                continue;
            }
            if let Some(ref q) = needle {
                if (row.char_mask & needle_mask) != needle_mask {
                    continue;
                }
                if !row.command_lower.contains(q.as_str()) {
                    continue;
                }
            }
            hits.push(self.row_to_hit(row));
            if hits.len() >= limit {
                break;
            }
        }
        hits
    }

    /// Search restricted to `included_sessions` (already filtered against
    /// `excluded`) in newest-first order.
    pub(crate) fn search_sessions(
        &self,
        included_sessions: &[String],
        query: Option<&str>,
        limit: usize,
    ) -> Vec<HistoryHit> {
        let needle = query.filter(|q| !q.is_empty()).map(str::to_ascii_lowercase);
        let needle_mask = needle.as_deref().map_or(0, ascii_char_mask);

        let mut target_idxs: Vec<u32> = Vec::with_capacity(included_sessions.len());
        let mut seen: HashSet<u32> = HashSet::with_capacity(included_sessions.len());
        for s in included_sessions {
            let lower = s.to_ascii_lowercase();
            if let Some(&idx) = self.session_to_idx.get(&lower)
                && seen.insert(idx)
            {
                target_idxs.push(idx);
            }
        }
        if target_idxs.is_empty() {
            return Vec::new();
        }

        // Fast path for single-session scopes (already strictly ordered).
        if target_idxs.len() == 1
            && let Some(&only_idx) = target_idxs.first()
            && let Some(bucket) = self.by_session.get(only_idx as usize)
        {
            let mut hits = Vec::with_capacity(limit.min(bucket.len()));
            for &row_idx in bucket {
                let Some(row) = self.rows.get(row_idx) else {
                    continue;
                };
                if let Some(ref q) = needle {
                    if (row.char_mask & needle_mask) != needle_mask {
                        continue;
                    }
                    if !row.command_lower.contains(q.as_str()) {
                        continue;
                    }
                }
                hits.push(self.row_to_hit(row));
                if hits.len() >= limit {
                    break;
                }
            }
            return hits;
        }

        // Multi-session scopes: take up to `limit` newest matching rows per
        // session bucket, then merge by global row index (which is already
        // strictly ordered by `(timestamp_nanos DESC, id DESC)`).
        let mut matched_row_idxs: Vec<usize> = Vec::new();
        for sess_idx in target_idxs {
            let Some(bucket) = self.by_session.get(sess_idx as usize) else {
                continue;
            };
            let mut per_session = 0usize;
            for &row_idx in bucket {
                let Some(row) = self.rows.get(row_idx) else {
                    continue;
                };
                if let Some(ref q) = needle {
                    if (row.char_mask & needle_mask) != needle_mask {
                        continue;
                    }
                    if !row.command_lower.contains(q.as_str()) {
                        continue;
                    }
                }
                matched_row_idxs.push(row_idx);
                per_session = per_session.saturating_add(1);
                if per_session >= limit {
                    break;
                }
            }
        }

        matched_row_idxs.sort_unstable();
        matched_row_idxs.truncate(limit);

        let mut hits = Vec::with_capacity(matched_row_idxs.len());
        for row_idx in matched_row_idxs {
            if let Some(row) = self.rows.get(row_idx) {
                hits.push(self.row_to_hit(row));
            }
        }
        hits
    }

    fn resolve_session_indices<'a>(
        &self,
        sessions: impl Iterator<Item = &'a str>,
    ) -> HashSet<u32> {
        let mut out = HashSet::new();
        for s in sessions {
            if let Some(&idx) = self.session_to_idx.get(s) {
                out.insert(idx);
            } else if let Some(&idx) = self.session_to_idx.get(&s.to_ascii_lowercase()) {
                out.insert(idx);
            }
        }
        out
    }

    fn row_to_hit(&self, row: &CachedRow) -> HistoryHit {
        let session = self
            .sessions
            .get(row.session_idx as usize)
            .cloned()
            .unwrap_or_default();
        HistoryHit {
            id: row.id.clone(),
            source: HistorySource::AtuinCommands,
            timestamp_nanos: row.timestamp_nanos,
            display_snippet: sanitize_and_truncate(&row.command, DEFAULT_MAX_LINE_BYTES),
            cwd: Some(row.cwd.clone()),
            session_id: Some(session),
            exit_code: Some(row.exit),
            role: None,
        }
    }
}

#[inline]
fn ascii_char_mask(lower: &str) -> u64 {
    let mut mask = 0u64;
    for &b in lower.as_bytes() {
        mask |= 1u64 << (b & 63);
    }
    mask
}
