# OUR-M3-1: Embedded Atuin Integration (`ourio-atuin`)

- **Repository:** `Ourio` (product branch `ouro/main`)
- **Issue:** `Moins-Technologies-Inc/Ourio#18`
- **Crate path:** `ourio/ourio-atuin/` (standalone crate; root Rio `Cargo.toml` stays untouched)
- **Toolchain / Edition:** Rust `1.100.0`, Edition 2024, `#![forbid(unsafe_code)]`, clippy `-D warnings`

## 1. Architecture & Owner Decisions

### OD-3 (Option C): Strictly Read-Only Embedded Reader + Schema-Skew Guard + CLI Fallback
- **Schema guard (`schema.rs`):** Before opening `history.db`, `inspect_history_db` rejects `..` components, walks every existing ancestor via `symlink_metadata`, rejects leaf symlinks and non-regular files, rejects symlinked SQLite sidecars (`-wal`, `-shm`, `-journal`), opens strictly read-only (`SQLITE_OPEN_READ_ONLY`, `PRAGMA query_only = ON`), verifies `(dev, ino)` across inspection and open, and checks all 12 `_sqlx_migrations` versions AND SHA-384 checksums plus required `history` columns for `atuin-client 18.25.1`.
- **Embedded reader (`reader.rs`, `EmbeddedAtuinReader`):** Never calls `atuin_client::database::Sqlite::new` (which opens RW, mutates WAL, runs `PRAGMA optimize`, spawns `Compactor`, and runs `sqlx::migrate!`). Instead opens `atuin_common::db::sqlite::Sqlite::builder(path).access(Access::ReadOnly)`, disables SQLx statement and slow-statement logging (`disable_statement_logging()` + `log_slow_statements(LevelFilter::Off, ...)` + `PRAGMA query_only = ON`), recycles idle connections, re-verifies `(dev, ino)` and `_sqlx_migrations` versions + checksums on the open read-only pool, and wraps `atuin_client::database::Sqlite::from(common)`.
- **Direct read-only SQLite reader (`reader.rs`, `ReadOnlyAtuinReader`):** Uses `rusqlite` strictly read-only with `PRAGMA query_only = ON`, explicit `Option<Vec<String>>` session filtering (`None` = unrestricted, `Some([])` = 0 rows), and automatic chunking (`<= 500` sessions per `IN (?)` batch) to stay well below SQLite's variable limit.
- **Schema-skew CLI fallback (`cli_fallback.rs`, `CliAtuinFallback`):** When `inspect_history_db` reports `SchemaSkew`, callers can invoke `atuin search --format` directly via `argv` (zero shell evaluation), delimited with ASCII Unit Separator (`0x1f`) and Record Separator (`0x1e`), `--` before query text, bounded stdout (4 MiB default), and wall-clock timeout (5 s default) with child kill/reap.

### OD-4 (Option A): Sidecar Session Correlation Across Zellij Resurrection
- `SessionMap` (`session_map.rs`) persists 1-to-1 `ATUIN_SESSION -> PaneCoordinate` records atomically (`0700` dir, `0600` file via fd `set_permissions` before `sync_all`, `O_NOFOLLOW`, parent directory `fsync`).
- `HistoryScope::Pane`, `HistoryScope::Tab`, and `HistoryScope::ZellijSession` match on logical Zellij coordinates (`zellij_session`, `tab_id`, `pane_id`) so resurrected sessions preserve history continuity even when re-attached in a different Ourio window or workspace.
- `HistoryScope::Window` and `HistoryScope::Workspace` restrict to explicit `(window_id, workspace_id)` boundaries.
- `HistoryScope::Combined` returns only correlated sessions (0 rows on an empty `SessionMap`); `HistoryScope::Global` explicitly queries unfiltered history.

### OD-5 (Option A): Local-Only Privacy Defaults
- `LocalOnlyConfig` (`config.rs`) renders local-only TOML (`auto_sync = false`, `update_check = false`, `secrets_filter = true`, `[output] enabled/sync = false`, `[threads] enabled = false`, `[pty_proxy] enabled = false`, `[daemon] sync_frequency = 0`) and exposes `atuin init fish --disable-up-arrow`.
- `validate_local_only_toml` validates strictly on the raw `toml::Table` AST (rejecting legacy/unchecked bypasses including `[threads] capture`, `[ai]` / `[ai.sessions]` / `[ai] endpoint`, `[pty_proxy] enabled/enable`, `[__debug__]`, non-zero `[daemon] sync_frequency`, non-empty `sync_address`, `[sync] records = true`) AND against `atuin_client::settings::Settings::validate_str`.
- `ValidatedLocalConfig` keeps all fields private with `#[must_use]` getters.
- Command strings, query strings, and secrets are never emitted to `tracing` or `Debug` output.

## 2. Direct Dependency Justification

| Crate | Version | License | Purpose & Maintenance / Size Note |
|---|---|---|---|
| `atuin-client` | `=18.25.1` (`default-features = false`) | MIT | Upstream Atuin client search engine, `History` model, and canonical `Settings::validate_str`; exact-pinned to match embedded migration set. |
| `atuin-common` | `=18.25.1` (`default-features = false`, `features = ["sqlite"]`) | MIT | Already transitive via `atuin-client` (zero extra crates); provides `Access::ReadOnly` `SqliteBuilder` to avoid `Sqlite::new`'s RW/migration/compactor side effects. |
| `sqlx` | `0.9.1` (`default-features = false`, `features = ["sqlite"]`) | MIT OR Apache-2.0 | Already transitive via `atuin-common` (zero extra crates); required to call `ConnectOptions::disable_statement_logging`, `log_slow_statements`, and post-open `_sqlx_migrations` checksum re-verification. |
| `log` | `0.4.35` | MIT OR Apache-2.0 | Already transitive via `sqlx` (zero extra crates); provides `log::LevelFilter::Off` for `ConnectOptions::log_slow_statements`. |
| `rusqlite` | `0.32.1` (`default-features = false`) | MIT | Minimal synchronous read-only SQLite driver (`SQLITE_OPEN_READ_ONLY`, `PRAGMA query_only = ON`) sharing `libsqlite3-sys` with `sqlx-sqlite`. |
| `serde` | `1.0.229` (`features = ["derive"]`) | MIT OR Apache-2.0 | Sidecar `SessionMap` JSON serialization/deserialization. |
| `serde_json` | `1.0.154` | MIT OR Apache-2.0 | Human-inspectable atomic JSON persistence for `SessionMap`. |
| `thiserror` | `2.0.21` | MIT OR Apache-2.0 | Typed library error enum (`AtuinError`) per OuroHub Rust standards. |
| `toml` | `1.2.2` | MIT OR Apache-2.0 | Raw TOML AST parsing (`toml::Table`) to reject legacy/unchecked privacy bypasses before `Settings::validate_str`. |
| `tracing` | `0.1.44` | MIT | Structured logging without secrets or command text. |

## 3. Multi-Tenancy & Privacy Boundaries

- `ourio-atuin` is a local desktop client crate in a public-tier repository; it stores no remote credentials, makes zero outbound network calls in local-only mode, and operates solely on the local user's configured paths.
- Tests use exclusively disposable `tempfile::tempdir()` fixtures and synthetic command strings; real user Atuin directories are never read or modified.
