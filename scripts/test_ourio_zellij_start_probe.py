#!/usr/bin/env python3
"""Unit tests for scripts/ourio-zellij-start-probe.py (offline, no Zellij, no PTY)."""

import sys

sys.dont_write_bytecode = True

import importlib.util
import os
import subprocess
import tempfile
import time
import unittest
from pathlib import Path
from unittest import mock

SCRIPT_PATH = Path(__file__).resolve().parent / "ourio-zellij-start-probe.py"

# The query burst a Zellij 0.46.1 client writes at start (hand-written fixture).
ZELLIJ_BURST = (
    b"\x1b[?996n\x1b[14t\x1b[16t\x1b]11;?\x1b\\\x1b]10;?\x1b\\\x1b[?2026$p"
    b"\x1b_Ga=q,i=31,s=1,v=1,t=d,f=24;AAAA\x1b\\"
    b"\x1b]7501;?\x1b\\\x1b[?2027$p\x1b[c"
)
ZELLIJ_BURST_CLASSES = [
    "colour_scheme", "text_area_px", "cell_px", "background_colour", "foreground_colour",
    "private_mode_2026", "kitty_graphics", "program_status", "private_mode_2027",
    "primary_device_attributes",
]


def load_probe():
    spec = importlib.util.spec_from_file_location("ourio_zellij_start_probe", SCRIPT_PATH)
    if spec is None or spec.loader is None:
        raise ImportError(f"cannot load {SCRIPT_PATH}")
    mod = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = mod
    spec.loader.exec_module(mod)
    return mod


class QueryClassifierTests(unittest.TestCase):
    def test_classifies_the_zellij_start_burst_in_wire_order(self):
        probe = load_probe()
        got = probe.QueryClassifier().feed(ZELLIJ_BURST)
        self.assertEqual([q.name for q in got], ZELLIJ_BURST_CLASSES)

    def test_sequences_split_across_reads_are_classified_once(self):
        probe = load_probe()
        for cut in range(1, len(ZELLIJ_BURST)):
            clf = probe.QueryClassifier()
            got = clf.feed(ZELLIJ_BURST[:cut]) + clf.feed(ZELLIJ_BURST[cut:])
            self.assertEqual([q.name for q in got], ZELLIJ_BURST_CLASSES, f"cut={cut}")

    def test_mode_setting_and_drawing_output_is_not_a_query(self):
        probe = load_probe()
        data = (
            b"\x1b[?1049h\x1b[?1l\x1b=\x1b[r\x1b[?1000l\x1b[>1u\x1b[?2004h\x1b[?2026h"
            b"\x1b[m\x1b[2J\x1b[1;1H\x1b[38;2;215;215;215m Tab #1 \x1b]8;;\x1b\\"
            b"\x1b]0;title\x07\x1b[?25l\x1b[?2026l\x1bPsomething\x1b\\\xe2\x94\x82"
        )
        clf = probe.QueryClassifier()
        self.assertEqual(clf.feed(data), [])
        self.assertEqual(clf.bytes_seen, len(data))

    def test_counts_synchronized_output_sets_across_split_reads(self):
        probe = load_probe()
        data = b"\x1b[?2026h\x1b[m text \x1b[?2026l\x1b[?2026$p\x1b[?2026h\x1b[?25l\x1b[?2026l"
        for cut in range(1, len(data)):
            clf = probe.QueryClassifier()
            clf.feed(data[:cut])
            clf.feed(data[cut:])
            self.assertEqual(clf.sync_output_sets, 2, f"cut={cut}")

    def test_other_known_query_forms(self):
        probe = load_probe()
        data = (
            b"\x1b[18t\x1b[>c\x1b[6n\x1b[?u\x1b[>q\x1b]4;7;?\x07\x1b]52;c;?\x07"
            b"\x1b[?2;1;0S\x1b[0c\x1b]12;?\x07\x1bP+q544e\x1b\\"
        )
        got = [q.name for q in probe.QueryClassifier().feed(data)]
        self.assertEqual(got, [
            "size_cells", "secondary_device_attributes", "cursor_position", "keyboard_mode",
            "terminal_version", "palette_colour", "clipboard_load", "graphics_geometry",
            "primary_device_attributes", "cursor_colour", "termcap",
        ])

    def test_main_thread_only_classes_match_the_plan(self):
        probe = load_probe()
        got = {q.name for q in probe.QueryClassifier().feed(
            ZELLIJ_BURST + b"\x1b]52;c;?\x07\x1b[?2;1;0S") if q.main_thread_only}
        self.assertEqual(got, {"text_area_px", "clipboard_load", "graphics_geometry"})


class ReplyTableTests(unittest.TestCase):
    def test_replies_follow_the_fixed_table(self):
        probe = load_probe()
        table = probe.ReplyTable(rows=24, cols=88, cell_h=20, cell_w=9)
        replies = [table.reply(q) for q in probe.QueryClassifier().feed(ZELLIJ_BURST)]
        self.assertEqual(replies, [
            None,
            b"\x1b[4;480;792t",
            b"\x1b[6;20;9t",
            b"\x1b]11;rgb:abab/cdcd/efef\x1b\\",
            b"\x1b]10;rgb:1212/3434/5656\x1b\\",
            b"\x1b[?2026;2$y",
            b"\x1b_Gi=31;OK\x1b\\",
            None,
            b"\x1b[?2027;1$y",
            b"\x1b[?62;4;6;22;52c",
        ])

    def test_resize_changes_the_size_replies(self):
        probe = load_probe()
        table = probe.ReplyTable(rows=24, cols=88, cell_h=20, cell_w=9)
        table.resize(rows=54, cols=213)
        got = [table.reply(q) for q in probe.QueryClassifier().feed(b"\x1b[14t\x1b[18t\x1b[16t")]
        self.assertEqual(got, [b"\x1b[4;1080;1917t", b"\x1b[8;54;213t", b"\x1b[6;20;9t"])


class HoldSchedulerTests(unittest.TestCase):
    def _queries(self, probe, data):
        return probe.QueryClassifier().feed(data)

    def test_immediate_mode_never_holds(self):
        probe = load_probe()
        sched = probe.HoldScheduler(hold_ms=None)
        q = self._queries(probe, b"\x1b[14t\x1b[c")
        self.assertEqual(sched.on_query(5.0, q[0], b"A"), [b"A"])
        self.assertEqual(sched.on_query(6.0, q[1], b"B"), [b"B"])
        self.assertFalse(sched.release_due(10_000.0))

    def test_replies_before_the_first_main_thread_query_go_out_at_once(self):
        probe = load_probe()
        sched = probe.HoldScheduler(hold_ms=212.0)
        q = self._queries(probe, b"\x1b[16t\x1b[14t\x1b[c")
        self.assertEqual(sched.on_query(1.0, q[0], b"cell"), [b"cell"])
        self.assertEqual(sched.on_query(2.0, q[1], b"area"), [])
        self.assertEqual(sched.on_query(3.0, q[2], b"da1"), [])
        self.assertEqual(sched.held_count, 2)

    def test_nothing_is_released_before_t_and_order_is_kept(self):
        probe = load_probe()
        sched = probe.HoldScheduler(hold_ms=500.0)
        names = [b"r%d" % i for i in range(6)]
        queries = self._queries(probe, b"\x1b[14t\x1b[16t\x1b]11;?\x07\x1b]10;?\x07\x1b[?2026$p\x1b[c")
        for i, (q, r) in enumerate(zip(queries, names)):
            self.assertEqual(sched.on_query(100.0 + i, q, r), [])
        for now in (0.0, 211.9, 499.999):
            self.assertFalse(sched.release_due(now))
        self.assertTrue(sched.release_due(500.0))
        self.assertEqual(sched.release(500.2), names)
        self.assertEqual(sched.released_at_ms, 500.2)
        self.assertEqual(sched.release(600.0), [])
        self.assertFalse(sched.release_due(700.0))

    def test_unanswered_queries_keep_their_place_without_a_reply(self):
        probe = load_probe()
        sched = probe.HoldScheduler(hold_ms=212.0)
        q = self._queries(probe, b"\x1b[14t\x1b]7501;?\x07\x1b[c")
        sched.on_query(1.0, q[0], b"area")
        sched.on_query(2.0, q[1], None)
        sched.on_query(3.0, q[2], b"da1")
        self.assertEqual(sched.release(212.0), [b"area", b"da1"])

    def test_queries_after_release_are_answered_at_once(self):
        probe = load_probe()
        sched = probe.HoldScheduler(hold_ms=212.0)
        q = self._queries(probe, b"\x1b[14t\x1b[14t\x1b[c")
        sched.on_query(1.0, q[0], b"a")
        sched.release(212.0)
        self.assertEqual(sched.on_query(300.0, q[1], b"b"), [b"b"])
        self.assertEqual(sched.on_query(301.0, q[2], b"c"), [b"c"])

    def test_first_main_thread_query_after_t_is_not_held(self):
        probe = load_probe()
        sched = probe.HoldScheduler(hold_ms=212.0)
        q = self._queries(probe, b"\x1b[14t")
        self.assertEqual(sched.on_query(250.0, q[0], b"late"), [b"late"])

    def test_hold_without_resize_arm_exists_as_a_control(self):
        probe = load_probe()
        arm = probe.ARMS["1000-noresize"]
        self.assertEqual((arm.hold_ms, arm.resize_ms), (1000.0, None))
        for name in ("212", "500", "1000", "2000"):
            self.assertEqual((probe.ARMS[name].hold_ms, probe.ARMS[name].resize_ms), (float(name), float(name)))

    def test_resize_only_arms_are_named_by_their_time(self):
        probe = load_probe()
        arm = probe.arm_for("resize-150")
        self.assertEqual((arm.hold_ms, arm.resize_ms, arm.typed, arm.background), (None, 150.0, b"", False))
        self.assertIs(probe.arm_for("212"), probe.ARMS["212"])
        held = probe.arm_for("150")
        self.assertEqual((held.hold_ms, held.resize_ms, held.typed, held.background), (150.0, 150.0, b"", False))
        for bad in ("resize-", "resize-x", "nope", "-5", "1.5"):
            with self.assertRaises(RuntimeError):
                probe.arm_for(bad)

    def test_release_comes_before_the_resize_unless_asked(self):
        probe = load_probe()
        self.assertEqual(probe.event_order(False), ("release", "resize"))
        self.assertEqual(probe.event_order(True), ("resize", "release"))

    def test_never_mode_holds_for_ever(self):
        probe = load_probe()
        sched = probe.HoldScheduler(hold_ms=float("inf"))
        q = self._queries(probe, b"\x1b[14t")
        self.assertEqual(sched.on_query(1.0, q[0], b"a"), [])
        self.assertFalse(sched.release_due(1e12))


class StrayByteCounterTests(unittest.TestCase):
    def test_no_input_is_zero(self):
        probe = load_probe()
        self.assertEqual(probe.count_stray_bytes(b""), {"bytes": 0, "classes": {}})

    def test_every_byte_counts_and_replies_are_named_not_stored(self):
        probe = load_probe()
        data = b"\x1b[4;480;792t\x1b[6;20;9t\x1b]11;rgb:abab/cdcd/efef\x1b\\\x1b[?2026;2$y\x1b[?62;4c"
        got = probe.count_stray_bytes(data)
        self.assertEqual(got["bytes"], len(data))
        self.assertEqual(got["classes"], {
            "window_report": 2, "colour_report": 1, "mode_report": 1, "device_attributes": 1,
        })
        self.assertNotIn("abab", repr(got))

    def test_plain_typed_bytes_count_as_other(self):
        probe = load_probe()
        self.assertEqual(probe.count_stray_bytes(b"xyz"), {"bytes": 3, "classes": {"other": 3}})

    def test_partial_reply_tail_is_counted(self):
        probe = load_probe()
        got = probe.count_stray_bytes(b"4;480;792t\x1b[6;2")
        self.assertEqual(got["bytes"], 15)
        self.assertEqual(sum(got["classes"].values()), 15)


class PaneReplyTests(unittest.TestCase):
    PANE = (
        b"\x1b]10;rgb:1212/3434/5656\x1b\\\x1b]11;rgb:abab/cdcd/efef\x07"
        b"\x1b[4;480;792t\x1b[6;20;9t\x1b[8;22;88t\x1b[?62;4c"
    )
    # Zellij 0.46.1 forwards a pane's colour and pixel queries to the host terminal
    # and returns the host's answers (the whole text area, not the pane's); what it
    # keeps itself is the pixel size it writes into the pane's PTY window size.
    WINSIZE = [22, 88, 792, 440]

    def test_parses_colours_and_sizes(self):
        probe = load_probe()
        got = probe.parse_pane_replies(self.PANE)
        self.assertEqual(got["foreground"], [0x12, 0x34, 0x56])
        self.assertEqual(got["background"], [0xAB, 0xCD, 0xEF])
        self.assertEqual(got["text_area_px"], [480, 792])
        self.assertEqual(got["cell_px"], [20, 9])
        self.assertEqual(got["size_cells"], [22, 88])
        self.assertTrue(got["sentinel"])

    def test_missing_replies_are_none(self):
        probe = load_probe()
        got = probe.parse_pane_replies(b"\x1b[?62;4c")
        for key in ("foreground", "background", "text_area_px", "cell_px", "size_cells"):
            self.assertIsNone(got[key], key)

    def test_check_accepts_the_table_and_rejects_each_wrong_value(self):
        probe = load_probe()
        table = probe.ReplyTable(rows=24, cols=88, cell_h=20, cell_w=9)
        pane = probe.parse_pane_replies(self.PANE) | {"winsize": self.WINSIZE}
        self.assertEqual(probe.check_pane(pane, table),
                         {"colours_ok": True, "pixel_size_ok": True, "resize_applied": True})
        for key, bad, field in (
            ("foreground", [0, 0, 0], "colours_ok"),
            ("background", None, "colours_ok"),
            ("cell_px", [16, 8], "pixel_size_ok"),
            ("cell_px", None, "pixel_size_ok"),
            ("text_area_px", [440, 792], "pixel_size_ok"),
            ("text_area_px", None, "pixel_size_ok"),
            ("winsize", [22, 88, 0, 0], "pixel_size_ok"),
            ("winsize", [22, 88, 792, 480], "pixel_size_ok"),
            ("winsize", None, "pixel_size_ok"),
        ):
            broken = dict(pane)
            broken[key] = bad
            self.assertFalse(probe.check_pane(broken, table)[field], f"{key}={bad}")


    def test_pane_left_at_the_old_size_after_a_resize_is_reported(self):
        probe = load_probe()
        table = probe.ReplyTable(rows=24, cols=88, cell_h=20, cell_w=9)
        table.resize(rows=54, cols=213)
        stale = probe.parse_pane_replies(
            b"\x1b]10;rgb:1212/3434/5656\x07\x1b]11;rgb:abab/cdcd/efef\x07"
            b"\x1b[4;1080;1917t\x1b[6;20;9t\x1b[8;22;88t\x1b[?62;4c") | {"winsize": self.WINSIZE}
        self.assertFalse(probe.check_pane(stale, table)["resize_applied"])
        followed = stale | {"winsize": [52, 213, 1917, 1040]}
        self.assertTrue(probe.check_pane(followed, table)["resize_applied"])
        self.assertFalse(probe.check_pane(None, table)["resize_applied"])


class VerdictTests(unittest.TestCase):
    CLEAN = {"stray_bytes": 0, "colours_ok": True, "pixel_size_ok": True}

    def _arms(self, **dirty):
        arms = {t: dict(self.CLEAN) for t in (212, 500, 1000, 2000)}
        for key, change in dirty.items():
            arms[int(key[1:])].update(change)
        return arms

    def test_go_needs_clean_arms_and_at_least_100_ms(self):
        probe = load_probe()
        self.assertEqual(probe.ac0_verdict(self._arms(), 100.0)["verdict"], "go")
        self.assertEqual(probe.ac0_verdict(self._arms(), 212.0)["verdict"], "go")

    def test_between_50_and_100_ms_is_an_owner_decision(self):
        probe = load_probe()
        for gain in (50.0, 75.0, 99.99):
            self.assertEqual(probe.ac0_verdict(self._arms(), gain)["verdict"], "owner_decision")

    def test_below_50_ms_stops_as_not_worth_it(self):
        probe = load_probe()
        got = probe.ac0_verdict(self._arms(), 49.99)
        self.assertEqual((got["verdict"], got["reason"]), ("stop", "not_worth_it"))

    def test_any_fault_up_to_1000_ms_stops(self):
        probe = load_probe()
        for arm in (212, 500, 1000):
            for change in ({"stray_bytes": 1}, {"colours_ok": False}, {"pixel_size_ok": False}):
                got = probe.ac0_verdict(self._arms(**{f"t{arm}": change}), 212.0)
                self.assertEqual((got["verdict"], got["reason"]), ("stop", "held_replies"), f"{arm} {change}")
                self.assertEqual(got["faulty_arms"], [arm])

    def test_fault_only_in_the_2000_ms_arm_is_an_owner_decision(self):
        probe = load_probe()
        got = probe.ac0_verdict(self._arms(t2000={"stray_bytes": 4}), 212.0)
        self.assertEqual((got["verdict"], got["reason"]), ("owner_decision", "fault_only_at_2000_ms"))

    def test_missing_arm_or_gain_is_not_a_go(self):
        probe = load_probe()
        arms = self._arms()
        del arms[1000]
        self.assertEqual(probe.ac0_verdict(arms, 212.0)["verdict"], "incomplete")
        self.assertEqual(probe.ac0_verdict(self._arms(), None)["verdict"], "incomplete")


class SummaryTests(unittest.TestCase):
    def test_paired_slow_down_and_predicted_gain(self):
        probe = load_probe()
        runs = []
        for rnd, (base, held) in enumerate([(200.0, 205.0), (210.0, 230.0), (190.0, 200.0)]):
            runs.append({"arm": "immediate", "round": rnd, "warmup": False, "zellij_spawn_to_shell_ms": base})
            runs.append({"arm": "212", "round": rnd, "warmup": False, "zellij_spawn_to_shell_ms": held})
        runs.append({"arm": "212", "round": -1, "warmup": True, "zellij_spawn_to_shell_ms": 9999.0})
        got = probe.predicted_gain(runs, window_ms=212.0)
        self.assertEqual(got["n_pairs"], 3)
        self.assertAlmostEqual(got["slow_down_ms"]["median"], 10.0)
        self.assertAlmostEqual(got["predicted_gain_ms"]["median"], 202.0)
        self.assertAlmostEqual(got["predicted_gain_ms"]["min"], 192.0)
        self.assertAlmostEqual(got["predicted_gain_ms"]["max"], 207.0)

    def test_summarize_reports_quartiles(self):
        probe = load_probe()
        got = probe.summarize([4.0, 1.0, 3.0, 2.0, None])
        self.assertEqual((got["n"], got["min"], got["median"], got["max"]), (4, 1.0, 2.5, 4.0))
        self.assertEqual((got["q1"], got["q3"], got["iqr"]), (1.75, 3.25, 1.5))
        five = probe.summarize([10.0, 20.0, 30.0, 40.0, 100.0])
        self.assertEqual((five["q1"], five["median"], five["q3"], five["iqr"]), (20.0, 30.0, 40.0, 20.0))

    def test_warm_up_pairs_are_not_counted(self):
        probe = load_probe()
        runs = []
        for rnd, warm, base, held in ((-1, True, 100.0, 900.0), (0, False, 200.0, 210.0), (1, False, 200.0, 220.0)):
            runs.append({"arm": "immediate", "round": rnd, "warmup": warm, "zellij_spawn_to_shell_ms": base})
            runs.append({"arm": "212", "round": rnd, "warmup": warm, "zellij_spawn_to_shell_ms": held})
        got = probe.predicted_gain(runs, window_ms=212.0)
        self.assertEqual(got["n_pairs"], 2)
        self.assertEqual(got["slow_down_ms"]["max"], 20.0)
        self.assertAlmostEqual(got["predicted_gain_ms"]["median"], 197.0)


class BuildSummaryTests(unittest.TestCase):
    ARMS = ("immediate", "212", "500", "1000", "2000")

    def _payload(self, change=None):
        runs = []
        for rnd in range(3):
            for arm in self.ARMS:
                run = {"arm": arm, "round": rnd, "warmup": False, "zellij_spawn_to_shell_ms": 200.0 + rnd,
                       "pane_result": True, "stray_reply_bytes_in_pane": 0, "colours_ok": True,
                       "pixel_size_ok": True, "load_1m": 1.0}
                if change and (arm, rnd) == change[:2]:
                    run.update(change[2])
                runs.append(run)
        return {"runs": runs}

    def test_clean_batch_is_a_go(self):
        probe = load_probe()
        got = probe.build_summary(self._payload(), 212.0)
        self.assertEqual(got["verdict"]["verdict"], "go")
        self.assertEqual(got["verdict_inputs"][212], {"stray_bytes": 0, "colours_ok": True, "pixel_size_ok": True})

    def test_one_wrong_run_out_of_three_fails_the_arm(self):
        probe = load_probe()
        for key in ("colours_ok", "pixel_size_ok"):
            got = probe.build_summary(self._payload(("500", 1, {key: False})), 212.0)
            self.assertFalse(got["verdict_inputs"][500][key], key)
            self.assertEqual((got["verdict"]["verdict"], got["verdict"]["faulty_arms"]), ("stop", [500]), key)

    def test_one_stray_byte_in_one_run_fails_the_arm(self):
        probe = load_probe()
        got = probe.build_summary(self._payload(("1000", 2, {"stray_reply_bytes_in_pane": 4})), 212.0)
        self.assertEqual(got["verdict_inputs"][1000]["stray_bytes"], 4)
        self.assertEqual(got["verdict"]["verdict"], "stop")

    def test_a_missing_pane_result_is_a_fault(self):
        probe = load_probe()
        missing = {"pane_result": False, "stray_reply_bytes_in_pane": None, "colours_ok": False,
                   "pixel_size_ok": False}
        got = probe.build_summary(self._payload(("212", 0, missing)), 212.0)
        self.assertGreater(got["verdict_inputs"][212]["stray_bytes"], 0)
        self.assertEqual((got["verdict"]["verdict"], got["verdict"]["faulty_arms"]), ("stop", [212]))
        only_pane = {"pane_result": False, "stray_reply_bytes_in_pane": None}
        got = probe.build_summary(self._payload(("2000", 0, only_pane)), 212.0)
        self.assertGreater(got["verdict_inputs"][2000]["stray_bytes"], 0)
        self.assertEqual(got["verdict"]["verdict"], "owner_decision")


class PrivacyGuardTests(unittest.TestCase):
    def test_socket_dir_must_be_private_and_short(self):
        probe = load_probe()
        with self.assertRaises(RuntimeError):
            probe.check_private_dir(Path("/run/user/1000/zellij"))
        with self.assertRaises(RuntimeError):
            probe.check_private_dir(Path("/tmp") / ("x" * 70))

    def test_socket_root_must_be_owned_by_the_user_and_closed_to_others(self):
        probe = load_probe()
        with tempfile.TemporaryDirectory(dir="/tmp") as tmp:
            root = Path(tmp) / "z"
            self.assertEqual(probe.check_private_dir(root), root.resolve())  # not there yet: allowed
            root.mkdir(mode=0o700)
            os.chmod(root, 0o700)
            self.assertEqual(probe.check_private_dir(root), root.resolve())
            for mode in (0o750, 0o705, 0o755, 0o777):
                os.chmod(root, mode)
                with self.assertRaises(RuntimeError, msg=oct(mode)):
                    probe.check_private_dir(root)
            os.chmod(root, 0o700)
            with mock.patch.object(probe.os, "geteuid", return_value=os.geteuid() + 1):
                with self.assertRaises(RuntimeError):
                    probe.check_private_dir(root)


class ProcessHandlingTests(unittest.TestCase):
    def test_reap_does_not_wait_for_ever(self):
        probe = load_probe()
        child = subprocess.Popen(["/usr/bin/sleep", "60"], stdin=subprocess.DEVNULL,
                                 stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        started = time.monotonic()
        try:
            self.assertTrue(probe.reap(child.pid, 0.2))
            self.assertLess(time.monotonic() - started, 5.0)
            with self.assertRaises(ChildProcessError):
                os.waitpid(child.pid, os.WNOHANG)
        finally:
            try:
                os.kill(child.pid, 9)
            except ProcessLookupError:
                pass
            child.returncode = -9  # reaped by the probe (or killed here); never waited on again

    def test_reap_returns_at_once_for_an_exited_or_unknown_child(self):
        probe = load_probe()
        child = subprocess.Popen(["/usr/bin/true"])
        time.sleep(0.2)
        self.assertTrue(probe.reap(child.pid, 2.0))
        child.returncode = 0
        self.assertTrue(probe.reap(child.pid, 2.0))  # no such child any more

    def test_relative_zellij_path_is_made_absolute(self):
        probe = load_probe()
        with tempfile.TemporaryDirectory() as tmp:
            exe = Path(tmp) / "bin" / "zj"
            exe.parent.mkdir()
            exe.write_text("#!/bin/sh\n", encoding="utf-8")
            os.chmod(exe, 0o700)
            relative = os.path.relpath(exe, os.getcwd())
            self.assertFalse(os.path.isabs(relative))
            self.assertEqual(probe.resolve_zellij(relative), str(exe.resolve()))
            self.assertEqual(probe.resolve_zellij(str(exe)), str(exe.resolve()))
            (exe.parent / "plain").write_text("x", encoding="utf-8")
            for bad in (str(exe.parent / "missing"), str(exe.parent / "plain"), str(exe.parent)):
                with self.assertRaises(RuntimeError, msg=bad):
                    probe.resolve_zellij(bad)

    def test_zellij_is_found_on_the_path_by_name(self):
        probe = load_probe()
        with tempfile.TemporaryDirectory() as tmp:
            exe = Path(tmp) / "zj-probe-test"
            exe.write_text("#!/bin/sh\n", encoding="utf-8")
            os.chmod(exe, 0o700)
            with mock.patch.dict(os.environ, {"PATH": tmp}):
                self.assertEqual(probe.resolve_zellij("zj-probe-test"), str(exe.resolve()))
                with self.assertRaises(RuntimeError):
                    probe.resolve_zellij(None)


if __name__ == "__main__":
    unittest.main()
