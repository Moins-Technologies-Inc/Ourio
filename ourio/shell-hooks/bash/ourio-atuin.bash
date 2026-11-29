# shellcheck shell=bash
# Ourio additive Atuin integration for Bash (#19 / OUR-M3-2).
#
# Designed to be loaded additively in interactive Bash via:
#   bash --rcfile <ourio-wrapper>
# where <ourio-wrapper> sources /etc/bash.bashrc and ~/.bashrc first, then
# sources this file without mutating ~/.bashrc.
# Preserves existing PROMPT_COMMAND (string and Bash 5.1+ array forms),
# pre-existing DEBUG traps (never installs or overwrites a DEBUG trap),
# ignorespace/leading-tab privacy, and full pipelines/command lists.

[[ $- == *i* ]] || return 0
[[ -n "${BASH_VERSION:-}" ]] || return 0
[[ "${OURIO_PLAIN:-0}" == "1" ]] && return 0
[[ "${OURIO_ATUIN_DISABLE:-0}" == "1" ]] && return 0
type -P atuin >/dev/null 2>&1 || return 0

if [[ "${__OURIO_ATUIN_HOOK_LOADED:-0}" == "1" ]]; then
    return 0
fi
__OURIO_ATUIN_HOOK_LOADED=1

# Respect OD-5 local-only defaults without clobbering explicit user overrides.
if [[ -z "${ATUIN_CONFIG_DIR:-}" && -n "${OURIO_ATUIN_CONFIG_DIR:-}" ]]; then
    export ATUIN_CONFIG_DIR="${OURIO_ATUIN_CONFIG_DIR}"
fi

# Load Atuin widgets/session without bash-preexec (which strips ignorespace).
__ourio_atuin_init_args=(init bash --disable-up-arrow)
if [[ "${OURIO_ATUIN_DISABLE_CTRL_R:-0}" == "1" ]]; then
    __ourio_atuin_init_args+=(--disable-ctrl-r)
fi
# shellcheck disable=SC1090
eval "$(ATUIN_NO_BUILTIN_PREEXEC=1 atuin "${__ourio_atuin_init_args[@]}" 2>/dev/null)"
unset -v __ourio_atuin_init_args

# Filter an item out of an indexed Bash array without touching other entries.
__ourio_atuin_filter_array() {
    local arr_name="$1"
    local drop="$2"
    if [[ "$(declare -p "$arr_name" 2>/dev/null)" != "declare -a"* ]]; then
        return 0
    fi
    local -n arr_ref="$arr_name"
    local -a kept=()
    local item
    for item in "${arr_ref[@]}"; do
        if [[ "$item" != "$drop" ]]; then
            kept+=("$item")
        fi
    done
    arr_ref=("${kept[@]}")
}

# Neutralize upstream Atuin hooks in bash-preexec / ble.sh / prior ~/.bashrc init
# so private mode and ignorespace can never be bypassed or double-recorded.
__ourio_atuin_filter_array preexec_functions __atuin_preexec
__ourio_atuin_filter_array precmd_functions __atuin_precmd
__ourio_atuin_filter_array BLE_ONLOAD __atuin_initialize_blesh
__atuin_preexec() { :; }
__atuin_precmd() { :; }

__OURIO_ATUIN_READY_FOR_CMD=0
__OURIO_ATUIN_LAST_HISTNUM=0
__OURIO_ATUIN_LAST_HISTCMD=""
__OURIO_ATUIN_PARSED_NUM=""
__OURIO_ATUIN_PARSED_CMD=""

# Extract (history_number, exact_raw_command) from `builtin history 1`.
# Preserves leading spaces/tabs and full pipelines/lists without forking `sed`.
__ourio_atuin_read_last_history() {
    __OURIO_ATUIN_PARSED_NUM=""
    __OURIO_ATUIN_PARSED_CMD=""
    local hist_line=""
    hist_line="$(LC_ALL=C HISTTIMEFORMAT='' builtin history 1)"
    if [[ "$hist_line" =~ ^[[:space:]]*([0-9]+)[*\ ]\  ]]; then
        __OURIO_ATUIN_PARSED_NUM="${BASH_REMATCH[1]}"
        __OURIO_ATUIN_PARSED_CMD="${hist_line#"${BASH_REMATCH[0]}"}"
    fi
}

__ourio_atuin_preexec() {
    local cmd="${1:-}"
    if [[ "${OURIO_PLAIN:-0}" == "1" || "${OURIO_ATUIN_DISABLE:-0}" == "1" || "${OURIO_PRIVATE_MODE:-0}" == "1" ]]; then
        ATUIN_HISTORY_ID=""
        return 0
    fi
    if [[ -z "$cmd" || "$cmd" == [[:blank:]]* ]]; then
        ATUIN_HISTORY_ID=""
        return 0
    fi
    if shopt -q interactive_comments && [[ "$cmd" == \#* && "$cmd" != *$'\n'* ]]; then
        ATUIN_HISTORY_ID=""
        return 0
    fi
    ATUIN_HISTORY_ID="$(ATUIN_SHELL=bash atuin history start --hook -- "$cmd" 2>/dev/null)"
}

__ourio_atuin_postexec() {
    local exit_status="${1:-$?}"
    if [[ -n "${ATUIN_HISTORY_ID:-}" ]]; then
        local hist_id="$ATUIN_HISTORY_ID"
        ATUIN_HISTORY_ID=""
        ( ATUIN_SHELL=bash atuin history end --hook --exit "$exit_status" -- "$hist_id" </dev/null >/dev/null 2>&1 & )
    fi
    return "$exit_status"
}

__ourio_atuin_pre_prompt() {
    local exit_status=$?

    __ourio_atuin_read_last_history
    if [[ "${__OURIO_ATUIN_READY_FOR_CMD:-0}" == "1" ]]; then
        if [[ -n "$__OURIO_ATUIN_PARSED_NUM" && ( "$__OURIO_ATUIN_PARSED_NUM" != "${__OURIO_ATUIN_LAST_HISTNUM:-0}" || "$__OURIO_ATUIN_PARSED_CMD" != "${__OURIO_ATUIN_LAST_HISTCMD:-}" ) ]]; then
            __OURIO_ATUIN_LAST_HISTNUM="$__OURIO_ATUIN_PARSED_NUM"
            __OURIO_ATUIN_LAST_HISTCMD="$__OURIO_ATUIN_PARSED_CMD"
            __ourio_atuin_preexec "$__OURIO_ATUIN_PARSED_CMD"
            __ourio_atuin_postexec "$exit_status"
        fi
    elif [[ -n "$__OURIO_ATUIN_PARSED_NUM" ]]; then
        __OURIO_ATUIN_LAST_HISTNUM="$__OURIO_ATUIN_PARSED_NUM"
        __OURIO_ATUIN_LAST_HISTCMD="$__OURIO_ATUIN_PARSED_CMD"
    fi

    return "$exit_status"
}

__ourio_atuin_post_prompt() {
    local exit_status=$?
    __OURIO_ATUIN_READY_FOR_CMD=1
    return "$exit_status"
}

# Snapshot pre-existing history index so ~/.bash_history is not replayed.
__ourio_atuin_read_last_history
if [[ -n "$__OURIO_ATUIN_PARSED_NUM" ]]; then
    __OURIO_ATUIN_LAST_HISTNUM="$__OURIO_ATUIN_PARSED_NUM"
    __OURIO_ATUIN_LAST_HISTCMD="$__OURIO_ATUIN_PARSED_CMD"
fi

# Prepend __ourio_atuin_pre_prompt and append __ourio_atuin_post_prompt around
# existing PROMPT_COMMAND (both Bash 5.1+ array and legacy string forms).
if [[ "$(declare -p PROMPT_COMMAND 2>/dev/null)" == "declare -a"* ]]; then
    PROMPT_COMMAND=(__ourio_atuin_pre_prompt "${PROMPT_COMMAND[@]}" __ourio_atuin_post_prompt)
elif [[ -n "${PROMPT_COMMAND:-}" ]]; then
    __ourio_pc="$PROMPT_COMMAND"
    while [[ "$__ourio_pc" == *[[:space:]\;] ]]; do
        __ourio_pc="${__ourio_pc%?}"
    done
    while [[ "$__ourio_pc" == [[:space:]\;]* ]]; do
        __ourio_pc="${__ourio_pc#?}"
    done
    if [[ -n "$__ourio_pc" ]]; then
        PROMPT_COMMAND=$'__ourio_atuin_pre_prompt\n'"${__ourio_pc}"$'\n__ourio_atuin_post_prompt'
    else
        PROMPT_COMMAND=$'__ourio_atuin_pre_prompt\n__ourio_atuin_post_prompt'
    fi
    unset -v __ourio_pc
else
    PROMPT_COMMAND=$'__ourio_atuin_pre_prompt\n__ourio_atuin_post_prompt'
fi
