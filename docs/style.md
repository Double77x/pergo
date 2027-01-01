# UI style guide

These rules apply to every screen in Pergo, and to every table added
later. Read this guide before you change the GUI.

## Principles

### Layout and interaction

1. **No colored left borders.** Use the row background and one shared
   selection style. No colored bars or stripes on cards, rows or modals.
2. **Delete extra text.** Keep the title, the value and the action. Remove
   counts, hints and labels that do not help the decision.
3. **Never nest modals.** A modal opens from the main screen only. Use Back
   to return to the previous screen; do not open a modal from a modal.
4. **Write plain copy.** Use short sentences and common words. Write
   "1 package" and "2 packages", not "package(s)". All user-facing copy is
   EN-GB (colour, not color). Do not let separators escape into the UI: no
   semicolons in copy or joined details (use commas), minimal hyphens (no
   ` - ` separators, few hyphenated compounds), and `·` for joining parts
   of a label. Text uses three sizes only, in rems against a 16 px root
   (12 caption, 13 body, 15 title at 100%). The Appearance font size
   slider scales the rem root from 80% to 130%.
5. **Critique it, then delete more.** After a screen works, look at it again
   and remove what is left over.
6. **Badges are for exceptions.** Use a badge only when a row is unusual
   (failed, held by the age policy). Normal states need no badge.
7. **No layout shift.** Reserve space for icons, check marks and progress.
   A row must not jump when its state changes.
8. **Make the full row clickable.** The whole row is the hit target, not
   only the label or a small icon. Put the row height and padding on the
   row itself.
9. **Study real apps.** Before a new pattern, look at how a good desktop app
   does it and copy the useful parts.
10. **Use one skeleton.** Every modal and every table has the same structure,
    sizes and padding. See the spacing rules below.

### Look and feel

11. **No glows or gradients.** Use flat theme surfaces and the existing
    shadows and beds only.
12. **Emoji are not icons.** Use the icon set (`IconName`) or the shared
    theme widgets.
13. **No fake live dots.** Show real package source logos with
    `widgets::source_icon`; never add pulsing or decorative status dots.
14. **No eyebrow labels.** Do not put small overline kicker labels over a
    title. Section labels inside a modal are plain, sentence-case text.
15. **Fix your scrollbar.** Scroll areas must scroll inside their card or
    list, with a visible scrollbar, and must not push the layout.
16. **Buttons name the action.** "Update selected", "Clear caches",
    "Uninstall". Never "OK" or "Yes". Back and Done are the only generic
    labels, and only for pickers opened from Settings.
17. **Use fewer font sizes.** Use the `type_*` helpers in `theme.rs`: 15
    for a modal or preview title, 14 for main list text, 13 semibold for
    card headings and 13 for body text, and 12 for table headers, section
    labels, metadata and helper values. Do not add other sizes.
18. **Avoid unusual characters.** Use plain ASCII in UI copy. Theme arrows
    (`↑` / `↓`) and the `·` separator are the only exceptions.
19. **Don't invent numbers.** Show a count only when it comes from real data
    or a real user action.
20. **Reuse components.** Use `theme` tokens, `widgets::truncated_text`,
    `widgets::column_label`, `widgets::check_slot`, `widgets::source_icon`,
    `theme::button`, `theme::button_with_icon`, `widgets::toolbar_group`,
    `widgets::menu_item`, and the shared table helpers (`table_row`, `table_cells`,
    `virtual_table_body`). Do not hand-roll a new version of an existing
    component.
21. **Write headings in sentence case.** Card headings, toolbar titles,
    table headers and section labels use sentence case ("Upgrades", "Log",
    "Package ID"). Do not use uppercase or letter spacing.
22. **Show a preview pane.** Updates, Installed, Caches and Install show a
    right preview card for the selected row (22% of the window, 248 to 340 px).
    It holds a source-colored tile, the name, the main actions, an Info
    block and a wrapped description. With many rows selected it shows the
    current item's details and a `previous / next` pager pinned to the bottom
    of the pane, with a top divider. It closes when
    no row is selected and opens again when a row is selected while the
    Details toggle is on. Primary actions stay beside one bordered
    `widgets::toolbar_group` badge for the icon actions, and the row wraps
    on narrow panes. When two icon actions share one icon, show a short text
    label beside the icon (Caches shows `Name`, `Command`, and `Path` beside
    the Copy icon) and keep the full action name in the tooltip. The Details
    toolbar button toggles it and sits at the
    far right of the toolbar, next to the pane it opens. It hides itself
    when the list is under 440 px.
23. **Keep the log compact.** The log starts as a closed 38 px card with the
    last line as a summary. Click the header to open or close it. It opens
    by itself when a job starts. Copy, save and Stop are shared 26 px
    `widgets::icon_button` / `toolbar_group` controls on the right; Stop is
    active while a job or scan runs, uses a filled square stop icon and has
    square inner corners inside the group. The expand button next to them
    toggles a full-height log in the main column (main content hidden, but
    the sidebar and tab row stay); the header chevron still collapses the
    log completely from that state.
24. **Use the shared empty state.** Empty lists show a centered 32 px icon,
    a 15 px muted title and a 12 px subtle hint (`widgets::empty_state`).
    Loading lists use the same layout with `widgets::loading_state`: a
    rotating 32 px refresh icon in the accent colour. Inline waits put a
    14 px `widgets::loading_spinner` beside the loading text. Do not use a
    single plain text sentence.
25. **Close buttons fill the corner.** A modal's close button is a full-height
    46 px target flush with the panel's top-right corner, not a small icon
    floating in the padding (see Modal skeleton).
26. **The sidebar collapses to an icon rail.** The toggle sits at the top
    right of the sidebar header (expand at the top of the rail); the width
    animates between `SIDEBAR_W` and `SIDEBAR_RAIL_W` with the shared panel
    motion, and the choice persists (`Config.sidebar_collapsed`). Rail rows
    are icon-only with a hover tooltip naming the row and its count or
    state (`widgets::rail_row`); footer actions keep working in rail form.

## Spacing

All padding, margin and gap values use the 4 px grid. Use the tokens in
`crates/pergo/src/theme.rs` instead of raw numbers.

| Token | Size | Use |
|-------|------|-----|
| `GAP_XS` | 4 | Rows inside a group, stacked lines in one item |
| `GAP_SM` | 8 | Icon to label, button groups |
| `ROW_GAP` | 4 | Gap between list and table rows, so selected rows never touch |
| `GAP_MD` | 12 | Columns, modal sections, toolbar groups |
| `GAP_LG` | 16 | Roomy groups such as detail fields |
| `CARD_PAD` | 16 | Horizontal padding of card titles, toolbars and log |
| `MODAL_PAD` | 20 | Padding inside a modal panel |
| `LIST_INSET` | 4 | Inset of a selection row inside a bordered list |
| `LIST_ROW_PAD` | 12 | Horizontal padding of a list row |
| `ROW_PAD_L` / `ROW_PAD_R` | 12 / 16 | Left and right padding of a package row |
| `COL_GAP` | 12 | Gap between package table columns |
| `CARD_GAP` | 4 | Gap between cards and from the window edges |

Do not use 1, 2, 6, 10, 14 or other off-grid values for layout spacing. The
only 1 px values are borders or stacked text that is not a gap.

Feature code does not write raw `px()` literals for sizes or spacing. Use
the theme tokens above (`GAP_*`, `H_*`, `R_*`, `CARD_PAD`, and so on) or
rem-based sizes (`rems(...)`, the `FS_*` text tokens) so the Appearance
font-size setting scales the UI consistently. `px()` belongs in the theme
token definitions themselves, in shared widget defaults that predate the
rule, and in canvas or layout geometry that already works in pixels
(tile rectangles, snap rounding, line widths derived from them).

## Window controls

The Minimise, Maximise/Restore, and Close buttons are standard caption buttons:
full bar height (`h_full()`), 46 px wide, edge to edge on the right, with no
gap and no rounded corners. The hover fill covers the whole button cell. Close
uses `danger` with the `on_signal` icon. They carry the matching
`window_control_area` and no click handler or tooltip: Windows performs the
action itself, and a popover on Maximise would break the snap-layouts flyout.

## Modal skeleton

Every modal uses the same structure:

- Panel width `MODAL_W` (27.5 rem, 440 px at 100%), padding `MODAL_PAD` (20),
  panel gap `GAP_MD` (12), radius `R_12`, background `theme::overlay()`.
  Widths are in rems, so modals scale with the Appearance font size setting.
  Option forms that pair inputs with buttons use `MODAL_W_WIDE` (30 rem,
  480 px at 100%). Panels cap
  at the window size minus `MODAL_MARGIN` (48) on each side, so they keep
  a margin on small laptop windows; list boxes shrink first
  (`modal_list_height`) and scroll.
- A button beside an input field uses `theme::field_button` at `H_FIELD`
  (2 rem), the same height as the input, and shares its rem padding so both
  controls scale together.
- Title at 15 px, then the body at 13 px.
- A list box is `MODAL_LIST_H` (300) high, bordered and rounded `R_8`.
  Rows are `H_ROW` (32) high: inset `LIST_INSET`, padding `LIST_ROW_PAD`,
  gap `GAP_XS`, radius `R_8`. The whole row is clickable.
- One line per row: primary text on the left, metadata on the right, and a
  `check_slot` at the end for the active row (so rows do not shift).
- Footer: Back or Cancel on the left, the action on the right. No extra top
  padding; the panel gap does the work.
- Empty states are centered or padded with `LIST_ROW_PAD` and `GAP_MD`.
- Help uses grouped sections: a `section_label` over a bordered `R_8` box
  with a `wash` fill. Rows use `H_ROW`, `LIST_ROW_PAD` and hairline dividers,
  and stack a 13 px title over a 12 px detail. Help scrolls inside the
  Settings panel.
- Settings is a wide two-pane panel (sidebar nav: General, Appearance, Help;
  breadcrumb header `Settings / <page>`). Pages use bordered `R_8` `wash`
  groups with `section_label` headings. Rows use `H_ROW`, or `H_ROW_TALL` for
  a title and hint, with `LIST_ROW_PAD` and hairline dividers. Settings rows
  put the label on the left and the control on the right (checkbox, value and
  chevron, stepper, or input). The panel is 620 px high on tall windows and
  shrinks to the window height minus the modal margins on short ones; page
  bodies scroll inside.
- A modal close button is a full touch target in the corner: 46 px wide, the
  full height of the header, flush with the panel's top and right edges (the
  panel's `overflow_hidden` rounds its exposed corner). Never a small floating
  icon button inset by the panel padding. Hover fills the whole cell with
  `wash_strong`; a `Tooltip` may label it.

## Table standard

Every table uses this standard:

- Use the shared engine in `gui/table.rs` (Updates keeps `gui/columns.rs`,
  Install keeps its own column enum) with keys namespaced per view
  (`updates.<col>`, `installed.<col>`, `install.<col>`, `leftovers.<col>`,
  `autorun.<col>`, `services.<col>`, `caches.<col>`).
- Every list card has a search box in its toolbar: a 14 px search icon and
  the `Search...` placeholder (`state.rs` `filter_box_min`, built on the
  shared `ui::widgets::search_field`). Search boxes use
  `H_CTL_SM`, the same height as toolbar buttons, and fill the free space
  between the title and the right-hand actions. Their minimum width is 120 px,
  and 64 px in the compact toolbar. The shared box (`search_field` for
  toolbars, `search_box` for full-width modal and settings boxes at `H_CTL`)
  always carries a leading search icon and, while it has text, an 18 px
  circular clear button (`×` with a `wash_strong` hover fill, like our
  buttons; the input library's own clear button is a bare ghost icon with
  no hover, so the shared box renders its own); do not hand-roll search
  boxes. Every search box ends with a pill submit button inside it at the
  right end, after the clear button (`ui::widgets::search_pill_button`,
  18 px, fully rounded): a bordered surface pill (`wash` fill, `line_strong`
  outline, `wash_strong` hover, no accent color), never a separate toolbar
  button. The pill shows its label at full widths and collapses to a
  magnifier icon in compact toolbars. It is enabled while the box has text.
  A box with a real submit action wires the pill to it (the Install tab's
  pill runs the debounced catalog search immediately); live local filters
  apply on every keystroke, so their standard pill focuses the input, like
  a web search field's button. The toolbar selection
  count is a pill, not loose text: `widgets::selected_pill` (check glyph,
  `list_selection` tint while anything is selected, plain `wash` at zero).
- Toolbar buttons put a 14 px icon before the label (`theme::button_with_icon`).
  When the list card is too narrow (`toolbar_compact`), toolbars switch gaps
  to `GAP_SM` and buttons collapse to icon-only `theme::button_icon` controls
  with the shared `Tooltip` showing the full action name (`widgets::adaptive_button`).
  Header action buttons (Scan, Clear, Uninstall, Install version, and so
  on) share one bordered `widgets::toolbar_group` badge with zero gap,
  using `ButtonKind::Joined*` segments that keep their kind's styling
  (accent, danger, or disabled fill) under the group's shared outline and
  1 px dividers; a lone primary action (Update selected) stays a
  standalone button. View utilities such as Group, Columns and Details
  share a second bordered `widgets::toolbar_group` with 1 px dividers and
  `ButtonKind::Quiet` buttons. The utility group sits at the far right,
  after the action group, and Details is its last item.
  Select-all lives only in the table header checkbox; do not duplicate it
  as a toolbar button.
- Header layout: the title stays left and the search box grows to fill the
  space up to the right-hand cluster (counts, progress, action buttons,
  utility group); do not add a separate spacer after the search box.
- Updates, Installed and Install group rows by source (collapsible headers
  with the source icon, count, and — where rows are selectable — a group
  checkbox). Caches groups as Package caches, User junk and Windows junk
  (header pill shows the group's total size); Autorun groups by entry kind
  (Registry run, Run once, Startup file, Service). The utility group carries
  a Group/Ungroup toggle: ungrouped lists are flat, so filter and sort apply
  across the whole list instead of within each group. Group headers read as
  section bands, not rows: full-width `wash` fill at `H_CARD_HEAD` height,
  hover `wash_strong`, and the count as a small pill badge. Group icons are
  20 px, matching the row app-icon slot.
- Table bodies use `TableScroll` from `gui/table.rs`. Every table row uses the
  shared `table_row` shell and `table_cells` helper; views compute columns and
  widths once per render, not per row. Long tables (Installed, Autorun,
  Leftovers, Caches, Install) use `virtual_table_body` with `v_virtual_list`
  and `table_virtual_scroll_area`, so only visible rows render. Small tables
  use `table_scroll_area`. The vertical scrollbar is pinned to the card's
  right edge. Horizontal scrolling is locked to its axis, so reaching the
  bottom of a list with the wheel never scrolls sideways.
- Clickable headers cycle the sort: ascending, descending, then default.
  Show `↑` or `↓` next to the active column.
- Every data column has a drag handle on its right edge to resize it, and the
  vertical divider spans the full `H_TABLE_HEAD` height. Save widths in
  `Config.column_widths`. A drag changes only that column, from its minimum
  up to 900 px; the table scrolls sideways when the total is wider than the
  card. Views with no saved widths fit the default widths to the card once.
  Details and log panels, source groups, Settings accordions and toasts use
  the shared `gui/motion.rs` presence animation.
- A Columns button opens `gui/column_menu.rs`: every column of the view is
  listed in saved order with a visibility checkbox, a toggle-all row, and
  drag-to-reorder rows (grip handle, ghost preview, insertion line). The
  insertion line marks the row under the pointer; a drop moves the dragged
  column before that row. Default orders put identifying columns first
  (Autorun: Name, Publisher, Description, Status, Start, Command, Location).
  Visibility and order are stored per view in
  `Config.column_order` and `Config.hidden_columns` (`updates.<col>` keys);
  existing configs start from the default order and visible columns. ID is
  always the column right after Name. Double-clicking a column separator in
  the table header autofits the column to its widest sampled content.
- The full row is clickable and has one hover and selection style.
- Rows are `H_ROW` high with `ROW_PAD_L`, `ROW_PAD_R` and `COL_GAP`, and
  rows and cards are separated by a 4 px gap (`ROW_GAP`, `CARD_GAP`).
- Source columns and source sidebars use `widgets::source_icon` (the package
  manager or source logo) beside the source-colored label.
- Rows show a 20 px app icon (`widgets::app_icon`) before the name when one is
  available, with the shared box icon as fallback. The details pane shows the
  app icon in `preview::icon_tile`, with the source tile as fallback.
- Show counts and file totals with comma thousands separators
  (`util::format_count` / `util::format_thousands`): `273,279`, `1,234,567`.
  Sizes keep `util::format_bytes` (`1.5 GB`); compact download counts
  (`1.2M/mo`) stay compact.
- Text that can truncate uses `truncated_text` or `column_label`.
