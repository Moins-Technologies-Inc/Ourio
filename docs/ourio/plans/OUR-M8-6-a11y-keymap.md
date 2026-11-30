# OUR-M8-6: Linux AccessKit Accessibility Tree & Ourio/Zellij Keymap Conflict Detector

Status: Review
Owner app/crate: `ourio/ourio-a11y-keymap` (standalone MIT workspace inside `Moins-Technologies-Inc/Ourio`; root `Cargo.toml` and upstream Rio files untouched)
Matrix row: `FEATURES.md#OUR-M8-6` (`Moins-Technologies-Inc/Ourio#39`)

## 1. Plan

- **Purpose and user-visible behaviour:**
  1. **AccessKit Accessibility Tree Builder (`src/a11y/`):** Converts Ourio UI state (`WindowState`, `WorkspaceNode`, `TabNode`, `PaneNode`, `HistoryPaletteNode`, interactive sidebar `ControlNode`s) into deterministic `accesskit::TreeUpdate` full and incremental diff snapshots, validates structural tree invariants (`validate_full_tree_update`), sanitizes ANSI CSI/OSC and C0/C1/DEL/bidi control sequences (`sanitize_label`, `sanitize_pane_text` retaining trailing `MAX_PANE_TEXT_CHARS`), and provides a typed synchronous `AtSpiAdapter` (`ActivationHandler`, `ActionHandler`, `DeactivationHandler`) translating `accesskit::ActionRequest` into `A11yActionEvent`.
  2. **Ourio / Zellij KDL Keymap Conflict Detector (`src/keymap/`, `src/kdl_parser.rs`):** Normalizes Ourio (`"Ctrl+Shift+T"`, `"Ctrl++"`) and Zellij (`"Ctrl Shift t"`, `" "`, `"{primary} p"`) key chords into canonical `KeyChord` values; parses bounded Zellij `0.46.1` KDL `keybinds` blocks (including `preset`, `{primary}`/`{secondary}`/`{unlock}`, `clear-defaults`, `//`, `/* ... */`, `/-` slashdash comments, raw strings, `\` line continuations, and quoted properties); and detects exact collisions, `ModePrefixShadow`, and Atuin `Ctrl+R` shadowing with collision-free `ResolutionHint`s.
- **Non-goals (what this feature does not do):**
  - Does not wire the live `accesskit_unix::Adapter` into `frontends/rioterm` or open D-Bus/AT-SPI connections (that platform window hookup lands when integrated into `frontends/rioterm`, plugging directly into `AtSpiAdapter`).
  - Does not read user files from disk, spawn `zellij`, or modify user configuration files.
  - Does not depend on any private-tier, FCL, or async-runtime crate.
- **Tenants (multi-tenancy):**
  - Pure in-process library crate operating exclusively on caller-supplied structs and `&str` inputs with zero global mutable state, zero filesystem I/O, and zero network I/O. Multiple windows, sessions, or tenants instantiate independent `A11yTreeBuilder` / `AtSpiAdapter` instances without interference.
- **Inputs / outputs / interfaces (API signatures):**
  - `a11y::node_id_for(kind: NodeKind, local_id: u64) -> NodeId`
  - `a11y::node_id_for_path(kind: NodeKind, path: &[u64]) -> NodeId`
  - `a11y::sanitize_label(raw: &str) -> String` / `a11y::sanitize_pane_text(raw: &str) -> String`
  - `a11y::validate_full_tree_update(update: &TreeUpdate) -> Result<(), TreeValidationError>`
  - `a11y::A11yTreeBuilder::{new, build_full_update, build_incremental_update, translate_action, translate_action_for_state, reset}`
  - `a11y::AtSpiAdapter<P: A11yStateProvider, S: A11yActionSink>` implementing `accesskit::{ActivationHandler, ActionHandler, DeactivationHandler}`
  - `keymap::KeyChord::{parse_ourio, parse_zellij, to_zellij_string}`
  - `keymap::ZellijMode` (`Normal`, `Locked`, `Pane`, `Tab`, `Resize`, `Move`, `Search`, `Session`, `Scroll`, `EnterSearch`, `Tmux`, `RenameTab`, `RenamePane`, `RenameSession`, `Prompt`)
  - `keymap::ZellijKeybinds::{empty, with_defaults, get}`
  - `keymap::detect_conflicts(ourio_bindings: &[OurioBinding], zellij_config: &ZellijKeybinds) -> Vec<KeymapConflict>`
  - `kdl_parser::parse_zellij_keybinds(input: &str) -> Result<ZellijKeybinds, KdlError>`
- **Config keys (name, type, default, layer):**
  - None owned by this library crate; reads caller-supplied Zellij KDL `keybinds` attributes (`clear-defaults`, `preset`, `primary`, `secondary`, `unlock`) and Ourio `OurioBinding` slices.
- **Acceptance criteria:**
  - Every generated `TreeUpdate` passes `validate_full_tree_update` (non-zero unique IDs, no cycles, no multi-parent/duplicate edges, no root-as-child, no orphans, valid non-disabled focus).
  - Colliding local `TabNode::id` / `PaneNode::id` across multiple workspaces produce distinct path-scoped `NodeId`s.
  - `AtSpiAdapter` activates lazily, dispatches typed `A11yActionEvent`s (ignoring disabled controls), emits incremental diffs while active, and resets on deactivation.
  - KDL parser handles stock Zellij `0.46.1` defaults and syntax without panicking on malformed, deeply nested (`> 32`), or oversized (`> 256 KiB`) inputs.
  - Conflict detector emits collision-free alternative chords, suggests rebinding `SwitchToMode` on `ModePrefixShadow`, and gates `UseZellijLockedMode` appropriately.
- **Target tests (unit, integration, property, golden, stress):**
  - `tests/a11y_tree.rs`: full tree invariants, path-scoped multi-workspace collisions, validator rejection of zero/duplicate/missing/multi-parent/duplicate-edge/cycle/root-as-child/orphan trees, disabled-control focus fallback, CSI/OSC/bidi sanitization + trailing truncation, incremental diffs, and `AtSpiAdapter` lifecycle/action dispatch.
  - `tests/keymap_conflicts.rs`: Ourio/Zellij chord parsing (`Ctrl++`, `Ctrl+Plus`, `" "`, modifier order invariance, error paths), stock Zellij `0.46.1` defaults, KDL `keybinds` (`clear-defaults`, `preset`, `{primary}`/`{secondary}`/`{unlock}`, `/-` slashdash, raw strings, `\` continuations, quoted props, `RenameSession`, malformed/oversized inputs, `Error::source()`), and conflict detection / collision-free resolution hints.
  - Doc-tests across `src/lib.rs`, `src/a11y/`, `src/keymap/`, and `src/kdl_parser.rs`.

## 2. Skip (reuse)

| Candidate crate/app/IPC | Maturity (version, last release, downloads, maintainers) | Licence | Already in graph? | Decision |
|---|---|---|---|---|
| `accesskit` | `0.25.x`, active AccessKit maintainers, widely adopted | `MIT OR Apache-2.0` | Yes (`default-features = false`) | **Adopt** for `TreeUpdate`, `Node`, `NodeId`, `Role`, `Action`, and handler traits. |
| `thiserror` | `2.x`, dtolnay, standard Rust error derive | `MIT OR Apache-2.0` | Yes | **Adopt** for typed library error enums (`TreeValidationError`, `KeyParseError`, `KdlError`). |
| `tracing` | `0.1.x`, Tokio project, standard structured logging | `MIT` | Yes | **Adopt** for structured diagnostic events (counts/IDs/modes/offsets only). |
| `accesskit_unix` | `0.17+`, AccessKit Linux AT-SPI backend | `MIT OR Apache-2.0` | No (pulls async/zbus/windowing stack) | **Defer** to `frontends/rioterm` integration; expose synchronous `AtSpiAdapter` implementing `accesskit::{ActivationHandler, ActionHandler, DeactivationHandler}` here. |
| `kdl` | `6.x`, kdl-rs | `Apache-2.0` | No (pulls `miette`/`winnow` tree) | **Skip** to keep this standalone MIT crate minimal, bounded (`MAX_KDL_BYTES`, `MAX_KDL_DEPTH`), and panic-free with zero extra parser dependencies. |

Custom code that remains and why:
- Pure safe Rust bounded Zellij KDL `keybinds` tokenizer/parser (`src/kdl_parser.rs`) to enforce strict byte/depth caps and Zellij `0.46.1` preset/leader expansion without heavy parser dependencies.
- Pure safe Rust ANSI CSI/OSC and bidi sanitizer (`src/a11y/sanitize.rs`) with bounded `VecDeque` ring buffer for O(MAX_PANE_TEXT_CHARS) memory.

## 3. Remove (cascade and refactor)

- **Systems affected:** Standalone crate `ourio/ourio-a11y-keymap` only; zero edits to upstream Rio crates or root `Cargo.toml`.
- **Repeated code to extract:** Split `src/a11y/` into `mod.rs`, `sanitize.rs`, `validate.rs`, `actions.rs` and `src/keymap/` into `mod.rs`, `zellij.rs`, `conflicts.rs` so every file stays well under the 800-line cap. Removed redundant `PaneNode::is_focused` (single focus source of truth in `WindowState::focus`) and dead `saw_keybinds` branch in `src/kdl_parser.rs`.
- **Simplest design chosen:** Deterministic FNV-1a path-scoped `NodeId` allocation with collision-checked probing; synchronous `BTreeMap` snapshot diffing; iterative DFS tree validation.
- **Rollback or migration:** Crate is self-contained and unpublished (`publish = false`); rollback is deleting `ourio/ourio-a11y-keymap/` and this plan file.

## 4. Optimize

- **Data layout and ownership:** `BTreeMap` / `BTreeSet` for deterministic ordering of `TreeUpdate::nodes` and `ZellijKeybinds::bindings`; `VecDeque<char>` bounded to `MAX_PANE_TEXT_CHARS` (4096) in `sanitize_pane_text`.
- **Allocation / I/O budget:** Zero disk or network I/O; KDL inputs capped at `MAX_KDL_BYTES = 256 KiB` and `MAX_KDL_DEPTH = 32`; label strings capped at `MAX_LABEL_CHARS = 256`; pane text capped at `MAX_PANE_TEXT_CHARS = 4096`.
- **Hot paths:** `A11yTreeBuilder::build_incremental_update` emits only changed `Node`s; `AtSpiAdapter::update_if_active` is a no-op (`None`) when assistive technology is inactive.

## 5. Failure

| Failure | Cause (internal/external) | Detection | Handling | User message |
|---|---|---|---|---|
| Invalid `TreeUpdate` structure (zero ID, duplicate ID, missing child/focus/root, cycle, root-as-child, duplicate edge, multi-parent, orphan) | Internal caller/state bug | `validate_full_tree_update` iterative DFS from `tree.root` | Return typed `TreeValidationError`, log `tracing::warn!` with IDs only | Typed `Display` error naming the invariant and `NodeId`. |
| Missing or disabled `FocusTarget` | External UI state transition | Checked during `build_snapshot` | Fall back `TreeUpdate::focus` to `root_id`; ignore `ActionRequest` on disabled controls | N/A (safe fallback keeps AT-SPI tree valid). |
| Oversized (`> 256 KiB`), deeply nested (`> 32`), or malformed KDL | External user Zellij config | Bounded checks in `tokenize` / `parse_node_list` | Return typed `KdlError` (no panics), log `tracing::warn!` with byte length/offset only | Typed `Display` error with byte offset or limit. |
| Invalid key chord or unknown Zellij mode | External user config | `KeyChord::parse_ourio` / `parse_zellij` / `ZellijMode::from_kdl_name` | Return `KeyParseError` / `KdlError::InvalidKeyChord { source }` / `KdlError::UnknownMode` | Typed `Display` error with underlying `KeyParseError` cause. |

**Trust boundaries:** Untrusted inputs enter via terminal pane titles/visible text (`WindowState`), assistive technology `ActionRequest` (`ActionData::Value`), and user Zellij KDL strings (`parse_zellij_keybinds`). All terminal text and AT-SPI string inputs pass through CSI/OSC/control/bidi sanitization and length capping; all KDL inputs pass through size/depth/syntax validation before resolution. Zero elevated privileges are required.

## 6. Logging

| Level | Event | Fields |
|---|---|---|
| `debug` | `built full accessibility tree update` | `window_id`, `node_count`, `focus_id` |
| `debug` | `emitted initial incremental accessibility snapshot` | `window_id`, `node_count`, `focus_id` |
| `debug` | `emitted incremental accessibility diff` | `window_id`, `changed_nodes`, `focus_id` |
| `debug` | `validated accessibility tree update` | `node_count`, `focus_id` |
| `warn` | `accessibility tree validation failed` | `error` (variant/IDs only), `node_count` |
| `debug` | `activated accessibility adapter with initial tree` / `deactivated accessibility adapter` | `window_id`, `node_count` |
| `debug` | `processed accessibility action request` | `action`, `target_id`, `dispatched` |
| `debug` | `parsed zellij keybinds` | `input_bytes`, `binding_count` |
| `warn` | KDL parse/limit errors | `input_bytes`, `max_bytes`, `max_depth`, or `offset` |
| `debug` | `completed keymap conflict detection` | `ourio_count`, `zellij_count`, `conflict_count` |

Privacy invariant: terminal visible text, window/tab/pane labels, history queries, and raw user KDL strings are never logged.

## 7. Performance traces

| Span / counter | Where | Multicore candidate? |
|---|---|---|
| Snapshot build & diff | `A11yTreeBuilder::build_incremental_update` | No (runs synchronously per window; bounded by `MAX_PANE_TEXT_CHARS`). |
| KDL parse & conflict scan | `parse_zellij_keybinds`, `detect_conflicts` | No (runs on config load/reload; input capped at 256 KiB). |

## 8. Study (wiki entries)

- Documented Rust 1.100 / Edition 2024 lint discipline (`#![forbid(unsafe_code)]`, `missing_docs`, `unused_dependencies`, zero `unwrap`/`expect`/`panic`/`indexing_slicing` in non-test code) and `accesskit 0.25` synchronous handler bridge pattern for future `frontends/rioterm` integration.

## 9. Finish

- [x] Tests green (`cargo fmt --check`, `cargo clippy --all-targets --all-features -- -D warnings`, `RUSTDOCFLAGS="-D warnings" cargo doc --no-deps`, `cargo test`, `cargo-machete`) on the workstation
- [ ] Flamegraph attached (not required: no GPU/render hot path; bounded synchronous library)
- [ ] Review PASS recorded (pending delta review)
- [x] Public items documented with runnable examples; plan doc updated
- [ ] `FEATURES.md` updated to Done (orchestrator step)
- [ ] Issue closed by the merge; stream archived (orchestrator step)
- [ ] Website sync (`Moins-Technologies-Inc/moinstech2026`, E520) on merge (orchestrator step)
