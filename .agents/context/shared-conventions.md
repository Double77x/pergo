# Shared conventions

Conventions shared by Pergo and its parent template
(`d-oit/rust-2026-template`). Local repository instructions (`AGENTS.md`,
`.agents/skills/`) take priority when they differ.

## Commits

- Conventional Commits with a lowercase subject: `fix(gui): keep selection on refresh`.
- One logical change per commit.

## Branches and pull requests

- Branch names: `feat/<short-name>`, `fix/<short-name>`, `docs/<short-name>`.
- PRs must pass the CI quality gate and use `.github/PULL_REQUEST_TEMPLATE.md`.
- Do not commit secrets or personal email addresses.

## Rust

- Edition 2024, MSRV 1.88.
- Formatting: `rustfmt.toml` (max width 100, Unix newlines).
- Lints: workspace lints in the root `Cargo.toml`; no `unwrap()` / `expect()`.
- Tests before logic for behaviour changes.

## Agent files

- `AGENTS.md` is the canonical contract, at most 200 lines.
- Skills live in `.agents/skills/`; `.agents/SKILLS.md` is generated with
  `bash scripts/generate-skills-md.sh`.
- All agents read `AGENTS.md` and `.agents/skills/` directly; there are no
  tool-specific adapter files.
