//! Settings Appearance page: colour scheme, theme picker, glass, and font.

use super::{PergoApp, section};
use crate::ui::backdrop::{self, BackdropMode};
use crate::ui::theme::{self, ButtonKind};
use crate::ui::themes::{self, ThemeEntry};
use crate::ui::widgets::{icon_button, search_box, section_label, truncated_text};
use gpui_kit::assets::IconName as AssetIconName;
use gpui_kit::component::input::Input;
use gpui_kit::component::slider::Slider;
use gpui_kit::component::{Icon, IconName};
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;
use pergo_core::base::config::{BackdropMaterial, ColorScheme};

fn rgba_of(hex: u32, alpha: f32) -> gpui::Rgba {
    gpui::Rgba {
        r: ((hex >> 16) & 0xff) as f32 / 255.,
        g: ((hex >> 8) & 0xff) as f32 / 255.,
        b: (hex & 0xff) as f32 / 255.,
        a: alpha,
    }
}

/// Wrap width each theme card starts from; cards grow from this basis so
/// every row fills the full width of the search box above the grid.
const THEME_CARD_BASIS: f32 = 184.;

/// Skeleton cards shown while the theme list loads: same shell and
/// proportions as a real card, so nothing shifts when the real cards land.
const THEME_SKELETON_COUNT: usize = 6;

/// Everything one theme picker card needs to render and apply.
struct ThemeCardSpec {
    label: String,
    detail: String,
    swatches: Vec<Option<(u32, u32)>>,
    active: bool,
    imported: Option<ThemeEntry>,
    entries: Vec<ThemeEntry>,
}

impl PergoApp {
    fn scheme_card(&self, scheme: ColorScheme, cx: &mut Context<Self>) -> Stateful<Div> {
        let active = self.config.color_scheme == scheme;
        let (label, icon) = match scheme {
            ColorScheme::System => ("System", AssetIconName::Monitor),
            ColorScheme::Light => ("Light", AssetIconName::Sun),
            ColorScheme::Dark => ("Dark", AssetIconName::Moon),
        };
        let bar = |dark: bool, w: f32| {
            div()
                .w(px(w))
                .h(px(6.))
                .rounded(px(3.))
                .flex_none()
                .bg(if dark {
                    rgba_of(0x00ff_ffff, 0.16)
                } else {
                    rgba_of(0x0000_0000, 0.10)
                })
        };
        let preview = |dark: bool| {
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(6.))
                .p(px(8.))
                .bg(if dark {
                    rgba_of(0x0017_171c, 1.0)
                } else {
                    rgba_of(0x00f4_f4f5, 1.0)
                })
                .child(bar(dark, 52.))
                .child(bar(dark, 34.))
                .child(bar(dark, 44.))
        };
        // The overflow clip is rectangular, so the preview fills carry the
        // frame's top-corner radius themselves instead of painting square
        // over the rounded border corners.
        let preview_row = match scheme {
            ColorScheme::System => div()
                .flex()
                .flex_1()
                .child(preview(false).rounded_tl(theme::R_8))
                .child(preview(true).rounded_tr(theme::R_8)),
            ColorScheme::Light => div()
                .flex()
                .flex_1()
                .child(preview(false).rounded_tl(theme::R_8).rounded_tr(theme::R_8)),
            ColorScheme::Dark => div()
                .flex()
                .flex_1()
                .child(preview(true).rounded_tl(theme::R_8).rounded_tr(theme::R_8)),
        };
        div()
            .id(SharedString::from(format!("scheme-{label}")))
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(theme::GAP_SM)
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, window, cx| {
                this.set_color_scheme(scheme, window, cx);
            }))
            .child(
                div()
                    .h(px(76.))
                    .flex_none()
                    .rounded(theme::R_8)
                    .border_1()
                    .border_color(if active {
                        theme::signal()
                    } else {
                        theme::line()
                    })
                    .overflow_hidden()
                    .child(preview_row),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(theme::GAP_XS)
                    .child(
                        Icon::new(icon)
                            .size(px(13.))
                            .flex_none()
                            .text_color(theme::text_muted()),
                    )
                    .child(
                        div()
                            .text_size(rems(0.75))
                            .text_color(theme::text_muted())
                            .child(label),
                    ),
            )
    }

    fn swatch_circle(swatch: Option<(u32, u32)>) -> Div {
        let (ground, signal) = swatch.unwrap_or((0x0080_8080, 0x0080_8080));
        div()
            .size(px(40.))
            .flex_none()
            .rounded(px(999.))
            .border_1()
            .border_color(theme::line_strong())
            .bg(rgba_of(ground, 1.0))
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .size(px(14.))
                    .flex_none()
                    .rounded(px(999.))
                    .bg(rgba_of(signal, 1.0)),
            )
    }

    fn theme_card(id: SharedString, spec: ThemeCardSpec, cx: &mut Context<Self>) -> Div {
        let ThemeCardSpec {
            label,
            detail,
            swatches,
            active,
            imported,
            entries,
        } = spec;
        let mut circles = div().flex().items_center().gap(px(-8.));
        for swatch in swatches {
            circles = circles.child(Self::swatch_circle(swatch));
        }
        let mut card = div()
            .id(id)
            .w_full()
            .h_full()
            .flex()
            .flex_col()
            .gap(theme::GAP_SM)
            .p(theme::GAP_MD)
            .rounded(theme::R_8)
            .border_1()
            .border_color(if active {
                theme::signal()
            } else {
                theme::line()
            })
            .bg(theme::wash())
            .cursor_pointer()
            .hover(|s| s.bg(theme::wash_strong()))
            .on_click(cx.listener(move |this, _, window, cx| {
                if entries.is_empty() {
                    this.select_default_themes(window, cx);
                } else {
                    this.apply_theme_entries(&entries, window, cx);
                }
            }))
            .child(circles)
            .child(
                truncated_text(
                    SharedString::from(format!("theme-card-name-{label}")),
                    label.clone(),
                )
                .text_size(rems(0.8125))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme::text()),
            )
            .child(
                truncated_text(
                    SharedString::from(format!("theme-card-detail-{label}")),
                    detail,
                )
                .text_size(rems(0.75))
                .text_color(theme::text_subtle()),
            );
        if let Some(entry) = imported {
            card = card.child(
                div().absolute().top(px(6.)).right(px(6.)).child(
                    icon_button(
                        SharedString::from(format!("theme-delete-{}", entry.name)),
                        AssetIconName::Trash,
                        "Delete imported theme",
                        true,
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.delete_imported_theme(&entry, window, cx);
                    })),
                ),
            );
        }
        Self::theme_card_wrapper().child(card)
    }

    /// Flex shell shared by theme cards and their skeletons: starts at
    /// [`THEME_CARD_BASIS`], then grows/shrinks so each wrapped row fills
    /// the grid width instead of leaving a blank tail.
    fn theme_card_wrapper() -> Div {
        div()
            .relative()
            .flex_grow(1.)
            .flex_shrink(1.)
            .flex_basis(px(THEME_CARD_BASIS))
            .min_w(px(THEME_CARD_BASIS))
    }

    fn theme_card_skeleton(id: SharedString) -> Div {
        let mut circles = div().flex().items_center().gap(px(-8.));
        for _ in 0..2 {
            circles = circles.child(
                div()
                    .size(px(40.))
                    .flex_none()
                    .rounded(px(999.))
                    .border_1()
                    .border_color(theme::line_strong())
                    .bg(theme::wash_strong()),
            );
        }
        let bar = |width: f32| {
            div()
                .h(px(12.) * theme::font_scale())
                .w(px(width))
                .flex_none()
                .rounded(px(999.))
                .bg(theme::wash_strong())
        };
        let card = div()
            .id(id)
            .w_full()
            .h_full()
            .flex()
            .flex_col()
            .gap(theme::GAP_SM)
            .p(theme::GAP_MD)
            .rounded(theme::R_8)
            .border_1()
            .border_color(theme::line())
            .bg(theme::wash())
            .child(circles)
            .child(bar(96.))
            .child(bar(128.));
        Self::theme_card_wrapper().child(card)
    }

    pub(super) fn render_settings_appearance(
        &self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let transparency = backdrop::transparency_enabled();
        let mode = backdrop::select_mode(backdrop::os_build(), self.config.backdrop, transparency);
        // What DWM actually accepted last time this window was styled; it
        // falls back to solid when the system backdrop is rejected.
        let applied = self.backdrop.applied_mode().unwrap_or(mode);
        let backdrop_detail = if !transparency {
            "Windows transparency is off, so panels are solid.".to_string()
        } else if applied != mode && !applied.shows_backdrop() {
            "Glass is unavailable on this system, so panels are solid.".to_string()
        } else {
            match mode {
                BackdropMode::Acrylic => {
                    "Blurs the windows behind the panels. Glassiest look, but uses more GPU."
                        .to_string()
                }
                BackdropMode::Mica => {
                    "Tints with the wallpaper only, no blur. Fast, but subtler on dark wallpapers."
                        .to_string()
                }
                BackdropMode::LegacyAcrylic => {
                    "Windows 10 acrylic blur. Mica needs Windows 11 22H2 or later.".to_string()
                }
                BackdropMode::Solid => format!(
                    "Glass needs Windows 11 22H2 or later (this PC has build {}). Panels are solid here.",
                    backdrop::os_build()
                ),
            }
        };
        let glass_detail = if applied.shows_backdrop() {
            "How translucent the panels are over the glass. 100% is solid."
        } else {
            "Panels stay solid while the backdrop is off."
        };
        let light_default = theme::Palette::light_default();
        let dark_default = theme::Palette::default();
        let builtin_active = self.config.theme_light.is_none() && self.config.theme_dark.is_none();
        let mut grid =
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .gap(theme::GAP_MD)
                .child(Self::theme_card(
                    "theme-card-builtin".into(),
                    ThemeCardSpec {
                        label: themes::DEFAULT_THEME_NAME.to_string(),
                        detail: "Built in · Light + Dark".to_string(),
                        swatches: vec![
                            Some((light_default.ground, light_default.signal)),
                            Some((dark_default.ground, dark_default.signal)),
                        ],
                        active: builtin_active,
                        imported: None,
                        entries: Vec::new(),
                    },
                    cx,
                ));
        let query = self.theme_query.trim().to_lowercase();
        let groups = themes::theme_groups(&self.themes);
        for group in &groups {
            let matches = query.is_empty()
                || super::super::table::contains_ci(&group.label, &query)
                || group.light.as_ref().is_some_and(|e| {
                    super::super::table::contains_ci(&e.name, &query)
                        || super::super::table::contains_ci(&e.detail, &query)
                })
                || group.dark.as_ref().is_some_and(|e| {
                    super::super::table::contains_ci(&e.name, &query)
                        || super::super::table::contains_ci(&e.detail, &query)
                });
            if !matches {
                continue;
            }
            let mut entries: Vec<ThemeEntry> = Vec::new();
            let mut swatches: Vec<Option<(u32, u32)>> = Vec::new();
            let mut imported: Option<ThemeEntry> = None;
            let mut variants: Vec<&str> = Vec::new();
            if let Some(light) = &group.light {
                swatches.push(light.swatch);
                variants.push("Light");
                entries.push(light.clone());
            }
            if let Some(dark) = &group.dark {
                swatches.push(dark.swatch);
                variants.push("Dark");
                entries.push(dark.clone());
            }
            for other in &group.other {
                swatches.push(other.swatch);
                entries.push(other.clone());
            }
            if let Some(first) = entries.first() {
                let is_imported = first.detail == "Imported";
                if is_imported {
                    imported = entries.first().cloned();
                }
            }
            let detail = format!(
                "{} · {}",
                entries
                    .first()
                    .map_or_else(String::new, |e| e.detail.clone()),
                if variants.is_empty() {
                    "Theme".to_string()
                } else {
                    variants.join(" + ")
                }
            );
            let light_path = self.config.theme_light.as_deref();
            let dark_path = self.config.theme_dark.as_deref();
            let slot_matches = |entry: &ThemeEntry| {
                let path = entry.path.to_string_lossy();
                light_path == Some(path.as_ref()) || dark_path == Some(path.as_ref())
            };
            let active = entries.iter().any(slot_matches)
                && (group.light.is_none()
                    || group
                        .light
                        .as_ref()
                        .is_some_and(|e| light_path == Some(e.path.to_string_lossy().as_ref())))
                && (group.dark.is_none()
                    || group
                        .dark
                        .as_ref()
                        .is_some_and(|e| dark_path == Some(e.path.to_string_lossy().as_ref())));
            grid = grid.child(Self::theme_card(
                SharedString::from(format!("theme-card-{}", group.label)),
                ThemeCardSpec {
                    label: group.label.clone(),
                    detail,
                    swatches,
                    active,
                    imported,
                    entries,
                },
                cx,
            ));
        }
        if self.themes_loading && self.themes.is_empty() {
            for idx in 0..THEME_SKELETON_COUNT {
                grid = grid.child(Self::theme_card_skeleton(SharedString::from(format!(
                    "theme-card-skeleton-{idx}"
                ))));
            }
        }
        let search_box = search_box(&self.theme_filter, !self.theme_query.is_empty());
        let mut interface_rows = Vec::new();
        interface_rows.push(
            div()
                .h(theme::H_ROW_TALL)
                .flex_none()
                .flex()
                .items_center()
                .gap(theme::GAP_SM)
                .px(theme::LIST_ROW_PAD)
                .border_b_1()
                .border_color(theme::line())
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(theme::GAP_XS)
                        .child(
                            div()
                                .text_size(rems(0.8125))
                                .text_color(theme::text())
                                .child("Glass material"),
                        )
                        .child(
                            div()
                                .text_size(rems(0.75))
                                .text_color(theme::text_muted())
                                .child(backdrop_detail),
                        ),
                )
                .child(self.backdrop_button(BackdropMaterial::Acrylic, "Acrylic", cx))
                .child(self.backdrop_button(BackdropMaterial::Mica, "Mica", cx))
                .into_any_element(),
        );
        interface_rows.push(
            div()
                .h(theme::H_ROW_TALL)
                .flex_none()
                .flex()
                .items_center()
                .gap(theme::GAP_SM)
                .px(theme::LIST_ROW_PAD)
                .border_b_1()
                .border_color(theme::line())
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(theme::GAP_XS)
                        .child(
                            div()
                                .text_size(rems(0.8125))
                                .text_color(theme::text())
                                .child("Glass opacity"),
                        )
                        .child(
                            div()
                                .text_size(rems(0.75))
                                .text_color(theme::text_muted())
                                .child(glass_detail),
                        ),
                )
                .child(
                    theme::button_icon("glass-minus", AssetIconName::Minus, ButtonKind::Standard)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.step_glass_opacity(-5, window, cx);
                        })),
                )
                .child(
                    div()
                        .w(px(76.))
                        .h(px(28.))
                        .flex_none()
                        .px(px(8.))
                        .flex()
                        .items_center()
                        .gap(px(2.))
                        .rounded(theme::R_8)
                        .bg(theme::wash())
                        .border_1()
                        .border_color(theme::line())
                        .child(
                            div().flex_1().min_w_0().child(
                                Input::new(&self.glass_input)
                                    .appearance(false)
                                    .bordered(false)
                                    .h_full()
                                    .px(px(0.))
                                    .text_size(rems(0.75)),
                            ),
                        )
                        .child(
                            div()
                                .flex_none()
                                .text_size(rems(0.75))
                                .text_color(theme::text_subtle())
                                .child("%"),
                        ),
                )
                .child(
                    theme::button_icon("glass-plus", AssetIconName::Plus, ButtonKind::Standard)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.step_glass_opacity(5, window, cx);
                        })),
                )
                .into_any_element(),
        );
        interface_rows.push(
            div()
                .id("set-font")
                .h(theme::H_ROW)
                .flex_none()
                .flex()
                .items_center()
                .gap(theme::GAP_SM)
                .px(theme::LIST_ROW_PAD)
                .cursor_pointer()
                .hover(|s| s.bg(theme::wash_strong()))
                .on_click(cx.listener(|this, _, window, cx| this.toggle_font_picker(window, cx)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(rems(0.8125))
                        .text_color(theme::text())
                        .child("Font"),
                )
                .child(
                    truncated_text("set-font-value", self.current_font())
                        .flex_none()
                        .max_w(px(180.))
                        .text_size(rems(0.75))
                        .text_color(theme::text_muted()),
                )
                .child(
                    Icon::new(if self.font_expanded {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronRight
                    })
                    .size(px(14.))
                    .text_color(theme::text_subtle()),
                )
                .into_any_element(),
        );
        if self.font_expanded {
            interface_rows.push(
                div()
                    .flex_none()
                    .px(theme::LIST_ROW_PAD)
                    .pt(theme::GAP_MD)
                    .pb(theme::GAP_MD)
                    .border_t_1()
                    .border_color(theme::line())
                    .child(self.render_font_picker(cx))
                    .into_any_element(),
            );
        }
        interface_rows.push(
            div()
                .min_h(theme::H_ROW_TALL)
                .flex_none()
                .flex()
                .items_center()
                .gap(theme::GAP_SM)
                .px(theme::LIST_ROW_PAD)
                .py(theme::GAP_SM)
                .border_t_1()
                .border_color(theme::line())
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(theme::GAP_XS)
                        .child(
                            div()
                                .text_size(theme::FS_13)
                                .text_color(theme::text())
                                .child("Font size"),
                        )
                        .child(
                            div()
                                .text_size(theme::FS_12)
                                .text_color(theme::text_muted())
                                .child("Scales interface text. Default 100%."),
                        ),
                )
                .child(
                    div()
                        .w(px(208.))
                        .flex_none()
                        .flex()
                        .flex_col()
                        .gap(theme::GAP_XS)
                        .child(Slider::new(&self.font_size_slider).w_full())
                        .child({
                            // Ticks at every stop (80..130 by 10, matching the
                            // slider's step). Labelled stops get taller ticks.
                            // Centers follow the slider geometry: the thumb
                            // center sits at (value - 80) / 50 of the 208px
                            // track width, extremes included.
                            let center = |value: f32| 208. * (value - 80.) / 50.;
                            div().relative().w_full().h(px(6.)).children(
                                [80., 90., 100., 110., 120., 130.].into_iter().map(|value| {
                                    let labelled = matches!(value as u32, 80 | 100 | 130);
                                    div()
                                        .absolute()
                                        .top(px(0.))
                                        .left(px(center(value) - 0.5))
                                        .w(px(1.))
                                        .h(px(if labelled { 6. } else { 4. }))
                                        .bg(theme::text_subtle())
                                }),
                            )
                        })
                        .child({
                            // Only the extremes and the 100% default are
                            // labelled. The 100% label centers on its tick;
                            // the extreme labels align to the track ends so
                            // they never spill outside the settings row.
                            let center = |value: f32| 208. * (value - 80.) / 50.;
                            div()
                                .relative()
                                .w_full()
                                .h(px(16.) * theme::font_scale())
                                .children(
                                    [(80., "80%"), (100., "100%"), (130., "130%")]
                                        .into_iter()
                                        .enumerate()
                                        .map(|(index, (value, label))| {
                                            let base = div()
                                                .absolute()
                                                .top(px(0.))
                                                .w(px(40.))
                                                .text_size(theme::FS_12)
                                                .text_color(theme::text_subtle());
                                            match index {
                                                0 => base.left(px(0.)).child(label),
                                                1 => base
                                                    .left(px(center(value) - 20.))
                                                    .flex()
                                                    .justify_center()
                                                    .child(label),
                                                _ => base
                                                    .left(px(208. - 40.))
                                                    .flex()
                                                    .justify_end()
                                                    .child(label),
                                            }
                                        }),
                                )
                        }),
                )
                .child(
                    div()
                        .w(px(72.))
                        .h(px(28.))
                        .flex_none()
                        .px(px(8.))
                        .flex()
                        .items_center()
                        .gap(px(2.))
                        .rounded(theme::R_8)
                        .bg(theme::wash())
                        .border_1()
                        .border_color(theme::line())
                        .child(
                            div().flex_1().min_w_0().child(
                                Input::new(&self.font_scale_input)
                                    .appearance(false)
                                    .bordered(false)
                                    .h_full()
                                    .px(px(0.))
                                    .text_size(theme::FS_12),
                            ),
                        )
                        .child(
                            div()
                                .flex_none()
                                .text_size(theme::FS_12)
                                .text_color(theme::text_subtle())
                                .child("%"),
                        ),
                )
                .into_any_element(),
        );
        let mut page = div()
            .flex()
            .flex_col()
            .gap(theme::GAP_LG)
            .child(section_label("Colour scheme"))
            .child(
                div()
                    .flex()
                    .gap(theme::GAP_MD)
                    .child(self.scheme_card(ColorScheme::System, cx))
                    .child(self.scheme_card(ColorScheme::Light, cx))
                    .child(self.scheme_card(ColorScheme::Dark, cx)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(theme::GAP_SM)
                    .child(div().flex_1().child(section_label("Themes")))
                    .child(theme::button_with_icon(
                        "theme-import",
                        AssetIconName::Plus,
                        "Add theme",
                        ButtonKind::Standard,
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.import_theme_file(window, cx);
                    }))),
            )
            .child(
                div()
                    .text_size(rems(0.75))
                    .text_color(theme::text_muted())
                    .child(
                        "Themes come in light and dark variants. Picking a pair fills both slots. The active one follows the colour scheme above.",
                    ),
            )
            .child(search_box)
            .child(grid);
        if let Some(error) = &self.theme_error {
            page = page.child(
                div()
                    .text_size(rems(0.75))
                    .text_color(theme::danger())
                    .child(error.clone()),
            );
        }
        page.child(section("Interface", interface_rows))
    }
}
