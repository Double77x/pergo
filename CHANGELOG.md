# Changelog

All notable changes to Pergo are documented here. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and [Conventional Commits](https://www.conventionalcommits.org/).

## [Unreleased]

## [0.3.6] - 2027-01-02

### Added

- VS Code extensions are a package manager (the fourteenth): installed extensions appear in Updates and Installed, and Install searches the Marketplace through the gallery API, since the `code` CLI has no update lookup. Installs and updates still run through `code --install-extension`.
- Scheduled tasks in Autorun: Task Scheduler tasks are listed with trigger and account, and can be run now, enabled, disabled, or removed. Windows-provided tasks are listed but cannot be removed from Pergo.
- Bundle export and import (Settings > General, and the Installed sidebar): export saves the installed set with saved per-package options as one portable JSON file; import reinstalls every missing package pinned to its saved version, in one queued job behind one confirmation.
- History rollback: expanding a finished update or install record shows the versions before and after, what the installers changed in startup items, and Roll back, which returns the packages to their previous versions with one-run version pins (saved per-package options are unchanged) and verifies the result by rescanning each manager.
- Tools > System Doctor: the PATH Doctor audits the system and user PATH for missing, duplicate, empty, and shadowed entries. Removal backs up the Environment key first, preserves expandable (`REG_EXPAND_SZ`) entries, and broadcasts the environment change.
- Ctrl+K command palette: jump to any tab, setting, Tools page, or loaded package row by typing. The palette only navigates and selects rows; it never starts a job.
- Duplicate-install finder: the Installed sidebar Duplicates filter shows programs installed more than once across sources.
- Deprecated and yanked badges: an available version that its registry has deprecated or yanked (npm, PyPI, NuGet, crates.io) carries a badge in Updates and Install, with the detail in the preview pane.
- MSI repair: Repair in the Installed row menu runs the Windows Installer repair for MSI programs, through the shared queue with its own History kind.
- `--data-dir <folder>` (and the `PERGO_DATA_DIR` environment variable): uses that folder as the data folder for one run, ahead of the saved custom folder, without writing the registry value. Handy for portable use and isolated agent and CLI runs.
- Unrecoverable delete drag and drop: drag files onto the page from Explorer to queue them, and drag a row out to Explorer to copy the file there instead of deleting it.

### Changed

- Tools > Broken entries and PATH Doctor are now one System Doctor page with PATH entries and Broken entries sections. Scans stay lazy per section, and the sidebar count combines both finding sets. The command palette has a direct Broken entries entry.
- Manager and source counts are now fourteen managers and sixteen installed sources (VS Code extensions added; Registry programs and MS Store remain Installed-only sources).

### Fixed

- Disk usage Open location now opens the tile's own folder: Explorer receives the `/select,<path>` argument verbatim instead of opening Documents.
- Disk usage treemap labels no longer overlap: a tile with no header band whose children are shown no longer draws its own label over its first child, and a name wider than its tile is hidden instead of clipping mid-word.
- PATH Doctor badges no longer wrap mid-word at larger font scales; they size to their content.

## [0.3.5] - 2027-01-01

### Added

- Update hold rules: Hide, Skip version, and Skip major from Updates row menus and preview panes. The Hidden view is now a sortable table with Rule and Source columns and a fixed Restore action, and the hold rules also filter `pergo agent updates`.
- Operation history in its own top-level History tab: the last 1,000 operations with captured logs, filter, column sorting, expandable entries, clear confirmation, and a retry-after-restart banner.
- Tools > Managers: per-manager health rows with status, last success or failure, version check and Check all, plus confirmed maintenance actions for winget source update and reset, Scoop cleanup, and cache clearing.
- Per-package options: save a version, architecture, scope, install location, or extra arguments for one package from the Install confirmation, Updates menu, preview pane, or Installed preview. Each manager shows only the fields it supports, and saved options pass to install, upgrade, uninstall, and `pergo agent apply`.
- Retry after restart: when a job fails because Windows needs a restart, Pergo saves it in `retry-after-restart.json`. After boot, the History tab and a startup prompt offer to queue it again, up to three tries.
- Parallel operations: Settings > General > Parallel operations sets how many queued actions run at once (1 by default, up to 8). Actions that share a manager, package, disk operation, or registry lock wait for each other. The queue popover lists running jobs with per-job progress, and Stop cancels all running work.

### Changed

- Winget uses shared version ordering, argument validation, and listing helpers. It remembers completed upgrades to hide stale and refused targets, and handles restart, file-lock, and elevation exit codes.
- Chocolatey and Scoop filter pinned rows, accept known listing exit codes, use non-interactive flags, and handle no-op, restart, global, and held-package cases.
- npm, pnpm, Yarn, Bun, pip, uv, pipx, and uv tool check listing failures, compare versions before offering updates, parse JSON and wide output, handle blocked scripts and pip environment retries, and validate package values before passing them to commands.
- Cargo and .NET tools skip git and path Cargo installs, choose the highest NuGet version, report listing failures, and pass the .NET architecture option as `--arch`.
- Manager listing commands now have bounded timeouts (180 seconds, 300 seconds for winget), and scan errors record their source.
- Unreadable config files are kept as `pergo.config.json.invalid` instead of being overwritten, and manager availability checks refresh after a manager install.
- Disk usage explore jumps inside the loaded tree when the folder is present and uses the fallback program location.
- Updated the Linux-only GPUI dependencies `zbus` and `zgvariant` to clear security advisories.

### Fixed

- Leftover scans for versioned programs, such as Python 3.12.10, no longer flag other installed versions or select shared family folders and registry keys. Unversioned shared items are dropped only when another version is installed or found.
- Jobs no longer stay at 99% when a detached child process keeps stdout or stderr open. The runner drains output with a bound, and timeout or cancel kills the process tree.
- Cache clears with a few locked files now report a partial result instead of a complete failure.
- Package options modal sizing and alignment, and theme modal widths and fields, now fit their content.

## [0.3.4] - 2026-12-31

### Added

- Disk usage tab: a size treemap for drives and folders with hover and keyboard navigation, Age and filtered layouts, a live scan preview, session and saved snapshot loading, and a details preview for the selected tile. Mark files and folders for recycle or permanent delete through the shared queue, with protected-path checks. Updates, Installed, and Caches row menus can open a location in Disk usage.
- Agent mode for scripts and coding agents: `pergo agent <command>` prints one JSON envelope for updates, installed, search, caches, junk, disk, broken, autorun, cleaners, and diagnose. Mutations use plan and apply with a single-use 15-minute token, revalidation at apply time, and the off-by-default `agent_allow_mutations` setting in `pergo.config.json`. `pergo agent mcp` serves the same surface as MCP tools over stdio.
- npx cache row for the npm cache root's `_npx`, `_prebuilds`, and `_logs` folders. It follows the npm source checkbox and deletes directly. Cache row menus and previews open the clicked row's own folders, copy all resolved folders, and open them in Disk usage.
- JS global package moves between npm, pnpm, Yarn, and Bun with confirmation and leftover scans. Pergo installs the same id and version with the target first, removes the source copy, and skips package manager packages. Leftover paths cover pnpm shims, Bun global packages, and Yarn global packages.
- Junk scan targets for profile `.cache`, developer caches, Windows setup temp files, and an opt-in Windows.old group, with new Profile cache and Developer caches categories. Windows.old starts unselected so the rollback copy remains until chosen.
- A 16-slot data colour palette for every theme. Built-in, VS Code, and flat themes derive a coherent treemap palette from their accents, and flat themes can override individual slots such as `dataCode` and `data_cache`.
- Queue badges on Broken entries, running Disk usage scans in the queue popover, Disk usage deletes and JS moves in the shared queue, and percent labels on every progress readout.

### Changed

- Every mutating view action now runs through the shared action queue on a worker thread (Runtimes install/uninstall/set-default, Autorun run/remove/service toggle, and Broken entries delete included): action buttons flip to "Queue …" while work runs instead of disabling, and these actions no longer block the UI thread.
- Settings > Supply chain: Apply/Remove re-checks only the changed row (spinner with "Checking…" in that row) instead of clearing and reloading the whole list; other rows keep their probed state.
- In-app help now covers the Disk usage tab, agent mode, and the new cleanup targets.

### Fixed

- Log scrolling: wheel-up now actually pauses auto-scroll (the delta sign was inverted for GPUI, where a positive delta scrolls down), and follow no longer resumes on its own after 10 s of quiet, yanking readers back to the bottom; it resumes at the bottom or via the Latest button.
- Installing Rustup no longer opens a separate terminal window: winget launches `rustup-init.exe` without `CREATE_NO_WINDOW`, where it waits at its prompt and reports failure on close. Pergo now downloads `rustup-init.exe` (honoring a pinned version) and runs it hidden and unattended, streaming output to the log. Winget no longer tracks Rustup after this; `rustup self update` covers it.
- User-scope winget installs, upgrades, and uninstalls from an elevated Pergo now retry unelevated successfully: the retry spawns via `CreateProcessWithTokenW` with a duplicated Explorer token, because `CreateProcessAsUserW` fails with `ERROR_PRIVILEGE_NOT_HELD` (0x80070522) from elevated callers. When a retry still cannot start, the original administrator-context error is preserved.
- Log lines from tools that write CRLF endings (for example cmd.exe) were silently dropped; they now reach the log.
- Reinstalling after an installer-technology change now falls back to the program's own uninstaller when winget cannot uninstall (Microsoft Edge), then to installing over the existing version when removal itself is blocked (sticky Edge, exit 93). If that also fails the package is hidden from updates, and choosing Skip on the prompt hides it too; restore either from the Hidden view.
- PyManager install and uninstall now pass `--yes` to accept its confirmation prompt. Job children run with stdin closed, so its `[Y/n]` prompt previously read EOF, declined, and exited successfully without changing anything.

### Performance

- Disk usage scans list drives through Windows directory APIs with an elevated NTFS MFT fast path, walk folders in parallel, and keep a compact tree and saved snapshots, so large drives scan faster and saved results can load without a new scan.
- Junk target scans and junk-rule matching run in parallel, cleaner items are sized in parallel, and junk and cleaner deletion use the shared parallel purge helper while keeping target and path order deterministic.

## [0.3.3] - 2026-12-30

### Added

- Runtimes tab for installed language runtimes (rustup, Python Install Manager, uv python, pyenv-win, fnm, nvm-windows). Only managers present on the machine are shown; versions can be installed, uninstalled, and set as default, with installable versions filtered to the machine architecture. Missing managers can be installed from winget.
- Supply-chain cooldowns in Settings > Sources: one row per supporting manager (npm, pnpm, Yarn, Bun, Deno, uv, pip) with its detected version, whether a minimum release age is active, and its own days setting, applied in each manager's own units and config.
- Bun, Yarn Classic, pipx, uv tool, dotnet, and Cargo global-package managers: list, upgrade, install, uninstall, and cache handling like the existing managers.

### Changed

- Registry and metadata fetches now use an in-process HTTP client with connection pooling (gzip, system proxy support), keeping the bundled curl as a fallback. Lookups still run at most eight at a time.
- Internal restructure into pergo-core, pergo-gui, and pergo-tui library crates under a thin binary (no user-visible change; backend-only checks no longer compile the GUI tree).

### Fixed

- Appearance > Font size slider: the thumb now follows the selected theme instead of an unthemed dark default in light themes, and the scale now has tick marks with 80%, 100%, and 130% labels aligned to the thumb positions.

### Performance

- Leftover scans, installed folder-size fill, junk scans, and list filtering do less repeated work (single-pass matching, one shared parallel size walk, allocation-free filters).
- Release builds use thin LTO, cutting release build time with no measurable runtime difference for this process-bound app.

## [0.3.2] - 2026-12-30

### Added

- Queue position badges. Rows in Updates, Installed, Install, and Caches that are waiting in the action queue show a small numbered badge next to their icon with their 1-based queue place, in the same style as the queue count on the app logo. Reordering or cancelling in the queue flyout updates the badges at once, and a badge disappears as its action leaves the queue and the job cell takes over.
- Cargo is a Settings > Sources checkbox like the other managers, and its Caches row follows it. Existing installs get Cargo enabled once by migration, so the row stays until you untick it.
- Settings > Help has a Glass backdrop entry under Appearance, covering Acrylic live blur versus Mica wallpaper tint, the Windows 11 22H2 and transparency requirements, the Windows 10 acrylic exception, and why glass opacity has no effect while the glass backdrop is off. Settings > Appearance also shows the backdrop state that actually applied, including your Windows build number when glass is unavailable, and a DWM rejection is written to the log.

### Changed

- Settings > General is grouped into Updates, Safety, Logs and lists, and Storage sections instead of one Behavior box, so each setting is easier to find. Storage keeps the data folder and Pergo cache rows.
- Items deselect as soon as they enter the action queue, on Updates, Installed, Install, and Caches. Before, selection cleared only when the job finished (Caches) or not at all.

### Fixed

- The window and modals scale to small laptop displays. The startup window now fits inside 85% of the display usable area instead of filling the screen at 150% scaling, Settings shrinks with the window height instead of staying 620 px tall, and list modals (Fonts, Backups, Hunter) shrink their lists and keep a margin from the window edges.
- Caches no longer lists package managers that are not installed or have empty caches as rows of zeros. A cache row appears only when the size scan finds files, matching how empty junk groups were already dropped.
- Install search, the Caches junk scan, and the Tools cleaner and broken-entry scans no longer silently do nothing while a job is running. These read-only searches run alongside queued jobs, like the package cache size scan already did.
- The Installed toolbar "Queue uninstall" button no longer discards clicks during a job, and the Installed, Caches, and Install preview panes now queue their actions like the toolbars and context menus do instead of greying out.
- Install result details could stay stuck on loading forever when the in-flight lookup cap was reached. The lookup now reports the drop and the row clears its loading state so selecting it again retries.
- npm and pnpm commands failed with "program not found" on standard Windows installs, where Node and pnpm expose only `.cmd` shims that Windows cannot launch directly. Manager commands now detect batch shims in PATH search order and run them through `cmd /c`. This also fixes npm and pnpm being silently skipped by update and installed scans on such machines, and cache clears such as the 1.7 GB npm cache.
- Winget install, upgrade, and uninstall of user-scope packages (such as Fast Node Manager, cURL, and Deno) failed with exit code `0x8A150011` because Pergo runs elevated and winget refuses user-scope packages from an administrator context. Such attempts now retry once without administrator rights, dropping to a duplicated Explorer shell token.
- Winget uninstall failures now fall back to the program's own uninstaller when winget cannot remove the package, which covers Microsoft Edge, whose setup.exe uninstaller does not match winget's installer path. Winget failures also show plain words plus winget's own error line instead of a bare exit code.

### Performance

- The log pane renders only the newest 120 lines instead of up to 600 selectable-text elements every frame, which was the main repaint cost during cache clears and other chatty jobs. Copy log and Save log still export the full session.
- Installed list filtering and sorting are memoized per change instead of running several times per frame, so scrolling a sorted Installed list no longer resorts thousands of rows on every repaint.
- Installed sidebar source counts are tallied in one pass instead of one filter per source per frame.
- Icon resolution for Updates packages uses one indexed lookup over the installed list instead of a linear scan per package after each scan.
- The queue logo image is decoded once instead of on every frame.
- Installed folder-size checks no longer clone row keys on every frame once all sizes have been attempted.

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
