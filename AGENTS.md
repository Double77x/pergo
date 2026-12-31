# Agent Coding Contract

> Pergo (`pergo`) is a native Windows package updater and cleanup tool: GPUI desktop GUI by default, plus `--tui`, `--list`, `--list-programs`, `--help`, and `--version` modes.
> This is the single canonical instruction file for all AI agents.
> Skills for all agents live in `.agents/skills/`; there are no tool-specific copies.
> Project scaffolding (agent layout, skills, CI/CD, quality gates, modern Rust tooling) is migrated from `d-oit/rust-2026-template`.

## Quick Reference

| Task | Command |
|------|---------|
| Build | `cargo build --workspace` |
| Release | `cargo build --release -p pergo` (output `target/release/pergo.exe`) |
| Quality | `./scripts/quality-gates.sh` |
| Tests | `cargo test --workspace` (or `cargo nextest run --workspace`) |
| Run GUI | `cargo run -p pergo` |
| Run TUI | `cargo run -p pergo -- --tui` |
| List updates | `cargo run -p pergo -- --list` |
| List installed programs | `cargo run -p pergo -- --list-programs` |
| Setup | `./scripts/bootstrap.sh` |
| Diagnostics | `./scripts/doctor.sh` |
| Sweep | `./scripts/sweep-target.sh` (or `make sweep`) trims `target/` to 6 GiB |
| Clean | `cargo clean` (or `make clean`) for a full reset only |

## Project Structure

- `crates/pergo/`: the thin binary crate (CLI dispatch, icon assets, `build.rs`).
  Libraries: `crates/pergo-core/` (settings/storage, managers, sources, cleanup,
  system, worker `messages`), `crates/pergo-gui/` (GPUI desktop GUI and shared
  `ui/` widgets/themes), `crates/pergo-tui/` (ratatui TUI and its run loop).
  - `src/main.rs`: entry point, CLI flags, `--elevated-job` helper entry. The
    source tree is grouped by domain; `main.rs` is the only file at the root.
    - `crates/pergo-core/src/base/`: `config.rs` (settings), `storage.rs` (data folder:
      `%APPDATA%\pergo` by default, custom folder in HKCU, move), `model.rs` (`Package`,
    `InstalledItem`, `Program`, `CleanupTarget`, and feature types), `util.rs`
    (formatting, env expansion, command parsing), `elevate.rs` (administrator
    relaunch and UAC helper for Chocolatey jobs), `console.rs` (parent console
    attach).
  - `crates/pergo-core/src/sources/`: `inventory.rs` (fifteen Installed sources, dedupe, registry
    matching), `scan.rs` (update and installed scans), `cache.rs` (Installed
    cache), `programs.rs` (Registry programs, MSI/built-in uninstall),
    `store.rs` (Microsoft Store), `catalog.rs` (Install search sources),
    `release.rs` (release metadata lookups), `update.rs` (GitHub Releases
    self-update check and changelog), `runtimes.rs` (rustup/PyManager/fnm
    detection and actions), `supply_chain.rs` (global cooldown policies).
  - `crates/pergo-core/src/cleanup/`: `leftover.rs` (cleanup targets and delete), `leftover_scan/`
    (`mod.rs` scan API, `tokens.rs` token rules, `guard.rs` installed-program
    guard, `scan.rs` registry/filesystem scan rules, `tests.rs`),
    `leftover_data.rs` (stop words, unsafe folders, skip lists, and registry
    locations), `junk.rs` + `junk_targets.rs` (junk groups and fixed paths),
    `purge.rs` (parallel best-effort folder deletion shared by junk and
    cleaners), `junk_rules.rs` (extension and exclude rules), `cleaner.rs`, `free_space.rs`
    (Zero Write and Trim), `unrecoverable.rs`, `disk_usage/` (Disk usage tab
    rayon-driven scan with packed leaf-name arena, classification, treemap
    layout, and recycle guards).
  - `crates/pergo-core/src/system/`: `registry.rs`, `registry_paths.rs` (shared uninstall roots),
    `backup.rs`, `logs.rs` (auto-saved session logs), `retention.rs` (shared
    old-file cleanup), `autorun.rs`, `tools.rs`, `hunter.rs`.
  - `crates/pergo-gui/src/ui/`: `theme.rs` (runtime palette tokens and `set_palette`/`refresh`),
    `themes.rs` (theme file loading, import, VS Code discovery), `theme_data.rs`
    (built-in theme palettes and VS Code default colour tables), `widgets.rs`
    (shared small widgets), `dialogs.rs` (native file dialogs), `fonts.rs`
    (font listing), `icons.rs` (icon extraction).
  - `crates/pergo-tui/src/`: `app.rs` (TUI state and messages), `ui.rs` (ratatui rendering).
  - `crates/pergo-gui/src/gui/`: the desktop GUI. `mod.rs` is the shell (eight tabs, sidebar,
    modals, job kinds, window setup). `state/` holds shared state: `mod.rs`
    declares the modules, `init.rs` handles startup, `messages.rs` drains
    worker messages, `progress.rs` has progress math, `queue.rs` queues
    actions and busy/log helpers, `installed.rs` owns installed scans,
    leftovers, icons, and folder sizes, `jobs.rs` starts jobs and
    update/uninstall actions, `shell.rs` has tabs, refresh, toggles, palette,
    clipboard, toast, and log I/O, and `toolbar.rs` has filters/selection/
    toolbar helpers.
    `chrome/` is the shell (`mod.rs` body layout, `topbar.rs` tab row and
    caption buttons, `sidebar.rs` shared sidebar header/footer and Updates
    sources, `log.rs` log card). `table/` is the shared table engine (`mod.rs`
    body, `columns.rs`, `widths.rs`, `sort.rs`, `header.rs`). Tabs:
    `package_view/` (`mod.rs` card shell, `toolbar.rs` actions, `list.rs`
    groups/rows/headers, `row.rs` rows/context menu/job cell) (Updates),
    `installed/` (`mod.rs` column labels,
    `sidebar.rs`, `render.rs` table/rows, `rows.rs` filters/selection,
    `actions.rs` uninstall and leftover actions) + `installed_columns.rs`
    (Installed), `leftovers.rs`, `caches/` (`mod.rs` scan/clear jobs and
    confirmation totals, `rows.rs` keys/sort/selection, `render.rs`
    sidebar/table/rows), `disk_view/` (`mod.rs` scan state/navigation/marks,
    `render.rs` toolbar/breadcrumb/summary, `sidebar.rs` Location/legend/
    findings/meter, `canvas.rs` treemap painting, `actions.rs` marking and
    recycle), `autorun_view/` (`mod.rs` columns/labels/tests,
    `rows.rs` filters/selection/refresh, `sidebar.rs`, `render.rs`
    toolbar/table/rows, `actions.rs`),     `tools_view/` (`mod.rs` actions, `render.rs` sidebar/Windows tools/Broken entries,
    `runtimes_view/` (`mod.rs` columns/labels/tests, `rows.rs`
    filters/selection/refresh, `sidebar.rs`, `render.rs` toolbar/table/rows,
    `actions.rs` install/uninstall/set-default + install modal),
    `cleaners.rs` cleaner/unrecoverable views, `free_space_page.rs` Zero Write
    and Trim page), `install/` (`mod.rs` search and
    confirm, `columns.rs` columns/widths/sort/resize, `render.rs` sidebar/
    results/rows), `hidden.rs`. Modals: `modals.rs`, `settings/` (`mod.rs`
    page navigation/shared rows, `theme.rs` colour scheme/backdrop/theme
    import, `general.rs` General/Sources/cache rows, `supply_chain.rs`
    Sources supply-chain policy rows, `appearance.rs`, `updates.rs`,
    `help.rs`), `font_picker.rs` (Appearance font accordion),
    `themes_modal.rs`, `backups_modal.rs`, `hunter_modal.rs`,
    `help.rs`. Workers and scan: `workers/` (`mod.rs` re-exports, `jobs.rs`
    package jobs, `caches.rs` cache/junk clearing, `scans.rs` scans and
    lookups, `icons.rs` icons and size fill, `tools.rs` cleaner/free-space/
    unrecoverable jobs), `scan.rs`, `policy.rs`. `preview/` (`mod.rs` shared
    helpers, `panel.rs` shell/toggle/Info/pager, `package.rs`, `installed.rs`,
    `install.rs`, `caches.rs`) is the shared details pane.
  - `crates/pergo-core/src/managers/`: package manager implementations (winget, scoop, choco,
    npm, pnpm, yarn, bun, pip, uv, pipx, uvtool, dotnet, cargo).
  - `assets/`: app icon (`icon.svg`, `icon.ico`, `icon.png`, `app.rc`).
    `build.rs`: embeds the icon.
- `crates/xtask/`: quality-gate engine (`cargo run -p xtask -- ...`).
- `.agents/skills/`: executable task knowledge (all 26 skills from the template).
- `.agents/SKILLS.md`: auto-generated skills index. Do not edit it by hand.
- `scripts/`: development, quality, and release automation.
- `config/xtask.json`: verification tiers, thresholds, and `when_changed` maps.
- `.github/`: CI workflows, Dependabot config, issue and PR templates.
- `docs/adr/`: architecture decision records. `docs/architecture.md`: code map.

## Agent Skills (`.agents/skills/`)

The skills index is auto-generated from skill frontmatter. Regenerate it after adding or changing skills:

```bash
bash scripts/generate-skills-md.sh
```

Consult `.agents/SKILLS.md` for the full index, or read `.agents/skills/<name>/SKILL.md`.
Skills come from `rust-2026-template`; some describe workflows this repository does not use yet (for example `release-rust` or `dora-report`). Follow the project files here when they conflict with a skill.

## Multi-Agent Support

All agents read `.agents/skills/` directly. The repository has no tool-specific copies (`.claude/`, `.qwen/`, `.opencode/`). Run `./scripts/bootstrap.sh` for one-command setup and `./scripts/doctor.sh` for environment diagnostics.

## Coding Conventions

### Searching
- **Use ripgrep for every codebase search.** Prefer the dedicated
  ripgrep-backed search tool when one is available, otherwise run `rg`
  directly with a path or glob scope. Do not use shell pipelines that
  dump whole trees through `Select-Object`/`findstr`/`grep`, and never
  `cat` a tree to search it. Narrow with `--type`, `-g` globs and path
  arguments so results stay fast and small.
- **App code that searches text should use ripgrep-class matching too.**
  Pergo already depends on `aho-corasick`; reuse it (as the leftover
  token matcher does) for multi-pattern text searches in `pergo-core`
  instead of hand-rolled per-pattern loops, and keep literal searches
  byte-based where possible.

### Agent mode (`pergo agent`)
- **Machine-readable commands for users' coding agents.** `pergo agent <command>`
  runs core scans and prints one JSON envelope
  (`pergo.agent.v1`: `ok` plus `data`, or `error {code, message}`) to
  stdout. Exit codes: 0 ok, 2 usage error, 1 other failure. Human
  `--list`/`--tui`/GUI modes are unchanged.
- Read commands: `pergo agent updates` (available upgrades),
  `pergo agent installed [query]` (installed inventory, deduped,
  optional case-insensitive filter), `pergo agent search <query>`
  (package catalogs), `pergo agent caches` (manager cache rows plus
  junk groups with sizes), `pergo agent junk` (junk groups only),
  `pergo agent disk <path> [--top N]` (disk usage summary: totals,
  categories, findings, largest top-level entries),
  `pergo agent broken` (broken uninstall registry entries),
  `pergo agent autorun` (startup entries and services),
  `pergo agent cleaners <browsers|office|windows>` (history cleaner
  items), `pergo agent diagnose` (drives, cache totals, broken count).
- **Mutations are plan/apply only** (`pergo_core::agent::plan`):
  `pergo agent plan <caches|updates|installed|disk|cleaners> ...`
  validates targets against a fresh scan and returns a single-use
  token (15 minutes, stored in `<data folder>/agent-plans.json`);
  `pergo agent apply <token>` revalidates every target, then
  executes through the same core calls the GUI workers use and
  returns the output lines (`ok: false` when any step failed).
  `pergo agent plans` lists pending plans. Targets: cache manager
  names or junk group ids/names; `source:id` pairs for updates and
  installed (`--leftovers` on installed also removes leftovers with
  registry backups per config); one protected-path-checked path for
  disk (recycle only, never permanent delete); cleaner item ids.
  Mutations require `"agent_allow_mutations": true` in
  `pergo.config.json` (off by default; error code
  `mutations_disabled`). Chocolatey targets while unelevated fail
  with `elevation_required` and keep the token — agent mode never
  prompts or relaunches elevated. Services that confirm with the
  user in the GUI (for example PyManager's `[Y/n]`) must accept that
  confirmation in their CLI call (for example `--yes`), because job
  children run with stdin closed and an EOF decline still exits 0.
- **MCP front door:** `pergo agent mcp` serves the same surface as
  MCP tools (`pergo_<command>` plus `pergo_plan`/`pergo_apply`/
  `pergo_plans`) over JSON-RPC 2.0 stdio (`agent::mcp`); stdout is
  the protocol channel, so nothing else may print there.
- **Keep this list in sync by construction.** Operations live in
  `pergo_core::agent` (`COMMANDS` dispatch; read commands in
  `agent.rs`, mutations in `agent/plan.rs`, MCP in `agent/mcp.rs`)
  and derive from existing registries (`CACHE_MANAGERS`,
  `inventory::SOURCES`, junk targets, `JunkCategory::ALL`), so new
  managers, sources and cache locations flow in automatically.
  Adding a command means: add it to `COMMANDS`, this list, and the
  MCP tool catalogue in the same change (tests enforce the first
  two), plus a completeness test over any registry it mirrors. Do
  not add direct-mutation flags anywhere: new mutations join the
  plan/apply flow with their own `PlanKind` validation.

### Rust and Windows
- **Edition:** Rust 2024, MSRV 1.100 (`gpui-macros` uses `str::trim_prefix`, stabilized in 1.100; see `scripts/audit-msrv.sh`). Do not bump MSRV unless a dependency requires it.
- **Versions:** `VERSION` and workspace `version` are the single source of truth (`scripts/propagate-version.sh`).
- **Platform:** Windows only. Win32 calls go through the `windows` crate. `unsafe` is allowed only inside small blocks marked `#[allow(unsafe_code)]`; keep every block as small as possible and never add `#![forbid(unsafe_code)]` or a crate-wide allow.
- **Raw pointers:** use `&raw mut` / `&raw const`, not `&mut` / `&` on raw-pointer arguments.
- **Errors:** `anyhow` in binary paths; package manager failures are `String` messages. No `unwrap()` or `expect()` (clippy denies both). Use `?`, `match`, or explicit handling.
- **Child processes:** never show a console window. Use `CREATE_NO_WINDOW` for child processes. The GUI and TUI are windowed apps.
- **Elevation:** The GUI asks for administrator rights once at startup with `elevate::relaunch_elevated()` (`ShellExecuteExW("runas")`) when `Config::run_as_admin` is true. Updates then run in the elevated process with no more UAC prompts. If the user declines, the GUI continues unelevated: when `elevate::is_elevated()` is false, run all choco packages of a job in one hidden elevated copy of `pergo.exe --elevated-job <plan.json>` (one UAC prompt). Never run choco directly from an unelevated worker.
- **GUI:** GPUI + gpui-kit, default theme from `crates/pergo-gui/src/ui/theme.rs`. Use the app's own tokens and widgets; do not hand-roll new colors. Any label that can truncate must use `widgets::truncated_text` or `column_label`; both show the themed full-text hover tooltip. Every table uses `gui/table/` (sortable headers, resizable columns, Columns popover) with keys namespaced per view (`updates.`, `installed.`, `install.`, `leftovers.`, `autorun.`, `services.`, `caches.`, `runtimes.`). Every list card has a filter box in its toolbar. The Cargo package and the release binary are both named `pergo` (`pergo.exe`).
- **UI style:** follow `docs/style.md`. It lists the 24 UI principles (no colored left borders, delete extra text, never nest modals, plain copy, no layout shift, full-row click, one skeleton, no gradients, no emoji icons, no fake live dots, no eyebrow labels, working scrollbars, action-named buttons, fewer font sizes, plain characters, real numbers, reuse components), the 4 px spacing scale (`GAP_XS` 4, `GAP_SM` 8, `GAP_MD` 12, `GAP_LG` 16, `CARD_PAD` 16, `MODAL_PAD` 20), the modal skeleton (`MODAL_W` 440, `MODAL_LIST_H` 300, one-line rows with `check_slot`) and the table standard (sortable headers, resizable columns, Columns popover). Every new table and modal must use this standard. Do not use off-grid spacing values (1, 2, 6, 10, 14) except for borders. Feature code must not use raw `px()` literals for sizes or spacing: use theme tokens (`GAP_*`, `H_*`, `R_*`, `CARD_PAD`) or rem-based sizes (`rems(...)`, `FS_*`); `px()` is only for theme token definitions and canvas/layout geometry already in pixels.
- **Themes:** selected theme path is stored in `Config.theme`. Imported files are copied to `<data folder>/themes`; VS Code themes are read in place from installed extension folders. Load with `themes::load_theme`, then `theme::set_palette` and `theme::refresh`.
- **Settings:** stored in `pergo.config.json` in the data folder (`%APPDATA%\pergo` by default). A custom data folder is saved in `HKCU\Software\Pergo\DataDir`; backups live in `<data folder>/backups`. Add `#[serde(deny_unknown_fields)]` to new config structs.
- **Dependencies:** declare versions in `[workspace.dependencies]` in the root `Cargo.toml`; application crates inherit them with `.workspace = true`.
- **Safety on the dev machine:** do not run real package updates, uninstalls, leftover deletes, cache/junk wipes, cleaners, free-space erase, or unrecoverable deletes on the user's system unless the user asks. Delete temporary test files afterwards. Files go to the Recycle Bin and registry keys are backed up before delete; keep destructive confirmations.
- **Do not edit `Cargo.lock` by hand.** Use `cargo` commands.

### Quality and Workflow
- **Quality SSOT:** `./scripts/quality-gates.sh` (the `xtask` engine) runs the checks for the active tier from `config/xtask.json` (`pull-request` by default). Override with `--tier <name>` or `$XTASK_TIER`. For core changes the gate runs `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --all-features -- -D warnings`, `cargo build --workspace --all-targets`, tests, and rustdoc checks.
- **Tools that are missing are skipped** in the `pull-request` tier (advisory); `protected-branch` and `release` fail closed. Install extras with `./scripts/bootstrap.sh` or `cargo install` / `npm install -g`.
- **When-changed selection:** `xtask quality run --changed-from <ref>` uses the `when_changed` glob maps; `--explain` shows the selection. Without readable git state the gate selects all checks.
- **File size:** target 500 LOC per source file. `src/` is split into domain folders and `gui/` submodules, but several larger files still exceed 500 lines (for example `ui/themes.rs`, `ui/icons.rs`, `base/util.rs`, `cleanup/junk_rules.rs`, `gui/columns.rs`, `gui/install/render.rs`, `gui/caches/render.rs`, and `gui/settings/appearance.rs`). The gate enforces 3600 lines until a later cleanup; see `docs/adr/0003-file-size-exception.md`.
- **Docs:** all public items should have `///` doc comments. Rustdoc builds with `-D warnings`.
- **Build cache:** keep `target/` between runs so rebuilds stay fast. `./scripts/quality-gates.sh`, `make ci`, and `./scripts/code-quality.sh check` do not clean. Run `./scripts/sweep-target.sh` (or `make sweep`) to trim `target/` to 6 GiB with `cargo-sweep` and drop incremental caches (extra build data Cargo saves for faster rebuilds) not used in 14 days; it keeps fresh data. Use `cargo clean` / `make clean` only for a full reset (toolchain change, odd build errors, cold-build test). `./scripts/doctor.sh` warns when `target/` passes 5 GB.
- **Context:** run `bash scripts/generate-llms-txt.sh` after significant structure changes.
- **Commits:** conventional commits, lowercase subject (`fix(scope): add ...`, not `fix(scope): Add ...`).

## Change Workflow

1. **Discover:** read the relevant files under `crates/pergo-core/src/`, `crates/pergo-gui/src/`, and `crates/pergo-tui/src/`, `docs/architecture.md`, and `.agents/SKILLS.md`.
2. **Plan:** identify affected files and required test coverage.
3. **Test-first:** add or update tests before logic changes.
4. **Implement:** follow the conventions above.
5. **Quality check:** run `./scripts/quality-gates.sh`. If a tool is not installed, run the checks listed in Quick Reference. Run `./scripts/sweep-target.sh` when `target/` gets large; skip `cargo clean` unless a full reset is needed.
6. **Commit:** use the conventional commit format. Do not commit, push, or release unless the user asks.
