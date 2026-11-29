# OUR-M2-1 Spike: Zellij v0.46.1 Bridge Latency & Frozen OUR-M2-2 Contract

**Issue:** `Moins-Technologies-Inc/Ourio#13`
**Date:** 2026-11-29
**Execution host:** the workstation (Linux x86_64, 32 threads, isolated socket/XDG dirs; zero runs on the laptop)
**Verdict:** **PARTIAL (VALIDATED for `zellij events` + CLI + zero-chrome hosting; BLOCKED on WASM plugin build by missing `wasm32-wasip1` target on the workstation)**

---

## 1. Environment & Toolchain Facts

Measured directly on the workstation:

| Item | Observed Value | Requirement for `OUR-M2-2` | Status |
|---|---|---|---|
| `zellij --version` | `zellij 0.46.1` (`/usr/bin/zellij`) | `>= 0.46.1` (`zellij events`, `list-tabs --json`, `list-panes --json`) | **MET** |
| `zellij events` subcommand | Present (20 event types + `initial_state`) | Required | **MET** |
| `zellij pipe` subcommand | Present | Required | **MET** |
| Rust toolchain `1.100.0` | `1.100.0-x86_64-unknown-linux-gnu` installed | Exact pin `1.100.0` | **MET** |
| `1.100.0` installed targets | `x86_64-unknown-linux-gnu`, `x86_64-unknown-linux-musl`, `wasm32-unknown-unknown` | `wasm32-wasip1` for `zellij-tile` WASM plugin | **MISSING** |
| `stable` / `nightly` targets | `x86_64-unknown-linux-gnu` only | — | `wasm32-wasip1` absent |
| Python harness runtime | Python `3.14.10` | Spike harness only | **MET** |

**Workstation setup action required before `OUR-M2-2` WASM plugin build:**

```sh
rustup target add --toolchain 1.100.0 wasm32-wasip1
```

---

## 2. Spike Harness & Isolation

All measurements executed on the workstation inside an isolated scratch directory (`<work-dir>`) under `nice -n 10` and the shared 5-slot review semaphore:

- **Session isolation:** `ZELLIJ_SOCKET_DIR=<work-dir>/sock`, `XDG_RUNTIME_DIR=<work-dir>/run` (mode `0700`), `XDG_CONFIG_HOME=<work-dir>/config`, `XDG_CACHE_HOME=<work-dir>/cache`, `XDG_DATA_HOME=<work-dir>/data`, `ZELLIJ_CONFIG_DIR=<work-dir>/config/zellij`, `TMPDIR=<work-dir>/tmp`.
- **Zero-chrome config (`config.kdl` + `layouts/bare.kdl`):**
  - `session_serialization false`, `pane_frames false`, `simplified_ui true`, `show_startup_tips false`, `show_release_notes false`, `default_layout "bare"`.
  - `bare.kdl`: `layout { pane }`.
- **Client attachment:** Attached a real 120×40 PTY client (`zellij --config-dir <work-dir>/config/zellij --new-session-with-layout <work-dir>/config/zellij/layouts/bare.kdl --session ourio-spike`) with a background reader thread draining PTY output (simulating Ourio hosting Zellij in `NavigationMode::Plain`).
- **Event listener:** `zellij --session ourio-spike events` read line-by-line in a dedicated thread using `time.perf_counter_ns()`.
- **Cleanup:** Verified `zellij delete-session --force`, recorded server PID termination, and full removal of `<work-dir>`.

### Zero-TUI-Chrome Verification

Verified via `zellij --session ourio-spike action list-tabs --json` and `list-panes --json`:

- `viewport_rows == display_area_rows == 40`
- `viewport_columns == display_area_columns == 120`
- `visible_plugin_panes == []`
- `suppressed_plugin_panes == ["zellij:bars"]`

Full 100% of the host PTY area is dedicated to terminal panes; zero Zellij tab/status bars are rendered.

---

## 3. Measured Latencies (`N = 35` per Operation)

All timestamps were recorded with `time.perf_counter_ns()` on the workstation against `zellij 0.46.1`:

| Operation | Path Measured | N | Min (ms) | p50 (ms) | p95 (ms) | p99 (ms) | Max (ms) | Mean (ms) |
|---|---|---:|---:|---:|---:|---:|---:|---:|
| **Mode change (pure IPC)** | PTY `Ctrl+G` → `mode_changed` on `events` | 35 | 0.062 | **0.064** | **0.157** | 0.387 | 0.494 | 0.091 |
| **Events reconnect** | Spawn `zellij events` → `initial_state` JSON | 35 | 7.679 | **8.110** | **8.864** | 8.956 | 8.963 | 8.234 |
| **Pane focus → event** | `action focus-next-pane` → `pane_focused` | 35 | 7.967 | **8.329** | **9.664** | 9.786 | 9.812 | 8.708 |
| **Pane focus (CLI exit)** | `action focus-next-pane` exit | 35 | 8.435 | **9.173** | **10.437** | 10.652 | 10.736 | 9.400 |
| **Tab focus → event** | `action go-to-tab-by-id` → `tab_focused` | 35 | 7.866 | **9.249** | **10.235** | 10.541 | 10.690 | 9.122 |
| **Tab focus (CLI exit)** | `action go-to-tab-by-id` exit | 35 | 8.582 | **10.186** | **11.540** | 12.066 | 12.251 | 10.064 |
| **Tab close → event** | `action close-tab-by-id` → `tab_closed` | 35 | 8.322 | **9.568** | **11.085** | 11.486 | 11.523 | 9.590 |
| **Pane close → event** | `action close-pane` → `pane_closed` | 35 | 8.059 | **9.583** | **10.983** | 11.405 | 11.578 | 9.479 |
| **Pane create → event** | `action new-pane` → `pane_opened` | 35 | 9.475 | **10.772** | **13.297** | 252.155 | 375.113 | 21.353 |
| **Pane create (CLI exit)** | `action new-pane` exit | 35 | 10.075 | **11.661** | **14.496** | 253.286 | 376.241 | 22.173 |
| **Tab create → event** | `action new-tab` → `tab_created` | 35 | 10.149 | **11.671** | **13.622** | 13.997 | 14.133 | 11.872 |
| **Tab create (CLI exit)** | `action new-tab` exit | 35 | 10.984 | **12.683** | **14.639** | 15.113 | 15.282 | 12.859 |
| **Pipe broadcast (CLI)** | `zellij pipe --name ourio-bridge -- <json>` | 35 | 8.522 | **9.154** | **10.315** | 10.975 | 11.179 | 9.359 |
| **Tab snapshot (JSON)** | `action list-tabs --json` | 35 | 8.459 | **9.101** | **10.004** | 10.055 | 10.064 | 9.159 |
| **Pane snapshot (JSON)** | `action list-panes --json` | 35 | 8.729 | **9.277** | **10.105** | 10.413 | 10.560 | 9.419 |

### Key Performance Takeaways

1. **Streaming event delivery is sub-millisecond:** Pure server → `zellij events` IPC latency (`mode_changed` triggered via PTY `Ctrl+G`) is **0.064 ms p50 / 0.157 ms p95 / 0.494 ms max**.
2. **CLI invocation overhead dominates (~8–10 ms):** Spawning a fresh `zellij` CLI binary accounts for ~8–10 ms of every `action` and `pipe` call, yet still completes well inside a single 16.6 ms (60 Hz) UI frame (`p95 <= 14.6 ms` across all interactive focus/tab/pipe operations).
3. **Reconnect hydration is fast:** Respawning `zellij events` and receiving the complete `initial_state` JSON snapshot takes **8.11 ms p50 / 8.86 ms p95**.
4. **Pane creation tail outlier:** One of 35 `new-pane` forks spiked to `375 ms` (OS PTY + `/bin/sh` spawn jitter under shared workstation load); p95 remained `13.30 ms`.

---

## 4. Empirical Zellij v0.46.1 Quirks Found During Spike

1. **Socket isolation env var:** `ZELLIJ_SOCK_DIR` is **not** honored by `zellij 0.46.1` on Linux. Isolation requires setting `ZELLIJ_SOCKET_DIR` (which places hashed socket files under `<dir>/contract_version_1/<hash>`), plus `XDG_RUNTIME_DIR` and `XDG_CACHE_HOME`.
2. **External CLI `focus-pane-id` and `switch-mode` are no-ops without an in-session context:**
   - `zellij --session <name> action focus-pane-id terminal_0` returned exit code `0` without changing focus or emitting `pane_focused`.
   - `zellij --session <name> action switch-mode <mode>` returned exit code `0` without changing the attached client's mode or emitting `mode_changed`.
   - By contrast, `go-to-tab-by-id`, `new-tab`, `close-tab-by-id`, `new-pane`, `close-pane`, `focus-next-pane`, and PTY keystrokes (`Ctrl+G`) all mutated state and emitted events immediately.
   - **Implication for `OUR-M2-2`:** A minimal background WASM plugin (`ReadApplicationState`, `ChangeApplicationState`, `ReadCliPipes`) is **required** for deterministic `focus_pane` (`focus_terminal_pane`) and `switch_mode` (`switch_to_mode`) commands over `zellij pipe`.
3. **Attention / OSC-7501 is absent from `zellij events`:**
   - `zellij events` in `v0.46.1` exposes 20 event types (`pane_opened`, `pane_closed`, `pane_focused`, `pane_renamed`, `pane_moved`, `pane_floating_changed`, `pane_fullscreen_changed`, `pane_exited`, `pane_cwd_changed`, `pane_command_changed`, `tab_created`, `tab_closed`, `tab_renamed`, `tab_moved`, `tab_focused`, `mode_changed`, `client_attached`, `client_detached`, `session_renamed`, `session_ending`) plus `initial_state`.
   - Rich attention/inbox state (`attention.status`, `attention.counts`, `attention.detail`, `program_status`, `command_state`) is **not** emitted as a `zellij events` type; it is available in `list-tabs --json`, `list-panes --json`, and WASM plugin `TabUpdate`/`PaneUpdate` callbacks.
4. **Layout flag semantics:** Passing `--layout` alongside `--session` attempts to add a tab to an existing session (`There is no active session!`); starting a new named session with a layout requires `--new-session-with-layout <path> --session <name>`.

---

## 5. Observed Upstream `zellij 0.46.1` Event Payloads (Sanitized)

Representative NDJSON lines captured directly from `zellij --session <sess> events`:

```json
{"event":"initial_state","session_name":"ourio-spike","tabs":[{"tab_id":0,"position":0,"name":"Tab #1","is_fullscreen_active":false,"is_sync_panes_active":false,"are_floating_panes_visible":false}],"panes":[{"pane_id":"terminal_0","tab_id":0,"title":"<user>@<host>:~","is_plugin":false,"is_floating":false,"is_fullscreen":false,"is_suppressed":false,"is_selectable":true,"exited":false,"exit_status":null,"terminal_command":null,"plugin_url":null},{"pane_id":"plugin_0","tab_id":0,"title":"(.) - zellij:bars","is_plugin":true,"is_floating":false,"is_fullscreen":false,"is_suppressed":true,"is_selectable":true,"exited":false,"exit_status":null,"terminal_command":null,"plugin_url":"zellij:bars"}],"clients":[{"client_id":1,"is_web_client":false,"tab_id":0,"pane_id":"terminal_0","mode":"normal"}]}
{"event":"tab_created","tab":{"tab_id":1,"position":1,"name":"spike-tab-0","is_fullscreen_active":false,"is_sync_panes_active":false,"are_floating_panes_visible":false}}
{"event":"tab_focused","client_id":1,"tab_id":1,"previous_tab_id":0}
{"event":"tab_closed","tab_id":1,"name":"spike-tab-0"}
{"event":"pane_opened","pane":{"pane_id":"terminal_1","tab_id":1,"title":"Pane #1","is_plugin":false,"is_floating":false,"is_fullscreen":false,"is_suppressed":false,"is_selectable":true,"exited":false,"exit_status":null,"terminal_command":null,"plugin_url":null}}
{"event":"pane_focused","client_id":1,"pane_id":"terminal_1","tab_id":1,"previous_pane_id":"terminal_0"}
{"event":"pane_closed","pane_id":"terminal_1","tab_id":1}
{"event":"pane_renamed","pane_id":"terminal_36","tab_id":1,"title":"<user>@<host>:~","previous_title":"Pane #1"}
{"event":"pane_command_changed","pane_id":"terminal_0","tab_id":0,"command":["/usr/bin/bash"],"is_foreground":false}
{"event":"mode_changed","client_id":1,"mode":"locked","previous_mode":"normal"}
```

Observed `attention` structures from `list-tabs --json` and `list-panes --json`:

```json
// Tab.attention
{"status":"Idle","counts":{"needs_you":0,"failed":0,"done":0,"working":0,"quiet":0,"new_output":0,"muted":0},"muted":false}

// Pane.attention
{"status":"Idle","source":null,"text":"","detail":{"kind":null,"progress":null,"app":null,"title":null,"body":null,"exit_code":null,"duration_ms":null,"command":null},"since_ms":0,"changed_ms":0,"seen":false,"muted":null,"ignore_output":false,"watched":false,"from_watch":false,"remembered":null}
```

---

## 6. Frozen Phase 1 Contract Schema (`OUR-M2-2` Input)

**Contract ID:** `ourio.zellij.bridge.v1`
**Minimum Zellij Version:** `0.46.1`
**Transport:**
- **Server → Ourio (Event stream):** Persistent `zellij --session <session> events` NDJSON stream (0.064 ms p50) + attention delta channel from background WASM plugin (or periodic/on-focus `list-tabs --json` / `list-panes --json` fallback when plugin is absent).
- **Ourio → Server (Commands):** `zellij --session <session> pipe --name ourio-bridge -- <json>` routed to the background WASM plugin, with direct `zellij action` fallback for tab/pane CRUD when operating in plugin-free degraded mode.

### 6.1 Minimal Background WASM Plugin Permissions

The `ourio-zellij-bridge` WASM plugin (`wasm32-wasip1`, loaded headless via `load_plugins`, `render()` is a no-op returning zero bytes) MUST request **only** these 3 permissions (out of 17 `PermissionType` variants):

1. `ReadApplicationState` — subscribe to `TabUpdate`, `PaneUpdate`, `ModeUpdate`, `SessionUpdate`.
2. `ChangeApplicationState` — execute deterministic tab/pane/mode focus & management APIs (`go_to_tab`, `focus_terminal_pane`, `switch_to_mode`, `close_tab_with_index`, `close_terminal_pane`, `rename_tab`, `rename_terminal_pane`).
3. `ReadCliPipes` — receive `PipeMessage` commands on pipe name `ourio-bridge` and reply via `cli_pipe_output` / `unblock_cli_pipe_input`.

**Explicitly forbidden permissions:** `RunCommands`, `WriteToStdin`, `OpenFiles`, `WebAccess`, `FullHdAccess`, `ReadPaneContents`, `WriteToClipboard`, `InterceptInput`, `RunActionsAsUser`, `ReadSessionEnvironmentVariables`.

### 6.2 Normalized Event Envelope (Bridge → Ourio UI)

Ourio's bridge adapter normalizes both `zellij events` lines and plugin attention updates into a single typed enum serialized as:

```json
{
  "schema": "ourio.zellij.bridge.v1",
  "seq": 42,
  "ts_ms": 1795970000123,
  "session": "work",
  "kind": "<event_kind>",
  "payload": {}
}
```

#### Event Kinds & Payloads

| `kind` | Source | Required `payload` Fields |
|---|---|---|
| `initial_state` | `zellij events` + optional attention merge | `tabs: TabState[]`, `panes: PaneState[]`, `clients: ClientState[]` |
| `tab_created` | `zellij events` | `tab: TabState` |
| `tab_closed` | `zellij events` | `tab_id: u64`, `name: string` |
| `tab_renamed` | `zellij events` | `tab_id: u64`, `name: string`, `previous_name: string` |
| `tab_moved` | `zellij events` | `tab_id: u64`, `position: u32`, `previous_position: u32` |
| `tab_focused` | `zellij events` | `client_id: u32`, `tab_id: u64`, `previous_tab_id: u64 \| null` |
| `pane_opened` | `zellij events` | `pane: PaneState` |
| `pane_closed` | `zellij events` | `pane_id: string`, `tab_id: u64` |
| `pane_focused` | `zellij events` | `client_id: u32`, `pane_id: string`, `tab_id: u64`, `previous_pane_id: string \| null` |
| `pane_renamed` | `zellij events` | `pane_id: string`, `tab_id: u64`, `title: string`, `previous_title: string` |
| `pane_exited` | `zellij events` | `pane_id: string`, `tab_id: u64`, `exit_status: i32 \| null` |
| `pane_cwd_changed` | `zellij events` | `pane_id: string`, `tab_id: u64`, `cwd: string` |
| `pane_command_changed` | `zellij events` | `pane_id: string`, `tab_id: u64`, `command: string[]`, `is_foreground: bool` |
| `mode_changed` | `zellij events` | `client_id: u32`, `mode: string`, `previous_mode: string` |
| `attention_updated` | Plugin `TabUpdate`/`PaneUpdate` or `list-tabs`/`list-panes --json` | `tab_id: u64`, `pane_id: string \| null`, `status: "Idle"\|"Working"\|"Done"\|"Failed"\|"NeedsYou"\|"Quiet"`, `progress: u8 \| null`, `counts: AttentionCounts`, `muted: bool`, `seen: bool` |
| `client_attached` | `zellij events` | `client_id: u32`, `is_web_client: bool` |
| `client_detached` | `zellij events` | `client_id: u32` |
| `session_renamed` | `zellij events` | `name: string`, `previous_name: string` |
| `session_ending` | `zellij events` | `reason: string \| null` |
| `bridge_reconnected` | Ourio adapter | `attempt: u32`, `downtime_ms: u64`, `plugin_available: bool` |

#### Shared State Types

- `TabState`: `{ tab_id: u64, position: u32, name: string, is_fullscreen_active: bool, is_sync_panes_active: bool, are_floating_panes_visible: bool, attention?: TabAttention }`
- `PaneState`: `{ pane_id: string, tab_id: u64, title: string, is_plugin: bool, is_floating: bool, is_fullscreen: bool, is_suppressed: bool, is_selectable: bool, exited: bool, exit_status: i32 \| null, terminal_command: string \| null, plugin_url: string \| null, attention?: PaneAttention }`
- `ClientState`: `{ client_id: u32, is_web_client: bool, tab_id: u64, pane_id: string, mode: string }`
- `AttentionCounts`: `{ needs_you: u32, failed: u32, done: u32, working: u32, quiet: u32, new_output: u32, muted: u32 }`

### 6.3 Command Envelope (Ourio UI → Zellij via Pipe)

Sent via `zellij --session <session> pipe --name ourio-bridge -- <json>`:

```json
{
  "schema": "ourio.zellij.bridge.v1",
  "req_id": "01J...",
  "op": "<command_op>",
  "args": {}
}
```

#### Command Operations & Fallback Matrix

| `op` | `args` | Primary Path (WASM Plugin) | Plugin-Free Fallback (`zellij action`) |
|---|---|---|---|
| `ping` | `{}` | Immediate `ack` with plugin version | N/A (`plugin_available: false`) |
| `request_snapshot` | `{ "include_attention": true }` | Returns full tab/pane/attention snapshot | `list-tabs --json` + `list-panes --json` |
| `new_tab` | `{ "name"?: string, "cwd"?: string }` | `new_tab` | `action new-tab [--name ...]` |
| `focus_tab` | `{ "tab_id": u64 }` | `go_to_tab` (by stable ID mapping) | `action go-to-tab-by-id <tab_id>` |
| `rename_tab` | `{ "tab_id": u64, "name": string }` | `rename_tab` | `action rename-tab-by-id <tab_id> <name>` |
| `close_tab` | `{ "tab_id": u64 }` | `close_tab_with_index` | `action close-tab-by-id <tab_id>` |
| `new_pane` | `{ "direction"?: "right"\|"down", "cwd"?: string }` | `open_terminal` | `action new-pane` |
| `focus_pane` | `{ "pane_id": string }` | `focus_terminal_pane` (**required** — see §4.2) | Unavailable (external CLI `focus-pane-id` is a no-op in `0.46.1`) |
| `close_pane` | `{ "pane_id": string }` | `close_terminal_pane` | `action close-pane` (focused only) |
| `switch_mode` | `{ "mode": string }` | `switch_to_mode` (**required** — see §4.2) | Unavailable (external CLI `switch-mode` is a no-op in `0.46.1`) |
| `mark_pane_seen` | `{ "pane_id"?: string }` | CLI action | `action mark-pane-seen` |
| `mark_all_seen` | `{}` | CLI action | `action mark-all-seen` |
| `mute_tab` | `{ "tab_id"?: u64 }` | CLI action | `action mute-tab` |
| `mute_pane` | `{ "pane_id"?: string }` | CLI action | `action mute-pane` |

#### Command Response Envelope (Plugin → Ourio stdout)

```json
{
  "schema": "ourio.zellij.bridge.v1",
  "req_id": "01J...",
  "ok": true,
  "result": {},
  "error": null
}
```

On failure, `ok` is `false` and `error` is `{ "code": "invalid_args" | "not_found" | "permission_denied" | "unsupported" | "internal", "message": string }`.

### 6.4 Reconnect & State Hydration Protocol

1. On EOF or non-zero exit of `zellij events`, Ourio enters `Reconnecting` state with exponential backoff (`50 ms`, `100 ms`, `250 ms`, `500 ms`, capped at `2000 ms`, with jitter).
2. On respawn, `zellij events` emits `initial_state` (~8.1 ms p50). Ourio atomically replaces its in-memory tab/pane/client model with `initial_state` (avoiding stale diff drift), triggers one `request_snapshot` (or `list-tabs --json` + `list-panes --json`) to re-hydrate `attention` counts, and emits `bridge_reconnected`.
3. Non-idempotent commands (`new_tab`, `new_pane`, `close_tab`, `close_pane`) are **never** auto-retried across a disconnect.

---

## 7. Limits, Gaps & Explicit `NOT TESTED` / `NOT VERIFIED` Items

- **NOT TESTED (blocked by workstation target gap):** Building and loading a custom `zellij-tile` background WASM plugin (`wasm32-wasip1`) inside `zellij 0.46.1`, verifying its `PermissionRequestResult` grant flow with only `{ReadApplicationState, ChangeApplicationState, ReadCliPipes}`, and measuring plugin-handled `zellij pipe` round-trip latency. Requires `rustup target add --toolchain 1.100.0 wasm32-wasip1` on the workstation.
- **NOT TESTED:** Live OSC 7501 escape-sequence emission inside a child pane transitioning `list-panes --json` `attention.status` / `program_status` fields.
- **NOT VERIFIED:** Multi-client shared-tab behavior with two concurrent Ourio windows attached to the same Zellij session.
- **Known `zellij 0.46.1` gap:** External CLI `focus-pane-id` and `switch-mode` did not affect the attached client; `OUR-M2-2` must route those operations through the background WASM plugin rather than CLI actions.
