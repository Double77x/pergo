# Changelog

All notable changes to Pergo are documented here. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and [Conventional Commits](https://www.conventionalcommits.org/).

## [0.2.0] - 2026-12-28

### Added

- Pergo data folder: settings, imported themes, registry backups, and cache live in `%APPDATA%\pergo` by default. Settings > General > Storage shows the folder, opens it, and can move it to any folder (saved in `HKCU\Software\Pergo\DataDir`) or back to the default.
- Uninstall history: Settings > Uninstalled lists programs you removed with Pergo. You can scan leftovers for one program or all of them, remove one record, or clear the list. The list is saved in the data folder.

### Changed

- Settings no longer has a separate Changelog page. The changelog now sits under Updates and shows the last five versions from the repository root `CHANGELOG.md` as Markdown.

## [0.1.0] - 2026-12-25

### Added

- GPUI desktop app with Updates, Installed, and Caches tabs.
- Terminal UI (`--tui`) and list mode (`--list`).
- Package managers: Winget, Scoop, Chocolatey, uv, npm, pnpm, pip.
- Per-package progress in the GUI and TUI, with byte-fraction and percent parsing.
- Chocolatey elevation through one hidden elevated helper job per update batch.
- Portable settings (`pergo.config.json` next to the executable).
- Cache listing and clearing for each manager that supports it.
- Embedded application icon.
- GUI asks for administrator rights once at startup (`run_as_admin` setting), so Winget, Chocolatey, and other updates run without more UAC prompts. The Help popover explains this, and Settings has a toggle for it.
- Custom user themes: import a theme JSON file or pick a VS Code theme installed on the PC from Settings > Theme. Imported themes are copied to the portable `themes` folder.
- Main cards are more translucent over the acrylic backdrop and follow the selected theme.
- Settings > Appearance has a Glass material choice: Acrylic (live blur of the windows behind, heavy on the GPU, default) or Mica (fast wallpaper tint, no blur).
- Release workflow builds, checks, and attaches `pergo.exe` to GitHub Releases on version tags and manual runs.
- Release workflow also attaches `pergo.exe.sha256` and records GitHub build provenance on public repositories; the README explains how to verify a download.
- The Cargo row in the Caches tab now shows the Cargo logo.
- Pergo checks GitHub Releases at startup and shows a toast with a Get update button when a newer version is available. Settings has new Updates and Changelog pages with the version, a startup check toggle (`check_updates_on_start`), a manual check, download buttons, and release notes.
- Release workflow scans `pergo.exe` with VirusTotal and adds the report link to the release notes when the `VT_API_KEY` repository secret is set.

### Changed

- Renamed leftover and junk internals to generic names (`cleanup/leftover_scan/`, `cleanup/leftover_data.rs`, `JunkRules::defaults`) and removed third-party tool names from code, comments, help text, and docs.
- Loading views share one animated accent spinner (`widgets::loading_state` and `widgets::loading_spinner`) across Updates, Installed, Install, Autorun, Leftovers, Caches junk views, cleaner and broken-entry scans, and the Settings theme and changelog loads.
- The main window uses DWM Acrylic by default for live glass blur, syncs the DWM light/dark tint with the active palette, and falls back to opaque theme surfaces when glass is unavailable (older Windows, Windows 11 21H2, transparency effects off, or a rejected DWM attribute). Configs that saved the first Mica default move to Acrylic once (schema 2). Glass opacity now scales the frame alpha from the card alpha.
- Renamed the app from pkgup / WinUpgrade to Pergo. The Cargo package, binary (`pergo.exe`), config (`pergo.config.json`), cache folder (`%APPDATA%\pergo`) and temp job folders now use the Pergo name.
- Refactored large data tables out of the cleanup, registry, and theme code into `leftover_data.rs`, `junk_targets.rs`, `registry_paths.rs`, and `theme_data.rs`. Shared uninstall registry roots and removed repeated path and token allocations in leftover and junk scans.
- Split the leftover scanner, table engine, Settings modal, app state, Tools tab, Install tab, Caches tab, Installed tab, Autorun tab, details pane, window chrome, and background workers into focused module folders (`cleanup/leftover_scan/`, `gui/table/`, `gui/settings/`, `gui/state/`, `gui/tools_view/`, `gui/install/`, `gui/caches/`, `gui/installed/`, `gui/autorun_view/`, `gui/preview/`, `gui/chrome/`, `gui/workers/`). The Install table now shares the table text sort helper.
- Finished splitting `gui/state/`, `gui/settings/`, and `gui/package_view/` into focused child modules (`state/{queue,installed,jobs,shell}.rs`, `settings/{theme,general}.rs`, `package_view/{mod,toolbar,list,row}.rs`). Shared selected-update checks and glass-opacity stepping, reuse of fitted Updates widths in the header and table, single-pass source grouping, and borrowed Installed selection keys remove repeated scans and allocations.
- Build tooling keeps `target/` between passing local quality runs (`./scripts/quality-gates.sh`, `make ci`, `./scripts/code-quality.sh check`) so rebuilds stay fast. `./scripts/sweep-target.sh` (or `make sweep`) trims `target/` to 6 GiB with `cargo-sweep` and drops incremental caches older than 14 days; `make clean` and `./scripts/code-quality.sh clean` remain a full reset, and `./scripts/doctor.sh` warns when `target/` passes 5 GB.
