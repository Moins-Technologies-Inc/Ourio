"""Unit tests for .github/ouro/check_hygiene.py."""

import io
import json
import tempfile
import unittest
from contextlib import redirect_stderr, redirect_stdout
from pathlib import Path
from unittest import mock

import check_hygiene


def _write(path: Path, text: str) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")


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


class PublicTierBoundaryTests(unittest.TestCase):
    def test_clean_repo_has_no_violations(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            _make_clean_repo(root)
            self.assertEqual(check_hygiene.check_public_tier_boundary(root), [])

    def test_rejects_libs_shared_path_in_cargo_toml(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            _make_clean_repo(root)
            _write(
                root / "rio-vt" / "Cargo.toml",
                '[package]\nname = "rio-vt"\n[dependencies]\nfoo = { path = "../../libs/shared/money" }\n',
            )
            violations = check_hygiene.check_public_tier_boundary(root)
            self.assertTrue(violations)
            self.assertTrue(any("libs/shared" in v.lower() for v in violations))

    def test_rejects_ourowarden_in_cargo_toml(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            _make_clean_repo(root)
            _write(
                root / "Cargo.toml",
                '[workspace.dependencies]\nourowarden = "0.1.0"\n',
            )
            violations = check_hygiene.check_public_tier_boundary(root)
            self.assertTrue(violations)
            self.assertTrue(any("ourowarden" in v.lower() for v in violations))

    def test_rejects_ouronexus_in_cargo_lock(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            _make_clean_repo(root)
            _write(
                root / "Cargo.lock",
                '[[package]]\nname = "ouro-nexus-core"\nversion = "0.1.0"\n',
            )
            violations = check_hygiene.check_public_tier_boundary(root)
            self.assertTrue(violations)
            self.assertTrue(any("ouro-nexus" in v.lower() for v in violations))

    def test_rejects_ssh_git_url_in_cargo_toml(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            _make_clean_repo(root)
            _write(
                root / "Cargo.toml",
                '[workspace.dependencies]\nsecret = { git = "ssh://git@github.com/Moins-Technologies-Inc/private.git" }\n',
            )
            violations = check_hygiene.check_public_tier_boundary(root)
            self.assertTrue(violations)
            self.assertTrue(any("private git url" in v.lower() for v in violations))

    def test_rejects_private_https_repo_url_in_cargo_toml(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            _make_clean_repo(root)
            _write(
                root / "Cargo.toml",
                '[workspace.dependencies]\npanel = { git = "https://github.com/Moins-Technologies-Inc/OuroPanel.git" }\n',
            )
            violations = check_hygiene.check_public_tier_boundary(root)
            self.assertTrue(violations)
            self.assertTrue(any("ouropanel" in v.lower() for v in violations))

    def test_rejects_underscore_compound_private_stems(self):
        for stem in ("ouro_warden_ipc", "ouro_nexus_core", "ourowarden_sdk"):
            with self.subTest(stem=stem), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                _make_clean_repo(root)
                _write(
                    root / "Cargo.toml",
                    f'[workspace.dependencies]\n{stem} = "0.1.0"\n',
                )
                violations = check_hygiene.check_public_tier_boundary(root)
                self.assertTrue(violations, f"expected violation for {stem}")

    def test_rejects_hub_only_repos_historical_aliases_and_backslash_shared(self):
        cases = (
            'foo = "ouro-forge"',
            'foo = "ouro-git-assets"',
            'foo = "ouro-agent-profiles"',
            'foo = { path = "apps/ouro-forge" }',
            'foo = { path = "tools/git-assets" }',
            'foo = { path = "tools/agent-profiles" }',
            'ouro-live = "0.1.0"',
            'ouro-crm = "0.1.0"',
            'ouro-dossier = "0.1.0"',
            r'foo = { path = "libs\\shared\\money" }',
        )
        for line in cases:
            with self.subTest(line=line), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                _make_clean_repo(root)
                _write(
                    root / "Cargo.toml",
                    f"[workspace.dependencies]\n{line}\n",
                )
                violations = check_hygiene.check_public_tier_boundary(root)
                self.assertTrue(violations, f"expected violation for {line}")

    def test_rejects_broadened_private_urls_and_scp_syntax(self):
        urls = (
            "git+ssh://internal.example/org/repo.git",
            "ssh://deploy@internal.example/org/repo.git",
            "git+file:///srv/repos/private.git",
            "file:///srv/repos/private.git",
            "deploy@internal.example:org/repo.git",
        )
        for url in urls:
            with self.subTest(url=url), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                _make_clean_repo(root)
                _write(
                    root / "Cargo.toml",
                    f'[workspace.dependencies]\npriv = {{ git = "{url}" }}\n',
                )
                violations = check_hygiene.check_public_tier_boundary(root)
                self.assertTrue(violations, f"expected violation for {url}")

    def test_scans_cargo_config_and_rejects_escaping_paths(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp) / "repo"
            root.mkdir()
            _make_clean_repo(root)
            _write(
                root / ".cargo" / "config.toml",
                'paths = ["../external-crate"]\n',
            )
            violations = check_hygiene.check_public_tier_boundary(root)
            self.assertTrue(violations)
            self.assertTrue(any("outside" in v.lower() for v in violations))

        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp) / "repo"
            root.mkdir()
            _make_clean_repo(root)
            _write(
                root / ".cargo" / "config",
                '[patch.crates-io]\nfoo = { path = "../secret" }\n',
            )
            violations = check_hygiene.check_public_tier_boundary(root)
            self.assertTrue(violations)
            self.assertTrue(any("outside" in v.lower() for v in violations))

        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp) / "repo"
            root.mkdir()
            _make_clean_repo(root)
            _write(
                root / "rio-vt" / "Cargo.toml",
                '[package]\nname = "rio-vt"\nversion = "0.6.0"\n[dependencies]\nfoo = { path = "../../outside-crate" }\n',
            )
            violations = check_hygiene.check_public_tier_boundary(root)
            self.assertTrue(violations)
            self.assertTrue(any("outside" in v.lower() for v in violations))

        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp) / "repo"
            root.mkdir()
            _make_clean_repo(root)
            _write(
                root / "Cargo.toml",
                '[workspace]\nmembers = ["rio-vt"]\n[patch.crates-io]\nfoo = { path = "../outside-patch" }\n',
            )
            violations = check_hygiene.check_public_tier_boundary(root)
            self.assertTrue(violations)
            self.assertTrue(any("outside" in v.lower() for v in violations))

    def test_rejects_toml_unicode_and_multiline_escapes_for_private_names(self):
        cases = (
            ("Cargo.toml", '[workspace.dependencies]\nfoo = "ouro\\u002dpanel"\n'),
            ("Cargo.toml", '[workspace.dependencies]\nfoo = """ouro-\\\npanel"""\n'),
            ("Cargo.toml", '[workspace.dependencies]\n"ouro\\u002dwarden" = "0.1.0"\n'),
            ("Cargo.lock", '[[package]]\nname = "ouro\\u002dnexus"\nversion = "0.1.0"\n'),
            (".cargo/config.toml", '[alias]\ntest = "ouro\\u002dforge"\n'),
        )
        for rel, content in cases:
            with self.subTest(rel=rel, content=content), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                _make_clean_repo(root)
                _write(root / rel, content)
                violations = check_hygiene.check_public_tier_boundary(root)
                self.assertTrue(violations, f"expected violation for {rel}: {content!r}")

    def test_rejects_invalid_utf8_and_toml_parse_errors_in_cargo_files(self):
        for rel in ("Cargo.toml", "Cargo.lock", ".cargo/config.toml"):
            with self.subTest(kind="utf8", rel=rel), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                _make_clean_repo(root)
                target = root / rel
                target.parent.mkdir(parents=True, exist_ok=True)
                target.write_bytes(b'[package]\nname = "\xff\xfe"\n')
                violations = check_hygiene.check_public_tier_boundary(root)
                self.assertTrue(violations, f"expected UTF-8 violation for {rel}")

        for rel in ("Cargo.lock", ".cargo/config.toml"):
            with self.subTest(kind="toml", rel=rel), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                _make_clean_repo(root)
                _write(root / rel, "not valid = [toml\n")
                violations = check_hygiene.check_public_tier_boundary(root)
                self.assertTrue(violations, f"expected TOML parse violation for {rel}")

    def test_follows_cargo_config_includes_and_rejects_out_of_repo_and_cycles(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp) / "repo"
            root.mkdir()
            _make_clean_repo(root)
            _write(root / ".cargo" / "config.toml", 'include = "extra.toml"\n')
            _write(root / ".cargo" / "extra.toml", '[alias]\nx = "ouro\\u002dpanel"\n')
            violations = check_hygiene.check_public_tier_boundary(root)
            self.assertTrue(violations)

        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp) / "repo"
            root.mkdir()
            _make_clean_repo(root)
            _write(
                root / ".cargo" / "config.toml",
                'include = [{ path = "sub/inc.toml" }]\n',
            )
            _write(
                root / ".cargo" / "sub" / "inc.toml",
                'paths = ["../../outside"]\n',
            )
            violations = check_hygiene.check_public_tier_boundary(root)
            self.assertTrue(violations)
            self.assertTrue(any("outside" in v.lower() for v in violations))

        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp) / "repo"
            root.mkdir()
            _make_clean_repo(root)
            _write(
                root / ".cargo" / "config.toml",
                'include = ["../extra.toml"]\n',
            )
            _write(
                root / "extra.toml",
                'paths = ["outside"]\n',
            )
            violations = check_hygiene.check_public_tier_boundary(root)
            self.assertTrue(violations)
            self.assertTrue(any("outside" in v.lower() for v in violations))

        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp) / "repo"
            root.mkdir()
            _make_clean_repo(root)
            _write(root / ".cargo" / "config.toml", 'include = ["../../outside.toml"]\n')
            violations = check_hygiene.check_public_tier_boundary(root)
            self.assertTrue(violations)
            self.assertTrue(any("outside" in v.lower() for v in violations))

        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp) / "repo"
            root.mkdir()
            _make_clean_repo(root)
            _write(root / ".cargo" / "config.toml", 'include = "a.toml"\n')
            _write(root / ".cargo" / "a.toml", 'include = "b.toml"\n')
            _write(root / ".cargo" / "b.toml", 'include = "a.toml"\n')
            self.assertEqual(check_hygiene.check_public_tier_boundary(root), [])

    def test_rejects_cargo_config_lockfile_path_and_escaping_build_http_paths(self):
        cases = (
            ('[resolver]\nlockfile-path = "../outside/Cargo.lock"\n', "lockfile"),
            ('[resolver]\nlockfile-path = "other/Cargo.lock"\n', "lockfile"),
            ('[build]\ntarget-dir = "../outside-target"\n', "outside"),
            ('[build]\nbuild-dir = "../outside-build"\n', "outside"),
            ('[http]\ncainfo = "../outside/ca.pem"\n', "outside"),
            ('[http]\nproxy-cainfo = "../outside/proxy-ca.pem"\n', "outside"),
        )
        for content, expected in cases:
            with self.subTest(content=content), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp) / "repo"
                root.mkdir()
                _make_clean_repo(root)
                _write(root / ".cargo" / "config.toml", content)
                violations = check_hygiene.check_public_tier_boundary(root)
                self.assertTrue(violations, f"expected violation for {content!r}")
                self.assertTrue(
                    any(expected in v.lower() for v in violations), violations
                )

    def test_rejects_workspace_glob_symlink_escape_and_symlinked_cargo_paths(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp) / "repo"
            outside = Path(tmp) / "outside" / "money"
            root.mkdir()
            outside.mkdir(parents=True)
            _make_clean_repo(root)
            _write(outside / "Cargo.toml", '[package]\nname = "money"\n')
            (root / "crates").mkdir()
            (root / "crates" / "money").symlink_to(outside)
            _write(
                root / "Cargo.toml",
                '[workspace]\nmembers = ["crates/*"]\ndefault-members = ["crates/*"]\n',
            )
            violations = check_hygiene.check_public_tier_boundary(root)
            self.assertTrue(violations)
            self.assertTrue(any("outside" in v.lower() for v in violations), violations)

        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp) / "repo"
            outside_cfg = Path(tmp) / "outside_cargo"
            root.mkdir()
            outside_cfg.mkdir()
            _make_clean_repo(root)
            _write(outside_cfg / "config.toml", '[alias]\nb = "build"\n')
            (root / ".cargo").symlink_to(outside_cfg)
            violations = check_hygiene.check_public_tier_boundary(root)
            self.assertTrue(violations)
            self.assertTrue(any("symlink" in v.lower() for v in violations), violations)

        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp) / "repo"
            outside_file = Path(tmp) / "outside.toml"
            root.mkdir()
            _make_clean_repo(root)
            _write(outside_file, '[alias]\nb = "build"\n')
            (root / ".cargo").mkdir()
            (root / ".cargo" / "config.toml").symlink_to(outside_file)
            violations = check_hygiene.check_public_tier_boundary(root)
            self.assertTrue(violations)
            self.assertTrue(any("symlink" in v.lower() for v in violations), violations)

    def test_rejects_escaping_manifest_target_paths_and_scans_node_modules(self):
        cases = (
            ("rio-vt/Cargo.toml", '[package]\nname = "rio-vt"\nworkspace = "../../outside"\n'),
            ("rio-vt/Cargo.toml", '[package]\nname = "rio-vt"\nbuild = "../../outside/build.rs"\n'),
            ("rio-vt/Cargo.toml", '[package]\nname = "rio-vt"\nbuild = ["../../outside/build.rs"]\n'),
            ("rio-vt/Cargo.toml", '[package]\nname = "rio-vt"\n[lib]\npath = "../../outside/lib.rs"\n'),
            ("rio-vt/Cargo.toml", '[package]\nname = "rio-vt"\n[[bin]]\nname = "b"\npath = "../../outside/main.rs"\n'),
            ("rio-vt/Cargo.toml", '[package]\nname = "rio-vt"\n[[example]]\nname = "e"\npath = "../../outside/ex.rs"\n'),
            ("rio-vt/Cargo.toml", '[package]\nname = "rio-vt"\n[[test]]\nname = "t"\npath = "../../outside/t.rs"\n'),
            ("rio-vt/Cargo.toml", '[package]\nname = "rio-vt"\n[[bench]]\nname = "b"\npath = "../../outside/b.rs"\n'),
            ("node_modules/evil/Cargo.toml", '[package]\nname = "evil"\n[dependencies]\nfoo = { path = "../../../outside" }\n'),
            ("rio-vt/target/Cargo.toml", '[package]\nname = "nested"\n[dependencies]\nfoo = { path = "../../../outside" }\n'),
        )
        for rel, content in cases:
            with self.subTest(rel=rel, content=content), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp) / "repo"
                root.mkdir()
                _make_clean_repo(root)
                _write(root / rel, content)
                violations = check_hygiene.check_public_tier_boundary(root)
                self.assertTrue(violations, f"expected violation for {rel}: {content!r}")
                self.assertTrue(any("outside" in v.lower() for v in violations), violations)

    def test_rejects_escaping_workspace_members_default_members_and_underscore_deps(self):
        cases = (
            ("Cargo.toml", '[workspace]\nmembers = ["../outside-member"]\n'),
            ("Cargo.toml", '[workspace]\nmembers = ["rio-vt"]\ndefault-members = ["../outside-default"]\n'),
            ("rio-vt/Cargo.toml", '[package]\nname = "rio-vt"\n[dev_dependencies]\nfoo = { path = "../../outside" }\n'),
            ("rio-vt/Cargo.toml", '[package]\nname = "rio-vt"\n[build_dependencies]\nfoo = { path = "../../outside" }\n'),
            ("rio-vt/Cargo.toml", '[package]\nname = "rio-vt"\n[target.\'cfg(unix)\'.dev_dependencies]\nfoo = { path = "../../outside" }\n'),
            ("rio-vt/Cargo.toml", '[package]\nname = "rio-vt"\n[target.\'cfg(unix)\'.build_dependencies]\nfoo = { path = "../../outside" }\n'),
        )
        for rel, content in cases:
            with self.subTest(rel=rel, content=content), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp) / "repo"
                root.mkdir()
                _make_clean_repo(root)
                _write(root / rel, content)
                violations = check_hygiene.check_public_tier_boundary(root)
                self.assertTrue(violations, f"expected violation for {rel}: {content!r}")
                self.assertTrue(any("outside" in v.lower() for v in violations))

    def test_rejects_workspace_glob_lexical_dotdot_collapse(self):
        cases = (
            ("nonexistent/*/../../../outside", False, "members"),
            ("crates/*/../../../outside", True, "members"),
            ("nonexistent/*/../../../*", False, "members"),
            ("nonexistent/*/../../../outside", False, "default-members"),
        )
        for pattern, create_crates, ws_key in cases:
            with self.subTest(pattern=pattern, ws_key=ws_key), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp) / "repo"
                root.mkdir()
                _make_clean_repo(root)
                if create_crates:
                    (root / "crates").mkdir()
                _write(
                    root / "Cargo.toml",
                    f'[workspace]\n{ws_key} = ["{pattern}"]\n',
                )
                violations = check_hygiene.check_public_tier_boundary(root)
                self.assertTrue(violations, f"expected violation for {ws_key}={pattern!r}")

    def test_rescans_manifest_as_cargo_config_when_included_later(self):
        payloads = (
            '[package]\nname = "a"\nversion = "0.1.0"\n[build]\ntarget-dir = "../outside"\n',
            'paths = ["../outside"]\n[package]\nname = "a"\nversion = "0.1.0"\n',
        )
        for payload in payloads:
            with self.subTest(payload=payload), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp) / "repo"
                root.mkdir()
                _make_clean_repo(root)
                _write(root / "a" / "Cargo.toml", payload)
                _write(
                    root / "z" / ".cargo" / "config.toml",
                    'include = "../../a/Cargo.toml"\n',
                )
                violations = check_hygiene.check_public_tier_boundary(root)
                self.assertTrue(violations, f"expected violation for included manifest: {payload!r}")
                self.assertTrue(any("outside" in v.lower() for v in violations), violations)

    def test_rejects_root_target_paths_and_include_ancestor_symlinks(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp) / "repo"
            root.mkdir()
            _make_clean_repo(root)
            _write(
                root / "Cargo.toml",
                '[package]\nname = "app"\nversion = "0.1.0"\n[dependencies]\nevil = { path = "target/evil" }\n',
            )
            violations = check_hygiene.check_public_tier_boundary(root)
            self.assertTrue(violations)
            self.assertTrue(any("target" in v.lower() for v in violations), violations)

        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp) / "repo"
            root.mkdir()
            _make_clean_repo(root)
            _write(
                root / ".cargo" / "config.toml",
                '[build]\ntarget-dir = "target/custom"\nbuild-dir = "target/build"\n',
            )
            self.assertEqual(check_hygiene.check_public_tier_boundary(root), [])

        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp) / "repo"
            root.mkdir()
            _make_clean_repo(root)
            _write(root / "real_dir" / "inc.toml", '[alias]\nb = "build"\n')
            (root / ".cargo").mkdir(parents=True, exist_ok=True)
            (root / ".cargo" / "link_dir").symlink_to(root / "real_dir")
            _write(root / ".cargo" / "config.toml", 'include = "link_dir/inc.toml"\n')
            violations = check_hygiene.check_public_tier_boundary(root)
            self.assertTrue(violations)
            self.assertTrue(
                any("include path" in v.lower() and "symlink" in v.lower() for v in violations),
                violations,
            )


class ToolchainPinTests(unittest.TestCase):
    def test_accepts_exact_1_100_0_and_newer(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            _make_clean_repo(root)
            self.assertEqual(check_hygiene.check_toolchain_pin(root), [])
            _write(root / "rust-toolchain.toml", '[toolchain]\nchannel = "1.101.2"\n')
            self.assertEqual(check_hygiene.check_toolchain_pin(root), [])

    def test_rejects_missing_toolchain_file(self):
        with tempfile.TemporaryDirectory() as tmp:
            violations = check_hygiene.check_toolchain_pin(Path(tmp))
            self.assertTrue(violations)

    def test_rejects_non_exact_channel(self):
        for bad in ("stable", "nightly", "1.100", "1.100.0-beta.1"):
            with self.subTest(channel=bad), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                _write(root / "rust-toolchain.toml", f'[toolchain]\nchannel = "{bad}"\n')
                violations = check_hygiene.check_toolchain_pin(root)
                self.assertTrue(violations, f"expected violation for {bad}")

    def test_rejects_version_below_1_100_0(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            _write(root / "rust-toolchain.toml", '[toolchain]\nchannel = "1.99.0"\n')
            violations = check_hygiene.check_toolchain_pin(root)
            self.assertTrue(violations)

    def test_rejects_non_dict_toolchain_table_without_crashing(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            _write(root / "rust-toolchain.toml", 'toolchain = "1.100.0"\n')
            violations = check_hygiene.check_toolchain_pin(root)
            self.assertTrue(violations)

    def test_rejects_toolchain_path_and_legacy_file(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            _write(
                root / "rust-toolchain.toml",
                '[toolchain]\nchannel = "1.100.0"\npath = "/opt/rust"\n',
            )
            violations = check_hygiene.check_toolchain_pin(root)
            self.assertTrue(any("path" in v.lower() for v in violations))

        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            _make_clean_repo(root)
            _write(root / "rust-toolchain", "1.100.0\n")
            violations = check_hygiene.check_toolchain_pin(root)
            self.assertTrue(any("rust-toolchain" in v for v in violations))

    def test_rejects_leading_zeros_and_whitespace_in_channel(self):
        for bad in ("01.100.0", "1.0100.0", "1.100.00", " 1.100.0", "1.100.0 ", "1.100.0\n"):
            with self.subTest(channel=bad), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                escaped = bad.replace("\n", "\\n")
                _write(
                    root / "rust-toolchain.toml",
                    f'[toolchain]\nchannel = "{escaped}"\n',
                )
                violations = check_hygiene.check_toolchain_pin(root)
                self.assertTrue(violations, f"expected violation for {bad!r}")


class OwnedLineCapTests(unittest.TestCase):
    def test_allows_800_lines_and_ignores_upstream_dirs(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            _make_clean_repo(root)
            _write(root / "docs" / "ourio" / "EXACT.md", "line\n" * 800)
            _write(root / "rio-vt" / "large_upstream.rs", "// upstream\n" * 1500)
            self.assertEqual(check_hygiene.check_owned_line_cap(root), [])

    def test_rejects_801_lines_in_owned_dirs_and_agents_md(self):
        for rel in (
            "docs/ourio/BIG.md",
            "scripts/big.sh",
            ".github/ouro/big.py",
            "ourio/big.rs",
            "frontends/rioterm/src/ourio/big.rs",
            "docs/wiki/big.md",
            "AGENTS.md",
        ):
            with self.subTest(rel=rel), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                _make_clean_repo(root)
                _write(root / rel, "line\n" * 801)
                violations = check_hygiene.check_owned_line_cap(root)
                self.assertTrue(violations, f"expected line-cap violation for {rel}")
                self.assertTrue(any("801" in v for v in violations))

    def test_rioterm_ourio_dir_is_owned_but_upstream_rioterm_files_are_not(self):
        self.assertIn("frontends/rioterm/src/ourio", check_hygiene.OWNED_DIRS)
        self.assertIn("docs/wiki", check_hygiene.OWNED_DIRS)
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            _make_clean_repo(root)
            _write(root / "frontends/rioterm/src/application.rs", "// up\n" * 2900)
            _write(root / "frontends/rioterm/src/ourio/ok.rs", "// ours\n" * 800)
            self.assertEqual(check_hygiene.check_owned_line_cap(root), [])

    def test_flags_pyc_binary_and_oserror_in_owned_dirs(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            _make_clean_repo(root)
            pyc = root / ".github" / "ouro" / "stale.pyc"
            pyc.parent.mkdir(parents=True, exist_ok=True)
            pyc.write_bytes(b"\x00\x01bytecode")
            violations = check_hygiene.check_owned_line_cap(root)
            self.assertTrue(any(".pyc" in v for v in violations))

        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            _make_clean_repo(root)
            bin_file = root / "scripts" / "blob.bin"
            bin_file.parent.mkdir(parents=True, exist_ok=True)
            bin_file.write_bytes(b"ELF\x00binary")
            violations = check_hygiene.check_owned_line_cap(root)
            self.assertTrue(any("binary" in v.lower() for v in violations))

        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            _make_clean_repo(root)
            broken = root / "scripts" / "dangling"
            broken.parent.mkdir(parents=True, exist_ok=True)
            broken.symlink_to(root / "does-not-exist")
            violations = check_hygiene.check_owned_line_cap(root)
            self.assertTrue(violations)

    def test_rejects_non_utf8_file_in_owned_dir(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            _make_clean_repo(root)
            bad = root / "scripts" / "bad.txt"
            bad.parent.mkdir(parents=True, exist_ok=True)
            bad.write_bytes(b"hello\xff\xfeworld\n")
            violations = check_hygiene.check_owned_line_cap(root)
            self.assertTrue(violations)
            self.assertTrue(any("utf-8" in v.lower() for v in violations))

    def test_rejects_file_and_directory_symlinks_in_owned_paths(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            _make_clean_repo(root)
            link_file = root / "scripts" / "link.sh"
            link_file.parent.mkdir(parents=True, exist_ok=True)
            link_file.symlink_to(root / "docs" / "ourio" / "NOTES.md")
            violations = check_hygiene.check_owned_line_cap(root)
            self.assertTrue(violations)
            self.assertTrue(any("symlink" in v.lower() for v in violations))

        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            _make_clean_repo(root)
            link_dir = root / "scripts" / "target"
            link_dir.parent.mkdir(parents=True, exist_ok=True)
            link_dir.symlink_to(root / "docs")
            violations = check_hygiene.check_owned_line_cap(root)
            self.assertTrue(violations)
            self.assertTrue(any("symlink" in v.lower() for v in violations))

        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            _make_clean_repo(root)
            (root / "AGENTS.md").symlink_to(root / "docs" / "ourio" / "NOTES.md")
            violations = check_hygiene.check_owned_line_cap(root)
            self.assertTrue(violations)
            self.assertTrue(any("symlink" in v.lower() for v in violations))

        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp) / "repo"
            outside_docs = Path(tmp) / "outside_docs"
            root.mkdir()
            (outside_docs / "ourio").mkdir(parents=True)
            _write(outside_docs / "ourio" / "BIG.md", "line\n" * 805)
            (root / "docs").symlink_to(outside_docs)
            violations = check_hygiene.check_owned_line_cap(root)
            self.assertTrue(violations)
            self.assertTrue(any("symlink" in v.lower() for v in violations), violations)

        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            _make_clean_repo(root)
            _write(root / "scripts" / "node_modules" / "big.js", "line\n" * 801)
            violations = check_hygiene.check_owned_line_cap(root)
            self.assertTrue(violations)
            self.assertTrue(any("801" in v for v in violations), violations)


class CliTests(unittest.TestCase):
    def test_cli_exits_zero_and_prints_json_on_clean_repo(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            _make_clean_repo(root)
            out = io.StringIO()
            with mock.patch.object(
                check_hygiene, "run_upstream_sync_tests", return_value=(True, "Ran 19 tests\nOK")
            ):
                with redirect_stdout(out):
                    rc = check_hygiene.main(["--repo-root", str(root), "--json"])
            self.assertEqual(rc, 0)
            payload = json.loads(out.getvalue())
            self.assertTrue(payload["ok"])
            self.assertTrue(payload["upstream_sync_tests"]["ok"])

    def test_cli_exits_one_when_any_check_fails(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            _make_clean_repo(root)
            _write(root / "rust-toolchain.toml", '[toolchain]\nchannel = "stable"\n')
            out = io.StringIO()
            err = io.StringIO()
            with mock.patch.object(
                check_hygiene, "run_upstream_sync_tests", return_value=(True, "OK")
            ):
                with redirect_stdout(out), redirect_stderr(err):
                    rc = check_hygiene.main(["--repo-root", str(root)])
            self.assertEqual(rc, 1)
            self.assertIn("toolchain", err.getvalue().lower())

    def test_cli_runs_real_upstream_sync_tests_in_this_repo(self):
        repo_root = Path(__file__).resolve().parents[2]
        ok, output = check_hygiene.run_upstream_sync_tests(repo_root)
        self.assertTrue(ok, output)
        self.assertIn("OK", output)


if __name__ == "__main__":
    unittest.main()
