# OUR-041 spikes: Zellij resurrection and Hermes resume behaviour

- **Feature:** `OUR-041` (restore sessions and Hermes tabs after a shutdown), Slice 0.
- **Tracking:** `Moins-Technologies-Inc/Ourio#131` (spikes), `Moins-Technologies-Inc/Ourio#130` (feature).
- **Plan:** OuroHub `plans/ouro-terminal/OUR-041-session-restore.md`, section 0. This page is the condensed record of that section: the results the design rests on, each with the spike item it came from. The raw spike workspaces were throwaway and are not kept.
- **Versions:** Zellij 0.46.1, Hermes Agent 0.23.5, Ourio 0.1.7 (`ouro/main` at `9ef1881233`), OurioPicker 0.1.1.

## Method

Two throwaway spikes were run on the workstation in a private environment: a private Zellij socket, configuration and cache directory and a private Hermes home, so no live session and no personal Hermes home was touched, and no product code was written. Spike 1 (items S1 to S12) covered what Zellij keeps across a hard kill and a shutdown-like signal sequence, how a saved command is started again, pane ids and the environment after a resurrection, Hermes's exit statuses, and hook delivery per shell. Spike 2 (items M1 to M8) covered a check that a Hermes session exists, breadcrumb timing, starting Hermes as a foreground job from the hook, suspended jobs, held panes, leftover variables, nested shells and the shutdown-like sequences again; where it needed a real Hermes it used a local test provider (a stub server, no credential).

Shutdowns were simulated by signal sequences (SIGTERM or SIGKILL to the Zellij server, SIGHUP to the pane shell); see "Not verified".

## Results

`S<n>` is an item of spike 1, `M<n>` an item of spike 2.

| # | Result | Items |
|---|---|---|
| K1 | A registration (`zellij action set-resurrect-command`) reaches the saved layout only at the next serialisation (default 60 s). `zellij action save-session` makes it durable in about 25 ms and it then survives SIGKILL of the server. A session younger than 60 s that was never saved is lost. | S1, S11 |
| K2 | `attach --force-run-commands` runs every saved command. Without it, `list-panes -a -j` shows held panes and `send-keys -p <id> Enter` starts one pane only, also in unfocused tabs. Escape on a held pane drops it to a shell in its directory without running the command; it is then saved as a plain pane. | S6, M5 |
| K3 | Pane ids are renumbered on resurrection; the restored command sees the new id in `ZELLIJ_PANE_ID`. The value is identical in nested shells of one pane. | S3, M6 |
| K4 | A registration does not survive a resurrection; afterwards Zellij saves the detected process line. | S9 |
| K5 | A pane whose root process is a command comes back held. A pane whose command replaced itself with bash is saved as a plain pane; a live `fish -C <function>` pane is saved as a held command pane. | S9, M5 |
| K6 | A restored command gets the environment of the client that resurrects the session, nothing from the old interactive shell. | S7 |
| K7 | Hermes exits 0 for quit, end of input, interrupt at the prompt, SIGHUP and SIGTERM, and 120 when its terminal hangs up. Exit status cannot tell a deliberate quit from a shutdown. | S10, M8 |
| K8 | `hermes --resume` of an unknown id, or of a session that never had a message (it has no record at all), prints "Session not found" and opens a new conversation. `hermes -p <profile> sessions export /dev/null --session-id <id>` exits 0 for a session with messages and 1 otherwise, in 0.6 to 1.0 s; with any other output target it prints the conversation. | S10, M1 |
| K9 | Profiles: the breadcrumb is under the profile's home; the same tty key can exist in several homes; a sticky profile leaves no trace on the command line or in the environment; a resume needs `-p <name>` every time. | S10 |
| K10 | The child pid is not known at pre-exec. A watcher reading `/proc/<shell pid>/stat` finds the foreground group without reading command names, through aliases too. A suspended job (Ctrl-Z) looks like an exit to that reading alone. | S5, M3 |
| K11 | Hook delivery by environment works and keeps panes plain: fish through `XDG_DATA_DIRS` (`fish/vendor_conf.d`), bash through an inherited `PROMPT_COMMAND` that sources the hook at the first prompt; it reaches later and restored panes when the resurrecting client carries the variables. bash started from bash does not load it on distributions that turn `PROMPT_COMMAND` into an array. | S12, M6 |
| K12 | Hermes rewrites the breadcrumb (new inode, new `ts`) 1.4 to 3.6 s after every start, also when the same id resumes on the same tty key; not again until the id changes. Old breadcrumbs of other pts numbers stay behind. | M2, M7, S2 |
| K13 | Starting Hermes from the hook: bash at the first prompt gives a normal foreground job (own group, terminal, Ctrl-C, Ctrl-Z and `fg` work). fish from the `fish_prompt` event does not (no job, or fish crashes). `fish -C <function>` with `status job-control full` around the command works and runs after the user's `config.fish`. | M3 |
| K14 | Leftover resume variables are acted on by a nested shell; a variable naming the target shell pid prevents it. | M4 |
| K15 | Shutdown-like sequences (SIGTERM or SIGKILL to the server, SIGHUP to the pane shell): the shell is gone within 25 ms and Hermes 0.5 to 0.8 s later. Interactive bash ignores SIGTERM; fish exits on it. | M8, S4 |

## Not verified

- zsh.
- A real system shutdown or logout: the sequences were simulated.
- Hermes during a running turn.
- A nested multiplexer.
- The Hermes gateway's reaction to SIGTERM.

## Where the results are used

Slice 1 (`docs/ourio/SESSION-RESTORE-HELPER.md`) builds on K1 (save after every registration), K3 and K4 (the pane id is never stored; a restored pane is seeded and registered again), K7 (a quit is decided by what the shell does next, not by an exit status), K8 (the session check of `run-resume`), K9 (profile search), K10 (foreground group and group membership), K12 (the change-after-idle rule instead of a clock comparison), K14 (the target pid) and K15 (nothing is cleared when the shell is gone). K2, K5, K6, K11 and K13 are used by the later slices (picker, hooks and their delivery).
