# Ourio Build & Verification Guide

**Status:** Planning baseline (2026-11-29) — no builds or test suites have been run in this planning stream.
**Tracking:** `Moins-Technologies-Inc/Ourio#6`, `Moins-Technologies-Inc/OuroHub#258`

## 1. Execution Host Rules

- **The workstation (build host):** All `cargo build`, `cargo check`, `cargo clippy`, `cargo test`, `cargo doc`, benchmarks, `cargo flamegraph` profiles, and headless Wayland GPU tests run exclusively on **the workstation** (respecting job caps and `nice -n 10`).
- **The laptop:** Light read-only or documentation checks only (`git`, `wc -l`, `leakguard.py`, `cargo fmt --check`, read-only `gh`). Never run heavy compilation or GPU test suites on the laptop.
- **Visual/GPU tests:** Never run against the owner's live desktop session; use an isolated headless Wayland compositor (`sway`) with its own `XDG_RUNTIME_DIR`.

## 2. Toolchain & Hygiene

- **Rust toolchain:** Pinned to `1.100.0` in `rust-toolchain.toml` (`minimal` profile + `rustfmt`, `clippy`). Never override with older toolchains (`cargo +<older>` or `RUSTUP_TOOLCHAIN`).
- **Target platform:** Linux x86_64 (primary Ourio target per hub rule Q6).
- **Upstream branch policy:** `main` mirrors `raphamorim/rio`; Ourio product work lives on `ouro/main` and feature worktrees branched from `ouro/main`.
- **File cap:** Every new or changed Ourio text file must be `<= 800` lines.

## 3. Standard Verification Commands (Workstation)

```sh
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo doc --no-deps
cargo test
```

Supply-chain and privacy gates:

```sh
cargo deny check
cargo machete
PYTHONDONTWRITEBYTECODE=1 python3 <hub checkout>/scripts/leakguard.py check --staged
```

## 4. Plain-Shell Recovery Mode (Planned in M0)

Once `M0` (`OUR-002`) ships, launching Ourio with `--plain` (or `stack.mode = "plain"` in `$XDG_CONFIG_HOME/ourio/config.toml`) bypasses Zellij, Atuin hooks, the plugin bridge, and the automation socket so developers and users always have a clean shell recovery path.
