# Session restore helper (`ourio-hermes`)

**Feature:** `OUR-041`, Slice 1. **Tracking:** `Moins-Technologies-Inc/Ourio#130`.
**Crates:** `ourio/ourio-hermes` (library: breadcrumb resolution by tty and profile) and `ourio/ourio-hermes-cli` (binary `ourio-hermes`). Both are outside the root workspace and have their own lock file.

Zellij keeps the state of a session. The helper keeps one fact in it current: which Hermes Agent session a pane was running, so that the pane comes back into that session after a shutdown. This page describes the helper only. The shell hooks that start it, their delivery, the picker and the launch plan are later slices of `OUR-041` and are not part of the code yet. What those slices may rely on is collected in "Contract for Slice 3" below.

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
4. Foreground end: the terminal is back with the shell and none of the groups seen has a member left (a suspended job keeps its members). Membership is read with one walk over `/proc`, at that moment. Every process counts, whoever it runs as: a job started through `sudo` stays in its group, so a suspended one is not taken as ended. Only the stat line is read, which every user may read.
5. After the grace period, if the shell is alive and the Zellij server is alive, the quit was deliberate. A plain pane has its registration cleared. A helper-rooted pane gets `<helper> resume --shell-only --cwd <dir>` instead, and only if a breadcrumb was accepted in that job.

Rules the steps above depend on:

- **Nothing is accepted without a record.** A home (the root or one profile) whose breadcrumb could not be looked at, at the start or at an idle tick, is unknown. The first time it can be looked at again, what lies there is taken as old; only a later change is registered. An unreadable profile, or a profile directory that cannot be listed, does not stop the other homes. So a stale breadcrumb is never registered, whatever fails; the price is that a write which landed while its home was unreadable is missed. The watcher logs `snapshot_incomplete` (warn; `reason` is `home_unreadable` or `profiles_unlisted`, `count`) when this begins or changes and `snapshot_complete` (info) when every home can be looked at again, never at every tick.
- **"The Zellij server is alive" means: the shell's parent pid is unchanged** since the watcher started. The helper does not ask Zellij.
- **A pending quit survives a cancelled grace period.** A new foreground start cancels the wait, not the quit: when that job ends too, the grace period starts again and the quit is then acted on, also if no breadcrumb was accepted in the second job.
- **The list of foreground groups of one job is bounded.** It is pruned with one walk over `/proc` when it has grown to 16 groups (then at twice what was left, at most 64). A shell loop of thousands of short commands therefore costs one walk per about 16 new groups and one walk when the terminal returns, and the list stays short. If 64 groups are alive at once, the oldest is forgotten and that job is never taken as ended: nothing is cleared on a guess.
- **Only idempotent calls are repeated.** A failed `set-resurrect-command`, its `--clear` form and `save-session` are tried once and then repeated `OURIO_HERMES_RETRY_COUNT` times, `OURIO_HERMES_RETRY_PAUSE_MS` apart. Nothing else is ever repeated: not the Enter of `start-held`, not the session check, not the start of Hermes or of a shell.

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

At the time limit the check process is killed and reaped before Hermes starts. Limit: only that process is signalled. A process it started itself is not, because signalling a whole process group needs `unsafe` code, which these crates forbid; such a process holds none of the helper's streams and is left to the system.

### `start-held`

Started by the picker just before the Zellij client, after a restore. It waits up to 10 s for the session to answer, lists the panes with `zellij --session <name> action list-panes -a -j` until two listings agree or 5 s have passed since the first listing (then the last listing is used), and sends one Enter (`send-keys -p terminal_<id> Enter`) to each held pane whose command string starts with the helper's own executable path followed by `resume`. Nothing else is started. An Enter that fails is logged (`held_panes_failed`) and not repeated. The status is 0 always.

## Environment

| Variable | Read by | Meaning |
|---|---|---|
| `OURIO_HERMES_WATCH` | `watch` | `<session name>:<pane id>` of the pane that has a watcher; a value for another pane stops the watcher |
| `OURIO_HERMES_PANE_ROOT` | `watch`; set by `resume` | marks a helper-rooted pane |
| `OURIO_HERMES_RESUME_SESSION`, `_CWD`, `_PROFILE`, `_PID` | set by `resume`; `_PID` read by `run-resume` | values for the hook of exactly one shell |
| `OURIO_HERMES_HOOK_DIR` | `resume` | directory of the hook files |
| `OURIO_HERMES_DISABLE` | `watch`, `resume` | `1` switches recovery off: `watch` ends at once with status 0, `resume` starts a plain shell without a notice. `run-resume` and `start-held` do not read it (the hook does not start `run-resume` when recovery is off, and a pane started by `start-held` runs `resume`, which reads it) |
| `OURIO_HERMES_CLEAR_GRACE_MS` | `watch` | grace period, 500 to 30000, default 3000; any other value means the default |
| `OURIO_HERMES_RETRY_COUNT` | `watch` | repetitions of a failed registration, clear or save after the first attempt: 0 to 5, default 2; any other value means the default |
| `OURIO_HERMES_RETRY_PAUSE_MS` | `watch` | pause before each repetition in milliseconds: 0 to 2000, default 200; any other value means the default |
| `OURIO_HERMES_LOG` | all | log sink, an absolute file path; without it nothing is logged |
| `OURIO_HERMES_LOG_LEVEL` | all | `error`, `warn`, `info` (default), `debug` or `trace` |
| `ZELLIJ_SESSION_NAME`, `ZELLIJ_PANE_ID` | `watch`, `resume`, `run-resume` | the pane, as Zellij sets them |
| `HERMES_HOME`, `HOME` | `watch` | the Hermes home (`<HOME>/.hermes` by default); read-only |
| `SHELL`, `PATH` | `resume`, `run-resume` | the user's shell; where `hermes` is looked up |

Numbers are plain decimal digits; a sign, white space or a value outside the bounds means the default. With the largest retry values and the 5 s limit of one Zellij call, one call keeps the watcher busy for at most 40 s. That is per call, not per registration: a registration is followed by a save, so one that succeeds at its last attempt and whose save then fails takes up to 80 s.

## Contract for Slice 3 (hooks, launch plan, settings)

- The fish hook file is `<OURIO_HERMES_HOOK_DIR>/fish/vendor_conf.d/ourio-hermes.fish` and defines the function `__ourio_hermes_resume`. `resume` checks that the file exists before it starts `fish -C __ourio_hermes_resume`.
- The hook exports the marker `OURIO_HERMES_WATCH=<session name>:<pane id>` **before** it starts the watcher, so the watcher and every later shell of the pane see the same value. A watcher that finds a marker for another session or pane refuses to run (`watcher_failed`, reason `marker_mismatch`, status 1).
- The hook starts the watcher with **SIGHUP and SIGTERM at their default disposition**, detached, with null standard streams and no terminal descriptor. A disposition of "ignore" is inherited through `exec`, and the helper cannot set it back without `unsafe` code. A watcher started with SIGHUP ignored (under `nohup`, or after `trap '' HUP`) outlives a hang-up; it still ends when its shell does and still clears nothing.
- The launch plan may set `OURIO_HERMES_DISABLE`, `OURIO_HERMES_CLEAR_GRACE_MS`, `OURIO_HERMES_RETRY_COUNT`, `OURIO_HERMES_RETRY_PAUSE_MS`, `OURIO_HERMES_LOG` and `OURIO_HERMES_LOG_LEVEL`, with the meanings and bounds of the table above. The last four are new in Slice 1 and are not yet in the plan's list of names (section 1.6); a launch plan that removes inherited helper variables removes these too.
- Events a later slice may look for in the log are listed under "Logging"; `held_panes_failed` is the one `start-held` writes when the session does not answer, the pane list cannot be read, or an Enter fails.
- "The Zellij server is alive", the pending quit and the settle bound of `start-held` are as stated above.

## Breadcrumb resolution (`ourio-hermes` library)

- The key is Hermes's own: `tty-` plus the device path with surrounding white space and slashes removed and every character outside `[A-Za-z0-9._-]` replaced by `-` (`/dev/pts/3` gives `tty-dev-pts-3`), cut to 120 characters.
- Searched: `<root>/terminal-sessions/` (profile `default`) and each `<root>/profiles/<name>/terminal-sessions/`. Profile names follow `^[a-z0-9][a-z0-9_-]{0,63}$`. A profile directory that is a symbolic link is skipped.
- The root is found the way Hermes finds it for `-p <name>`, by the shape of the path alone and without reading any file:
  - `HERMES_HOME` set (surrounding white space removed): a home whose parent directory is called `profiles` has the directory above that as its root; any other home is the root itself.
  - `HERMES_HOME` unset or blank: the root is `<HOME>/.hermes`, whatever its path looks like.
- What follows from the path rule, for Hermes and for the helper alike: a Hermes home root that was placed under a directory called `profiles` (`/srv/profiles/main`) is the profile `main` of the root `/srv`. Its breadcrumb is registered with `--profile main`, the name `hermes -p main` leads back to, and profiles below it are not searched. When the last component is not a profile name Hermes accepts (`/srv/profiles/Main`, `/srv/profiles/default`), no name leads back to it and its breadcrumb is not registered at all.
- Hardening as for the pane resolver: no symbolic link is followed anywhere on the path (the file itself is opened with `O_NOFOLLOW`, so a link swapped in after the check is refused too), only regular files of at most 16 KiB are read, every open is read-only.
- Directories are checked for being absolute and free of `..` and control characters. The shell-string rules of `ResumeCommand` are not applied on this path.

## Logging

The sink is the file named by `OURIO_HERMES_LOG`. It is opened for appending without following a symbolic link in its last component, without waiting for the reader of a FIFO, and never as a controlling terminal. What was opened is then checked through the open handle: it must be a regular file owned by the user of the process, and its mode is set to 0600 if it is anything else (a new file is created with 0600). A link, a FIFO, a directory, a device or another user's file is no sink, silently. Parent directories are not checked: the path is the user's to choose.

Events: `watcher_failed` (error), `registration_failed`, `resume_fallback`, `held_panes_failed`, `snapshot_incomplete` (warn), `resurrection_registered`, `resurrection_cleared`, `held_panes_started`, `snapshot_complete` (info), `breadcrumb_rejected` (debug), `foreground_changed` (trace).

Timing and counters (trace; plan section 7): `register_timed` with `register_ms` and `mode`, `save_timed` with `save_ms`, `check_timed` with `check_ms`, and `watcher_wake_ups` with `wake_ups` (ticks so far) and `elapsed_ms` (since the first tick), written once per 10 ticks.

Fields are a pane id, a count, a mode, a duration in milliseconds and a reason word from a fixed list. Session ids, directories, command lines, process names, profile names, breadcrumb content and text printed by Zellij or Hermes are never logged. An error of the library carries the path of the file it refused; only its reason word is logged, never its text.

## Measuring the watcher (T3)

The budget of plan item T3 (at most 2 wake-ups per second per pane, under 0.1 % of one core for 20 panes) has **not** been checked: the owner deferred that check until the workstation is idle. The tick is 1 s. The measurement is a pair of ignored tests in `ourio/ourio-hermes-cli/tests/t3_measure.rs`; it compares nothing with the budget and prints figures only. On the workstation, in `ourio/ourio-hermes-cli`, with a release build:

```text
cargo test --release --locked --test t3_measure -- --ignored --nocapture --exact t3_idle_watchers_against_sleep_only_processes
```

It starts 20 watchers (`OURIO_HERMES_T3_WATCHERS`), each on a real idle interactive bash on its own pseudo-terminal with a fake `zellij` and a Hermes home with a root and two profiles, and the same number of processes that only sleep one second in a loop. After 60 s (`OURIO_HERMES_T3_SECONDS`) it prints, for both groups, the CPU time and its share of one core (run time from `/proc/<pid>/task/*/schedstat`) and the wake-ups per process per second (voluntary context switches), then the helper's own counter read from the trace log, and the load average before and after. `OURIO_HERMES_T3_TRACE=0` runs the watchers without a log sink. The figures mean something only when the load average is low.

## Limits

- Hermes started in a nested shell is registered, but its quit is noticed only when the nested shell ends. Hermes inside a nested multiplexer or `script` has another terminal and is not registered.
- A crash of Hermes counts as a quit. A suspended job that is killed while it stays in the background is noticed at the next return of the terminal to the shell.
- A foreground job shorter than one second may never be seen.
- Where `/proc` is mounted with `hidepid`, the processes of other users cannot be seen. A suspended job whose processes all run as another user (through `sudo`) then counts as ended, and the registration is cleared after the grace period.
- A breadcrumb written while its home could not be looked at is not registered until it changes again.
- The session check reports a session above Hermes's export limit (`sessions.max_export_messages`, default 20000) like a missing one.
- A Hermes home reached through a symbolic link is refused, as by the pane resolver.
- The Hermes home is taken from the environment as written. Hermes also expands `~` and `$NAME` in `HERMES_HOME` and, without `HERMES_HOME`, appends `HERMES_DATA_DIR_SUFFIX` to the default directory name; the helper does neither. Such a `HERMES_HOME` is refused (`no_hermes_home`) when it is not an absolute path as written; otherwise, and with a suffix, the helper looks in a directory in which Hermes writes no breadcrumb, so nothing is registered. No file is read to decide where the root is, and never a database.
- Homes that are siblings under one directory called `profiles` are, by the path rule, profiles of one root: the helper looks at this terminal's breadcrumb in each of them, as `hermes -p <name>` would address them.
- The helper path is the running executable's path. A watcher keeps registering the path it was started from.
- zsh is not supported yet.
