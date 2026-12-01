//! Write transaction helpers for [`crate::SessionMapStore`]: binding upserts,
//! pane-level and session-level resurrection recording, cycle detection, and
//! idempotent link deduplication.

use rusqlite::{OptionalExtension, Transaction, params};

use crate::error::SessionMapError;
use crate::model::ValidatedBinding;

/// Record a pane-level resurrection (`PredecessorRef::Pane`) inside an
/// `IMMEDIATE` transaction.
pub(super) fn record_pane_resurrection_tx(
    tx: &Transaction<'_>,
    pred_session: &str,
    pred_tab: &str,
    pred_pane: &str,
    valid: &ValidatedBinding,
) -> Result<String, SessionMapError> {
    let duplicate_lineage: Option<String> = tx
        .query_row(
            "SELECT lineage_id
             FROM resurrection_links
             WHERE predecessor_atuin_session_id IS NOT NULL
               AND predecessor_zellij_session = ?1
               AND predecessor_zellij_tab_id = ?2
               AND predecessor_zellij_pane_id = ?3
               AND successor_atuin_session_id = ?4
             ORDER BY link_id DESC
             LIMIT 1",
            params![pred_session, pred_tab, pred_pane, valid.atuin_session_id],
            |row| row.get(0),
        )
        .optional()?;

    if let Some(dup_lineage) = duplicate_lineage {
        return upsert_binding_tx(tx, valid, Some(&dup_lineage));
    }

    let predecessor: Option<(String, String)> = tx
        .query_row(
            "SELECT atuin_session_id, lineage_id
             FROM session_bindings
             WHERE zellij_session = ?1
               AND zellij_tab_id = ?2
               AND zellij_pane_id = ?3
               AND atuin_session_id != ?4
             ORDER BY last_seen_at_ms DESC, created_at_ms DESC, atuin_session_id DESC
             LIMIT 1",
            params![pred_session, pred_tab, pred_pane, valid.atuin_session_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;

    let Some((pred_atuin_id, pred_lineage)) = predecessor else {
        let self_on_pane: Option<i64> = tx
            .query_row(
                "SELECT 1
                 FROM session_bindings
                 WHERE zellij_session = ?1
                   AND zellij_tab_id = ?2
                   AND zellij_pane_id = ?3
                   AND atuin_session_id = ?4
                 LIMIT 1",
                params![pred_session, pred_tab, pred_pane, valid.atuin_session_id],
                |row| row.get(0),
            )
            .optional()?;
        if self_on_pane.is_some() {
            return Err(SessionMapError::ResurrectionCycle {
                reason: "cannot resurrect a session into itself",
            });
        }
        return Err(SessionMapError::PredecessorNotFound);
    };

    let cycle_detected: Option<i64> = tx
        .query_row(
            "WITH RECURSIVE descendants(atuin_id) AS (
                 SELECT ?1
                 UNION
                 SELECT r.successor_atuin_session_id
                 FROM resurrection_links r
                 JOIN descendants d ON r.predecessor_atuin_session_id = d.atuin_id
                 WHERE r.predecessor_atuin_session_id IS NOT NULL
             )
             SELECT 1 FROM descendants WHERE atuin_id = ?2 LIMIT 1",
            params![valid.atuin_session_id, pred_atuin_id],
            |row| row.get(0),
        )
        .optional()?;

    if cycle_detected.is_some() {
        return Err(SessionMapError::ResurrectionCycle {
            reason: "ancestor cycle in pane resurrection graph",
        });
    }

    // Preserve spawn-before-resurrection continuity: if the successor already
    // had an existing lineage with attached children, merge that lineage into
    // the predecessor's lineage so no children are orphaned.
    let existing_lineage: Option<String> = tx
        .query_row(
            "SELECT lineage_id FROM session_bindings WHERE atuin_session_id = ?1",
            params![valid.atuin_session_id],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(existing) = existing_lineage
        && existing != pred_lineage
    {
        tx.execute(
            "UPDATE session_bindings SET lineage_id = ?1 WHERE lineage_id = ?2",
            params![pred_lineage, existing],
        )?;
        tx.execute(
            "UPDATE resurrection_links SET lineage_id = ?1 WHERE lineage_id = ?2",
            params![pred_lineage, existing],
        )?;
    }

    let lineage_id = upsert_binding_tx(tx, valid, Some(&pred_lineage))?;

    tx.execute(
        "INSERT INTO resurrection_links (
            lineage_id,
            predecessor_atuin_session_id,
            predecessor_zellij_session,
            predecessor_zellij_tab_id,
            predecessor_zellij_pane_id,
            successor_atuin_session_id,
            successor_zellij_session,
            successor_zellij_tab_id,
            successor_zellij_pane_id,
            resurrected_at_ms
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![
            lineage_id,
            pred_atuin_id,
            pred_session,
            pred_tab,
            pred_pane,
            valid.atuin_session_id,
            valid.zellij_session,
            valid.zellij_tab_id,
            valid.zellij_pane_id,
            valid.created_at_ms,
        ],
    )?;

    Ok(lineage_id)
}

/// Record a session-level resurrection (`PredecessorRef::Session`) inside an
/// `IMMEDIATE` transaction without overwriting unrelated sibling pane lineages.
pub(super) fn record_session_resurrection_tx(
    tx: &Transaction<'_>,
    pred_session: &str,
    valid: &ValidatedBinding,
) -> Result<String, SessionMapError> {
    let pred_exists: Option<i64> = tx
        .query_row(
            "SELECT 1 FROM session_bindings WHERE zellij_session = ?1 LIMIT 1",
            params![pred_session],
            |row| row.get(0),
        )
        .optional()?;
    if pred_exists.is_none() {
        return Err(SessionMapError::PredecessorNotFound);
    }

    let duplicate_exists: Option<i64> = tx
        .query_row(
            "SELECT 1
             FROM resurrection_links
             WHERE predecessor_zellij_session = ?1
               AND predecessor_zellij_tab_id IS NULL
               AND predecessor_zellij_pane_id IS NULL
               AND successor_atuin_session_id = ?2
             LIMIT 1",
            params![pred_session, valid.atuin_session_id],
            |row| row.get(0),
        )
        .optional()?;

    if duplicate_exists.is_some() {
        return upsert_binding_tx(tx, valid, None);
    }

    let other_in_pred: Option<i64> = tx
        .query_row(
            "SELECT 1 FROM session_bindings
             WHERE zellij_session = ?1 AND atuin_session_id != ?2
             LIMIT 1",
            params![pred_session, valid.atuin_session_id],
            |row| row.get(0),
        )
        .optional()?;
    if other_in_pred.is_none() {
        return Err(SessionMapError::ResurrectionCycle {
            reason: "cannot resurrect a session binding into itself",
        });
    }

    if valid.zellij_session != pred_session {
        let self_in_pred: Option<i64> = tx
            .query_row(
                "SELECT 1 FROM session_bindings
                 WHERE atuin_session_id = ?1 AND zellij_session = ?2
                 LIMIT 1",
                params![valid.atuin_session_id, pred_session],
                |row| row.get(0),
            )
            .optional()?;
        if self_in_pred.is_some() {
            return Err(SessionMapError::ResurrectionCycle {
                reason: "cannot resurrect a session binding into its own Zellij session",
            });
        }

        let session_cycle: Option<i64> = tx
            .query_row(
                "WITH RECURSIVE reachable_sessions(zj_session) AS (
                     SELECT ?1
                     UNION
                     SELECT r.successor_zellij_session
                     FROM resurrection_links r
                     JOIN reachable_sessions rs
                       ON r.predecessor_zellij_session = rs.zj_session
                     WHERE r.predecessor_zellij_tab_id IS NULL
                       AND r.predecessor_zellij_pane_id IS NULL
                 )
                 SELECT 1 FROM reachable_sessions WHERE zj_session = ?2 LIMIT 1",
                params![valid.zellij_session, pred_session],
                |row| row.get(0),
            )
            .optional()?;
        if session_cycle.is_some() {
            return Err(SessionMapError::ResurrectionCycle {
                reason: "ancestor cycle in session resurrection graph",
            });
        }
    }

    // Keep pane lineages distinct: do NOT overwrite sibling panes in pred_session.
    let lineage_id = upsert_binding_tx(tx, valid, None)?;

    tx.execute(
        "INSERT INTO resurrection_links (
            lineage_id,
            predecessor_atuin_session_id,
            predecessor_zellij_session,
            predecessor_zellij_tab_id,
            predecessor_zellij_pane_id,
            successor_atuin_session_id,
            successor_zellij_session,
            successor_zellij_tab_id,
            successor_zellij_pane_id,
            resurrected_at_ms
         ) VALUES (?1, NULL, ?2, NULL, NULL, ?3, ?4, ?5, ?6, ?7)",
        params![
            lineage_id,
            pred_session,
            valid.atuin_session_id,
            valid.zellij_session,
            valid.zellij_tab_id,
            valid.zellij_pane_id,
            valid.created_at_ms,
        ],
    )?;

    Ok(lineage_id)
}

/// Insert or update a binding row, resolving same-pane lineage from the most
/// recent active occupant (`last_seen_at_ms DESC, created_at_ms DESC`).
pub(super) fn upsert_binding_tx(
    tx: &Transaction<'_>,
    valid: &ValidatedBinding,
    forced_lineage: Option<&str>,
) -> Result<String, SessionMapError> {
    let existing_lineage: Option<String> = tx
        .query_row(
            "SELECT lineage_id FROM session_bindings WHERE atuin_session_id = ?1",
            params![valid.atuin_session_id],
            |row| row.get(0),
        )
        .optional()?;

    let lineage_id = if let Some(forced) = forced_lineage {
        forced.to_owned()
    } else if let Some(existing) = existing_lineage {
        existing
    } else {
        let same_pane_lineage: Option<String> = tx
            .query_row(
                "SELECT lineage_id FROM session_bindings
                 WHERE zellij_session = ?1
                   AND zellij_tab_id = ?2
                   AND zellij_pane_id = ?3
                 ORDER BY last_seen_at_ms DESC, created_at_ms DESC, atuin_session_id DESC
                 LIMIT 1",
                params![
                    valid.zellij_session,
                    valid.zellij_tab_id,
                    valid.zellij_pane_id
                ],
                |row| row.get(0),
            )
            .optional()?;
        same_pane_lineage.unwrap_or_else(|| format!("lin:{}", valid.atuin_session_id))
    };

    tx.execute(
        "INSERT INTO session_bindings (
            atuin_session_id,
            lineage_id,
            ourio_window_id,
            ourio_workspace_id,
            zellij_session,
            zellij_tab_id,
            zellij_pane_id,
            created_at_ms,
            last_seen_at_ms
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
         ON CONFLICT(atuin_session_id) DO UPDATE SET
            lineage_id = excluded.lineage_id,
            ourio_window_id = excluded.ourio_window_id,
            ourio_workspace_id = excluded.ourio_workspace_id,
            zellij_session = excluded.zellij_session,
            zellij_tab_id = excluded.zellij_tab_id,
            zellij_pane_id = excluded.zellij_pane_id,
            created_at_ms = MIN(session_bindings.created_at_ms, excluded.created_at_ms),
            last_seen_at_ms = MAX(session_bindings.last_seen_at_ms, excluded.last_seen_at_ms)",
        params![
            valid.atuin_session_id,
            lineage_id,
            valid.ourio_window_id,
            valid.ourio_workspace_id,
            valid.zellij_session,
            valid.zellij_tab_id,
            valid.zellij_pane_id,
            valid.created_at_ms,
            valid.last_seen_at_ms,
        ],
    )?;

    Ok(lineage_id)
}
