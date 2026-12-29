# Changelog

All notable changes to Pergo are documented here. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and [Conventional Commits](https://www.conventionalcommits.org/).

## [Unreleased]

## [0.3.1] - 2026-12-29

### Fixed

- The in-app update can no longer end in silence. The update helper writes each step to `pergo-update.log` next to the exe, retries the copy-and-move swap while a scanner holds the files, restarts the old app with a topmost error box when the old app is still running or the swap fails, instead of just closing Pergo.

## [0.3.0] - 2026-12-29

### Added

- Windows tools now has a search box that filters tools by name, detail, or command. It also adds DISM Check Health, DISM Scan Health, DISM Restore Health, and DISM Component Cleanup.
- Auto-save logs in Settings > General. When it is on, Pergo writes the session log to `<data folder>/logs/pergo-YYYY-MM-DD-HHMM.log` and appends each line as it runs. Log cleanup deletes saved logs older than the chosen number of days (default 5; Off keeps all logs), like backup retention. Copy log and Save log export the whole session, and moving the data folder moves the logs with it.
- Updates rows show package icons in the Name column, and the package details pane shows the icon in its header. Pergo looks for local icon files and main executables in Winget, Scoop, Chocolatey, npm, and pnpm package folders. It also scans README and other markdown documents for logo images, skipping badges, and resolves local image files. For packages without a local icon, it fetches the package website icon or a document image. SVG icons now work, so packages like `oxlint` and `oxfmt` show their Oxc logo. It skips generic runtime icons (Bun, Node.js, Electron) and stores icons in the shared icon cache. Rows fall back to the generic package icon when none is found.
- Caches rows have a right-click menu and a details pane, like Updates and Installed. The pane shows the row's details, copy actions, and a Clear button. The Details toggle sits in the Caches toolbar.
- Updates and Installed context menus have Open website when the row has a website URL. It opens the link in the default browser.
- The main window size is saved after a resize, and the next launch opens at that size.
- Keyboard shortcuts: press Esc to close the open dialog or Settings, and press Ctrl+R to refresh the current view. Settings > Help lists both shortcuts.

### Changed

- Network commands (Network Diagnostics, Network Information, and TCP/IP Netstat), Check Disk, System File Checker, and DISM tools now run in the Pergo log instead of opening a console window. Output streams line by line, Stop ends the tool, and a clear message shows when administrator rights are needed.
- Tools now has Zero Write and Trim in place of Evidence remover. Hard disks get Zero write with 1 to 3 passes (default 1) and a time estimate based on free space and pass count; the worker refreshes the estimate from measured speed after the first 256 MB. SSDs and supported USB drives get Trim through Windows, which writes no data and adds very little wear. Flash drives without Trim support cannot be selected, and SSDs never get zero-written. The page and confirmation explain that Trim needs administrator rights, is not a secure erase, and that whole-drive erase uses Windows Sanitize or crypto erase on a data disk. One pass is enough for a hard disk; more passes only add time. Selected drive rows clear as soon as the action is queued.
- The log keeps one continuous session. Queued actions, uninstalls, installs, leftover deletes, cache clears, cleaners, and new scans add to it instead of clearing it, and each action starts after a blank separator. Copy log and Save log include the full session.
- Each run now starts with a divider and a coloured marker, with two blank lines before it. This covers scans, jobs, cleaners, and in-app tools, so each section is easy to find in the combined log. Copy log, Save log, and auto-saved logs show the marker as `== ... ==`.
- Log lines are easier to read: action headers are bold, confirmations show in green, errors show in red, and command output is indented under its action with the worker indent removed. Result messages read like `Updated numpy from 2.5.5 to 2.6.0`, `Failed to update numpy: …`, and `Cleared pnpm cache.` in place of `ok: numpy` and `FAIL` lines, and package jobs end with a summary line.
- Updates default columns now show Name, ID, Description, Version, Available, Released, and Source. The column list order is Name, ID, Description, Publisher, Version, Available, Released, Source, Website. Publisher and Website start hidden. The column previously called Homepage is now called Website.

### Fixed

- winget updates for MSI or ARP programs installed outside winget, such as PowerShell 7, no longer fail with `No installed package found matching input criteria`. When winget cannot find the package by id, Pergo retries the update by its exact listed name.
- winget updates that fail because the new version uses a different install method now show a clear message in place of a raw exit code. This happens with PowerShell 7.7, which uses MSIX, so winget cannot update PowerShell 7.6 MSI installs in place. In the GUI, Pergo pauses the queue and offers to uninstall the old version and install the new one with winget, or skip the package and continue the queue. The prompt warns that settings inside the install folder may be removed by the uninstaller. The winget uninstall also retries by exact package name when winget cannot find an MSI program by id, so the old version can be removed in the same flow.
- Updates rows now reuse the matching Installed row's icon when the app is not in a manager package folder. This fixes icons for winget updates that Pergo lists as EXE installs, such as Oh My Posh, PhotoCraft, and PowerShell. Icon lookup also checks executables on `PATH` when no folder or icon path is recorded. The icon cache version is bumped so old misses are retried.
- Open location on an Updates row now finds the matching Installed row across sources, so winget updates for MSI and EXE apps open their folder. Install folder lookup also falls back to PowerShell 7's `InstalledVersions` registry entries during scans and to executables on `PATH` when opening a folder with no recorded location.
- Installed rows find their icon when the recorded install folder is on a drive that changed letter. When a path is missing on its drive, Pergo checks the same path on the other mounted drives. Opening the install folder and measuring its size use the same check. The icon cache refreshes so earlier missing icons load again.
- Context menus use a trash can icon for Uninstall and Clear cache. Context menu icons are 14 px and line up with their labels across Updates, Installed, and Caches.
- Open website in the Updates and Installed context menus no longer crashes the app. It opens the link from a background task, like other links in the app.
- Opening a Windows tool such as Group Policy no longer crashes the app. Shell launches now run on a background thread, like Open website and other links, so Windows messages cannot re-enter the GPUI window handler. Open Services in the Autorun Manager uses the same path, and Startup folder items open without blocking the UI.
- Change folder in Settings > General no longer crashes the app. The folder picker now runs on a background thread and returns its result to the UI, like Save log and Import theme. The Add files and Add folder pickers in Unrecoverable delete use the same path.
- During an update with no reported progress, the log header progress bar shows the item position, such as `1/2`, in place of `…`.
- The Updates context menu now has Open location, which opens the package install folder. Before, Open data folder opened the Pergo data folder.
- Package icons no longer show a generic runtime logo, such as Bun, for wrapped CLIs. `@opencode/cli` now shows the OpenCode logo.
- Update now downloads the new `pergo.exe`, replaces the running portable exe, and restarts Pergo. Before, the update button only opened a download link. The startup update toast uses the same flow.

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
