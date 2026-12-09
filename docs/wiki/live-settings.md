# Live settings (`OUR-037`)

Status: Slice A (watched file, live reload, start-up precedence) is implemented and in review. Slice B (the `ourio settings` command) and Slice C (the in-terminal panel) are not built yet; nothing in Ourio writes the settings file today.

Decisions: `E598`–`E603`, `E615`, `E616` (summarised in [../ourio/DECISIONS.md](../ourio/DECISIONS.md), section 3).

## The file

- Location: `$XDG_CONFIG_HOME/ourio/settings.toml` (or `$HOME/.config/ourio/settings.toml`).
- Format: strict TOML under `[terminal.ourio.<section>]`. Every key is optional; an unknown key or a value of the wrong type rejects the whole file. `terminal`, `terminal.ourio` and every section must be a table: an array in their place (`terminal = [...]`, `ui = ["right", 500]`, `[[terminal.ourio.ui]]`) is a parse error, so a key can only be set by naming it.
- Size limit: 256 KiB. A larger file is rejected without being parsed.
- Ourio only reads this file. It never creates, rewrites or deletes it, and it never touches Rio, Zellij, Atuin or shell configuration.

Example:

```toml
[terminal.ourio.ui]
sidebar_position = "right"   # left | right | hidden
sidebar_width_px = 320       # 120..=640, default 220
overview_grid = true
```

The default expanded sidebar width is 220 px, the width Ourio used before this file existed, so nothing changes for a user who does not set it.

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
| `/proc` is not mounted | The file cannot be opened safely: refused with code `settings_io` (defaults, stack active) | Previous settings stay, code `settings_io` |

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
- The user Ourio runs as is taken from the owner of `/proc/self`. For a process the kernel marks as not dumpable (a setuid, setgid or file-capability binary) that owner is root, so the user's own directory is always refused (plain shell at every start).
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

`settings.toml` and `stack.toml` are untrusted input. The directory is opened with `O_NOFOLLOW | O_DIRECTORY`, the file is opened through that directory handle with `O_NOFOLLOW | O_NONBLOCK`, and every check (regular file, size) is made on the open handle, so replacing the directory or the file with a symlink between two steps cannot redirect the read. A trailing `/` or `/.` on the directory path is removed before the open, so it cannot make the kernel follow a symlinked directory. The read never asks for more than the size limit plus one byte, even if the file grows after the size check. The file is opened through `/proc/self/fd/<directory handle>`; without `/proc` the read fails (`settings_io`) rather than falling back to opening by path. Readers take no lock. Values are never executed or passed to a shell. The directory and each file must be owned by the user Ourio runs as, and the directory must not be writable by its group or by everyone; both are checked on the open handles (never by path), and the user is read from the owner of `/proc/self`. Symlinked directories above the Ourio directory (for example a symlinked `~/.config`) are accepted: only the Ourio directory itself and the two files are checked. The read path keeps the `/proc` open in this slice; the write path of the next slice moves to `rustix`.

## Where the code is

- `ourio/ourio-settings-adapter/src/store.rs`, `fs_guard.rs`: guarded read, layering, reload outcome. Only `SettingsStore` and `parse_patch_toml` (and `preview_toml`, which uses it) refuse positional arrays. `parse_settings_toml` and `validate_toml` parse the full settings model and still accept an array in place of a section table: they must not be given the content of a settings file. The `ourio settings` command (Slice B) reads files through `SettingsStore` and edits through patches.
- `ourio/ourio-host/src/settings_apply.rs`: live application to the host runtime.
- `frontends/rioterm/src/ourio/startup.rs`, `watcher.rs`, `settings_live.rs`, `settings_notice.rs`: start-up precedence, directory watch, reload pipeline, and the notice line (built in one function, `NoticeState::text`).
