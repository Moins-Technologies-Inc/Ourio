# Ourio additive Atuin integration for Zsh (#19 / OUR-M3-2).
#
# Designed to be loaded additively via a ZDOTDIR wrapper that sources ~/.zshrc
# first, then sources this file without mutating ~/.zshrc.
# Preserves existing user preexec/precmd hooks, original interactive_comments
# option state, real $? for user precmd hooks, and ignorespace privacy even
# when HIST_IGNORE_SPACE is unset.

[[ -o interactive ]] || return 0
[[ -n "${ZSH_VERSION:-}" ]] || return 0
[[ "${OURIO_PLAIN:-0}" == "1" ]] && return 0
[[ "${OURIO_ATUIN_DISABLE:-0}" == "1" ]] && return 0
command -v atuin >/dev/null 2>&1 || return 0

if [[ "${__OURIO_ATUIN_HOOK_LOADED:-0}" == "1" ]]; then
    return 0
fi
typeset -g __OURIO_ATUIN_HOOK_LOADED=1

# Respect OD-5 local-only defaults without clobbering explicit user overrides.
if [[ -z "${ATUIN_CONFIG_DIR:-}" && -n "${OURIO_ATUIN_CONFIG_DIR:-}" ]]; then
    export ATUIN_CONFIG_DIR="${OURIO_ATUIN_CONFIG_DIR}"
fi

# Snapshot interactive_comments so `atuin init zsh` does not mutate user options.
typeset -i __ourio_had_interactive_comments=0
if [[ -o interactive_comments ]]; then
    __ourio_had_interactive_comments=1
fi

# Initialize Atuin widgets/session while preserving Up-arrow behavior.
typeset -a __ourio_atuin_init_args=(init zsh --disable-up-arrow)
if [[ "${OURIO_ATUIN_DISABLE_CTRL_R:-0}" == "1" ]]; then
    __ourio_atuin_init_args+=(--disable-ctrl-r)
fi
eval "$(atuin "${__ourio_atuin_init_args[@]}" 2>/dev/null)"
unset __ourio_atuin_init_args

if (( ! __ourio_had_interactive_comments )); then
    unsetopt interactive_comments
fi
unset __ourio_had_interactive_comments

# Detach and neutralize Atuin's unfiltered default hooks while keeping user hooks.
autoload -Uz add-zsh-hook
add-zsh-hook -d preexec _atuin_preexec 2>/dev/null || true
add-zsh-hook -d precmd _atuin_precmd 2>/dev/null || true
add-zsh-hook -d zshaddhistory _atuin_zshaddhistory 2>/dev/null || true
preexec_functions=(${preexec_functions:#_atuin_preexec})
precmd_functions=(${precmd_functions:#_atuin_precmd})
zshaddhistory_functions=(${zshaddhistory_functions:#_atuin_zshaddhistory})
_atuin_preexec() { :; }
_atuin_precmd() { :; }
_atuin_zshaddhistory() { :; }

# Guard Atuin's zsh-autosuggestions strategy against escape hatches & private mode.
if (( $+functions[_zsh_autosuggest_strategy_atuin] )); then
    functions[__ourio_orig_zsh_autosuggest_strategy_atuin]=$functions[_zsh_autosuggest_strategy_atuin]
    _zsh_autosuggest_strategy_atuin() {
        if [[ "${OURIO_PLAIN:-0}" == "1" || "${OURIO_ATUIN_DISABLE:-0}" == "1" || "${OURIO_PRIVATE_MODE:-0}" == "1" ]]; then
            return 0
        fi
        __ourio_orig_zsh_autosuggest_strategy_atuin "$@"
    }
fi

typeset -g __OURIO_ATUIN_SKIP_NEXT=0

# zshaddhistory receives the raw unstripped line even when HIST_IGNORE_SPACE is off.
__ourio_atuin_zshaddhistory() {
    local raw="${1%$'\n'}"
    if [[ -z "$raw" || "$raw" == [[:blank:]]* ]]; then
        __OURIO_ATUIN_SKIP_NEXT=1
    else
        __OURIO_ATUIN_SKIP_NEXT=0
    fi
    return 0
}

__ourio_atuin_preexec() {
    local cmd="${1:-}"
    local skip_next="${__OURIO_ATUIN_SKIP_NEXT:-0}"
    __OURIO_ATUIN_SKIP_NEXT=0
    if (( skip_next )); then
        ATUIN_HISTORY_ID=""
        return 0
    fi
    if [[ "${OURIO_PLAIN:-0}" == "1" || "${OURIO_ATUIN_DISABLE:-0}" == "1" || "${OURIO_PRIVATE_MODE:-0}" == "1" ]]; then
        ATUIN_HISTORY_ID=""
        return 0
    fi
    # Always honor ignorespace / HIST_IGNORE_SPACE (leading space or tab).
    if [[ -z "$cmd" || "$cmd" == [[:blank:]]* ]]; then
        ATUIN_HISTORY_ID=""
        return 0
    fi
    ATUIN_HISTORY_ID="$(ATUIN_SHELL=zsh atuin history start --hook -- "$cmd" 2>/dev/null)"
    if (( $+functions[__atuin_mark_output_start] )); then
        __atuin_mark_output_start
    fi
}

__ourio_atuin_precmd() {
    local exit_status=$?
    __OURIO_ATUIN_SKIP_NEXT=0
    if [[ -n "${ATUIN_HISTORY_ID:-}" ]]; then
        if (( $+functions[__atuin_mark_output_end] )); then
            __atuin_mark_output_end "$exit_status"
        fi
        local hist_id="$ATUIN_HISTORY_ID"
        ATUIN_HISTORY_ID=""
        ( ATUIN_SHELL=zsh atuin history end --hook --exit "$exit_status" -- "$hist_id" </dev/null >/dev/null 2>&1 & )
    fi
    return "$exit_status"
}

add-zsh-hook zshaddhistory __ourio_atuin_zshaddhistory
zshaddhistory_functions=(__ourio_atuin_zshaddhistory ${zshaddhistory_functions:#__ourio_atuin_zshaddhistory})
add-zsh-hook preexec __ourio_atuin_preexec
# Prepend __ourio_atuin_precmd so it captures the real $? before user precmd hooks run.
precmd_functions=(__ourio_atuin_precmd ${precmd_functions:#__ourio_atuin_precmd})
