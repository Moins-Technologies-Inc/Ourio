# Ourio Native Stack Architecture & Delivery Plan

**Status:** Planned
**Owner app/crate:** `apps/ouro-terminal` (Ourio, public upstream-bound fork of `raphamorim/rio`, branch `ouro/main`)
**Matrix:** `FEATURES.md` (`OUR-001`–`OUR-036`)
**Tracking:** `Moins-Technologies-Inc/Ourio#6`, `Moins-Technologies-Inc/OuroHub#258`

---

## 1. Plan

### Purpose and user-visible behaviour
Deliver a Linux x86_64 Wayland-first native terminal stack uniting **Ourio + Zellij + Atuin** as the default experience, with clean **Hermes Agent** session recovery, a customizable native workspace switcher/sidebar/overview (integrating `OurioPicker`), Phase 1 + Phase 2 Zellij integration up to native `RenderFrame` per-pane rendering, a visual KDL/workspace layout editor, a versioned native plugin bridge, a capability-separated automation API (SDK/socket/JSON-RPC/CLI/MCP), Linux QoL (Quake dropdown, OuroSearch runner, Wayland tray, notifications, recordings/export, heatmaps, AccessKit, conflict detector), a typed settings adapter (`Terminal > Ourio > Zellij`), and an optional public-IPC OuroWarden bridge.

### Non-goals
- No macOS Spotlight or macOS menu-bar integration (hub rule Q6; upstream cross-platform Rio code is left untouched, not deleted).
- No fork of Zellij or Atuin unless a Phase 2/M3 spike proves upstream cannot meet a requirement (`OD-1`, `OD-3`).
- No silent migration or overwriting of existing user Rio, Zellij, Atuin, or shell configs/history.
- No dependency on private OuroHub repositories (`libs/shared`, private OuroWarden crates).
- No default telemetry, cloud history sync, raw output capture (`atuin-pty-proxy`), or AI thread capture (`[threads]`).

### Multi-tenancy
Desktop terminal application: **single-tenant per local OS user account**, isolated by Linux UID, `$XDG_CONFIG_HOME`, `$XDG_STATE_HOME`, and `$XDG_RUNTIME_DIR` (`0700` dirs, `0600` sockets). Multiple workspaces per user are logically isolated (separate Zellij sessions, sidecar workspace tags, and per-workspace theme/layout configs). No cross-user shared sockets or databases; every Unix socket verifies `SO_PEERCRED` UID equality.

### Core Architecture

#### A. Zellij Integration (Two-Phase)
- **Phase 1 (M2 — Stock Zellij Side Channel, zero fork):**
  - Ourio launches Zellij (`v0.46.1+`) inside a managed PTY (`NavigationMode::Plain`) with an opt-in Ourio background WASM plugin (`load_plugins`), subscribing to `zellij events` (`SessionEvent` JSON) and sending commands via `zellij pipe` / `zellij action`.
  - Protocol sync: OSC 7 (focused pane CWD), OSC 133 (prompt/command lifecycle & exit code), OSC 52 (clipboard write; read opt-in), OSC 7501 (activity/progress/attention — already supported in both Zellij `v0.46` and Ourio), and Kitty graphics inside Zellij panes.
  - Multi-client sizing: verify Zellij `v0.45+` (PR #5133) cross-tab non-clamping; auto-park off-screen/minimized Ourio windows so they never clamp active panes (`OD-2`).
- **Phase 2 (M5 — Native `RenderFrame` Client):**
  - Speak Zellij's `contract_version_1` Unix socket protobuf IPC directly, negotiating `StructuredRenderSupport { supported: true, row_shifts: true }` and decoding `RenderFrame` (`structured_render.rs`: `WireCell`, `ClusterRecord`, `LinkRecord`, `ScrollRecord`/`ShiftRecord`, `GraphicsRecord` `SharedFile`/`Inline`, `GeometryRecord` `PaneRect`) with `RenderFrameAck` flow control.
  - Pair with an M5 spike + upstream proposal for `PaneId`-tagged row streaming and off-screen tab state (`OD-1`).

#### B. Atuin Integration (Option C Hybrid + Sidecar DB)
- System `atuin` (`v18.25.1+`) and `atuin-daemon` own all writes and encrypted `records`/`history.db`. **Ourio never mutates `history.db` directly** and never links internal `atuin-client` crates (avoiding API churn and `StrictVersionInterceptor` `BUILD_STR` mismatch).
- Default Ourio-managed config enforces `auto_sync = false`, `update_check = false`, `secrets_filter = true`, `[output].enabled = false`, `[threads].enabled = false` (`OD-5`).
- Additive shell hooks (Fish first-class with `--disable-up-arrow` / `$fish_private_mode` preserved; Bash/Zsh supported) with `Ctrl-R` escape hatch and plain-shell fallback.
- **Ourio Sidecar Correlation DB (`$XDG_STATE_HOME/ourio/session-map.db`):** SQLite WAL database storing **only** metadata `(atuin_session_uuid, ourio_window_id, ourio_workspace_id, zellij_session, zellij_tab_id, zellij_pane_id, created_at, closed_at)` — never command text or secrets. Enables scoped search (`window > workspace > zellij_session > tab > pane`) across resurrections while cleanly separating Atuin command history, terminal scrollback/output search, and Hermes transcript history.

#### C. Clean Hermes Agent Recovery (M4)
- Register exact pane resurrection command via `zellij action set-resurrection-command "hermes --resume <id> --in <cwd>"` (with immediate wrapper fallback `"hermes -c --in $PWD"` leveraging `$HOME/.hermes/terminal-sessions/` per-Zellij-pane breadcrumbs, `OD-6`).
- Enforce `serialize_pane_viewport false` for alt-screen/agent panes so Zellij never replays mangled ANSI frames before Hermes boots cleanly into a fresh alternate screen from `$HOME/.hermes/state.db`.

#### D. Plugin Bridge, Automation API, Settings & OuroWarden
- **Native plugin bridge (`ourio.ui.v1`, M6):** Versioned messages over `zellij pipe` exposing native menus/dialogs, toolbars, sidebars, status widgets, command palette, notifications, file pickers, workspace actions, and theme extensions. Existing WASM plugins work unchanged; every capability maps strictly to Zellij's 17 `PermissionType` variants (`OD-7`).
- **Automation API (M7):** `$XDG_RUNTIME_DIR/ourio/ctl-<pid>.sock` (`0600`, `SO_PEERCRED`), JSON-RPC 2.0 with separate `observe` (read-only) and `control` (active input, off by default) capabilities, Rust SDK (`ourio-automation`), `ourio ctl` CLI, and optional MCP server (`OD-8`).
- **Settings adapter (M9):** Shared typed schema for `Terminal > Ourio > Zellij (multiplexer)` and Atuin settings supporting `explain`, `preview`, and `validate`.
- **OuroWarden bridge (M9):** Optional public IPC capability protocol (`org.ouro.SecretsBridge1`, `OD-9`) for SSH agent status, secret prompt, and auto-fill with `zeroize` transient buffers and zero private crate deps.

### Config Keys (Representative Top-Level Namespace)
| Key | Type | Default | Layer |
|---|---|---|---|
| `stack.mode` | `"default" \| "plain"` | `"default"` | Ourio TOML / CLI `--plain` |
| `zellij.integration` | `"side_channel" \| "render_frame" \| "off"` | `"side_channel"` | Ourio TOML |
| `zellij.park_offscreen_clients` | `bool` | `true` | Ourio TOML |
| `atuin.enabled` | `bool` | `true` | Ourio TOML |
| `atuin.local_only` | `bool` | `true` | Ourio TOML |
| `atuin.query_backend` | `"readonly_sqlite" \| "cli"` | `"readonly_sqlite"` | Ourio TOML |
| `automation.enabled` | `bool` | `false` | Ourio TOML |
| `automation.allow_control` | `bool` | `false` | Ourio TOML |
| `ui.reduced_motion` | `bool` | `false` (respects desktop pref) | Ourio TOML |
| `ourowarden.ipc_enabled` | `bool` | `false` | Ourio TOML |

---

## 2. Skip (Reuse & Dependency Justification)

| Candidate crate / app / IPC | Maturity & Licence | Already in graph? | Decision |
|---|---|---|---|
| Upstream Rio (`rio-vt`, `sugarloaf`, `rio-backend`, `ToggleQuake`, OSC 7/133/7501, Kitty graphics) | `0.6.0`, active, MIT | Yes | **Reuse** as core renderer/VT engine |
| `zellij` (`v0.46.1+`) CLI/IPC/WASM | Active, MIT | External runtime | **Reuse** stock binary via IPC/plugin; no fork |
| `atuin` (`v18.25.1+`) CLI/daemon | Active, MIT | External runtime | **Reuse** stock binary + read-only SQLite; do not embed `atuin-client` |
| `zbus` (`4.4.0`) | Active, MIT | Yes (`Cargo.toml:74`) | **Reuse** for Wayland StatusNotifierItem, Notifications, OuroSearch/OuroWarden D-Bus |
| `tracing` (`0.1.41`), `serde`, `criterion` | Active, MIT/Apache-2.0 | Yes | **Reuse** |
| `rusqlite` (bundled/system, read-only + sidecar) | Mature, MIT | Proposed (M3) | **Evaluate in M3** (justify exact version, `bundled` vs system libsqlite3, size) |
| `prost` (for Zellij `contract_version_1` IPC) | Mature, Apache-2.0 | Proposed (M5) | **Evaluate in M5** spike before adding to workspace |
| `accesskit` + `accesskit_unix` | Active, MIT/Apache-2.0 | Proposed (M8) | **Evaluate in M8** for AT-SPI2 screen-reader tree |
| `kdl` (for visual layout editor) | Active, Apache-2.0 | Proposed (M6) | **Evaluate in M6** for lossless KDL round-trip |
| `zeroize` | Mature, MIT/Apache-2.0 | Proposed (M9) | **Evaluate in M9** for transient secret buffers |

**Custom code that remains:** Workspace model/UI, `OurioPicker` integration, Zellij bridge & `RenderFrame` client, sidecar correlation DB, scoped history palette, Hermes resurrection wrapper, visual layout editor, plugin bridge, automation socket/CLI/MCP, settings schema adapter, and OuroWarden public IPC client.

---

## 3. Remove (Cascade, Refactor & Rollback)

- **Systems affected:** `frontends/rioterm` (UI chrome, sidebar, workspace switcher, event loop), `rio-backend` (typed config additions), new workspace crates under `ouro-*` (additive only; minimal diff to upstream Rio files for clean upstream sync).
- **Simplest design chosen:** Additive crates + thin hooks into `rioterm` so `.github/ouro/upstream_sync.py` stays mergeable against `raphamorim/rio`.
- **Rollback & plain-shell recovery:**
  - Passing `--plain` or setting `stack.mode = "plain"` bypasses Zellij, Atuin hooks, plugin bridge, and automation socket completely, launching the user's `$SHELL` directly.
  - Existing user configs (`~/.config/rio`, `~/.config/zellij`, `~/.config/atuin`, shell rc files) are never overwritten; Ourio writes its managed state under `$XDG_CONFIG_HOME/ourio` and `$XDG_STATE_HOME/ourio`.

---

## 4. Optimize

- **Data layout & ownership:** Single-threaded UI/render loop on `sugarloaf` (`wgpu`) with lock-free/bounded channels (`crossbeam` or `std::sync::mpsc`) from background IPC/SQLite/Zellij reader threads. Zero blocking I/O on the render or input thread.
- **Allocation & I/O budget:** Reuse `RenderFrame` cell buffers across frames; bounded ring-buffer scrollback memory cap per pane; read-only SQLite queries run on a dedicated worker thread with prepared statements and `LIMIT`.
- **Hot paths:** Keystroke -> PTY/IPC write -> `RenderFrame`/VT decode -> `sugarloaf` draw; Kitty `SharedFile` (`/dev/shm`) zero-copy mmap path; idle frame loop sleeps on epoll/Wayland events (zero-wakeup idle).

---

## 5. Failure Modes & Trust Boundaries

| Failure | Cause | Detection | Handling | User Message |
|---|---|---|---|---|
| `zellij` binary missing or incompatible contract | External | Startup version/contract probe | Fall back to plain shell if allowed; log structured warning | "Zellij unavailable; started plain shell (see Settings > Terminal)." |
| `zellij` server crash or socket disconnect | External | EOF / broken pipe on IPC | Offer one-click reconnect or plain-shell pane; preserve workspace metadata | "Zellij session disconnected. [Reconnect] [Open Plain Shell]" |
| `atuin` binary missing or `history.db` locked/corrupt | External | Probe / SQLite `SQLITE_BUSY` or schema mismatch | Degrade to CLI or disable Atuin palette gracefully; never mutate DB | "Atuin history unavailable; shell fallback active." |
| Hermes resurrection fails or stale session ID | External | Non-zero exit on resurrect | Fall back to fresh shell in recorded CWD with diagnostic banner | "Hermes session could not resume; opened fresh shell in <dir>." |
| Malformed OSC/DCS/plugin payload | Untrusted PTY/plugin | Parser bounds & schema validator | Drop sequence, increment counter, never panic | Silent drop (+ optional debug indicator) |
| Unauthorized automation `control` request | External client | Missing `control` capability or UID mismatch | Reject with JSON-RPC `-32001` Unauthorized; audit log event | (API error only; no secret/payload logged) |
| OuroWarden IPC unavailable | External | D-Bus/socket connect timeout | Disable auto-fill badge gracefully; normal terminal unaffected | "Secrets provider unavailable." |

### Trust Boundaries
1. **Untrusted PTY output (OSC 7/52/133/7501, Kitty graphics):** Strictly length-bounded, UTF-8/path validated; OSC 52 read disabled by default; OSC 7 paths canonicalized before editor launch; Kitty `SharedFile` paths restricted to `/dev/shm` with size caps.
2. **Zellij WASM plugins (`ourio.ui.v1`):** Every native UI action requires the matching Zellij `PermissionType` (no privilege escalation beyond the 17 permissions); file pickers and elevated dialogs require explicit user interaction.
3. **Automation socket & MCP:** `0600` socket in `$XDG_RUNTIME_DIR` + `SO_PEERCRED` UID verification + strict `observe` vs `control` capability split (`control` off by default).
4. **OuroWarden IPC:** Transient secret bytes held in `zeroize` buffers, injected directly into focused PTY only on explicit user confirmation, never written to disk, scrollback, sidecar DB, or logs.

---

## 6. Logging (`tracing`)

**Hard rule:** Never log command strings, scrollback contents, terminal payloads, environment secrets, or personal file paths at any log level.

| Level | Event | Structured Fields |
|---|---|---|
| `error` | `zellij_ipc_disconnect`, `sidecar_db_error`, `plugin_permission_denied`, `automation_auth_denied` | `component`, `error_kind`, `session_id_hash`, `capability` |
| `warn` | `zellij_fallback_plain`, `atuin_schema_mismatch`, `osc_payload_dropped`, `keymap_conflict_detected` | `component`, `reason`, `protocol`, `conflict_count` |
| `info` | `stack_started`, `workspace_switched`, `resurrection_registered`, `theme_synced` | `mode`, `workspace_id`, `phase`, `client_count` |
| `debug` | `render_frame_decoded`, `history_query_completed`, `sni_badge_updated` | `seq`, `cell_count`, `duration_us`, `result_count` |

---

## 7. Performance Traces & Proposed Budgets *(PROPOSED — NOT MEASURED)*

| Metric / Span | Target Budget (NVIDIA First-Class; Intel Correctness Gated) | Where | Multicore Candidate? |
|---|---|---|---|
| `input_to_photon_p95` | `< 8 ms` at 120Hz (single frame) | Input handler -> `sugarloaf` present | No (low-latency single path) |
| `frame_pacing_120hz` | `>= 120 FPS` sustained, `< 0.5%` dropped frames under `seq`/scroll load | `sugarloaf` / `wgpu` | GPU + render thread |
| `idle_wakeups` | `0` wakeups/sec when idle (no blinking cursor/animation) | Wayland event loop | No |
| `pty_throughput` | `>= 250 MB/s` sustained UTF-8 stream without UI freeze | VT parser / `RenderFrame` | Worker thread |
| `scrollback_memory_cap` | Bounded by configurable per-pane limit (default `<= 32 MiB`/pane) | Grid/scrollback store | No |
| `atuin_preexec_overhead` | `< 10 ms` p95 (`postexec` `0 ms` foreground) | Shell hook | Backgrounded |
| `history_palette_query` | `< 15 ms` p95 for top 200 results over 100k rows | SQLite worker thread | Yes (worker) |

All heavy benchmarks, `cargo flamegraph` profiles, and headless Wayland GPU tests run exclusively on **the workstation**.

---

## 8. Study (Wiki Entries)

- `docs/ourio/OWNER-DIRECTIVE.md`
- `docs/ourio/RESEARCH.md`
- `docs/ourio/DECISIONS.md`
- `docs/ourio/ROADMAP.md`
- Per-feature implementation plans under `docs/ourio/features/` (or hub `plans/ouro-terminal/`) created before each milestone's code PRs.

---

## 9. Finish Checklist (Per Milestone / Feature PR)

- [ ] Workstation `cargo fmt --all`, `cargo clippy --all-targets --all-features -- -D warnings`, `cargo doc --no-deps`, `cargo test` green
- [ ] `cargo deny` & `cargo machete` clean; zero private-tier dependencies
- [ ] Flamegraph & headless Wayland GPU test attached for hot-path/UI changes (on workstation)
- [ ] Leak-guard clean (`scripts/leakguard.py check --staged`) and every changed file `<= 800` lines
- [ ] Independent review PASS bound to exact commit hash
- [ ] `FEATURES.md`, `CURRENT_WORK.md`, and `docs/ourio/` updated; tracking issues updated
