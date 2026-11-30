# OUR-M4-1 Spike & Wrapper Contract: Clean Hermes Agent Resurrection in Zellij

- **Issue:** `Moins-Technologies-Inc/Ourio#22` (`OUR-M4-1`, covers `OUR-015`)
- **Decision:** Confirmed Owner Decision `OD-6` (Option A)
- **Zellij Version Verified:** stock `zellij 0.46.1` on the workstation (isolated disposable session; zero live sessions or personal `$HERMES_HOME/state.db` touched)
- **Standalone Crate:** `ourio/ourio-hermes/` (Edition 2024, `rust-version = "1.100"`, `unsafe_code = "forbid"`, isolated `[workspace]`)

---

## 1. Executive Summary & Key Empirical Findings

Running a real kill-and-resurrect spike against stock `zellij 0.46.1` on the workstation confirmed the `OD-6` design and uncovered two concrete CLI/runtime details that must be reflected in `OUR-M4-2` and the upstream Hermes Agent proposal:

1. **Exact subcommand name is `set-resurrect-command`, not `set-resurrection-command`.**
   - `zellij action set-resurrection-command` fails with `error: unrecognized subcommand 'set-resurrection-command'` and suggests `set-resurrect-command`.
   - Exact verified signature in `zellij 0.46.1`:
     ```text
     zellij [--session <SESSION>] action set-resurrect-command \
       [--pane-id <PANE_ID>] [--cwd <CWD>] [-- <COMMAND>...]
     zellij [--session <SESSION>] action set-resurrect-command \
       [--pane-id <PANE_ID>] --clear
     ```
   - Arguments after `--` are accepted as an **argv vector** (no shell parsing required). `--pane-id` accepts `<digits>` or `terminal_<digits>` and defaults to `$ZELLIJ_PANE_ID`.

2. **Verified kill-and-resurrect behavior (`start_suspended true` + zero ANSI replay).**
   - With `session_serialization true` and `serialize_pane_viewport false`, calling `zellij action set-resurrect-command` persists the exact registered command and args into `session-layout.kdl` with `start_suspended true` and writes **zero** viewport dump files.
   - After `zellij kill-session <name>`, the session moves to `(EXITED - attach to resurrect)`.
   - On `zellij attach <name>`, **zero** stale/mangled ANSI alt-screen bytes are replayed; pressing `Enter` launches the registered `hermes` resume command cleanly into a fresh alt-screen with exact `argv` and `cwd`.

---

## 2. Disposable Zellij `0.46.1` Spike Evidence

All spike runs executed on the workstation inside an isolated scratch directory with private `ZELLIJ_SOCKET_DIR`, `XDG_CONFIG_HOME`, `XDG_CACHE_HOME`, `XDG_DATA_HOME`, and `HERMES_HOME`. A synthetic `fake-hermes` script entered alt-screen (`\x1b[?1049h`), drew a colored TUI frame containing a sentinel marker (`ALT-SCREEN-FRAME-MARKER-0461`), wrote a synthetic per-pane breadcrumb to `$HERMES_HOME/terminal-sessions/zellij_pane_id-<pane_id>` (matching real Hermes Agent `hermes_cli/terminal_breadcrumbs.py`, which writes extensionless files — no `.json` suffix — and currently prioritizes `tty-dev-pts-<N>` over `zellij_pane_id-<id>` in interactive PTYs), and recorded its `argv`, `cwd`, and `ZELLIJ_PANE_ID` to a JSONL log.

### Comparison Matrix

| Case | Zellij Config | `set-resurrect-command` | Serialized `session-layout.kdl` Pane Command | Viewport Dump Files | Resurrected Invocation (`argv` after `attach` + `Enter`) | Stale ANSI Replay |
|---|---|---|---|---|---|---|
| **A1 (Exact Resume)** | `session_serialization true`, `serialize_pane_viewport false` | `fake-hermes --resume ses_spike_001 --in <wd>` | `command=".../fake-hermes"` `args "--resume" "ses_spike_001" "--in" "<wd>"` `start_suspended true` | `0` | `[".../fake-hermes", "--resume", "ses_spike_001", "--in", "<wd>"]` | None (`0` marker bytes) |
| **A2 (Continue Fallback)** | `session_serialization true`, `serialize_pane_viewport false` | `fake-hermes -c --in <wd>` | `command=".../fake-hermes"` `args "-c" "--in" "<wd>"` `start_suspended true` | `0` | `[".../fake-hermes", "-c", "--in", "<wd>"]` | None (`0` marker bytes) |
| **B (Control: Shell / Layout without registration)** | `session_serialization true`, `serialize_pane_viewport true` | None (auto-discovery) | `command="python3"` `args ".../fake-hermes" "--initial"` `start_suspended true` | `0` (command pane) | `[".../fake-hermes", "--initial"]` (loses session ID, starts fresh session) | None in alt-screen command pane, but primary-screen shell panes serialize raw viewport buffers when `true` |

### Why Both Controls Are Required (`OD-6`)

1. **Without `set-resurrect-command`:** Zellij's process-tree discovery captures the interpreter/initial invocation (`python3 .../fake-hermes --initial`) rather than a resume command, so resurrection starts a brand-new conversation instead of resuming the pane's Hermes session.
2. **Without `serialize_pane_viewport false`:** Any pane that drops to a shell or renders full-screen TUI output on the primary buffer has its raw ANSI cells serialized and replayed on attach, corrupting the freshly launched alt-screen TUI. Setting `serialize_pane_viewport false` guarantees clean alt-screen relaunch from Hermes's SQLite session store.
3. **Socket path length note:** Zellij enforces Unix domain socket `sun_path` <= 107 bytes (`<ZELLIJ_SOCKET_DIR>/contract_version_1/<session_hash>`). Test harnesses and wrappers must keep `ZELLIJ_SOCKET_DIR` short (under ~60 bytes).

---

## 3. Frozen `OUR-M4-2` Wrapper & Integration Contract

Implemented and unit/integration tested in standalone crate `ourio/ourio-hermes/`:

### 3.1 Public Types & Invariants

- **`SessionId`**: Strict ASCII `[A-Za-z0-9._-]`, 1..=128 bytes, no leading `-` or `.` (prevents flag injection and path traversal).
- **`ResumeMode`**:
  - `ResumeMode::Continue` -> `["hermes", "-c", "--in", "<cwd>"]`
  - `ResumeMode::ResumeSession(SessionId)` -> `["hermes", "--resume", "<session_id>", "--in", "<cwd>"]`
- **`ResumeCommand`**:
  - Validates `binary` (bare executable name without `/`/whitespace or absolute UTF-8 path without `.`/`..` or trailing `/`) and `cwd` (absolute UTF-8 path, no `..`), rejecting ASCII control characters (`\0`, `\n`, `\r`) and shell metacharacters `` ` $ ; | & < > ( ) \ ' " ``.
  - Exposes `argv(&self) -> Vec<String>` (primary shell-free path) and `to_shell_command(&self) -> String` (POSIX single-quoted rendering for shell wrappers/docs).
- **`ZellijResurrectionRegistrar`**:
  - Argv-only `Command::new(&zellij_binary)` invocation (zero shell) with validated `zellij_binary` and single-token `OsString` flags:
    `[--session=<name>] action set-resurrect-command [--pane-id=<id>] --cwd=<cwd> -- <argv...>`
  - `clear()` invokes `action set-resurrect-command [--pane-id=<id>] --clear`.
  - Enforces saturating monotonic timeout (`started.elapsed() >= timeout`, safe for `Duration::MAX`/`Duration::ZERO`), RAII child kill+reap on drop/unwind, and concurrent stderr draining capped at 4 KiB (draining excess bytes to sink to prevent pipe deadlock).
- **`BreadcrumbResolver`**:
  - Read-only lookup under `$HERMES_HOME/terminal-sessions/zellij_pane_id-<pane_id>` (matching real Hermes Agent `hermes_cli/terminal_breadcrumbs.py`, without a `.json` suffix).
  - Requires an absolute `$HERMES_HOME` without `.` or `..`, strips trailing slashes before `symlink_metadata`, walks every cumulative ancestor component refusing symlinks, opens `$HERMES_HOME` and `terminal-sessions` with `O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC`, opens the target file with `O_NOFOLLOW | O_CLOEXEC`, checks regular-file metadata, and re-verifies the ancestor chain post-open.
  - Refuses non-regular files (directories, FIFOs, sockets), files exceeding 16 KiB (`MAX_BREADCRUMB_BYTES`), and breadcrumbs older than 30 days (`DEFAULT_MAX_BREADCRUMB_AGE`, injectable `now: SystemTime`) on **both** filesystem `mtime` and the JSON `"ts"` epoch float field.
  - Never opens or reads `$HERMES_HOME/state.db`.
- **`SessionSerializationPolicy`**:
  - `SessionSerializationPolicy::for_alt_screen_agents()` emits:
    ```kdl
    session_serialization true
    serialize_pane_viewport false
    ```
    and equivalent CLI flags `--session-serialization true --serialize-pane-viewport false` (plus optional `serialization_interval <secs>` >= 1).

### 3.2 Wrapper Resolution Flow for `OUR-M4-2`

When Ourio launches or attaches a Hermes Agent pane inside Zellij (`ZELLIJ_PANE_ID` set):

1. Ensure the Zellij session runs with `SessionSerializationPolicy::for_alt_screen_agents()`.
2. Attempt `BreadcrumbResolver::new(hermes_home).resolve_for_pane(pane_id, SystemTime::now())`:
   - If a fresh, valid breadcrumb is found, construct `ResumeCommand::hermes(ResumeMode::ResumeSession(bc.session_id), cwd)`.
   - Otherwise (missing breadcrumb, or first launch before Hermes writes one), fall back to `ResumeCommand::hermes(ResumeMode::Continue, cwd)` (`hermes -c --in <cwd>`).
3. Call `ZellijResurrectionRegistrar::new("zellij").with_pane_id(pane_id)?.register(&cmd)` so Zellij immediately persists the clean resume command.
4. On clean Hermes exit (when the user explicitly exits Hermes rather than a crash/kill), optionally call `registrar.clear()` so a resurrected plain shell does not unexpectedly relaunch Hermes.

---

## 4. Upstream Hermes Agent Enhancement Proposal

While the Ourio wrapper ships immediately with `hermes -c --in <cwd>` (or breadcrumb-resolved `--resume`), the cleanest long-term architecture is native registration inside Hermes Agent itself whenever `ZELLIJ_PANE_ID` is present in the environment.

### Proposed Upstream Behavior

1. **Detection:** On session creation or session switch (e.g. `/new`, `/resume`), check whether `ZELLIJ_PANE_ID` (and `ZELLIJ`) are set in `os.environ`.
2. **Registration (best-effort, non-blocking, argv-only):**
   - Validate `session_id` (`[A-Za-z0-9._-]`, non-empty, <= 128 chars) and `cwd` (absolute, no control chars).
   - Invoke directly without a shell (`subprocess.run(..., shell=False, timeout=2.0)`):
     ```text
     zellij action set-resurrect-command --cwd <cwd> -- hermes --resume <session_id> --in <cwd>
     ```
   - Zellij automatically targets `$ZELLIJ_PANE_ID` when `--pane-id` is omitted.
   - Ignore `FileNotFoundError` or non-zero exit with a debug log (e.g. older Zellij < 0.46 without `set-resurrect-command`).
3. **Graceful Exit Cleanup:**
   - When the user exits Hermes cleanly (`/quit`, `Ctrl-D`), run `zellij action set-resurrect-command --clear` (best-effort, 1s timeout) so the pane reverts to its normal shell on future resurrection.
   - When Hermes is killed by a Zellij server crash, SIGKILL, or system reboot, the cleanup handler does not run—leaving the exact `hermes --resume <session_id> --in <cwd>` registered in Zellij's serialized layout for instant recovery.
4. **Coexistence with Breadcrumbs & Multiplexer-Env Priority:**
   - In `hermes_cli/terminal_breadcrumbs.py`, interactive PTYs currently key breadcrumbs by `tty-dev-pts-<N>` (no `.json` suffix) ahead of multiplexer env keys like `zellij_pane_id-<id>`. Because PTY minor numbers change after Zellij kill-and-resurrect while `ZELLIJ_PANE_ID` is preserved, upstream Hermes should prioritize multiplexer-env keys (`ZELLIJ_PANE_ID` -> `zellij_pane_id-<id>`) over ephemeral `tty-dev-pts-<N>` when running inside Zellij.
   - Alongside multiplexer-env breadcrumb priority, native `set-resurrect-command` upgrades Zellij resurrection from best-effort `-c` to exact `--resume <session_id>` with zero race window on `/new` or `/resume`.
