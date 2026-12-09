# Ourio Programme Decisions

**Status:** Planning baseline (2026-11-29)
**Rule:** Confirmed owner decisions are binding. Open owner decisions (`OD-1`–`OD-9`) carry conservative proposed defaults for planning only; agents never decide open questions for the owner.

---

## 1. Confirmed Owner Decisions (2026-11-29)

| Ref | Decision | Binding Rule |
|---|---|---|
| Confirmed-1 | Platform target (hub rule Q6) | Linux x86_64 only for Ourio programme delivery. Drop macOS Spotlight and macOS menu bar; integrate with OuroSearch as the Linux runner. Do not delete upstream Rio cross-platform code during planning. |
| Confirmed-2 | Default terminal stack | Ourio + Zellij + Atuin are all three the default stack, with an explicit plain-shell recovery/opt-out path. Never silently migrate existing user configs, profiles, or history. |
| Confirmed-3 | Public-tier fork boundary (hub rule E34) | Never depend on, import, or link private repositories (`libs/shared`, private OuroWarden crates). OuroWarden integration uses an optional public IPC/protocol capability boundary. |
| Confirmed-4 | Privacy & file cap (hub rules D3, E8) | Roles-not-names privacy in all committed files; 800-line hard cap on new/changed text files; `rust-version = "1.100.0"`. |
| OD-1 | Phase 2 Per-Pane Rendering (Option A) | Native `RenderFrame` client over Zellij `v0.46` IPC first + upstream PRs for per-pane/off-screen streaming; fork Zellij only if spike proves upstream cannot support. |
| OD-2 | Same-Tab Multi-Client Sizing (Option A) | Auto-park hidden/minimized Ourio windows + clamp indicator & claim-viewport action for same-tab viewers (stock Zellij). |
| OD-3 | Atuin Query Architecture (Option C) | Embed `atuin-client` / version-matched daemon client directly in Ourio (must guard against DB migration skew vs any system `atuin` binary). |
| OD-4 | `ATUIN_SESSION` Across Resurrection (Option A) | Fresh `ATUIN_SESSION` per shell process + Ourio sidecar mapping `[atuin_session_uuid, ...]` to logical pane. |
| OD-5 | Fish Keybindings & Atuin Privacy (Option A) | Local-only defaults (`auto_sync = false`, `update_check = false`, `secrets_filter = true`, `[output]`/`[threads]` off) and `atuin init fish --disable-up-arrow`. |
| OD-6 | Hermes Resurrection Registration (Option A) | Immediate wrapper (`zellij action set-resurrection-command "hermes -c --in $PWD"`) + upstream Hermes enhancement registering exact `hermes --resume <id> --in <cwd>`. |
| OD-7 | Native Plugin Bridge & Permissions (Option A) | Versioned `ourio.ui.v1` over `zellij pipe`, strictly enforcing Zellij's 17 `PermissionType`s + user consent for native dialogs. |
| OD-8 | Automation Auth & URI Scheme (Option A) | `0600` Unix socket + `SO_PEERCRED` + `observe`/`control` capability token split (`control` off by default); `ourio://` primary + opt-in `rio://`. |
| OD-9 | OuroWarden Public IPC Contract (Option A) | Small public versioned capability protocol (`org.ouro.SecretsBridge1` over D-Bus/UDS) with `zeroize` buffers; zero private crate dependencies. |

---

## 2. Decision Brief Archive (`OD-1`–`OD-9`, All Answered 2026-11-29)

### OD-1: Phase 2 Per-Pane Native Rendering Architecture
**Context:** Phase 1 ships stock Zellij via background plugin + `zellij events`/`pipe` + OSC side channel (`OUR-007`). For Phase 2 native per-pane rendering (`OUR-017`–`OUR-019`), Zellij `v0.46` provides `RenderFrame` (`structured_render.rs`), which streams screen-level cells + `PaneRect` geometry, but not off-screen tabs or `PaneId`-tagged `WireCell` grids.
- **Option A (Recommended):** Native `RenderFrame` client over Zellij `contract_version_1` IPC first, paired with upstream PRs proposing `PaneId`-tagged rows / off-screen streaming (`#3965` / `structured_render.rs`); fork Zellij only if a Phase 2 spike proves upstream cannot support a required capability.
  - *Pros:* Zero immediate fork maintenance; leverages upstream `v0.46` `RenderFrame` + Kitty `SharedFile`; compatible with stock remote Zellij.
  - *Cons:* Off-screen tab streaming depends on upstream acceptance or a later narrow fork.
- **Option B:** Fork Zellij immediately to add per-pane `WireCell` + layout AST streaming.
  - *Pros:* Full control over wire protocol immediately.
  - *Cons:* High rebase burden against fast-moving Zellij (`0.45`→`0.46` in 3 months); breaks stock remote SSH Zellij.
- **Option C:** Build an Ourio-native multiplexer using `rio-vt` + `Engine::adopt_surface`.
  - *Pros:* Zero-copy internal grids.
  - *Cons:* Rebuilds persistence, resurrection, remote attach, and WASM plugin ecosystem (4–6+ months).
- **Consequence:** Governs M5 spike scope and whether a Zellij fork repo is ever created.
- **Proposed default until decided:** Option A.

### OD-2: Same-Tab Multi-Client Sizing Policy
**Context:** Zellij `v0.45+` (PR #5133) already stops cross-tab clients from clamping each other. However, two clients viewing the *same* tab still clamp to `min(rows, cols)` (`OUR-008`).
- **Option A (Recommended):** In Ourio, auto-park/switch hidden or minimized Ourio windows onto an idle/detached client state (so off-screen Ourio clients never view an active tab), and for genuinely simultaneous same-tab viewers, surface a clear resize-clamp indicator with an optional "claim viewport" action while tracking upstream `#4253`/`#5624`.
  - *Pros:* Solves the common off-screen/minimized clamp case with stock Zellij; zero fork debt.
  - *Cons:* Two live visible windows on the exact same tab still share `min(rows, cols)` until upstream adds per-client fit.
- **Option B:** Require a Zellij patch/fork extending `mobile_web_prefs.fit = false` to native terminal clients.
  - *Pros:* Independent sizing even on shared visible tabs.
  - *Cons:* Requires maintaining a Zellij fork.
- **Consequence:** Governs M2 `OUR-008` implementation boundary.
- **Proposed default until decided:** Option A.

### OD-3: Atuin Integration & Query Architecture
**Context:** `atuin-client` is an unstable internal crate, and `atuin-daemon` enforces `StrictVersionInterceptor` (`BUILD_STR` exact match). `history.db` is a derived cache over encrypted `records` (`OUR-011`, `OUR-013`).
- **Option A (Recommended — Option C Hybrid):** Let the system `atuin` CLI + `atuin-daemon` own all writes/sync; Ourio queries `history.db` strictly read-only (`?mode=ro`, WAL-safe) with fallback to `atuin search --format` (unit-separator delimited), plus an Ourio-owned sidecar DB (`session-map.db`) for `window > workspace > zellij_session > tab > pane` correlation.
  - *Pros:* Zero mutation of Atuin DB; immune to `StrictVersionInterceptor` and `atuin-client` API churn; `<15 ms` native UI queries.
  - *Cons:* Depends on `history` table column stability (additive since 2021; guarded by runtime schema check).
- **Option B:** CLI/daemon-only (spawn `atuin search` per query, no direct SQLite reads).
  - *Pros:* Zero SQLite schema coupling.
  - *Cons:* Higher latency per keystroke; no `--json` or `--session` CLI flag; fragile delimiter parsing on multi-line commands.
- **Option C:** Embed `atuin-client` / version-matched `atuin-daemon` client in Ourio.
  - *Pros:* In-process `nucleo` search.
  - *Cons:* Tight release coupling, large dependency tree, risk of DB migration skew against user's system `atuin`.
- **Consequence:** Governs M3 `OUR-011` and `OUR-014` storage/query implementation.
- **Proposed default until decided:** Option A.

### OD-4: `ATUIN_SESSION` Lifecycle Across Zellij Resurrection
**Context:** On Zellij resurrection, a new shell generates a new `ATUIN_SESSION` UUID (`OUR-013`).
- **Option A (Recommended):** Keep fresh `ATUIN_SESSION` per shell process and map `[atuin_session_uuid, ...]` to the logical pane in Ourio's sidecar DB.
  - *Pros:* Preserves Atuin's native per-shell `--filter-mode session` accuracy while Ourio UI shows continuous pane/tab/workspace history across restarts.
  - *Cons:* Running bare `atuin search --filter-mode session` inside a resurrected shell shows only the current shell lifetime.
- **Option B:** Persist and inject a stable `ATUIN_SESSION` UUID per logical pane across resurrections.
  - *Pros:* Native `atuin` session filter spans resurrections automatically.
  - *Cons:* Conflates distinct shell lifetimes if a pane is reused for unrelated tasks.
- **Consequence:** Governs M3 `OUR-013` shell env & sidecar schema.
- **Proposed default until decided:** Option A.

### OD-5: Default Fish Keybindings & Atuin Privacy Defaults
**Context:** Fish users rely on Up-arrow for inline autosuggestions/prefix search; Atuin defaults `update_check = true` upstream (`OUR-011`, `OUR-012`).
- **Option A (Recommended):** Default Ourio-managed Atuin setup to local-only (`auto_sync = false`, `update_check = false`, `secrets_filter = true`, `[output]` and `[threads]` off) and `atuin init fish --disable-up-arrow` (`Ctrl-R` bound; Fish Up-arrow preserved).
  - *Pros:* Zero unexpected network traffic; preserves Fish ergonomics; opt-in sync/output/threads.
  - *Cons:* Users expecting Atuin on Up-arrow must toggle one setting.
- **Option B:** Enable both `Ctrl-R` and Up-arrow bindings by default.
  - *Pros:* Matches upstream Atuin defaults.
  - *Cons:* Clobbers Fish's native inline Up-arrow experience.
- **Consequence:** Governs M0/M3 default config generator.
- **Proposed default until decided:** Option A.

### OD-6: Hermes Resurrection Command Registration Path
**Context:** Clean Hermes recovery requires registering `hermes --resume <id> --in <cwd>` with Zellij `v0.46.0`'s `set-resurrection-command` (`OUR-015`).
- **Option A (Recommended):** Ship an immediate Ourio shell/wrapper hook calling `zellij action set-resurrection-command "hermes -c --in $PWD"` (using Hermes's per-Zellij-pane breadcrumb) AND propose an upstream Hermes enhancement that registers exact `hermes --resume <session_id> --in <cwd>` directly when `ZELLIJ_PANE_ID` is set.
  - *Pros:* Works immediately with zero Hermes fork; upgrades seamlessly to exact session-ID pinning.
  - *Cons:* Two-step rollout (breadcrumb fallback first, exact ID second).
- **Option B:** Wrapper-only (`hermes -c --in $PWD`), no upstream Hermes change.
  - *Pros:* Simpler scope.
  - *Cons:* Relies on 30-day breadcrumb expiry and pane-ID stability.
- **Consequence:** Governs M4 `OUR-015`.
- **Proposed default until decided:** Option A.

### OD-7: Native Plugin Bridge Protocol & Permission Escalation Policy
**Context:** Rio-aware Zellij plugins need native UI surfaces while preserving Zellij's 17 `PermissionType` variants (`OUR-021`, `OUR-022`).
- **Option A (Recommended):** Versioned JSON/CBOR message protocol over `zellij pipe` (`ourio.ui.v1`), where Ourio verifies the plugin's granted Zellij permissions before honoring any native UI request; native-only capabilities (e.g., file picker, notifications, clipboard) require explicit matching Zellij permission (`OpenFiles`, `ReadApplicationState`, `WriteToClipboard`) plus user consent for elevated dialogs—never silently escalating beyond Zellij's 17 permissions.
  - *Pros:* Stock Zellij compatible; strict least-privilege; zero breaking changes to existing WASM plugins.
  - *Cons:* Slightly higher IPC latency than a custom host-function ABI (acceptable for UI chrome).
- **Option B:** Define new WASM host imports requiring a Zellij fork.
  - *Pros:* Direct host-call ergonomics.
  - *Cons:* Breaks stock Zellij compatibility and requires maintaining a fork.
- **Consequence:** Governs M6 `OUR-021`–`OUR-022`.
- **Proposed default until decided:** Option A.

### OD-8: Automation Socket Auth & Workspace Deep-Link URI Scheme
**Context:** Automation API (`OUR-023`–`OUR-025`) separates read-only observation from active input/control; deep links (`OUR-031`) must not break existing desktop handlers.
- **Option A (Recommended):**
  1. Automation socket in `$XDG_RUNTIME_DIR/ourio/ctl-<pid>.sock` (`0600`, `SO_PEERCRED` UID check) with per-client capability tokens (`observe` vs `control`, `control` disabled by default unless enabled in config or interactive consent).
  2. Primary URI scheme `ourio://workspace/<name>` with optional opt-in `rio://` handler registration so existing Rio installations are never hijacked.
  - *Pros:* Defense-in-depth against same-UID rogue scripts/MCP tools; non-destructive desktop URI registration.
  - *Cons:* Automation control clients must present a session token or be explicitly allow-listed.
- **Option B:** Unix socket `0600` + `SO_PEERCRED` only (no `observe`/`control` token split) and unconditional `rio://` registration.
  - *Pros:* Simpler client setup.
  - *Cons:* Any local process or MCP server with socket access can inject keystrokes; risks hijacking upstream `rio://`.
- **Consequence:** Governs M7 `OUR-023`/`OUR-025` and M8 `OUR-031`.
- **Proposed default until decided:** Option A.

### OD-9: OuroWarden Public IPC/Protocol Contract
**Context:** Ourio is public-tier and cannot depend on private OuroWarden crates (`OUR-035`).
- **Option A (Recommended):** Define a small, public, versioned capability protocol (`org.ouro.SecretsBridge1` over D-Bus or Unix socket JSON-RPC) with optional feature discovery at runtime: SSH agent status, user-confirmed secret prompt, and targeted auto-fill into the focused pane without Ourio persisting or logging secret bytes (`zeroize` in transient buffers).
  - *Pros:* Clean public/private boundary; works with OuroWarden or any compatible Secret Service provider; zero private dependencies.
  - *Cons:* Requires publishing and versioning the small public contract.
- **Option B:** Standard `org.freedesktop.secrets` Secret Service only (no OuroWarden-specific auto-fill/SSH status extensions).
  - *Pros:* Zero custom protocol.
  - *Cons:* Loses rich SSH-agent status and targeted terminal auto-fill UX.
- **Consequence:** Governs M9 `OUR-035`.
- **Proposed default until decided:** Option A.

---

## 3. Live Settings Decisions (`OUR-037`, Answered 2026-12-06 and 2026-12-07)

Asked for the live-settings feature (`OUR-037`, tracking issue `Moins-Technologies-Inc/Ourio#98`). Hub decision records: `E598`–`E603`, `E615`, `E616`. User-facing description: [../wiki/live-settings.md](../wiki/live-settings.md).

| Ref | Hub record | Decision | Binding Rule |
|---|---|---|---|
| Delivery | `E598` | Options A, B and C | Three slices: watched `settings.toml` (A), `ourio settings` command (B), in-terminal panel (C). No OuroControlCenter page. |
| `OD-S1` | `E599` | Option A | `settings.toml` is the primary file. `terminal.ourio.stack.mode` is read there first and falls back to `stack.toml`, which is never deleted or rewritten. |
| `OD-S2` | `E600` | Option B | With the Ourio stack active, `Ctrl+Shift+,` opens the Ourio settings panel (Slice C), which offers an action to open Rio's `config.toml`; in `--plain` the chord keeps Rio's behaviour. |
| `OD-S3` | `E601` | Option A | Symlinks and non-regular files are refused (`O_NOFOLLOW`) on `settings.toml`, `stack.toml` and `$XDG_CONFIG_HOME/ourio`, for reads and writes. Start-up fails closed to the plain fallback; a reload keeps the previous settings. |
| `OD-S4` | `E602` | Option A | When `settings.toml` is deleted while Ourio runs, live settings return to the built-in defaults at once and the directory stays watched. |
| `OD-S5` | `E603` | Option A | `ourio settings set` and `unset` (Slice B) and the panel (Slice C) require an explicit confirmation when an edit moves an Elevated key away from its safe default or newly raises a security notice. |
| `OD-S6` | `E615` | Option A | A `settings.toml` that contains `atuin.sync_token`, in any TOML form, is rejected whole with the redacted error `atuin_sync_token_file_forbidden`. At start-up the defaults apply with the stack active; on reload the previous settings stay. The error and the logs never contain the token. |
| `OD-S7` | `E616` | Option A | `stack.plain_escape_hatch` stays in the schema and does nothing: `--plain` is always honoured, and the value `false` validates with the warning `stack_plain_escape_hatch_ignored`. |
