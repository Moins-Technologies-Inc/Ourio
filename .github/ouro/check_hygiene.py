"""Fork hygiene and public-tier boundary gate for Ourio (Linux x86_64).

Checks:
1. Public-tier boundary: no `libs/shared`, private-tier crate/product names
   (e.g. OuroWarden, OuroNexus, OuroPanel, ...), hub-only repos, historical
   aliases, private git/file URLs, or paths escaping the repository root in any
   `Cargo.toml`, `Cargo.lock`, `.cargo/config.toml`, or `.cargo/config`.
2. Toolchain pin: `rust-toolchain.toml` sets an exact semver `channel`
   (`X.Y.Z`, no leading zeros or whitespace) >= `1.100.0`, without
   `[toolchain].path` or a legacy `rust-toolchain` file.
3. Line cap & file hygiene: every file under Ourio-owned paths (`docs/ourio/`,
   `scripts/`, `.github/ouro/`, `ourio/`, `AGENTS.md`) is readable UTF-8 text,
   not `.pyc` or binary, and <= 800 lines (upstream Rio files untouched).
4. Upstream sync tests: runs `.github/ouro/test_upstream_sync.py`.
"""

import argparse
import json
import os
import re
import subprocess
import sys
import tomllib
from pathlib import Path

MIN_TOOLCHAIN = (1, 100, 0)
MAX_OWNED_LINES = 800
OWNED_DIRS = ("docs/ourio", "docs/wiki", "scripts", ".github/ouro", "ourio", "frontends/rioterm/src/ourio")
OWNED_FILES = ("AGENTS.md",)

_SEMVER_RE = re.compile(
    r"^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\Z"
)

_PRIVATE_PATTERNS: tuple[tuple[str, re.Pattern[str]], ...] = (
    ("libs/shared reference", re.compile(r"libs[/\\]+shared", re.IGNORECASE)),
    (
        "hub-only private path",
        re.compile(
            r"(?:apps[/\\]+ouro-forge|tools[/\\]+(?:git-assets|agent-profiles))",
            re.IGNORECASE,
        ),
    ),
    (
        "private-tier dependency",
        re.compile(
            r"(?<![A-Za-z0-9])(?:ouro[-_]?(?:warden|nexus|panel|dialogue|circle|"
            r"accounting|money|licensing|database|contracts|identity|policy|"
            r"audit|keys|agent[-_]?enterprise|growth[-_]?engine|jobs|release|"
            r"email|models[-_]?ts|forge|git[-_]?assets|agent[-_]?profiles|"
            r"live|crm|dossier))(?![A-Za-z0-9])",
            re.IGNORECASE,
        ),
    ),
    (
        "private git URL",
        re.compile(
            r"(?:(?:git\+)?ssh://|(?:git\+)?file://|"
            r"(?<![:/A-Za-z0-9._-])[A-Za-z0-9._-]+@[A-Za-z0-9.-]+:)",
            re.IGNORECASE,
        ),
    ),
)

_OWNED_SKIP_DIRS = {".git", "target"}


def _walk_cargo_files(repo_root_resolved: Path) -> tuple[list[Path], list[str]]:
    files: list[Path] = []
    violations: list[str] = []
    for dirpath, dirnames, filenames in os.walk(repo_root_resolved, followlinks=False):
        cur = Path(dirpath)
        kept_dirs: list[str] = []
        for d in sorted(dirnames):
            if d == ".git":
                continue
            if cur == repo_root_resolved and d == "target":
                continue
            dir_path = cur / d
            if dir_path.is_symlink():
                rel = dir_path.relative_to(repo_root_resolved).as_posix()
                violations.append(f"{rel}: forbidden symlink directory")
                continue
            try:
                dir_resolved = dir_path.resolve()
            except OSError as err:
                rel = dir_path.relative_to(repo_root_resolved).as_posix()
                violations.append(f"{rel}: directory could not be resolved ({err})")
                continue
            if not dir_resolved.is_relative_to(repo_root_resolved):
                rel = dir_path.relative_to(repo_root_resolved).as_posix()
                violations.append(f"{rel}: directory resolves outside repository root")
                continue
            kept_dirs.append(d)
        dirnames[:] = kept_dirs
        is_cargo_dir = cur.name == ".cargo"
        for name in sorted(filenames):
            if name in ("Cargo.toml", "Cargo.lock") or (
                is_cargo_dir and name in ("config.toml", "config")
            ):
                files.append(cur / name)
            elif name == ".cargo" and (cur / name).is_symlink():
                rel = (cur / name).relative_to(repo_root_resolved).as_posix()
                violations.append(f"{rel}: forbidden symlink")
    return files, violations


def _glob_static_prefix(pattern: str) -> str:
    prefix_parts: list[str] = []
    for part in Path(pattern).parts:
        if any(ch in part for ch in "*?["):
            break
        prefix_parts.append(part)
    return str(Path(*prefix_parts)) if prefix_parts else "."


def _has_dotdot_after_wildcard(pattern: str) -> bool:
    seen_wildcard = False
    for part in Path(pattern).parts:
        if any(ch in part for ch in "*?["):
            seen_wildcard = True
        elif seen_wildcard and part == "..":
            return True
    return False


def _has_symlink_component(
    raw_path: str, base_dir: Path, repo_root_resolved: Path
) -> bool:
    p = Path(raw_path)
    if p.is_absolute():
        if p.is_relative_to(repo_root_resolved):
            cur = repo_root_resolved
            parts = p.relative_to(repo_root_resolved).parts
        else:
            cur = Path(p.anchor)
            parts = p.parts[1:]
    else:
        cur = base_dir
        parts = p.parts
    for part in parts:
        cur = cur / part
        if cur.is_symlink():
            return True
    return False


def _check_path_within_repo(
    raw_path: str,
    base_dir: Path,
    repo_root_resolved: Path,
    rel: str,
    context: str,
    *,
    allow_target_dir: bool = False,
) -> str | None:
    try:
        resolved = (base_dir / raw_path).resolve()
    except OSError as err:
        return f"{rel}: {context} path {raw_path!r} could not be resolved ({err})"
    if not resolved.is_relative_to(repo_root_resolved):
        return (
            f"{rel}: {context} path {raw_path!r} resolves outside repository root"
        )
    if not allow_target_dir and resolved.is_relative_to(repo_root_resolved / "target"):
        return (
            f"{rel}: {context} path {raw_path!r} resolves inside skipped root target/ directory"
        )
    return None


def _collect_dep_table_paths(
    table: object, base_dir: Path, repo_root_resolved: Path, rel: str, context: str
) -> list[str]:
    violations: list[str] = []
    if not isinstance(table, dict):
        return violations
    for dep_name, spec in table.items():
        if isinstance(spec, dict):
            path_val = spec.get("path")
            if isinstance(path_val, str):
                err = _check_path_within_repo(
                    path_val, base_dir, repo_root_resolved, rel, f"{context}.{dep_name}"
                )
                if err:
                    violations.append(err)
    return violations


_DEP_SECTIONS = (
    "dependencies",
    "dev-dependencies",
    "dev_dependencies",
    "build-dependencies",
    "build_dependencies",
)


def _scan_toml_strings(obj: object, rel: str, key_path: str = "") -> list[str]:
    violations: list[str] = []
    if isinstance(obj, dict):
        for key, val in obj.items():
            child_path = f"{key_path}.{key}" if key_path else str(key)
            if isinstance(key, str):
                for label, pattern in _PRIVATE_PATTERNS:
                    match = pattern.search(key)
                    if match:
                        violations.append(
                            f"{rel}: TOML key {child_path!r}: forbidden {label} ({match.group(0)!r})"
                        )
            violations.extend(_scan_toml_strings(val, rel, child_path))
    elif isinstance(obj, list):
        for idx, item in enumerate(obj):
            violations.extend(_scan_toml_strings(item, rel, f"{key_path}[{idx}]"))
    elif isinstance(obj, str):
        for label, pattern in _PRIVATE_PATTERNS:
            match = pattern.search(obj)
            if match:
                violations.append(
                    f"{rel}: TOML value {key_path!r}: forbidden {label} ({match.group(0)!r})"
                )
    return violations


def _extract_cargo_includes(
    data: dict, rel: str
) -> tuple[list[tuple[str, bool]], list[str]]:
    raw_inc = data.get("include")
    if raw_inc is None:
        return [], []
    items = raw_inc if isinstance(raw_inc, list) else [raw_inc]
    entries: list[tuple[str, bool]] = []
    violations: list[str] = []
    for item in items:
        if isinstance(item, str):
            entries.append((item, False))
        elif isinstance(item, dict) and isinstance(item.get("path"), str):
            entries.append((item["path"], bool(item.get("optional", False))))
        else:
            violations.append(f"{rel}: invalid Cargo config include entry ({item!r})")
    return entries, violations


def _check_toml_escaping_paths(
    path: Path, data: dict, repo_root_resolved: Path, rel: str, is_cargo_config: bool
) -> list[str]:
    violations: list[str] = []
    base_dir = path.parent.parent if is_cargo_config else path.parent

    if is_cargo_config:
        paths_val = data.get("paths")
        if isinstance(paths_val, list):
            for entry in paths_val:
                if isinstance(entry, str):
                    err = _check_path_within_repo(
                        entry, base_dir, repo_root_resolved, rel, "paths"
                    )
                    if err:
                        violations.append(err)
        sources = data.get("source")
        if isinstance(sources, dict):
            for src_name, spec in sources.items():
                if isinstance(spec, dict):
                    for key in ("directory", "local-registry"):
                        val = spec.get(key)
                        if isinstance(val, str):
                            err = _check_path_within_repo(
                                val,
                                base_dir,
                                repo_root_resolved,
                                rel,
                                f"source.{src_name}.{key}",
                            )
                            if err:
                                violations.append(err)
        resolver = data.get("resolver")
        if isinstance(resolver, dict) and "lockfile-path" in resolver:
            lock_val = resolver.get("lockfile-path")
            if not isinstance(lock_val, str):
                violations.append(f"{rel}: resolver.lockfile-path must be a string")
            else:
                err = _check_path_within_repo(
                    lock_val,
                    base_dir,
                    repo_root_resolved,
                    rel,
                    "resolver.lockfile-path",
                )
                if err:
                    violations.append(err)
                elif (base_dir / lock_val).resolve() != (
                    repo_root_resolved / "Cargo.lock"
                ):
                    violations.append(
                        f"{rel}: resolver.lockfile-path {lock_val!r} must resolve to root Cargo.lock"
                    )
        for section, keys in (
            ("build", ("target-dir", "build-dir")),
            ("http", ("cainfo", "proxy-cainfo")),
        ):
            tbl = data.get(section)
            if isinstance(tbl, dict):
                for key in keys:
                    val = tbl.get(key)
                    if isinstance(val, str):
                        err = _check_path_within_repo(
                            val,
                            base_dir,
                            repo_root_resolved,
                            rel,
                            f"{section}.{key}",
                            allow_target_dir=(section == "build"),
                        )
                        if err:
                            violations.append(err)
    else:
        for sec in _DEP_SECTIONS:
            violations.extend(
                _collect_dep_table_paths(
                    data.get(sec), base_dir, repo_root_resolved, rel, sec
                )
            )
        pkg = data.get("package")
        if isinstance(pkg, dict):
            ws_path = pkg.get("workspace")
            if isinstance(ws_path, str):
                err = _check_path_within_repo(
                    ws_path, base_dir, repo_root_resolved, rel, "package.workspace"
                )
                if err:
                    violations.append(err)
            build_val = pkg.get("build")
            build_items = build_val if isinstance(build_val, list) else [build_val]
            for item in build_items:
                if isinstance(item, str):
                    err = _check_path_within_repo(
                        item, base_dir, repo_root_resolved, rel, "package.build"
                    )
                    if err:
                        violations.append(err)
        lib_tbl = data.get("lib")
        if isinstance(lib_tbl, dict):
            lib_path = lib_tbl.get("path")
            if isinstance(lib_path, str):
                err = _check_path_within_repo(
                    lib_path, base_dir, repo_root_resolved, rel, "lib.path"
                )
                if err:
                    violations.append(err)
        for target_key in ("bin", "example", "test", "bench"):
            entries = data.get(target_key)
            tables = entries if isinstance(entries, list) else [entries]
            for idx, tbl in enumerate(tables):
                if isinstance(tbl, dict):
                    t_path = tbl.get("path")
                    if isinstance(t_path, str):
                        err = _check_path_within_repo(
                            t_path,
                            base_dir,
                            repo_root_resolved,
                            rel,
                            f"{target_key}[{idx}].path",
                        )
                        if err:
                            violations.append(err)
        ws = data.get("workspace")
        if isinstance(ws, dict):
            violations.extend(
                _collect_dep_table_paths(
                    ws.get("dependencies"),
                    base_dir,
                    repo_root_resolved,
                    rel,
                    "workspace.dependencies",
                )
            )
            for ws_key in ("members", "default-members"):
                ws_list = ws.get(ws_key)
                if isinstance(ws_list, list):
                    for entry in ws_list:
                        if not isinstance(entry, str):
                            continue
                        if any(ch in entry for ch in "*?["):
                            if _has_dotdot_after_wildcard(entry):
                                violations.append(
                                    f"{rel}: workspace.{ws_key} glob {entry!r} contains '..' after wildcard"
                                )
                            norm = Path(
                                os.path.normpath(os.path.join(str(base_dir), entry))
                            )
                            norm_str = str(norm)
                            has_wild = any(ch in norm_str for ch in "*?[")
                            static_prefix = (
                                _glob_static_prefix(norm_str) if has_wild else norm_str
                            )
                            err = _check_path_within_repo(
                                static_prefix,
                                base_dir,
                                repo_root_resolved,
                                rel,
                                f"workspace.{ws_key}",
                            )
                            if err:
                                violations.append(err)
                                continue
                            if not norm.is_relative_to(repo_root_resolved):
                                violations.append(
                                    f"{rel}: workspace.{ws_key} glob {entry!r} resolves outside repository root"
                                )
                                continue
                            if not has_wild:
                                continue
                            rel_glob = norm.relative_to(repo_root_resolved).as_posix()
                            try:
                                matches = sorted(repo_root_resolved.glob(rel_glob))
                            except (OSError, ValueError, NotImplementedError) as err:
                                violations.append(
                                    f"{rel}: workspace.{ws_key} glob {entry!r} error ({err})"
                                )
                                continue
                            for match in matches:
                                err = _check_path_within_repo(
                                    str(match),
                                    repo_root_resolved,
                                    repo_root_resolved,
                                    rel,
                                    f"workspace.{ws_key}",
                                )
                                if err:
                                    violations.append(err)
                        else:
                            err = _check_path_within_repo(
                                entry,
                                base_dir,
                                repo_root_resolved,
                                rel,
                                f"workspace.{ws_key}",
                            )
                            if err:
                                violations.append(err)
        targets = data.get("target")
        if isinstance(targets, dict):
            for cfg_key, cfg_tbl in targets.items():
                if isinstance(cfg_tbl, dict):
                    for sec in _DEP_SECTIONS:
                        violations.extend(
                            _collect_dep_table_paths(
                                cfg_tbl.get(sec),
                                base_dir,
                                repo_root_resolved,
                                rel,
                                f"target.{cfg_key}.{sec}",
                            )
                        )
        violations.extend(
            _collect_dep_table_paths(
                data.get("replace"), base_dir, repo_root_resolved, rel, "replace"
            )
        )

    patch_tbl = data.get("patch")
    if isinstance(patch_tbl, dict):
        for source_key, entries in patch_tbl.items():
            violations.extend(
                _collect_dep_table_paths(
                    entries,
                    base_dir,
                    repo_root_resolved,
                    rel,
                    f"patch.{source_key}",
                )
            )

    return violations


def _check_cargo_file(
    path: Path,
    repo_root_resolved: Path,
    is_cargo_config: bool,
    visited: set[tuple[Path, bool]],
) -> list[str]:
    if path.is_symlink():
        rel = (
            path.relative_to(repo_root_resolved).as_posix()
            if path.is_relative_to(repo_root_resolved)
            else str(path)
        )
        return [f"{rel}: forbidden symlink"]
    try:
        resolved = path.resolve()
    except OSError as err:
        return [f"{path}: could not be resolved ({err})"]
    if not resolved.is_relative_to(repo_root_resolved):
        return [f"{path}: resolves outside repository root"]
    visit_key = (resolved, is_cargo_config)
    if visit_key in visited:
        return []
    visited.add(visit_key)

    rel = path.relative_to(repo_root_resolved).as_posix()
    try:
        raw = path.read_bytes()
    except OSError as err:
        return [f"{rel}: unreadable file ({err})"]
    try:
        text = raw.decode("utf-8")
    except UnicodeDecodeError as err:
        return [f"{rel}: non-UTF-8 file ({err})"]

    violations: list[str] = []
    for lineno, line in enumerate(text.splitlines(), start=1):
        stripped = line.lstrip()
        if stripped.startswith("#"):
            continue
        for label, pattern in _PRIVATE_PATTERNS:
            match = pattern.search(line)
            if match:
                violations.append(
                    f"{rel}:{lineno}: forbidden {label} ({match.group(0)!r})"
                )

    try:
        data = tomllib.loads(text)
    except tomllib.TOMLDecodeError as err:
        violations.append(f"{rel}: TOML parse error: {err}")
        return violations

    violations.extend(_scan_toml_strings(data, rel))
    if path.name != "Cargo.lock":
        violations.extend(
            _check_toml_escaping_paths(
                path, data, repo_root_resolved, rel, is_cargo_config
            )
        )

    if is_cargo_config:
        includes, inc_errors = _extract_cargo_includes(data, rel)
        violations.extend(inc_errors)
        for inc_raw, optional in includes:
            err = _check_path_within_repo(
                inc_raw, path.parent, repo_root_resolved, rel, "include"
            )
            if err:
                violations.append(err)
                continue
            inc_raw_path = path.parent / inc_raw
            if _has_symlink_component(inc_raw, path.parent, repo_root_resolved):
                violations.append(
                    f"{rel}: include path {inc_raw!r} traverses a forbidden symlink"
                )
                continue
            inc_target = inc_raw_path.resolve()
            if not inc_target.exists():
                if not optional:
                    violations.append(
                        f"{rel}: include path {inc_raw!r} does not exist"
                    )
                continue
            if not inc_target.is_file():
                violations.append(f"{rel}: include path {inc_raw!r} is not a file")
                continue
            violations.extend(
                _check_cargo_file(
                    inc_target, repo_root_resolved, is_cargo_config=True, visited=visited
                )
            )

    return violations


def check_public_tier_boundary(repo_root: Path) -> list[str]:
    """Return boundary violations found in Cargo manifests, lockfiles, and configs."""
    repo_root_resolved = repo_root.resolve()
    files, violations = _walk_cargo_files(repo_root_resolved)
    visited: set[tuple[Path, bool]] = set()
    for path in files:
        is_cargo_config = path.parent.name == ".cargo" and path.name in (
            "config.toml",
            "config",
        )
        violations.extend(
            _check_cargo_file(path, repo_root_resolved, is_cargo_config, visited)
        )
    return violations


def check_toolchain_pin(
    repo_root: Path, min_version: tuple[int, int, int] = MIN_TOOLCHAIN
) -> list[str]:
    """Verify rust-toolchain.toml pins an exact semver channel >= min_version."""
    violations: list[str] = []
    legacy_path = repo_root / "rust-toolchain"
    if legacy_path.exists() or legacy_path.is_symlink():
        violations.append(
            "rust-toolchain: legacy toolchain file is forbidden; use rust-toolchain.toml"
        )

    toolchain_path = repo_root / "rust-toolchain.toml"
    if not toolchain_path.is_file():
        violations.append("rust-toolchain.toml: missing")
        return violations
    try:
        data = tomllib.loads(toolchain_path.read_text(encoding="utf-8"))
    except (OSError, tomllib.TOMLDecodeError) as err:
        violations.append(f"rust-toolchain.toml: parse error: {err}")
        return violations

    toolchain_tbl = data.get("toolchain")
    if not isinstance(toolchain_tbl, dict):
        violations.append("rust-toolchain.toml: [toolchain] must be a table")
        return violations

    if "path" in toolchain_tbl:
        violations.append(
            "rust-toolchain.toml: [toolchain].path is forbidden; pin exact semver channel"
        )

    channel = toolchain_tbl.get("channel")
    if not isinstance(channel, str):
        violations.append("rust-toolchain.toml: missing string [toolchain].channel")
        return violations

    match = _SEMVER_RE.match(channel)
    if not match:
        violations.append(
            f"rust-toolchain.toml: channel {channel!r} must be an exact X.Y.Z pin"
        )
        return violations

    parsed = tuple(int(part) for part in match.groups())
    if parsed < min_version:
        min_str = ".".join(str(p) for p in min_version)
        violations.append(
            f"rust-toolchain.toml: channel {channel!r} is older than required {min_str}"
        )
    return violations


def _check_owned_file(path: Path, repo_root: Path, max_lines: int) -> list[str]:
    rel = path.relative_to(repo_root).as_posix()
    if path.is_symlink():
        return [f"{rel}: forbidden symlink in owned path"]
    if path.name.endswith(".pyc"):
        return [f"{rel}: forbidden bytecode file (.pyc)"]
    try:
        raw = path.read_bytes()
    except OSError as err:
        return [f"{rel}: unreadable file ({err})"]
    if b"\x00" in raw:
        return [f"{rel}: forbidden binary file in owned path"]
    try:
        text = raw.decode("utf-8")
    except UnicodeDecodeError as err:
        return [f"{rel}: non-UTF-8 file in owned path ({err})"]
    line_count = len(text.splitlines())
    if line_count > max_lines:
        return [f"{rel}: {line_count} lines exceeds cap of {max_lines}"]
    return []


def check_owned_line_cap(
    repo_root: Path,
    max_lines: int = MAX_OWNED_LINES,
    owned_dirs: tuple[str, ...] = OWNED_DIRS,
    owned_files: tuple[str, ...] = OWNED_FILES,
) -> list[str]:
    """Verify Ourio-owned text files stay <= max_lines and contain no .pyc/binary/symlinks."""
    repo_root_resolved = repo_root.resolve()
    violations: list[str] = []
    for rel_dir in owned_dirs:
        cur_anc = repo_root
        ancestor_symlink = False
        for part in Path(rel_dir).parts:
            cur_anc = cur_anc / part
            if cur_anc.is_symlink():
                rel = cur_anc.relative_to(repo_root).as_posix()
                violations.append(f"{rel}: forbidden symlink in owned path")
                ancestor_symlink = True
                break
        if ancestor_symlink:
            continue
        base = repo_root / rel_dir
        if not base.is_dir():
            continue
        if not base.resolve().is_relative_to(repo_root_resolved):
            violations.append(f"{rel_dir}: owned path resolves outside repository root")
            continue
        for dirpath, dirnames, filenames in os.walk(base):
            cur = Path(dirpath)
            kept_dirs: list[str] = []
            for d in sorted(dirnames):
                dir_path = cur / d
                if dir_path.is_symlink():
                    rel = dir_path.relative_to(repo_root).as_posix()
                    violations.append(
                        f"{rel}: forbidden symlink directory in owned path"
                    )
                    continue
                if d not in _OWNED_SKIP_DIRS:
                    kept_dirs.append(d)
            dirnames[:] = kept_dirs
            for name in sorted(filenames):
                violations.extend(
                    _check_owned_file(cur / name, repo_root, max_lines)
                )
    for rel_file in owned_files:
        target = repo_root / rel_file
        if target.is_symlink() or target.exists():
            violations.extend(_check_owned_file(target, repo_root, max_lines))
    return violations


def run_upstream_sync_tests(repo_root: Path) -> tuple[bool, str]:
    """Run .github/ouro/test_upstream_sync.py offline via unittest."""
    ouro_dir = repo_root / ".github" / "ouro"
    if not (ouro_dir / "test_upstream_sync.py").is_file():
        return False, "missing .github/ouro/test_upstream_sync.py"
    env = dict(os.environ)
    env["PYTHONDONTWRITEBYTECODE"] = "1"
    proc = subprocess.run(
        [
            sys.executable,
            "-m",
            "unittest",
            "discover",
            "-s",
            str(ouro_dir),
            "-p",
            "test_upstream_sync.py",
            "-v",
        ],
        capture_output=True,
        text=True,
        env=env,
        cwd=str(repo_root),
    )
    output = (proc.stdout + proc.stderr).strip()
    return proc.returncode == 0, output


def run_all_checks(repo_root: Path, run_sync_tests: bool = True) -> dict:
    """Run all Ourio hygiene checks and return a structured report."""
    boundary = check_public_tier_boundary(repo_root)
    toolchain = check_toolchain_pin(repo_root)
    line_cap = check_owned_line_cap(repo_root)

    sync_result = None
    sync_ok = True
    if run_sync_tests:
        sync_ok, sync_output = run_upstream_sync_tests(repo_root)
        sync_result = {"ok": sync_ok, "output": sync_output}

    ok = not boundary and not toolchain and not line_cap and sync_ok
    return {
        "ok": ok,
        "boundary": boundary,
        "toolchain": toolchain,
        "line_cap": line_cap,
        "upstream_sync_tests": sync_result,
    }


def main(argv=None) -> int:
    parser = argparse.ArgumentParser(
        description="Verify Ourio fork hygiene, public-tier boundaries, and toolchain pin."
    )
    parser.add_argument("--repo-root", default=".", help="Path to Ourio repository root")
    parser.add_argument("--json", action="store_true", help="Emit JSON report to stdout")
    parser.add_argument(
        "--skip-sync-tests",
        action="store_true",
        help="Skip running .github/ouro/test_upstream_sync.py",
    )
    args = parser.parse_args(argv)

    repo_root = Path(args.repo_root).resolve()
    report = run_all_checks(repo_root, run_sync_tests=not args.skip_sync_tests)

    if args.json:
        print(json.dumps(report, indent=2))
        return 0 if report["ok"] else 1

    if report["ok"]:
        print("ourio hygiene gate: PASS")
        return 0

    for section in ("boundary", "toolchain", "line_cap"):
        for item in report[section]:
            print(f"[{section}] {item}", file=sys.stderr)
    sync = report["upstream_sync_tests"]
    if sync is not None and not sync["ok"]:
        print(f"[upstream_sync_tests] FAILED:\n{sync['output']}", file=sys.stderr)
    return 1


if __name__ == "__main__":
    sys.exit(main())
