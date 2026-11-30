"""Unit tests for scripts/ourio-check.sh."""

import shutil
import stat
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

_REPO_ROOT = Path(__file__).resolve().parents[2]
_CHECK_SH = _REPO_ROOT / "scripts" / "ourio-check.sh"
_CHECK_PY = _REPO_ROOT / ".github" / "ouro" / "check_hygiene.py"


def _write(path: Path, text: str) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")


def _write_exec(path: Path, text: str) -> None:
    _write(path, text)
    path.chmod(path.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)


def _make_clean_repo(root: Path) -> None:
    _write(
        root / "rust-toolchain.toml",
        '[toolchain]\nchannel = "1.100.0"\nprofile = "minimal"\ncomponents = ["rustfmt", "clippy"]\n',
    )
    _write(
        root / "Cargo.toml",
        '[workspace]\nmembers = ["rio-vt"]\n[workspace.package]\nrust-version = "1.100.0"\n',
    )
    _write(
        root / "rio-vt" / "Cargo.toml",
        '[package]\nname = "rio-vt"\nversion = "0.6.0"\n',
    )
    _write(
        root / "Cargo.lock",
        '[[package]]\nname = "rio-vt"\nversion = "0.6.0"\n',
    )
    _write(root / "docs" / "ourio" / "NOTES.md", "# Notes\n" * 10)


def _setup_script_repo(
    tmp: Path,
    *,
    rustc_ver: str = "rustc 1.100.0 (0ef1bc386 2026-11-09)",
    cargo_ver: str = "cargo 1.100.0 (3acc79c0c 2026-11-05)",
    with_deny: bool = True,
    with_machete: bool = True,
    with_deny_toml: bool = False,
    machete_rc: int = 0,
    machete_out: str = "",
    track_lock: bool = True,
) -> tuple[Path, Path, dict[str, str]]:
    repo = tmp / "repo"
    repo.mkdir()
    _make_clean_repo(repo)
    (repo / "scripts").mkdir(parents=True, exist_ok=True)
    shutil.copy2(_CHECK_SH, repo / "scripts" / "ourio-check.sh")
    (repo / "scripts" / "ourio-check.sh").chmod(0o755)
    (repo / ".github" / "ouro").mkdir(parents=True, exist_ok=True)
    shutil.copy2(_CHECK_PY, repo / ".github" / "ouro" / "check_hygiene.py")
    _write(
        repo / ".github" / "ouro" / "test_stub.py",
        "import unittest\nclass T(unittest.TestCase):\n    def test_ok(self): pass\n",
    )
    if with_deny_toml:
        _write(repo / "deny.toml", "[bans]\n")

    subprocess.run(["/usr/bin/git", "init", "-q"], cwd=repo, check=True)
    if track_lock:
        subprocess.run(["/usr/bin/git", "add", "Cargo.lock"], cwd=repo, check=True)

    log_file = tmp / "invocations.log"
    cargo_bin = tmp / "cargo_bin"
    gate_bin = tmp / "gate_bin"
    cargo_bin.mkdir()
    gate_bin.mkdir()

    _write_exec(
        cargo_bin / "rustc",
        f'#!/usr/bin/env bash\necho "rustc $*" >> "{log_file}"\n'
        f'if [ "${{1:-}}" = "--version" ]; then echo "{rustc_ver}"; exit 0; fi\nexit 0\n',
    )
    _write_exec(
        cargo_bin / "rustdoc",
        f'#!/usr/bin/env bash\necho "rustdoc $*" >> "{log_file}"\nexit 0\n',
    )
    _write_exec(
        cargo_bin / "cargo",
        f'#!/usr/bin/env bash\necho "cargo $* [WRAPPERS=${{RUSTC_WRAPPER+set}}:${{RUSTC_WRAPPER:-}}|${{RUSTC_WORKSPACE_WRAPPER+set}}:${{RUSTC_WORKSPACE_WRAPPER:-}}]" >> "{log_file}"\n'
        f'if [ "${{1:-}}" = "--version" ]; then echo "{cargo_ver}"; exit 0; fi\nexit 0\n',
    )
    if with_deny:
        _write_exec(
            gate_bin / "cargo-deny",
            f'#!/usr/bin/env bash\necho "cargo-deny $* [CARGO=${{CARGO:-}} RUSTC=${{RUSTC:-}} RUSTDOC=${{RUSTDOC:-}}]" >> "{log_file}"\nexit 0\n',
        )
    if with_machete:
        _write_exec(
            gate_bin / "cargo-machete",
            f'#!/usr/bin/env bash\necho "cargo-machete $* [CARGO=${{CARGO:-}} RUSTC=${{RUSTC:-}} RUSTDOC=${{RUSTDOC:-}}]" >> "{log_file}"\n'
            f"cat <<'MACHETE_EOF'\n{machete_out}MACHETE_EOF\nexit {machete_rc}\n",
        )

    env = {
        "PATH": "/usr/bin:/bin",
        "HOME": str(tmp / "empty_home"),
        "OURO_PYTHON": sys.executable,
        "OURO_CARGO": str(cargo_bin / "cargo"),
        "OURO_GATE_TOOLS": str(gate_bin),
    }
    return repo, log_file, env


class OurioCheckScriptTests(unittest.TestCase):
    def _run(self, repo: Path, args: list[str], env: dict[str, str]):
        return subprocess.run(
            ["/usr/bin/env", "bash", str(repo / "scripts" / "ourio-check.sh"), *args],
            cwd=repo,
            env=env,
            capture_output=True,
            text=True,
        )

    def test_offline_mode_skips_redundant_sync_tests_and_passes(self):
        with tempfile.TemporaryDirectory() as tmp:
            repo, _, env = _setup_script_repo(Path(tmp))
            proc = self._run(repo, [], env)
            self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)

    def test_strict_clippy_without_workstation_exits_two(self):
        with tempfile.TemporaryDirectory() as tmp:
            repo, _, env = _setup_script_repo(Path(tmp))
            proc = self._run(repo, ["--strict-clippy"], env)
            self.assertEqual(proc.returncode, 2, proc.stdout + proc.stderr)
            self.assertIn("--workstation", proc.stderr)

    def test_missing_gate_tools_fail_closed_with_not_run(self):
        for with_deny, with_machete, label in (
            (False, True, "cargo-deny"),
            (True, False, "cargo-machete"),
        ):
            with self.subTest(missing=label), tempfile.TemporaryDirectory() as tmp:
                repo, _, env = _setup_script_repo(
                    Path(tmp), with_deny=with_deny, with_machete=with_machete
                )
                proc = self._run(repo, ["--workstation"], env)
                self.assertEqual(proc.returncode, 1, proc.stdout + proc.stderr)
                self.assertIn("NOT RUN", proc.stdout + proc.stderr)

    def test_rejects_mismatched_or_nightly_toolchain(self):
        with tempfile.TemporaryDirectory() as tmp:
            repo, _, env = _setup_script_repo(
                Path(tmp), rustc_ver="rustc 1.85.0 (abcdef123 2025-02-20)"
            )
            proc = self._run(repo, ["--workstation"], env)
            self.assertEqual(proc.returncode, 1, proc.stdout + proc.stderr)
            self.assertIn("1.100.0", proc.stderr)

        with tempfile.TemporaryDirectory() as tmp:
            repo, _, env = _setup_script_repo(
                Path(tmp), rustc_ver="rustc 1.100.0-nightly (abcdef123 2026-11-09)"
            )
            proc = self._run(repo, ["--workstation"], env)
            self.assertEqual(proc.returncode, 1, proc.stdout + proc.stderr)
            self.assertIn("nightly", proc.stderr.lower())

    def test_rejects_all_forbidden_override_env_vars_including_empty_values(self):
        cases = (
            ("RUSTUP_TOOLCHAIN", "stable"),
            ("RUSTC_BOOTSTRAP", "1"),
            ("RUSTC", "/usr/bin/rustc"),
            ("RUSTC", ""),
            ("RUSTDOC", "/usr/bin/rustdoc"),
            ("RUSTC_WRAPPER", "/usr/bin/true"),
            ("RUSTC_WORKSPACE_WRAPPER", "/usr/bin/true"),
            ("CARGO_BUILD_RUSTC", "/usr/bin/rustc"),
            ("CARGO_BUILD_RUSTC_WRAPPER", "/usr/bin/true"),
            ("CARGO_BUILD_RUSTDOC", "/usr/bin/rustdoc"),
            ("CARGO_ALIAS_B", "build"),
            ("CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUNNER", "/usr/bin/true"),
            ("CARGO_UNSTABLE_BINDGEN", "true"),
            ("__CARGO_TEST_CHANNEL_OVERRIDE_DO_NOT_USE_THIS", "nightly"),
            ("CLIPPY_CONF_DIR", "/tmp"),
            ("RUSTFLAGS", "-C target-cpu=native"),
            ("RUSTFLAGS", ""),
            ("RUSTDOCFLAGS", "--cfg docsrs"),
            ("CARGO_ENCODED_RUSTFLAGS", "-Cdebuginfo=0"),
            ("CARGO_ENCODED_RUSTDOCFLAGS", "--cfg\x1fdocsrs"),
            ("CARGO_BUILD_RUSTFLAGS", "-Dwarnings"),
            ("CARGO_BUILD_RUSTDOCFLAGS", "-Dwarnings"),
            ("CARGO_PROFILE_DEV_RUSTFLAGS", "-Copt-level=0"),
            ("CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS", "-Copt-level=2"),
            ("RUSTFMT", "/usr/bin/true"),
            ("CARGO_BUILD_WARNINGS", "allow"),
            ("CARGO_RESOLVER_LOCKFILE_PATH", "/tmp/Cargo.lock"),
            ("RUSTC_LINKER", "/usr/bin/true"),
        )
        for var, val in cases:
            with self.subTest(env_var=var, val=val), tempfile.TemporaryDirectory() as tmp:
                repo, _, env = _setup_script_repo(Path(tmp))
                env[var] = val
                proc = self._run(repo, ["--workstation"], env)
                self.assertEqual(proc.returncode, 1, proc.stdout + proc.stderr)
                self.assertIn(var, proc.stderr)

    def test_rejects_non_absolute_tool_paths_and_handles_empty_home(self):
        with tempfile.TemporaryDirectory() as tmp:
            repo, _, env = _setup_script_repo(Path(tmp))
            env["OURO_PYTHON"] = "python3"
            proc = self._run(repo, [], env)
            self.assertEqual(proc.returncode, 1, proc.stdout + proc.stderr)
            self.assertIn("absolute", proc.stderr.lower())

        for key, bad_val in (
            ("OURO_GIT", "git"),
            ("OURO_CARGO", "cargo"),
            ("OURO_GATE_TOOLS", "relative/bin"),
            ("OURO_GATE_TOOLS", "/usr/bin:relative/bin"),
            ("OURO_GATE_TOOLS", "/usr/bin:"),
            ("OURO_GATE_TOOLS", ":/usr/bin"),
        ):
            with self.subTest(key=key, val=bad_val), tempfile.TemporaryDirectory() as tmp:
                repo, _, env = _setup_script_repo(Path(tmp))
                env[key] = bad_val
                proc = self._run(repo, ["--workstation"], env)
                self.assertEqual(proc.returncode, 1, proc.stdout + proc.stderr)
                self.assertIn("absolute", proc.stderr.lower())

        with tempfile.TemporaryDirectory() as tmp:
            repo, _, env = _setup_script_repo(Path(tmp))
            env["HOME"] = ""
            env.pop("OURO_GATE_TOOLS", None)
            proc = self._run(repo, ["--workstation"], env)
            self.assertEqual(proc.returncode, 1, proc.stdout + proc.stderr)
            self.assertIn("NOT RUN", proc.stderr)

    def test_workstation_passes_locked_exports_tools_and_handles_deny_modes(self):
        with tempfile.TemporaryDirectory() as tmp:
            repo, log_file, env = _setup_script_repo(Path(tmp), with_deny_toml=False)
            proc = self._run(repo, ["--workstation"], env)
            self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
            lines = log_file.read_text(encoding="utf-8").splitlines()
            for sub in ("check", "test", "doc", "clippy"):
                matching = [l for l in lines if l.startswith(f"cargo {sub} ")]
                self.assertTrue(matching, f"missing cargo {sub} call in {lines}")
                self.assertTrue(
                    all("--locked" in l for l in matching),
                    f"missing --locked in {matching}",
                )
                self.assertTrue(
                    all("[WRAPPERS=set:|set:]" in l for l in matching),
                    f"expected empty exported wrappers in {matching}",
                )
            expected_cargo = env["OURO_CARGO"]
            expected_rustc = str(Path(expected_cargo).parent / "rustc")
            expected_rustdoc = str(Path(expected_cargo).parent / "rustdoc")
            expected_env_tag = (
                f"[CARGO={expected_cargo} RUSTC={expected_rustc} RUSTDOC={expected_rustdoc}]"
            )
            self.assertIn(
                f"cargo-deny deny --locked check bans sources {expected_env_tag}",
                lines,
            )
            self.assertIn(
                f"cargo-machete machete {repo.resolve()} {expected_env_tag}",
                lines,
            )

        with tempfile.TemporaryDirectory() as tmp:
            repo, log_file, env = _setup_script_repo(Path(tmp), with_deny_toml=True)
            proc = self._run(repo, ["--workstation", "--strict-clippy"], env)
            self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
            lines = log_file.read_text(encoding="utf-8").splitlines()
            self.assertTrue(
                any(l.startswith("cargo-deny deny --locked check [") for l in lines),
                lines,
            )
            self.assertTrue(
                any(
                    l.startswith("cargo clippy ") and "--locked" in l and "-D warnings" in l
                    for l in lines
                ),
                lines,
            )

    def test_machete_exit_codes_and_root_sugarloaf_only_exemption(self):
        with tempfile.TemporaryDirectory() as tmp:
            repo, _, env = _setup_script_repo(
                Path(tmp),
                machete_rc=1,
                machete_out="sugarloaf -- ./sugarloaf/Cargo.toml:\n\tapprox\n",
            )
            proc = self._run(repo, ["--workstation"], env)
            self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)

        with tempfile.TemporaryDirectory() as tmp:
            repo, _, env = _setup_script_repo(
                Path(tmp),
                machete_rc=1,
                machete_out="sugarloaf -- ./crates/sugarloaf/Cargo.toml:\n\tapprox\n",
            )
            proc = self._run(repo, ["--workstation"], env)
            self.assertEqual(proc.returncode, 1, proc.stdout + proc.stderr)

        with tempfile.TemporaryDirectory() as tmp:
            repo, _, env = _setup_script_repo(
                Path(tmp),
                machete_rc=1,
                machete_out="ourio-core -- ./ourio/Cargo.toml:\n\tserde\n",
            )
            proc = self._run(repo, ["--workstation"], env)
            self.assertEqual(proc.returncode, 1, proc.stdout + proc.stderr)

        with tempfile.TemporaryDirectory() as tmp:
            repo, _, env = _setup_script_repo(
                Path(tmp),
                machete_rc=2,
                machete_out="error: invalid manifest\n",
            )
            proc = self._run(repo, ["--workstation"], env)
            self.assertEqual(proc.returncode, 1, proc.stdout + proc.stderr)

    def test_rejects_untracked_cargo_lock(self):
        with tempfile.TemporaryDirectory() as tmp:
            repo, _, env = _setup_script_repo(Path(tmp), track_lock=False)
            proc = self._run(repo, ["--workstation"], env)
            self.assertEqual(proc.returncode, 1, proc.stdout + proc.stderr)
            self.assertIn("Cargo.lock", proc.stderr)


if __name__ == "__main__":
    unittest.main()
