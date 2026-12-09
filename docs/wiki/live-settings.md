# Live settings (`OUR-037`)

Status: Slice A (watched file, live reload, start-up precedence), Slice B (the `ourio settings` CLI and safe `rustix` write path), and Slice C (the in-terminal Sugarloaf live settings panel) are implemented.

Decisions: `E598`–`E603`, `E615`, `E616`, `E637`–`E650`, `OD-B1`–`OD-B3`, `OD-C1`–`OD-C2` (summarised in [../ourio/DECISIONS.md](../ourio/DECISIONS.md), section 3).

## The file

- Location: `$XDG_CONFIG_HOME/ourio/settings.toml` (or `$HOME/.config/ourio/settings.toml`).
- Format: strict TOML under `[terminal.ourio.<section>]`. Every key is optional; an unknown key or a value of the wrong type rejects the whole file. `terminal`, `terminal.ourio` and every section must be a table: an array in their place (`terminal = [...]`, `ui = ["right", 500]`, `[[terminal.ourio.ui]]`) is a parse error, so a key can only be set by naming it.
- Size limit: 256 KiB. A larger file is rejected without being parsed.
- Ourio never touches Rio, Zellij, Atuin or shell configuration. Reading `settings.toml` is lock-free; writing through `ourio settings set|unset` uses a comment-preserving atomic write under a writer-only advisory lock.

Example:

```toml
[terminal.ourio.ui]
sidebar_position = "right"   # left | right | hidden
sidebar_width_px = 320       # 120..=640, default 220
overview_grid = true
```

The default expanded sidebar width is 220 px, the width Ourio used before this file existed, so nothing changes for a user who does not set it.

## The `ourio settings` CLI (Linux)

`ourio settings` runs and exits before Rio config loading, logger initialization, winit, GPU, or PTY creation, so it works in headless shells and scripts with no display server.

| Subcommand | Purpose |
|---|---|
| `ourio settings` / `ourio settings tui` | Launch the interactive responsive 2-pane terminal settings TUI when stdin and stdout are TTYs (exits `2` without touching terminal state when non-interactive). |
| `ourio settings get <key> [--json]` | Print the resolved effective value (redacting sensitive values and personal home paths). |
| `ourio settings set <key> <value> [--confirm-elevated] [--dry-run] [--json]` | Update `<key>` in `settings.toml` while preserving comments, blank lines, and ordering. |
| `ourio settings unset <key> [--confirm-elevated] [--dry-run] [--json]` | Remove `<key>` from `settings.toml` so lower layers or built-in defaults apply. |
| `ourio settings explain <key> [--json]` | Show winning layer, default, effective value, override chain, scope, and security impact. |
| `ourio settings validate [--file <path>] [--json]` | Validate `$XDG_CONFIG_HOME/ourio/settings.toml` or an explicit `--file` (opened with `O_NOFOLLOW` and the 256 KiB cap). |
| `ourio settings list [--section <name>] [--json]` | List all 52 keys (or one of `stack`, `ui`, `zellij`, `atuin`, `automation`, `ourowarden`, `recording`, `links`) with effective values and metadata. |

### Value syntax (`OD-B1`)

- Booleans: `true` or `false`.
- Integers: decimal integer within the schema range (for example `120..=640` for `ui.sidebar_width_px`).
- Enums: one of the schema variants (for example `left`, `right`, `hidden`).
- `OptionalString` (`stack.shell`, `atuin.sync_address`): `set` requires a non-empty string; `unset` is the sole way to clear to `None` (no `"none"` sentinel).
- `StringList` (`ui.enabled_widgets`): comma-separated tokens (`"clock,git"`); `""` sets `[]`.

### Elevation gate, credential refusal, and exit codes

- **Exit `0`:** success.
- **Exit `1`:** I/O, lock, symlink (`UnsafePath`), foreign owner or writable directory (`OwnerOrMode`), size limit (`TooLarge`), or invalid UTF-8 error.
- **Exit `2`:** CLI usage error (including combining `--plain` with `settings`), unknown key/section, invalid value, parse or validation error, forbidden credential key, or missing `--confirm-elevated`.
- **`--confirm-elevated` (`OD-S5 A`):** Required on both `set` and `unset` whenever a change moves any of the 12 `Elevated` keys off its safe default or introduces a new `SecurityNotice` (including `terminal.ourio.atuin.update_check = true`). Resetting back to a safe default requires no confirmation. Security notices are printed to stderr.
- **Credentials (`E615`):** `terminal.ourio.atuin.sync_token` is always refused (`atuin_sync_token_file_forbidden`, exit `2`) leaving `settings.toml` byte-identical. Use Secret Service or Bitwarden.
- **Rio launch compatibility:** `ourio -e settings`, `ourio -e sh -c settings`, and `ourio --working-dir /tmp` continue to launch Rio normally; `ourio --plain settings` exits with status `2`.

## Start-up precedence

Highest first:

1. `-e <command>` or Rio's `shell.program`: the Ourio stack is bypassed. `settings.toml` is not opened, no settings are held and nothing is watched. Only the mode in `stack.toml` is consulted, as before `OUR-037`: `mode = "plain"` there selects the plain plan (which labels the shell environment as plain) instead of the bare bypass.
2. `--plain`: always honoured; neither settings file is read.
3. `terminal.ourio.stack.mode` in `settings.toml`.
4. `stack.mode` in `stack.toml` (used only when `settings.toml` does not set the mode; `stack.toml` is never rewritten or deleted).
5. Built-in default (`"default"`).

`terminal.ourio.stack.plain_escape_hatch = false` has no effect: `--plain` recovery cannot be disabled. The value is accepted with the warning `stack_plain_escape_hatch_ignored`.

## What happens to a bad file

| Situation | At start-up | While running |
|---|---|---|
| `settings.toml` missing | Defaults (and `stack.toml` for the mode); no message, at start-up or later, for a user who never had the file | When a file that had been read is deleted: live keys return to defaults at once; notice "Ourio settings file removed; using defaults." while it stays absent; the directory stays watched |
| Symlink, FIFO, socket or directory in place of `settings.toml` or `stack.toml`, or a symlinked `$XDG_CONFIG_HOME/ourio` | Fails closed: plain shell (`PlainFallback`), the Zellij/Atuin stack is not started; the log has the code `settings_path_unsafe` | Previous settings stay; notice "Refusing symlinked or non-regular Ourio settings path." |
| The config directory, `settings.toml` or `stack.toml` is owned by another user than the one Ourio runs as, or the config directory is writable by its group or by everyone (for example mode `0770` or `0707`) | Fails closed in the same way; the log has the code `settings_path_owner_or_mode` | Previous settings stay; notice "Refusing Ourio settings path: wrong owner, or directory writable by others." |
| `settings.toml` or `stack.toml` is writable by its group or by everyone (for example mode `0664`), inside an acceptable directory | Accepted and applied; one warning in the log (code `settings_file_writable_by_others`, the file name, no path); a notice that names the file when nothing else is shown ("Ourio settings.toml is writable by other users.", "Ourio stack.toml is writable by other users.", or "Ourio settings.toml and stack.toml are writable by other users.") | Same. A mode or owner change on `settings.toml`, on `stack.toml` or on the config directory itself is a change like a save: it triggers a reload after the debounce, so the notice or a refusal appears and goes without waiting for the next save |
| Malformed TOML, unknown key, value out of range (also an integer too large or negative for the setting: it is reported with the setting key and its out-of-range code), invalid UTF-8, or larger than 256 KiB | The file is refused whole: defaults apply, `stack.toml` still decides the mode, the stack starts, a notice names the error code (and, for a validation error, the setting key) | Previous settings stay; the notice names the error code (and the setting key for a validation error) and the rejection ends at the next valid save |
| File contains `terminal.ourio.atuin.sync_token` (table, dotted key or inline table, any value, including `{ clear = true }`), or a file that fails to parse names a key `sync_token` anywhere (also inside arrays) | Refused whole as above, code `atuin_sync_token_file_forbidden` | Previous settings stay, same code |
| A valid file has an elevated key off its safe default (for example `zellij.osc52_read = true`, `atuin.secrets_filter = false`) | Applied; notice "Ourio settings: N elevated key(s) off safe defaults (names in the log).", where N is the number of such keys now; the log has one warning with the names of the keys this load moved | Same. The count stays in the line for as long as N is above zero, whatever else is saved or goes wrong, and goes when the keys are back at their defaults; the log warns only for keys a save newly moved |

Credentials do not belong in `settings.toml`; use Secret Service or Bitwarden.

## The notice line

One line at the bottom of the window says everything that is currently true about the settings file. It is derived from the current state on every load and reload, so a part of it goes when it stops being true and a reload that changes nothing leaves it as it is.

Conditions:

- **Watch**: live reload is not running, either because the directory watch could not start or because the config directory was removed or moved. This never stops being true for the process: restart Ourio to get live reload back.
- **Rejection**: the last load or reload refused the file. It ends at the next successful load.
- **File removed**: a `settings.toml` that had been read was deleted and is still absent.
- **Elevated keys**: N keys with an elevated security impact are off their safe defaults. N is counted on the settings held in memory, so a key that only takes effect in the next session counts as soon as it is stored.
- **Writable by others**: `settings.toml` or `stack.toml` was writable by its group or by everyone at the last successful load.

The line starts with the first condition that applies, in the order watch, rejection, file removed, elevated keys, writable by others. The last one is only ever the start of the line: it is never appended to another. When it starts with the watch and a rejection also stands, the rejection follows in short form. Whenever N is above zero and the line does not start with the elevated keys, the count is appended.

| Line starts with | Text |
|---|---|
| Watch could not start | `Live settings reload unavailable (directory watch failed)` or `Live settings reload unavailable (watcher limit reached)` |
| Config directory removed | `Live settings reload stopped (config directory removed)` |
| Rejection, while no file has loaded since start-up | `Ourio settings file rejected: <key> <code> (using defaults)` |
| Rejection, after a file has loaded | `Ourio settings reload rejected: <key> <code> (kept previous settings)` |
| Rejection of a symlinked or non-regular path (code `settings_path_unsafe`) | `Refusing symlinked or non-regular Ourio settings path` |
| Rejection for a foreign owner or a directory writable by others (code `settings_path_owner_or_mode`) | `Refusing Ourio settings path: wrong owner, or directory writable by others` |
| File removed | `Ourio settings file removed; using defaults` |
| Elevated keys | `Ourio settings: N elevated key(s) off safe defaults (names in the log)` |
| Writable by others | `Ourio settings.toml is writable by other users`, `Ourio stack.toml is writable by other users`, or `Ourio settings.toml and stack.toml are writable by other users` |

Appended parts: `; last file rejected: <key> <code>` (only after a watch text) and `; N elevated key(s) off safe defaults`. `<key>` is present for a validation error only. Example: `Live settings reload stopped (config directory removed); last file rejected: settings_parse; 1 elevated key(s) off safe defaults.`

"(using defaults)" is said exactly while no file has loaded successfully since start-up (the file was refused or absent at start-up, and no later load has found and accepted one), whatever error a reload fails with; after the first file that loads, a rejection says "(kept previous settings)".

When the config directory is removed or moved while Ourio runs, the live keys return to their defaults at once, as they do when the file is deleted, the watch stops, and the line says so. The elevated count is then zero, because the defaults are in force. Nothing is read after that: later saves, also in a re-created directory, are ignored until Ourio is restarted.

Any key press while the line is shown dismisses it. The key is handled and delivered to the terminal as usual. Dismissal hides the line as it reads at that moment and changes nothing else: the conditions stay, and nothing is logged. The line is shown again when its text changes (a new condition, a changed count, a different rejection), on any refused save (even with the same error code and text), or when a reload newly moves an elevated key off its safe default (even if the count and text are unchanged); a redraw or a reload that changes neither the text nor the elevated keys keeps it hidden. Dismissal is per process and is not remembered across a restart.

The line is at most 200 characters. Only the short rejection after a watch text can be cut (with `…`); the start of the line and the elevated count are kept. In a window too narrow for the line, the text before the elevated count is cut the same way.

Notices carry an error code and, for a validation error, the name of the setting key. Log lines carry an error code, key names for elevated keys, and counts. Neither ever carries a setting value, a file path or a line of the file.

## Known limits

- Under a tight write loop on `settings.toml` the event loop is woken for each signal (measured upper bound about 32,000 per second against a stand-in loop), while reloads stay below 4 per second and the queue holds at most one signal.
- On windows narrower than about 340 px the notice line can run past its box.
- The notice line never expires by itself; a key press dismisses it.
- A config directory that is writable by its group or by everyone is refused, also when neither `settings.toml` nor `stack.toml` exists in it. The previous release silently reset such a directory to mode `0700` at every start; this one does not. The result is the plain shell at every start, with the cause only in the log (code `settings_path_owner_or_mode`; nothing is shown in the window, because the plain shell has no notice line), until the user runs `chmod go-w` on the directory. A directory created under a umask of `002` has mode `0775` and is in this case; the directory Ourio creates itself has mode `0700`.
- The refusal text does not say which of the two is the cause, a foreign owner or a writable directory; both have the code `settings_path_owner_or_mode`.
- Live apply and the banner were not yet exercised in a running window by an automated test.

## What applies live

Saving `settings.toml` or `stack.toml` (in place or by an atomic rename), or changing the mode or owner of either file or of the config directory, is picked up by a directory watch in every running Ourio process and applied to all its windows after a 250 ms debounce. However many file events a burst of saves produces, at most one reload signal waits for the event loop and one debounce timer is scheduled: a save made while the timer is pending is read by that timer's reload, and a save made during or after a reload schedules a new one, so no save is lost. A notification that the kernel dropped file events is treated as a change. When the watch starts, one reload runs for an edit made since the start-up load. Nothing is watched and no thread is started in `--plain`, with an explicit shell, or after a plain fallback.

| Keys (`terminal.ourio.*`) | Effect of a save |
|---|---|
| `ui.sidebar_position`, `ui.sidebar_width_px`, `ui.overview_grid` | Visible at once. `hidden` closes the sidebar and disables `Ctrl+Shift+B`; `overview_grid = false` closes the overview and disables its shortcut. Changing a value never opens the sidebar or the overview. |
| `ui.animations`, `ui.reduced_motion`, `links.*` | Applied to the host runtime at once. The matching terminal features are wired by `OUR-032` and `OUR-031`. |
| `atuin.secrets_filter` | Stored only (scope `next-session`): a save does not change the running filter. It will be wired together with a confirmation path. While it is off its safe default it is counted in the elevated notice and named in the log. |
| Every other key marked "Live" in the schema | Stored in memory at once; its feature reads it when that feature is wired. |
| Keys marked "next window" or "next session" (for example `stack.mode`, `zellij.*` launch options) | Stored; take effect in a new window or after a restart. A warning in the log counts them. |

`ourio_settings_adapter::schema()` lists the scope of each of the 52 keys (`apply_scope`: `live`, `next-window`, `next-session`).

## Trust boundary

`settings.toml` and `stack.toml` are untrusted input. Both reads and writes anchor every file operation to an open directory descriptor via `rustix::fs::openat` (zero `unsafe`, zero `/proc` mount dependency):

- **Reads (`fs_guard.rs`):** The directory is opened with `O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC`, the file is opened through that directory descriptor with `O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC`, and every check (regular file, owner against `rustix::process::geteuid()`, directory mode `mode & 0o022 == 0`, size cap) is taken on `fstat` of the open descriptors. A trailing `/` or `/.` on the directory path is removed before the open. The read never asks for more than 256 KiB + 1 byte. Readers take no lock. Symlinked ancestors above `$XDG_CONFIG_HOME/ourio` (for example a symlinked `~/.config`) remain accepted (`E639`).
- **Writes (`fs_write.rs`, `store_write.rs`):** On first write, `$XDG_CONFIG_HOME/ourio` is auto-created with mode `0700` (`OD-B2`, symlink-guarded on the final component; existing foreign-owned or group/world-writable directories are refused with `settings_path_owner_or_mode`). Writers acquire an exclusive advisory lock (`std::fs::File::lock`) on `.settings.toml.lock` (`0600`, `O_NOFOLLOW`), mutate `settings.toml` in place with `toml_edit::DocumentMut`, write a unique `0600` temp file (`O_CREAT | O_EXCL | O_NOFOLLOW`) guarded by `std::mem::DropGuard` for unlink-on-error, `sync_all()` the temp file, `rustix::fs::renameat` over `settings.toml`, and `fsync` the parent directory.

## The in-terminal live settings panel (Slice C)

When the Ourio stack is active (not `--plain` or `PlainFallback`), press `Ctrl+Shift+,` (matched on both logical `,` / `<` and physical `KeyCode::Comma`) to open or close the Sugarloaf modal settings overlay (`OD-C2` / `E650`). In `--plain`, `Ctrl+Shift+,` is ignored by Ourio and keeps Rio's original behaviour.

### Keyboard-first workflow (`OD-C1` / `E649`)

While the panel is open, keyboard input is routed into the panel, mouse clicks and wheel events are swallowed so nothing leaks to the terminal PTY, and IME commits route into the active text input (`FilterInput` or `InlineValueEdit`).

| Mode / Shortcut | Effect |
|---|---|
| `Ctrl+Shift+,` | Open or close the settings panel. |
| `Tab` / `Shift+Tab` | Switch between the 8 sections (`Stack`, `UI`, `Zellij`, `Atuin`, `Automation`, `OuroWarden`, `Recording`, `Links`). |
| `Up`/`Down` or `k`/`j` | Move selection through the visible settings (`PageUp`/`PageDown`/`Home`/`End` jump). |
| `/` | Enter `FilterInput` mode to filter all 52 keys by key path, description, or section; `Enter`/`Esc` returns to `Browse`. |
| `Enter` / `Space` | Toggle booleans, cycle enum variants, or open `InlineValueEdit` for integer/string/list keys. |
| `r` / `Backspace` | Stage `unset` (reset to lower layer or built-in default) for the selected key. |
| `Ctrl+S` | Validate and commit staged edits atomically via `SettingsStore::apply_batch`. |
| `o` | Close the Ourio panel first and open Rio's `$XDG_CONFIG_HOME/rio/config.toml` in `$EDITOR`. |
| `Esc` | Cancel inline edit / confirmation prompt, or close the panel and discard unsaved drafts. |

### Confirmation, credentials, and external reloads

- **Elevated confirmation (`OD-S5 A`):** Pressing `Ctrl+S` when any staged edit moves an `Elevated` key off its safe default or introduces a new `SecurityNotice` (including `atuin.update_check = true`) opens the `ConfirmElevated` modal (`y`/`Enter` confirms and writes; `n`/`Esc` cancels without losing staged edits).
- **Read-only credentials (`E615`):** `terminal.ourio.atuin.sync_token` is displayed as `<redacted>` with a `[RO]` badge and cannot be edited or written from the panel (or exposed in AccessKit accessibility nodes).
- **External `settings.toml` reload while open (`OD-C1`):** If `settings.toml` reloads externally while the panel is clean (no staged edits), displayed values refresh silently. If staged edits exist, local drafts are preserved and a non-blocking banner (`External settings.toml change detected; staged edits preserved`) is shown.
- **Commit errors:** Validation, symlink (`UnsafePath`), or permission (`OwnerOrMode`) errors display a redacted message inside the panel without discarding staged edits.

### Setting explanations detail card and interactive TUI (`#116`)

- **Overlay detail card (`Ctrl+Shift+,`):** A dedicated bottom detail card above the status banner displays the selected key's full name, plain-language apply scope (`Applies immediately to running windows`, `Applies to newly opened windows`, or `Applies on next Ourio session`), word-wrapped plain-English description, default value, allowed values/range, and amber security/read-only notes without overlapping the scrollable row list.
- **Interactive terminal TUI (`ourio settings` / `ourio settings tui`):** Uses `ratatui` + `crossterm` backed by the same `SettingsPanelState` and atomic `SettingsStore::apply_batch` write path so saved changes apply live in running Ourio windows immediately. Terminals `>= 90` columns wide show a side-by-side 2-pane layout (section tabs, `/` filter, and settings list on the left; Setting Details and Staged Changes on the right); narrower terminals (such as `80x24`) stack vertically automatically. Raw mode and alternate screen are always restored on exit, error, or panic; non-TTY invocations exit `2` without touching terminal state.

## Where the code is

- `ourio/ourio-settings-adapter/src/store.rs`, `fs_guard.rs`, `fs_write.rs`, `value_parse.rs`, `store_write.rs`: guarded `rustix` read/write, layering, typed value parsing, comment-preserving atomic writes, in-memory batch preview, and reload outcome.
- `ourio/ourio-host/src/settings_apply.rs`, `settings_panel.rs`, `settings_panel_types.rs`: live application to the host runtime, renderer-agnostic settings panel state machine, and `PanelSettingDetail` metadata.
- `ourio/ourio-a11y-keymap/src/a11y/settings.rs`: AccessKit `SettingsDialog`, `SettingsSectionTab`, `SettingsFilterInput`, and `SettingsItem` nodes with sensitive redaction.
- `frontends/rioterm/src/ourio/settings_cli.rs`, `settings_tui.rs`, `settings_tui_render.rs`, `startup.rs`, `watcher.rs`, `settings_live.rs`, `settings_notice.rs`, `panel_input.rs`, `render_settings.rs`: headless `ourio settings` CLI, interactive 2-pane `ratatui` TUI, start-up precedence, directory watch, reload pipeline, notice line, and Sugarloaf settings panel.
