//! Shared UI motion: one easing curve for panels, overlays, and toasts.

use crate::ui::theme;
use gpui_kit::base::{Presence, PresenceSample, Transition, TransitionId};
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;
use std::time::Duration;

/// Duration of a panel or overlay open and close animation.
pub(super) const PANEL: Duration = Duration::from_millis(200);
/// Duration of an accordion section open and close animation.
pub(super) const ACCORDION: Duration = Duration::from_millis(200);
/// Duration of a toast enter and exit animation.
pub(super) const TOAST: Duration = Duration::from_millis(220);

/// Sample a smooth open or close transition for a panel or overlay.
pub(super) fn presence(
    id: impl Into<TransitionId>,
    open: bool,
    duration: Duration,
    window: &mut Window,
    cx: &mut App,
) -> PresenceSample {
    Presence::new(id, open)
        .transition(Transition::new(duration).ease(|delta: f32| 1.0 - (1.0 - delta).powi(3)))
        .sample(window, cx)
}

/// Bottom-right toast card at the given animation progress (0 to 1).
pub(super) fn toast_element(progress: f32, content: impl IntoElement) -> Div {
    let progress = progress.clamp(0.0, 1.0);
    div()
        .absolute()
        .bottom(px(16. + (1.0 - progress) * 8.0))
        .right(px(16.))
        .opacity(progress)
        .child(
            div()
                .flex()
                .items_center()
                .gap(theme::GAP_SM)
                .rounded(theme::R_8)
                .bg(theme::overlay())
                .border_1()
                .border_color(theme::line())
                .shadow(theme::elev_dialog())
                .px(theme::GAP_MD)
                .py(theme::GAP_SM)
                .child(content),
        )
}
