# Ourio Native Stack Documentation Index

Ourio (`apps/ouro-terminal`, product branch `ouro/main` on upstream `raphamorim/rio`) delivers the default OuroHub Linux x86_64 terminal stack: **Ourio + Zellij + Atuin**, with clean **Hermes Agent** session recovery and an optional public-IPC **OuroWarden** integration.

Tracking issues:
- Ourio programme tracker: `Moins-Technologies-Inc/Ourio#6`
- OuroHub umbrella tracker: `Moins-Technologies-Inc/OuroHub#258`

## Document Map

| Document | Purpose |
|---|---|
| [OWNER-DIRECTIVE.md](OWNER-DIRECTIVE.md) | Confirmed owner directives and full requirements traceability matrix (`OUR-001`–`OUR-036`) mapping every capability to milestone, issue key, and verification gate. |
| [PLAN.md](PLAN.md) | End-to-end architecture following the nine `PROCESS.md` steps: Phase 1/Phase 2 Zellij integration, Atuin Option C hybrid + sidecar DB, Hermes recovery, trust boundaries, failure/rollback, logging, and performance budgets. |
| [ROADMAP.md](ROADMAP.md) | Ordered dependency-aware milestones (`M0`–`M9`) with checkable exit criteria and no fabricated calendar dates. |
| [DECISIONS.md](DECISIONS.md) | Confirmed owner decisions (2026-11-29) and open owner decision briefs (`OD-1`–`OD-9`) with options, pros/cons, consequences, and marked recommendations. |
| [../wiki/live-settings.md](../wiki/live-settings.md) | Live settings (`OUR-037`): the `settings.toml` file, start-up precedence, what applies live, and how unsafe or invalid files are handled. |
| [RESEARCH.md](RESEARCH.md) | Concise cited summary of verified upstream research (Zellij `v0.45`/`v0.46`, Rio `0.6.0`, Atuin `v18.25.1`, Hermes Agent resume). |

## Repository Status Files

- [../../FEATURES.md](../../FEATURES.md) — Feature matrix (`OUR-001`–`OUR-036`), acceptance criteria, and target tests.
- [../../CURRENT_WORK.md](../../CURRENT_WORK.md) — Current planning-only stream state.
- [../../BUILD-GUIDE.md](../../BUILD-GUIDE.md) — Build host rules, toolchain pin (`1.100.0`), and verification commands.

## Tier & Privacy Boundaries

- **Tier:** Public fork, upstream-bound (`main` mirrors upstream Rio; product branch `ouro/main`).
- **Private boundary:** Never depend on, import, or link private OuroHub repositories (`libs/shared`, private OuroWarden crates).
- **Privacy:** Roles and placeholders only ("the owner", "the workstation", "the laptop", `<hub checkout>`). No real machine names, usernames, emails, LAN IPs, or absolute home paths.
