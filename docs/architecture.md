# Pergo architecture

Pergo is a Windows workspace: a thin binary crate (`crates/pergo`, CLI
dispatch and embedded icon assets), three libraries — `crates/pergo-core`
(settings, managers, sources, cleanup, system, worker messages),
`crates/pergo-gui` (the GPUI desktop GUI and shared `ui/` widgets/themes),
and `crates/pergo-tui` (the ratatui TUI) — plus a developer tooling crate
(`crates/xtask`). UI style rules and the spacing scale live in
`docs/style.md`. Source files are grouped by domain; the tree below lists
them by domain across the crates (core: `base/`, `sources/`, `cleanup/`,
`system/`, `managers/`, `messages.rs`; GUI: `ui/`, `gui/`; TUI: `app.rs`,
`ui.rs`).

```text
crates/pergo/src/       bin crate: main.rs only (see the crate map above)
crates/pergo-core/src/  core library: base/, managers/, sources/, cleanup/, system/, messages.rs,
                      agent.rs (machine-readable `pergo agent` commands) with
                      agent/plan.rs (plan/apply mutations) and agent/mcp.rs (MCP stdio)
crates/pergo-gui/src/   GUI library: ui/, gui/
crates/pergo-tui/src/   TUI library: app.rs, ui.rs, lib.rs (run loop)
  main.rs        CLI flags (--tui, --list, --list-programs, --help, --version),
                 `agent <command>` JSON mode and `agent mcp` stdio server
                 (see Agent mode in AGENTS.md),
                 --elevated-job helper mode; the only file at the root
  base/
    config.rs         settings (`pergo.config.json` in the data folder)
    storage.rs        data folder (`%APPDATA%\pergo`, custom path in HKCU) and move
    model.rs          `Package`, `InstalledItem`, `Program`, `CleanupTarget`,
                      leftover, autorun, junk, cleaner, backup, Store, tool types
    package_options.rs per-package install options (`PackageOptions`) and validation
    util.rs           formatting, env expansion, command-line parsing, `split_args`
    cancel.rs         cooperative job cancel flag, active child pid, process-tree kill
    elevate.rs        administrator relaunch and UAC helper for Chocolatey jobs
    console.rs        attach the parent console for CLI output
  sources/
    inventory.rs      sixteen Installed sources, dedupe, registry matching, counts
    scan.rs           parallel update and installed scans (one thread per source)
    cache.rs          data folder cache (`cache.json`, release info, icons, disk and autorun snapshots)
    programs.rs       Registry uninstall entries and MSI/built-in uninstaller
    store.rs          Microsoft Store app listing and Remove-AppxPackage
    catalog.rs        Install tab search: winget/scoop/choco, npm registry, PyPI
    release.rs        release date/creation/download metadata lookups
    versions.rs       available version lists per source (winget, choco, registries)
    update.rs         GitHub Releases update check, self-update, and bundled changelog
  cleanup/
    leftover.rs       cleanup target scans and delete (Recycle Bin, registry backups)
    leftover_scan/    leftover matcher for uninstalled programs
      mod.rs          scan API, scan_targets batch runner, backend handles
      tokens.rs       token builder and word-boundary matcher
      guard.rs        installed-program guard and protected-path check
      scan.rs         registry, filesystem, and Store scan rules
      version.rs      version-scoped matching for multi-version programs
      tests.rs        fake-registry and filesystem scan tests
    leftover_data.rs  fixed rule tables: stop words, unsafe folders, skip lists,
                      registry locations
    junk.rs           junk file scan and clean (safe cache and dump paths)
    junk_targets.rs   fixed junk file location definitions
    purge.rs          parallel best-effort deletion shared by junk cleanup
                      and cleaners (rayon, cached DirEntry metadata, failures
                      collected per entry)
    junk_rules.rs     junk extension, exclude, and 24-hour last-access rules
                      with a bounded safe-root scanner
    cleaner.rs        browsers, Office, and Windows history cleaners
    free_space.rs     Zero Write and Trim (hard disk zero write, SSD Trim)
    unrecoverable.rs  overwrite and delete files permanently
    disk_usage/     Disk usage tab core: parallel folder scan (bulk
                      FileIdExtdDirectoryInfo listing, hardlink dedup)
                      driven by a rayon scope (work-stealing, one task
                      per directory), flat arena tree with leaf names
                      packed into one byte arena (no per-file `String`),
                      kind/reclaim classification and findings,
                      squarified treemap layout, recycle guards,
                      persistent snapshot cache, USN change tokens and patch,
                      and file-name search (mod.rs, scan.rs, winlist.rs,
                      tree.rs, classify.rs, layout.rs, guard.rs, mft.rs,
                      cache.rs, usn.rs, patch.rs, search.rs)
  system/
    registry.rs       registry read/write/delete helpers
    registry_paths.rs shared uninstall registry roots for program scans
    backup.rs         registry backup list, restore, delete
    logs.rs           auto-saved session logs and retention cleanup
    retention.rs      shared old-file cleanup for backups and logs
    autorun.rs        startup registry keys, Startup folder, services, and tasks
    autorun_cache.rs  persisted autorun snapshot and change stamps for smart reuse
    tools.rs          built-in Windows tools list, console runs, and shell launch
    hunter.rs         visible window list, process end, program matching
    dead_registry.rs  conservative orphaned uninstall registry scanner
    history.rs        operation history store (finished jobs, items with
                      from/to versions for rollback, logs)
    manager_health.rs saved per-manager listing health and maintenance results
    maintenance.rs    manager maintenance actions (winget sources, Scoop cleanup)
    reboot.rs         restart detection, retry-after-restart store (dedupe, 3 attempts, 7-day expiry)
  ui/
    theme.rs          runtime palette tokens, GPUI theme colors, shared widgets
    themes.rs         theme file parsing, import, VS Code theme discovery
    theme_data.rs     built-in theme palettes and VS Code default colour tables
    backdrop.rs       Mica/Acrylic/solid backdrop selection, DWM setup, fallbacks
    widgets.rs        shared small GPUI widgets (truncated text, labels, empty and loading states, check slot, app icon, cached source SVG icons)
    dialogs.rs        native Open/Save/folder dialogs (call off the UI thread)
    fonts.rs          system font listing
    icons.rs          icon extraction and PNG loading for Installed, Autorun, Caches, and Updates packages
  tui/
    app.rs            TUI state and worker messages (`AppMsg`, `ItemState`)
    ui.rs             TUI rendering (ratatui)
  gui/
    mod.rs            GUI shell: app state, tabs, modals, job kinds, window setup
    state/            app state and actions
      mod.rs          module declarations
      init.rs         startup config, inputs, subscriptions, poll loop
      messages.rs     worker message drain (`PergoApp::drain`)
      progress.rs     progress bars and time estimates
      queue.rs        action queue, resource locks and dispatcher, busy and log helpers
      installed.rs    installed scans, leftovers, icons, folder sizes
      jobs.rs         running job registry, job items, item lookups, start/stop helpers
      shell.rs        tabs, refresh, toggles, palette, clipboard, toast, log
      toolbar.rs      list filters, selection, toolbar search fields
    chrome/           window chrome
      mod.rs          body layout and active card switch
      topbar.rs       tab row, drag area, edge-to-edge caption buttons
      sidebar.rs      shared sidebar header/footer, Updates source sidebar
      log.rs          log card header, progress, actions, and lines
    table/            shared table engine
      mod.rs          TableScroll, scroll areas, grouped rows, table cells
      columns.rs      Column enum and metadata
      widths.rs       fitted width and resize math
      sort.rs         column comparators and index sorting
      header.rs       header row, resize handles, Columns button
    column_menu.rs    shared Columns popover: all columns in saved order,
                      visibility checkboxes, toggle-all, drag-to-reorder
    columns.rs        Updates table columns, widths, header, and row cells
    package_view/     Updates card, toolbar, groups, rows, job cells
      mod.rs          card shell and shared filtered/column data
      toolbar.rs      scan progress, selected count, update and view actions
      list.rs         empty states, source groups, group headers
      row.rs          row cells, context menu, job progress cell
    preview/          right-side details pane, with selection pagination and
                      auto-close when nothing is selected
      mod.rs          shared preview helpers, Info rows, pane width math
      panel.rs        pane shell, toggle, Info block, pagination footer
      package.rs      Updates package preview
      installed.rs    Installed item preview
      install.rs      Install result preview
      caches.rs       Caches row preview
      disk.rs         Disk usage tile preview
    history.rs        operation history view (finished jobs, items, log,
                      Roll back action)
    hidden.rs         hidden and skipped upgrades view
    installed/        Installed tab: source checkboxes, rows, uninstall and
                      leftover actions, row menu
      mod.rs          shared column text and source labels
      sidebar.rs      source checkboxes
      render.rs       toolbar, table card, rows, row menu
      rows.rs         filtering, grouping, selection
      actions.rs      uninstall, leftovers, open location, entry removal
    installed_columns.rs  Installed columns and cells
    leftovers.rs      leftover view shared by every source
    caches/           Caches tab: package cache rows and junk groups
      mod.rs          scan and clear jobs, confirmation targets
      rows.rs         row keys, sorting, filtering, selection state
      render.rs       sidebar, table card, rows, row menu
    disk_view/        Disk usage tab: treemap canvas, breadcrumb
                      navigation, location/legend/findings sidebar,
                      marking and recycle actions
      mod.rs          scan state, navigation history, marks, entry point
      render.rs       toolbar, breadcrumb, summary, marked footer
      sidebar.rs      Location, Legend, Worth a look, Marked, disk meter
      canvas.rs       squarified tile painting and hit-testing
      search.rs       background file search, query/sort cache, row actions
      search_render.rs search results table and row menu
      actions.rs      navigation, marking, folder pick, recycle job
    autorun_view/     Autorun tab: startup entries and services
      mod.rs          column sets, shared labels, tests
      rows.rs         column choice, filtering, grouping, selection, refresh
      sidebar.rs      filter sidebar
      render.rs       toolbar, table card, rows
      actions.rs      run, remove, service toggle, open folder
    tools_view/       Tools tab
      mod.rs          actions, scanning, cleaning, deletion handlers
      managers.rs     Managers page: health rows, checks, maintenance actions
      render.rs       sidebar, Windows tools, System Doctor page (PATH +
                      Broken sections)
      cleaners.rs     cleaner pages, Unrecoverable delete
      free_space_page.rs  Zero Write and Trim page, pass stepper, time estimate
    install/          Install tab search, sortable table, install confirmation
      mod.rs          search state, result chunks, details, install confirmation
      columns.rs      columns, widths, sorting, resize, column menu
      render.rs       sidebar, results card, and rows
    modals.rs         modal overlay, confirmations for every destructive action
    package_options.rs per-package options modal: fields per manager capability,
                      version picker, validation, save/reset to Config.package_options
    settings/         Settings modal (General / Sources / Appearance /
                      Updates / Uninstalled / Help)
      mod.rs          page navigation, shared rows and page switch
      theme.rs        colour scheme, backdrop, theme apply/import/delete
      general.rs      General/Sources pages, cache settings row, parallel operations stepper
      appearance.rs   colour scheme, theme picker grid, glass, font
      updates.rs      update check, Update now, changelog panel
      help.rs         fixed help topics and search filter
    font_picker.rs    font picker accordion for the Appearance page
    backups_modal.rs  backup list modal
    hunter_modal.rs   Hunter mode window picker
    policy.rs         age policy checks
    retry.rs          retry-after-restart prompt, History banner, retry-all actions
    queue_modal.rs    action queue popover from the logo (running, waiting, scanning, pause, reorder, cancel)
    scan.rs           background update and installed scan workers
    workers/          background workers
      mod.rs          re-exports for the worker API
      jobs.rs         package update, install, and uninstall jobs
      caches.rs       cache clearing and junk cleanup
      scans.rs        leftover, junk, broken-entry, autorun, cache, theme scans
      icons.rs        icon extraction and installed size fill
      tools.rs        cleaner, free-space, unrecoverable delete, tool, and shell launch jobs
  managers/
    mod.rs            `PackageManager` trait, cache metadata, streaming runner, progress parser,
                      listing exit-code checks (`listing_output`), CLI value validation,
                      and source-aware streaming
    winget.rs         WinGet commands, localized listing parser, exit-code and retry handling;
                      filters Installed rows with `is_winget_owned` so winget keeps only
                      portable, MSIX, and WinGet rows
    winget_state.rs   persistent `winget-upgrades.json` memory: restore `Unknown` versions,
                      one-scan hide after success, stuck-loop and refused-target hiding
    scoop.rs choco.rs npm.rs pnpm.rs yarn.rs bun.rs pip.rs pipx.rs uv.rs uvtool.rs
    dotnet.rs cargo.rs vscode.rs (VS Code extensions: `code` CLI listing plus
    the Marketplace gallery query for latest versions/search)
                      per-manager listings, parsers, version filtering, and install/upgrade
                      arguments; failures return manager errors instead of empty lists
    cargo_cache.rs    `cargo` cache row: `registry\cache` and
                      `registry\src` are deleted directly because cargo has
                      no cache clean command
crates/pergo/assets/    app.rc, icon.ico, icon.svg (embedded by the bin crate's build.rs)
crates/pergo-gui/assets/ icon.png, sources/*.svg (source icons from include_bytes!)
```

## Update flow

1. `main.rs` selects GUI (default), TUI (`--tui`), or list (`--list`,
   `--list-programs`), or prints `--help` / `--version`. The GUI also accepts
   `--elevated-job <plan.json>` for the hidden Chocolatey helper.
2. The GUI or TUI scans through each enabled manager in `managers/`. Update
   scans check availability and run one thread per manager (`scan.rs`), so each
   manager's rows arrive as soon as it finishes. WinGet scans include unknown
   versions and apply `managers/winget_state.rs` to restore `Unknown` rows,
   suppress just-installed targets once, hide refused targets, and hide stuck
   targets that failed to advance after repeated successful upgrades. Release
   metadata lookups run on up to 8 worker threads and start as each manager
   returns rows. Scan and update work run on background threads and send
   `AppMsg` values to the UI thread.
3. An update job groups selected packages by manager. Each package reports
   `UpdateItem` messages (`Pending`, `Running(Option<f32>)`, `Done`, `Failed`).
   `managers::parse_progress` turns pip byte fractions and percent lines into
   per-package progress. When a manager reports no fraction (a long silent
   step with no output), the GUI estimates it from elapsed time
   against recent durations for that operation (`Config.task_durations`,
   EMA-smoothed and persisted; see `util::estimated_fraction`),    falling back to a monotonic indeterminate creep with no history. The channel poll loop also
   notifies at ~8 Hz while a job or scan runs so those bars keep moving.
   While a job runs, action buttons flip to queue variants ("Queue
   update", "Queue clear", ...) instead of disabling: `queue_or_run`
   captures the payload and appends a `QueuedAction` per item (bulk actions
   expand via `QueuedAction::expand`, so a multi-select queued in one go
   looks like queueing each item independently), and logs it. Every
   mutating view action (Updates, Installed, Install, Caches, Leftovers,
   Tools cleaners/free-space/unrecoverable/broken entries, Autorun, and
   Runtimes install/uninstall/set-default) goes through this queue on a
   worker thread; shell-open launches stay immediate. Rows queued
   from Updates, Installed, Install, Caches, Runtimes, and Broken entries show a
   small badge with their 1-based queue position next to the row icon
   (`widgets::queue_badge_slot`, positions from `queue_position_*` in
   `state/queue.rs`) until they dispatch and the job cell takes over, and
   their selection clears as they enter the queue
   (`deselect_queued_targets`). When the
   current job finishes, `drain` dispatches the next queued action through
   the same start paths. Each started job gets an id from `begin_running_job`
   and registers a `RunningJob` (`kind`, `label`, `items`, `progress`,
   `resources`); worker messages include that `job_id`, and `UpdateFinished`
   removes only that job. `Config.max_parallel_operations` (1 to 8, default 1)
   caps how many jobs run at once. The dispatcher picks the first queued action
   whose `ResourceSet` does not conflict with a running job's locks: package
   actions lock their package and manager, cache clear and runtime actions
   lock the manager or tool, disk jobs lock `disk`, autorun and broken-entry
   jobs lock `registry`, and Windows tools lock both. With `1` this picks the
   head of the queue exactly as before. The app logo is a popover trigger
   (`queue_modal.rs`): its badge counts running jobs, waiting actions, and
   running Disk usage scans; the flyout lists Running jobs with elapsed time,
   Waiting actions with reorder and cancel, and Scanning roots with per-scan
   stop, plus pause/resume. Stop cancels all running jobs. The queue is
   in-memory only. Failed package jobs that need a restart are saved in
   `retry-after-restart.json` (`system/reboot.rs`); after the next boot the
   History tab banner and startup prompt queue them again through the normal
   action paths (`retry.rs`). Winget install/upgrade/uninstall attempts that fail
   with the administrator-context refusal (user-scope packages while
   Pergo runs elevated, exit `0x8A150011`) retry once unelevated with a
   duplicated Explorer token, spawned via `CreateProcessWithTokenW`
   (`managers::run_streaming_unelevated`): `CreateProcessAsUserW` fails
   with `ERROR_PRIVILEGE_NOT_HELD` from an elevated caller even though
   the token already has `SeImpersonatePrivilege` enabled, while
   `WithTokenW` works. When a winget upgrade fails because the new
   version uses a different install method, the queue pauses for a
   Reinstall/Skip prompt. Skip hides the package from updates.
   Reinstall uninstalls then installs, falling back to the program's
   own ARP uninstaller when winget cannot uninstall (Microsoft Edge),
   and to installing over the existing version when removal is blocked
   entirely (sticky Edge, exit 93 from both uninstallers); if that
   also fails, the package is auto-hidden from updates (restorable
   from the Hidden view). Package jobs snapshot the autorun set before
   and after (`autorun::scan_light` + `diff_snapshots`) and log what the
   installers changed. History items carry from/to versions, so an
   expanded History record offers Roll back: succeeded update items
   reinstall their previous version with a transient pin (through the
   elevated helper plan when needed; dotnet rolls back via reinstall),
   install records uninstall again, and the worker verifies each result
   by re-reading the manager's installed list.
4. The GUI asks for administrator rights once at startup with
   `elevate::relaunch_elevated()` when `run_as_admin` is on. That process
   restarts itself elevated and exits; updates in the elevated GUI need no more
   UAC prompts. If the user declines, the GUI runs unelevated. Chocolatey
   packages then need administrator rights: if `elevate::is_elevated()` is
   false, `elevate::run_batch` writes a job plan to a private temp folder and
   launches `pergo.exe --elevated-job <plan.json>` with
   `ShellExecuteExW("runas")`. The helper runs all choco packages, writes
   `log.txt` and `done.json`, and exits. The caller streams the log and deletes
   the job folder.
5. The Install tab searches the enabled managers, one thread per manager.
   winget, scoop and choco use their command line; npm, pnpm, yarn and bun
   use the npm registry search API; pip, uv, pipx and uv tool use the PyPI
   JSON API (exact package name); dotnet uses the NuGet search API and
   cargo the crates.io API. All managers implement the one
   `managers::PackageManager` trait (list upgrades/installed, upgrade,
   uninstall, install, clear cache) and pin exact versions on install and
   upgrade (`name@version`, `name==version`, or `--version`), never ranges.
   Each manager sends `AppMsg::InstallSearchChunk` as it finishes, and
   `AppMsg::InstallSearchDone` arrives when all managers finish or the 30 s
   limit passes. Each search has a `search_id`; messages from older searches
   are ignored, so a new search can start at any time. The table shows release
   date, creation date, downloads and website. Search results then enrich in
   the background through the same cached queue as Updates
   (`release::spawn_lookup`, merged in `on_release_info`), so downloads and
   dates fill in per row as answers arrive, and selecting a row still loads
   any missing details on demand (`release::lookup`). Sources differ in what
   exists to load: npm/pnpm creation date comes from the registry
   packument's `time` map, PyPI creation date and pypistats.org monthly
   downloads from the PyPI APIs, Chocolatey's download total and published
   date from `choco info` plus the community feed's first-version date, and
   Scoop's updated/creation dates from `scoop info` and the bucket's local
   git history (Scoop publishes no download counts, so that column stays
   empty for Scoop); Cargo and NuGet dates and download totals come from
   the crates.io and NuGet registration APIs. Settings > Sources also has
   a Supply chain section (`sources::supply_chain`) with one row per
   manager that supports a global cooldown (npm, pnpm, Yarn, Bun, Deno,
   uv, pip): each row shows the detected version, whether the setting is
   active, and its own days input (stepper plus text box, seeded from the
   global minimum release age), and Apply/Remove write that row's days
   into the manager's own global config, in its own units (npm
   `min-release-age` days, pnpm `minimumReleaseAge` minutes, Yarn
   `npmMinimalAgeGate` minutes, Bun `minimumReleaseAge` seconds in
   `[install]`, Deno `minimumDependencyAge`, uv `exclude-newer`, pip
   `uploaded-prior-to`). After an Apply/Remove only that row re-probes
   (`supply_chain::probe_one`): it shows the shared spinner with
   "Checking…" inside its fixed-height row while the rest of the list
   keeps its probed state, instead of the whole list reloading. The
   Runtimes tab (`sources::runtimes`) manages
   installed versions under rustup, the Python Install Manager, uv
   python, pyenv-win, fnm, and nvm-windows: detection shows only
   managers present on the machine, installable versions are prefiltered
   to the machine architecture and grouped into sections
   (Suggested/LTS/Stable/Pre-release for Node, per-series for Python,
   channels for rustup), and install/uninstall/set-default run through
   the queue and the same streaming job path as other views (a second
   action queues behind a running one instead of being locked out).
   The Runtimes sidebar's Install managers modal installs missing
   PyManager/fnm/uv/nvm-windows through winget via the install queue;
   Rustup is the exception: installing or upgrading `Rustlang.Rustup`
   downloads `rustup-init.exe` from static.rust-lang.org (honoring a
   pinned winget version) and runs it hidden with `-y` through the
   streaming path, because winget launches that console installer
   without `CREATE_NO_WINDOW`, opening its own terminal window where
   it waits at its prompt and its output never reaches the log.
   Detection falls back to well-known install
   locations (`~/.cargo/bin`, WinGet's package/link dirs, the Python
   launcher dirs) so a just-installed manager appears in the same
   session without a restart. Installing shows a confirmation modal, then
   runs an install job (with the Chocolatey elevated helper when needed).
   Typing schedules a search after a 400 ms pause (`debounce_id`). The
   search box sits in the Install card header with the shared toolbar
   search-field style (`ui::widgets::search_field`), and its Search submit
   is a pill button (`ui::widgets::search_pill_button`) inside the box at
   the right end, collapsing to an icon when the toolbar is compact and
   running the search immediately, bypassing the debounce. The same pill
   ends every other search box (list filters, modals, settings), where it
   focuses the input because filtering is already live.
6. Every table follows the shared standard in `gui/table/`: clickable
   headers cycle the sort order, column edges drag to resize with full header
   height dividers, and a Columns popover lists every column of the view
   (`gui/column_menu.rs`) in saved order with visibility checkboxes, a
   toggle-all row and drag-to-reorder rows. The insertion line follows the row
   under the pointer (each row's drag-move handler checks its bounds, because
   GPUI sends drag moves to every listener). Widths, order and visibility
   are namespaced per view (`updates.<col>`, `installed.<col>`, `install.<col>`,
   `autorun.<col>`, `services.<col>`, `caches.<col>`, `leftovers.<col>`);
   `Config.column_order` and `Config.hidden_columns` persist order and hidden
   columns, while optional extra columns stay in `Config.extra_columns` for
   compatibility with existing configs.
   Updates keeps `gui/columns.rs` for its row cells, Install keeps its own
   column enum, and both reuse the shared width fitting, card width helpers,
   and row primitives. A drag resizes one column up to 900 px and the table
   scrolls sideways; saved widths are used as they are. Table bodies use
   `TableScroll` from `gui/table/`. Every row uses `table_row` and
   `table_cells`, and views compute columns and widths once per render. Long
   flat tables (Installed, Autorun, Leftovers, Caches, Install) use
   `virtual_table_body` with `v_virtual_list` and `table_virtual_scroll_area`,
   so only the visible rows are built, in `H_ROW + ROW_GAP` slots. Small
   tables use `table_scroll_area`. The horizontal viewport uses
   `restrict_scroll_to_axis`, so the wheel at the bottom of a list does not
   scroll sideways. Horizontal scrollbar overlays attach to the non-scrolling
   outer frame, so the thumb does not move with the table body. A vertical
   scrollbar is pinned to the card's right edge. Rows and cards use one 4 px
   gap (`ROW_GAP`, `CARD_GAP`); source sidebars and Source columns show
   `widgets::source_icon` logos. Updates rows and the package preview show app
   icons from the shared icon cache (`icons::package_request` probes Winget,
   Scoop, Chocolatey, npm, and pnpm package folders and can fetch a package
   website icon) with a generic fallback when none is found. The Updates
   context menu Open location uses `icons::package_location`. Every sidebar
   can collapse to an icon rail
   (`SIDEBAR_RAIL_W`): the header toggle at the sidebar's top right (expand
   at the rail's top) animates the card width through `motion::presence`,
   rows swap to icon-only `widgets::rail_row` buttons with label-and-count
   tooltips past the animation midpoint, and `Config.sidebar_collapsed`
   persists the choice across restarts.
   Every filter box uses the same `H_CTL_SM` height as the toolbar buttons and
   fills the free header space between the title and the right-hand actions,
   with a 120 px minimum width. The Installed sources pane has Select all /
   Clear all. Toolbars check the list card width (`toolbar_compact`): when
   space is short, gaps tighten to `GAP_SM`, the filter shrinks to 64 px, and button labels collapse to
   icon-only buttons with a shared `Tooltip` (`widgets::adaptive_button`).
7. Updates, Installed, Caches, Install and Disk usage show a `preview/` details card to
   right of the table when `Config.show_preview` is on, at least one row is
   selected, and the list keeps at least 440 px. It closes when no row is
   selected and opens again when a row is selected while the toggle is on.
   Single selection shows the selected row; multiple selection shows the
   current item's details with a previous/next pager at the bottom of the pane
   (`N of M selected`) and a top divider above it.
   The card holds an app icon or source tile, name, primary actions beside a
   bordered `widgets::toolbar_group` badge for icon actions (wrapping on
   narrow panes), Info rows and a wrapped description. The toolbar Details
   button toggles it and saves the setting. It sits at the far right of the
   toolbar, last in the utility group next to the pane it opens. Toolbar
   actions use `widgets::adaptive_button`; view utilities (Group, Columns,
   Details) share `widgets::toolbar_group` with 1 px dividers. Header
   action buttons sit in their own `toolbar_group` badge as `Joined*`
   segments (kind fills retained, zero gap). Select-all
   is the table header checkbox only, never a toolbar button.
   The log card at the bottom starts closed as a header with the latest line;
   clicking the header toggles `log_expanded`, and a new job opens it.
   Copy, Save, Clear and Stop share the toolbar style on the right. Clear
   wipes the visible lines and the session buffer (`clear_log`); lines
   already written to an auto-save file stay there. The log follows its
   newest line by default (`log_follow`): scrolling up pauses it (wheel-up
   immediately in the pane, scrollbar drags via the drain-time
   `sync_log_follow`), a floating Latest pill at the bottom right resumes
   it, and scrolling back to the bottom resumes it too; follow never
   resumes on its own while the user is above the bottom. Streamed
   lines keep only their final carriage-return segment
   (`managers::forward_line`), with the CRLF terminator stripped first
   so tools that write CRLF endings (cmd.exe) do not lose whole lines.
   Stop calls
   `base::cancel::stop()` to set the cancel flag and kill the active child
   process tree; workers check the flag between items, `run_streaming`
   returns `stopped`, and the finished handler resets the job state with the
   stopped status and log line. `managers::run_streaming` always uses null
   stdin and managers pass `-y` where the command can prompt (for example
   `pnpm cache delete -y`), so prompts cannot block a job.
   The npm cache row measures only `<npm cache>\_cacache` (what `npm cache
   clean --force` removes); the separate `npx` row measures and deletes the
   `_npx`, `_prebuilds`, and `_logs` folders beside it directly through
   `managers/npx_cache.rs`, following the `npm` source checkbox. The pnpm
   cache row measures and clears the pnpm metadata cache
   (`pnpm cache path` / `pnpm cache delete -y`), not the shared package store.
   Counts in tables, status lines, logs, modals and pagers go through
   `util::format_count` so large values show comma thousands separators.

## Installed flow

1. The Installed tab lists sixteen sources: the fourteen managers (`winget`,
   `scoop`, `choco`, `npm`, `pnpm`, `yarn`, `bun`, `pip`, `uv`, `pipx`,
   `uvtool`, `dotnet`, `cargo`, `vscode`), plus `programs` (Registry uninstall entries)
   and `ms_store` (Microsoft Store apps). `inventory::SOURCES` is the canonical
   order and `inventory::scan_source` scans one source.
   Source scanners own the classification rules:
   - `managers/winget.rs::is_winget_owned` keeps only `Origin Source: winget`
     rows that are portable, have an MSIX local identifier, use
     `Microsoft.Winget.Source_`, or live under `WinGet\Packages`. Winget also
     lists ARP-backed EXE/MSI entries, and an entry upgraded once can get the
     winget origin source; those rows are dropped so the Registry programs
     source owns them.
   - `sources/store.rs` skips MSIX packages with `SignatureKind` Developer,
     Enterprise, or None. Win32 installers register sparse packages with
     those signatures for shell integration; they already show as EXE/registry
     rows. `NonRemovable` and `System` packages stay flagged as system
     components.
   - `sources/programs.rs::resolve_install_location` uses ARP
     `InstallLocation` first, then an existing executable from `DisplayIcon`
     (after removing `,N` icon indexes), then the existing uninstaller
     folder, then a matching `App Paths` entry, then PowerShell 7's
     `PowerShellCore\InstalledVersions` folder. Opening a folder with no
     recorded location also checks matching executables on `PATH`. It rejects
     relative and UNC paths and system or installer folders (`Windows`,
     `Windows\Installer`, InstallShield, `Package Cache`, `Temp`, Common Files,
     `WindowsApps`). Opening an Updates location matches the Installed row
     across sources by source/id, id, or name, and Updates rows reuse that
     matched row's icon when manager package folders do not provide one.
2. Source checkboxes live in the Installed sidebar and Settings. Every source
   is scanned in parallel (`scan::spawn_installed_scan`, one thread per
   source) and rows include system components; the checkboxes and the system
   option filter the cached list without a new scan. Manual Refresh and
   changes that alter installed rows rescan. Each source sends
   `AppMsg::InstalledSource` when it finishes;
   rows are deduped with `inventory::dedupe` and selection is kept across
   refreshes. Dedupe groups manager, Store, and registry rows: a manager row
   absorbs the first unused matching registry row (`matches_registry`), then
   the first unused matching Store row by package family (`matches_store`);
   unmatched Store rows share one row per package family; unmatched registry
   rows stay. `inventory::duplicate_groups` over the raw rows feeds the
   sidebar Duplicates filter: absorbed manager+registry/Store pairs plus
   cross-manager copies (same id with compatible versions, or same name at
   the same install location). Each manager's `list_installed_details` fills what it can
   for Installed details: installer and uninstall command for all managers,
   plus package-folder metadata (location, install date, publisher,
   website, comment, scope and arch) from `managers/metadata.rs` for pip and
   uv (dist-info), npm and pnpm (package.json), Scoop (manifest.json), and
   Chocolatey (local nuspec). Sizes are not walked during the scan: rows
   with an unknown size are filled asynchronously afterwards
   (`workers::spawn_size_fill`), triggered when the Installed tab renders
   with the Size column or details pane in play, and saved back to
   `cache::save` once the fill drains.
3. `InstalledScanDone` finishes the scan, saves `cache::save`, and triggers
   icon extraction once (`icons::item_request`). Requested icon keys are
   tracked in `icons_requested`, so a refresh does not start duplicate icon
   threads for rows that already have an icon. The Installed table renders
   only the visible rows through `v_virtual_list`; scrolling calls the row
   builder for the visible range instead of rebuilding every row.
4. Uninstall routes by source in `workers::spawn_uninstall_installed`:
   managers call `PackageManager::uninstall` (with `elevate::run_batch` for
   Chocolatey when unelevated), `programs` runs the effective uninstaller or
   MSI uninstall, and `ms_store` calls `store::uninstall`
   (`Remove-AppxPackage`). Mixed batches report per-item progress and share
   the log. Rows from the JS global family (`npm`, `pnpm`, `yarn`, `bun`) also
   offer Move to <manager> in the row menu and preview. `managers::move_package`
   installs the same id at the installed version with the target first, then
   removes the source copy and scans for leftovers, dropping matches under the
   target's own install paths; manager ids themselves are refused
   (`managers::swap_targets`, `is_swap_self_id`). Moves use the shared queue
   and a confirmation modal when `Config.confirm_before_uninstall` is on.
   MSI-backed rows also offer Repair (`programs::repair_program`:
   `msiexec.exe /f {product}` through the queue with package + registry
   locks; 3010/1641 count as success with a restart note and 1618 waits out
   the running installer transaction, then retries once). Winget has no
   repair verb; winget rows repair through their absorbed registry entry
   when one exists. Bundle export/import lives in `gui/bundle.rs` over
   `base::bundle` (Settings > General > Bundles, plus an Installed sidebar
   export action): import persists each entry's options first, then queues
   one `InstallBundle` job with the missing packages at their pinned
   versions.
5. Before an uninstall starts, one `CleanupTarget` per row is captured with
   `leftover::target_for`. After the uninstall succeeds, `leftover::scan_targets`
   scans registry keys, values, source path roots (with source-specific rules),
   and general token matches. The GUI opens the Leftovers view for the
   succeeded targets and refreshes the Installed scan. Leftover items start
   unselected; files go to the Recycle Bin and registry keys are backed up
   first (`leftover::delete_item`). The same cleanup runs for an uninstall
   started from the Updates row menu.
6. The Leftovers view replaces the Installed table while open. Its sidebar
   lists the target names with app icons; Back returns to the Installed table
   with the same source checks, filter, sort, and selection.

## Leftover analysis

`cleanup/leftover.rs` captures a `CleanupTarget` for the row before uninstall
(`leftover::target_for`) and scans after uninstall (`leftover::scan_targets`).
`cleanup/leftover_scan/` holds the leftover matcher:

- `Tokens` builds phrases and words from the display name and publisher. It
drops tokens shorter than four characters and common stop words.
- Matching is case-insensitive substring matching, with a word-start check
where enabled. Known registry and filesystem locations are scanned.
- Protected and unsafe locations (`UNSAFE_FOLDER_PARTS`, Windows, temp,
WindowsApps, Package Cache, WinSxS, and others) are skipped.
`is_protected_location` combines `leftover::is_protected_path` with that list.
- `Guard` loads the other installed programs from the registry. It blocks keys
under another program's uninstall key, names, overlapping install folders, and
shortcut or value text that mentions another installed program. This keeps
shared vendor folders and other apps' data out of the results.
- `VersionScope` activates when the display name carries an explicit dotted
version, for example `Python 3.12.10`. Matches that carry a different version
(`Python313`, `Python 3.13`, `PythonCore\3.13`, `cpython-3.14.11`) are
rejected. Shared containers such as `Programs\Python`, `PythonCore`, and
`uv\python` are never selected as a whole; only target-version children are
flagged. Shared unversioned items (`Python.File`, `App Paths\python.exe`,
`python3.exe`) are held back and dropped when another version is installed or
found. Unversioned display names keep the plain token rules.
- Tests use `Scan::with_parts` with a `RegistryAccess` fake and a temporary
filesystem root, so the full scan runs without touching the real registry or
disk.

## Caches, Autorun, and Tools

- The Caches tab has two sidebar sections: Package caches (All caches and each
  enabled manager with a cache command from `managers::cache_info`, plus the
  `cargo` and `npx` rows; `npx` follows the npm checkbox) and Junk files
  (All junk and each category with its size). A package cache row shows only when the size scan finds files in its
  cache folders, so missing managers and empty caches leave no zero rows,
  matching the empty junk groups the junk scan drops. The `cargo` row measures `registry\cache` (downloaded
  crates) and `registry\src` (unpacked crate sources) under `CARGO_HOME` or
  `%USERPROFILE%\.cargo`; the `registry\index` folder stays. Cargo has no cache
  clean command, so `managers::clear_cache` deletes those two folders directly
  through `managers/cargo_cache.rs`. Rows share selection; one `Clear selected`
  confirmation runs manager cache clears and junk cleaning in one job
  (`workers::spawn_clean_gui`), writes the shared log, and refreshes sizes. Each row has a right-click menu
  and a details pane with a Clear button and copy actions. The cache menu and
  preview open the clicked row's own location: manager rows resolve their cache
  folders through `managers::cache_usage` (sent with `AppMsg::CacheStat`), junk
  rows use the group paths. Copy path lists all resolved folders; manager rows
  prefer an existing folder for Open location. There is no data-folder entry in
  row menus; that stays in Settings > General. Opening the tab starts a background junk scan while cache rows show
  at once; the scan is read-only, so it also runs while a queued job is
  running. The Recycle bin row gets its size and item count from
  `SHQueryRecycleBinW` (`util::recycle_bin_stats`). Junk rows show real icons:
  browser executables for browser caches, Windows tool or folder icons for
  system caches, and the shell Recycle Bin icon; unknown groups and loose junk
  files keep the broom fallback.
  Junk targets come from fixed safe locations in `cleanup/junk.rs`: user and
  Windows temp, the profile `.cache` folder (`%USERPROFILE%\.cache`, its own
  Profile cache category), developer caches with no package-manager row
  (Go build, Gradle, Maven repository, NuGet global packages, Playwright,
  Cypress, Poetry, JetBrains product caches, and VS Code/Cursor/Windsurf/
  VSCodium/Discord Electron caches under the Developer caches category),
  Windows Update cache, Windows setup temp files (`$WINDOWS.~BT`,
  `$WINDOWS.~WS`, `$WinREAgent`, `$SysReset`, `$GetCurrent`, `ESD`, and
  `Windows10Upgrade` beside the Windows folder), previous Windows installation
  (`Windows.old`, opt-in and left unselected because it is the rollback copy),
  Prefetch, known system dump folders plus
  `MEMORY.DMP`, browser caches (including `History Provider Cache`,
  Service Worker `ScriptCache`, shader caches, and Feeds cache), WER reports
  and temp, Explorer thumbnail/icon caches, IE DOM store, and Recycle Bin.
  Junk and cleaner deletion use `cleanup/purge.rs`: one rayon batch across all
  roots, entry metadata from the directory listing, and per-entry failures so
  one locked file does not stop the rest. Setup and `Windows.old` folders often
  need administrator rights.
  A final "Loose junk files" group comes from `cleanup/junk_rules.rs`: its
  16 extension patterns, exclude patterns (including the hard-coded `*./` and
  `*../`), and 24-hour last-access rule applied under `%LOCALAPPDATA%`,
  `%APPDATA%`, `%LOCALAPPDATA%\..\LocalLow`, and `%PROGRAMDATA%`. Already
  covered cache/temp roots are skipped, reparse points are never followed, and
  the walk stops at `MAX_DEPTH = 3` folder levels so the scan stays fast. The
  drive-wide search and drive-root `file*.chk` scan are intentionally not
  used. Rule research notes live in `docs/plans/todo.md`.
- Autorun's GUI tab loads `<data folder>/autorun-cache.json` first, sends the
  cached rows at once, then runs `autorun::scan_snapshot` to refresh Runs,
  RunOnce, and Startup folder rows directly while reusing unchanged services
  and scheduled tasks (matched by service registry key last-write time and
  task XML fingerprint). Reused rows get fresh live status; changed, new, and
  removed entries are rebuilt. The scan rewrites the cache. Explicit Refresh
  runs a full scan; the agent command still uses `autorun::scan`. The
  table switches to the services
  column set and `services.*` keys when the Services filter is active, and
  to the tasks column set and `tasks.*` keys for Scheduled tasks. Tasks are
  enumerated read-only through COM (`ITaskService`, including hidden tasks;
  mutations go through `schtasks.exe`, removals back up the task XML first,
  and `\Microsoft\...` tasks cannot be removed).
- Tools > Managers shows one row per enabled manager: saved health
  (`system/manager_health.rs`: status badge, last success, last failure,
  duration and package count tooltip), Check and Check all (`--version`
  re-probe), Refresh (reload health), and maintenance actions
  (`system/maintenance.rs`: winget source update/reset, Scoop cleanup, and
  `clear-cache:<manager>` for managers with a cache command). Destructive
  actions ask for confirmation; admin actions are blocked with a tooltip
  when Pergo runs unelevated. Maintenance commands run hidden with a
  15-minute cap, stream to the log, and are saved to History and
  `manager-health.json`. Scan and listing failures update health through
  `sources/scan.rs`. Listing commands run through `managers::listing_output`
  with a 180 s timeout (300 s for winget) and documented allowed exit codes
  (npm outdated exit 1, Chocolatey enhanced exit 2, Scoop exit 1 with no apps
  installed); other nonzero exits become manager errors, not empty update
  lists. Package ids and versions are checked with `safe_cli_value` before
  they become command arguments.
- Per-package options (`base/package_options.rs`) are saved in
  `Config.package_options` and edited from the Install confirmation or preview,
  the Updates row menu or preview, and the Installed preview (uninstall
  arguments only). The modal hides fields a manager does not support. Managers
  implement `capabilities()` and `*_with` methods that add the supported
  options as separate command arguments (never one shell string): winget
  supports all fields; choco version and arguments; scoop arguments only; the
  JS and pip-family managers version and arguments; dotnet version,
  architecture (`--arch`), and arguments; cargo location (`--root`) and
  arguments. Workers load the saved
  options once per job, the elevated helper reads the same config, and agent
  `apply` uses the same lookup. Custom arguments are split with
  `util::split_args`, and cmd-shim managers reject shell metacharacters.
  `sources/versions.rs::list_versions` fills the version picker on a worker
  thread (`AppMsg::PackageVersions`).
- Tools hosts Windows tools (`tools::TOOLS`), Browsers/Office/Windows cleaners
  (`cleaner.rs`, whose folder deletion uses the shared parallel `purge.rs`),
  Zero Write and Trim (`free_space.rs`), Unrecoverable delete
  (`unrecoverable.rs`), and the System Doctor (one page, two sections:
  PATH entries from `system/path_doctor.rs` — system+user PATH audit for
  missing, duplicate, empty, and shadowed entries; removal backs up the
  Environment key, preserves `REG_EXPAND_SZ`, and broadcasts the environment
  change — and Broken entries from `system/dead_registry.rs`).
  Broken entries removal uses the shared queue (`queue_busy` counts running work such
  as an install search), rows show queue badges, and a row menu opens no data
  folder. Hunter
  mode and Backups are shared modals opened from the Installed sidebar and
  Help. The Windows tools page has a search box over names, details, targets,
  and parameters. Network Diagnostics (`cmd.exe /C ping ... & ipconfig /all`),
  Network Information (`ipconfig.exe /all`), TCP/IP Netstat (`netstat.exe -an`),
  Check Disk (`chkdsk.exe {system_drive} /scan`), System File Checker
  (`sfc.exe /scannow`), and DISM health, repair, and component cleanup commands
  run hidden through `managers::run_streaming`; their output goes to the log and
  Stop kills the child tree. Repair tools need administrator rights before they
  start. GUI tools and Command Prompt open with `ShellExecuteW` on a background
  thread (`workers::spawn_launch_tool`), so the shell call cannot pump Windows
  messages into the GPUI window handler. Open Services uses the same path.
- Zero Write and Trim lists fixed local disks and removable drives, including
  USB sticks and external drives, with `GetLogicalDrives`, `GetDriveTypeW`,
  and `GetDiskFreeSpaceExW`. Network, CD, and RAM drives are skipped. It opens
  each volume with `CreateFileW` and queries `IOCTL_STORAGE_QUERY_PROPERTY` for
  the seek penalty (`StorageDeviceSeekPenaltyProperty`) and Trim support
  (`StorageDeviceTrimProperty`), and checks the file system name with
  `GetVolumeInformationW`. Hard disks (`IncursSeekPenalty`) get Zero write with
  1 to 3 passes (default 1). SSDs and flash drives with Trim enabled on NTFS or
  ReFS get Trim. Flash drives without Trim support and unknown drive types
  cannot be selected, and SSDs never get zero-written.
- Zero write opens one temporary file per hard disk in 1 MB zero chunks until
  32 MB of free space remains. Each pass rewinds and rewrites the same file,
  flushes, and syncs. The file is deleted only after the final pass or on stop
  or error. Throughput uses 80 MB/s for fixed disks and 30 MB/s for removable
  disks, and the page shows a summed estimate of `(free - 32 MB) * passes /
  speed`. The worker logs a measured speed and a new estimate after the first
  256 MB. Multi-drive selections expand into one queue entry per drive.
- Trim runs `Optimize-Volume -DriveLetter <letter> -ReTrim -ErrorAction Stop`
  through hidden PowerShell with no console window. It needs administrator
  rights; when Pergo is unelevated the page reports that before any job
  starts. Trim sends Trim or UNMAP hints and writes no data. The page explains
  that Trim is not a secure erase, that whole-drive erase uses Windows Sanitize
  or crypto erase on a data disk, and that encryption from the start protects
  free space better.

### Broken registry entries

`system/dead_registry.rs` scans the four HKLM and HKCU uninstall roots (64-bit
view, including WOW6432Node) and checks each entry conservatively:

- Skip entries with no display name, `SystemComponent=1`, `ParentKeyName` or
  `ParentDisplayName`, an update/hotfix/service-pack `ReleaseType`, or a title
  that looks like an update (`Security Update for ...`, `Update for ...`).
- Skip entries whose paths are on an unavailable volume (for example an
  offline `D:` drive) or on a UNC path. An unreachable path is unknown, not
  missing.
- Keep any entry with an existing absolute, non-UNC path from
  `InstallLocation`, `DisplayIcon`, or an uninstall command. Missing system
  paths alone are not evidence.
- MSI entries (`WindowsInstaller=1` or an `msiexec` command) are checked with
  `MsiQueryProductStateW` using the product GUID from the key name or command.
  The entry is live unless the state is `INSTALLSTATE_UNKNOWN`.
- Non-MSI entries must have a missing app-owned path outside system folders
  (`Windows`, `WindowsApps`, `Program Files\WindowsApps`, and similar).

The page scans on open or Refresh and has a filter, Select all / Clear all,
Scan, and Remove selected. Remove selected asks for confirmation when
`Config.confirm_before_uninstall` is on. It saves a registry backup first when
`Config.backup_before_delete` is on, and a failed backup blocks that delete.
After a key is removed, matching rows leave the Installed list and cache. The
page never deletes without a user action.

## Disk usage

`Tab::DiskUsage` (`gui/disk_view/`) draws a treemap of a folder or whole drive
from `cleanup::disk_usage`. The core scanner lists directories with bulk
`FileIdExtdDirectoryInfo` calls (with a `std::fs::read_dir` fallback), records
allocated and apparent sizes plus mtimes, skips reparse points and cloud
placeholders, dedupes hardlinks, and builds a flat arena tree with packed leaf
names. Elevated whole-drive NTFS roots read the MFT directly and fall back to
the walk on any failure. A persistent snapshot per folded root in
`<data folder>/disk-cache` paints at once while a background rescan with a USN
change token revalidates it; changed journal paths patch the snapshot, and
when the journal is unavailable a recent snapshot (10 minutes) is reused
without a scan until explicit Refresh. Classification, non-nesting findings, age bands,
and squarified layout are pure functions; metric, apparent-size, and hidden
entry hidden toggle reprojects the tree on a worker without a rescan. Legend totals are
recomputed from the folder currently drawn (`category_totals_from`,
`age_totals_from`, `reclaimable_total_from`), so drilling into a folder
updates the sidebar and clears a category or Recyclable isolation that has
no bytes in the new view.

The tab has a sidebar (locations and drives, legend, Worth a look, marks and
volume meter), a shared details preview for the hovered or selected tile,
hover and keyboard navigation, and a live preview mosaic during scans.
Marking absorbs child marks and refuses protected paths. Reviewed deletes go
through the shared queue to the Recycle Bin, with permanent delete behind a
second confirmation. `util::recycle_only` never falls back to permanent
delete, and `disk_usage::guard` revalidates paths when the job runs. Row menus
in Updates, Installed, and Caches can open their folder in this tab.

The card's search box searches the loaded `DiskTree` for file names and
extensions with `disk_usage::search_file_names_streaming`. A non-empty
query switches the main card from the treemap to a virtualized results table
(`search.*` column keys). Typing schedules a debounced background worker;
older workers are cancelled and batches are matched against a request id,
tree pointer, and tree length, so scanning never blocks the UI thread and
rows appear as they are found. The first 5,000 matches are kept while
`total` counts every match. Selecting a row drives the shared details pane,
which offers Show in treemap; the row menu also jumps to its folder on the
treemap, opens its location, or copies its path. Show in treemap clears the
filter and selects the file in its parent folder. Saved scans power both
the treemap and search.

Category colouring covers folder kinds and common file extensions (photos,
videos, audio, documents, data such as CSV/Parquet/spreadsheets, archives,
and code), and unknown folders adopt their dominant direct-child category.
Hidden/projection reprojection and large drilled-view reclaimable totals
run on workers, so the UI thread only swaps finished results.

## Themes, settings, and backups

Themes live in two slots, `Config.theme_light` and `Config.theme_dark`
(`None` uses the built-in palette for that mode; the legacy single
`Config.theme` is migrated into its slot on load and cleared).
`Config.color_scheme` (`system`/`light`/`dark`) selects the effective mode;
system mode follows the Windows `AppsUseLightTheme` registry value (read at
startup and when the Appearance page opens). The Settings Appearance page
groups discovered themes into light/dark pairs (`themes::theme_groups`) and
picking a pair fills both slots. `themes::load_theme` reads VS Code color
themes (JSONC, `include` chains, `colors` map) and simple flat Pergo themes,
then maps them to a `theme::Palette`; `themes::effective_palette` resolves
the active slot plus the optional `Config.glass_opacity` override.
`theme::set_font_scale` scales the window rem size from
`Config.font_scale_percent` (default 100, clamped 80 to 130), and all
text sizes are three rem tiers (12, 13 and 15 px at 100%), so the
Appearance font size slider grows and shrinks every label together.
`Config.backdrop` picks the glass material: `acrylic` (default, live blur, more GPU)
or `mica` (fast wallpaper tint, no blur). `ui::backdrop` resolves it from the
Windows build and `EnableTransparency`: Windows 11 22H2+ uses a DWM system
backdrop (`DWMSBT_MAINWINDOW` for Mica, `DWMSBT_TRANSIENTWINDOW` for Acrylic),
Windows 10 1809-22H2 can use the legacy accent blur when Acrylic is selected,
and older builds, Windows 11 21H2, disabled transparency, or a rejected DWM
attribute use opaque theme surfaces. Applying a palette also syncs
`DWMWA_USE_IMMERSIVE_DARK_MODE` with the effective light/dark scheme and
refreshes the DWM frame so the tint follows the theme. `glass_opacity` scales
the frame alpha from the card alpha; when the backdrop is off, card and frame
alphas are forced to 1.0. Settings > Appearance shows the Glass material row
with Acrylic and Mica buttons and text for the effective mode.
Imported theme files are copied to `<data folder>/themes`.
`themes::vscode_themes` lists themes from VS Code and common forks installed
in the user profile. Applying a palette calls `theme::set_palette` and
`theme::refresh`. The Settings Help page has a search box (`help_filter`) that
filters topics by title, detail, or section label.

`Config::path()` is `<data folder>/pergo.config.json`. `storage::dir()` returns
the data folder: `%APPDATA%\pergo` by default, or the custom folder saved in
`HKCU\Software\Pergo\DataDir`. When the custom folder is missing, Pergo falls
back to the default folder. Settings > General > Storage shows the data folder
with Open folder, Change folder, and Use default actions. `storage::move_to`
moves `pergo.config.json`, `backups/`, `logs/`, `themes/`, `cache.json`,
`release-cache.json`, `autorun-cache.json`, `disk-cache/`, `uninstalled.json`,
`history.json`, `manager-health.json`, and `icons/`, updates the registry
setting, and rewrites saved theme paths with `Config::relocate_theme_paths`.
Table keys are namespaced per view (`updates.name`, `installed.name`).

`cache.rs` saves the Installed list to `<data folder>/cache.json`. Old
`Package` rows load as minimal `InstalledItem` rows. On start the GUI shows these
rows at once while a fresh installed scan runs; the first live scan message
replaces the cached rows. The Updates page is never cached: it always starts
from a fresh scan. Release lookups start as rows arrive, and each lookup result
updates the table as it finishes.

Registry backups live in the `backups` folder inside the data folder
(`backup::backups_dir`). `backup::create_registry_backup` saves a key before
deletion; Backups can restore or delete a saved file. `Config.backup_retention_days`
defaults to 5 days and accepts 1-365 days; `0` keeps backups forever.
`backup::prune_older_than_days` removes expired backup files on start and when
the setting changes. The stepper is in Settings and the Backups modal.

Session logs: when `Config.auto_save_logs` is on, `system::logs::start_session`
creates `<data folder>/logs/pergo-YYYY-MM-DD-HHMM.log` and `logs::append` writes
each line as it runs. `Config.log_retention_days` defaults to 5 days and accepts
0-365 days; `0` keeps all logs. `logs::prune_older_than_days` removes older `.log`
files on start and when the setting changes. `gui/log_format.rs` classifies each
line for the log card (run marker, header, success, error, output, info) and
builds readable result messages. `PergoApp::push_log_run` starts a new section
with two blank lines and a `LogKind::Run` divider; Copy log, Save log, and
auto-save write it as `== label ==`.

## Extending and debugging

- **Trace UI work:** worker threads send `AppMsg` values over the channel
  owned by `PergoApp`; `PergoApp::drain` in `gui/state/messages.rs` handles them and
  updates state; the active view renders from that state. `gui/scan.rs` and
  `gui/workers/` own background jobs. Search for the `AppMsg` variant first
  when a status is stuck or a row never updates.
- **Add a package manager or Installed source:** implement `PackageManager` in
  `managers/`, register the module in `managers/mod.rs`, then add the source
  name to `inventory::SOURCES` when it needs Installed-tab support.
  `scan_source` routes manager sources through `list_installed_details`; add a
  branch only for a new non-manager source. Add dedupe rules in
  `sources/inventory.rs` when the new source can match registry or Store rows.
  For a cache entry with no manager backend (like `cargo`), add its name to
  `CACHE_MANAGERS` and `cache_info` in `managers/mod.rs`, to the enabled
  defaults in `base/config.rs` and the Settings Sources list, route it in
  `managers::clear_cache`, and add its folders to `managers/cache_size.rs`
  (see `managers/cargo_cache.rs`).
- **Add a table or column:** use `gui/table/` column definitions and the
  per-view key namespace. Build rows with `table_row` and `table_cells`, use
  `virtual_table_body` for long tables, wrap the body with `TableScroll` and
  `table_scroll_area` or `table_virtual_scroll_area`, and keep a filter box in
  the toolbar. See `docs/style.md`.
- **Add a package source icon:** add a 64x64 SVG under
  `crates/pergo-gui/assets/sources/`, map the source key in
  `widgets::source_icon_sized`, and use `source_icon` in sidebars, Source
  columns, group headers, and preview subtitles.
- **Add a Tools page:** add a `ToolPage` variant in `gui/mod.rs`, the title in
  `ToolPage::label`, the sidebar entry and counts, a render function in
  `gui/tools_view/`, and a confirmation in `gui/modals.rs` for destructive
  actions. Back up registry keys before delete and remove deleted rows from
  `self.installed`, `self.installed_raw`, and the saved cache.
- **Test without changing this PC:** tests use temporary folders under
  `target/`, fake registry and file seams (`RegistryAccess`, `Scan::with_parts`,
  `FakeRegistry`), and pure helpers (`dead_registry::classify_entry`,
  `programs::resolve_install_location`, `resolve_uninstall_target`). Run a
  focused test with `cargo test -p pergo <name>`. Do not run real updates,
  uninstalls, or deletes during development unless the user asks.
- **Keep docs current:** update this file and `docs/style.md` when structure or
  standards change, then run `bash scripts/generate-llms-txt.sh` to refresh
  `llms.txt` and `llms-full.txt`. `docs/plans/todo.md` records the current work log
  and research findings; it is not the long-term architecture reference.

## Quality tooling

`crates/xtask` is adapted from rust-2026-template. It runs the checks listed in
`config/xtask.json` for a tier (`pull-request` by default) and writes telemetry
to `.agents/ci/`. `scripts/quality-gates.sh` keeps `target/` between runs so rebuilds stay fast. `scripts/sweep-target.sh` (or `make sweep`) trims `target/` to 6 GiB with `cargo-sweep` and drops incremental caches older than 14 days; `cargo clean` is for a full reset only. See `AGENTS.md` for the commands.
