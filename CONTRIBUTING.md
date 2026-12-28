# Contributing to Pergo

## Setup

1. Install Rust stable (the toolchain is pinned in `rust-toolchain.toml`) and the Windows SDK.
2. Run `./scripts/bootstrap.sh` (git hooks, skill links, optional quality tools, quality gate) or `./scripts/doctor.sh` to check the environment.
3. Build with `cargo build --workspace`.

## Before you open a pull request

Run the quality gate:

```bash
./scripts/quality-gates.sh
```

For a fast, dependency-free subset:

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace
```

## Coding rules

The canonical rules are in `AGENTS.md`. In short:

- Conventional commit subjects, lowercase: `fix(cli): handle empty list`, not `fix(cli): Handle empty list`.
- No `unwrap()` or `expect()` outside tests. Every `unsafe` block needs `#[allow(unsafe_code)]` and a small scope.
- Keep changes focused. Add tests for behaviour changes.
- Do not run real package updates or cache wipes against your own machine in tests.

## Pull requests

Use `.github/PULL_REQUEST_TEMPLATE.md`. Describe how you tested the change on Windows, especially GUI changes.

## AI agents

Start with `AGENTS.md` and `.agents/SKILLS.md`. Skills live in `.agents/skills/`; there are no tool-specific copies.
