# Ourio Native Stack Roadmap

**Status:** Planning baseline (2026-11-29)
**Tracking:** `Moins-Technologies-Inc/Ourio#6`, `Moins-Technologies-Inc/OuroHub#258`
**Rule:** Milestones are strictly dependency-ordered with checkable exit criteria. No calendar dates are fabricated.

---

## Milestone Dependency Graph

```text
M0 (Governance & Stack Baseline)
 ├──► M1 (Native Workspace Switcher, Sidebar, Overview & OurioPicker)
 │     ├──► M6 (Visual Layout Editor & Native Plugin Bridge)  ◄── depends on M2
 │     └──► M8 (Wayland Desktop & QoL Suite)                  ◄── depends on M1, M2, M3
 ├──► M2 (Zellij Core: Phase 1 Bridge, Sizing & Protocol Sync)
 │     ├──► M3 (Native Atuin Integration & Scoped History Search)
 │     ├──► M4 (Clean Hermes Agent Recovery & Resurrection)
 │     ├──► M5 (Phase 2 Native RenderFrame Client & Graphics/State Parity)
 │     └──► M7 (Terminal Automation API: SDK/Socket/JSON-RPC/CLI/MCP) ◄── depends on M1, M2
 └──► M9 (Settings Adapter, OuroWarden Bridge & Perf Sign-Off) ◄── depends on M2–M8
```

---

## M0: Governance, Fork Hygiene & Default Stack Baseline
**Requirements:** `OUR-001`, `OUR-002`, `OUR-003`
**Issues:** `OUR-M0-1`, `OUR-M0-2`, `OUR-M0-3`
**Goal:** Establish Linux x86_64 fork hygiene, default Ourio + Zellij + Atuin stack launcher with plain-shell opt-out (`--plain` / `stack.mode = "plain"`), non-destructive config handling, and owner sign-off on blocking decisions (`OD-1`–`OD-5`).
**Exit Criteria:**
- [ ] Linux x86_64 CI/workstation check script passes (`fmt`, `clippy`, `doc`, `test`, `leakguard`, 800-line cap, zero private deps).
- [ ] Fresh-profile bootstrap launches Ourio + Zellij + Atuin; `--plain` launches bare `$SHELL` without touching pre-existing user configs or history.
- [ ] Blocking owner decisions (`OD-1`–`OD-5`) recorded in `docs/ourio/DECISIONS.md`.

## M1: Native Workspace Switcher, Sidebar, Overview & OurioPicker Integration
**Requirements:** `OUR-004`, `OUR-005`, `OUR-006`
**Issues:** `OUR-M1-1`, `OUR-M1-2`, `OUR-M1-3`
**Dependencies:** `M0`
**Goal:** Ship customizable native Rust workspaces, sidebar switcher, workspace overview UI, and clean `OurioPicker` integration/migration.
**Exit Criteria:**
- [ ] Users can create, rename, reorder, customize, and switch workspaces natively via keyboard and mouse.
- [ ] Sidebar switcher and overview render live session/tab/attention badges (verified via headless Wayland GPU tests on workstation).
- [ ] `OurioPicker` workflows are cleanly integrated into the native switcher without breaking standalone picker usage.

## M2: Zellij Integration Core — Phase 1 Bridge, Multi-Client Sizing & Protocol Sync
**Requirements:** `OUR-007`, `OUR-008`, `OUR-009`, `OUR-010`
**Issues:** `OUR-M2-1`, `OUR-M2-2`, `OUR-M2-3`, `OUR-M2-4`, `OUR-M2-5`
**Dependencies:** `M0`
**Goal:** Deliver Phase 1 stock-Zellij integration (background WASM plugin + `zellij events`/`pipe`), enforce off-screen/inactive client non-clamping, and harden terminal protocol sync (OSC 7, 133, 52, 7501, Kitty graphics) with strict escape-sequence trust boundaries.
**Exit Criteria:**
- [ ] Background plugin + `zellij events` spike & production bridge drive native Ourio tabs/attention state with zero Zellij fork.
- [ ] Multi-client resize regression suite proves off-screen/minimized Ourio windows never clamp active Zellij pane size.
- [ ] Protocol conformance & fuzz suites pass for OSC 7, 133, 52 (write yes, read opt-in), 7501, and Kitty graphics inside Zellij panes.

## M3: Native Atuin Integration & Scoped History Search
**Requirements:** `OUR-011`, `OUR-012`, `OUR-013`, `OUR-014`
**Issues:** `OUR-M3-1`, `OUR-M3-2`, `OUR-M3-3`, `OUR-M3-4`
**Dependencies:** `M0`, `M2`
**Goal:** Ship local-only default Atuin integration (Option C hybrid), additive Fish/Bash/Zsh hooks, Ourio's metadata-only sidecar correlation DB, and combined/scoped history search UI cleanly separating Atuin commands, terminal scrollback, and Hermes transcripts.
**Exit Criteria:**
- [ ] Network-isolated test confirms zero outbound traffic under default local-only Atuin settings; read-only SQLite access never mutates `history.db`.
- [ ] Fish (`--disable-up-arrow`, `$fish_private_mode`), Bash, and Zsh hook suites pass without clobbering existing user hooks.
- [ ] Scoped search (`window > workspace > zellij_session > tab > pane`) returns accurate results across Zellij resurrections in `< 15 ms` p95 over 100k rows.

## M4: Clean Hermes Agent Recovery & Session Resurrection
**Requirements:** `OUR-015`, `OUR-016`
**Issues:** `OUR-M4-1`, `OUR-M4-2`
**Dependencies:** `M2`
**Goal:** Eliminate mangled alternate-screen resurrection for Hermes Agent and other full-screen TUIs using `zellij action set-resurrection-command` + `serialize_pane_viewport false` + Hermes per-terminal breadcrumbs / `--resume <id> --in <dir>`.
**Exit Criteria:**
- [ ] Kill-and-resurrect integration test proves Hermes resumes cleanly into a fresh alternate screen from its SQLite session store with zero mangled ANSI replay.
- [ ] Failed resurrection falls back gracefully to a fresh shell in the recorded CWD with an actionable diagnostic banner.

## M5: Native Per-Pane RenderFrame Client & Graphics/State Parity (Phase 2)
**Requirements:** `OUR-017`, `OUR-018`, `OUR-019`
**Issues:** `OUR-M5-1`, `OUR-M5-2`, `OUR-M5-3`, `OUR-M5-4`
**Dependencies:** `M2`
**Goal:** Validate and build a production native `RenderFrame` (`structured_render.rs`) client over Zellij `contract_version_1` IPC with full cursor/alt-screen/Kitty-keyboard/mouse/resize/scrollback/selection/cross-pane search/graphics/floating-pane/WASM-plugin/multi-client parity, plus upstream/spike path for per-pane/off-screen streaming.
**Exit Criteria:**
- [ ] M5 IPC spike validates `RenderFrame` + `PaneRect` decoding and records upstream vs fork recommendation for off-screen/per-pane streaming.
- [ ] Native `RenderFrame` client passes state, input, resize, Kitty/Sixel graphics (`SharedFile`/`Inline`), floating pane, WASM plugin pane, and multi-client parity suites on workstation.

## M6: Visual Layout Editor & Versioned Native Plugin Bridge
**Requirements:** `OUR-020`, `OUR-021`, `OUR-022`
**Issues:** `OUR-M6-1`, `OUR-M6-2`, `OUR-M6-3`
**Dependencies:** `M1`, `M2`
**Goal:** Deliver a visual editor for Zellij KDL / Ourio workspaces and an optional versioned native plugin bridge (`ourio.ui.v1`) for Rio-aware Zellij plugins that preserves existing WASM plugins and strictly enforces Zellij's 17 permissions.
**Exit Criteria:**
- [ ] Visual layout editor round-trips valid Zellij KDL and Ourio workspace configs without data loss.
- [ ] Native plugin bridge delivers menus/dialogs, toolbars, sidebars, status widgets, command palette, notifications, file pickers, workspace actions, and theme extensions.
- [ ] Negative security suite confirms zero privilege escalation across all 17 Zellij `PermissionType` variants and existing WASM plugins remain unaffected.

## M7: Terminal Automation API (SDK, Socket, JSON-RPC, CLI, MCP)
**Requirements:** `OUR-023`, `OUR-024`, `OUR-025`
**Issues:** `OUR-M7-1`, `OUR-M7-2`, `OUR-M7-3`
**Dependencies:** `M1`, `M2`
**Goal:** Expose a versioned Unix socket JSON-RPC 2.0 automation API with strict `observe` vs `control` capability separation, Rust SDK, `ourio ctl` CLI, and optional MCP server.
**Exit Criteria:**
- [ ] Authz negative tests verify `observe`-scoped clients are rejected on all `control` RPCs and `SO_PEERCRED` rejects foreign UIDs.
- [ ] Rust SDK (`ourio-automation`), `ourio ctl` CLI, and optional MCP server pass contract and log-redaction tests.

## M8: Wayland Desktop & QoL Suite (Linux-First)
**Requirements:** `OUR-026`, `OUR-027`, `OUR-028`, `OUR-029`, `OUR-030`, `OUR-031`, `OUR-032`, `OUR-033`
**Issues:** `OUR-M8-1`, `OUR-M8-2`, `OUR-M8-3`, `OUR-M8-4`, `OUR-M8-5`, `OUR-M8-6`
**Dependencies:** `M1`, `M2`, `M3`
**Goal:** Deliver Linux/Wayland QoL: Quake dropdown, OuroSearch runner, Wayland StatusNotifierItem tray & OS notification actions, modifier-click source navigation, recordings/replay & scrollback export, workspace deep links & activity heatmaps, Zellij/`OuroTheme` theme sync & reduced-motion pane animations, AccessKit screen-reader support, and Ourio/Zellij keymap conflict detection.
**Exit Criteria:**
- [ ] All 8 QoL requirement areas (`OUR-026`–`OUR-033`) pass their respective headless Wayland, D-Bus mock, golden export, AccessKit, and keymap-conflict suites on workstation.

## M9: Settings Adapter, OuroWarden Bridge & Maximum Performance Sign-Off
**Requirements:** `OUR-034`, `OUR-035`, `OUR-036`
**Issues:** `OUR-M9-1`, `OUR-M9-2`, `OUR-M9-3`
**Dependencies:** `M2`–`M8`
**Goal:** Deliver the typed `Terminal > Ourio > Zellij (multiplexer)` + Atuin settings adapter (`explain`/`preview`/`validate`), the optional public-IPC OuroWarden bridge, and final workstation performance/GPU sign-off.
**Exit Criteria:**
- [ ] Typed settings schema covers 100% of Ourio, Zellij, and Atuin options with `explain`/`preview`/`validate` golden tests (cross-repo `OuroManagement` UI tracked separately).
- [ ] OuroWarden public IPC bridge passes mock provider, `zeroize`/no-secret-log, and zero-private-dependency audits.
- [ ] Workstation benchmark & flamegraph suite passes NVIDIA first-class budgets (input-to-photon, throughput, 120Hz+ pacing, zero-wakeup idle, bounded scrollback) and Intel correctness gating.
