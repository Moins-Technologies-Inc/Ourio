#!/usr/bin/env python3
"""Start-up latency and phase benchmark harness for Ourio (Python stdlib only).

Runs against an existing private headless Wayland compositor pointed to by
XDG_RUNTIME_DIR and WAYLAND_DISPLAY. Refuses to run against /run/user/*.
"""

from __future__ import annotations

import sys

sys.dont_write_bytecode = True

import argparse
import json
import os
import re
import select
import shlex
import shutil
import signal
import stat
import subprocess
import tempfile
import time
from pathlib import Path
from typing import Any, Callable

_RE_XDG_SURFACE = re.compile(
    r"get_xdg_surface\(new id xdg_surface[@#](\d+),\s*wl_surface[@#](\d+)\)"
)
_RE_TOPLEVEL = re.compile(r"xdg_surface[@#](\d+)\.get_toplevel\(")
_RE_SINGLE_PIXEL = re.compile(
    r"wp_single_pixel_buffer_manager_v1[@#]\d+\.create_u32_rgba_buffer\(new id wl_buffer[@#](\d+),"
)
_RE_ATTACH = re.compile(
    r"wl_surface[@#](\d+)\.attach\((?:wl_buffer[@#](\d+)|(nil))"
)
_RE_COMMIT = re.compile(r"wl_surface[@#](\d+)\.commit\(\)")
_RE_TRACE = re.compile(
    r"^ourio_startup_trace\s+thread=(\S+)\s+phase=(\S+)\s+"
    r"start_us=(\d+)\s+wall_us=(\d+)\s+end_us=(\d+)\s*$"
)
_RUN_USER = Path("/run/user")

DEFAULT_CONFIGS: dict[str, tuple[str, str]] = {
    "rio": ("rio.toml", '[fonts]\nfamily = "DejaVu Sans Mono"\nsize = 16\n'),
    "alacritty": (
        "alacritty.toml",
        '[font]\nsize = 12.0\n\n[font.normal]\nfamily = "DejaVu Sans Mono"\n',
    ),
    "kitty": (
        "kitty.conf",
        "font_family DejaVu Sans Mono\nfont_size 12.0\nupdate_check_interval 0\n"
        "confirm_os_window_close 0\nenable_audio_bell no\nlinux_display_server wayland\n"
        "shell_integration disabled\nclose_on_child_death yes\n",
    ),
    "foot": ("foot.ini", "[main]\nfont=DejaVu Sans Mono:size=12\ndpi-aware=no\n"),
    "wezterm": (
        "wezterm.lua",
        'local wezterm = require "wezterm"\nreturn {\n'
        '  font = wezterm.font("DejaVu Sans Mono"),\n  font_size = 12.0,\n'
        "  enable_tab_bar = false,\n  check_for_updates = false,\n"
        '  window_close_confirmation = "NeverPrompt",\n  audible_bell = "Disabled",\n}\n',
    ),
}


class WaylandFirstFrameParser:
    """Parse WAYLAND_DEBUG=client lines for placeholder vs real xdg_toplevel commits."""

    def __init__(self) -> None:
        self.xdg_to_wl: dict[int, int] = {}
        self.toplevel_surface_ids: set[int] = set()
        self.placeholder_buffer_ids: set[int] = set()
        self.surface_attached_buffer: dict[int, int | None] = {}
        self.first_placeholder_commit_s: float | None = None
        self.first_commit_s: float | None = None
        self.first_commit_surface_id: int | None = None
        self.first_commit_buffer_id: int | None = None
        self.commit_count: int = 0

    def feed(self, arrival_s: float, line: str) -> bool:
        """Feed one timestamped WAYLAND_DEBUG line. Returns True on first real rendered commit."""
        m = _RE_SINGLE_PIXEL.search(line)
        if m:
            self.placeholder_buffer_ids.add(int(m.group(1)))
            return False
        m = _RE_XDG_SURFACE.search(line)
        if m:
            self.xdg_to_wl[int(m.group(1))] = int(m.group(2))
            return False
        m = _RE_TOPLEVEL.search(line)
        if m:
            wl = self.xdg_to_wl.get(int(m.group(1)))
            if wl is not None:
                self.toplevel_surface_ids.add(wl)
            return False
        m = _RE_ATTACH.search(line)
        if m:
            wl_id = int(m.group(1))
            self.surface_attached_buffer[wl_id] = int(m.group(2)) if m.group(2) else None
            return False
        m = _RE_COMMIT.search(line)
        if m:
            wl_id = int(m.group(1))
            buf_id = self.surface_attached_buffer.get(wl_id)
            if wl_id in self.toplevel_surface_ids and buf_id is not None:
                if buf_id in self.placeholder_buffer_ids:
                    if self.first_placeholder_commit_s is None:
                        self.first_placeholder_commit_s = arrival_s
                    return False
                self.commit_count += 1
                if self.first_commit_s is None:
                    self.first_commit_s = arrival_s
                    self.first_commit_surface_id = wl_id
                    self.first_commit_buffer_id = buf_id
                    return True
        return False


def parse_startup_trace(text: str) -> list[dict[str, Any]]:
    """Extract structured ourio_startup_trace records from stderr text."""
    records: list[dict[str, Any]] = []
    for raw in text.splitlines():
        m = _RE_TRACE.match(raw.strip())
        if m:
            records.append({
                "thread": m.group(1), "phase": m.group(2),
                "start_us": int(m.group(3)), "wall_us": int(m.group(4)), "end_us": int(m.group(5)),
            })
    return records


def parse_trace_and_wayland_lines(lines: list[tuple[float, str]]) -> dict[str, Any]:
    """Parse interleaved timestamped OURIO_STARTUP_TRACE and WAYLAND_DEBUG=client lines."""
    parser = WaylandFirstFrameParser()
    trace_lines: list[str] = []
    present_return_ms = first_commit_ms = None
    for ts_s, text in lines:
        if text.startswith("ourio_startup_trace "):
            trace_lines.append(text)
            if "phase=first_frame_present_return " in text and present_return_ms is None:
                present_return_ms = ts_s * 1000.0
        elif first_commit_ms is None and parser.feed(ts_s, text):
            first_commit_ms = ts_s * 1000.0
    return {
        "present_return_arrival_ms": present_return_ms,
        "first_frame_commit_ms": first_commit_ms,
        "records": parse_startup_trace("\n".join(trace_lines)),
    }


def _percentile(sorted_vals: list[float], pct: float) -> float:
    if len(sorted_vals) == 1:
        return sorted_vals[0]
    pos = (len(sorted_vals) - 1) * pct
    lo = int(pos)
    hi = min(lo + 1, len(sorted_vals) - 1)
    frac = pos - lo
    return sorted_vals[lo] * (1.0 - frac) + sorted_vals[hi] * frac


def summarize(values: list[float]) -> dict[str, Any]:
    """Return n, min, q1, median, q3, iqr, max for a numeric sample."""
    clean = sorted(float(v) for v in values if v is not None)
    if not clean:
        return {"n": 0, "min": None, "q1": None, "median": None, "q3": None, "iqr": None, "max": None}
    q1 = _percentile(clean, 0.25)
    q3 = _percentile(clean, 0.75)
    return {
        "n": len(clean),
        "min": clean[0],
        "q1": q1,
        "median": _percentile(clean, 0.50),
        "q3": q3,
        "iqr": q3 - q1,
        "max": clean[-1],
    }


def paired_diff_summary(a: list[float], b: list[float]) -> dict[str, Any]:
    """Summarize paired per-round differences (a[i] - b[i])."""
    return summarize([float(x) - float(y) for x, y in zip(a, b) if x is not None and y is not None])


def verify_private_compositor(env: dict[str, str] | None = None) -> tuple[str, str]:
    """Refuse any live-session Wayland socket; require a real socket inside private XDG_RUNTIME_DIR."""
    src = os.environ if env is None else env
    xrd = src.get("XDG_RUNTIME_DIR", "")
    wd = src.get("WAYLAND_DISPLAY", "")
    if not xrd or not wd:
        raise RuntimeError("XDG_RUNTIME_DIR and WAYLAND_DISPLAY must be set")
    if "/" in wd or "\\" in wd or wd in {".", ".."} or Path(wd).name != wd:
        raise RuntimeError(f"WAYLAND_DISPLAY must be a plain socket filename: {wd!r}")
    xrd_resolved = Path(xrd).resolve()
    if xrd_resolved == _RUN_USER or xrd_resolved.is_relative_to(_RUN_USER):
        raise RuntimeError(f"refusing live session XDG_RUNTIME_DIR: {xrd_resolved}")
    sock_path = xrd_resolved / wd
    if not sock_path.exists():
        raise RuntimeError(f"private Wayland socket does not exist: {sock_path}")
    sock_resolved = sock_path.resolve()
    if not sock_resolved.is_relative_to(xrd_resolved):
        raise RuntimeError(f"Wayland socket escapes private XDG_RUNTIME_DIR: {sock_resolved}")
    if sock_resolved == _RUN_USER or sock_resolved.is_relative_to(_RUN_USER):
        raise RuntimeError(f"refusing Wayland socket under /run/user: {sock_resolved}")
    st = sock_resolved.stat()
    if not stat.S_ISSOCK(st.st_mode):
        raise RuntimeError(f"WAYLAND_DISPLAY target is not a UNIX socket: {sock_resolved}")
    return str(xrd_resolved), wd


def read_loadavg_1m() -> float:
    return float(Path("/proc/loadavg").read_text(encoding="utf-8").split()[0])


def wait_for_calm_host(load_max: float, max_wait_s: float) -> tuple[float, bool]:
    """Wait until 1-min load <= load_max or max_wait_s elapses. Returns (load, timed_out)."""
    deadline = time.monotonic() + max_wait_s
    while True:
        ld = read_loadavg_1m()
        if ld <= load_max:
            return ld, False
        if time.monotonic() >= deadline:
            return ld, True
        time.sleep(5.0)


def sample_gpu_pstate() -> dict[str, str | None]:
    """Query NVIDIA GPU graphics clock and P-state via nvidia-smi if present."""
    nvsmi = shutil.which("nvidia-smi")
    if not nvsmi:
        return {"clocks_gr": None, "pstate": None}
    try:
        proc = subprocess.run(
            [nvsmi, "--query-gpu=clocks.gr,pstate", "--format=csv,noheader"],
            capture_output=True, text=True, timeout=5, check=False,
        )
        parts = [p.strip() for p in proc.stdout.strip().splitlines()[0].split(",")]
        return {"clocks_gr": parts[0], "pstate": parts[1] if len(parts) > 1 else None}
    except Exception:
        return {"clocks_gr": None, "pstate": None}


def sample_proc_threads(pid: int) -> list[dict[str, Any]]:
    """Snapshot per-thread CPU ticks and context switches from /proc/<pid>/task."""
    clk_tck = os.sysconf("SC_CLK_TCK")
    task_dir = Path(f"/proc/{pid}/task")
    out: list[dict[str, Any]] = []
    if not task_dir.is_dir():
        return out
    for entry in sorted(task_dir.iterdir(), key=lambda p: int(p.name) if p.name.isdigit() else 0):
        if not entry.name.isdigit():
            continue
        tid = int(entry.name)
        try:
            stat_txt = (entry / "stat").read_text(encoding="utf-8")
            rparen = stat_txt.rfind(")")
            comm = stat_txt[stat_txt.find("(") + 1 : rparen]
            fields = stat_txt[rparen + 2 :].split()
            utime_ms = int(fields[11]) * 1000.0 / clk_tck
            stime_ms = int(fields[12]) * 1000.0 / clk_tck
            vol_cs = nonvol_cs = 0
            for line in (entry / "status").read_text(encoding="utf-8").splitlines():
                if line.startswith("voluntary_ctxt_switches:"):
                    vol_cs = int(line.split()[1])
                elif line.startswith("nonvoluntary_ctxt_switches:"):
                    nonvol_cs = int(line.split()[1])
            out.append({
                "tid": tid, "is_main": tid == pid, "comm": comm,
                "utime_ms": round(utime_ms, 3), "stime_ms": round(stime_ms, 3),
                "cpu_ms": round(utime_ms + stime_ms, 3),
                "voluntary_ctxt_switches": vol_cs, "nonvoluntary_ctxt_switches": nonvol_cs,
            })
        except OSError:
            continue
    return out


def wait_pidfd(proc: subprocess.Popen[Any], timeout_s: float) -> tuple[int | None, float | None]:
    """Wait on child process using Linux pidfd + poll (zero polling sleep)."""
    pidfd = os.pidfd_open(proc.pid, 0)
    try:
        poller = select.poll()
        poller.register(pidfd, select.POLLIN)
        if not poller.poll(int(timeout_s * 1000)):
            return None, None
        t_exit = time.perf_counter()
        return proc.wait(timeout=5), t_exit
    finally:
        os.close(pidfd)


def terminate_group(proc: subprocess.Popen[Any], tag: str) -> None:
    """Terminate the launched process group and any tagged descendants."""
    for sig in (signal.SIGTERM, signal.SIGKILL):
        try:
            os.killpg(proc.pid, sig)
        except ProcessLookupError:
            pass
        try:
            proc.wait(timeout=1.5)
            break
        except subprocess.TimeoutExpired:
            pass
    needle = f"OURIO_BENCH_TAG={tag}".encode()
    my_pid = os.getpid()
    for sig in (signal.SIGTERM, signal.SIGKILL):
        stragglers: list[int] = []
        for name in os.listdir("/proc"):
            if not name.isdigit() or int(name) == my_pid:
                continue
            try:
                if needle in Path(f"/proc/{name}/environ").read_bytes().split(b"\0"):
                    stragglers.append(int(name))
            except OSError:
                continue
        if not stragglers:
            return
        for p in stragglers:
            try:
                os.kill(p, sig)
            except OSError:
                pass
        time.sleep(0.2)


def prepare_configs(cfg_dir: Path) -> dict[str, Path]:
    cfg_dir.mkdir(parents=True, exist_ok=True)
    out: dict[str, Path] = {}
    for key, (fname, content) in DEFAULT_CONFIGS.items():
        path = cfg_dir / fname
        if not path.exists():
            path.write_text(content, encoding="utf-8")
        out[key] = path
    return out


def resolve_binaries(args: argparse.Namespace) -> dict[str, str | None]:
    return {
        "rio": args.rio or os.environ.get("OURIO_BENCH_RIO") or shutil.which("rio"),
        "alacritty": args.alacritty or os.environ.get("OURIO_BENCH_ALACRITTY") or shutil.which("alacritty"),
        "kitty": args.kitty or os.environ.get("OURIO_BENCH_KITTY") or shutil.which("kitty"),
        "foot": args.foot or os.environ.get("OURIO_BENCH_FOOT") or shutil.which("foot"),
        "wezterm": args.wezterm or os.environ.get("OURIO_BENCH_WEZTERM") or shutil.which("wezterm-gui"),
    }


def make_run_env(
    term: str, home_dir: Path, zj_dir: Path, tmp_dir: Path,
    cfg_paths: dict[str, Path], tag: str, extra: dict[str, str] | None = None,
    base_env: dict[str, str] | None = None,
) -> dict[str, str]:
    """Build an explicit allow-listed child environment (never forwards live-session vars)."""
    xrd, wd = verify_private_compositor(base_env)
    src = os.environ if base_env is None else base_env
    env = {
        "HOME": str(home_dir),
        "XDG_CONFIG_HOME": str(home_dir / ".config"),
        "XDG_DATA_HOME": str(home_dir / ".local" / "share"),
        "XDG_CACHE_HOME": str(home_dir / ".cache"),
        "XDG_STATE_HOME": str(home_dir / ".local" / "state"),
        "XDG_RUNTIME_DIR": xrd,
        "WAYLAND_DISPLAY": wd,
        "ZELLIJ_SOCKET_DIR": str(zj_dir),
        "PATH": src.get("PATH", "/usr/bin:/bin"),
        "LANG": "C.UTF-8",
        "SHELL": "/bin/bash",
        "TMPDIR": str(tmp_dir),
        "VK_LOADER_DRIVERS_SELECT": src.get("VK_LOADER_DRIVERS_SELECT", "nvidia_icd*"),
        "__GL_SHADER_DISK_CACHE_PATH": str(home_dir / ".cache" / "nv-shaders"),
        "MESA_SHADER_CACHE_DIR": str(home_dir / ".cache" / "mesa-shaders"),
        "OURIO_BENCH_TAG": tag,
    }
    for key in ("XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_CACHE_HOME", "XDG_STATE_HOME",
                "__GL_SHADER_DISK_CACHE_PATH", "MESA_SHADER_CACHE_DIR"):
        Path(env[key]).mkdir(parents=True, exist_ok=True)
    zj_dir.mkdir(parents=True, exist_ok=True)
    os.chmod(zj_dir, 0o700)
    if term.startswith("ourio"):
        rio_cfg = Path(env["XDG_CONFIG_HOME"]) / "rio"
        rio_cfg.mkdir(parents=True, exist_ok=True)
        dst = rio_cfg / "config.toml"
        if not dst.exists():
            shutil.copy2(cfg_paths["rio"], dst)
    if extra:
        env.update(extra)
    return env


def build_argv(
    term: str, bins: dict[str, str | None], cfg_paths: dict[str, Path],
    cmd: list[str], env: dict[str, str], run_dir: Path,
) -> list[str]:
    if term == "ourio-plain":
        if not bins["rio"]:
            raise RuntimeError("rio binary not specified")
        return [bins["rio"], "--plain", "-e", *cmd]
    if term == "ourio-stack":
        if not bins["rio"]:
            raise RuntimeError("rio binary not specified")
        wrapper = run_dir / "stack-shell.sh"
        quoted = " ".join(shlex.quote(c) for c in cmd)
        wrapper.write_text(f"#!/bin/sh\nexec {quoted}\n", encoding="utf-8")
        os.chmod(wrapper, 0o755)
        env["SHELL"] = str(wrapper)
        return [bins["rio"]]
    if term == "alacritty" and bins["alacritty"]:
        return [bins["alacritty"], "--config-file", str(cfg_paths["alacritty"]), "-e", *cmd]
    if term == "kitty" and bins["kitty"]:
        return [bins["kitty"], "--config", str(cfg_paths["kitty"]), *cmd]
    if term == "foot" and bins["foot"]:
        return [bins["foot"], "--config", str(cfg_paths["foot"]), *cmd]
    if term == "wezterm" and bins["wezterm"]:
        return [bins["wezterm"], "--config-file", str(cfg_paths["wezterm"]),
                "start", "--always-new-process", "--", *cmd]
    raise RuntimeError(f"terminal unavailable or unknown: {term}")


def run_trace_phase_single(
    term: str, bins: dict[str, str | None], cfg_paths: dict[str, Path],
    home_dir: Path, zj_dir: Path, tmp_dir: Path, run_dir: Path, tag: str, timeout_s: float = 15.0,
) -> dict[str, Any]:
    """Launch Ourio with OURIO_STARTUP_TRACE=1 and WAYLAND_DEBUG=client; capture present return, external commit, and shell_ready_ms."""
    run_dir.mkdir(parents=True, exist_ok=True)
    fifo_path = run_dir / "ready.fifo"
    if fifo_path.exists():
        fifo_path.unlink()
    os.mkfifo(fifo_path, 0o600)
    fifo_fd = os.open(str(fifo_path), os.O_RDWR | os.O_NONBLOCK)
    shell_cmd = (
        f"printf 'OURIO_BENCH_PROBE_OK 0123456789\\n'; "
        f"printf '1\\n' > {shlex.quote(str(fifo_path))}; sleep 5"
    )
    env = make_run_env(term, home_dir, zj_dir, tmp_dir, cfg_paths, tag, {"OURIO_STARTUP_TRACE": "1", "WAYLAND_DEBUG": "client"})
    argv = build_argv(term, bins, cfg_paths, ["/bin/sh", "-c", shell_cmd], env, run_dir)
    ld = read_loadavg_1m()
    parser = WaylandFirstFrameParser()
    t0 = time.perf_counter()
    proc = subprocess.Popen(
        argv, env=env, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
        stderr=subprocess.PIPE, cwd=env["HOME"], start_new_session=True,
    )
    assert proc.stderr is not None
    err_fd = proc.stderr.fileno()
    os.set_blocking(err_fd, False)
    trace_lines: list[str] = []
    present_return_ms = first_commit_ms = shell_ready_ms = None
    threads_snap: list[dict[str, Any]] = []
    buf = b""
    deadline = time.monotonic() + timeout_s
    try:
        while time.monotonic() < deadline:
            watch = [err_fd] + ([fifo_fd] if shell_ready_ms is None else [])
            rlist, _, _ = select.select(watch, [], [], 0.2)
            if fifo_fd in rlist and shell_ready_ms is None:
                try:
                    if os.read(fifo_fd, 64):
                        shell_ready_ms = (time.perf_counter() - t0) * 1000.0
                except BlockingIOError:
                    pass
            if err_fd in rlist:
                chunk = os.read(err_fd, 65536)
                if not chunk:
                    break
                buf += chunk
                while b"\n" in buf:
                    raw_line, buf = buf.split(b"\n", 1)
                    ts_s = time.perf_counter() - t0
                    text = raw_line.decode("utf-8", errors="replace")
                    if text.startswith("ourio_startup_trace "):
                        trace_lines.append(text)
                        if "phase=first_frame_present_return " in text and present_return_ms is None:
                            present_return_ms = ts_s * 1000.0
                            threads_snap = sample_proc_threads(proc.pid)
                    elif first_commit_ms is None and parser.feed(ts_s, text):
                        first_commit_ms = ts_s * 1000.0
                        if not threads_snap:
                            threads_snap = sample_proc_threads(proc.pid)
            if (present_return_ms is not None and first_commit_ms is not None and shell_ready_ms is not None) or proc.poll() is not None:
                break
    finally:
        os.close(fifo_fd)
        terminate_group(proc, tag)
        try:
            rest = proc.stderr.read()
            if rest:
                buf += rest
        except OSError:
            pass
        proc.stderr.close()
    trace_lines.extend(t for t in buf.decode("utf-8", errors="replace").splitlines() if t.startswith("ourio_startup_trace "))
    full_trace = "\n".join(trace_lines)
    (run_dir / "trace.stderr").write_text(full_trace + ("\n" if full_trace else ""), encoding="utf-8")
    return {
        "term": term, "load_1m": ld, "present_return_arrival_ms": present_return_ms,
        "first_frame_commit_ms": first_commit_ms, "shell_ready_ms": shell_ready_ms,
        "records": parse_startup_trace(full_trace), "threads": threads_snap,
    }


def run_wayland_first_frame_single(
    term: str, bins: dict[str, str | None], cfg_paths: dict[str, Path],
    home_dir: Path, zj_dir: Path, tmp_dir: Path, run_dir: Path, tag: str,
    take_screenshot: Path | None = None, timeout_s: float = 15.0,
) -> dict[str, Any]:
    """Measure first real rendered xdg_toplevel commit (and separate placeholder commit)."""
    run_dir.mkdir(parents=True, exist_ok=True)
    cmd = ["/bin/sh", "-c", "printf 'OURIO_BENCH_PROBE_OK 0123456789\\n'; sleep 5"]
    env = make_run_env(term, home_dir, zj_dir, tmp_dir, cfg_paths, tag, {"WAYLAND_DEBUG": "client"})
    argv = build_argv(term, bins, cfg_paths, cmd, env, run_dir)
    ld = read_loadavg_1m()
    parser = WaylandFirstFrameParser()
    t0 = time.perf_counter()
    proc = subprocess.Popen(
        argv, env=env, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
        stderr=subprocess.PIPE, cwd=env["HOME"], start_new_session=True,
    )
    assert proc.stderr is not None
    fd = proc.stderr.fileno()
    os.set_blocking(fd, False)
    buf = b""
    matched = False
    shot_bytes: int | None = None
    debug_sample: list[str] = []
    deadline = time.monotonic() + timeout_s
    try:
        while time.monotonic() < deadline:
            rlist, _, _ = select.select([fd], [], [], 0.2)
            if rlist:
                chunk = os.read(fd, 65536)
                if not chunk:
                    break
                buf += chunk
                while b"\n" in buf:
                    raw_line, buf = buf.split(b"\n", 1)
                    ts = time.perf_counter() - t0
                    line = raw_line.decode("utf-8", errors="replace")
                    if len(debug_sample) < 2000:
                        debug_sample.append(f"{ts * 1000.0:.3f}ms {line}")
                    if parser.feed(ts, line):
                        matched = True
                        break
            if matched:
                if take_screenshot is not None:
                    take_screenshot.parent.mkdir(parents=True, exist_ok=True)
                    grim = shutil.which("grim")
                    if grim:
                        grim_env = {k: v for k, v in env.items() if k != "WAYLAND_DEBUG"}
                        subprocess.run([grim, str(take_screenshot)], env=grim_env, check=False, timeout=10)
                        if take_screenshot.exists():
                            shot_bytes = take_screenshot.stat().st_size
                break
            if proc.poll() is not None:
                break
    finally:
        terminate_group(proc, tag)
        proc.stderr.close()
    (run_dir / "wayland_debug.head.log").write_text("\n".join(debug_sample) + "\n", encoding="utf-8")
    return {
        "term": term, "load_1m": ld,
        "first_placeholder_commit_ms": (
            parser.first_placeholder_commit_s * 1000.0
            if parser.first_placeholder_commit_s is not None else None
        ),
        "first_commit_ms": (parser.first_commit_s * 1000.0) if parser.first_commit_s is not None else None,
        "toplevel_surface_ids": sorted(parser.toplevel_surface_ids),
        "first_commit_surface_id": parser.first_commit_surface_id,
        "first_commit_buffer_id": parser.first_commit_buffer_id,
        "screenshot_bytes": shot_bytes,
    }


def run_t_exit_single(
    term: str, bins: dict[str, str | None], cfg_paths: dict[str, Path],
    home_dir: Path, zj_dir: Path, tmp_dir: Path, run_dir: Path, tag: str,
    with_trace: bool = False, timeout_s: float = 30.0,
) -> dict[str, Any]:
    """Measure launch-to-exit wall time using pidfd wait (no polling)."""
    run_dir.mkdir(parents=True, exist_ok=True)
    marker = run_dir / "marker"
    if marker.exists():
        marker.unlink()
    extra = {"OURIO_STARTUP_TRACE": "1"} if with_trace and term.startswith("ourio") else None
    env = make_run_env(term, home_dir, zj_dir, tmp_dir, cfg_paths, tag, extra)
    cmd = ["/bin/sh", "-c", f": > {shlex.quote(str(marker))}"]
    argv = build_argv(term, bins, cfg_paths, cmd, env, run_dir)
    ld = read_loadavg_1m()
    stderr_path = run_dir / "exit.stderr"
    with stderr_path.open("wb") as errf:
        t0 = time.perf_counter()
        proc = subprocess.Popen(
            argv, env=env, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
            stderr=errf, cwd=env["HOME"], start_new_session=True,
        )
        rc, t1 = wait_pidfd(proc, timeout_s)
    terminate_group(proc, tag)
    records = parse_startup_trace(stderr_path.read_text(encoding="utf-8", errors="replace")) if with_trace else []
    return {
        "term": term, "load_1m": ld, "rc": rc,
        "wall_ms": ((t1 - t0) * 1000.0) if t1 is not None else None,
        "marker": marker.exists(), "records": records,
    }


def preseed_homes(
    terms: list[str], out_dir: Path, tmp_dir: Path,
    bins: dict[str, str | None], cfg_paths: dict[str, Path],
) -> None:
    """Seed each terminal's private home with one clean-exit run so caches are equal."""
    for term in terms:
        home_dir = out_dir / "homes" / term
        seed_flag = home_dir / ".preseeded"
        if seed_flag.exists():
            continue
        run_t_exit_single(
            term, bins, cfg_paths, home_dir, out_dir / "zj", tmp_dir,
            out_dir / "preseed_runs" / term, f"seed-{term}-{os.getpid()}", with_trace=False,
        )
        seed_flag.write_text("ok\n", encoding="utf-8")
        time.sleep(0.2)


def run_interleaved_batch(
    args: argparse.Namespace, mode: str, out_name: str,
    runner: Callable[[str, int, Path, Path, Path, dict[str, str | None], dict[str, Path]], dict[str, Any]],
) -> int:
    out_dir = Path(args.out_dir)
    out_dir.mkdir(parents=True, exist_ok=True)
    bins = resolve_binaries(args)
    cfg_paths = prepare_configs(out_dir / "cfg")
    tmp_dir = Path(os.environ.get("TMPDIR", str(out_dir / "tmp")))
    tmp_dir.mkdir(parents=True, exist_ok=True)
    terms = [t.strip() for t in args.terms.split(",") if t.strip()]
    preseed_homes(terms, out_dir, tmp_dir, bins, cfg_paths)
    results: list[dict[str, Any]] = []
    gpu_before = sample_gpu_pstate()
    calm_timeouts = 0
    batch_deadline = time.monotonic() + args.load_wait_s
    for i in range(-args.warmups, args.runs):
        for term in terms:
            rem = max(0.0, batch_deadline - time.monotonic())
            _, timed_out = wait_for_calm_host(args.load_max, rem)
            if timed_out:
                calm_timeouts += 1
            res = runner(term, i, out_dir / "homes" / term, out_dir / "zj", tmp_dir, bins, cfg_paths)
            res.update(round=i, warmup=i < 0, calm_gate_timed_out=timed_out, gpu=sample_gpu_pstate())
            results.append(res)
            summary_row = {k: res.get(k) for k in ("term", "round", "warmup", "load_1m",
                "present_return_arrival_ms", "first_frame_commit_ms", "shell_ready_ms",
                "first_placeholder_commit_ms", "first_commit_ms", "wall_ms", "marker",
                "screenshot_bytes") if k in res}
            summary_row["mode"] = mode
            print(json.dumps(summary_row), flush=True)
            time.sleep(0.25)
    payload = {
        "mode": mode, "gpu_before": gpu_before, "gpu_after": sample_gpu_pstate(),
        "calm_timeouts": calm_timeouts, "runs": results,
    }
    (out_dir / out_name).write_text(json.dumps(payload, indent=2), encoding="utf-8")
    return 0


def cmd_cold_warm(args: argparse.Namespace) -> int:
    out_dir = Path(args.out_dir)
    out_dir.mkdir(parents=True, exist_ok=True)
    bins = resolve_binaries(args)
    cfg_paths = prepare_configs(out_dir / "cfg")
    tmp_dir = Path(os.environ.get("TMPDIR", str(out_dir / "tmp")))
    tmp_dir.mkdir(parents=True, exist_ok=True)
    cold_runs: list[dict[str, Any]] = []
    warm_runs: list[dict[str, Any]] = []
    gpu_before = sample_gpu_pstate()
    batch_deadline = time.monotonic() + args.load_wait_s
    for i in range(args.runs):
        wait_for_calm_host(args.load_max, max(0.0, batch_deadline - time.monotonic()))
        cold_home = out_dir / "cold_homes" / f"c{i:03d}"
        if cold_home.exists():
            shutil.rmtree(cold_home)
        cold_home.mkdir(parents=True)
        res_c = run_trace_phase_single(
            "ourio-plain", bins, cfg_paths, cold_home, out_dir / "zj", tmp_dir,
            out_dir / "cold_warm_runs" / f"cold_{i:03d}", f"cw-c-{i}-{os.getpid()}",
        )
        res_c.update(round=i, kind="cold", gpu=sample_gpu_pstate())
        cold_runs.append(res_c)
        wait_for_calm_host(args.load_max, max(0.0, batch_deadline - time.monotonic()))
        res_w = run_trace_phase_single(
            "ourio-plain", bins, cfg_paths, cold_home, out_dir / "zj", tmp_dir,
            out_dir / "cold_warm_runs" / f"warm_{i:03d}", f"cw-w-{i}-{os.getpid()}",
        )
        res_w.update(round=i, kind="warm", gpu=sample_gpu_pstate())
        warm_runs.append(res_w)
        print(json.dumps({"mode": "cold-warm", "round": i,
            "cold_commit_ms": res_c["first_frame_commit_ms"], "warm_commit_ms": res_w["first_frame_commit_ms"]}), flush=True)
        time.sleep(0.25)
    payload = {
        "mode": "cold-warm", "gpu_before": gpu_before, "gpu_after": sample_gpu_pstate(),
        "cold": cold_runs, "warm": warm_runs,
    }
    (out_dir / "cold_warm.json").write_text(json.dumps(payload, indent=2), encoding="utf-8")
    return 0


def cmd_check_quiet(args: argparse.Namespace) -> int:
    out_dir = Path(args.out_dir)
    out_dir.mkdir(parents=True, exist_ok=True)
    bins = resolve_binaries(args)
    cfg_paths = prepare_configs(out_dir / "cfg")
    tmp_dir = Path(os.environ.get("TMPDIR", str(out_dir / "tmp")))
    tmp_dir.mkdir(parents=True, exist_ok=True)
    run_dir = out_dir / "check_quiet"
    res = run_t_exit_single(
        "ourio-plain", bins, cfg_paths, out_dir / "homes" / "check-quiet-isolated",
        out_dir / "zj", tmp_dir, run_dir, f"quiet-{os.getpid()}", with_trace=False,
    )
    stderr_txt = (run_dir / "exit.stderr").read_text(encoding="utf-8", errors="replace")
    trace_lines = parse_startup_trace(stderr_txt)
    ok = res["marker"] and res["rc"] == 0 and len(trace_lines) == 0 and stderr_txt.strip() == ""
    print(json.dumps({"mode": "check-quiet", "ok": ok, "rc": res["rc"], "marker": res["marker"],
        "stderr_bytes": len(stderr_txt.encode("utf-8")), "trace_lines": len(trace_lines)}), flush=True)
    return 0 if ok else 1


def build_parser() -> argparse.ArgumentParser:
    p = argparse.ArgumentParser(description="Ourio start-up latency and phase benchmark harness.")
    p.add_argument("--out-dir", default=tempfile.gettempdir())
    for opt in ("--rio", "--alacritty", "--kitty", "--foot", "--wezterm"):
        p.add_argument(opt, default=None)
    p.add_argument("--load-max", type=float, default=12.0)
    p.add_argument("--load-wait-s", type=float, default=2700.0)
    sub = p.add_subparsers(dest="subcmd", required=True)
    for name, default_terms in (
        ("trace-phases", "ourio-plain,ourio-stack"),
        ("first-frame", "ourio-plain,ourio-stack,alacritty,kitty,foot"),
        ("t-exit", "ourio-plain,ourio-stack,alacritty,kitty,foot"),
    ):
        sp = sub.add_parser(name)
        sp.add_argument("--terms", default=default_terms)
        sp.add_argument("--runs", type=int, default=20)
        sp.add_argument("--warmups", type=int, default=2)
        if name == "t-exit":
            sp.add_argument("--with-trace", action="store_true")
    sp_cw = sub.add_parser("cold-warm")
    sp_cw.add_argument("--runs", type=int, default=5)
    sub.add_parser("check-quiet")
    return p


def main(argv: list[str] | None = None) -> int:
    args = build_parser().parse_args(argv)
    # Validate private Wayland socket upfront before creating directories or waiting.
    verify_private_compositor()
    out_dir = Path(args.out_dir)
    if args.subcmd == "trace-phases":
        return run_interleaved_batch(
            args, "trace-phases", "trace_phases.json",
            lambda term, i, home, zj, tmp, bins, cfgs: run_trace_phase_single(
                term, bins, cfgs, home, zj, tmp, out_dir / "trace_runs" / term / f"r{i:03d}",
                f"tr-{term}-{i}-{os.getpid()}",
            ),
        )
    if args.subcmd == "first-frame":
        return run_interleaved_batch(
            args, "first-frame", "first_frame.json",
            lambda term, i, home, zj, tmp, bins, cfgs: run_wayland_first_frame_single(
                term, bins, cfgs, home, zj, tmp, out_dir / "first_frame_runs" / term / f"r{i:03d}",
                f"ff-{term}-{i}-{os.getpid()}",
                take_screenshot=(out_dir / "screenshots" / f"{term}.png") if i == 0 else None,
            ),
        )
    if args.subcmd == "t-exit":
        return run_interleaved_batch(
            args, "t-exit", "t_exit.json",
            lambda term, i, home, zj, tmp, bins, cfgs: run_t_exit_single(
                term, bins, cfgs, home, zj, tmp, out_dir / "t_exit_runs" / term / f"r{i:03d}",
                f"ex-{term}-{i}-{os.getpid()}", with_trace=args.with_trace,
            ),
        )
    if args.subcmd == "cold-warm":
        return cmd_cold_warm(args)
    if args.subcmd == "check-quiet":
        return cmd_check_quiet(args)
    return 2


if __name__ == "__main__":
    sys.exit(main())
