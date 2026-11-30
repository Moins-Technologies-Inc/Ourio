# Ourio Linux x86_64 Workstation Gate & Baseline

**Issue:** `Moins-Technologies-Inc/Ourio#7` (`OUR-M0-1`)
**Target:** Linux `x86_64` on `ouro/main` (upstream Rio cross-platform code is preserved untouched; never deleted)
**Execution host:** **the workstation** (never run heavy `cargo` builds/tests on **the laptop**)

---

## 1. Quick Commands

### Fast offline hygiene gate (safe on any host)
```bash
scripts/ourio-check.sh
```
This runs `.github/ouro/check_hygiene.py --skip-sync-tests` and the Python unit test suite in `.github/ouro/`, verifying:
1. **Public-tier boundary:** refuses `libs/shared`, private-tier crate/product names (including underscore compounds, hub-only private repos, historical aliases, and decoded TOML escape sequences), private `ssh://`/`file://`/SCP URLs, and path dependencies, workspace members/default-members, or `[patch]`/`paths`/`include` overrides escaping the repository root in any `Cargo.toml`, `Cargo.lock`, `.cargo/config.toml`, `.cargo/config`, or `include`d Cargo config file.
2. **Toolchain pin:** `rust-toolchain.toml` pins an exact semver `channel` (`X.Y.Z`, no leading zeros or whitespace) `>= 1.100.0`, with no `[toolchain].path` and no legacy `rust-toolchain` file.
3. **800-line cap & file hygiene:** every file under Ourio-owned paths (`docs/ourio/`, `scripts/`, `.github/ouro/`, `ourio/`, `AGENTS.md`) is strict UTF-8 text, contains no `.pyc`, binary files, or file/directory symlinks, and is `<= 800` lines (upstream Rio files are left untouched).
4. **Upstream sync tests:** runs `.github/ouro/test_upstream_sync.py` offline via `unittest discover`.

### Full Linux x86_64 cargo baseline (workstation only)
```bash
RUSTUP_AUTO_INSTALL=0 CARGO_BUILD_JOBS=6 nice -n 10 scripts/ourio-check.sh --workstation
```

---

## 2. Exact Linux x86_64 Baseline Flags

All workspace members compile on Linux `x86_64` with default features (including `librio`, `librio-wasm`, `libsugarloaf`, `frontends/rioterm`, and all `rio-*` crates) without needing target exclusions for `check` or `test`. Every `cargo` (`check`, `test`, `doc`, `clippy`) and `cargo-deny` invocation passes `--locked` and requires `Cargo.lock` to be tracked in git.

> **Note on `--all-features`:** The workspace-wide Linux `x86_64` baseline intentionally runs with default features rather than `--all-features` because upstream Rio defines optional/non-Linux feature flags (e.g., platform-specific display/audio/WASM feature combinations) that are not mutually compatible on a single Linux `x86_64` host. New Ourio crates (`OUR-*`) must pass `--locked --all-targets --all-features` when their own feature set is Linux-compatible.

| Gate Step | Exact Linux `x86_64` Command |
|---|---|
| Formatting | `cargo fmt --all -- --check` |
| Typecheck | `cargo check --locked --workspace --all-targets` |
| Unit & doc tests | `cargo test --locked --workspace --no-fail-fast` |
| Rustdoc | `cargo doc --locked --workspace --no-deps --exclude rio-window` |
| Clippy (Ouro new crates) | `cargo clippy --locked -p <ouro-crate> --all-targets --all-features -- -D warnings` |
| Clippy (full workspace) | `cargo clippy --locked --workspace --all-targets` (see section 4 for pre-existing upstream warnings; pass `--strict-clippy` with `--workstation` to add `-- -D warnings`) |
| Unused deps | `cargo-machete machete "$REPO_ROOT"` (with `CARGO`, `RUSTC`, `RUSTDOC` exported; fails closed if missing or on exit code >= 2 or any crate/manifest other than root `sugarloaf/Cargo.toml`; see section 4 for pre-existing upstream `sugarloaf` findings) |
| Supply chain | `cargo-deny deny --locked check bans sources` while `deny.toml` is absent (`cargo-deny deny --locked check` once `deny.toml` is added; fails closed with `NOT RUN` if `cargo-deny` is missing) |

---

## 3. Recorded Baseline Results (`ouro/main`, `2026-11-29`)

Executed on **the workstation** with `RUSTUP_AUTO_INSTALL=0`, `CARGO_BUILD_JOBS=6`, `nice -n 10`, and an isolated `CARGO_TARGET_DIR`.

> **Note on `--locked` status:** The initial `2026-11-29` discovery commands recorded in the table below were executed without `--locked`. `scripts/ourio-check.sh --workstation` now enforces `--locked` on `cargo check`, `cargo test`, `cargo doc`, `cargo clippy`, and `cargo-deny`, and requires `Cargo.lock` to be tracked in git.

- **Toolchain:** `rustc 1.100.0 (0ef1bc386 2026-11-09)`, `cargo 1.100.0 (3acc79c0c 2026-11-05)`
- **Gate tools:** `cargo-deny 0.20.2`, `cargo-machete 0.9.2`
- **Public-tier boundary scan:** `0` matches for `libs/shared` or private-tier crates across all `Cargo.toml`, `Cargo.lock`, and Cargo config files.

| Check | Command | Exit Code | Real Result |
|---|---|---:|---|
| Format | `cargo fmt --all -- --check` | `0` | Clean |
| Check | `cargo check --workspace --all-targets` | `0` | Clean compile (6 manifest `unused_dependencies` warnings in upstream `sugarloaf`) |
| Test | `cargo test --workspace --no-fail-fast` | `0` | **37 suites: 1900 passed, 0 failed, 13 ignored, 0 measured, 34 filtered out** |
| Doc (full) | `cargo doc --workspace --no-deps` | `101` | Fails solely on pre-existing upstream `rio-window` broken intra-doc link (see section 4) |
| Doc (Linux baseline) | `cargo doc --workspace --no-deps --exclude rio-window` | `0` | Passes (upstream doc warnings only) |
| Clippy (`-D warnings`) | `cargo clippy --workspace --all-targets -- -D warnings` | `101` | Fails on pre-existing upstream warnings in `teletypewriter`, `rio-window`, `sugarloaf`, `rio-vt` |
| Clippy (warning-only) | `cargo clippy --workspace --all-targets` | `0` | Compiles cleanly; all warnings are pre-existing upstream items (listed below) |
| Machete | `cargo machete` | `1` | 9 pre-existing upstream unused deps in `sugarloaf/Cargo.toml` |
| Deny | `cargo deny check` | `5` | `deny.toml` is absent (`583` default license rejections, `9` upstream `RUSTSEC` advisories) |
| Upstream sync tests | `python3 -m unittest discover -s .github/ouro -p test_upstream_sync.py -v` | `0` | **19 passed, 0 failed** |
| Hygiene tests | `python3 -m unittest discover -s .github/ouro -p test_check_hygiene.py -v` | `0` | **35 passed, 0 failed** |
| Workstation script tests | `python3 -m unittest discover -s .github/ouro -p test_ourio_check_sh.py -v` | `0` | **9 passed, 0 failed** |

---

## 4. Pre-Existing Upstream Items vs. Ourio Additions

To keep `.github/ouro/upstream_sync.py` clean against `raphamorim/rio`, pre-existing upstream warnings are **recorded here without modifying upstream Rio files**, while all **new Ourio crates and files** must pass with zero warnings (`-D warnings`), zero `machete` findings, and `<= 800` lines per file.

### Pre-existing upstream items (not introduced by Ourio)
1. **`cargo doc` (`rio-window`):** `rio-window/src/lib.rs:155` defines `[window_new]: window::Window::new` under `#![deny(rustdoc::broken_intra_doc_links)]`, causing `cargo doc --workspace --no-deps` to exit `101`. Excluding `rio-window` exits `0`.
2. **`cargo clippy` warnings:**
   - `teletypewriter`: `1` lib warning (`unused_variables: uses_default_shell`), `1` test-only warning (`unused_imports: super::*`).
   - `rio-window`: `8` lib warnings (`manual_filter`, `chunks_exact`, `for_kv_map`, `unnecessary_unwrap`, `function_casts_as_integer` in `x11/ime/context.rs:178`).
   - `sugarloaf`: `1` lib warning + `6` manifest `unused_dependencies` warnings (`approx`, `fontconfig-parser`, `futures`, `guillotiere`, `halfbrown`, `lru`).
   - `rio-vt`: `1` lib-test warning.
   - Manifest `unused_dependencies` warnings: `librio-wasm` (`2`), `rio-backend` (`1`), `rioterm` (`1`).
3. **`cargo machete`:** `sugarloaf/Cargo.toml` lists 9 unused deps (`approx`, `guillotiere`, `half`, `halfbrown`, `lru`, `num-traits`, `smallvec`, `yazi`, `zeno`).
4. **`cargo deny check`:** No `deny.toml` exists in upstream Rio. Default `cargo deny check` reports `bans ok`, `sources ok`, `583` license rejections (empty default allow-list), and `9` upstream transitive advisories (`RUSTSEC-2024-0436`, `RUSTSEC-2025-0141`, `RUSTSEC-2026-0192`, `RUSTSEC-2026-0249`, `RUSTSEC-2026-0253`, `RUSTSEC-2026-0370`, `RUSTSEC-2026-0371`, `RUSTSEC-2026-0372`, `RUSTSEC-2026-0592`).

### Enforcement rule for all Ourio additions (`OUR-*`)
- Every new crate added by Ourio must set Edition 2024, `rust-version = "1.100"`, and pass `cargo clippy --locked -p <crate> --all-targets --all-features -- -D warnings` and `cargo doc --locked -p <crate> --no-deps` with zero warnings.
- Every Ourio-owned file under `docs/ourio/`, `scripts/`, `.github/ouro/`, `ourio/`, and `AGENTS.md` is gated at `<= 800` lines (and zero `.pyc`/binary files) by `.github/ouro/check_hygiene.py`.
- Zero dependencies on `libs/shared`, hub-only private repos, historical aliases, private URLs, or paths escaping the repository root are allowed anywhere in the workspace.
