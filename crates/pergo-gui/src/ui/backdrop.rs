//! Window glass backdrop: material selection, Windows DWM setup, and fallbacks.
//!
//! On Windows 11 22H2+ the main window uses a DWM system backdrop:
//! Acrylic (`DWMSBT_TRANSIENTWINDOW`, the default) blurs the windows behind
//! live and uses more GPU; Mica (`DWMSBT_MAINWINDOW`) tints with the wallpaper
//! only and is cheap for long-lived windows. Windows 10 1809-22H2 can use the
//! legacy accent blur when Acrylic is selected. Older Windows, Windows 11
//! 21H2, disabled transparency effects, and any DWM failure fall back to
//! opaque theme surfaces instead of a transparent or black window.

use gpui_kit::gpui::{Window, WindowBackgroundAppearance};
use pergo_core::base::config::BackdropMaterial;
use std::sync::OnceLock;

/// Windows 11 22H2 build: DWM system backdrops exist.
pub const SYSTEM_BACKDROP_BUILD: u32 = 22621;
/// Windows 10 1809 build: legacy accent blur exists.
pub const LEGACY_BLUR_BUILD: u32 = 17763;
/// First Windows 11 build; legacy accent blur is unreliable there.
pub const WINDOWS_11_BUILD: u32 = 22000;

/// The material actually drawing behind the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BackdropMode {
    /// DWM Mica: wallpaper tint, sampled once; fast.
    Mica,
    /// DWM Desktop Acrylic: live blur of the windows behind; GPU-heavy.
    Acrylic,
    /// Legacy accent-policy blur on Windows 10.
    LegacyAcrylic,
    /// Opaque theme surfaces, no backdrop.
    Solid,
}

impl BackdropMode {
    /// True when the mode draws a glass backdrop behind the cards.
    pub fn shows_backdrop(self) -> bool {
        !matches!(self, Self::Solid)
    }

    /// The GPUI window appearance for the mode. Non-opaque appearances let
    /// the renderer clear to transparent so the backdrop shows through.
    pub fn window_background(self) -> WindowBackgroundAppearance {
        match self {
            Self::Mica | Self::Acrylic => WindowBackgroundAppearance::MicaBackdrop,
            Self::LegacyAcrylic => WindowBackgroundAppearance::Blurred,
            Self::Solid => WindowBackgroundAppearance::Opaque,
        }
    }
}

/// Pick the backdrop mode from the OS build, preference, and Windows
/// transparency-effects setting.
pub fn select_mode(build: u32, material: BackdropMaterial, transparency: bool) -> BackdropMode {
    if !transparency {
        return BackdropMode::Solid;
    }
    if build >= SYSTEM_BACKDROP_BUILD {
        return match material {
            BackdropMaterial::Mica => BackdropMode::Mica,
            BackdropMaterial::Acrylic => BackdropMode::Acrylic,
        };
    }
    if (LEGACY_BLUR_BUILD..WINDOWS_11_BUILD).contains(&build)
        && material == BackdropMaterial::Acrylic
    {
        return BackdropMode::LegacyAcrylic;
    }
    BackdropMode::Solid
}

/// OS build number, cached after the first read.
pub fn os_build() -> u32 {
    static BUILD: OnceLock<u32> = OnceLock::new();
    *BUILD.get_or_init(read_os_build)
}

#[cfg(windows)]
fn read_os_build() -> u32 {
    use windows::Wdk::System::SystemServices::RtlGetVersion;
    use windows::Win32::System::SystemInformation::OSVERSIONINFOW;
    let mut info = OSVERSIONINFOW {
        dwOSVersionInfoSize: std::mem::size_of::<OSVERSIONINFOW>() as u32,
        ..Default::default()
    };
    #[allow(unsafe_code)]
    let status = unsafe { RtlGetVersion(&raw mut info) };
    if status.is_ok() {
        info.dwBuildNumber
    } else {
        0
    }
}

#[cfg(not(windows))]
fn read_os_build() -> u32 {
    0
}

/// Whether Windows "Transparency effects" is on. Missing key/value defaults
/// to on, matching Windows.
pub fn transparency_enabled() -> bool {
    use pergo_core::system::registry::{self, Root, View};
    let Some(key) = registry::open(
        Root::Hkcu,
        r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize",
        View::Bit64,
    ) else {
        return true;
    };
    registry::get_dword(&key, "EnableTransparency").is_none_or(|value| value != 0)
}

/// The mode that will actually be used for `material` right now.
pub fn effective_mode(material: BackdropMaterial) -> BackdropMode {
    select_mode(os_build(), material, transparency_enabled())
}

/// Tracks the applied backdrop so repeated palette updates do not re-set DWM
/// attributes when nothing changed.
#[derive(Debug, Default)]
pub struct BackdropState {
    applied: Option<(BackdropMode, bool)>,
}

impl BackdropState {
    /// Create an empty state; the first [`Self::apply`] sets the attributes.
    pub const fn new() -> Self {
        Self { applied: None }
    }

    /// The mode last applied to the window, or `None` before the first
    /// [`Self::apply`]. Differs from [`effective_mode`] when DWM rejected
    /// the backdrop and the window fell back to solid surfaces.
    pub fn applied_mode(&self) -> Option<BackdropMode> {
        self.applied.map(|(mode, _)| mode)
    }

    /// Resolve the mode for `material`, apply it to `window`, and return the
    /// mode actually in effect. If DWM rejects the backdrop, the window falls
    /// back to opaque surfaces and this returns [`BackdropMode::Solid`].
    pub fn apply(
        &mut self,
        window: &mut Window,
        material: BackdropMaterial,
        light: bool,
    ) -> BackdropMode {
        let desired = effective_mode(material);
        if self.applied == Some((desired, light)) {
            return desired;
        }
        let actual = apply_to_window(window, desired, light);
        self.applied = Some((actual, light));
        actual
    }
}

#[cfg(windows)]
fn apply_to_window(window: &mut Window, mode: BackdropMode, light: bool) -> BackdropMode {
    use windows::Win32::Graphics::Dwm::{DWMSBT_MAINWINDOW, DWMSBT_NONE, DWMSBT_TRANSIENTWINDOW};
    match mode {
        BackdropMode::Solid => {
            set_dwm_state(window, DWMSBT_NONE, !light);
            window.set_background_appearance(WindowBackgroundAppearance::Opaque);
            BackdropMode::Solid
        }
        BackdropMode::LegacyAcrylic => {
            set_dwm_state(window, DWMSBT_NONE, !light);
            window.set_background_appearance(WindowBackgroundAppearance::Blurred);
            BackdropMode::LegacyAcrylic
        }
        BackdropMode::Mica | BackdropMode::Acrylic => {
            let backdrop = if mode == BackdropMode::Mica {
                DWMSBT_MAINWINDOW
            } else {
                DWMSBT_TRANSIENTWINDOW
            };
            // Make GPUI clear the frame to transparent. On Windows 11 22H2+
            // this also asks DWM for Mica, which the attribute write below
            // overrides when Acrylic is selected.
            window.set_background_appearance(WindowBackgroundAppearance::MicaBackdrop);
            if set_dwm_state(window, backdrop, !light) {
                mode
            } else {
                // DWM rejected the system backdrop: show opaque theme surfaces
                // instead of leaving a transparent or black window.
                window.set_background_appearance(WindowBackgroundAppearance::Opaque);
                BackdropMode::Solid
            }
        }
    }
}

#[cfg(not(windows))]
fn apply_to_window(window: &mut Window, _mode: BackdropMode, _light: bool) -> BackdropMode {
    window.set_background_appearance(WindowBackgroundAppearance::Opaque);
    BackdropMode::Solid
}

/// Set the DWM dark-mode flag and system backdrop type. Returns false when
/// `SetWindowAttribute` rejects the backdrop type (older Windows or DWM
/// policy).
#[cfg(windows)]
fn set_dwm_state(
    window: &Window,
    backdrop: windows::Win32::Graphics::Dwm::DWM_SYSTEMBACKDROP_TYPE,
    dark: bool,
) -> bool {
    use crate::ui::dialogs::window_hwnd;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Dwm::{
        DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_NOZORDER,
        SetWindowPos,
    };
    let Some(hwnd) = window_hwnd(window) else {
        return false;
    };
    let hwnd = HWND(hwnd as *mut core::ffi::c_void);
    let dark_flag = i32::from(dark);
    let backdrop_flag = backdrop;
    #[allow(unsafe_code)]
    let set = unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&raw const dark_flag).cast(),
            std::mem::size_of_val(&dark_flag) as u32,
        );
        let set = DwmSetWindowAttribute(
            hwnd,
            DWMWA_SYSTEMBACKDROP_TYPE,
            (&raw const backdrop_flag).cast(),
            std::mem::size_of_val(&backdrop_flag) as u32,
        )
        .is_ok();
        if set {
            // DWM keeps the previous tint until the frame is refreshed.
            let _ = SetWindowPos(
                hwnd,
                None,
                0,
                0,
                0,
                0,
                SWP_FRAMECHANGED
                    | SWP_NOMOVE
                    | SWP_NOSIZE
                    | SWP_NOZORDER
                    | SWP_NOOWNERZORDER
                    | SWP_NOACTIVATE,
            );
        }
        set
    };
    set
}

#[cfg(test)]
mod tests {
    use super::{BackdropMode, select_mode};
    use pergo_core::base::config::BackdropMaterial;

    #[test]
    fn windows_11_22h2_uses_selected_system_backdrop() {
        assert_eq!(
            select_mode(22621, BackdropMaterial::Mica, true),
            BackdropMode::Mica
        );
        assert_eq!(
            select_mode(22621, BackdropMaterial::Acrylic, true),
            BackdropMode::Acrylic
        );
        assert_eq!(
            select_mode(26300, BackdropMaterial::Mica, true),
            BackdropMode::Mica
        );
    }

    #[test]
    fn windows_10_only_uses_legacy_blur_for_acrylic() {
        assert_eq!(
            select_mode(19045, BackdropMaterial::Mica, true),
            BackdropMode::Solid
        );
        assert_eq!(
            select_mode(19045, BackdropMaterial::Acrylic, true),
            BackdropMode::LegacyAcrylic
        );
        assert_eq!(
            select_mode(17763, BackdropMaterial::Acrylic, true),
            BackdropMode::LegacyAcrylic
        );
        assert_eq!(
            select_mode(17762, BackdropMaterial::Acrylic, true),
            BackdropMode::Solid
        );
    }

    #[test]
    fn windows_11_21h2_and_older_windows_are_solid() {
        assert_eq!(
            select_mode(22000, BackdropMaterial::Acrylic, true),
            BackdropMode::Solid
        );
        assert_eq!(
            select_mode(22000, BackdropMaterial::Mica, true),
            BackdropMode::Solid
        );
        assert_eq!(
            select_mode(10240, BackdropMaterial::Mica, true),
            BackdropMode::Solid
        );
        assert_eq!(
            select_mode(0, BackdropMaterial::Mica, true),
            BackdropMode::Solid
        );
    }

    #[test]
    fn disabled_transparency_forces_solid_on_every_build() {
        for build in [0, 17763, 19045, 22000, 22621, 26300] {
            for material in [BackdropMaterial::Mica, BackdropMaterial::Acrylic] {
                assert_eq!(
                    select_mode(build, material, false),
                    BackdropMode::Solid,
                    "build {build}, {material:?}"
                );
            }
        }
    }

    #[test]
    fn solid_mode_shows_no_backdrop() {
        assert!(!BackdropMode::Solid.shows_backdrop());
        for mode in [
            BackdropMode::Mica,
            BackdropMode::Acrylic,
            BackdropMode::LegacyAcrylic,
        ] {
            assert!(mode.shows_backdrop());
        }
    }

    #[test]
    fn os_build_reads_the_running_windows_version() {
        let build = super::os_build();
        assert!(build >= 10240, "RtlGetVersion returned build {build}");
    }
}
