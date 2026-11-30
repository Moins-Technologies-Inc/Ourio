#!/usr/bin/env python3
"""Automated shell harness tests for Ourio Atuin shell hooks (#19 / OUR-M3-2).

All tests execute inside disposable temporary HOME/XDG_CONFIG_HOME directories
and never read or mutate real user dotfiles.
"""

from __future__ import annotations

import math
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
    SHELLCHECK_BIN,
    ZSH_BIN,
    ZSH_HOOK,
    create_atuin_stub as _create_atuin_stub,
    isolated_env as _isolated_env,
    read_log as _read_log,
    sha256_file as _sha256,
)


class SyntaxAndContractTests(unittest.TestCase):
    """Verify syntax and static contract invariants for all three shell hooks."""

    @unittest.skipUnless(FISH_BIN, "fish not installed")
    def test_fish_syntax_valid(self) -> None:
        assert FISH_BIN is not None
        self.assertTrue(FISH_HOOK.is_file(), f"Missing {FISH_HOOK}")
        res = subprocess.run([FISH_BIN, "-n", str(FISH_HOOK)], capture_output=True, text=True, check=False)
        self.assertEqual(res.returncode, 0, res.stderr)

    @unittest.skipUnless(BASH_BIN, "bash not installed")
    def test_bash_syntax_valid(self) -> None:
        assert BASH_BIN is not None
        self.assertTrue(BASH_HOOK.is_file(), f"Missing {BASH_HOOK}")
        res = subprocess.run([BASH_BIN, "-n", str(BASH_HOOK)], capture_output=True, text=True, check=False)
        self.assertEqual(res.returncode, 0, res.stderr)

    @unittest.skipUnless(SHELLCHECK_BIN, "shellcheck not installed")
    def test_bash_shellcheck_clean(self) -> None:
        assert SHELLCHECK_BIN is not None
        self.assertTrue(BASH_HOOK.is_file(), f"Missing {BASH_HOOK}")
        res = subprocess.run(
            [SHELLCHECK_BIN, "-s", "bash", str(BASH_HOOK)], capture_output=True, text=True, check=False
        )
        self.assertEqual(res.returncode, 0, res.stdout + res.stderr)

    def test_zsh_hook_static_contract(self) -> None:
        self.assertTrue(ZSH_HOOK.is_file(), f"Missing {ZSH_HOOK}")
        text = ZSH_HOOK.read_text(encoding="utf-8")
        for token in (
            "[[ -o interactive ]] || return 0",
            "OURIO_PLAIN",
            "OURIO_ATUIN_DISABLE",
            "OURIO_ATUIN_DISABLE_CTRL_R",
            "OURIO_PRIVATE_MODE",
            "__OURIO_ATUIN_HOOK_LOADED",
            "interactive_comments",
            "unsetopt interactive_comments",
            "add-zsh-hook",
            "--disable-up-arrow",
            "_zsh_autosuggest_strategy_atuin",
            "__ourio_atuin_zshaddhistory",
            "__ourio_atuin_preexec",
            "__ourio_atuin_precmd",
            "zshaddhistory_functions=(__ourio_atuin_zshaddhistory ${zshaddhistory_functions:#__ourio_atuin_zshaddhistory})",
            "precmd_functions=(__ourio_atuin_precmd",
        ):
            self.assertIn(token, text, f"Missing {token} in {ZSH_HOOK}")
        precmd_body = text.split("__ourio_atuin_precmd()", 1)[1]
        self.assertIn(
            "__OURIO_ATUIN_SKIP_NEXT=0",
            precmd_body,
            f"Missing __OURIO_ATUIN_SKIP_NEXT=0 reset in __ourio_atuin_precmd of {ZSH_HOOK}",
        )
        if ZSH_BIN:
            res = subprocess.run([ZSH_BIN, "-n", str(ZSH_HOOK)], capture_output=True, text=True, check=False)
            self.assertEqual(res.returncode, 0, res.stderr)


@unittest.skipUnless(FISH_BIN, "fish not installed")
class FishHookTests(unittest.TestCase):
    """Real /usr/bin/fish behavioral, privacy, hook-preservation, and perf tests."""

    def _run_fish(
        self,
        tmp_dir: pathlib.Path,
        script: str,
        *,
        bin_dir: pathlib.Path | None = None,
        extra_env: dict[str, str] | None = None,
        fish_args: list[str] | None = None,
        strip_atuin: bool = False,
    ) -> subprocess.CompletedProcess[str]:
        assert FISH_BIN is not None
        env = _isolated_env(tmp_dir, bin_dir=bin_dir, extra=extra_env, strip_atuin=strip_atuin)
        cmd = [FISH_BIN, "-i", *(fish_args or []), "-c", script]
        return subprocess.run(cmd, env=env, capture_output=True, text=True, check=False, timeout=15)

    def test_fish_normal_command_records_start_and_end(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            tmp, bin_dir = pathlib.Path(td), pathlib.Path(td) / "bin"
            bin_dir.mkdir()
            log_file = tmp / "atuin.log"
            _create_atuin_stub(bin_dir, log_file)
            script = f'source "{FISH_HOOK}"; emit fish_preexec "echo hello world"; true; emit fish_postexec "echo hello world"; sleep 0.1'
            res = self._run_fish(tmp, script, bin_dir=bin_dir)
            self.assertEqual(res.returncode, 0, res.stderr)
            self.assertEqual(res.stderr, "")
            entries = _read_log(log_file)
            init_calls = [e for e in entries if e[:2] == ["init", "fish"]]
            self.assertEqual(len(init_calls), 1, f"Unexpected init calls: {entries}")
            self.assertIn("--disable-up-arrow", init_calls[0])
            starts = [e for e in entries if e[:2] == ["history", "start"]]
            ends = [e for e in entries if e[:2] == ["history", "end"]]
            self.assertEqual(len(starts), 1, f"Expected 1 start, got {entries}")
            self.assertEqual(starts[0][-1], "echo hello world")
            self.assertEqual(len(ends), 1, f"Expected 1 end, got {entries}")
            self.assertIn("stub-hist-id-001", ends[0])

    def test_fish_private_mode_records_zero_commands(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            tmp, bin_dir = pathlib.Path(td), pathlib.Path(td) / "bin"
            bin_dir.mkdir()
            log_file = tmp / "atuin.log"
            _create_atuin_stub(bin_dir, log_file)
            script = f'source "{FISH_HOOK}"; emit fish_preexec "secret-cmd --token xyz"; true; emit fish_postexec "secret-cmd --token xyz"; sleep 0.05'
            res = self._run_fish(tmp, script, bin_dir=bin_dir, fish_args=["--private"])
            self.assertEqual(res.returncode, 0, res.stderr)
            self.assertEqual(res.stderr, "")
            entries = _read_log(log_file)
            self.assertEqual(len([e for e in entries if e[:2] == ["init", "fish"]]), 1)
            self.assertEqual([e for e in entries if e and e[0] == "history"], [])

    def test_fish_ourio_private_mode_records_zero_commands(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            tmp, bin_dir = pathlib.Path(td), pathlib.Path(td) / "bin"
            bin_dir.mkdir()
            log_file = tmp / "atuin.log"
            _create_atuin_stub(bin_dir, log_file)
            script = f'source "{FISH_HOOK}"; emit fish_preexec "private-cmd"; true; emit fish_postexec "private-cmd"'
            res = self._run_fish(tmp, script, bin_dir=bin_dir, extra_env={"OURIO_PRIVATE_MODE": "1"})
            self.assertEqual(res.returncode, 0, res.stderr)
            self.assertEqual(res.stderr, "")
            entries = _read_log(log_file)
            self.assertEqual(len([e for e in entries if e[:2] == ["init", "fish"]]), 1)
            self.assertEqual([e for e in entries if e and e[0] == "history"], [])

    def test_fish_ignorespace_records_zero_commands(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            tmp, bin_dir = pathlib.Path(td), pathlib.Path(td) / "bin"
            bin_dir.mkdir()
            log_file = tmp / "atuin.log"
            _create_atuin_stub(bin_dir, log_file)
            script = f'source "{FISH_HOOK}"; emit fish_preexec " leading-space"; emit fish_postexec " leading-space"; emit fish_preexec "\tleading-tab"; emit fish_postexec "\tleading-tab"'
            res = self._run_fish(tmp, script, bin_dir=bin_dir)
            self.assertEqual(res.returncode, 0, res.stderr)
            self.assertEqual(res.stderr, "")
            entries = _read_log(log_file)
            self.assertEqual(len([e for e in entries if e[:2] == ["init", "fish"]]), 1)
            self.assertEqual([e for e in entries if e and e[0] == "history"], [])

    def test_fish_preserves_existing_user_preexec_and_postexec(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            tmp, bin_dir = pathlib.Path(td), pathlib.Path(td) / "bin"
            bin_dir.mkdir()
            log_file, user_log = tmp / "atuin.log", tmp / "user_hooks.log"
            _create_atuin_stub(bin_dir, log_file)
            script = f"""
function user_preexec --on-event fish_preexec
    echo "USER_PRE:$argv[1]" >> "{user_log}"
end
function user_postexec --on-event fish_postexec
    echo "USER_POST:$argv[1]" >> "{user_log}"
end
source "{FISH_HOOK}"
emit fish_preexec "ls -la"
true
emit fish_postexec "ls -la"
sleep 0.1
"""
            res = self._run_fish(tmp, script, bin_dir=bin_dir)
            self.assertEqual(res.returncode, 0, res.stderr)
            self.assertEqual(res.stderr, "")
            self.assertEqual(user_log.read_text(encoding="utf-8").splitlines(), ["USER_PRE:ls -la", "USER_POST:ls -la"])
            self.assertEqual(len([e for e in _read_log(log_file) if e[:2] == ["history", "start"]]), 1)

    def test_fish_escape_hatches_noop(self) -> None:
        for label, extra, strip in (
            ("OURIO_PLAIN=1", {"OURIO_PLAIN": "1"}, False),
            ("OURIO_ATUIN_DISABLE=1", {"OURIO_ATUIN_DISABLE": "1"}, False),
            ("missing_atuin", None, True),
        ):
            with self.subTest(case=label):
                with tempfile.TemporaryDirectory() as td:
                    tmp, bin_dir = pathlib.Path(td), pathlib.Path(td) / "bin"
                    bin_dir.mkdir()
                    log_file = tmp / "atuin.log"
                    if not strip:
                        _create_atuin_stub(bin_dir, log_file)
                    script = f'source "{FISH_HOOK}"; emit fish_preexec "echo hi"; true; emit fish_postexec "echo hi"'
                    res = self._run_fish(tmp, script, bin_dir=None if strip else bin_dir, extra_env=extra, strip_atuin=strip)
                    self.assertEqual(res.returncode, 0, res.stderr)
                    self.assertEqual(res.stderr, "")
                    self.assertEqual(_read_log(log_file), [])

    def test_fish_double_source_is_idempotent(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            tmp, bin_dir = pathlib.Path(td), pathlib.Path(td) / "bin"
            bin_dir.mkdir()
            log_file = tmp / "atuin.log"
            _create_atuin_stub(bin_dir, log_file)
            script = f'source "{FISH_HOOK}"; source "{FISH_HOOK}"; emit fish_preexec "echo once"; true; emit fish_postexec "echo once"; sleep 0.1'
            res = self._run_fish(tmp, script, bin_dir=bin_dir)
            self.assertEqual(res.returncode, 0, res.stderr)
            entries = _read_log(log_file)
            self.assertEqual(len([e for e in entries if e[:2] == ["init", "fish"]]), 1)
            self.assertEqual(len([e for e in entries if e[:2] == ["history", "start"]]), 1)

    def test_fish_disable_ctrl_r_passes_flag(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            tmp, bin_dir = pathlib.Path(td), pathlib.Path(td) / "bin"
            bin_dir.mkdir()
            log_file = tmp / "atuin.log"
            _create_atuin_stub(bin_dir, log_file)
            res = self._run_fish(tmp, f'source "{FISH_HOOK}"', bin_dir=bin_dir, extra_env={"OURIO_ATUIN_DISABLE_CTRL_R": "1"})
            self.assertEqual(res.returncode, 0, res.stderr)
            init_calls = [e for e in _read_log(log_file) if e[:2] == ["init", "fish"]]
            self.assertEqual(len(init_calls), 1)
            self.assertIn("--disable-up-arrow", init_calls[0])
            self.assertIn("--disable-ctrl-r", init_calls[0])

    def test_fish_config_dir_respects_user_override(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            tmp, bin_dir = pathlib.Path(td), pathlib.Path(td) / "bin"
            bin_dir.mkdir()
            _create_atuin_stub(bin_dir, tmp / "atuin.log")
            res1 = self._run_fish(
                tmp, f'source "{FISH_HOOK}"; printf "%s" "$ATUIN_CONFIG_DIR"',
                bin_dir=bin_dir, extra_env={"OURIO_ATUIN_CONFIG_DIR": "/tmp/ourio-atuin-default"},
            )
            self.assertEqual(res1.returncode, 0, res1.stderr)
            self.assertEqual(res1.stdout, "/tmp/ourio-atuin-default")
            res2 = self._run_fish(
                tmp, f'source "{FISH_HOOK}"; printf "%s" "$ATUIN_CONFIG_DIR"',
                bin_dir=bin_dir,
                extra_env={"OURIO_ATUIN_CONFIG_DIR": "/tmp/ourio-atuin-default", "ATUIN_CONFIG_DIR": "/tmp/user-explicit"},
            )
            self.assertEqual(res2.returncode, 0, res2.stderr)
            self.assertEqual(res2.stdout, "/tmp/user-explicit")

    def test_fish_preexec_latency_p95_under_10ms(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            tmp, bin_dir = pathlib.Path(td), pathlib.Path(td) / "bin"
            bin_dir.mkdir()
            log_file = tmp / "atuin.log"
            _create_atuin_stub(bin_dir, log_file)
            script = f"""
source "{FISH_HOOK}"
for i in (seq 1 25)
    set -l t0 (date +%s%N)
    __ourio_atuin_preexec "echo bench-$i"
    set -l t1 (date +%s%N)
    echo (math "($t1 - $t0) / 1000000")
end
"""
            res = self._run_fish(tmp, script, bin_dir=bin_dir)
            self.assertEqual(res.returncode, 0, res.stderr)
            self.assertEqual(res.stderr, "")
            samples = sorted(float(x) for x in res.stdout.strip().splitlines())
            self.assertEqual(len(samples), 25)
            p95_ms = samples[math.ceil(0.95 * len(samples)) - 1]
            self.assertLess(p95_ms, 10.0, f"Fish preexec p95 {p95_ms:.2f}ms >= 10ms")

    def test_fish_postexec_non_blocking_with_slow_atuin(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            tmp, bin_dir = pathlib.Path(td), pathlib.Path(td) / "bin"
            bin_dir.mkdir()
            marker = tmp / "end_done.marker"
            _create_atuin_stub(bin_dir, tmp / "atuin.log", end_sleep_s=0.5, end_marker=marker)
            script = f"""
source "{FISH_HOOK}"
__ourio_atuin_preexec "echo slow-end"
set -l t0 (date +%s%N)
true
__ourio_atuin_postexec "echo slow-end"
set -l t1 (date +%s%N)
echo (math "($t1 - $t0) / 1000000")
"""
            res = self._run_fish(tmp, script, bin_dir=bin_dir)
            self.assertEqual(res.returncode, 0, res.stderr)
            self.assertEqual(res.stderr, "")
            elapsed_ms = float(res.stdout.strip().splitlines()[-1])
            self.assertLess(elapsed_ms, 150.0, f"Fish postexec blocked foreground for {elapsed_ms:.1f}ms")
            deadline = time.monotonic() + 2.0
            while time.monotonic() < deadline and not marker.exists():
                time.sleep(0.05)
            self.assertTrue(marker.exists(), "Background atuin history end did not complete")

    def test_fish_zero_mutation_of_user_dotfiles(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            tmp, bin_dir = pathlib.Path(td), pathlib.Path(td) / "bin"
            bin_dir.mkdir()
            _create_atuin_stub(bin_dir, tmp / "atuin.log")
            cfg_file = tmp / "xdg_config" / "fish" / "config.fish"
            cfg_file.parent.mkdir(parents=True, exist_ok=True)
            cfg_file.write_text("# user sentinel\nset -g USER_SENTINEL 1\n", encoding="utf-8")
            before_hash = _sha256(cfg_file)
            res = self._run_fish(tmp, f'source "{FISH_HOOK}"; emit fish_preexec "echo ok"; emit fish_postexec "echo ok"; sleep 0.05', bin_dir=bin_dir)
            self.assertEqual(res.returncode, 0, res.stderr)
            self.assertEqual(res.stderr, "")
            self.assertEqual(_sha256(cfg_file), before_hash)


@unittest.skipUnless(BASH_BIN, "bash not installed")
class BashHookTests(unittest.TestCase):
    """Real /usr/bin/bash behavioral, privacy, hook-preservation, and perf tests."""

    def _run_bash(
        self,
        tmp_dir: pathlib.Path,
        script: str,
        *,
        bin_dir: pathlib.Path | None = None,
        extra_env: dict[str, str] | None = None,
        strip_atuin: bool = False,
    ) -> subprocess.CompletedProcess[str]:
        assert BASH_BIN is not None
        env = _isolated_env(tmp_dir, bin_dir=bin_dir, extra=extra_env, strip_atuin=strip_atuin)
        return subprocess.run(
            [BASH_BIN, "--norc", "--noprofile", "-i", "-c", script],
            env=env, capture_output=True, text=True, check=False, timeout=15,
        )

    def test_bash_normal_command_records_start_and_end(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            tmp, bin_dir = pathlib.Path(td), pathlib.Path(td) / "bin"
            bin_dir.mkdir()
            log_file = tmp / "atuin.log"
            _create_atuin_stub(bin_dir, log_file)
            script = f'source "{BASH_HOOK}"\n__ourio_atuin_preexec "echo bash-hello"\ntrue\n__ourio_atuin_postexec'
            res = self._run_bash(tmp, script, bin_dir=bin_dir)
            self.assertEqual(res.returncode, 0, res.stderr)
            deadline = time.monotonic() + 1.0
            entries = _read_log(log_file)
            while time.monotonic() < deadline and not any(e[:2] == ["history", "end"] for e in entries):
                time.sleep(0.02)
                entries = _read_log(log_file)
            init_calls = [e for e in entries if e[:2] == ["init", "bash"]]
            self.assertEqual(len(init_calls), 1)
            self.assertIn("--disable-up-arrow", init_calls[0])
            starts = [e for e in entries if e[:2] == ["history", "start"]]
            ends = [e for e in entries if e[:2] == ["history", "end"]]
            self.assertEqual(len(starts), 1, f"Unexpected starts: {starts}")
            self.assertEqual(starts[0][-1], "echo bash-hello")
            self.assertEqual(len(ends), 1)

    def test_bash_ignorespace_and_private_mode_record_zero_commands(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            tmp, bin_dir = pathlib.Path(td), pathlib.Path(td) / "bin"
            bin_dir.mkdir()
            log_file = tmp / "atuin.log"
            _create_atuin_stub(bin_dir, log_file)
            script = f"""
source "{BASH_HOOK}"
__ourio_atuin_preexec " secret-space"
__ourio_atuin_postexec
__ourio_atuin_preexec $'\\tsecret-tab'
__ourio_atuin_postexec
OURIO_PRIVATE_MODE=1 __ourio_atuin_preexec "secret-private"
__ourio_atuin_postexec
"""
            res = self._run_bash(tmp, script, bin_dir=bin_dir)
            self.assertEqual(res.returncode, 0, res.stderr)
            self.assertEqual([e for e in _read_log(log_file) if e and e[0] == "history"], [])

    def test_bash_preserves_prompt_command_string(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            tmp, bin_dir = pathlib.Path(td), pathlib.Path(td) / "bin"
            bin_dir.mkdir()
            log_file, user_log = tmp / "atuin.log", tmp / "user_pc.log"
            _create_atuin_stub(bin_dir, log_file)
            script = f'user_pc() {{ echo "USER_PC_STR" >> "{user_log}"; }}\nPROMPT_COMMAND="user_pc"\nsource "{BASH_HOOK}"\n__ourio_atuin_preexec "echo hi"\neval "$PROMPT_COMMAND"\nsleep 0.1'
            res = self._run_bash(tmp, script, bin_dir=bin_dir)
            self.assertEqual(res.returncode, 0, res.stderr)
            self.assertEqual(user_log.read_text(encoding="utf-8").splitlines(), ["USER_PC_STR"])
            self.assertEqual(len([e for e in _read_log(log_file) if e[:2] == ["history", "start"]]), 1)

    def test_bash_preserves_prompt_command_array(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            tmp, bin_dir = pathlib.Path(td), pathlib.Path(td) / "bin"
            bin_dir.mkdir()
            log_file, user_log = tmp / "atuin.log", tmp / "user_pc_arr.log"
            _create_atuin_stub(bin_dir, log_file)
            script = f'user_pc1() {{ echo "PC1" >> "{user_log}"; }}\nuser_pc2() {{ echo "PC2" >> "{user_log}"; }}\nPROMPT_COMMAND=(user_pc1 user_pc2)\nsource "{BASH_HOOK}"\nfor cmd in "${{PROMPT_COMMAND[@]}}"; do eval "$cmd"; done\nsleep 0.1'
            res = self._run_bash(tmp, script, bin_dir=bin_dir)
            self.assertEqual(res.returncode, 0, res.stderr)
            self.assertEqual(user_log.read_text(encoding="utf-8").splitlines(), ["PC1", "PC2"])

    def test_bash_does_not_overwrite_existing_debug_trap(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            tmp, bin_dir = pathlib.Path(td), pathlib.Path(td) / "bin"
            bin_dir.mkdir()
            _create_atuin_stub(bin_dir, tmp / "atuin.log")
            script = f'trap \'user_dbg\' DEBUG\nsource "{BASH_HOOK}"\ntrap -p DEBUG'
            res = self._run_bash(tmp, script, bin_dir=bin_dir)
            self.assertEqual(res.returncode, 0, res.stderr)
            self.assertIn("user_dbg", res.stdout)

    def test_bash_escape_hatches_noop(self) -> None:
        for label, extra, strip in (
            ("OURIO_PLAIN=1", {"OURIO_PLAIN": "1"}, False),
            ("OURIO_ATUIN_DISABLE=1", {"OURIO_ATUIN_DISABLE": "1"}, False),
            ("missing_atuin", None, True),
        ):
            with self.subTest(case=label):
                with tempfile.TemporaryDirectory() as td:
                    tmp, bin_dir = pathlib.Path(td), pathlib.Path(td) / "bin"
                    bin_dir.mkdir()
                    log_file = tmp / "atuin.log"
                    if not strip:
                        _create_atuin_stub(bin_dir, log_file)
                    res = self._run_bash(tmp, f'source "{BASH_HOOK}"', bin_dir=None if strip else bin_dir, extra_env=extra, strip_atuin=strip)
                    self.assertEqual(res.returncode, 0, res.stderr)
                    self.assertEqual(_read_log(log_file), [])

    def test_bash_double_source_is_idempotent(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            tmp, bin_dir = pathlib.Path(td), pathlib.Path(td) / "bin"
            bin_dir.mkdir()
            log_file = tmp / "atuin.log"
            _create_atuin_stub(bin_dir, log_file)
            res = self._run_bash(tmp, f'source "{BASH_HOOK}"\nsource "{BASH_HOOK}"\nprintf "%s" "$PROMPT_COMMAND"', bin_dir=bin_dir)
            self.assertEqual(res.returncode, 0, res.stderr)
            self.assertEqual(res.stdout.count("__ourio_atuin_pre_prompt"), 1)
            self.assertEqual(res.stdout.count("__ourio_atuin_post_prompt"), 1)
            self.assertEqual(len([e for e in _read_log(log_file) if e[:2] == ["init", "bash"]]), 1)

    def test_bash_disable_ctrl_r_passes_flag(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            tmp, bin_dir = pathlib.Path(td), pathlib.Path(td) / "bin"
            bin_dir.mkdir()
            log_file = tmp / "atuin.log"
            _create_atuin_stub(bin_dir, log_file)
            res = self._run_bash(tmp, f'source "{BASH_HOOK}"', bin_dir=bin_dir, extra_env={"OURIO_ATUIN_DISABLE_CTRL_R": "1"})
            self.assertEqual(res.returncode, 0, res.stderr)
            init_calls = [e for e in _read_log(log_file) if e[:2] == ["init", "bash"]]
            self.assertEqual(len(init_calls), 1)
            self.assertIn("--disable-up-arrow", init_calls[0])
            self.assertIn("--disable-ctrl-r", init_calls[0])

    def test_bash_postexec_non_blocking_with_slow_atuin(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            tmp, bin_dir = pathlib.Path(td), pathlib.Path(td) / "bin"
            bin_dir.mkdir()
            marker = tmp / "bash_end_done.marker"
            _create_atuin_stub(bin_dir, tmp / "atuin.log", end_sleep_s=0.5, end_marker=marker)
            script = f'source "{BASH_HOOK}"\n__ourio_atuin_preexec "echo slow-bash-end"\nt0=$(date +%s%N)\ntrue\n__ourio_atuin_postexec\nt1=$(date +%s%N)\nprintf "%s\\n" "$(( (t1 - t0) / 1000000 ))"'
            res = self._run_bash(tmp, script, bin_dir=bin_dir)
            self.assertEqual(res.returncode, 0, res.stderr)
            elapsed_ms = float(res.stdout.strip().splitlines()[-1])
            self.assertLess(elapsed_ms, 150.0, f"Bash postexec blocked foreground for {elapsed_ms:.1f}ms")
            deadline = time.monotonic() + 2.0
            while time.monotonic() < deadline and not marker.exists():
                time.sleep(0.05)
            self.assertTrue(marker.exists(), "Background bash atuin history end did not complete")

    def test_bash_zero_mutation_of_user_dotfiles(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            tmp, bin_dir = pathlib.Path(td), pathlib.Path(td) / "bin"
            bin_dir.mkdir()
            _create_atuin_stub(bin_dir, tmp / "atuin.log")
            bashrc = tmp / "home" / ".bashrc"
            bashrc.parent.mkdir(parents=True, exist_ok=True)
            bashrc.write_text("# user bashrc sentinel\n", encoding="utf-8")
            before_hash = _sha256(bashrc)
            res = self._run_bash(tmp, f'source "{BASH_HOOK}"; __ourio_atuin_preexec "echo ok"; __ourio_atuin_postexec; sleep 0.05', bin_dir=bin_dir)
            self.assertEqual(res.returncode, 0, res.stderr)
            self.assertEqual(_sha256(bashrc), before_hash)


@unittest.skipUnless(ZSH_BIN, "zsh not installed on this host")
class ZshHookTests(unittest.TestCase):
    """Real zsh tests when zsh is installed."""

    def test_zsh_hooks_privacy_and_preservation(self) -> None:
        assert ZSH_BIN is not None
        with tempfile.TemporaryDirectory() as td:
            tmp, bin_dir = pathlib.Path(td), pathlib.Path(td) / "bin"
            bin_dir.mkdir()
            log_file, user_log = tmp / "atuin.log", tmp / "user_zsh.log"
            _create_atuin_stub(bin_dir, log_file)
            env = _isolated_env(tmp, bin_dir=bin_dir)
            script = f"""
autoload -Uz add-zsh-hook
unsetopt interactive_comments
user_pre() {{ print -r -- "USER_PRE:$1" >> "{user_log}"; }}
user_post() {{ print -r -- "USER_POST" >> "{user_log}"; }}
add-zsh-hook preexec user_pre
add-zsh-hook precmd user_post
source "{ZSH_HOOK}"
[[ -o interactive_comments ]] && print -r -- "INTERACTIVE_COMMENTS_LEAKED" >> "{user_log}"
__dispatch_zshaddhistory() {{ local fn; for fn in "${{zshaddhistory_functions[@]}}"; do "$fn" "$1"; done; }}
__dispatch_preexec() {{ local fn; for fn in "${{preexec_functions[@]}}"; do "$fn" "$1"; done; }}
__dispatch_precmd() {{ local fn; for fn in "${{precmd_functions[@]}}"; do "$fn"; done; }}
__dispatch_zshaddhistory $' leading-secret\\n'
__dispatch_preexec "leading-secret"
__dispatch_precmd
OURIO_PRIVATE_MODE=1 __dispatch_preexec "private-secret"
__dispatch_precmd
__dispatch_zshaddhistory $'echo zsh-ok\\n'
__dispatch_preexec "echo zsh-ok"
__dispatch_precmd
sleep 0.1
"""
            res = subprocess.run([ZSH_BIN, "--no-rcs", "-i", "-c", script], env=env, capture_output=True, text=True, check=False, timeout=15)
            self.assertEqual(res.returncode, 0, res.stderr)
            starts = [e for e in _read_log(log_file) if e[:2] == ["history", "start"]]
            self.assertEqual(len(starts), 1)
            self.assertEqual(starts[0][-1], "echo zsh-ok")
            user_lines = user_log.read_text(encoding="utf-8").splitlines() if user_log.exists() else []
            self.assertNotIn("INTERACTIVE_COMMENTS_LEAKED", user_lines)
            self.assertIn("USER_PRE:echo zsh-ok", user_lines)
            self.assertIn("USER_POST", user_lines)


if __name__ == "__main__":
    unittest.main()
