#!/usr/bin/env python3
"""Zellij start probe for OUR-040 Slice 0 (Python stdlib only, measurement only).

Starts Zellij in a bare PTY the way Ourio's stack mode does (`zellij --config-dir
<dir>`), classifies the terminal queries it writes, answers them from a fixed
table, and can hold every reply from the first main-thread-only query on until
one instant T after spawn (the reply fence of plan section 1.6), with one resize
at T. A helper running as the pane's shell reports when the shell started, how
many bytes reached its input that nobody typed, and which colours and pixel
sizes Zellij reports to it.

Privacy: stored data is labels, counts and numbers only; bytes read from the PTY
are classified and dropped, never written or printed. Every directory is private
(never under /run/user); every process started carries a tag in its environment
and is killed and verified gone after each run.
"""

from __future__ import annotations

import sys

sys.dont_write_bytecode = True

import argparse
import fcntl
import json
import math
import os
import pty
import re
import select
import shlex
import shutil
import signal
import stat
import struct
import subprocess
import termios
import time
from pathlib import Path
from typing import Any, NamedTuple

sys.path.insert(0, str(Path(__file__).resolve().parent))
from ourio_zellij_probe_stats import (  # noqa: E402,F401  (re-exported for callers and tests)
    REQUIRED_ARMS, ac0_verdict, build_summary, predicted_gain, summarize,
)

MAIN_THREAD_ONLY = frozenset({"text_area_px", "clipboard_load", "graphics_geometry"})
FOREGROUND = (0x12, 0x34, 0x56)
BACKGROUND = (0xAB, 0xCD, 0xEF)
PRIVATE_MODE_STATE = {2026: 2, 2027: 1}
ZELLIJ_CONFIG = "show_startup_tips false\n"  # same text as ourio-stack's managed default
PANE_QUERIES = b"\x1b]10;?\x1b\\\x1b]11;?\x1b\\\x1b[14t\x1b[16t\x1b[18t\x1b[c"
MAX_PENDING = 65536
MAX_SOCKET_DIR_BYTES = 64
TAG_VAR = "OURIO_PROBE_TAG"
LISTEN_VAR = "OURIO_PROBE_LISTEN_UNTIL"
_STRING_KINDS = {0x5D: "osc", 0x50: "dcs", 0x5F: "apc", 0x5E: "pm", 0x58: "sos"}
_RE_COLOUR = re.compile(rb"\x1b\]1([01]);rgb:([0-9a-fA-F]{1,4})/([0-9a-fA-F]{1,4})/([0-9a-fA-F]{1,4})")
_RE_WINDOW = re.compile(rb"\x1b\[([468]);(\d+);(\d+)t")
_RE_DA1 = re.compile(rb"\x1b\[\?[\d;]*c")


class Query(NamedTuple):
    """One classified terminal query: a class name and an optional number."""

    name: str
    arg: int | None
    main_thread_only: bool


class Arm(NamedTuple):
    """One probe arm: when held replies are released, when the resize is sent."""

    hold_ms: float | None
    resize_ms: float | None
    typed: bytes = b""
    background: bool = False


ARMS: dict[str, Arm] = {
    "immediate": Arm(None, None),
    "today": Arm(None, 4.0),
    "212": Arm(212.0, 212.0),
    "500": Arm(500.0, 500.0),
    "1000": Arm(1000.0, 1000.0),
    "2000": Arm(2000.0, 2000.0),
    "1000-noresize": Arm(1000.0, None),  # control: late replies alone, no resize to re-ask
    "never": Arm(math.inf, None),  # control: the colour and size check must fail
    "typed": Arm(None, None, typed=b"xyz"),  # control: the stray counter must see 3 bytes
    "background": Arm(None, None, background=True),  # server start without a client
}


def arm_for(name: str) -> Arm:
    """Look up an arm; `<ms>` holds and resizes at that time, `resize-<ms>` only resizes."""
    ms = name.removeprefix("resize-")
    if name not in ARMS and not ms.isdigit():
        raise RuntimeError(f"unknown arm: {name}")
    return ARMS.get(name) or Arm(None if ms != name else float(ms), float(ms))


def event_order(resize_first: bool) -> tuple[str, str]:
    """Order of the two events of instant T: held replies first unless asked otherwise."""
    return ("resize", "release") if resize_first else ("release", "resize")


def _scan(buf: bytes, start: int) -> tuple[int | None, str | None, bytes]:
    """Scan one escape sequence at `start`. Returns (end, kind, body); end None = incomplete."""
    n = len(buf)
    if start + 1 >= n:
        return None, None, b""
    lead = buf[start + 1]
    if lead == 0x5B:  # CSI
        k = start + 2
        while k < n and 0x20 <= buf[k] <= 0x3F:
            k += 1
        if k >= n:
            return None, None, b""
        if 0x40 <= buf[k] <= 0x7E:
            return k + 1, "csi", buf[start + 2 : k + 1]
        return k, None, b""
    kind = _STRING_KINDS.get(lead)
    if kind is None:
        return start + 2, None, b""
    esc = buf.find(b"\x1b", start + 2)
    bel = buf.find(b"\x07", start + 2) if kind == "osc" else -1
    if bel >= 0 and (esc < 0 or bel < esc):
        return bel + 1, kind, buf[start + 2 : bel]
    if esc < 0 or esc + 1 >= n:
        return None, None, b""
    if buf[esc + 1] == 0x5C:
        return esc + 2, kind, buf[start + 2 : esc]
    return esc, None, b""


def _query(name: str, arg: int | None = None) -> Query:
    return Query(name, arg, name in MAIN_THREAD_ONLY)


def _classify_csi(body: bytes) -> Query | None:
    params, final = body[:-1], body[-1:]
    if final == b"t":
        name = {b"14": "text_area_px", b"16": "cell_px", b"18": "size_cells"}.get(params)
        return _query(name) if name else None
    if final == b"c":
        name = {b"": "primary", b"0": "primary", b">": "secondary", b">0": "secondary"}.get(params)
        return _query(f"{name}_device_attributes") if name else None
    if final == b"p" and params.endswith(b"$"):
        num = params[:-1]
        if num.startswith(b"?") and num[1:].isdigit():
            return _query(f"private_mode_{int(num[1:])}", int(num[1:]))
        return _query(f"ansi_mode_{int(num)}", int(num)) if num.isdigit() else None
    if final == b"n":
        name = {b"?996": "colour_scheme", b"5": "device_status", b"6": "cursor_position"}.get(params)
        return _query(name) if name else None
    if final == b"u" and params == b"?":
        return _query("keyboard_mode")
    if final == b"q" and params in (b">", b">0"):
        return _query("terminal_version")
    if final == b"S" and params == b"?2;1;0":
        return _query("graphics_geometry")
    return None


def _classify_string(kind: str, body: bytes) -> Query | None:
    if kind == "osc":
        parts = body.split(b";")
        if parts[-1] != b"?":
            return None
        name = {b"10": "foreground_colour", b"11": "background_colour", b"12": "cursor_colour",
                b"7501": "program_status"}.get(parts[0])
        if name and len(parts) == 2:
            return _query(name)
        if parts[0] == b"4" and len(parts) == 3 and parts[1].isdigit():
            return _query("palette_colour", int(parts[1]))
        return _query("clipboard_load") if parts[0] == b"52" and len(parts) == 3 else None
    if kind == "apc" and body.startswith(b"G"):
        control = body[1:].split(b";", 1)[0].split(b",")
        if b"a=q" in control:
            ids = [int(c[2:]) for c in control if c.startswith(b"i=") and c[2:].isdigit()]
            return _query("kitty_graphics", ids[0] if ids else None)
    if kind == "dcs":
        name = "termcap" if body.startswith(b"+q") else "status_string" if body.startswith(b"$q") else None
        return _query(name) if name else None
    return None


class QueryClassifier:
    """Incremental classifier of the queries in a terminal output stream."""

    def __init__(self) -> None:
        self._pending = b""
        self.bytes_seen = 0
        self.sync_output_sets = 0

    def feed(self, data: bytes) -> list[Query]:
        """Feed one read; return the queries completed by it, in wire order."""
        self.bytes_seen += len(data)
        buf = self._pending + data
        self._pending = b""
        out: list[Query] = []
        pos = 0
        while True:
            start = buf.find(b"\x1b", pos)
            if start < 0:
                break
            end, kind, body = _scan(buf, start)
            if end is None:
                if len(buf) - start <= MAX_PENDING:
                    self._pending = buf[start:]
                break
            query = None
            if kind == "csi":
                query = _classify_csi(body)
                self.sync_output_sets += body == b"?2026h"
            elif kind is not None:
                query = _classify_string(kind, body)
            if query is not None:
                out.append(query)
            pos = end
        return out


class ReplyTable:
    """The fixed answers of the probe, modelled on the forms Ourio's terminal core sends."""

    def __init__(self, rows: int, cols: int, cell_h: int, cell_w: int) -> None:
        self.rows, self.cols, self.cell_h, self.cell_w = rows, cols, cell_h, cell_w

    def resize(self, rows: int, cols: int) -> None:
        self.rows, self.cols = rows, cols

    def winsize(self) -> bytes:
        return struct.pack("HHHH", self.rows, self.cols, self.cols * self.cell_w, self.rows * self.cell_h)

    def reply(self, query: Query) -> bytes | None:
        """Answer one query, or None for the classes Ourio leaves unanswered."""
        name = query.name
        if name == "text_area_px":
            return b"\x1b[4;%d;%dt" % (self.rows * self.cell_h, self.cols * self.cell_w)
        if name == "cell_px":
            return b"\x1b[6;%d;%dt" % (self.cell_h, self.cell_w)
        if name == "size_cells":
            return b"\x1b[8;%d;%dt" % (self.rows, self.cols)
        if name in ("foreground_colour", "background_colour"):
            code, rgb = (10, FOREGROUND) if name == "foreground_colour" else (11, BACKGROUND)
            return b"\x1b]%d;rgb:%02x%02x/%02x%02x/%02x%02x\x1b\\" % (
                code, rgb[0], rgb[0], rgb[1], rgb[1], rgb[2], rgb[2])
        if name.startswith("private_mode_") and query.arg is not None:
            return b"\x1b[?%d;%d$y" % (query.arg, PRIVATE_MODE_STATE.get(query.arg, 0))
        if name == "kitty_graphics" and query.arg is not None:
            return b"\x1b_Gi=%d;OK\x1b\\" % query.arg
        return {
            "primary_device_attributes": b"\x1b[?62;4;6;22;52c",
            "secondary_device_attributes": b"\x1b[>0;0;1c",
            "device_status": b"\x1b[0n",
            "cursor_position": b"\x1b[1;1R",
            "keyboard_mode": b"\x1b[?0u",
            "terminal_version": b"\x1bP>|ourio-probe\x1b\\",
        }.get(name)


class HoldScheduler:
    """Holds replies from the first main-thread-only query on until `hold_ms` after spawn."""

    def __init__(self, hold_ms: float | None) -> None:
        self.hold_ms = hold_ms
        self.held_count = 0
        self.fence_up_at_ms: float | None = None
        self.released_at_ms: float | None = None
        self._holding = False
        self._queue: list[bytes] = []

    def on_query(self, now_ms: float, query: Query, reply: bytes | None) -> list[bytes]:
        """Return the replies to write now; a held reply is queued in arrival order."""
        if (self.hold_ms is not None and not self._holding and self.released_at_ms is None
                and query.main_thread_only and now_ms < self.hold_ms):
            self._holding = True
            self.fence_up_at_ms = now_ms
        if self._holding:
            if reply is not None:
                self._queue.append(reply)
                self.held_count += 1
            return []
        return [reply] if reply is not None else []

    def release_due(self, now_ms: float) -> bool:
        return self.hold_ms is not None and self.released_at_ms is None and now_ms >= self.hold_ms

    def release(self, now_ms: float) -> list[bytes]:
        """Release every held reply once, in the order the queries arrived."""
        if self.released_at_ms is not None:
            return []
        self.released_at_ms = now_ms
        self._holding = False
        queue, self._queue = self._queue, []
        return queue


def _stray_class(kind: str | None, body: bytes) -> str:
    if kind == "csi":
        params, final = body[:-1], body[-1:]
        if final == b"t":
            return "window_report"
        if final == b"c" and params[:1] in (b"?", b">"):
            return "device_attributes"
        if final == b"y" and params.endswith(b"$"):
            return "mode_report"
        return {b"R": "cursor_report", b"n": "status_report", b"u": "keyboard_report"}.get(final, "other_sequence")
    if kind == "osc" and body.split(b";")[0] in (b"4", b"10", b"11", b"12"):
        return "colour_report"
    return "graphics_report" if kind == "apc" and body.startswith(b"G") else "other_sequence"


def count_stray_bytes(data: bytes) -> dict[str, Any]:
    """Count input nobody typed: total bytes, complete sequences by class, other bytes singly."""
    classes: dict[str, int] = {}
    pos = 0
    while pos < len(data):
        end, kind, body = _scan(data, pos) if data[pos] == 0x1B else (None, None, b"")
        if end is None or kind is None:
            classes["other"] = classes.get("other", 0) + 1
            pos += 1
            continue
        name = _stray_class(kind, body)
        classes[name] = classes.get(name, 0) + 1
        pos = end
    return {"bytes": len(data), "classes": classes}


def parse_pane_replies(data: bytes) -> dict[str, Any]:
    """Parse what Zellij answered to the pane's colour and size queries (numbers only)."""
    out: dict[str, Any] = {"foreground": None, "background": None, "text_area_px": None,
                           "cell_px": None, "size_cells": None, "sentinel": bool(_RE_DA1.search(data))}
    for m in _RE_COLOUR.finditer(data):
        rgb = [int(h, 16) * 255 // (16 ** len(h) - 1) for h in m.groups()[1:]]
        out["foreground" if m.group(1) == b"0" else "background"] = rgb
    for m in _RE_WINDOW.finditer(data):
        key = {b"4": "text_area_px", b"6": "cell_px", b"8": "size_cells"}[m.group(1)]
        out[key] = [int(m.group(2)), int(m.group(3))]
    return out


def check_pane(pane: dict[str, Any] | None, table: ReplyTable) -> dict[str, bool]:
    """Compare the pane's colours and pixel sizes with the probe's table.

    Zellij forwards a pane's colour and pixel queries to the host terminal, so those
    answers are the table's own (the host's whole text area). The pixel size Zellij
    keeps itself is the one in the pane's PTY window size: rows, columns, x and y pixels.
    `resize_applied` says whether the pane is as wide as the terminal is now.
    """
    if not pane:
        return {"colours_ok": False, "pixel_size_ok": False, "resize_applied": False}
    colours = pane.get("foreground") == list(FOREGROUND) and pane.get("background") == list(BACKGROUND)
    ws = pane.get("winsize")
    pixels = bool(
        ws and pane.get("cell_px") == [table.cell_h, table.cell_w]
        and pane.get("text_area_px") == [table.rows * table.cell_h, table.cols * table.cell_w]
        and ws[2:] == [ws[1] * table.cell_w, ws[0] * table.cell_h]
    )
    return {"colours_ok": colours, "pixel_size_ok": pixels, "resize_applied": bool(ws and ws[1] == table.cols)}


def check_private_dir(path: Path) -> Path:
    """Refuse a live-session directory, a path too long for a UNIX socket below it, or an
    existing directory that another user owns or that group or others can enter."""
    resolved = Path(path).resolve()
    run_user = Path("/run/user")
    if resolved == run_user or resolved.is_relative_to(run_user):
        raise RuntimeError("refusing a directory under /run/user")
    if len(os.fsencode(resolved)) > MAX_SOCKET_DIR_BYTES:
        raise RuntimeError(f"socket directory path longer than {MAX_SOCKET_DIR_BYTES} bytes")
    if resolved.exists():
        info = resolved.stat()
        if not stat.S_ISDIR(info.st_mode) or info.st_uid != os.geteuid() or info.st_mode & 0o077:
            raise RuntimeError("socket directory must be a directory of this user with mode 0700")
    return resolved


def resolve_zellij(arg: str | None) -> str:
    """Absolute path of the Zellij binary (the child changes directory before it execs)."""
    found = shutil.which(arg or "zellij")
    if not found:
        raise RuntimeError("zellij not found or not executable; nothing is installed by this probe")
    return str(Path(found).resolve())


def reap(pid: int, timeout_s: float) -> bool:
    """Collect one child without blocking for ever: wait, then SIGKILL and wait once more."""
    for final in (False, True):
        deadline = time.monotonic() + timeout_s
        while True:
            try:
                if os.waitpid(pid, os.WNOHANG)[0] == pid:
                    return True
            except ChildProcessError:
                return True
            if time.monotonic() >= deadline:
                break
            time.sleep(0.01)
        if not final:
            try:
                os.kill(pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
    return False


def tagged_pids(tag: str) -> list[int]:
    """Processes whose environment carries this probe tag (never this process)."""
    needle = f"{TAG_VAR}={tag}".encode()
    found = []
    for name in os.listdir("/proc"):
        if name.isdigit() and int(name) != os.getpid():
            try:
                if needle in Path(f"/proc/{name}/environ").read_bytes().split(b"\0"):
                    found.append(int(name))
            except OSError:
                continue
    return found


def kill_tagged(tag: str) -> list[int]:
    """Stop every process of one run (client, server, pane); return what is still alive."""
    for sig in (signal.SIGTERM, signal.SIGKILL, signal.SIGKILL):
        pids = tagged_pids(tag)
        if not pids:
            return []
        for pid in pids:
            try:
                os.kill(pid, sig)
            except OSError:
                pass
        time.sleep(0.25)
    return tagged_pids(tag)


def _find_socket(sock_dir: Path) -> bool:
    try:
        for sub in os.scandir(sock_dir):
            entries = os.scandir(sub.path) if sub.is_dir(follow_symlinks=False) else [sub]
            if any(stat.S_ISSOCK(e.stat(follow_symlinks=False).st_mode) for e in entries):
                return True
    except OSError:
        pass
    return False


def cmd_pane(args: argparse.Namespace) -> int:
    """Run as the pane's shell: count input nobody typed, then ask Zellij for colours and sizes."""
    until = float(os.environ.get(LISTEN_VAR, "0"))
    mode = termios.tcgetattr(0)
    mode[3] &= ~(termios.ICANON | termios.ECHO | termios.ISIG)
    mode[0] &= ~(termios.ICRNL | termios.IXON)
    termios.tcsetattr(0, termios.TCSANOW, mode)  # TCSANOW keeps input that already arrived
    data = b""
    while (left := until - time.monotonic()) > 0:
        if select.select([0], [], [], left)[0]:
            data += os.read(0, 65536)
    os.write(1, PANE_QUERIES)
    reply = b""
    deadline = time.monotonic() + 1.5
    while time.monotonic() < deadline and not _RE_DA1.search(reply):
        if select.select([0], [], [], 0.05)[0]:
            reply += os.read(0, 65536)
    pane = parse_pane_replies(reply)
    pane["winsize"] = list(struct.unpack("HHHH", fcntl.ioctl(0, termios.TIOCGWINSZ, bytes(8))))
    pane["stray"] = count_stray_bytes(data)
    tmp = Path(args.out + ".tmp")
    tmp.write_text(json.dumps(pane), encoding="utf-8")
    tmp.rename(args.out)
    while True:
        signal.pause()


def _run_env(ctx: dict[str, Any], sock_dir: Path, shell: Path, tag: str, listen_until: float) -> dict[str, str]:
    home = ctx["out_dir"] / "home"
    env = {
        "HOME": str(home), "XDG_CONFIG_HOME": str(home / ".config"),
        "XDG_DATA_HOME": str(home / ".local" / "share"), "XDG_CACHE_HOME": str(home / ".cache"),
        "XDG_STATE_HOME": str(home / ".local" / "state"), "XDG_RUNTIME_DIR": str(ctx["out_dir"] / "rt"),
        "ZELLIJ_SOCKET_DIR": str(sock_dir), "TMPDIR": str(ctx["out_dir"] / "tmp"),
        "PATH": "/usr/bin:/bin", "LANG": "C.UTF-8", "SHELL": str(shell),
        "TERM": "xterm-256color", "COLORTERM": "truecolor", "TERM_PROGRAM": "rio",
        "OURIO_STACK_MODE": "degraded-no-atuin", TAG_VAR: tag, LISTEN_VAR: repr(listen_until),
    }
    for key in ("HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_CACHE_HOME", "XDG_STATE_HOME",
                "XDG_RUNTIME_DIR", "TMPDIR", "ZELLIJ_SOCKET_DIR"):
        Path(env[key]).mkdir(parents=True, exist_ok=True)
        os.chmod(env[key], 0o700)
    return env


def _prepare_run(ctx: dict[str, Any], arm_name: str, seq: int, tag: str, listen_s: float):
    run_dir = ctx["out_dir"] / "runs" / arm_name / f"s{seq:04d}"
    run_dir.mkdir(parents=True, exist_ok=True)
    sock_dir = check_private_dir(ctx["socket_root"] / f"{seq:04d}")
    fifo, pane_out, shell = run_dir / "ready.fifo", run_dir / "pane.json", run_dir / "pane-shell.sh"
    os.mkfifo(fifo, 0o600)
    shell.write_text(
        f"#!/bin/sh\nprintf '1\\n' > {shlex.quote(str(fifo))}\n"
        f"exec {shlex.quote(sys.executable)} -B {shlex.quote(str(Path(__file__).resolve()))} "
        f"pane --out {shlex.quote(str(pane_out))}\n", encoding="utf-8")
    os.chmod(shell, 0o700)
    env = _run_env(ctx, sock_dir, shell, tag, time.monotonic() + listen_s)
    return sock_dir, fifo, pane_out, env


def run_background(ctx: dict[str, Any], seq: int, tag: str) -> dict[str, Any]:
    """Start only the Zellij server (`attach --create-background`): no terminal, no client."""
    sock_dir, fifo, _, env = _prepare_run(ctx, "background", seq, tag, 0.0)
    fifo_fd = os.open(fifo, os.O_RDWR | os.O_NONBLOCK)
    argv = [ctx["zellij"], "--config-dir", str(ctx["config_dir"]), "attach", "--create-background", f"p{seq}"]
    t0 = time.perf_counter()
    proc = subprocess.Popen(argv, env=env, cwd=env["HOME"], stdin=subprocess.DEVNULL,
                            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, start_new_session=True)
    out: dict[str, Any] = {"server_ready_ms": None, "command_return_ms": None, "server_only_shell_ms": None}
    deadline = time.monotonic() + 6.0
    while time.monotonic() < deadline and None in out.values():
        if select.select([fifo_fd], [], [], 0.001)[0] and out["server_only_shell_ms"] is None:
            os.read(fifo_fd, 64)
            out["server_only_shell_ms"] = (time.perf_counter() - t0) * 1000.0
        if out["server_ready_ms"] is None and _find_socket(sock_dir):
            out["server_ready_ms"] = (time.perf_counter() - t0) * 1000.0
        if out["command_return_ms"] is None and proc.poll() is not None:
            out["command_return_ms"] = (time.perf_counter() - t0) * 1000.0
    os.close(fifo_fd)
    out["leftover_processes"] = len(kill_tagged(tag))
    out["child_reaped"] = reap(proc.pid, 5.0)
    proc.returncode = -1  # collected by reap(); Popen must not wait again
    return out


def run_single(ctx: dict[str, Any], arm_name: str, seq: int) -> dict[str, Any]:
    """One probe run of one arm; returns labels, counts and timings only."""
    arm = arm_for(arm_name)
    tag = f"{ctx['tag']}-{seq}"
    if arm.background:
        return run_background(ctx, seq, tag)
    listen_s = max([t for t in (arm.hold_ms, arm.resize_ms) if t and math.isfinite(t)], default=0.0) / 1000.0 + 2.0
    sock_dir, fifo, pane_out, env = _prepare_run(ctx, arm_name, seq, tag, listen_s)
    table = ReplyTable(ctx["rows"], ctx["cols"], ctx["cell_h"], ctx["cell_w"])
    sched, clf = HoldScheduler(arm.hold_ms), QueryClassifier()
    fifo_fd = os.open(fifo, os.O_RDWR | os.O_NONBLOCK)
    master, slave = pty.openpty()
    fcntl.ioctl(master, termios.TIOCSWINSZ, table.winsize())
    argv = [ctx["zellij"], "--config-dir", str(ctx["config_dir"])]
    t0 = time.perf_counter()
    pid = os.fork()
    if pid == 0:
        try:
            os.setsid()
            fcntl.ioctl(slave, termios.TIOCSCTTY, 0)
            for fd in (0, 1, 2):
                os.dup2(slave, fd)
            os.closerange(3, 256)
            os.chdir(env["HOME"])
            os.execve(argv[0], argv, env)
        finally:
            os._exit(127)
    os.close(slave)
    res: dict[str, Any] = {
        "zellij_spawn_to_shell_ms": None, "server_ready_ms": None, "first_output_ms": None,
        "first_query_ms": None, "first_main_thread_query_ms": None, "first_reply_ms": None,
        "bytes_before_first_reply": None, "bytes_before_release": None, "bytes_before_shell": None,
        "release_ms": None, "resize_ms": None, "typed_ms": None, "query_classes": [],
        "queries_before_first_reply": None, "replies_written": 0,
    }

    def now_ms() -> float:
        return (time.perf_counter() - t0) * 1000.0

    def write(replies: list[bytes]) -> None:
        if replies:
            if res["first_reply_ms"] is None:
                res["first_reply_ms"] = now_ms()
                res["bytes_before_first_reply"] = clf.bytes_seen
                res["queries_before_first_reply"] = len(res["query_classes"])
            os.write(master, b"".join(replies))
            res["replies_written"] += len(replies)

    deadline = time.monotonic() + listen_s + 4.0
    alive = True
    while alive and time.monotonic() < deadline and not pane_out.exists():
        now = now_ms()
        waits = [20.0 if res["server_ready_ms"] is not None else 1.0]
        if sched.hold_ms is not None and sched.released_at_ms is None and math.isfinite(sched.hold_ms):
            waits.append(sched.hold_ms - now)
        if arm.resize_ms is not None and res["resize_ms"] is None:
            waits.append(arm.resize_ms - now)
        readable = select.select([master, fifo_fd], [], [], max(0.0, min(waits)) / 1000.0)[0]
        if fifo_fd in readable and res["zellij_spawn_to_shell_ms"] is None and os.read(fifo_fd, 64):
            res["zellij_spawn_to_shell_ms"] = now_ms()
            res["bytes_before_shell"] = clf.bytes_seen
        if master in readable:
            try:
                chunk = os.read(master, 65536)
            except OSError:
                chunk = b""
            alive = bool(chunk)
            now = now_ms()
            if alive and res["first_output_ms"] is None:
                res["first_output_ms"] = now
            for query in clf.feed(chunk):
                res["query_classes"].append(query.name)
                if res["first_query_ms"] is None:
                    res["first_query_ms"] = now
                if query.main_thread_only and res["first_main_thread_query_ms"] is None:
                    res["first_main_thread_query_ms"] = now
                write(sched.on_query(now, query, table.reply(query)))
        now = now_ms()
        for step in event_order(ctx["resize_first"]):
            if step == "release" and sched.release_due(now):
                res["bytes_before_release"] = clf.bytes_seen
                write(sched.release(now))
                res["release_ms"] = sched.released_at_ms
            if step == "resize" and arm.resize_ms is not None and res["resize_ms"] is None and now >= arm.resize_ms:
                table.resize(ctx["rows_after"], ctx["cols_after"])
                fcntl.ioctl(master, termios.TIOCSWINSZ, table.winsize())
                res["resize_ms"] = now_ms()
        if (arm.typed and res["typed_ms"] is None and res["zellij_spawn_to_shell_ms"] is not None
                and now >= res["zellij_spawn_to_shell_ms"] + 500.0):
            os.write(master, arm.typed)
            res["typed_ms"] = now_ms()
        if res["server_ready_ms"] is None and _find_socket(sock_dir):
            res["server_ready_ms"] = now_ms()
    pane = None
    if pane_out.exists():
        pane = json.loads(pane_out.read_text(encoding="utf-8"))
    res["leftover_processes"] = len(kill_tagged(tag))
    os.close(master)
    os.close(fifo_fd)
    res["child_reaped"] = reap(pid, 5.0)
    shell_ms, server_ms = res["zellij_spawn_to_shell_ms"], res["server_ready_ms"]
    res.update(check_pane(pane, table))
    res.update(
        attach_to_shell_ms=(shell_ms - server_ms) if shell_ms is not None and server_ms is not None else None,
        bytes_total=clf.bytes_seen, sync_output_sets=clf.sync_output_sets, replies_held=sched.held_count, fence_up_ms=sched.fence_up_at_ms,
        pane=pane, pane_result=pane is not None,
        stray_reply_bytes_in_pane=pane["stray"]["bytes"] if pane else None,
    )
    return res


def wait_for_calm_host(load_max: float, max_wait_s: float) -> tuple[float, bool]:
    """Wait until the 1-minute load is at most load_max; returns (load, timed_out)."""
    deadline = time.monotonic() + max_wait_s
    while True:
        load = float(Path("/proc/loadavg").read_text(encoding="utf-8").split()[0])
        if load <= load_max or time.monotonic() >= deadline:
            return load, load > load_max
        time.sleep(5.0)


def cmd_run(args: argparse.Namespace) -> int:
    out_dir = Path(args.out_dir).resolve()
    if out_dir.is_relative_to(Path("/run/user")):
        raise RuntimeError("refusing an output directory under /run/user")
    zellij = resolve_zellij(args.zellij)
    socket_root = Path(args.socket_root)
    socket_root.mkdir(mode=0o700, parents=True, exist_ok=True)
    config_dir = out_dir / "zellij-config"
    config_dir.mkdir(parents=True, exist_ok=True)
    (config_dir / "config.kdl").write_text(ZELLIJ_CONFIG, encoding="utf-8")
    version = subprocess.run([zellij, "--version"], capture_output=True, text=True, check=False,
                             env={"PATH": "/usr/bin:/bin", "HOME": str(out_dir / "home")}).stdout.strip()
    ctx = {
        "out_dir": out_dir, "socket_root": check_private_dir(socket_root), "zellij": zellij,
        "config_dir": config_dir, "tag": f"zsp-{os.getpid()}", "rows": args.rows, "cols": args.cols,
        "cell_h": args.cell_h, "cell_w": args.cell_w, "rows_after": args.rows_after,
        "cols_after": args.cols_after, "resize_first": args.resize_first,
    }
    arms = [a for a in args.arms.split(",") if a]
    controls = [a for a in args.controls.split(",") if a]
    specs = {name: arm_for(name) for name in arms + controls}
    runs: list[dict[str, Any]] = []
    batch_deadline = time.monotonic() + args.load_wait_s
    seq = 0
    for rnd in range(-args.warmups, args.runs):
        order = arms[rnd % len(arms):] + arms[:rnd % len(arms)]
        for name in order + (controls if 0 <= rnd < args.control_runs else []):
            load, timed_out = wait_for_calm_host(args.load_max, max(0.0, batch_deadline - time.monotonic()))
            seq += 1
            res = run_single(ctx, name, seq)
            res.update(arm=name, round=rnd, warmup=rnd < 0, seq=seq, load_1m=load, calm_gate_timed_out=timed_out)
            runs.append(res)
            print(json.dumps({k: res.get(k) for k in (
                "arm", "round", "load_1m", "zellij_spawn_to_shell_ms", "server_ready_ms",
                "stray_reply_bytes_in_pane", "colours_ok", "pixel_size_ok", "resize_applied",
                "leftover_processes")}), flush=True)
            time.sleep(0.2)
    payload = {
        "zellij_version": version, "python": sys.version.split()[0],
        "table": {k: ctx[k] for k in ("rows", "cols", "cell_h", "cell_w", "rows_after", "cols_after")}
        | {"foreground": list(FOREGROUND), "background": list(BACKGROUND)},
        "arms": {name: {"hold_ms": None if arm.hold_ms is None else str(arm.hold_ms),
                        "resize_ms": arm.resize_ms} for name, arm in specs.items()},
        "load_max": args.load_max, "resize_first": args.resize_first, "runs": runs, "leftover_after_batch": len(tagged_pids(ctx["tag"])),
    }
    (out_dir / "probe_runs.json").write_text(json.dumps(payload, indent=1), encoding="utf-8")
    return 0


def cmd_summary(args: argparse.Namespace) -> int:
    payload = json.loads(Path(args.runs_file).read_text(encoding="utf-8"))
    print(json.dumps(build_summary(payload, args.window_ms), indent=1))
    return 0


def build_parser() -> argparse.ArgumentParser:
    p = argparse.ArgumentParser(description="Zellij start probe with held terminal replies (OUR-040).")
    sub = p.add_subparsers(dest="subcmd", required=True)
    run = sub.add_parser("run")
    run.add_argument("--out-dir", required=True)
    run.add_argument("--socket-root", required=True, help="short private directory for Zellij sockets")
    run.add_argument("--zellij", default=None)
    run.add_argument("--arms", default="immediate,today,212,500,1000,2000")
    run.add_argument("--controls", default="1000-noresize,never,typed,background")
    run.add_argument("--resize-first", action="store_true", help="at T: resize, then release")
    run.add_argument("--load-max", type=float, default=12.0)
    run.add_argument("--load-wait-s", type=float, default=1800.0)
    for name, default in (("runs", 20), ("warmups", 2), ("control-runs", 5), ("rows", 24), ("cols", 88),
                          ("cell-h", 20), ("cell-w", 9), ("rows-after", 54), ("cols-after", 213)):
        run.add_argument(f"--{name}", type=int, default=default)
    summary = sub.add_parser("summary")
    summary.add_argument("runs_file")
    summary.add_argument("--window-ms", type=float, default=212.0)
    pane = sub.add_parser("pane")
    pane.add_argument("--out", required=True)
    return p


def main(argv: list[str] | None = None) -> int:
    args = build_parser().parse_args(argv)
    return {"run": cmd_run, "summary": cmd_summary, "pane": cmd_pane}[args.subcmd](args)


if __name__ == "__main__":
    sys.exit(main())
