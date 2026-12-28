# ADR 0003: File-Size Gate Exception for `gui.rs`

**Date:** 2026-12-25
**Status:** Accepted (temporary)

## Context

The rust-2026-template quality gate enforces a maximum of 500 lines per Rust
source file (`lint_thresholds.max_lines_per_file` in `config/xtask.json`).
Pergo's GPUI code in `crates/pergo/src/gui.rs` is about 3560 lines: one large
`PergoApp` implementation that mixes state, rendering, workers, and modal
handling. Splitting it is planned but was not part of the template migration.

## Decision

- Keep the 500-line target as the norm.
- Set `max_lines_per_file` to 3600 in `config/xtask.json` so the gate fails on
  new growth of `gui.rs` and on any other file over the limit.
- Split `gui.rs` into submodules (for example `gui/mod.rs`, `gui/render.rs`,
  `gui/workers.rs`, `gui/caches.rs`) and then set the threshold back to 500.

## Update 2026-12-26

`gui.rs` is split into `src/gui/mod.rs` and submodules, and the flat root
modules moved into `src/base/`, `src/sources/`, `src/cleanup/`, `src/system/`,
`src/ui/`, and `src/tui/`. Several files still exceed 500 lines (for example
`cleanup/leftover.rs`, `gui/state/mod.rs`, `gui/workers.rs`, `gui/chrome.rs`),
so `max_lines_per_file` stays at 3600 until a later cleanup.

## Update 2026-12-28

`gui/install/`, `gui/caches/`, `gui/installed/`, `gui/preview/`, `gui/workers/`,
`gui/autorun_view/`, `gui/chrome/`, `gui/state/`, `gui/settings/`, and
`gui/package_view/` are now module folders. The largest GUI files are now
`gui/install/render.rs`, `gui/columns.rs`, and `gui/mod.rs`; `cleanup/leftover.rs`
is under 500 lines, while other modules (`ui/themes.rs`, `ui/icons.rs`,
`base/util.rs`, `cleanup/junk_rules.rs`) remain over 500, so
`max_lines_per_file` stays at 3600.

## Consequences

- The LOC check is weaker than the template default until the split lands.
- Any new source file must stay under 3600 lines; new files should stay under
  500 lines.
