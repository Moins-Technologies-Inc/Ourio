//! Cycle-safe `WITH RECURSIVE ... UNION` correlation queries for
//! [`crate::SessionMapStore`].

use rusqlite::{Connection, params};

use crate::error::SessionMapError;

/// Pane-level query: traverses pane-level `resurrection_links` only, seeded
/// from the most recent active occupant of `(zellij_session, zellij_tab_id, zellij_pane_id)`.
pub(super) fn sessions_for_pane(
    conn: &Connection,
    zellij_session: &str,
    zellij_tab_id: &str,
    zellij_pane_id: &str,
) -> Result<Vec<String>, SessionMapError> {
    let mut stmt = conn.prepare(
        "WITH RECURSIVE related_lineages(lineage_id) AS (
             SELECT lineage_id
             FROM (
                 SELECT lineage_id
                 FROM session_bindings
                 WHERE zellij_session = ?1
                   AND zellij_tab_id = ?2
                   AND zellij_pane_id = ?3
                 ORDER BY last_seen_at_ms DESC, created_at_ms DESC, atuin_session_id DESC
                 LIMIT 1
             )
             UNION
             SELECT CASE
                 WHEN r.lineage_id = rl.lineage_id THEN pred_b.lineage_id
                 ELSE r.lineage_id
             END
             FROM related_lineages rl
             JOIN resurrection_links r
               ON r.predecessor_zellij_tab_id IS NOT NULL
              AND r.predecessor_zellij_pane_id IS NOT NULL
              AND r.predecessor_atuin_session_id IS NOT NULL
             JOIN session_bindings pred_b
               ON pred_b.atuin_session_id = r.predecessor_atuin_session_id
             WHERE r.lineage_id = rl.lineage_id
                OR pred_b.lineage_id = rl.lineage_id
         )
         SELECT DISTINCT b.atuin_session_id
         FROM session_bindings b
         JOIN related_lineages rl ON b.lineage_id = rl.lineage_id
         ORDER BY b.created_at_ms ASC, b.atuin_session_id ASC",
    )?;
    collect_strings(stmt.query_map(
        params![zellij_session, zellij_tab_id, zellij_pane_id],
        |r| r.get(0),
    )?)
}

/// Tab-level query: traverses pane-level `resurrection_links` only, keeping
/// sibling tabs and unrelated session-level edges isolated.
pub(super) fn sessions_for_tab(
    conn: &Connection,
    zellij_session: &str,
    zellij_tab_id: &str,
) -> Result<Vec<String>, SessionMapError> {
    let mut stmt = conn.prepare(
        "WITH RECURSIVE related_lineages(lineage_id) AS (
             SELECT DISTINCT lineage_id
             FROM session_bindings
             WHERE zellij_session = ?1
               AND zellij_tab_id = ?2
             UNION
             SELECT CASE
                 WHEN r.lineage_id = rl.lineage_id THEN pred_b.lineage_id
                 ELSE r.lineage_id
             END
             FROM related_lineages rl
             JOIN resurrection_links r
               ON r.predecessor_zellij_tab_id IS NOT NULL
              AND r.predecessor_zellij_pane_id IS NOT NULL
              AND r.predecessor_atuin_session_id IS NOT NULL
             JOIN session_bindings pred_b
               ON pred_b.atuin_session_id = r.predecessor_atuin_session_id
             WHERE r.lineage_id = rl.lineage_id
                OR pred_b.lineage_id = rl.lineage_id
         )
         SELECT DISTINCT b.atuin_session_id
         FROM session_bindings b
         JOIN related_lineages rl ON b.lineage_id = rl.lineage_id
         ORDER BY b.created_at_ms ASC, b.atuin_session_id ASC",
    )?;
    collect_strings(stmt.query_map(params![zellij_session, zellij_tab_id], |r| r.get(0))?)
}

/// Zellij-session query: traverses session-level resurrection history
/// (`successor -> predecessor`) and pane-level resurrection lineages.
pub(super) fn sessions_for_zellij_session(
    conn: &Connection,
    zellij_session: &str,
) -> Result<Vec<String>, SessionMapError> {
    let mut stmt = conn.prepare(
        "WITH RECURSIVE
         related_zj_sessions(zj_session) AS (
             SELECT ?1
             UNION
             SELECT r.predecessor_zellij_session
             FROM resurrection_links r
             JOIN related_zj_sessions rs ON r.successor_zellij_session = rs.zj_session
             WHERE r.predecessor_zellij_tab_id IS NULL
               AND r.predecessor_zellij_pane_id IS NULL
         ),
         related_lineages(lineage_id) AS (
             SELECT DISTINCT lineage_id
             FROM session_bindings
             WHERE zellij_session IN (SELECT zj_session FROM related_zj_sessions)
             UNION
             SELECT CASE
                 WHEN r.lineage_id = rl.lineage_id THEN pred_b.lineage_id
                 ELSE r.lineage_id
             END
             FROM related_lineages rl
             JOIN resurrection_links r
               ON r.predecessor_zellij_tab_id IS NOT NULL
              AND r.predecessor_zellij_pane_id IS NOT NULL
              AND r.predecessor_atuin_session_id IS NOT NULL
             JOIN session_bindings pred_b
               ON pred_b.atuin_session_id = r.predecessor_atuin_session_id
             WHERE r.lineage_id = rl.lineage_id
                OR pred_b.lineage_id = rl.lineage_id
         )
         SELECT DISTINCT b.atuin_session_id
         FROM session_bindings b
         JOIN related_lineages rl ON b.lineage_id = rl.lineage_id
         ORDER BY b.created_at_ms ASC, b.atuin_session_id ASC",
    )?;
    collect_strings(stmt.query_map(params![zellij_session], |r| r.get(0))?)
}

/// Workspace-level query: traverses session-level resurrection history and
/// pane-level resurrection lineages for every session in `ourio_workspace_id`.
pub(super) fn sessions_for_workspace(
    conn: &Connection,
    ourio_workspace_id: &str,
) -> Result<Vec<String>, SessionMapError> {
    let mut stmt = conn.prepare(
        "WITH RECURSIVE
         related_zj_sessions(zj_session) AS (
             SELECT DISTINCT zellij_session
             FROM session_bindings
             WHERE ourio_workspace_id = ?1
             UNION
             SELECT r.predecessor_zellij_session
             FROM resurrection_links r
             JOIN related_zj_sessions rs ON r.successor_zellij_session = rs.zj_session
             WHERE r.predecessor_zellij_tab_id IS NULL
               AND r.predecessor_zellij_pane_id IS NULL
         ),
         related_lineages(lineage_id) AS (
             SELECT DISTINCT lineage_id
             FROM session_bindings
             WHERE ourio_workspace_id = ?1
                OR zellij_session IN (SELECT zj_session FROM related_zj_sessions)
             UNION
             SELECT CASE
                 WHEN r.lineage_id = rl.lineage_id THEN pred_b.lineage_id
                 ELSE r.lineage_id
             END
             FROM related_lineages rl
             JOIN resurrection_links r
               ON r.predecessor_zellij_tab_id IS NOT NULL
              AND r.predecessor_zellij_pane_id IS NOT NULL
              AND r.predecessor_atuin_session_id IS NOT NULL
             JOIN session_bindings pred_b
               ON pred_b.atuin_session_id = r.predecessor_atuin_session_id
             WHERE r.lineage_id = rl.lineage_id
                OR pred_b.lineage_id = rl.lineage_id
         )
         SELECT DISTINCT b.atuin_session_id
         FROM session_bindings b
         JOIN related_lineages rl ON b.lineage_id = rl.lineage_id
         ORDER BY b.created_at_ms ASC, b.atuin_session_id ASC",
    )?;
    collect_strings(stmt.query_map(params![ourio_workspace_id], |r| r.get(0))?)
}

/// Window-level query: traverses session-level resurrection history and
/// pane-level resurrection lineages for every session in `ourio_window_id`.
pub(super) fn sessions_for_window(
    conn: &Connection,
    ourio_window_id: &str,
) -> Result<Vec<String>, SessionMapError> {
    let mut stmt = conn.prepare(
        "WITH RECURSIVE
         related_zj_sessions(zj_session) AS (
             SELECT DISTINCT zellij_session
             FROM session_bindings
             WHERE ourio_window_id = ?1
             UNION
             SELECT r.predecessor_zellij_session
             FROM resurrection_links r
             JOIN related_zj_sessions rs ON r.successor_zellij_session = rs.zj_session
             WHERE r.predecessor_zellij_tab_id IS NULL
               AND r.predecessor_zellij_pane_id IS NULL
         ),
         related_lineages(lineage_id) AS (
             SELECT DISTINCT lineage_id
             FROM session_bindings
             WHERE ourio_window_id = ?1
                OR zellij_session IN (SELECT zj_session FROM related_zj_sessions)
             UNION
             SELECT CASE
                 WHEN r.lineage_id = rl.lineage_id THEN pred_b.lineage_id
                 ELSE r.lineage_id
             END
             FROM related_lineages rl
             JOIN resurrection_links r
               ON r.predecessor_zellij_tab_id IS NOT NULL
              AND r.predecessor_zellij_pane_id IS NOT NULL
              AND r.predecessor_atuin_session_id IS NOT NULL
             JOIN session_bindings pred_b
               ON pred_b.atuin_session_id = r.predecessor_atuin_session_id
             WHERE r.lineage_id = rl.lineage_id
                OR pred_b.lineage_id = rl.lineage_id
         )
         SELECT DISTINCT b.atuin_session_id
         FROM session_bindings b
         JOIN related_lineages rl ON b.lineage_id = rl.lineage_id
         ORDER BY b.created_at_ms ASC, b.atuin_session_id ASC",
    )?;
    collect_strings(stmt.query_map(params![ourio_window_id], |r| r.get(0))?)
}

fn collect_strings<I>(iter: I) -> Result<Vec<String>, SessionMapError>
where
    I: Iterator<Item = Result<String, rusqlite::Error>>,
{
    let mut out = Vec::new();
    for item in iter {
        out.push(item?);
    }
    Ok(out)
}
