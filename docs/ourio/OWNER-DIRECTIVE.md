# Ourio Owner Directive & Requirements Traceability Matrix

**Status:** Planning baseline (2026-11-29)
**Tracking:** `Moins-Technologies-Inc/Ourio#6`, `Moins-Technologies-Inc/OuroHub#258`

## 1. Confirmed Owner Directives (2026-11-29)

1. **Linux x86_64 only (hub rule Q6):** Primary target is Linux x86_64 (Wayland-first). Drop macOS Spotlight and macOS menu-bar scope; integrate with **OuroSearch** as the runner on Linux instead. Do not delete upstream Rio cross-platform code during planning or additive feature work.
2. **Default terminal stack:** **Ourio + Zellij + Atuin** are all three the default terminal stack. An explicit plain-shell recovery/opt-out path must always exist. Existing user configs, profiles, and shell history are never silently migrated.
3. **Conservative proposed defaults (pending owner confirmation in `DECISIONS.md`):**
   - Atuin local-only by default (`auto_sync = false`, `update_check = false`), `secrets_filter = true`, no raw output capture (`atuin-pty-proxy`), Atuin threads, or cloud sync without explicit opt-in.
   - No Zellij or Atuin fork unless a dedicated feasibility spike proves upstream cannot support a requirement.
4. **Public-tier fork boundary:** Ourio is a public upstream-bound fork. It must never depend on, import, or link private repositories (`libs/shared`, private OuroWarden crates). OuroWarden integration uses an optional public IPC/protocol capability boundary.
5. **Privacy & size caps:** Roles-not-names privacy in all committed files; hard 800-line cap on every new or changed text file; Rust toolchain pinned to `1.100.0`.

## 2. Requirements Traceability Matrix (`OUR-001`–`OUR-036`)

Every requested capability maps to a stable `OUR-xxx` ID, one owning milestone (`M0`–`M9`), at least one independently deliverable issue key in `ourio-issues.json`, and a concrete verification gate.

| ID | Capability / Requirement | Milestone | Issue Key(s) | Verification Gate |
|---|---|---|---|---|
| `OUR-001` | Linux x86_64 primary target; drop macOS Spotlight/menu-bar scope while keeping upstream Rio cross-platform code intact | M0 | `OUR-M0-1` | Plan/CI gate + Linux x86_64 build on workstation |
| `OUR-002` | Default Ourio + Zellij + Atuin stack bootstrap with explicit plain-shell opt-out/recovery and zero silent migration of user configs/history | M0 | `OUR-M0-2` | Integration test: fresh & pre-existing `$XDG_CONFIG_HOME` fixtures |
| `OUR-003` | Public-tier fork hygiene: zero private deps, `1.100.0` pin, dependency cooldown, 800-line file cap, leak-guard compliance | M0 | `OUR-M0-1`, `OUR-M0-3` | `leakguard.py`, `cargo deny`, `cargo machete`, line-cap check |
| `OUR-004` | Native Rust workspace switcher with customizable workspace model (windows, Zellij sessions, layouts, themes) | M1 | `OUR-M1-1` | Unit + config round-trip + serialization tests |
| `OUR-005` | Native sidebar workspace switcher and workspace overview UI with live session/tab/attention state | M1 | `OUR-M1-2` | Headless Wayland GPU snapshot + interaction tests on workstation |
| `OUR-006` | Clean integration/migration of `OurioPicker` (`ouro-terminal-picker`) into Ourio's native workspace/session switcher | M1 | `OUR-M1-3` | Compatibility test: embedded picker + standalone fallback |
| `OUR-007` | Phase 1 Zellij bridge: background WASM plugin + `zellij events` (`v0.46.1`) + `zellij pipe`/`action` side channel (zero Zellij fork) | M2 | `OUR-M2-1`, `OUR-M2-2` | Live Zellij `v0.46.1` integration test + latency benchmark |
| `OUR-008` | Off-screen/inactive terminal clients must not clamp open Zellij pane size (verify `v0.45+` PR #5133 cross-tab fix + same-tab/off-screen policy) | M2 | `OUR-M2-3` | Multi-client resize regression test (cross-tab & same-tab) |
| `OUR-009` | Terminal protocol capability negotiation and escape-sequence trust boundaries (strict validation/sanitization for untrusted PTY output) | M2 | `OUR-M2-4` | Fuzz/property tests on malformed OSC/DCS/CSI payloads |
| `OUR-010` | Protocol parity inside Zellij panes: OSC 7 (CWD), OSC 133 (command lifecycle/exit), OSC 52 (clipboard write; read opt-in), OSC 7501 (progress/attention), Kitty graphics | M2 | `OUR-M2-4`, `OUR-M2-5` | End-to-end PTY-through-Zellij protocol conformance suite |
| `OUR-011` | Native built-in Atuin integration as default: local-only (`auto_sync=false`, `update_check=false`, `secrets_filter=true`), read-only `history.db`/CLI + optional daemon respecting `StrictVersionInterceptor`, never mutating Atuin SQLite | M3 | `OUR-M3-1`, `OUR-M3-2` | Read-only SQLite lock test + network-isolated sandbox test |
| `OUR-012` | Additive shell hooks (Fish first-class + Bash/Zsh) preserving `$fish_private_mode`, `Ctrl-R`/Up-arrow escape hatches, and plain-shell fallback | M3 | `OUR-M3-2` | Shell harness tests (fish, bash, zsh) with pre-existing user hooks |
| `OUR-013` | Ourio sidecar correlation DB (`$XDG_STATE_HOME/ourio/session-map.db`) mapping `ATUIN_SESSION` to `(window, workspace, zellij_session, tab, pane)` across resurrections without storing command text/secrets | M3 | `OUR-M3-3` | Resurrection correlation test + schema/privacy inspection test |
| `OUR-014` | Per-tab history storage + combined & scoped history search (`window > workspace > zellij_session > tab > pane`), cleanly separating Atuin commands, terminal scrollback/output, and Hermes transcripts, with privacy/incognito filters | M3 | `OUR-M3-4` | Scoped query accuracy + `<15 ms` p95 over 100k-row fixture |
| `OUR-015` | Clean Hermes Agent session recovery via `zellij action set-resurrection-command` (`hermes --resume <id> --in <cwd>` / `hermes -c --in <cwd>` + per-terminal breadcrumbs) and `serialize_pane_viewport false` | M4 | `OUR-M4-1`, `OUR-M4-2` | Kill/resurrect integration test verifying clean alt-screen resume |
| `OUR-016` | General alternate-screen resurrection hygiene: avoid mangled ANSI replay, surface recovery diagnostics, one-click fresh-pane fallback | M4 | `OUR-M4-2` | Alt-screen TUI kill/resurrect matrix test |
| `OUR-017` | Phase 2 native `RenderFrame` (`structured_render.rs`) client over Zellij `contract_version_1` Unix socket IPC + upstream/spike path for per-pane/off-screen streaming | M5 | `OUR-M5-1`, `OUR-M5-2` | Direct IPC spike + `RenderFrame`/`RenderFrameAck` decode tests |
| `OUR-018` | Full terminal state & input fidelity in native per-pane stream: cursor/state sync, alternate screen buffers, high-frequency Kitty keyboard & mouse events, pane resizing & layout ownership | M5 | `OUR-M5-2`, `OUR-M5-3` | Input latency, resize stress, and alt-screen state parity suite |
| `OUR-019` | Native scrollback, selection, cross-pane search, Kitty/Sixel graphics (`SharedFile`/`Inline`), floating panes, WASM plugin panes, and multiple concurrent clients parity | M5 | `OUR-M5-3`, `OUR-M5-4` | Multi-client + graphics + floating-pane GPU integration tests |
| `OUR-020` | Visual layout editor for Zellij KDL layouts and Ourio workspaces with validation and round-trip export | M6 | `OUR-M6-1` | KDL round-trip golden tests + headless UI layout edit tests |
| `OUR-021` | Optional versioned native plugin bridge for Rio-aware Zellij plugins: menus/dialogs, toolbar, sidebar panels, status widgets, command palette, notifications, file pickers, workspace actions, theme extensions | M6 | `OUR-M6-2`, `OUR-M6-3` | Versioned protocol contract tests + sample native-aware plugin |
| `OUR-022` | Backwards compatibility for existing Zellij WASM plugins and strict mapping of Zellij's 17 `PermissionType` variants with zero privilege escalation | M6 | `OUR-M6-2`, `OUR-M6-3` | Negative permission-escalation security suite across all 17 permissions |
| `OUR-023` | Terminal automation Unix domain socket & versioned JSON-RPC 2.0 protocol with strict auth/capability separation between read-only observation and active input/control | M7 | `OUR-M7-1` | Authz negative tests: `observe` token rejected on `control` RPCs |
| `OUR-024` | Ergonomic Rust SDK crate (`ourio-automation`) and `ourio ctl` CLI targeting the automation socket | M7 | `OUR-M7-2` | SDK integration tests + CLI golden output tests |
| `OUR-025` | Optional MCP server adapter (read-only by default, explicitly gated control tools, zero secret/payload logging) | M7 | `OUR-M7-3` | MCP schema/tool-gating tests + tracing redaction audit |
| `OUR-026` | Quake-style dropdown terminal wired/polished for Wayland/Hyprland (building on Rio's existing `ToggleQuake`) | M8 | `OUR-M8-1` | Headless Wayland dropdown toggle/focus/geometry tests |
| `OUR-027` | OuroSearch runner integration on Linux (replacing macOS Spotlight) exposing workspaces, sessions, tabs, and recent commands | M8 | `OUR-M8-1` | Provider contract test against OuroSearch runner schema |
| `OUR-028` | Wayland system tray & session management (adapting Zellij `v0.46` `AttentionTrayIcon` to StatusNotifierItem) + OS-level notification actions | M8 | `OUR-M8-2` | D-Bus mock (`zbus`) SNI + `org.freedesktop.Notifications` action tests |
| `OUR-029` | Modifier-click navigation to source files (`path:line:col` resolved against focused pane OSC 7 CWD) | M8 | `OUR-M8-3` | Path/line parser unit tests + CWD resolution integration tests |
| `OUR-030` | Terminal recordings & replay (opt-in) and scrollback export (Markdown, HTML, plain text) with secret-redaction warning | M8 | `OUR-M8-3` | Export format golden tests + recording replay determinism test |
| `OUR-031` | Workspace deep links (`ourio://workspace/<name>` + `rio://` compatibility) and session activity heatmaps | M8 | `OUR-M8-4` | URI parser/sanitizer tests + heatmap aggregation unit tests |
| `OUR-032` | Automatic theme synchronization with Zellij (and `OuroTheme`) + GPU-accelerated pane transition animations with reduced-motion toggle | M8 | `OUR-M8-5` | Theme sync golden tests + reduced-motion bypass verification |
| `OUR-033` | Native accessibility & screen-reader support (`accesskit` on Linux AT-SPI2) + keyboard shortcut conflict detection between Ourio and Zellij | M8 | `OUR-M8-6` | AccessKit tree snapshot tests + keymap conflict detector unit tests |
| `OUR-034` | Typed settings schema & management adapter for `Terminal > Ourio > Zellij (multiplexer)` and Atuin settings with `explain`, `preview`, and `validate` | M9 | `OUR-M9-1` | Schema validation, `explain`/`preview` golden tests, unknown-key rejection |
| `OUR-035` | Native OuroWarden integration via optional public IPC/protocol boundary (auto-fill, secret prompt, SSH agent status; zero private deps, zero secret logging) | M9 | `OUR-M9-2` | Mock IPC provider tests + leak-guard/dep-graph/log-redaction audit |
| `OUR-036` | Maximum performance & GPU gates: input-to-photon latency, throughput, 120Hz+ frame pacing, zero-wakeup idle, bounded scrollback memory, NVIDIA budgets + Intel correctness, flamegraph + headless Wayland GPU tests | M9 | `OUR-M9-3` | Workstation benchmark suite + flamegraph + headless Sway GPU gate |
