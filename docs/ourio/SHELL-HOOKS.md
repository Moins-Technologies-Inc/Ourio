# Ourio Shell Integration Hooks (Atuin)

Reference for Ourio's additive Fish (first-class), Bash, and Zsh Atuin shell integration hooks (`OUR-M3-2` / `#19`).

## Files

| Shell | Hook Path | Sourcing Mechanism |
|---|---|---|
| Fish (first-class) | `ourio/shell-hooks/fish/ourio-atuin.fish` | `fish -C 'source /path/to/ourio-atuin.fish'` (runs after `~/.config/fish/config.fish`; Fish ignores `XDG_CONFIG_DIRS` for `config.fish`) |
| Bash | `ourio/shell-hooks/bash/ourio-atuin.bash` | Interactive `bash --rcfile <ourio-wrapper>` (wrapper sources `/etc/bash.bashrc` and `~/.bashrc` first, then `ourio-atuin.bash`; never `BASH_ENV`) |
| Zsh | `ourio/shell-hooks/zsh/ourio-atuin.zsh` | Interactive `ZDOTDIR` wrapper sourcing `~/.zshrc` first, then `ourio-atuin.zsh` |
| Harness tests | `ourio/shell-hooks/tests/test_shell_hooks.py`, `ourio/shell-hooks/tests/test_shell_pty.py` | Isolated temp `HOME`/`XDG_CONFIG_HOME` unit and real interactive PTY runners |

## Design Guarantees

- **Zero dotfile mutation:** Hooks never read, write, or modify `~/.config/fish/config.fish`, `~/.bashrc`, or `~/.zshrc`.
- **Interactive-only guard:** Every hook exits `0` immediately in non-interactive shells (`status is-interactive` in Fish, `[[ $- == *i* ]]` in Bash, `[[ -o interactive ]]` in Zsh).
- **Idempotent sourcing:** Guarded by `__OURIO_ATUIN_HOOK_LOADED=1`; sourcing a hook more than once is a no-op.
- **Clean no-op on escape hatches or missing binary:** Returns `0` with no stderr when `OURIO_PLAIN=1`, `OURIO_ATUIN_DISABLE=1`, or `atuin` is absent from `PATH`.
- **Up-arrow preserved:** Every shell initializes Atuin with `--disable-up-arrow` so native shell Up-arrow history and autosuggestions remain intact.
- **Non-destructive user-hook preservation:**
  - **Fish:** Registers uniquely named event handlers (`__ourio_atuin_preexec` on `fish_preexec`, `__ourio_atuin_postexec` on `fish_postexec`), erases Atuin's unfiltered defaults (`_atuin_preexec`, `_atuin_postexec`) after `atuin init` and defensively on prompt/preexec/postexec, and calls `_atuin_mark_output_end` while `ATUIN_HISTORY_ID` is still set (matching upstream `atuin.fish`). Pre-existing user `fish_preexec` / `fish_postexec` handlers stay intact.
  - **Bash:** Prepends `__ourio_atuin_pre_prompt` and appends `__ourio_atuin_post_prompt` around existing `PROMPT_COMMAND` (joining string segments with newlines so trailing `#` comments and `&` background commands stay valid, and preserving Bash 5.1+ array forms), preserves real `$?` for user `PROMPT_COMMAND` entries, reads exact raw commands (including leading whitespace and full pipelines/lists) from `HISTTIMEFORMAT='' builtin history 1` keyed by `(history_number, command)` without touching `trap ... DEBUG` (supporting `HISTCONTROL=erasedups`), ignores single-line `#` comments when `interactive_comments` is enabled, passes `ATUIN_NO_BUILTIN_PREEXEC=1`, and neutralizes `__atuin_preexec` / `__atuin_precmd` / `__atuin_initialize_blesh` in `preexec_functions`, `precmd_functions`, and `BLE_ONLOAD`. Because Bash avoids `trap ... DEBUG`, `HISTSIZE=0`, `set +o history`, and consecutive identical commands under `HISTCONTROL=ignoredups`/`ignoreboth` are not emitted to Bash history and therefore not recorded.
  - **Zsh:** Snapshots and restores `interactive_comments`, detaches and neutralizes `_atuin_preexec`, `_atuin_precmd`, and `_atuin_zshaddhistory`, wraps `_zsh_autosuggest_strategy_atuin` with escape-hatch/private-mode guards, prepends `__ourio_atuin_zshaddhistory` to `zshaddhistory_functions` to inspect raw unstripped lines even when `HIST_IGNORE_SPACE` is off, resets `__OURIO_ATUIN_SKIP_NEXT=0` at the top of `__ourio_atuin_precmd`, and prepends `__ourio_atuin_precmd` to the front of `precmd_functions` so it captures and returns real `$?` before user `precmd` hooks run.
- **Non-blocking `postexec`:** `atuin history end` runs in a detached background job with stdin/stdout/stderr redirected to `/dev/null` (`disown` in Fish; background subshell in Bash/Zsh), avoiding foreground wait and job-control noise.

## Environment Variables

| Variable | Effect |
|---|---|
| `OURIO_PLAIN=1` | Disables all Ourio shell integration (clean no-op). |
| `OURIO_ATUIN_DISABLE=1` | Disables Atuin shell integration only (clean no-op). |
| `OURIO_ATUIN_DISABLE_CTRL_R=1` | Passes `--disable-ctrl-r` to `atuin init` and skips Ourio's `Ctrl-R` binding so native `Ctrl-R` stays active. |
| `OURIO_PRIVATE_MODE=1` | Suppresses all Atuin command recording in Fish, Bash, and Zsh. |
| `OURIO_ATUIN_CONFIG_DIR` | Sets `ATUIN_CONFIG_DIR` (OD-5 local-only default) only when `ATUIN_CONFIG_DIR` is not already set by the user. |

## Privacy Guarantees

Before invoking `atuin history start`, every hook checks:

1. **Private mode:** `$fish_private_mode` (set by `fish --private`) in Fish, and `OURIO_PRIVATE_MODE=1` in all shells.
2. **Leading whitespace (`ignorespace` / `HIST_IGNORE_SPACE`):** Any command beginning with a space or tab (`^[ \t]` / `[[:blank:]]*`) is skipped before any Atuin subprocess is spawned — including in Bash when `HISTCONTROL` is empty and in Zsh when `HIST_IGNORE_SPACE` is off.
3. **Escape hatches:** `OURIO_PLAIN=1` or `OURIO_ATUIN_DISABLE=1` suppresses recording even if toggled mid-session.

## Verification & Measured Harness Timings

Run the automated harness (uses disposable `$TMPDIR` homes, a POSIX `sh` stub mirroring upstream `atuin init`, and real interactive PTYs for Bash and Fish):

```sh
PYTHONDONTWRITEBYTECODE=1 python3 -B -m unittest discover -s ourio/shell-hooks/tests -v
```

Measured on Linux x86_64 with `fish 4.9.3`, `bash 5.3.20`, and the harness POSIX `sh` stub:

- **Fish `preexec` latency (`n = 25`):** `p50 = 3.30 ms`, `p95 = 3.84 ms`, `max = 3.96 ms` (budget: `< 10 ms` p95).
- **Fish `postexec` foreground latency (500 ms slow stub):** `1.85 ms` (background completion verified).
- **Bash `postexec` foreground latency (500 ms slow stub):** `2.00 ms` (background completion verified).
- **Zsh live execution:** Skipped when `zsh` is not installed on the test host; static contract assertions always run.
