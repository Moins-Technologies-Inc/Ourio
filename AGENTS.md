# Ourio Agent Instructions

Full hub rules: OuroHub [AGENTS.md](https://github.com/Moins-Technologies-Inc/OuroHub/blob/main/AGENTS.md). Where two rules differ, the stricter one wins.

**Start here:** read `CURRENT_WORK.md`, `FEATURES.md`, and `docs/ourio/README.md`.

## 1. Repository Role & Branching

- **Repository:** `Moins-Technologies-Inc/Ourio` (`apps/ouro-terminal` in OuroHub).
- **Tier:** Public fork, upstream-bound (fork of `raphamorim/rio`, E254).
- **Branches (E337):**
  - `main` mirrors upstream `raphamorim/rio` — never commit Ourio product changes to `main`.
  - `ouro/main` is the Ourio product branch. Branch all feature/doc worktrees from `ouro/main` on `<type>/<issue>-<slug>`.
- **Upstream sync hygiene:** Keep Ourio additions cleanly separated (additive crates, `docs/ourio/`, thin hooks) so `.github/ouro/upstream_sync.py` remains mergeable. Do not delete upstream cross-platform Rio code.

## 2. Hard Boundaries

- **Target platform (Q6):** Linux x86_64 (Wayland-first). macOS Spotlight and macOS menu bar are out of scope; use OuroSearch on Linux.
- **Public-tier boundary (E34):** Never depend on, import, or link private repositories (`libs/shared`, private OuroWarden crates). Any OuroWarden integration must cross an optional public IPC/protocol boundary.
- **Toolchain & file cap:** Exact Rust pin `1.100.0` (`rust-toolchain.toml`); hard 800-line cap on every new or changed text file; dependency cooldown active.
- **Privacy:** Roles and placeholders only ("the owner", "the workstation", "the laptop", `<hub checkout>`). Never commit machine names, usernames, emails, LAN IPs, private hostnames, or absolute home paths. Never log command strings, scrollback contents, terminal payloads, or secrets.
- **Plain-shell recovery:** Preserve `--plain` / `stack.mode = "plain"` recovery and never silently migrate or overwrite existing user Rio, Zellij, Atuin, or shell configs/history.
- **Atuin DB invariant:** Never mutate Atuin's `history.db` directly; read-only WAL access or `atuin` CLI only.

## 3. Execution Host & Verification

- **Workstation only:** Run all `cargo build`, `cargo clippy`, `cargo test`, `cargo doc`, `cargo deny`, `cargo machete`, `cargo flamegraph`, and headless Wayland GPU tests on **the workstation** under job caps.
- **Laptop:** Light read-only checks only (`git`, `wc -l`, `leakguard.py`, `cargo fmt --check`, read-only `gh`).
- **Hooks:** Point `core.hooksPath` to `<hub checkout>/scripts/hooks`. Never use `--no-verify`.
- **Programme docs:** Start with `CURRENT_WORK.md`, `FEATURES.md`, and `docs/ourio/README.md`.
