# Session restore helper (`ourio-hermes`)

**Feature:** `OUR-041`, Slice 1. **Tracking:** `Moins-Technologies-Inc/Ourio#130`.
**Crates:** `ourio/ourio-hermes` (library: breadcrumb resolution by tty and profile) and `ourio/ourio-hermes-cli` (binary `ourio-hermes`). Both are outside the root workspace and have their own lock file.

Zellij keeps the state of a session. The helper keeps one fact in it current: which Hermes Agent session a pane was running, so that the pane comes back into that session after a shutdown. This page describes the helper only. The shell hooks that start it, their delivery, the picker and the launch plan are later slices of `OUR-041` and are not part of the code yet.

## Commands

```text
ourio-hermes watch --shell-pid <pid> [--seed-session <id> --seed-cwd <dir> --seed-profile <name>]
ourio-hermes resume --session <id> --cwd <dir> --profile <name>
ourio-hermes resume --shell-only --cwd <dir> [--notice]
ourio-hermes run-resume --session <id> --cwd <dir> --profile <name>
ourio-hermes start-held --session <name>
```

Every other program (`zellij`, `hermes`, the shell) is started by an argument list. No shell command string is built anywhere.

### `watch`

One watcher per pane, started detached by the hook of the pane's first interactive shell. It ends with status 0 when that shell ends (pid and start time are both checked).

1. It records the identity (inode and modification time) of this terminal's breadcrumb in the Hermes home root and in every profile, before anything else. Then it registers its seed (a restored pane) or, unseeded in a helper-rooted pane, the `--shell-only` form, and saves the session once.
2. Once a second it reads the shell's line in `/proc/<pid>/stat` (parsed from the last `)`) and one `lstat` per Hermes home. It never reads a process name or a command line.
3. Foreground start: the terminal's foreground group is not the shell's. From then on a breadcrumb whose identity differs from the last record taken while the shell was idle is read and registered as `<helper> resume --session <id> --cwd <dir> --profile <name>`, followed by `save-session`. No clock is compared, so a breadcrumb left on a reused pts number is never registered.
4. Foreground end: the terminal is back with the shell and none of the groups seen has a member left (a suspended job keeps its members). Membership is read once, at that moment.
5. After the grace period, if the shell is alive and still has the parent it started under (the Zellij server), the quit was deliberate. A plain pane has its registration cleared. A helper-rooted pane gets `<helper> resume --shell-only --cwd <dir>` instead, and only if a breadcrumb was accepted in that job. A new foreground start cancels the wait.

The watcher installs no signal handler. SIGTERM and SIGHUP end it at once and nothing is cleared. It writes nothing to its standard streams.

### `resume`

What Zellij starts in a restored pane. It always ends in a shell and never closes the pane.

- Normal case: it changes to `<dir>`, exports `OURIO_HERMES_RESUME_SESSION`, `OURIO_HERMES_RESUME_CWD`, `OURIO_HERMES_RESUME_PROFILE`, `OURIO_HERMES_RESUME_PID` (its own pid, which is the shell's pid after the next step) and `OURIO_HERMES_PANE_ROOT=<session name>:<pane id>`, and replaces itself with `bash`, or with `fish -C __ourio_hermes_resume`.
- The shell is the absolute path in `SHELL`, recognised by its file name. For fish the file `<OURIO_HERMES_HOOK_DIR>/fish/vendor_conf.d/ourio-hermes.fish` must exist.
- Plain shell with only `OURIO_HERMES_PANE_ROOT`, and the four resume variables erased: `--shell-only`; recovery switched off; invalid or unparsable arguments; a directory that is gone (the shell opens in home); an unsupported shell; fish without its hook file. Except for `--shell-only` without `--notice` and for recovery switched off, one line is printed first:

  ```text
  Hermes session could not resume; opened a shell in <dir>.
  ```

- If the shell cannot be started, `/bin/sh` is.

The argument list of `resume` is a **persisted format**: it is stored in Zellij's saved layouts and read back later, maybe by a newer helper. The two forms above stay accepted; tests pin them.

### `run-resume`

The foreground job the shell hook starts in a restored Hermes tab. It finds `hermes` on `PATH` and asks whether the session exists:

```text
hermes -p <profile> sessions export /dev/null --session-id <id>
```

with the null device as input, all output discarded and a 10 s limit. Status 0: it replaces itself with `hermes -p <profile> --resume <id> --in <dir>`. Status 1: it prints the notice and ends with status 0. Anything else, or the time limit: it resumes anyway (decision `OD-41-13`). A missing `hermes` or invalid arguments give the notice. If `OURIO_HERMES_RESUME_PID` is still set and does not name the calling shell, nothing is started and nothing is printed.

### `start-held`

Started by the picker just before the Zellij client, after a restore. It waits up to 10 s for the session to answer, lists the panes with `zellij --session <name> action list-panes -a -j` until two listings agree, and sends one Enter (`send-keys -p terminal_<id> Enter`) to each held pane whose command string starts with the helper's own executable path followed by `resume`. Nothing else is started. The status is 0 always.

## Environment

| Variable | Read by | Meaning |
|---|---|---|
| `OURIO_HERMES_WATCH` | `watch` | `<session name>:<pane id>` of the pane that has a watcher; a value for another pane stops the watcher |
| `OURIO_HERMES_PANE_ROOT` | `watch`; set by `resume` | marks a helper-rooted pane |
| `OURIO_HERMES_RESUME_SESSION`, `_CWD`, `_PROFILE`, `_PID` | set by `resume`; `_PID` read by `run-resume` | values for the hook of exactly one shell |
| `OURIO_HERMES_HOOK_DIR` | `resume` | directory of the hook files |
| `OURIO_HERMES_DISABLE` | all | `1` switches recovery off |
| `OURIO_HERMES_CLEAR_GRACE_MS` | `watch` | grace period, 500 to 30000, default 3000; any other value means the default |
| `OURIO_HERMES_LOG`, `OURIO_HERMES_LOG_LEVEL` | all | log sink (absolute file path) and level; without the first nothing is logged |
| `ZELLIJ_SESSION_NAME`, `ZELLIJ_PANE_ID` | `watch`, `resume`, `run-resume` | the pane, as Zellij sets them |
| `HERMES_HOME`, `HOME` | `watch` | the Hermes home (`<HOME>/.hermes` by default); read-only |
| `SHELL`, `PATH` | `resume`, `run-resume` | the user's shell; where `hermes` is looked up |

## Breadcrumb resolution (`ourio-hermes` library)

- The key is Hermes's own: `tty-` plus the device path with surrounding white space and slashes removed and every character outside `[A-Za-z0-9._-]` replaced by `-` (`/dev/pts/3` gives `tty-dev-pts-3`), cut to 120 characters.
- Searched: `<home>/terminal-sessions/` (profile `default`) and each `<home>/profiles/<name>/terminal-sessions/`. Profile names follow `^[a-z0-9][a-z0-9_-]{0,63}$`. A profile directory that is a symbolic link is skipped. A configured home that is itself a profile directory resolves to its root.
- Hardening as for the pane resolver: no symbolic link is followed anywhere on the path, only regular files of at most 16 KiB are read, every open is read-only.
- Directories are checked for being absolute and free of `..` and control characters. The shell-string rules of `ResumeCommand` are not applied on this path.

## Logging

Events: `watcher_failed` (error), `registration_failed`, `resume_fallback`, `held_panes_failed` (warn), `resurrection_registered`, `resurrection_cleared`, `held_panes_started` (info), `breadcrumb_rejected` (debug), `foreground_changed` (trace). Fields are a pane id, a count, a mode and a reason word from a fixed list. Session ids, directories, command lines, process names, profile names, breadcrumb content and text printed by Zellij or Hermes are never logged.

## Limits

- Hermes started in a nested shell is registered, but its quit is noticed only when the nested shell ends. Hermes inside a nested multiplexer or `script` has another terminal and is not registered.
- A crash of Hermes counts as a quit. A suspended job that is killed while it stays in the background is noticed at the next return of the terminal to the shell.
- A foreground job shorter than one second may never be seen.
- The session check reports a session above Hermes's export limit (`sessions.max_export_messages`, default 20000) like a missing one.
- A Hermes home reached through a symbolic link is refused, as by the pane resolver.
- The helper path is the running executable's path. A watcher keeps registering the path it was started from.
- zsh is not supported yet.
