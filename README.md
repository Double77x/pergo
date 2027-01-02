<p align="center"><img src="crates/pergo/assets/icon.svg" width="96" alt="Pergo logo"></p>

<h1 align="center">Pergo</h1>

<p align="center"><b>Update, uninstall, and clean Windows software from one window.</b><br>
Native GPUI desktop app, written in Rust, one portable exe.</p>

<p align="center">
  <img src="https://img.shields.io/badge/Windows-10%20%7C%2011-d14d08" alt="Windows 10 and 11">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-d14d08" alt="MIT license"></a>
  <img src="https://img.shields.io/badge/Rust-1.100%2B-d14d08" alt="Rust 1.100 or newer">
</p>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset=".github/assets/hero-dark.webp">
  <img src=".github/assets/hero.webp" alt="Pergo on the Installed tab with Syncthing Tray selected and its details pane open">
</picture>

<div align="center">

<table align="center">
  <tr>
    <td align="center" width="25%"><h3>14</h3>package managers<br><sub>winget, scoop, choco, npm, pnpm, yarn, bun, pip, uv, pipx, uv tool, .NET tools, Cargo, VS Code extensions</sub></td>
    <td align="center" width="25%"><h3>16</h3>installed sources<br><sub>the 14 managers plus Registry programs and Store apps</sub></td>
    <td align="center" width="25%"><h3>9</h3>tabs in one window<br><sub>Updates, Installed, Install, Caches, Disk usage, Autorun, Tools, Runtimes, History</sub></td>
    <td align="center" width="25%"><h3>1</h3>portable exe<br><sub>no installer, no console windows</sub></td>
  </tr>
</table>

</div>

## Why Pergo

- **Everything in one window.** Winget, Scoop, Chocolatey, npm, pnpm, Yarn, Bun, pip, uv, pipx, uv tool, .NET tools, Cargo, and VS Code extension updates sit beside installed programs, new installs, caches, startup items, and cleanup tools.
- **Uninstall without leftovers.** Every uninstall runs through the right manager, built-in uninstaller, MSI, or `Remove-AppxPackage`. Pergo then finds the folders, shortcuts, and registry keys that were left behind.
- **Clean up what builds up.** Package caches, junk files, browser and developer caches, startup entries and scheduled tasks, dead PATH entries, and broken uninstall registry keys are in the same window, with a confirmation before anything is removed.
- **See where the space went.** The Disk usage tab draws any folder or whole drive as a treemap, coloured by what kind of data it is (code, caches, system, audio, photos, videos, documents, data, archives, and more), with reclaimable space hatched, a details pane for any tile, and mark-and-recycle from the map itself. The legend and its totals follow the folder you drill into, so filtering by a kind keeps matching what is on screen. Row menus in Updates, Installed, and Caches open the folder straight in Disk usage.
- **Find a file without leaving the map.** Type a file name or extension in the Disk usage search box and the treemap switches to a table of matching files with folder, size, type, and modified date. Rows appear as matches are found instead of waiting for the whole scan. Pick a row for the details pane, then press Show in treemap or use the row menu to jump to its folder with the file selected. Search uses the same scan, so there is no second scan.
- **Saved views, fresh checks.** Installed, Disk usage (and its file search), and Autorun show their last results at once when you return, then Pergo checks for changes in the background. Refresh runs a full scan again, and Clear cache removes the saved data.
- **Built for coding agents too.** `pergo agent` runs the same scans as structured JSON from the terminal, with plan/apply mutations behind a config permission, and `pergo agent mcp` serves it all as MCP tools over stdio.
- **Safe by default.** Nothing in Windows changes without your action. Leftover files go to the Recycle Bin, registry keys are saved to `backups` before delete, and the scanner skips system folders and data that belongs to other apps.
- **Fast and portable.** One `pergo.exe` with no installer and no console windows. Settings, themes, backups, and saved views live in `%APPDATA%\pergo` by default. Saved results open at once while fresh checks run in the background.

## Supported package managers

Pergo drives each manager through its own CLI and installs exact versions only. The checks mark what Pergo can do with that manager today:

| Manager | Updates | Installed | Search & install | Cache | Notes |
|---|---|---|---|---|---|
| Winget | ✓ | ✓ | ✓ | — | System and user apps |
| Scoop | ✓ | ✓ | ✓ | ✓ | User-scope apps and tools from Scoop buckets. Scoop publishes no download counts, so that column stays empty |
| Chocolatey | ✓ | ✓ | ✓ | ✓ | Community feed packages. When Pergo runs unelevated, one hidden elevated helper runs each job |
| npm | ✓ | ✓ | ✓ | ✓ | Packages installed globally |
| pnpm | ✓ | ✓ | ✓ | ✓ | Packages installed globally |
| Yarn | ✓ | ✓ | ✓ | ✓ | Classic (1.x) global packages. Yarn Berry has no global installs |
| Bun | ✓ | ✓ | ✓ | ✓ | Packages installed globally |
| pip | ✓ | ✓ | ✓ | ✓ | Packages in the active Python environment |
| uv | ✓ | ✓ | ✓ | ✓ | `uv pip` packages, plus uv itself via `uv self update` |
| pipx | ✓ | ✓ | ✓ | — | Isolated CLI applications, each in its own environment. Shares pip's cache |
| uv tool | ✓ | ✓ | ✓ | — | Isolated CLI applications installed with `uv tool`. Shares uv's cache |
| .NET tools | ✓ | ✓ | ✓ | ✓ | Global tools installed with `dotnet tool install -g` |
| Cargo | ✓ | ✓ | ✓ | ✓ | Binaries installed with `cargo install`. Cargo has no cache-clean command, so Pergo deletes the crate cache folders directly |
| VS Code extensions | ✓ | ✓ | ✓ | — | Extensions installed with `code --install-extension`. Latest versions and search come from the Marketplace gallery API, since the editor CLI has no update lookup |

Registry programs and MS Store apps are also Installed sources, for uninstall and leftover cleanup; they have no manager updates or installs. Enable or disable any source in Settings > Sources.

## Features

<div align="center">

<table>
  <tr>
    <td width="50%" valign="top"><picture><source media="(prefers-color-scheme: dark)" srcset=".github/assets/updates-dark.webp"><img src=".github/assets/updates.webp" alt="Updates tab with Oh My Posh selected and its details pane open"></picture><br><b>Updates</b><br>Scans the enabled managers for newer versions. Each row shows the installed version, available version, release age, and source, with a details pane and one-click update. Hide an update, skip one version, or skip major versions; restore them any time from the Hidden view. Deprecated or yanked available versions (npm, PyPI, NuGet, crates.io) carry a badge. History and Hidden rows in the sidebar open finished operations and saved rules. Expanding a History record shows what the installers changed in startup items, and offers Roll back to the previous versions.</td>
    <td width="50%" valign="top"><picture><source media="(prefers-color-scheme: dark)" srcset=".github/assets/install-dark.webp"><img src=".github/assets/install.webp" alt="Install tab with search results for node and the Node.js details pane open"></picture><br><b>Install</b><br>Search the enabled managers at once. Results stream in as each source answers, then fill in downloads, release dates, and creation dates in the background, with a details card and install after confirmation. Installs always pin the exact version shown — no `^` ranges.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><picture><source media="(prefers-color-scheme: dark)" srcset=".github/assets/caches-dark.webp"><img src=".github/assets/caches.webp" alt="Caches tab with package manager caches and junk files"></picture><br><b>Caches</b><br>Package caches and junk files in one table with one selection and one <b>Clear selected</b> job. Junk covers temp files, browser and developer caches (your <code>.cache</code> folder, Go, Gradle, Maven, NuGet, Playwright, JetBrains, and more), crash dumps, Windows Update cache, Windows setup temp files, thumbnails, prefetch, the Recycle Bin, and loose junk files. Previous Windows installations (`Windows.old`) are listed too, unselected by default so the rollback copy stays until you choose it.</td>
    <td width="50%" valign="top"><picture><source media="(prefers-color-scheme: dark)" srcset=".github/assets/autorun-dark.webp"><img src=".github/assets/autorun.webp" alt="Autorun tab with registry entries, startup files, and services"></picture><br><b>Autorun</b><br>Registry Run and RunOnce keys, Startup folder items, services, and scheduled tasks, with sidebar filters. Saved rows show at once, then Pergo checks for changes and refreshes service and task status; Refresh scans everything again. Run an entry, remove it, open its folder, or enable and disable a service or task. Windows-provided tasks are listed but cannot be removed from Pergo.</td>
  </tr>
  <tr>
    <td colspan="2" width="100%" valign="top"><b>Disk usage</b><br>Any folder or whole drive as a treemap: tiles sized by allocated bytes, apparent size, or file count, coloured by data kind (code, toolchains, apps, system, synced, Git, audio, photos, videos, documents, data, archives, caches, agent scratch), with reclaimable space hatched and a legend you can filter by. Common file extensions group into categories (photos, videos, audio, documents, data such as CSV, Parquet, and spreadsheets, archives, code), and unknown folders take their dominant content category. The legend and its totals follow the folder you drill into, so a kind or Recyclable filter keeps matching what is on screen. Type a file name or extension in the search box to turn the map into a table of matching files with folder, size, type, and modified date; rows stream in as matches are found. Pick a row for the details pane, then press Show in treemap or use the row menu to jump to its folder with the file selected; the row menu also opens its location and copies its path. Clear the box to return to the treemap. Scans run in parallel per root (whole-drive NTFS scans read the Master File Table directly when elevated). Saved scans show the last treemap and search results at once and check for changes in the background; press Refresh for a full scan. Without administrator rights, a scan from the last 10 minutes can be shown as-is until Refresh. Very large scans are not saved. The details pane follows the hovered tile with sizes, path, and its largest children. Mark tiles and recycle them in one reviewed job; protected locations are refused. Row menus in Updates, Installed, and Caches open the folder straight in Disk usage.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><picture><source media="(prefers-color-scheme: dark)" srcset=".github/assets/tools-dark.webp"><img src=".github/assets/tools.webp" alt="Tools tab showing the Browsers cleaner list"></picture><br><b>Tools</b><br>Windows tools, browser, Office, and Windows cleaners, Zero Write and Trim, Unrecoverable delete (drag files onto the page from Explorer to queue them), and the System Doctor (dead PATH entries and broken uninstall entries). Hunter mode and Backups open from the Installed sidebar.</td>
    <td width="50%" valign="top"><picture><source media="(prefers-color-scheme: dark)" srcset=".github/assets/appearance-dark.webp"><img src=".github/assets/appearance.webp" alt="Settings Appearance page with light and dark scheme cards and theme tiles"></picture><br><b>Appearance</b><br>Follow Windows or pick Light or Dark. Use a built-in theme (Nord, Catppuccin, Dracula, Gruvbox, Solarized, Tokyo Night, Rosé Pine, One Dark), add a theme file, or pick a VS Code theme already on the PC, set the glass backdrop material and opacity, pick any installed font, and scale interface text from 80% to 130%.</td>
  </tr>
</table>

</div>

### Across the app

- **Installed.** One merged list from sixteen sources with app icons, duplicate removal, filters, sorting, and resizable columns. Uninstall, repair (Windows Installer programs), scan leftovers, open the install location, or remove a registry entry from the row menu. The sidebar's Duplicates filter shows apps installed more than once across sources. Export bundle saves the installed set (with saved per-package options) as one portable JSON file; import it on another machine to reinstall everything pinned, in one queued job behind one confirmation. Programs you uninstall stay listed in Settings > Uninstalled, so leftovers can be scanned later.
- **Runtimes.** Installed versions under rustup, the Python Install Manager, uv, pyenv-win, fnm, and nvm-windows in one list, detected on your machine. Install another version (picker grouped by series or channel), uninstall one, or set the default (every manager except the Python Install Manager, which picks its own). Missing managers install from the sidebar (Rustup runs its official installer directly, hidden, so its output streams into the log instead of opening a terminal window). Runs through each tool's own CLI, so PATH and shell setup stay exactly as that tool expects.
- **Tables and details.** Every table has sortable headers, resizable columns, a Columns menu, a filter box, and a group toggle. `Ctrl+K` opens a command palette to jump to any tab, setting, Tools page, or loaded package row. Updates, Installed, Caches, and Install add a details pane beside the list. Column layout is saved per view.
- **Queue and stop.** Start another action while a job runs and it waits in a queue. Pause, reorder, or cancel the queue from the app logo, which also lists running jobs with elapsed time and scanning roots. Stop ends a running command and its child processes. The session log header can copy, save, expand, or clear the log, and auto-scroll pauses while you scroll up through history (a floating Latest button resumes it).
- **Parallel operations.** Settings > General > Parallel operations sets how many queued actions run at once (1 by default, up to 8). Actions that share a package manager, package, disk operation, or registry lock wait for each other. Stop cancels all running work.
- **Retry after restart.** When a package job fails because Windows needs a restart (for example files in use), Pergo saves it to a retry list. After the restart the History tab and a prompt offer to queue those retries again, up to three attempts.
- **One administrator prompt.** The desktop app asks for administrator rights once at startup, so updates run without more UAC prompts. Turn it off in Settings; Chocolatey updates then start one hidden elevated helper per job.
- **Per-package options.** Save a version, architecture, scope, install location, or extra arguments for one package from the Install confirmation, the Updates menu, or the preview pane. The next install, update, or uninstall of that package passes them to the manager. Each manager shows only the fields it supports. With no saved options, every command stays the same.
- **Release age policy.** Set a minimum release age in Settings to hide and block upgrades that are too new. Settings > Sources > Supply chain can apply a per-manager cooldown as each manager's own global setting (npm, pnpm, Yarn, Bun, Deno, uv, pip): set the days per manager, Apply, and it shows whether the setting is active.
- **Self-update check.** Pergo can check GitHub Releases at startup for a newer version and offer it in a toast and in Settings > Updates, where Update now downloads and installs it. Turn the startup check off in Settings > Updates.
- **Saved views, fresh checks.** The Installed list, Disk usage scans (and the file search inside them), and the Autorun list are saved in the data folder, so they show at once while Pergo checks for changes in the background. Press Refresh (or Ctrl+R) to run a full scan. Updates always scan fresh. When Windows does not let Pergo watch file changes (for example without administrator rights), a Disk usage scan from the last 10 minutes can be shown as-is until Refresh. Very large disk scans are not saved. Clear cache in Settings > General removes all saved lists and scans.
- **One data folder.** `pergo.config.json`, imported themes in `themes`, registry backups in `backups`, saved Disk usage scans in `disk-cache`, the Autorun list in `autorun-cache.json`, and the other cache files live in `%APPDATA%\pergo`. Change the folder in Settings > General; Pergo moves the files with it.
- **Fonts.** Settings > Appearance > Font picks any installed font, and the font size slider scales interface text from 80% to 130% (default 100%).
- **Terminal and script modes.** `--tui` starts a terminal updater. `--list` and `--list-programs` print tab-separated text and exit. `pergo agent` prints one JSON envelope per command for coding agents and scripts.
- **Agent plan/apply (opt-in).** Agent commands are read-only unless you set `"agent_allow_mutations": true` in `pergo.config.json`. Mutations then go through `pergo agent plan` (validates targets, returns a single-use token that expires in 15 minutes) and `pergo agent apply <token>` (revalidates, then runs the same core calls as the GUI). `pergo agent mcp` serves the same surface as MCP tools (`pergo_updates`, `pergo_plan`, …) over stdio. Agent mode never prompts for elevation: Chocolatey targets while unelevated fail with `elevation_required` and keep the token.

## Command line

```text
pergo                             Open the desktop app
pergo --tui                       Open the terminal updater
pergo --list                      Print available updates and exit
pergo --list-programs             Print installed programs and Store apps and exit
pergo --version                   Print the version and exit
pergo --help                      Show all options and exit
pergo --elevated-job <plan.json>  Internal helper for Chocolatey jobs
pergo agent <command>             Machine-readable JSON (schema pergo.agent.v1): updates,
                                  installed [query], search <query>, caches, junk,
                                  disk <path> [--top N], broken, autorun,
                                  cleaners <browsers|office|windows>, diagnose
pergo agent plan <kind> ...       Plan a mutation (caches|updates|installed|disk|cleaners);
                                  returns a single-use token, valid 15 minutes
pergo agent apply <token>         Apply a planned mutation (revalidates first)
pergo agent plans                 List pending plans
pergo agent mcp                   MCP server on stdio (pergo_<command> tools)
pergo --data-dir <folder> …       Use <folder> as the data folder for this run
                                  (see also the PERGO_DATA_DIR environment variable)
```

Agent mutations need `"agent_allow_mutations": true` in `pergo.config.json` (off by default). Plans are stored in `<data folder>/agent-plans.json` and are single-use.

## Install

Pergo has no installer. Download `pergo.exe` from [Releases](../../releases/latest), put it in any folder, and run it. Settings live in `%APPDATA%\pergo`; change the folder in Settings. The release exe is built for x64 Windows 10 and 11.

On first run the desktop app asks Windows for administrator rights, so updates need no more UAC prompts. You can decline; the app still works, and Chocolatey updates ask once per job. To stop the startup prompt, turn off **Run as administrator at startup** in Settings.

Pergo is not code-signed yet, so Windows may show a SmartScreen warning the first time you open it. You can verify the download (see below) or [build it from source](#building-from-source).

I only publish Pergo on [GitHub Releases](../../releases). No other download site is mine. If you get Pergo from another site, it may be changed or unsafe.

### Verify the download

Each GitHub Release includes `pergo.exe.sha256` next to `pergo.exe`. The file holds the SHA-256 hash of the exe. Download both files into the same folder.

In PowerShell, run:

```powershell
$expected = ((Get-Content .\pergo.exe.sha256) -split '\s+')[0]
$actual = (Get-FileHash .\pergo.exe -Algorithm SHA256).Hash
if ($actual -eq $expected) { 'OK' } else { 'MISMATCH' }
```

`Get-FileHash` prints uppercase letters and the checksum file uses lowercase letters. PowerShell compares them without case.

You can also check that GitHub Actions built the exe from this repository (public repositories only, with the GitHub CLI):

```bash
gh attestation verify pergo.exe --repo Double77x/pergo
```

Use the `pergo.exe.sha256` file from the same release as `pergo.exe`, because each release has a different hash.

A matching hash shows the exe matches the file list published with the release. The attestation shows the release was built by this repository's GitHub Actions workflow.

## FAQ

<details>
<summary><b>Does Pergo need administrator rights?</b></summary>

Only for work that needs it. The desktop app asks for administrator rights once at startup. If you accept, updates run without more UAC prompts. If you decline, it runs unelevated: normal updates still work, and Chocolatey updates start one hidden elevated copy of `pergo.exe` per job. Turn the startup prompt off in Settings.

</details>

<details>
<summary><b>What does Pergo change on my system?</b></summary>

Pergo installs no services. It keeps its files in one data folder, `%APPDATA%\pergo` by default, and writes one registry value when you pick a custom folder. For one run only, `--data-dir <folder>` (or the `PERGO_DATA_DIR` environment variable) overrides the saved folder without writing the registry value — handy for portable use and for isolated agent/CLI runs:

- `pergo.config.json`: your settings.
- `themes/`: imported theme files.
- `backups/`: registry keys saved before delete. Backups older than 5 days are removed by default; set 0 to keep them.
- `logs/`: saved session logs, when auto-save logs is on. Logs older than 5 days are removed by default; set 0 to keep them.
- `cache.json`, `release-cache.json`, `uninstalled.json`, and `icons/`: Installed cache, release info, uninstall history, and icons.
- `disk-cache/`: saved Disk usage scans that also power the Disk usage file search. Scans show at once and update in the background; press Refresh for a full scan. Clear cache removes them.
- `autorun-cache.json`: saved Autorun list. It shows at once, then Pergo checks for changes; Refresh scans everything again.
- `history.json`: finished operations with their outcome, items, and output log (last 1000 operations).
- `manager-health.json`: last success, failures, and maintenance results for each package manager.
- `retry-after-restart.json`: failed package actions waiting for a restart, with attempt counts (7-day expiry).
- `agent-plans.json`: pending agent plan/apply tokens (15-minute expiry, only created when agent mutations are enabled).
- `HKCU\Software\Pergo\DataDir`: the custom data folder path, when you set one in Settings > General.
- `%TEMP%\pergo-job-*`: short-lived folders for elevated Chocolatey jobs, removed when the job ends.
- Your managers' global config files (`~/.npmrc`, pnpm's global `config.yaml`, `~/.yarnrc.yml`, `~/.bunfig.toml`, `~/deno.json`, `%APPDATA%\uv\uv.toml`, `%APPDATA%\pip\pip.ini`): only when you press Apply or Remove in Settings > Sources > Supply chain, which writes or removes that manager's global minimum-release-age setting.

Leftover cleanup sends files and folders to the Recycle Bin and backs up registry keys before delete. Junk and cache cleaning removes the selected items after you confirm.

</details>

<details>
<summary><b>Why are some installed apps missing from the Installed list?</b></summary>

Installed scans each checked source and merges duplicates. Winget rows that only mirror EXE or MSI registry entries are dropped because the Registry programs source owns them. Non-Store MSIX helper packages are hidden. Windows system components stay hidden until you turn on **Show Windows system components** in Settings. Check the source boxes in the Installed sidebar to include a source.

</details>

<details>
<summary><b>How safe is leftover cleanup?</b></summary>

Leftover items start unselected. Nothing is deleted until you select items and confirm. Files and folders go to the Recycle Bin, registry keys are backed up before delete, and a failed backup stops the delete. Protected locations (Windows, WindowsApps, package caches, temp, and others) and data that belongs to another installed app are skipped. Shared package manager stores are never removed.

</details>

<details>
<summary><b>Where do my settings live?</b></summary>

Settings, imported themes, registry backups, saved Disk usage scans and Autorun lists, and the other cache files live in `%APPDATA%\pergo`. Use Settings > General to move the folder; Pergo moves the files with it.

</details>

<details>
<summary><b>Why do Disk usage and Autorun open faster on a later visit?</b></summary>

Pergo saves the last results in the data folder. When you return, the saved rows or treemap show at once while a background check looks for changes. Disk usage file search uses the same saved scan, so it is ready when you type. Without administrator rights, a Disk usage scan from the last 10 minutes can be shown as-is until you press Refresh. Very large scans are not saved. Press Refresh or Ctrl+R for a full scan, and Clear cache in Settings > General removes the saved lists and scans.

</details>

<details>
<summary><b>Does Pergo send any data?</b></summary>

Pergo has no accounts, ads, or telemetry. It goes online only through the package managers you enable, to look up package details from the npm registry, PyPI, pypistats.org, crates.io, NuGet, and the Chocolatey community feed, for runtime release dates from python.org, nodejs.org, and dist.rust-lang.org, and to check GitHub Releases for a newer Pergo.

</details>

<details>
<summary><b>Is there a terminal version?</b></summary>

Yes. `pergo --tui` opens a terminal package updater. `pergo --list` prints available updates and `pergo --list-programs` prints installed programs and Store apps as tab-separated text for scripts. `pergo agent <command>` prints structured JSON (schema `pergo.agent.v1`) for coding agents, with plan/apply mutations behind `"agent_allow_mutations": true`, and `pergo agent mcp` serves the same commands as MCP tools over stdio. The other tabs are in the desktop app.

</details>

<details>
<summary><b>Why does SmartScreen warn me on first run?</b></summary>

The release exe is not code-signed yet, so Windows has no reputation for it yet. SmartScreen may ask for confirmation the first time. You can check the hash and build attestation (see [Verify the download](#verify-the-download)), read the source, or build it yourself.

</details>

<details>
<summary><b>Does Pergo run on Linux or macOS?</b></summary>

No. Pergo is Windows only. It uses Windows APIs for the registry, MSI, services, icons, the Recycle Bin, and elevation.

</details>

## What Pergo won't do

- **Touch system folders or shared package stores.** Protected paths and shared manager roots are skipped.
- **Run without Windows.** It calls Win32 APIs directly.
- **Keep running after you close it.** There is no background service.
- **Collect telemetry, show ads, or ask for an account.** No tracking, no ads, no sign-in.

## Building from source

You need Windows 10 or 11, Rust stable via rustup (MSRV 1.100), and the Windows SDK (`rc.exe` embeds the app icon).

```bash
cargo build --workspace            # debug build
cargo build --release -p pergo     # release build -> target/release/pergo.exe
cargo run -p pergo -- --list       # quick smoke test
cargo nextest run --workspace      # tests (or: cargo test --workspace)
./scripts/quality-gates.sh         # quality gate
```

Other commands:

```bash
./scripts/code-quality.sh check    # fmt + clippy + build + tests + audit
./scripts/doctor.sh                # environment diagnostics
./scripts/bootstrap.sh             # first-time setup: hooks, optional tools, gate
./scripts/sweep-target.sh          # trim target/ to 6 GiB (drops old build data)
```

Build data stays in `target/` between runs so rebuilds stay fast. Run `./scripts/sweep-target.sh` (or `make sweep`; needs `cargo-sweep`: `cargo install --locked cargo-sweep`) to trim `target/` to 6 GiB by removing the oldest build files and to drop incremental caches not used in 14 days. `make clean` and `./scripts/code-quality.sh clean` do a full reset. `./scripts/doctor.sh` warns when `target/` passes 5 GB.

[CONTRIBUTING.md](CONTRIBUTING.md) has the conventions, [docs/architecture.md](docs/architecture.md) the code map and update flow, [docs/style.md](docs/style.md) the UI rules, and [AGENTS.md](AGENTS.md) the canonical rules for agents. The gate engine lives in `crates/xtask` and reads `config/xtask.json`. Checks whose tools are absent are skipped in the default tier; higher tiers fail closed.

## Repository layout

```text
crates/
  pergo/            binary crate: CLI dispatch, `--elevated-job` helper (pergo.exe)
  pergo-core/       managers, sources, cleanup (incl. Disk usage), system, agent CLI/MCP service
  pergo-gui/        GPUI desktop GUI, themes, shared widgets
  pergo-tui/        ratatui terminal UI
  xtask/            quality-gate and release automation
scripts/            development, quality, and release scripts
config/xtask.json   verification tiers and thresholds
docs/               architecture, UI style, ADRs
.agents/skills/     agent skills; index in .agents/SKILLS.md
.github/            CI, security workflow, Dependabot, README images, templates
AGENTS.md           canonical agent rules
```

## Releases

GitHub Actions builds and checks the portable exe on every `v*` tag and attaches `pergo.exe` and `pergo.exe.sha256` to the GitHub Release. On public repositories it also records a build provenance attestation. To publish a version:

1. Update `VERSION` and run `bash scripts/propagate-version.sh` to sync the workspace version in `Cargo.toml`.
2. Commit the change and tag it: `git tag -a vX.Y.Z -m "Release vX.Y.Z"`.
3. Push the tag: `git push origin vX.Y.Z`.

The **Release** workflow can also be run by hand; it publishes the current `VERSION` (or the tag you enter). After publishing, the workflow scans `pergo.exe` with VirusTotal and adds the report link to the release notes. Add a `VT_API_KEY` repository secret to turn this on; without it, the scan step is skipped with a warning.

## Acknowledgements

Pergo is built on [GPUI](https://github.com/zed-industries/zed/tree/main/crates/gpui), the UI framework of the Zed editor, through [gpui-kit](https://crates.io/crates/gpui-kit). The terminal UI uses [ratatui](https://ratatui.rs) and [crossterm](https://github.com/crossterm-rs/crossterm). Package source logos belong to their respective projects.

## The name

Pergo is a verb from classical Latin. *Pergo* (infinitive *pergere*) means "to go on", "to proceed", or "to press on". It joins *per-* ("through") and *rego* ("guide" or "direct"). In the first person it reads *pergo*: "I go on" or "I carry on". This encapsulates the spirit of the app. It moves software forward with updates, clears what is left behind, and helps you move forward.

## License

[MIT](LICENSE). Copyright © 2026 Dan (Double77x).
