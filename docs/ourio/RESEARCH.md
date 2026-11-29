# Ourio Native Stack Research Summary

**Verification date:** 2026-11-29
**Method:** Read-only inspection of upstream Zellij (`v0.45.0`–`v0.46.1`), Ourio/Rio (`0.6.0`, branch `ouro/main` commit `1488eece51`), Atuin (`v18.25.1`), and Hermes Agent official documentation. Items not directly observed in source or runtime are marked `NOT VERIFIED`.

---

## 1. Zellij (`v0.45.0`–`v0.46.1`)

- **Repository & docs:** https://github.com/zellij-org/zellij , https://zellij.dev/documentation/
- **Client/server IPC:** Unix domain sockets in `ZELLIJ_SOCK_DIR` carrying length-prefixed (`u32` LE) protobuf3 frames (`prost`). Since `v0.44.0`, socket dirs use `contract_version_1` (`CLIENT_SERVER_CONTRACT_VERSION = 1`), though upstream `main` still allows breaking contract changes (#4896) and WASM plugins require exact server version equality.
- **Structured native rendering (`v0.46.0`, PR #5652):** `zellij-terminal` introduced `ClientToServerMsg::StructuredRenderSupport { supported: true, row_shifts: bool }` and `ServerToClientMsg::RenderFrame { frame: Vec<u8> }` with `RenderFrameAck { seq: u64 }` flow control (`zellij-utils/src/structured_render.rs`, `WIRE_VERSION = 4`). Frames carry `WireCell` (20 B/cell), `ClusterRecord`, `LinkRecord` (OSC 8), `ScrollRecord`/`ShiftRecord`, `GraphicsRecord` (Kitty RGBA8 via `/dev/shm` `SharedFile` or `Inline`, plus Sixel), and `GeometryRecord` (`PaneRect` flags including `PANE_FOCUSED`, `PANE_FLOATING`, `PANE_PLUGIN_UI`).
- **Event & pane streams:**
  - `zellij events` (`v0.46.1`, PR #5943): `SubscribeToEvents { filter }` -> `SessionEvent { json }`.
  - `zellij subscribe` (PR #4814): `SubscribeToPaneRenders` -> `PaneRenderUpdate` (viewport/scrollback text or ANSI on change).
  - **Gap:** No raw per-pane PTY byte stream and no `PaneId`-tagged `WireCell` streaming for off-screen/unfocused tabs yet; Zellij control mode (#3965) is not implemented.
- **Multi-client sizing:**
  - **Off-screen / cross-tab fixed in `v0.45.0` (PR #5133):** Clients viewing different tabs no longer clamp each other; unviewed tabs keep their last dimensions.
  - **Same-tab caveat:** Clients viewing the *same* tab still clamp to `min(rows, cols)` via `Screen::recompute_tab_size` (#4253, #5624), except the mobile web client with `fit = false`.
- **WASM plugin system:** `wasmi` (`1.1.0` since `v0.45.0`, PR #5319). Exactly **17 `PermissionType` variants**: `ReadApplicationState`, `ChangeApplicationState`, `OpenFiles`, `RunCommands`, `OpenTerminalsOrPlugins`, `WriteToStdin`, `WebAccess`, `ReadCliPipes`, `MessageAndLaunchOtherPlugins`, `Reconfigure`, `FullHdAccess`, `StartWebServer`, `InterceptInput`, `ReadPaneContents`, `RunActionsAsUser`, `WriteToClipboard`, `ReadSessionEnvironmentVariables`.
- **Tray icon (`v0.46.0+`):** `zellij terminal` implements `SettingKey::AttentionTrayIcon` and `zellij action toggle-tray-icon` with inbox badge and session actions; multiplexer server alone has no tray icon.
- **Protocols in Zellij `v0.45`–`v0.46`:**
  - Supported: **OSC 7** (per-pane CWD forwarded on focus, `v0.46.0` PR #4867), **OSC 133** (semantic prompts/selection, `v0.45.0` PR #5460/#5492), **OSC 52** (write yes; read opt-in via `dangerously_enable_paste_buffer_read`), **OSC 8** (hyperlinks), **Kitty graphics** (`v0.45.0` PR #5428, zlib `o=z`, `RenderFrame` `SharedFile`/`Inline`), **Sixel**, **Kitty keyboard protocol**, **Mode 2026** (synchronized output), **OSC 7501** (program status/progress/attention, `v0.46.0` PR #5734/#5758), **OSC 777/9/99** (notifications).
  - Not supported: **OSC 9;4** (ConEmu progress, open issue #4531).
- **Resurrection & alt-screen TUI issues:** `session_serialization` saves KDL layout, CWD, command, and static grid text, not process memory. Alt-screen TUIs recover badly due to ephemeral memory, heuristic child-command capture (#4873, #4727), and resize/scroll-region edge cases (#5312, #5449). `v0.46.0` added `zellij action set-resurrection-command` (PR #5769).

---

## 2. Ourio / Upstream Rio (`0.6.0`)

- **Repository:** https://github.com/raphamorim/rio (MIT License).
- **Baseline observed in checkout (`1488eece51`):** `version = "0.6.0"`, `rust-version = "1.100.0"`, `wgpu = "30.0.2"`, `zbus = "4.4.0"`, `tracing = "0.1.41"`, `criterion = "0.6.0"`.
- **Existing capabilities to reuse:**
  - Taffy split layout (`frontends/rioterm/src/layout/`), `NavigationMode::{Plain, Tab, NativeTab}`.
  - Quake dropdown (`ToggleQuake`, `quake-width-percentage`, `quake-height-percentage`, `global_hotkey.rs`).
  - Protocols: Kitty graphics, Sixel, iTerm2 images, Kitty keyboard + `modifyOtherKeys`, Mode 2026, OSC 7 & OSC 133 (`frontends/rioterm/src/shell_integration/`), **OSC 7501** (`specs/librio.md`), Glyph Protocol.
  - Hints (`hints.rs`), IME (`ime.rs`), embeddable `rio-vt` and `librio` (`Engine::adopt_surface(desc, fd)`).
- **Gaps observed:** No `accesskit` accessibility tree integration; no end-user Lua/WASM plugin API in `rioterm`.

---

## 3. Atuin (`v18.25.1`)

- **Repository & docs:** https://github.com/atuinsh/atuin (MIT License), https://docs.atuin.sh/18.25/
- **Toolchain compatibility:** Upstream MSRV `1.95.0` (compatible with `1.100.0`).
- **Crate stability:** `atuin-client` and `atuin-daemon` are internal workspace crates without semver stability across `18.x` minor releases (e.g., PR #3692, #4121, #4562). Embedding `atuin-client` creates release/schema coupling.
- **Daemon & CLI:**
  - `atuin-daemon` serves gRPC (`tonic`/`prost`) over Unix socket (`$TMPDIR/atuin-$UID/atuin.sock` or `$XDG_RUNTIME_DIR/atuin.sock`), including `daemon-fuzzy` in-memory `nucleo` search.
  - **Version lock:** `StrictVersionInterceptor` / `StrictVersionLayer` requires exact `BUILD_STR` match on every RPC except `Shutdown`; external gRPC clients compiled separately are rejected with `FailedPrecondition`.
  - `atuin search` CLI supports `--filter-mode`, `--search-mode`, `--cwd`, `--exit`, `--author`, `--shell`, `--format`, but has **no documented `--json` flag** (`NOT VERIFIED` if hidden) and **no `--session <ID>` flag** (reads `ATUIN_SESSION` env var).
- **Database invariant:** In `history.db`, the `history` table is a derived cache over encrypted `records`; `atuin store rebuild` reconstructs it. **Ourio must never mutate `history.db` directly**; read-only WAL access (`?mode=ro`) or CLI invocation only.
- **Shell hooks & privacy:**
  - Fish `atuin init fish | source` registers additive `--on-event fish_preexec`/`fish_postexec` listeners and respects `$fish_private_mode`. `--disable-up-arrow`, `--disable-ctrl-r`, and `ATUIN_NOBIND=true` prevent clobbering user keybindings.
  - Local-only guarantee: with `auto_sync = false` and `update_check = false`, Atuin makes zero network requests.
  - `secrets_filter = true` is default; `[output]` (`atuin-pty-proxy`) and `[threads]` (captures Hermes/AI sessions) are `false` by default in `v18.25.1`.

---

## 4. Hermes Agent Session Resume

- **Documentation:** https://hermes-agent.nousresearch.com/docs/user-guide/sessions , https://hermes-agent.nousresearch.com/docs/user-guide/cli , https://hermes-agent.nousresearch.com/docs/user-guide/tui
- **Resume mechanisms:**
  - `hermes -c` / `hermes --continue` / `hermes --resume latest` resumes from `$HOME/.hermes/state.db`.
  - Per-terminal continue (`$HOME/.hermes/terminal-sessions/`) writes a breadcrumb keyed by terminal ID (including **Zellij pane**), so `hermes -c` in the same Zellij pane resumes that pane's own session.
  - Explicit scoped resume: `hermes --resume <session_id> --in <dir>` or `hermes --resume latest --in <dir>`.
- **Clean recovery pattern:** Combine Zellij `v0.46.0`'s `zellij action set-resurrection-command "hermes --resume <id> --in <cwd>"` (or `"hermes -c --in <cwd>"`) with `serialize_pane_viewport false` for alt-screen panes so Hermes boots cleanly into a fresh alternate screen from its SQLite session store.
