# Ourio additive Atuin integration for Fish (#19 / OUR-M3-2).
#
# Designed to be loaded additively by Ourio's launcher via:
#   fish -C 'source /path/to/ourio-atuin.fish'
# (`-C` runs after ~/.config/fish/config.fish without mutating user dotfiles;
# Fish ignores XDG_CONFIG_DIRS for config.fish.)
#
# Escape hatches:
#   OURIO_PLAIN=1                - Disable all Ourio shell integration.
#   OURIO_ATUIN_DISABLE=1        - Disable Atuin shell integration only.
#   OURIO_ATUIN_DISABLE_CTRL_R=1 - Keep Fish's native Ctrl-R binding.
#   OURIO_PRIVATE_MODE=1         - Suppress history recording (in addition to fish --private).
#   OURIO_ATUIN_CONFIG_DIR       - OD-5 local-only default when ATUIN_CONFIG_DIR is unset.

status is-interactive; or return 0

if test "$OURIO_PLAIN" = "1"; or test "$OURIO_ATUIN_DISABLE" = "1"
    return 0
end

if not command -q atuin
    return 0
end

if set -q __OURIO_ATUIN_HOOK_LOADED
    return 0
end
set -g __OURIO_ATUIN_HOOK_LOADED 1

# Respect OD-5 local-only defaults without clobbering explicit user overrides.
if not set -q ATUIN_CONFIG_DIR; and set -q OURIO_ATUIN_CONFIG_DIR; and test -n "$OURIO_ATUIN_CONFIG_DIR"
    set -gx ATUIN_CONFIG_DIR "$OURIO_ATUIN_CONFIG_DIR"
end

# Initialize Atuin while preserving Fish Up-arrow history/autosuggestions.
set -l __ourio_atuin_init_args init fish --disable-up-arrow
if test "$OURIO_ATUIN_DISABLE_CTRL_R" = "1"
    set -a __ourio_atuin_init_args --disable-ctrl-r
end
atuin $__ourio_atuin_init_args 2>/dev/null | source

# Replace Atuin's unfiltered default event handlers with Ourio's privacy-guarded
# handlers; any pre-existing user fish_preexec / fish_postexec handlers stay intact.
functions -e _atuin_preexec _atuin_postexec

# One-shot prompt check in case late startup scripts re-sourced `atuin init fish`.
function __ourio_atuin_cleanup_prompt --on-event fish_prompt
    functions -e _atuin_preexec _atuin_postexec __ourio_atuin_cleanup_prompt
end

function __ourio_atuin_preexec --on-event fish_preexec
    if functions -q _atuin_preexec; or functions -q _atuin_postexec
        functions -e _atuin_preexec _atuin_postexec
    end

    if test -n "$fish_private_mode"
        set --erase ATUIN_HISTORY_ID
        return 0
    end
    if test "$OURIO_PRIVATE_MODE" = "1"; or test "$OURIO_PLAIN" = "1"; or test "$OURIO_ATUIN_DISABLE" = "1"
        set --erase ATUIN_HISTORY_ID
        return 0
    end

    set -l cmd "$argv[1]"
    if test -z "$cmd"; or string match -qr '^[ \t]' -- "$cmd"
        set --erase ATUIN_HISTORY_ID
        return 0
    end

    set -g ATUIN_HISTORY_ID (ATUIN_SHELL=fish atuin history start --hook -- "$cmd" 2>/dev/null)
    if functions -q _atuin_mark_output_start
        _atuin_mark_output_start
    end
end

function __ourio_atuin_postexec --on-event fish_postexec
    set -l exit_status $status

    if functions -q _atuin_preexec; or functions -q _atuin_postexec
        functions -e _atuin_preexec _atuin_postexec
    end

    if not set -q ATUIN_HISTORY_ID; or test -z "$ATUIN_HISTORY_ID"
        return 0
    end

    # Emit output-end marker while ATUIN_HISTORY_ID is still set (matching upstream atuin.fish).
    if functions -q _atuin_mark_output_end
        _atuin_mark_output_end $exit_status
    end

    set -l hist_id "$ATUIN_HISTORY_ID"
    set --erase ATUIN_HISTORY_ID

    ATUIN_SHELL=fish atuin history end --hook --exit $exit_status -- "$hist_id" </dev/null >/dev/null 2>&1 &
    disown 2>/dev/null
end

# Wire explicit Ctrl-R binding in interactive shells unless opted out.
if test "$OURIO_ATUIN_DISABLE_CTRL_R" != "1"; and functions -q _atuin_search
    if string match -q '4.*' -- "$version"
        bind ctrl-r _atuin_search 2>/dev/null
        bind -M insert ctrl-r _atuin_search 2>/dev/null
    else
        bind \cr _atuin_search 2>/dev/null
        bind -M insert \cr _atuin_search 2>/dev/null
    end
end
