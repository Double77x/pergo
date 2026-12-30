//! Settings theme, colour scheme, backdrop, and theme import actions.

use super::PergoApp;
use crate::ui::dialogs::{open_theme_dialog, window_hwnd};
use crate::ui::theme::{self, ButtonKind};
use crate::ui::themes::{self, ThemeEntry};
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;
use pergo_core::base::config::{BackdropMaterial, ColorScheme};
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::Duration;

impl PergoApp {
    pub(super) fn set_color_scheme(
        &mut self,
        scheme: ColorScheme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.config.color_scheme = scheme;
        self.config.save();
        self.apply_effective_palette(window, cx);
        self.sync_glass_input(window, cx);
        cx.notify();
    }

    pub(super) fn set_backdrop_material(
        &mut self,
        material: BackdropMaterial,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.config.backdrop == material {
            return;
        }
        self.config.backdrop = material;
        self.config.save();
        self.apply_effective_palette(window, cx);
        cx.notify();
    }

    pub(super) fn backdrop_button(
        &self,
        material: BackdropMaterial,
        label: &'static str,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let active = self.config.backdrop == material;
        let kind = if active {
            ButtonKind::Primary
        } else {
            ButtonKind::Standard
        };
        let id = match material {
            BackdropMaterial::Mica => "backdrop-mica",
            BackdropMaterial::Acrylic => "backdrop-acrylic",
        };
        theme::button(id, label, kind).on_click(cx.listener(move |this, _, window, cx| {
            this.set_backdrop_material(material, window, cx);
        }))
    }

    /// Push the effective glass opacity percent into the input field.
    pub(super) fn sync_glass_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pct = themes::glass_opacity_percent(&self.config).to_string();
        self.glass_input
            .update(cx, |state, cx| state.set_value(&pct, window, cx));
    }

    /// Handle edits to the glass opacity field. Keystrokes apply only when
    /// they land in range (20..=100); Enter/blur commits with clamping and
    /// rewrites the field with the applied value.
    pub(in crate::gui) fn on_glass_text_changed(
        &mut self,
        text: &str,
        commit: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let parsed = text.trim().trim_end_matches('%').trim().parse::<i32>();
        let Ok(pct) = parsed else {
            if commit {
                self.sync_glass_input(window, cx);
            }
            return;
        };
        let clamped = pct.clamp(20, 100);
        if !commit && pct != clamped {
            return;
        }
        let value = clamped as f32 / 100.;
        if self.config.glass_opacity != Some(value) {
            self.config.glass_opacity = Some(value);
            self.config.save();
            self.apply_effective_palette(window, cx);
        }
        if commit {
            self.sync_glass_input(window, cx);
        }
        cx.notify();
    }

    /// Push the applied font scale percent into the input field.
    pub(in crate::gui) fn sync_font_scale_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pct = self.config.font_scale_percent.to_string();
        self.font_scale_input
            .update(cx, |state, cx| state.set_value(&pct, window, cx));
    }

    /// Handle edits to the font size field. Keystrokes apply only when they
    /// land in range (80..=130); Enter/blur commits with clamping, rewrites
    /// the field, and moves the slider thumb to match.
    pub(in crate::gui) fn on_font_scale_text_changed(
        &mut self,
        text: &str,
        commit: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let parsed = text.trim().trim_end_matches('%').trim().parse::<u32>();
        let Ok(pct) = parsed else {
            if commit {
                self.sync_font_scale_input(window, cx);
            }
            return;
        };
        let clamped = pct.clamp(80, 130);
        if !commit && pct != clamped {
            return;
        }
        if clamped != self.config.font_scale_percent {
            self.config.font_scale_percent = clamped;
            self.config.save();
            theme::set_font_scale(window, cx, clamped);
            self.font_size_slider
                .update(cx, |state, cx| state.set_value(clamped as f32, window, cx));
        }
        if commit {
            self.sync_font_scale_input(window, cx);
        }
        cx.notify();
    }

    /// Step glass opacity by `delta` percentage points and keep the field in
    /// sync with the applied value.
    pub(super) fn step_glass_opacity(
        &mut self,
        delta: i32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let current = themes::glass_opacity(&self.config);
        self.config.glass_opacity =
            Some(((current * 100.).round() as i32 + delta).clamp(20, 100) as f32 / 100.);
        self.config.save();
        self.apply_effective_palette(window, cx);
        self.sync_glass_input(window, cx);
        cx.notify();
    }

    pub(super) fn apply_theme_entries(
        &mut self,
        entries: &[ThemeEntry],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for entry in entries {
            match themes::load_theme_with_kind(&entry.path, entry.kind.as_deref()) {
                Ok(loaded) => {
                    let slot = if loaded.palette.is_light() {
                        &mut self.config.theme_light
                    } else {
                        &mut self.config.theme_dark
                    };
                    *slot = Some(entry.path.to_string_lossy().into_owned());
                }
                Err(e) => {
                    self.theme_error = Some(format!("Could not load theme: {e}"));
                    cx.notify();
                    return;
                }
            }
        }
        self.config.theme = None;
        self.config.save();
        self.theme_error = None;
        self.apply_effective_palette(window, cx);
        cx.notify();
    }

    pub(super) fn select_default_themes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.config.theme = None;
        self.config.theme_light = None;
        self.config.theme_dark = None;
        self.config.save();
        self.theme_error = None;
        self.apply_effective_palette(window, cx);
        cx.notify();
    }

    pub(super) fn delete_imported_theme(
        &mut self,
        entry: &ThemeEntry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let _ = std::fs::remove_file(&entry.path);
        self.themes.retain(|e| e.path != entry.path);
        let removed = entry.path.to_string_lossy().into_owned();
        if self.config.theme_light.as_deref() == Some(removed.as_str()) {
            self.config.theme_light = None;
        }
        if self.config.theme_dark.as_deref() == Some(removed.as_str()) {
            self.config.theme_dark = None;
        }
        self.config.save();
        self.apply_effective_palette(window, cx);
        cx.notify();
    }

    pub(super) fn import_theme_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(hwnd) = window_hwnd(window) else {
            self.theme_error = Some("Could not open the file dialog.".to_string());
            cx.notify();
            return;
        };
        let (tx, rx) = mpsc::channel::<Option<Result<(PathBuf, themes::LoadedTheme), String>>>();
        std::thread::spawn(move || {
            let result = open_theme_dialog(hwnd).map(|path| themes::import_theme(&path));
            let _ = tx.send(result);
        });
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(60))
                    .await;
                let result = match rx.try_recv() {
                    Ok(result) => result,
                    Err(mpsc::TryRecvError::Empty) => continue,
                    Err(mpsc::TryRecvError::Disconnected) => break,
                };
                let _ = this.update_in(cx, |this, window, cx| {
                    match result {
                        Some(Ok((path, loaded))) => {
                            let entry = ThemeEntry {
                                name: loaded.name.clone(),
                                detail: "Imported".to_string(),
                                path: path.clone(),
                                kind: None,
                                swatch: Some((loaded.palette.ground, loaded.palette.signal)),
                            };
                            if let Some(existing) =
                                this.themes.iter_mut().find(|e| e.path == entry.path)
                            {
                                *existing = entry;
                            } else {
                                this.themes.push(entry);
                            }
                            themes::sort_theme_entries(&mut this.themes);
                            if loaded.palette.is_light() {
                                this.config.theme_light = Some(path.to_string_lossy().into_owned());
                            } else {
                                this.config.theme_dark = Some(path.to_string_lossy().into_owned());
                            }
                            this.config.theme = None;
                            this.config.save();
                            this.theme_error = None;
                            this.apply_effective_palette(window, cx);
                        }
                        Some(Err(e)) => {
                            this.theme_error = Some(format!("Could not import theme: {e}"));
                        }
                        None => {}
                    }
                    cx.notify();
                });
                break;
            }
        })
        .detach();
    }
}
