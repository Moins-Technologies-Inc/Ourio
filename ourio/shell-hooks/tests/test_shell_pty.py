#!/usr/bin/env python3
"""Real interactive PTY regression tests for Ourio Atuin hooks (#19 / OUR-M3-2)."""

from __future__ import annotations

import pathlib
import subprocess
import tempfile
import time
import unittest

from _harness import (
    BASH_BIN,
    BASH_HOOK,
    FISH_BIN,
    FISH_HOOK,
    create_atuin_stub,
    isolated_env,
    read_log,
    run_pty_session,
)

BASH_PROMPT = b"__OURIO_BASH_P__> "
FISH_PROMPT = b"__OURIO_FISH_P__> "


@unittest.skipUnless(BASH_BIN, "bash not installed")
class BashPtyRegressionTests(unittest.TestCase):
    """Interactive /usr/bin/bash PTY regressions for B1-B5 and M2."""

    def _run_bash_pty(
        self,
        tmp: pathlib.Path,
        rc_body: str,
        inputs: list[bytes],
        *,
        bin_dir: pathlib.Path,
        extra_env: dict[str, str] | None = None,
    ) -> tuple[int, str]:
        assert BASH_BIN is not None
        rc_file = tmp / "ourio_rc.bash"
        rc_file.write_text(rc_body, encoding="utf-8")
        env = isolated_env(tmp, bin_dir=bin_dir, extra=extra_env)
        return run_pty_session(
            [BASH_BIN, "--rcfile", str(rc_file), "-i"],
            env=env,
            prompt_marker=BASH_PROMPT,
            inputs=inputs,
        )

    def test_bash_pty_ignorespace_and_tab_with_and_without_histcontrol(self) -> None:
        for histcontrol in ("ignorespace", ""):
            with self.subTest(histcontrol=histcontrol):
                with tempfile.TemporaryDirectory() as td:
                    tmp, bin_dir = pathlib.Path(td), pathlib.Path(td) / "bin"
                    bin_dir.mkdir()
                    log_file = tmp / "atuin.log"
                    create_atuin_stub(bin_dir, log_file)
                    rc = (
                        f'export HISTCONTROL="{histcontrol}"\n'
                        f'export HISTFILE="{tmp}/bash_hist"\n'
                        f'PS1="{BASH_PROMPT.decode()}"\n'
                        f'source "{BASH_HOOK}"\n'
                    )
                    rc_code, out = self._run_bash_pty(
                        tmp,
                        rc,
                        [
                            b"   echo secret-leading-space\n",
                            b"\x16\techo secret-leading-tab\n",
                        ],
                        bin_dir=bin_dir,
                    )
                    self.assertEqual(rc_code, 0, out)
                    time.sleep(0.1)
                    starts = [e for e in read_log(log_file) if e[:2] == ["history", "start"]]
                    self.assertEqual(starts, [], f"Leaked leading-whitespace cmd ({histcontrol=}): {starts}")

    def test_bash_pty_records_full_pipeline_and_list(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            tmp, bin_dir = pathlib.Path(td), pathlib.Path(td) / "bin"
            bin_dir.mkdir()
            log_file = tmp / "atuin.log"
            create_atuin_stub(bin_dir, log_file)
            rc = (
                f'export HISTCONTROL="ignorespace"\n'
                f'export HISTFILE="{tmp}/bash_hist"\n'
                f'PS1="{BASH_PROMPT.decode()}"\n'
                f'source "{BASH_HOOK}"\n'
            )
            rc_code, out = self._run_bash_pty(
                tmp, rc, [b"echo a | cat && echo b\n"], bin_dir=bin_dir
            )
            self.assertEqual(rc_code, 0, out)
            time.sleep(0.1)
            starts = [e for e in read_log(log_file) if e[:2] == ["history", "start"]]
            self.assertEqual(len(starts), 1, f"Expected 1 start, got {starts}")
            self.assertEqual(starts[0][-1], "echo a | cat && echo b")

    def test_bash_pty_prompt_command_trailing_semicolon_and_exit_status(self) -> None:
        cases = [
            ("unset_pc", "unset PROMPT_COMMAND"),
            ("trailing_semi", 'PROMPT_COMMAND="true; "'),
            ("string_user_pc", 'PROMPT_COMMAND="user_pc"'),
            ("array_user_pc", "PROMPT_COMMAND=(user_pc)"),
            ("trailing_comment_pc", "PROMPT_COMMAND=$'user_pc # trailing comment\\n'"),
            ("bg_pc", "PROMPT_COMMAND='true &'"),
        ]
        for label, pc_decl in cases:
            with self.subTest(case=label):
                with tempfile.TemporaryDirectory() as td:
                    tmp, bin_dir = pathlib.Path(td), pathlib.Path(td) / "bin"
                    bin_dir.mkdir()
                    log_file = tmp / "atuin.log"
                    pc_log = tmp / "user_pc.log"
                    create_atuin_stub(bin_dir, log_file)
                    rc = (
                        f'export HISTFILE="{tmp}/bash_hist"\n'
                        f'PS1="{BASH_PROMPT.decode()}"\n'
                        f'user_pc() {{ local e=$?; printf "PC_EC=%s\\n" "$e" >> "{pc_log}"; }}\n'
                        f"{pc_decl}\n"
                        f'source "{BASH_HOOK}"\n'
                    )
                    rc_code, out = self._run_bash_pty(
                        tmp,
                        rc,
                        [b"false\n", b"\n", b"# a comment\n", b"(exit 42)\n"],
                        bin_dir=bin_dir,
                    )
                    self.assertEqual(rc_code, 0, out)
                    self.assertNotIn("syntax error", out)
                    time.sleep(0.15)
                    entries = read_log(log_file)
                    starts = [e for e in entries if e[:2] == ["history", "start"]]
                    ends = [e for e in entries if e[:2] == ["history", "end"]]
                    recorded_cmds = [e[-1] for e in starts]
                    for cmd in recorded_cmds:
                        self.assertNotIn("user_pc", cmd, f"user_pc leaked into Atuin: {recorded_cmds}")
                    self.assertEqual(
                        recorded_cmds,
                        ["false", "(exit 42)"],
                        f"Unexpected recorded commands for {label}: {recorded_cmds}",
                    )
                    end_exits = [e[e.index("--exit") + 1] for e in ends if "--exit" in e]
                    self.assertIn("1", end_exits, f"Missing exit 1 in {ends}")
                    self.assertIn("42", end_exits, f"Missing exit 42 in {ends}")
                    if "user_pc" in pc_decl:
                        pc_lines = pc_log.read_text(encoding="utf-8").splitlines()
                        self.assertIn("PC_EC=1", pc_lines)
                        self.assertIn("PC_EC=42", pc_lines)

    def test_bash_pty_histcontrol_erasedups_records_repeated_command(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            tmp, bin_dir = pathlib.Path(td), pathlib.Path(td) / "bin"
            bin_dir.mkdir()
            log_file = tmp / "atuin.log"
            create_atuin_stub(bin_dir, log_file)
            rc = (
                'export HISTCONTROL="erasedups"\n'
                f'export HISTFILE="{tmp}/bash_hist"\n'
                f'PS1="{BASH_PROMPT.decode()}"\n'
                f'source "{BASH_HOOK}"\n'
            )
            rc_code, out = self._run_bash_pty(
                tmp,
                rc,
                [
                    b"echo one\n",
                    b"echo two\n",
                    b"echo one\n",
                    b"   echo secret\n",
                    b"\n",
                ],
                bin_dir=bin_dir,
            )
            self.assertEqual(rc_code, 0, out)
            time.sleep(0.15)
            starts = [e[-1] for e in read_log(log_file) if e[:2] == ["history", "start"]]
            self.assertEqual(starts, ["echo one", "echo two", "echo one"])

    def test_bash_pty_preloaded_bash_preexec_and_prior_atuin_no_leak(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            tmp, bin_dir = pathlib.Path(td), pathlib.Path(td) / "bin"
            bin_dir.mkdir()
            log_file = tmp / "atuin.log"
            create_atuin_stub(bin_dir, log_file)
            # Simulate bash-preexec + prior `atuin init bash` in ~/.bashrc before Ourio hook
            rc = (
                f'export HISTFILE="{tmp}/bash_hist"\n'
                f'PS1="{BASH_PROMPT.decode()}"\n'
                "bash_preexec_imported=defined\n"
                "preexec_functions=()\n"
                "precmd_functions=()\n"
                'eval "$(atuin init bash)"\n'
                f'source "{BASH_HOOK}"\n'
                # Simulate bash-preexec dispatching arrays on each command
                '__sim_bp_pre() { for f in "${preexec_functions[@]}"; do "$f" "$1"; done; }\n'
                '__sim_bp_post() { for f in "${precmd_functions[@]}"; do "$f"; done; }\n'
            )
            rc_code, out = self._run_bash_pty(
                tmp,
                rc,
                [
                    b"__sim_bp_pre 'secret-private'\n",
                    b"__sim_bp_post\n",
                ],
                bin_dir=bin_dir,
                extra_env={"OURIO_PRIVATE_MODE": "1"},
            )
            self.assertEqual(rc_code, 0, out)
            time.sleep(0.1)
            history_calls = [e for e in read_log(log_file) if e and e[0] == "history"]
            self.assertEqual(history_calls, [], f"Private leak via preloaded bash-preexec: {history_calls}")

    def test_bash_noninteractive_bash_env_is_noop(self) -> None:
        assert BASH_BIN is not None
        with tempfile.TemporaryDirectory() as td:
            tmp, bin_dir = pathlib.Path(td), pathlib.Path(td) / "bin"
            bin_dir.mkdir()
            log_file = tmp / "atuin.log"
            create_atuin_stub(bin_dir, log_file)
            env = isolated_env(tmp, bin_dir=bin_dir, extra={"BASH_ENV": str(BASH_HOOK)})
            res = subprocess.run(
                [BASH_BIN, "-c", "echo noninteractive-ok"],
                env=env,
                capture_output=True,
                text=True,
                check=False,
                timeout=10,
            )
            self.assertEqual(res.returncode, 0, res.stderr)
            self.assertEqual(res.stderr, "")
            self.assertEqual(read_log(log_file), [], "Non-interactive Bash must not invoke atuin")

    def test_bash_pty_preserves_existing_debug_trap_after_source(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            tmp, bin_dir = pathlib.Path(td), pathlib.Path(td) / "bin"
            bin_dir.mkdir()
            log_file = tmp / "atuin.log"
            dbg_log = tmp / "user_dbg.log"
            create_atuin_stub(bin_dir, log_file)
            rc = (
                f'export HISTFILE="{tmp}/bash_hist"\n'
                f'PS1="{BASH_PROMPT.decode()}"\n'
                f'user_dbg() {{ printf "DBG:%s\\n" "$BASH_COMMAND" >> "{dbg_log}"; }}\n'
                "trap 'user_dbg' DEBUG\n"
                f'source "{BASH_HOOK}"\n'
                # Clear log AFTER sourcing so the test is non-tautological.
                f': > "{dbg_log}"\n'
            )
            rc_code, out = self._run_bash_pty(
                tmp,
                rc,
                [b"echo first-post-cmd\n", b"echo second-post-cmd\n"],
                bin_dir=bin_dir,
            )
            self.assertEqual(rc_code, 0, out)
            time.sleep(0.1)
            dbg_lines = dbg_log.read_text(encoding="utf-8").splitlines()
            self.assertTrue(
                any("first-post-cmd" in line for line in dbg_lines),
                f"Pre-existing DEBUG trap did not fire on first post-source cmd: {dbg_lines}",
            )
            self.assertTrue(
                any("second-post-cmd" in line for line in dbg_lines),
                f"Pre-existing DEBUG trap did not fire on second post-source cmd: {dbg_lines}",
            )


@unittest.skipUnless(FISH_BIN, "fish not installed")
class FishPtyRegressionTests(unittest.TestCase):
    """Interactive /usr/bin/fish PTY regressions for B6 and M1."""

    def test_fish_pty_minus_c_after_config_fish_atuin_init_no_leak_and_single_record(self) -> None:
        assert FISH_BIN is not None
        for private_mode, expected_starts in (("1", 0), ("0", 1)):
            with self.subTest(private_mode=private_mode):
                with tempfile.TemporaryDirectory() as td:
                    tmp, bin_dir = pathlib.Path(td), pathlib.Path(td) / "bin"
                    bin_dir.mkdir()
                    log_file = tmp / "atuin.log"
                    create_atuin_stub(bin_dir, log_file)
                    env = isolated_env(
                        tmp,
                        bin_dir=bin_dir,
                        extra={"OURIO_PRIVATE_MODE": private_mode},
                    )
                    cfg = tmp / "xdg_config" / "fish" / "config.fish"
                    cfg.parent.mkdir(parents=True, exist_ok=True)
                    cfg.write_text(
                        f'function fish_prompt; printf "{FISH_PROMPT.decode()}"; end\n'
                        "atuin init fish | source\n",
                        encoding="utf-8",
                    )
                    rc_code, out = run_pty_session(
                        [FISH_BIN, "-i", "-C", f'source "{FISH_HOOK}"'],
                        env=env,
                        prompt_marker=FISH_PROMPT,
                        inputs=[b"echo fish-pty-check\n"],
                    )
                    self.assertEqual(rc_code, 0, out)
                    time.sleep(0.15)
                    entries = read_log(log_file)
                    starts = [e for e in entries if e[:2] == ["history", "start"] and "fish-pty-check" in e[-1]]
                    self.assertEqual(
                        len(starts),
                        expected_starts,
                        f"private_mode={private_mode}: expected {expected_starts} starts, got {entries}",
                    )
                    # Upstream _atuin_postexec must never fire
                    upstream_ends = [e for e in entries if "upstream-fish-postexec" in e]
                    self.assertEqual(upstream_ends, [], f"Upstream _atuin_postexec leaked: {upstream_ends}")

    def test_fish_mark_output_end_receives_non_empty_history_id(self) -> None:
        assert FISH_BIN is not None
        with tempfile.TemporaryDirectory() as td:
            tmp, bin_dir = pathlib.Path(td), pathlib.Path(td) / "bin"
            bin_dir.mkdir()
            log_file = tmp / "atuin.log"
            mark_log = tmp / "marks.log"
            create_atuin_stub(bin_dir, log_file, mark_log=mark_log)
            env = isolated_env(tmp, bin_dir=bin_dir)
            cfg = tmp / "xdg_config" / "fish" / "config.fish"
            cfg.parent.mkdir(parents=True, exist_ok=True)
            cfg.write_text(
                f'function fish_prompt; printf "{FISH_PROMPT.decode()}"; end\n',
                encoding="utf-8",
            )
            rc_code, out = run_pty_session(
                [FISH_BIN, "-i", "-C", f'source "{FISH_HOOK}"'],
                env=env,
                prompt_marker=FISH_PROMPT,
                inputs=[b"echo mark-order-check\n"],
            )
            self.assertEqual(rc_code, 0, out)
            time.sleep(0.15)
            marks = mark_log.read_text(encoding="utf-8").splitlines() if mark_log.exists() else []
            self.assertIn("MARK_START:stub-hist-id-001", marks)
            self.assertIn("MARK_END:0:stub-hist-id-001", marks)
            self.assertFalse(
                any(m.startswith("MARK_END_EMPTY:") for m in marks),
                f"_atuin_mark_output_end called after ATUIN_HISTORY_ID was erased: {marks}",
            )

    def test_fish_pty_ignorespace_and_nonzero_exit_status(self) -> None:
        assert FISH_BIN is not None
        with tempfile.TemporaryDirectory() as td:
            tmp, bin_dir = pathlib.Path(td), pathlib.Path(td) / "bin"
            bin_dir.mkdir()
            log_file = tmp / "atuin.log"
            create_atuin_stub(bin_dir, log_file)
            env = isolated_env(tmp, bin_dir=bin_dir)
            cfg = tmp / "xdg_config" / "fish" / "config.fish"
            cfg.parent.mkdir(parents=True, exist_ok=True)
            cfg.write_text(
                f'function fish_prompt; printf "{FISH_PROMPT.decode()}"; end\n',
                encoding="utf-8",
            )
            rc_code, out = run_pty_session(
                [FISH_BIN, "-i", "-C", f'source "{FISH_HOOK}"'],
                env=env,
                prompt_marker=FISH_PROMPT,
                inputs=[
                    b"   echo fish-secret\n",
                    b"false\n",
                    b"sh -c 'exit 42'\n",
                ],
            )
            self.assertEqual(rc_code, 0, out)
            time.sleep(0.15)
            entries = read_log(log_file)
            starts = [e[-1] for e in entries if e[:2] == ["history", "start"]]
            ends = [e for e in entries if e[:2] == ["history", "end"]]
            self.assertEqual([s for s in starts if s != "exit 0"], ["false", "sh -c 'exit 42'"])
            end_exits = [e[e.index("--exit") + 1] for e in ends if "--exit" in e]
            self.assertIn("1", end_exits, f"Missing exit 1 in {ends}")
            self.assertIn("42", end_exits, f"Missing exit 42 in {ends}")

    def test_fish_noninteractive_is_noop(self) -> None:
        assert FISH_BIN is not None
        with tempfile.TemporaryDirectory() as td:
            tmp, bin_dir = pathlib.Path(td), pathlib.Path(td) / "bin"
            bin_dir.mkdir()
            log_file = tmp / "atuin.log"
            create_atuin_stub(bin_dir, log_file)
            env = isolated_env(tmp, bin_dir=bin_dir)
            res = subprocess.run(
                [FISH_BIN, "-c", f'source "{FISH_HOOK}"; emit fish_preexec "echo noninteractive"'],
                env=env,
                capture_output=True,
                text=True,
                check=False,
                timeout=10,
            )
            self.assertEqual(res.returncode, 0, res.stderr)
            self.assertEqual(res.stderr, "")
            self.assertEqual(read_log(log_file), [], "Non-interactive Fish must not invoke atuin")


if __name__ == "__main__":
    unittest.main()
