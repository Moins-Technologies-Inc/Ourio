#!/usr/bin/env python3
"""Statistics, summary and AC-0 verdict for scripts/ourio-zellij-start-probe.py (stdlib only).

Pure functions over the numbers the probe stores; nothing here starts a process.
"""

from __future__ import annotations

import sys

sys.dont_write_bytecode = True

from typing import Any, Iterable

REQUIRED_ARMS = (212, 500, 1000, 2000)


def ac0_verdict(arms: dict[int, dict[str, Any]], predicted_gain_ms: float | None) -> dict[str, Any]:
    """Apply the AC-0 rule of the plan: go, stop, or owner decision."""
    if predicted_gain_ms is None or any(t not in arms for t in REQUIRED_ARMS):
        return {"verdict": "incomplete", "reason": "missing_arm_or_gain", "faulty_arms": []}
    faulty = [t for t in REQUIRED_ARMS
              if arms[t]["stray_bytes"] > 0 or not arms[t]["colours_ok"] or not arms[t]["pixel_size_ok"]]
    stop = [t for t in faulty if t <= 1000]
    if stop:
        return {"verdict": "stop", "reason": "held_replies", "faulty_arms": stop}
    if predicted_gain_ms < 50.0:
        return {"verdict": "stop", "reason": "not_worth_it", "faulty_arms": faulty}
    if faulty:
        return {"verdict": "owner_decision", "reason": "fault_only_at_2000_ms", "faulty_arms": faulty}
    if predicted_gain_ms < 100.0:
        return {"verdict": "owner_decision", "reason": "gain_between_50_and_100_ms", "faulty_arms": []}
    return {"verdict": "go", "reason": "clean_and_at_least_100_ms", "faulty_arms": []}


def _percentile(sorted_vals: list[float], pct: float) -> float:
    pos = (len(sorted_vals) - 1) * pct
    lo = int(pos)
    hi = min(lo + 1, len(sorted_vals) - 1)
    return sorted_vals[lo] * (1.0 - (pos - lo)) + sorted_vals[hi] * (pos - lo)


def summarize(values: Iterable[float | None]) -> dict[str, Any]:
    """Return n, min, q1, median, q3, iqr, max for a numeric sample."""
    clean = sorted(float(v) for v in values if v is not None)
    if not clean:
        return {"n": 0, "min": None, "q1": None, "median": None, "q3": None, "iqr": None, "max": None}
    q1, q3 = _percentile(clean, 0.25), _percentile(clean, 0.75)
    return {"n": len(clean), "min": clean[0], "q1": q1, "median": _percentile(clean, 0.5),
            "q3": q3, "iqr": q3 - q1, "max": clean[-1]}


def _recorded(runs: list[dict[str, Any]], arm: str, key: str) -> dict[int, float]:
    return {r["round"]: r[key] for r in runs
            if r["arm"] == arm and not r["warmup"] and r.get(key) is not None}


def predicted_gain(runs: list[dict[str, Any]], window_ms: float, baseline: str = "immediate",
                   arm: str = "212") -> dict[str, Any]:
    """Paired slow-down of `arm` against `baseline`, and window minus slow-down, per round."""
    base = _recorded(runs, baseline, "zellij_spawn_to_shell_ms")
    held = _recorded(runs, arm, "zellij_spawn_to_shell_ms")
    slow = [held[r] - base[r] for r in sorted(set(base) & set(held))]
    return {"n_pairs": len(slow), "baseline": baseline, "arm": arm, "window_ms": window_ms,
            "slow_down_ms": summarize(slow),
            "predicted_gain_ms": summarize([window_ms - s for s in slow])}


def build_summary(payload: dict[str, Any], window_ms: float) -> dict[str, Any]:
    """Per-arm statistics, the predicted gain and the AC-0 verdict from one batch."""
    runs = [r for r in payload["runs"] if not r["warmup"]]
    per_arm: dict[str, Any] = {}
    for name in dict.fromkeys(r["arm"] for r in runs):
        rows = [r for r in runs if r["arm"] == name]
        stats = {key: summarize([r.get(key) for r in rows]) for key in (
            "zellij_spawn_to_shell_ms", "server_ready_ms", "attach_to_shell_ms", "first_output_ms",
            "first_query_ms", "first_reply_ms", "release_ms", "resize_ms", "bytes_before_first_reply",
            "bytes_before_release", "bytes_before_shell", "queries_before_first_reply", "load_1m",
            "command_return_ms", "server_only_shell_ms")}
        stray = [r.get("stray_reply_bytes_in_pane") for r in rows]
        per_arm[name] = stats | {
            "n": len(rows),
            "pane_results": sum(1 for r in rows if r.get("pane_result")),
            "stray_bytes_max": max((s for s in stray if s is not None), default=None),
            "runs_with_stray_bytes": sum(1 for s in stray if s),
            "colours_ok_runs": sum(1 for r in rows if r.get("colours_ok")),
            "sync_output_runs": sum(1 for r in rows if r.get("sync_output_sets")),
            "resize_applied_runs": sum(1 for r in rows if r.get("resize_applied")),
            "pixel_size_ok_runs": sum(1 for r in rows if r.get("pixel_size_ok")),
            "query_orders": sorted({",".join(r.get("query_classes") or []) for r in rows}),
            "leftover_processes": sum(r.get("leftover_processes") or 0 for r in rows),
            "calm_gate_timeouts": sum(1 for r in rows if r.get("calm_gate_timed_out")),
            "slow_down_vs_immediate_ms": predicted_gain(runs, window_ms, "immediate", name)["slow_down_ms"],
            "slow_down_vs_today_ms": predicted_gain(runs, window_ms, "today", name)["slow_down_ms"],
        }
    gain = predicted_gain(runs, window_ms)
    verdict_arms = {
        int(name): {
            "stray_bytes": arm["stray_bytes_max"] if arm["pane_results"] == arm["n"] else 1,
            "colours_ok": arm["colours_ok_runs"] == arm["n"],
            "pixel_size_ok": arm["pixel_size_ok_runs"] == arm["n"],
        } for name, arm in per_arm.items() if name.isdigit() and arm["n"]
    }
    return {"zellij_version": payload.get("zellij_version"), "table": payload.get("table"),
            "arms": per_arm, "predicted_gain": gain, "verdict_inputs": verdict_arms,
            "verdict": ac0_verdict(verdict_arms, gain["predicted_gain_ms"]["median"])}
