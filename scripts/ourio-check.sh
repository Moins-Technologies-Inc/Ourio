#!/usr/bin/env bash
# Ourio Linux x86_64 hygiene and workstation verification script.
#
# Usage:
#   scripts/ourio-check.sh                 # fast offline hygiene + Python tests (safe anywhere)
#   scripts/ourio-check.sh --workstation   # hygiene + Linux x86_64 cargo baseline (run on workstation only)
#   scripts/ourio-check.sh --workstation --strict-clippy  # also fail on upstream clippy warnings

set -euo pipefail

PY="${OURO_PYTHON:-/usr/bin/python3}"
GIT="${OURO_GIT:-/usr/bin/git}"
REPO_ROOT="$(cd "$(/usr/bin/dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
RUN_CARGO=0
STRICT_CLIPPY=0

while [ "$#" -gt 0 ]; do
  case "$1" in
    --workstation)
      RUN_CARGO=1
      ;;
    --strict-clippy)
      STRICT_CLIPPY=1
      ;;
    -h|--help)
      /usr/bin/sed -n '2,8p' "$0"
      exit 0
      ;;
    *)
      echo "unknown option: $1" >&2
      exit 2
      ;;
  esac
  shift
done

if [ "$STRICT_CLIPPY" -eq 1 ] && [ "$RUN_CARGO" -eq 0 ]; then
  echo "error: --strict-clippy requires --workstation" >&2
  exit 2
fi

case "$PY" in
  /*) ;;
  *)
    echo "NOT RUN: PY must be an absolute path (got: $PY)" >&2
    exit 1
    ;;
esac

if [ ! -x "$PY" ]; then
  echo "NOT RUN: python3 not found at $PY" >&2
  exit 1
fi

cd "$REPO_ROOT"

echo "==> [1/2] Ourio fork hygiene & public-tier boundary gate"
PYTHONDONTWRITEBYTECODE=1 "$PY" .github/ouro/check_hygiene.py --repo-root "$REPO_ROOT" --skip-sync-tests
PYTHONDONTWRITEBYTECODE=1 "$PY" -m unittest discover -s .github/ouro -v
if compgen -G "$REPO_ROOT/scripts/test_*.py" >/dev/null; then PYTHONDONTWRITEBYTECODE=1 "$PY" -m unittest discover -s scripts -p 'test_*.py' -v; fi

if [ "$RUN_CARGO" -eq 0 ]; then
  echo "==> Offline hygiene gate PASSED (pass --workstation on the build host for cargo checks)"
  exit 0
fi

echo "==> [2/2] Linux x86_64 cargo baseline (workstation)"

while IFS= read -r env_var; do
  case "$env_var" in
    RUSTUP_TOOLCHAIN|RUSTC_BOOTSTRAP|RUSTC|RUSTDOC|RUSTC_WRAPPER|RUSTC_WORKSPACE_WRAPPER|\
    RUSTFMT|RUSTC_LINKER|CARGO_BUILD_WARNINGS|CARGO_RESOLVER_LOCKFILE_PATH|\
    CARGO_BUILD_RUSTC*|CARGO_BUILD_RUSTDOC*|CARGO_ALIAS_*|CARGO_TARGET_*_RUNNER|\
    CARGO_UNSTABLE_*|__CARGO_TEST_CHANNEL_OVERRIDE_DO_NOT_USE_THIS|CLIPPY_CONF_DIR|\
    RUSTFLAGS|RUSTDOCFLAGS|CARGO_ENCODED_RUSTFLAGS|CARGO_ENCODED_RUSTDOCFLAGS|\
    CARGO_BUILD_RUSTFLAGS|CARGO_BUILD_RUSTDOCFLAGS|\
    CARGO_PROFILE_*_RUSTFLAGS|CARGO_TARGET_*_RUSTFLAGS)
      echo "error: forbidden override environment variable $env_var is set" >&2
      exit 1
      ;;
  esac
done < <(compgen -e)

export RUSTC_WRAPPER="" RUSTC_WORKSPACE_WRAPPER=""

case "$GIT" in
  /*) ;;
  *)
    echo "NOT RUN: GIT must be an absolute path (got: $GIT)" >&2
    exit 1
    ;;
esac

if [ ! -x "$GIT" ]; then
  echo "NOT RUN: git not found at $GIT" >&2
  exit 1
fi

if [ ! -f "$REPO_ROOT/Cargo.lock" ] || ! "$GIT" ls-files --error-unmatch Cargo.lock >/dev/null 2>&1; then
  echo "error: Cargo.lock is missing or not tracked by git" >&2
  exit 1
fi

if [ -n "${OURO_CARGO:-}" ]; then
  CARGO="$OURO_CARGO"
elif [ -x /usr/bin/cargo ]; then
  CARGO="/usr/bin/cargo"
elif [ -n "${HOME:-}" ] && [ -x "${HOME}/.cargo/bin/cargo" ]; then
  CARGO="${HOME}/.cargo/bin/cargo"
else
  echo "NOT RUN: cargo not found (checked OURO_CARGO, /usr/bin/cargo, \$HOME/.cargo/bin/cargo)" >&2
  exit 1
fi

case "$CARGO" in
  /*) ;;
  *)
    echo "NOT RUN: CARGO must be an absolute path (got: $CARGO)" >&2
    exit 1
    ;;
esac

RUSTC="${CARGO%/*}/rustc"
RUSTDOC="${CARGO%/*}/rustdoc"
if [ ! -x "$CARGO" ]; then
  echo "NOT RUN: cargo is not executable at $CARGO" >&2
  exit 1
fi
if [ ! -x "$RUSTC" ]; then
  echo "NOT RUN: rustc is not executable at $RUSTC" >&2
  exit 1
fi
if [ ! -x "$RUSTDOC" ]; then
  echo "NOT RUN: rustdoc is not executable at $RUSTDOC" >&2
  exit 1
fi

if [ -z "${OURO_GATE_TOOLS+x}" ]; then
  if [ -n "${HOME:-}" ]; then
    OURO_GATE_TOOLS="${HOME}/.local/share/ouro-gate/bin:${HOME}/.cargo/bin"
  else
    OURO_GATE_TOOLS=""
  fi
fi

if [ -n "$OURO_GATE_TOOLS" ]; then
  _remaining="$OURO_GATE_TOOLS"
  while :; do
    _entry="${_remaining%%:*}"
    case "$_entry" in
      /*) ;;
      *)
        echo "NOT RUN: every OURO_GATE_TOOLS entry must be an absolute path (got: '$_entry' in '$OURO_GATE_TOOLS')" >&2
        exit 1
        ;;
    esac
    if [ "$_remaining" = "$_entry" ]; then
      break
    fi
    _remaining="${_remaining#*:}"
  done
fi

_find_gate_tool() {
  local tool_name="$1"
  local dir
  local -a dirs
  IFS=':' read -r -a dirs <<< "$OURO_GATE_TOOLS"
  for dir in "${dirs[@]}"; do
    if [ -n "$dir" ] && [ -f "$dir/$tool_name" ] && [ -x "$dir/$tool_name" ]; then
      printf '%s\n' "$dir/$tool_name"
      return 0
    fi
  done
  return 1
}

if ! DENY="$(_find_gate_tool cargo-deny)"; then
  echo "NOT RUN: cargo-deny not found in OURO_GATE_TOOLS ($OURO_GATE_TOOLS)" >&2
  exit 1
fi

if ! MACHETE="$(_find_gate_tool cargo-machete)"; then
  echo "NOT RUN: cargo-machete not found in OURO_GATE_TOOLS ($OURO_GATE_TOOLS)" >&2
  exit 1
fi

export CARGO RUSTC RUSTDOC
export RUSTUP_AUTO_INSTALL=0
RUSTC_VER="$("$RUSTC" --version)"
CARGO_VER="$("$CARGO" --version)"
echo "$RUSTC_VER"
echo "$CARGO_VER"

PYTHONDONTWRITEBYTECODE=1 "$PY" - "$REPO_ROOT/rust-toolchain.toml" "$RUSTC_VER" "$CARGO_VER" <<'PYEOF'
import sys
import tomllib
from pathlib import Path

toolchain_path, rustc_ver, cargo_ver = Path(sys.argv[1]), sys.argv[2], sys.argv[3]
data = tomllib.loads(toolchain_path.read_text(encoding="utf-8"))
pinned = data["toolchain"]["channel"]

for label, out in (("rustc", rustc_ver), ("cargo", cargo_ver)):
    for bad in ("-nightly", "-beta", "-dev"):
        if bad in out:
            print(f"error: active {label} is non-stable ({out!r}); pinned {pinned}", file=sys.stderr)
            sys.exit(1)
    tokens = out.split()
    if len(tokens) < 2 or tokens[0] != label or tokens[1] != pinned:
        print(f"error: active {label} ({out!r}) does not match pinned {pinned}", file=sys.stderr)
        sys.exit(1)
PYEOF

echo "--> cargo fmt --all -- --check"
"$CARGO" fmt --all -- --check

echo "--> cargo check --locked --workspace --all-targets"
"$CARGO" check --locked --workspace --all-targets

echo "--> cargo test --locked --workspace --no-fail-fast"
"$CARGO" test --locked --workspace --no-fail-fast

echo "--> cargo doc --locked --workspace --no-deps --exclude rio-window"
# Upstream rio-window has a pre-existing broken intra-doc link with #![deny(rustdoc::broken_intra_doc_links)].
"$CARGO" doc --locked --workspace --no-deps --exclude rio-window

if [ "$STRICT_CLIPPY" -eq 1 ]; then
  echo "--> cargo clippy --locked --workspace --all-targets -- -D warnings"
  "$CARGO" clippy --locked --workspace --all-targets -- -D warnings
else
  echo "--> cargo clippy --locked --workspace --all-targets (upstream warnings reported; pass --strict-clippy to fail)"
  "$CARGO" clippy --locked --workspace --all-targets
fi

echo "--> cargo machete (only pre-existing upstream sugarloaf findings tolerated)"
set +e
MACHETE_OUT="$("$MACHETE" machete "$REPO_ROOT" 2>&1)"
MACHETE_RC=$?
set -e
if [ -n "$MACHETE_OUT" ]; then
  printf '%s\n' "$MACHETE_OUT"
fi
if [ "$MACHETE_RC" -eq 1 ]; then
  PYTHONDONTWRITEBYTECODE=1 "$PY" - "$REPO_ROOT" "$MACHETE_OUT" <<'PYEOF'
import re
import sys
from pathlib import Path

repo_root = Path(sys.argv[1]).resolve()
output = sys.argv[2]
allowed_manifest = (repo_root / "sugarloaf" / "Cargo.toml").resolve()
headers = re.findall(r"^\s*([^\s]+)\s+--\s+(.+):\s*$", output, flags=re.MULTILINE)
if not headers:
    print("error: cargo-machete exited 1 with unparseable output", file=sys.stderr)
    sys.exit(1)
non_upstream = []
for crate, manifest in headers:
    resolved = (repo_root / manifest).resolve()
    if not (crate == "sugarloaf" and resolved == allowed_manifest):
        non_upstream.append(f"{crate} ({manifest})")
if non_upstream:
    print(
        f"error: cargo-machete found unused deps outside pre-existing upstream sugarloaf: {', '.join(non_upstream)}",
        file=sys.stderr,
    )
    sys.exit(1)
PYEOF
elif [ "$MACHETE_RC" -ne 0 ]; then
  echo "error: cargo-machete failed with exit code $MACHETE_RC" >&2
  exit 1
fi

if [ -f "$REPO_ROOT/deny.toml" ]; then
  echo "--> cargo deny --locked check"
  "$DENY" deny --locked check
else
  echo "--> cargo deny --locked check bans sources (license/advisory checks await deny.toml; see docs/ourio/WORKSTATION-GATE.md)"
  "$DENY" deny --locked check bans sources
fi

echo "==> Ourio Linux x86_64 workstation gate PASSED"
