//! Runtime theme tokens for GPUI.
//!
//! The built-in palette is the default dark palette.
//! Settings can load a user theme (VS Code JSON or a simple flat JSON) through
//! [`crate::ui::themes`]; call [`set_palette`] and then [`refresh`] to apply it.

use gpui::{BoxShadow, Div, ElementId, Hsla, Pixels, Rems, Rgba, Window, point, px, rems};
use gpui_kit::component::{Icon, IconName, Theme, ThemeMode};
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;
use std::sync::{LazyLock, RwLock};

// Raw palette (default dark shade).
const GROUND: u32 = 0x0010_1012;
const MICA_PAPER: u32 = 0x001e_1f22;
const OVERLAY: u32 = 0x0022_2326;
const INK: u32 = 0x00cd_d0d5;
const SIGNAL: u32 = 0x00fb_923c;
const ON_SIGNAL: u32 = 0x001a_0f0a;
const DANGER: u32 = 0x00f0_7a8c;
const SYNCED: u32 = 0x006c_cb5f;

/// Opacity of the main cards over the glass backdrop.
const CARD_ALPHA: f32 = 0.58;
/// Opacity of the window frame behind the cards.
const FRAME_ALPHA: f32 = 0.38;
/// Opacity of the light theme's main cards over the glass backdrop.
const CARD_ALPHA_LIGHT: f32 = 0.76;
/// Opacity of the light theme's window frame behind the cards.
const FRAME_ALPHA_LIGHT: f32 = 0.50;

/// Colors of the active theme. All values are `0xRRGGBB`.
#[derive(Clone, Debug, PartialEq)]
pub struct Palette {
    /// Window background behind the cards.
    pub ground: u32,
    /// Card surface: sidebar, main area and log.
    pub card: u32,
    /// Dialogs and menus.
    pub overlay: u32,
    /// Body text.
    pub ink: u32,
    /// Accent: selection, primary buttons, progress.
    pub signal: u32,
    /// Text and icons drawn on `signal`.
    pub on_signal: u32,
    /// Destructive actions and errors.
    pub danger: u32,
    /// Text and icons drawn on `danger`.
    pub on_danger: u32,
    /// Success text (a finished package).
    pub synced: u32,
    /// Disk usage treemap data colours, one per category in
    /// `Category::index` order (code, toolchain, apps, system, synced,
    /// git, audio, documents, cache, agent scratch, other, games,
    /// photos, virtual machines, downloads, backups, videos, data,
    /// archives). Zero slots are derived from the anchors by
    /// `finalize_palette`, so every theme gets a coherent set; flat
    /// themes may set individual slots explicitly (`dataCode`,
    /// `dataCache`, ...).
    pub data_colors: [u32; Palette::DATA_COLOR_COUNT],
    /// Opacity of card surfaces over the glass backdrop.
    pub card_alpha: f32,
    /// Opacity of the window frame behind the cards.
    pub frame_alpha: f32,
}

impl Default for Palette {
    fn default() -> Self {
        Self {
            ground: GROUND,
            card: MICA_PAPER,
            overlay: OVERLAY,
            ink: INK,
            signal: SIGNAL,
            on_signal: ON_SIGNAL,
            danger: DANGER,
            on_danger: ON_SIGNAL,
            synced: SYNCED,
            data_colors: Self::derive_data_colors(SIGNAL, DANGER, SYNCED, false),
            card_alpha: CARD_ALPHA,
            frame_alpha: FRAME_ALPHA,
        }
    }
}

impl Palette {
    /// Number of treemap data colour slots (one per category code).
    pub const DATA_COLOR_COUNT: usize = 19;

    /// Built-in light counterpart of the default dark palette, used when no
    /// light theme file is selected.
    pub fn light_default() -> Self {
        Self {
            ground: 0x00f3_f3f4,
            card: 0x00ff_ffff,
            overlay: 0x00ff_ffff,
            ink: 0x001d_1d20,
            signal: 0x00d1_4d08,
            on_signal: 0x00ff_ffff,
            danger: 0x00d9_2d20,
            on_danger: 0x00ff_ffff,
            synced: 0x001a_7f37,
            data_colors: Self::derive_data_colors(0x00d1_4d08, 0x00d9_2d20, 0x001a_7f37, true),
            card_alpha: CARD_ALPHA_LIGHT,
            frame_alpha: FRAME_ALPHA_LIGHT,
        }
    }
}

impl Palette {
    /// True when the theme background is light.
    pub fn is_light(&self) -> bool {
        luminance(self.ground) > 0.55
    }

    /// Default card opacity for the light or dark built-in palette.
    pub fn default_card_alpha(light: bool) -> f32 {
        if light { CARD_ALPHA_LIGHT } else { CARD_ALPHA }
    }

    /// Default frame opacity for the light or dark built-in palette.
    pub fn default_frame_alpha(light: bool) -> f32 {
        if light {
            FRAME_ALPHA_LIGHT
        } else {
            FRAME_ALPHA
        }
    }

    /// Scale the card and frame alphas for a glass opacity override
    /// (`0.2..=1.0`). The frame keeps its ratio to the card, so the default
    /// opacity reproduces the theme's own alphas.
    #[must_use]
    pub fn with_glass_opacity(mut self, opacity: f32) -> Self {
        let light = self.is_light();
        let ratio = Self::default_frame_alpha(light) / Self::default_card_alpha(light);
        self.card_alpha = opacity;
        self.frame_alpha = (opacity * ratio).clamp(0.05, 0.95);
        self
    }

    /// Derive treemap data colours from this palette's anchors, so
    /// every theme (built-in, VS Code, flat) gets a data palette in
    /// its own hue family without per-theme hand tuning. Hues are
    /// offsets from the signal (accent) hue; synced and git take the
    /// synced/danger hues. Order is `Category::index` order.
    pub fn derive_data_colors(
        signal: u32,
        danger: u32,
        synced: u32,
        light: bool,
    ) -> [u32; Self::DATA_COLOR_COUNT] {
        let (signal_h, _, _) = hsl_of(signal);
        let (danger_h, _, _) = hsl_of(danger);
        let (synced_h, synced_s, _) = hsl_of(synced);
        let shift = if light { -0.08 } else { 0.0 };
        let at = |h: f32, s: f32, l: f32| {
            hex_of_hsl(h.rem_euclid(1.0), s, (l + shift).clamp(0.12, 0.85))
        };
        [
            at(signal_h + 0.50, 0.50, 0.46),        // Code: opposite the accent
            at(signal_h + 0.30, 0.42, 0.44),        // Toolchain
            at(signal_h + 0.64, 0.38, 0.44),        // Apps
            at(signal_h, 0.10, 0.32),               // System: dark slate, well below Other
            at(synced_h, synced_s.max(0.35), 0.44), // Synced
            at(danger_h, 0.50, 0.46),               // Git
            at(signal_h + 0.04, 0.50, 0.48),        // Media: near the accent
            at(signal_h + 0.55, 0.20, 0.52),        // Documents: quiet near Code
            at(signal_h + 0.20, 0.36, 0.42),        // Cache
            at(signal_h + 0.75, 0.40, 0.46),        // Agent scratch
            at(signal_h, 0.05, 0.52),               // Other: light grey, well above System
            at(signal_h + 0.88, 0.46, 0.46),        // Games: magenta family
            at(signal_h + 0.42, 0.38, 0.52),        // Photos: light teal family
            at(signal_h + 0.12, 0.44, 0.40),        // Virtual machines
            at(signal_h + 0.70, 0.50, 0.40),        // Downloads: deep violet family
            at(signal_h + 0.42, 0.22, 0.36),        // Backups: muted teal, darker than Photos
            at(signal_h + 0.92, 0.50, 0.42),        // Videos: rose-magenta family
            at(signal_h + 0.16, 0.54, 0.51),        // Data: bright cyan-teal family
            at(signal_h + 0.82, 0.30, 0.42),        // Archives: muted violet family
        ]
    }
}

/// `(hue, saturation, lightness)` of a `0xRRGGBB` colour, each 0..1.
fn hsl_of(hex: u32) -> (f32, f32, f32) {
    let red = ((hex >> 16) & 0xff) as f32 / 255.0;
    let green = ((hex >> 8) & 0xff) as f32 / 255.0;
    let blue = (hex & 0xff) as f32 / 255.0;
    let highest = red.max(green).max(blue);
    let lowest = red.min(green).min(blue);
    let spread = highest - lowest;
    let lightness = highest.midpoint(lowest);
    if spread <= f32::EPSILON {
        return (0.0, 0.0, lightness);
    }
    let saturation = spread / (1.0 - (2.0 * lightness - 1.0).abs());
    let hue = if red >= green && red >= blue {
        (((green - blue) / spread) % 6.0 + 6.0) % 6.0
    } else if green >= blue {
        (blue - red) / spread + 2.0
    } else {
        (red - green) / spread + 4.0
    } / 6.0;
    (hue, saturation, lightness)
}

fn hex_of_hsl(hue: f32, saturation: f32, lightness: f32) -> u32 {
    let chroma = (1.0 - (2.0 * lightness - 1.0).abs()) * saturation;
    let cross = chroma * (1.0 - ((hue * 6.0) % 2.0 - 1.0).abs());
    let baseline = lightness - chroma / 2.0;
    let (red, green, blue) = if hue < 1.0 / 6.0 {
        (chroma, cross, 0.0)
    } else if hue < 2.0 / 6.0 {
        (cross, chroma, 0.0)
    } else if hue < 3.0 / 6.0 {
        (0.0, chroma, cross)
    } else if hue < 4.0 / 6.0 {
        (0.0, cross, chroma)
    } else if hue < 5.0 / 6.0 {
        (cross, 0.0, chroma)
    } else {
        (chroma, 0.0, cross)
    };
    let channel =
        |value: f32| -> u32 { ((value + baseline).clamp(0.0, 1.0) * 255.0).round() as u32 };
    (channel(red) << 16) | (channel(green) << 8) | channel(blue)
}

static PALETTE: LazyLock<RwLock<Palette>> = LazyLock::new(|| RwLock::new(Palette::default()));

fn current() -> Palette {
    match PALETTE.read() {
        Ok(p) => p.clone(),
        Err(e) => e.into_inner().clone(),
    }
}

/// Treemap data colour for a category slot (`Category::index` order)
/// in the active theme.
pub fn data_color(index: usize) -> Hsla {
    let palette = current();
    let hex = palette.data_colors.get(index).copied().unwrap_or(0);
    hsla(hex, 1.0)
}

/// Replace the active palette. Call [`refresh`] to update GPUI afterwards.
pub fn set_palette(palette: Palette) {
    match PALETTE.write() {
        Ok(mut guard) => *guard = palette,
        Err(e) => *e.into_inner() = palette,
    }
}

fn rgba(hex: u32) -> Rgba {
    Rgba {
        r: ((hex >> 16) & 0xff) as f32 / 255.,
        g: ((hex >> 8) & 0xff) as f32 / 255.,
        b: (hex & 0xff) as f32 / 255.,
        a: 1.,
    }
}

fn alpha(hex: u32, a: f32) -> Rgba {
    Rgba { a, ..rgba(hex) }
}

fn hsla(hex: u32, a: f32) -> Hsla {
    Hsla::from(alpha(hex, a))
}

/// Perceived brightness of a `0xRRGGBB` color (0 = black, 1 = white).
pub fn luminance(hex: u32) -> f32 {
    let r = ((hex >> 16) & 0xff) as f32 / 255.;
    let g = ((hex >> 8) & 0xff) as f32 / 255.;
    let b = (hex & 0xff) as f32 / 255.;
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

fn darken(hex: u32, amount: f32) -> u32 {
    let scale =
        |channel: u32| -> u32 { (channel as f32 * (1.0 - amount)).clamp(0.0, 255.0) as u32 };
    (scale((hex >> 16) & 0xff) << 16) | (scale((hex >> 8) & 0xff) << 8) | scale(hex & 0xff)
}

// --- Semantic text ---

/// Body text.
pub fn text() -> Rgba {
    rgba(current().ink)
}

/// Secondary text (>= 7:1): details, counts.
pub fn text_muted() -> Rgba {
    alpha(current().ink, 0.77)
}

/// Tertiary text (>= 4.5:1): column headers, captions.
pub fn text_subtle() -> Rgba {
    alpha(current().ink, 0.58)
}

/// Text of a control that can't be used.
pub fn text_disabled() -> Rgba {
    alpha(current().ink, 0.34)
}

// --- Semantic lines and fills ---

/// Hairlines: dividers and rest borders.
pub fn line() -> Rgba {
    alpha(current().ink, 0.08)
}

/// Lines that must be seen: outlined buttons, unchecked boxes.
pub fn line_strong() -> Rgba {
    alpha(current().ink, 0.16)
}

/// Under the pointer.
pub fn wash() -> Rgba {
    alpha(current().ink, 0.045)
}

/// Pressed, or the strong wash.
pub fn wash_strong() -> Rgba {
    alpha(current().ink, 0.08)
}

// --- Semantic signal ---

/// Accent: selection, primary buttons, progress.
pub fn signal() -> Rgba {
    rgba(current().signal)
}

/// Text and icons drawn on [`signal`].
pub fn on_signal() -> Rgba {
    rgba(current().on_signal)
}

/// Text and icons drawn on [`danger`].
pub fn on_danger() -> Rgba {
    rgba(current().on_danger)
}

/// Selected rows in the list.
pub fn list_selection() -> Rgba {
    alpha(current().signal, 0.20)
}

/// A primary button under the pointer.
pub fn accent_hover() -> Rgba {
    rgba(darken(current().signal, 0.06))
}

/// A primary button while pressed.
pub fn accent_pressed() -> Rgba {
    rgba(darken(current().signal, 0.12))
}

/// Destructive actions and errors.
pub fn danger() -> Rgba {
    rgba(current().danger)
}

fn danger_hover() -> Rgba {
    rgba(darken(current().danger, 0.06))
}

fn danger_active() -> Rgba {
    rgba(darken(current().danger, 0.12))
}

/// Success text (a finished package).
pub fn synced() -> Rgba {
    rgba(current().synced)
}

fn relative_luminance(hex: u32) -> f32 {
    let linear = |channel: u32| {
        let s = channel as f32 / 255.;
        if s <= 0.040_45 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear((hex >> 16) & 0xff)
        + 0.7152 * linear((hex >> 8) & 0xff)
        + 0.0722 * linear(hex & 0xff)
}

pub(crate) fn contrast_ratio(a: u32, b: u32) -> f32 {
    let (la, lb) = (relative_luminance(a), relative_luminance(b));
    if la > lb {
        (la + 0.05) / (lb + 0.05)
    } else {
        (lb + 0.05) / (la + 0.05)
    }
}

fn mix_color(a: u32, b: u32, t: f32) -> u32 {
    let channel = |shift: u32| {
        let ca = ((a >> shift) & 0xff) as f32;
        let cb = ((b >> shift) & 0xff) as f32;
        (ca + (cb - ca) * t).round().clamp(0.0, 255.0) as u32
    };
    (channel(16) << 16) | (channel(8) << 8) | channel(0)
}

fn tune_source_color(hex: u32, bg: u32) -> u32 {
    ensure_contrast(hex, bg, 4.5)
}

/// Mix `color` toward black or white (whichever contrasts with `bg`) until it
/// reaches `target` contrast against `bg`, in 5% steps from the original.
pub(crate) fn ensure_contrast(color: u32, bg: u32, target: f32) -> u32 {
    let mix_target = best_on(bg);
    let mut out = color;
    let mut step = 0u8;
    while contrast_ratio(out, bg) < target && step < 20 {
        step += 1;
        out = mix_color(color, mix_target, f32::from(step) * 0.05);
    }
    out
}

/// Black or white, whichever reads better on `bg`.
pub(crate) fn best_on(bg: u32) -> u32 {
    if contrast_ratio(0x00ff_ffff, bg) >= contrast_ratio(0x0000_0000, bg) {
        0x00ff_ffff
    } else {
        0x0000_0000
    }
}

/// Make a foreground/background pair reach `target` contrast: keep the pair
/// when it already passes, else swap the foreground to [`best_on`], else tune
/// the background away from the foreground.
pub(crate) fn ensure_pair(fg: u32, bg: u32, target: f32) -> (u32, u32) {
    if contrast_ratio(fg, bg) >= target {
        return (fg, bg);
    }
    let fg = best_on(bg);
    if contrast_ratio(fg, bg) >= target {
        return (fg, bg);
    }
    (fg, ensure_contrast(bg, fg, target))
}

/// A source accent color adjusted to keep readable contrast on the active card.
pub fn source_color(hex: u32) -> Rgba {
    rgba(tune_source_color(hex, current().card))
}

// --- Surfaces (over the glass backdrop) ---

/// Frame: top bar and window background behind the cards. Translucent so the
/// glass backdrop shows through the window.
pub fn frame() -> Rgba {
    let p = current();
    alpha(p.ground, p.frame_alpha)
}

/// Card surface: the sidebar, main area and log are separate cards. Slightly
/// translucent so the glass backdrop also tints the cards.
pub fn card() -> Rgba {
    let p = current();
    alpha(p.card, p.card_alpha)
}

/// Card outline.
pub fn card_border() -> Rgba {
    alpha(current().ink, 0.11)
}

/// Hairline between card sections.
pub fn divider() -> Rgba {
    alpha(current().ink, 0.09)
}

/// Floating surfaces: menus, dialogs. Opaque for readability over app content.
pub fn overlay() -> Rgba {
    rgba(current().overlay)
}

/// Backdrop behind a dialog.
pub fn veil() -> Rgba {
    alpha(0x0000_0000, 0.32)
}

/// Floating surfaces (dialog panels): a hairline, a contact shadow and a wide drop.
pub fn elev_dialog() -> Vec<BoxShadow> {
    vec![
        BoxShadow {
            color: line().into(),
            offset: point(px(0.), px(0.)),
            blur_radius: px(0.),
            spread_radius: px(1.),
            inset: false,
        },
        BoxShadow {
            color: alpha(0x0000_0000, 0.35).into(),
            offset: point(px(0.), px(2.)),
            blur_radius: px(6.),
            spread_radius: px(0.),
            inset: false,
        },
        BoxShadow {
            color: alpha(0x0000_0000, 0.45).into(),
            offset: point(px(0.), px(16.)),
            blur_radius: px(40.),
            spread_radius: px(0.),
            inset: false,
        },
    ]
}

// --- Type roles
//
// The app uses three text sizes only, expressed in rems against the
// 16 px root: captions/details, body text, and titles. At 100% they are
// 12, 13 and 15 px; the font size setting scales the window rem size so
// the three tiers grow and shrink together (see [`set_font_scale`]).

/// Font size for captions, details and helper values (12 px at 100%).
pub const FS_12: Rems = rems(0.75);
/// Font size for body text, rows and settings (13 px at 100%).
pub const FS_13: Rems = rems(0.8125);
/// Font size for dialog, preview and window titles (15 px at 100%).
pub const FS_15: Rems = rems(0.9375);

static FONT_SCALE: LazyLock<RwLock<f32>> = LazyLock::new(|| RwLock::new(1.0));

/// Current interface font scale (1.0 at 100%).
pub fn font_scale() -> f32 {
    match FONT_SCALE.read() {
        Ok(scale) => *scale,
        Err(e) => *e.into_inner(),
    }
}

/// Apply a font size percentage: scale the window rem size (which every
/// rem text size resolves against) and the gpui-kit base font sizes, so
/// library menus and dialogs scale with the app's own text.
pub fn set_font_scale(window: &mut Window, cx: &mut App, percent: u32) {
    let scale = (percent as f32 / 100.).clamp(0.8, 1.3);
    match FONT_SCALE.write() {
        Ok(mut guard) => *guard = scale,
        Err(e) => *e.into_inner() = scale,
    }
    window.set_rem_size(px(16.) * scale);
    Theme::update(cx, |theme| {
        theme.font_size = px(16.) * scale;
        theme.mono_font_size = px(12.) * scale;
    });
}

/// Dialog or preview title: 15 px semibold.
pub fn type_title<E: Styled>(el: E) -> E {
    el.text_size(FS_15)
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(text())
}

/// Card or toolbar heading: 13 px semibold, muted.
pub fn type_card_heading<E: Styled>(el: E) -> E {
    el.text_size(FS_13)
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(text_muted())
}

/// Section label in a sidebar, panel or settings group: 12 px semibold, muted.
pub fn type_panel_label<E: Styled>(el: E) -> E {
    el.text_size(FS_12)
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(text_muted())
}

/// Caption or hint: 12 px subtle.
pub fn type_caption<E: Styled>(el: E) -> E {
    el.text_size(FS_12).text_color(text_subtle())
}

/// Detail beside something: 12 px muted.
pub fn type_detail<E: Styled>(el: E) -> E {
    el.text_size(FS_12).text_color(text_muted())
}

/// Monospace log or command text: 12 px.
pub fn type_mono<E: Styled>(el: E) -> E {
    el.font_family("Cascadia Mono").text_size(FS_12)
}

// --- Sizes (4 px grid) ---

/// Top bar height.
pub const H_BAR: Pixels = px(48.);
/// Strip at the top of a card.
pub const H_CARD_HEAD: Pixels = px(38.);
/// Table column header height.
pub const H_TABLE_HEAD: Pixels = px(34.);
/// Standard list row height.
pub const H_ROW: Pixels = px(32.);
/// Tall settings row with a title and a hint: 56 px.
pub const H_ROW_TALL: Pixels = px(56.);
/// Standard control height.
pub const H_CTL: Pixels = px(32.);
/// Small control height (buttons in bars).
pub const H_CTL_SM: Pixels = px(26.);
/// Standard input field height: 2 rem, matching the default `gpui_kit`
/// input so field buttons line up and scale with the font size setting.
pub const H_FIELD: Rems = rems(2.);
/// Log card height.
pub const H_LOG: Pixels = px(196.);
/// Sidebar card width.
pub const SIDEBAR_W: Pixels = px(212.);
/// Sidebar width collapsed to an icon rail.
pub const SIDEBAR_RAIL_W: Pixels = px(56.);
/// Small control radius (checks, tiny buttons).
pub const R_4: Pixels = px(4.);
/// Control radius.
pub const R_8: Pixels = px(8.);
/// Card radius.
pub const R_CARD: Pixels = px(12.);
/// Floating surface radius.
pub const R_12: Pixels = px(12.);
/// Gap between cards and from the window edges.
pub const CARD_GAP: Pixels = px(4.);
/// Gap between list and table rows, so selected rows never touch.
pub const ROW_GAP: Pixels = px(4.);
/// Row padding, left and right.
pub const ROW_PAD_L: Pixels = px(12.);
pub const ROW_PAD_R: Pixels = px(16.);
/// Gap between columns.
pub const COL_GAP: Pixels = px(12.);

// --- Spacing (4 px grid) ---

/// Tight gap: stacked text lines inside one item, rows in a group.
pub const GAP_XS: Pixels = px(4.);
/// Small gap: icon to label, button groups, list gaps.
pub const GAP_SM: Pixels = px(8.);
/// Standard gap: columns, modal sections, toolbar groups.
pub const GAP_MD: Pixels = px(12.);
/// Large gap: roomy groups such as detail fields.
pub const GAP_LG: Pixels = px(16.);
/// Padding inside cards, card headers, toolbars and lists.
pub const CARD_PAD: Pixels = px(16.);
/// Padding inside modal panels, and gap between modal sections.
pub const MODAL_PAD: Pixels = px(20.);
/// Standard modal panel width: 27.5 rem (440 px at 100%). It scales with
/// the Appearance font size setting and caps at the window width.
pub const MODAL_W: Rems = rems(27.5);
/// Wide modal panel width for option forms: 30 rem (480 px at 100%).
pub const MODAL_W_WIDE: Rems = rems(30.);
/// Window-edge margin a modal keeps on small windows: panels cap at the
/// window size minus twice this value, so the veil stays visible around them.
pub const MODAL_MARGIN: Pixels = px(48.);
/// Inset of a row inside a bordered list.
pub const LIST_INSET: Pixels = px(4.);
/// Horizontal padding of a list row.
pub const LIST_ROW_PAD: Pixels = px(12.);
/// Height of a list inside a modal.
pub const MODAL_LIST_H: Pixels = px(300.);

/// Default interface font.
pub const DEFAULT_FONT: &str = "Segoe UI Variable Text";

/// Set the interface font family. `None` restores the built-in default.
pub fn set_font(cx: &mut App, family: Option<&str>) {
    let family = family.unwrap_or(DEFAULT_FONT).to_string();
    Theme::update(cx, |theme| {
        theme.font_family = family.into();
    });
}

/// Point the gpui-component theme at the active palette.
pub fn apply(cx: &mut App) {
    let p = current();
    let mode = if p.is_light() {
        ThemeMode::Light
    } else {
        ThemeMode::Dark
    };
    Theme::change(mode, None, cx);
    Theme::update(cx, |theme| {
        theme.font_family = DEFAULT_FONT.into();
        theme.mono_font_family = "Cascadia Mono".into();
        theme.font_size = px(16.) * font_scale();
        theme.mono_font_size = px(12.) * font_scale();
        theme.radius = R_8;
        theme.radius_lg = R_12;
        theme.window_radius = R_12;
        theme.shadow = false;
        theme.focus_ring = false;
    });
    apply_colors(cx, &p);
}

/// Update GPUI component colors after [`set_palette`], keeping font settings.
pub fn refresh(cx: &mut App) {
    let p = current();
    apply_colors(cx, &p);
}

fn apply_colors(cx: &mut App, p: &Palette) {
    Theme::update(cx, |theme| {
        let c = &mut theme.colors;
        c.background = hsla(p.ground, 0.);
        c.foreground = hsla(p.ink, 1.);
        c.border = hsla(p.ink, 0.08);
        c.input = hsla(p.ink, 0.08);
        c.muted = hsla(p.ink, 0.045);
        c.muted_foreground = hsla(p.ink, 0.58);
        c.accent = hsla(p.ink, 0.08);
        c.accent_foreground = hsla(p.ink, 1.);
        c.primary = hsla(p.signal, 1.);
        c.primary_foreground = hsla(p.on_signal, 1.);
        c.primary_hover = Hsla::from(accent_hover());
        c.primary_active = Hsla::from(accent_pressed());
        c.secondary = hsla(p.ink, 0.045);
        c.secondary_foreground = hsla(p.ink, 1.);
        c.secondary_hover = hsla(p.ink, 0.08);
        c.secondary_active = hsla(p.ink, 0.08);
        c.danger = hsla(p.danger, 1.);
        c.danger_foreground = hsla(p.on_danger, 1.);
        c.danger_hover = Hsla::from(danger_hover());
        c.danger_active = Hsla::from(danger_active());
        c.popover = hsla(p.overlay, 1.);
        c.popover_foreground = hsla(p.ink, 1.);
        c.title_bar = hsla(p.ground, 0.5);
        c.title_bar_border = hsla(p.ink, 0.08);
        c.list = hsla(p.card, 0.);
        c.list_hover = hsla(p.ink, 0.045);
        c.list_active = hsla(p.signal, 0.20);
        c.list_active_border = hsla(p.signal, 0.55);
        c.list_even = hsla(p.card, 0.);
        c.list_head = hsla(p.card, 0.);
        c.selection = hsla(p.signal, 0.28);
        c.ring = hsla(p.signal, 0.55);
        c.caret = hsla(p.ink, 1.);
        c.scrollbar = hsla(p.ink, 0.);
        c.scrollbar_thumb = hsla(p.ink, 0.22);
        c.scrollbar_thumb_hover = hsla(p.ink, 0.36);
        c.overlay = hsla(0x0000_0000, 0.32);
        c.progress_bar = hsla(p.signal, 1.);
        c.link = hsla(p.signal, 1.);
        c.link_hover = Hsla::from(accent_hover());
        c.table = hsla(p.card, 0.);
        c.table_hover = hsla(p.ink, 0.045);
        c.table_active = hsla(p.signal, 0.20);
        c.table_active_border = hsla(p.signal, 0.55);
        c.table_head = hsla(p.card, 0.);
        c.table_head_foreground = hsla(p.ink, 0.58);
        c.table_row_border = hsla(p.ink, 0.08);
        c.table_even = hsla(p.card, 0.);
        // Slider fill follows the accent; the thumb is a card-surface disc
        // on it, so it stays visible in every theme (the gpui-kit defaults
        // are a near-black thumb in light themes).
        theme.tokens.slider_bar = hsla(p.signal, 1.).into();
        theme.tokens.slider_thumb = hsla(p.card, 1.).into();
    });
}

/// Default button styles.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ButtonKind {
    /// Outlined in `line_strong`.
    Standard,
    /// Filled with the accent.
    Primary,
    /// Filled with the danger color.
    Danger,
    /// Filled, greyed out and inert.
    Disabled,
    /// No outline or fill, for buttons inside a toolbar group.
    Quiet,
    /// Quiet but greyed out and inert, for disabled buttons in a toolbar group.
    QuietDisabled,
    /// Segment of an action badge group: keeps the standard look (hover
    /// wash) but drops its own border and radius for the group's outline.
    JoinedStandard,
    /// Action-group segment filled with the accent (see above).
    JoinedPrimary,
    /// Action-group segment filled with the danger color (see above).
    JoinedDanger,
    /// Action-group segment greyed out and inert (see above).
    JoinedDisabled,
}

/// Shared size and radius for a toolbar button.
fn button_base(id: impl Into<ElementId>, kind: ButtonKind) -> Stateful<Div> {
    let quiet = matches!(kind, ButtonKind::Quiet | ButtonKind::QuietDisabled);
    // Group segments (quiet or joined) take the group's shared radius
    // instead of their own; joined segments keep the wider action padding.
    let square = matches!(
        kind,
        ButtonKind::Quiet
            | ButtonKind::QuietDisabled
            | ButtonKind::JoinedStandard
            | ButtonKind::JoinedPrimary
            | ButtonKind::JoinedDanger
            | ButtonKind::JoinedDisabled
    );
    div()
        .id(id)
        .h(H_CTL_SM)
        .px(if quiet { px(8.) } else { px(12.) })
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded(if square { px(0.) } else { R_8 })
        .whitespace_nowrap()
        .text_size(rems(0.75))
}

/// Icon color that matches a button kind.
fn button_icon_color(kind: ButtonKind) -> Rgba {
    match kind {
        ButtonKind::Primary | ButtonKind::JoinedPrimary => on_signal(),
        ButtonKind::Danger | ButtonKind::JoinedDanger => on_danger(),
        ButtonKind::Disabled | ButtonKind::QuietDisabled | ButtonKind::JoinedDisabled => {
            text_disabled()
        }
        ButtonKind::Standard | ButtonKind::Quiet | ButtonKind::JoinedStandard => text(),
    }
}

/// Apply the fill, outline, hover, and text styles of a button kind.
fn style_button(el: Stateful<Div>, kind: ButtonKind) -> Stateful<Div> {
    match kind {
        ButtonKind::Primary | ButtonKind::JoinedPrimary => el
            .cursor_pointer()
            .bg(signal())
            .text_color(on_signal())
            .hover(|s| s.bg(accent_hover()))
            .active(|s| s.bg(accent_pressed())),
        ButtonKind::Danger | ButtonKind::JoinedDanger => el
            .cursor_pointer()
            .bg(danger())
            .text_color(on_danger())
            .hover(|s| s.bg(danger_hover()))
            .active(|s| s.bg(danger_active())),
        ButtonKind::Disabled | ButtonKind::JoinedDisabled => el
            .bg(alpha(current().ink, 0.10))
            .text_color(text_disabled()),
        ButtonKind::Standard => el
            .cursor_pointer()
            .border_1()
            .border_color(line_strong())
            .text_color(text())
            .hover(|s| s.bg(wash()))
            .active(|s| s.bg(wash_strong())),
        ButtonKind::Quiet | ButtonKind::JoinedStandard => el
            .cursor_pointer()
            .text_color(text())
            .hover(|s| s.bg(wash_strong()))
            .active(|s| s.bg(wash_strong())),
        ButtonKind::QuietDisabled => el.text_color(text_disabled()),
    }
}

/// A small button: 26 px high, 12 px text, radius 8.
pub fn button(id: impl Into<ElementId>, label: &str, kind: ButtonKind) -> Stateful<Div> {
    let el = button_base(id, kind).child(label.to_owned());
    style_button(el, kind)
}

/// A form field button: the same height as a standard input ([`H_FIELD`]),
/// with rem padding and text so it scales with the font size setting.
/// Use it beside an input field, never in a toolbar.
pub fn field_button(id: impl Into<ElementId>, label: &str, kind: ButtonKind) -> Stateful<Div> {
    let el = div()
        .id(id)
        .h(H_FIELD)
        .px(rems(0.75))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded(R_8)
        .whitespace_nowrap()
        .text_size(rems(0.75))
        .child(label.to_owned());
    style_button(el, kind)
}

/// A small button with an icon before the label.
pub fn button_with_icon(
    id: impl Into<ElementId>,
    icon: impl Into<Icon>,
    label: &str,
    kind: ButtonKind,
) -> Stateful<Div> {
    let el = button_base(id, kind)
        .gap(GAP_SM)
        .child(
            Icon::new(icon)
                .size(px(14.))
                .flex_none()
                .text_color(button_icon_color(kind)),
        )
        .child(label.to_owned());
    style_button(el, kind)
}

/// A square icon-only button, matching [`button_with_icon`] height and state.
pub fn button_icon(
    id: impl Into<ElementId>,
    icon: impl Into<Icon>,
    kind: ButtonKind,
) -> Stateful<Div> {
    let el = button_base(id, kind).px(px(0.)).w(H_CTL_SM).child(
        Icon::new(icon)
            .size(px(14.))
            .flex_none()
            .text_color(button_icon_color(kind)),
    );
    style_button(el, kind)
}

/// Visual state of a checkbox.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum CheckState {
    Unchecked,
    Checked,
    /// Some, not all, of the items are selected.
    Indeterminate,
}

/// A checkbox: 16 px box, radius 4, accent fill with a dark check.
pub fn checkbox(id: impl Into<ElementId>, checked: bool) -> Stateful<Div> {
    checkbox_state(
        id,
        if checked {
            CheckState::Checked
        } else {
            CheckState::Unchecked
        },
    )
}

/// A checkbox that also shows the partial (minus) state.
pub fn checkbox_state(id: impl Into<ElementId>, state: CheckState) -> Stateful<Div> {
    let base = div()
        .id(id)
        .size(px(16.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(4.));
    match state {
        CheckState::Checked => base.bg(signal()).border_1().border_color(signal()).child(
            Icon::new(IconName::Check)
                .size(px(11.))
                .text_color(on_signal()),
        ),
        CheckState::Indeterminate => base.bg(signal()).border_1().border_color(signal()).child(
            Icon::new(IconName::Minus)
                .size(px(11.))
                .text_color(on_signal()),
        ),
        CheckState::Unchecked => base
            .border_1()
            .border_color(line_strong())
            .hover(|s| s.bg(wash())),
    }
}

/// A 6 px progress bar: accent fill on a faint ink track.
pub fn progress(frac: f32, width: Pixels) -> Div {
    let frac = frac.clamp(0., 1.);
    let fill = width * frac;
    div()
        .w(width)
        .h(px(6.))
        .flex_none()
        .rounded(px(999.))
        .bg(alpha(current().ink, 0.10))
        .child(div().h_full().w(fill).rounded(px(999.)).bg(signal()))
}

#[cfg(test)]
mod tests {
    use super::{Palette, contrast_ratio, hsl_of, tune_source_color};

    #[test]
    fn derived_data_colors_follow_the_theme_anchors() {
        let orange = Palette::derive_data_colors(0x00fb_923c, 0x00f0_7a8c, 0x006c_cb5f, false);
        assert!(orange.iter().all(|color| *color != 0), "{orange:06x?}");
        // Code sits opposite the orange signal: a blue-family hue.
        let (code_hue, _, _) = hsl_of(orange[0]);
        assert!(
            (0.45..0.75).contains(&code_hue),
            "code hue {code_hue} for orange signal"
        );
        // A blue-accent theme shifts the data palette with it.
        let blue = Palette::derive_data_colors(0x0033_66ff, 0x00f0_7a8c, 0x006c_cb5f, false);
        assert_ne!(orange[0], blue[0]);
        // Light themes derive darker slots than dark themes.
        let light = Palette::derive_data_colors(0x00fb_923c, 0x00f0_7a8c, 0x006c_cb5f, true);
        assert_ne!(orange, light);
        // System (index 3) and Other (index 10) must not collapse
        // into the same grey.
        assert_ne!(orange[3], orange[10]);
        // The built-in palettes carry a full derived set.
        assert!(Palette::default().data_colors.iter().all(|c| *c != 0));
        assert!(Palette::light_default().data_colors.iter().all(|c| *c != 0));
    }

    #[test]
    fn source_colors_keep_contrast_on_light_and_dark_cards() {
        let bases = [
            0x0060_cdff,
            0x006c_cb5f,
            0x00d1_6cdb,
            0x00f2_c661,
            0x00f0_7a8c,
            0x009a_a0ff,
        ];
        for bg in [0x001e_1f22, 0x00f7_f7f8] {
            for base in bases {
                let color = tune_source_color(base, bg);
                assert!(contrast_ratio(color, bg) >= 4.49);
            }
        }
    }
}
