#!/usr/bin/env python3
"""Unit tests for scripts/ourio-startup-bench.py (offline, no compositor)."""

import sys

sys.dont_write_bytecode = True

import importlib.util
import os
import socket
import tempfile
import unittest
from pathlib import Path

SCRIPT_PATH = Path(__file__).resolve().parent / "ourio-startup-bench.py"


def _clean_own_pycache() -> None:
    cache_dir = Path(__file__).resolve().parent / "__pycache__"
    if not cache_dir.is_dir():
        return
    for pyc in cache_dir.glob("test_ourio_startup_bench*.pyc"):
        try:
            pyc.unlink()
        except OSError:
            pass
    try:
        cache_dir.rmdir()
    except OSError:
        pass


_clean_own_pycache()


def load_bench_module():
    spec = importlib.util.spec_from_file_location("ourio_startup_bench", SCRIPT_PATH)
    if spec is None or spec.loader is None:
        raise ImportError(f"cannot load {SCRIPT_PATH}")
    mod = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = mod
    spec.loader.exec_module(mod)
    return mod


class WaylandDebugParserTests(unittest.TestCase):
    def test_ignores_cursor_surface_and_matches_xdg_toplevel_first_buffer_commit(self):
        bench = load_bench_module()
        lines = [
            (0.010, "[1234.000]  -> wl_compositor@4.create_surface(new id wl_surface@12)"),
            (0.015, "[1234.005]  -> wl_pointer@9.set_cursor(1, wl_surface@12, 4, 4)"),
            (0.020, "[1234.010]  -> wl_surface@12.attach(wl_buffer@20, 0, 0)"),
            (0.021, "[1234.011]  -> wl_surface@12.damage(0, 0, 24, 24)"),
            (0.022, "[1234.012]  -> wl_surface@12.commit()"),
            (0.040, "[1234.030]  -> wl_compositor@4.create_surface(new id wl_surface@18)"),
            (0.045, "[1234.035]  -> xdg_wm_base@7.get_xdg_surface(new id xdg_surface@19, wl_surface@18)"),
            (0.050, "[1234.040]  -> xdg_surface@19.get_toplevel(new id xdg_toplevel@21)"),
            (0.060, "[1234.050]  -> wl_surface@18.commit()"),
            (0.070, "[1234.060] xdg_surface@19.configure(42)"),
            (0.071, "[1234.061]  -> xdg_surface@19.ack_configure(42)"),
            (0.140, "[1234.130]  -> wl_surface@18.attach(wl_buffer@31, 0, 0)"),
            (0.142, "[1234.132]  -> wl_surface@18.damage_buffer(0, 0, 1920, 1080)"),
            (0.145, "[1234.135]  -> wl_surface@18.commit()"),
            (0.160, "[1234.150]  -> wl_surface@18.attach(wl_buffer@32, 0, 0)"),
            (0.162, "[1234.152]  -> wl_surface@18.commit()"),
        ]
        parser = bench.WaylandFirstFrameParser()
        for ts, line in lines:
            parser.feed(ts, line)
        self.assertEqual(parser.toplevel_surface_ids, {18})
        self.assertAlmostEqual(parser.first_commit_s, 0.145, places=6)
        self.assertEqual(parser.first_commit_surface_id, 18)

    def test_ignores_csd_subsurface_and_null_buffer_attach(self):
        bench = load_bench_module()
        lines = [
            (0.010, "[1.0]  -> wl_compositor@4.create_surface(new id wl_surface@30)"),
            (0.012, "[1.2]  -> wl_subcompositor@8.get_subsurface(new id wl_subsurface@31, wl_surface@30, wl_surface@40)"),
            (0.015, "[1.5]  -> wl_surface@30.attach(wl_buffer@50, 0, 0)"),
            (0.016, "[1.6]  -> wl_surface@30.commit()"),
            (0.020, "[2.0]  -> xdg_wm_base@7.get_xdg_surface(new id xdg_surface@41, wl_surface@40)"),
            (0.021, "[2.1]  -> xdg_surface@41.get_toplevel(new id xdg_toplevel@42)"),
            (0.025, "[2.5]  -> wl_surface@40.attach(nil, 0, 0)"),
            (0.026, "[2.6]  -> wl_surface@40.commit()"),
            (0.095, "[9.5]  -> wl_surface@40.attach(wl_buffer@55, 0, 0)"),
            (0.098, "[9.8]  -> wl_surface@40.commit()"),
        ]
        parser = bench.WaylandFirstFrameParser()
        for ts, line in lines:
            parser.feed(ts, line)
        self.assertEqual(parser.toplevel_surface_ids, {40})
        self.assertAlmostEqual(parser.first_commit_s, 0.098, places=6)

    def test_single_pixel_placeholder_recorded_separately_from_real_egl_commit(self):
        bench = load_bench_module()
        lines = [
            (0.050, "[16:03:51.200] {Default Queue}  -> xdg_wm_base#11.get_xdg_surface(new id xdg_surface#37, wl_surface#33)"),
            (0.051, "[16:03:51.201] {Default Queue}  -> xdg_surface#37.get_toplevel(new id xdg_toplevel#38)"),
            (0.052, "[16:03:51.202] {Default Queue}  -> wl_surface#33.commit()"),
            (0.105, "[16:03:51.255] {Default Queue}  -> wp_single_pixel_buffer_manager_v1#20.create_u32_rgba_buffer(new id wl_buffer#40, 0, 0, 0, 4294967295)"),
            (0.108, "[16:03:51.258] {Default Queue}  -> wl_surface#33.attach(wl_buffer#40, 0, 0)"),
            (0.110, "[16:03:51.260] {Default Queue}  -> wl_surface#33.commit()"),
            (0.295, "[16:03:51.445] {EGLSurface(33)}  -> wl_surface#33.attach(wl_buffer#4278190080, 0, 0)"),
            (0.298, "[16:03:51.448] {EGLSurface(33)}  -> wl_surface#33.commit()"),
        ]
        parser = bench.WaylandFirstFrameParser()
        matched_at = None
        for ts, line in lines:
            if parser.feed(ts, line):
                matched_at = ts
        self.assertIsNotNone(matched_at)
        self.assertAlmostEqual(parser.first_placeholder_commit_s, 0.110, places=6)
        self.assertAlmostEqual(parser.first_commit_s, 0.298, places=6)
        assert matched_at is not None
        self.assertAlmostEqual(matched_at, 0.298, places=6)
        self.assertEqual(parser.first_commit_buffer_id, 4278190080)


class PrivateCompositorGuardTests(unittest.TestCase):
    def test_refuses_missing_env_live_run_user_traversal_symlink_and_non_socket(self):
        bench = load_bench_module()
        with tempfile.TemporaryDirectory() as td:
            priv = Path(td) / "xrd"
            priv.mkdir()
            other = Path(td) / "other"
            other.mkdir()

            # 1. Missing env
            with self.assertRaises(RuntimeError):
                bench.verify_private_compositor({})

            # 2. Live /run/user/<uid>
            with self.assertRaises(RuntimeError):
                bench.verify_private_compositor(
                    {"XDG_RUNTIME_DIR": "/run/user/1000", "WAYLAND_DISPLAY": "wayland-1"}
                )

            # 3. Absolute WAYLAND_DISPLAY pointing into /run/user
            with self.assertRaises(RuntimeError):
                bench.verify_private_compositor(
                    {"XDG_RUNTIME_DIR": str(priv), "WAYLAND_DISPLAY": "/run/user/1000/wayland-1"}
                )

            # 4. Parent traversal in WAYLAND_DISPLAY
            with self.assertRaises(RuntimeError):
                bench.verify_private_compositor(
                    {"XDG_RUNTIME_DIR": str(priv), "WAYLAND_DISPLAY": "../other/wayland-1"}
                )

            # 5. Regular file (not a UNIX socket)
            reg = priv / "wayland-reg"
            reg.write_text("not a socket", encoding="utf-8")
            with self.assertRaises(RuntimeError):
                bench.verify_private_compositor(
                    {"XDG_RUNTIME_DIR": str(priv), "WAYLAND_DISPLAY": "wayland-reg"}
                )

            # 6. Symlink escaping XDG_RUNTIME_DIR to a real socket outside
            outside_sock = other / "escaped.sock"
            s_out = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
            try:
                s_out.bind(str(outside_sock))
                escape_link = priv / "wayland-escape"
                escape_link.symlink_to(outside_sock)
                with self.assertRaises(RuntimeError):
                    bench.verify_private_compositor(
                        {"XDG_RUNTIME_DIR": str(priv), "WAYLAND_DISPLAY": "wayland-escape"}
                    )
            finally:
                s_out.close()

            # 7. Valid private UNIX socket inside XDG_RUNTIME_DIR -> accepted
            valid_sock = priv / "wayland-1"
            s_ok = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
            try:
                s_ok.bind(str(valid_sock))
                xrd, wd = bench.verify_private_compositor(
                    {"XDG_RUNTIME_DIR": str(priv), "WAYLAND_DISPLAY": "wayland-1"}
                )
                self.assertEqual(xrd, str(priv.resolve()))
                self.assertEqual(wd, "wayland-1")

                # Child env must NOT forward live-session vars like SWAYSOCK / DISPLAY
                cfgs = bench.prepare_configs(Path(td) / "cfg")
                child_env = bench.make_run_env(
                    "ourio-plain",
                    Path(td) / "home",
                    Path(td) / "zj",
                    Path(td) / "tmp",
                    cfgs,
                    "tag-1",
                    base_env={
                        "XDG_RUNTIME_DIR": str(priv),
                        "WAYLAND_DISPLAY": "wayland-1",
                        "SWAYSOCK": "/run/user/1000/sway-ipc.sock",
                        "DISPLAY": ":0",
                        "HYPRLAND_INSTANCE_SIGNATURE": "live",
                    },
                )
                for forbidden in ("SWAYSOCK", "DISPLAY", "HYPRLAND_INSTANCE_SIGNATURE"):
                    self.assertNotIn(forbidden, child_env)
            finally:
                s_ok.close()


class TraceAndStatsTests(unittest.TestCase):
    def test_parse_startup_trace_lines(self):
        bench = load_bench_module()
        stderr_text = (
            "some unrelated warning\n"
            "ourio_startup_trace thread=main phase=config_load start_us=100 wall_us=4200 end_us=4300\n"
            "ourio_startup_trace thread=main phase=first_frame_present_return start_us=250000 wall_us=0 end_us=250000\n"
        )
        records = bench.parse_startup_trace(stderr_text)
        self.assertEqual(len(records), 2)
        self.assertEqual(records[0]["phase"], "config_load")
        self.assertEqual(records[0]["wall_us"], 4200)
        self.assertEqual(records[1]["phase"], "first_frame_present_return")
        self.assertEqual(records[1]["end_us"], 250000)

    def test_trace_phases_parser_handles_interleaved_wayland_debug_and_trace(self):
        bench = load_bench_module()
        lines = [
            (0.010, "ourio_startup_trace thread=main phase=config_load start_us=100 wall_us=4200 end_us=4300"),
            (0.045, "[1234.035]  -> xdg_wm_base#7.get_xdg_surface(new id xdg_surface#19, wl_surface#18)"),
            (0.050, "[1234.040]  -> xdg_surface#19.get_toplevel(new id xdg_toplevel#21)"),
            (0.240, "[1234.230]  -> wl_surface#18.attach(wl_buffer#31, 0, 0)"),
            (0.245, "[1234.235]  -> wl_surface#18.commit()"),
            (0.246, "ourio_startup_trace thread=main phase=first_frame_present_return start_us=246000 wall_us=0 end_us=246000"),
        ]
        res = bench.parse_trace_and_wayland_lines(lines)
        self.assertAlmostEqual(res["first_frame_commit_ms"], 245.0, places=3)
        self.assertAlmostEqual(res["present_return_arrival_ms"], 246.0, places=3)
        self.assertEqual(len(res["records"]), 2)

    def test_summarize_values_and_paired_diffs(self):
        bench = load_bench_module()
        stats = bench.summarize([10.0, 20.0, 30.0, 40.0, 50.0])
        self.assertAlmostEqual(stats["median"], 30.0)
        self.assertAlmostEqual(stats["min"], 10.0)
        self.assertAlmostEqual(stats["iqr"], 20.0)
        self.assertEqual(stats["n"], 5)

        paired = bench.paired_diff_summary([100.0, 110.0, 105.0], [90.0, 95.0, 95.0])
        self.assertAlmostEqual(paired["median"], 10.0)
        self.assertEqual(paired["n"], 3)


if __name__ == "__main__":
    unittest.main()
