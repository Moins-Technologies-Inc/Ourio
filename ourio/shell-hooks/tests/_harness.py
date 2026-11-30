#!/usr/bin/env python3
"""Shared test harness utilities for Ourio Atuin shell hooks (#19 / OUR-M3-2)."""

from __future__ import annotations

import fcntl
import hashlib
import os
import pathlib
import pty
import select
import shutil
import stat
import subprocess
import termios
import time

REPO_ROOT = pathlib.Path(__file__).resolve().parents[3]
HOOKS_DIR = REPO_ROOT / "ourio" / "shell-hooks"
FISH_HOOK = HOOKS_DIR / "fish" / "ourio-atuin.fish"
BASH_HOOK = HOOKS_DIR / "bash" / "ourio-atuin.bash"
ZSH_HOOK = HOOKS_DIR / "zsh" / "ourio-atuin.zsh"

FISH_BIN = shutil.which("fish")
BASH_BIN = shutil.which("bash")
ZSH_BIN = shutil.which("zsh")
SHELLCHECK_BIN = shutil.which("shellcheck")


def write_executable(path: pathlib.Path, content: str) -> None:
    path.write_text(content, encoding="utf-8")
    path.chmod(path.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)


def create_atuin_stub(
    bin_dir: pathlib.Path,
    log_file: pathlib.Path,
    *,
    end_sleep_s: float = 0.0,
    end_marker: pathlib.Path | None = None,
    mark_log: pathlib.Path | None = None,
) -> pathlib.Path:
    """Create a POSIX sh stub mirroring upstream `atuin init {fish,bash,zsh}`."""
    sleep_line = f"sleep {end_sleep_s}\n" if end_sleep_s > 0 else ""
    marker_line = f'printf "done\\n" >> "{end_marker}"\n' if end_marker else ""
    fish_mark_start = (
        f'    if test -n "$ATUIN_HISTORY_ID"\n'
        f'        printf "MARK_START:%s\\n" "$ATUIN_HISTORY_ID" >> "{mark_log}"\n'
        f"    end"
        if mark_log
        else "    return 0"
    )
    fish_mark_end = (
        f'    if test -n "$ATUIN_HISTORY_ID"\n'
        f'        printf "MARK_END:%s:%s\\n" "$exit_code" "$ATUIN_HISTORY_ID" >> "{mark_log}"\n'
        f"    else\n"
        f'        printf "MARK_END_EMPTY:%s\\n" "$exit_code" >> "{mark_log}"\n'
        f"    end"
        if mark_log
        else "    return 0"
    )
    script = f"""#!/bin/sh
LOG_FILE="{log_file}"
{{
    first=1
    for arg in "$@"; do
        if [ "$first" -eq 1 ]; then
            printf '%s' "$arg"
            first=0
        else
            printf '\\t%s' "$arg"
        fi
    done
    printf '\\n'
}} >> "$LOG_FILE"

case "$1" in
    init)
        case "$2" in
            fish)
                cat <<'EOF'
set -gx ATUIN_SESSION "stub-fish-session"
function _atuin_search
    return 0
end
function _atuin_mark_output_start
{fish_mark_start}
end
function _atuin_mark_output_end --argument-names exit_code
{fish_mark_end}
end
function _atuin_preexec --on-event fish_preexec
    ATUIN_SHELL=fish atuin history start --hook -- "$argv[1]" >/dev/null 2>&1
end
function _atuin_postexec --on-event fish_postexec
    ATUIN_SHELL=fish atuin history end --hook --exit $status -- "upstream-fish-postexec" >/dev/null 2>&1
end
EOF
                ;;
            bash)
                cat <<'EOF'
if [[ ${{__atuin_initialized-}} == true ]]; then
    false
elif [[ $- != *i* ]]; then
    false
else
    true
fi && {{
    __atuin_initialized=true
    export ATUIN_SESSION="stub-bash-session"
    __atuin_history() {{ return 0; }}
    __atuin_preexec() {{ ATUIN_SHELL=bash atuin history start --hook -- "$1" >/dev/null 2>&1; }}
    __atuin_precmd() {{ ATUIN_SHELL=bash atuin history end --hook --exit $? -- "upstream-bash-precmd" >/dev/null 2>&1; }}
    __atuin_initialize_blesh() {{ :; }}
    BLE_ONLOAD+=(__atuin_initialize_blesh)
    precmd_functions+=(__atuin_precmd)
    preexec_functions+=(__atuin_preexec)
}}
EOF
                ;;
            zsh)
                cat <<'EOF'
export ATUIN_SESSION="stub-zsh-session"
autoload -Uz add-zsh-hook
setopt interactive_comments
_zsh_autosuggest_strategy_atuin() {{
    suggestion=$(ATUIN_QUERY="$1" atuin search --cmd-only --limit 1 2>/dev/null)
}}
_atuin_preexec() {{ ATUIN_SHELL=zsh atuin history start --hook -- "$1" >/dev/null 2>&1; }}
_atuin_precmd() {{ return 0; }}
_atuin_zshaddhistory() {{ return 0; }}
add-zsh-hook preexec _atuin_preexec
add-zsh-hook precmd _atuin_precmd
add-zsh-hook zshaddhistory _atuin_zshaddhistory
EOF
                ;;
        esac
        ;;
    history)
        case "$2" in
            start) printf 'stub-hist-id-001\\n' ;;
            end)
                {sleep_line}{marker_line}
                ;;
        esac
        ;;
    uuid) printf 'stub-uuid-001\\n' ;;
esac
exit 0
"""
    stub_path = bin_dir / "atuin"
    write_executable(stub_path, script)
    return stub_path


def isolated_env(
    tmp_dir: pathlib.Path,
    *,
    bin_dir: pathlib.Path | None = None,
    extra: dict[str, str] | None = None,
    strip_atuin: bool = False,
) -> dict[str, str]:
    home = tmp_dir / "home"
    xdg_config = tmp_dir / "xdg_config"
    xdg_data = tmp_dir / "xdg_data"
    xdg_cache = tmp_dir / "xdg_cache"
    for d in (home, xdg_config, xdg_data, xdg_cache):
        d.mkdir(parents=True, exist_ok=True)

    base_path = "/usr/bin:/bin"
    if strip_atuin:
        clean_bin = tmp_dir / "no_atuin_bin"
        clean_bin.mkdir(parents=True, exist_ok=True)
        for tool in ("fish", "bash", "zsh", "sh", "env", "cat", "printf", "sleep", "date"):
            found = shutil.which(tool)
            if found:
                link = clean_bin / tool
                if not link.exists():
                    link.symlink_to(found)
        path_val = str(clean_bin)
    elif bin_dir is not None:
        path_val = f"{bin_dir}:{base_path}"
    else:
        path_val = base_path

    env = {
        "HOME": str(home),
        "XDG_CONFIG_HOME": str(xdg_config),
        "XDG_DATA_HOME": str(xdg_data),
        "XDG_CACHE_HOME": str(xdg_cache),
        "PATH": path_val,
        "TERM": "dumb",
        "LC_ALL": "C",
    }
    if extra:
        env.update(extra)
    return env


def read_log(log_file: pathlib.Path) -> list[list[str]]:
    if not log_file.exists():
        return []
    return [line.split("\t") for line in log_file.read_text(encoding="utf-8").splitlines() if line.strip()]


def sha256_file(path: pathlib.Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def run_pty_session(
    cmd: list[str],
    *,
    env: dict[str, str],
    prompt_marker: bytes,
    inputs: list[bytes],
    timeout_s: float = 4.0,
) -> tuple[int, str]:
    """Drive a real interactive shell over a PTY, syncing on prompt_marker."""
    master_fd, slave_fd = pty.openpty()

    def _setup_ctty() -> None:
        os.setsid()
        fcntl.ioctl(slave_fd, termios.TIOCSCTTY, 0)

    proc = subprocess.Popen(
        cmd,
        stdin=slave_fd,
        stdout=slave_fd,
        stderr=slave_fd,
        env=env,
        preexec_fn=_setup_ctty,
        close_fds=True,
    )
    os.close(slave_fd)
    collected = bytearray()

    def _read_until(marker: bytes, limit_s: float) -> None:
        buf = bytearray()
        deadline = time.monotonic() + limit_s
        while time.monotonic() < deadline:
            ready, _, _ = select.select([master_fd], [], [], 0.05)
            if ready:
                try:
                    chunk = os.read(master_fd, 4096)
                except OSError:
                    break
                if not chunk:
                    break
                buf.extend(chunk)
                collected.extend(chunk)
                if marker in buf:
                    return

    try:
        _read_until(prompt_marker, timeout_s)
        for payload in inputs:
            os.write(master_fd, payload)
            _read_until(prompt_marker, timeout_s)
        os.write(master_fd, b"exit 0\n")
        deadline = time.monotonic() + timeout_s
        while time.monotonic() < deadline:
            ready, _, _ = select.select([master_fd], [], [], 0.05)
            if ready:
                try:
                    chunk = os.read(master_fd, 4096)
                except OSError:
                    break
                if not chunk:
                    break
                collected.extend(chunk)
            elif proc.poll() is not None:
                break
        rc = proc.wait(timeout=timeout_s)
    finally:
        try:
            os.close(master_fd)
        except OSError:
            pass
        if proc.poll() is None:
            proc.kill()
            proc.wait(timeout=2)
    return rc, collected.decode("utf-8", errors="replace")
