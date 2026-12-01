//! Metadata-only SQLite schema initialization, PRAGMA configuration, and
//! programmatic column inspection for [`crate::SessionMapStore`].

use rusqlite::{Connection, TransactionBehavior, params};

use crate::error::SessionMapError;
use crate::model::TableColumnInfo;

/// Current metadata schema version stored in `schema_meta`.
pub const SCHEMA_VERSION: u32 = 1;

const SCHEMA_SQL: &str = r"
CREATE TABLE IF NOT EXISTS schema_meta (
    key TEXT PRIMARY KEY NOT NULL,
    value TEXT NOT NULL
) STRICT;

CREATE TABLE IF NOT EXISTS session_bindings (
    atuin_session_id TEXT PRIMARY KEY NOT NULL,
    lineage_id TEXT NOT NULL,
    ourio_window_id TEXT NOT NULL,
    ourio_workspace_id TEXT NOT NULL,
    zellij_session TEXT NOT NULL,
    zellij_tab_id TEXT NOT NULL,
    zellij_pane_id TEXT NOT NULL,
    created_at_ms INTEGER NOT NULL,
    last_seen_at_ms INTEGER NOT NULL
) STRICT;

CREATE INDEX IF NOT EXISTS idx_session_bindings_lineage
    ON session_bindings (lineage_id);

CREATE INDEX IF NOT EXISTS idx_session_bindings_pane
    ON session_bindings (zellij_session, zellij_tab_id, zellij_pane_id);

CREATE INDEX IF NOT EXISTS idx_session_bindings_workspace
    ON session_bindings (ourio_workspace_id);

CREATE INDEX IF NOT EXISTS idx_session_bindings_window
    ON session_bindings (ourio_window_id);

CREATE INDEX IF NOT EXISTS idx_session_bindings_last_seen
    ON session_bindings (last_seen_at_ms);

CREATE TABLE IF NOT EXISTS resurrection_links (
    link_id INTEGER PRIMARY KEY AUTOINCREMENT,
    lineage_id TEXT NOT NULL,
    predecessor_atuin_session_id TEXT,
    predecessor_zellij_session TEXT NOT NULL,
    predecessor_zellij_tab_id TEXT,
    predecessor_zellij_pane_id TEXT,
    successor_atuin_session_id TEXT NOT NULL,
    successor_zellij_session TEXT NOT NULL,
    successor_zellij_tab_id TEXT NOT NULL,
    successor_zellij_pane_id TEXT NOT NULL,
    resurrected_at_ms INTEGER NOT NULL,
    FOREIGN KEY (predecessor_atuin_session_id)
        REFERENCES session_bindings(atuin_session_id)
        ON DELETE SET NULL,
    FOREIGN KEY (successor_atuin_session_id)
        REFERENCES session_bindings(atuin_session_id)
        ON DELETE CASCADE
) STRICT;

CREATE INDEX IF NOT EXISTS idx_resurrection_links_lineage
    ON resurrection_links (lineage_id);

CREATE INDEX IF NOT EXISTS idx_resurrection_links_predecessor
    ON resurrection_links (
        predecessor_zellij_session,
        predecessor_zellij_tab_id,
        predecessor_zellij_pane_id
    );

CREATE INDEX IF NOT EXISTS idx_resurrection_links_pred_atuin
    ON resurrection_links (predecessor_atuin_session_id);

CREATE INDEX IF NOT EXISTS idx_resurrection_links_successor
    ON resurrection_links (successor_atuin_session_id);
";

/// Configure required SQLite PRAGMAs (`busy_timeout`, `foreign_keys`,
/// `secure_delete`, and `journal_mode = WAL`).
pub(crate) fn configure_pragmas(conn: &Connection) -> Result<(), SessionMapError> {
    conn.pragma_update(None, "busy_timeout", 5000_i64)?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    conn.pragma_update(None, "secure_delete", "ON")?;

    let mode: String =
        conn.pragma_update_and_check(None, "journal_mode", "WAL", |row| row.get(0))?;
    if !mode.eq_ignore_ascii_case("wal") {
        return Err(SessionMapError::WalModeUnavailable { actual: mode });
    }
    Ok(())
}

/// Create metadata tables/indexes if absent and verify `schema_version`
/// inside an `IMMEDIATE` transaction so concurrent `open` calls never race.
pub(crate) fn initialize_schema(conn: &mut Connection) -> Result<(), SessionMapError> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    tx.execute_batch(SCHEMA_SQL)?;
    tx.execute(
        "INSERT OR IGNORE INTO schema_meta (key, value) VALUES ('schema_version', ?1)",
        params![SCHEMA_VERSION.to_string()],
    )?;

    let raw: String = tx.query_row(
        "SELECT value FROM schema_meta WHERE key = 'schema_version'",
        [],
        |row| row.get(0),
    )?;
    let found = raw.parse::<u32>().unwrap_or(0);
    if found != SCHEMA_VERSION {
        return Err(SessionMapError::UnsupportedSchemaVersion {
            found,
            supported: SCHEMA_VERSION,
        });
    }

    tx.commit()?;
    Ok(())
}

/// Query `PRAGMA table_info` across every user table in deterministic order.
pub(crate) fn inspect_schema_columns(
    conn: &Connection,
) -> Result<Vec<TableColumnInfo>, SessionMapError> {
    let mut table_stmt = conn.prepare(
        "SELECT name FROM sqlite_master
         WHERE type = 'table' AND name NOT LIKE 'sqlite_%'
         ORDER BY name ASC",
    )?;
    let mut tables = Vec::new();
    for item in table_stmt.query_map([], |r| r.get::<_, String>(0))? {
        tables.push(item?);
    }

    let mut result = Vec::new();
    for table in tables {
        let escaped = table.replace('"', "\"\"");
        let pragma_sql = format!("PRAGMA table_info(\"{escaped}\")");
        let mut col_stmt = conn.prepare(&pragma_sql)?;
        let rows = col_stmt.query_map([], |row| {
            let column_name: String = row.get(1)?;
            let data_type: String = row.get(2)?;
            let not_null: i64 = row.get(3)?;
            let pk: i64 = row.get(5)?;
            Ok(TableColumnInfo {
                table_name: table.clone(),
                column_name,
                data_type,
                not_null: not_null != 0,
                primary_key: pk != 0,
            })
        })?;
        for item in rows {
            result.push(item?);
        }
    }
    Ok(result)
}
