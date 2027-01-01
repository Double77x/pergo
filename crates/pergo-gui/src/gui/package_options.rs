//! Per-package install options modal: version, architecture, scope,
//! location, and extra install/update/uninstall arguments.
//!
//! Options are saved in the config and read by the workers and the agent
//! plan when they run a package operation. Managers without a capability
//! hide the matching field.

use super::{Modal, PergoApp, workers};
use crate::ui::dialogs;
use crate::ui::theme::{self, ButtonKind};
use crate::ui::widgets::truncated_text;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;
use pergo_core::base::package_options::PackageOptions;
use pergo_core::base::util;
use pergo_core::managers;
use pergo_core::sources::versions;

/// Editable state of the package options modal.
#[derive(Clone)]
pub(crate) struct OptionsDraft {
    pub(super) name: String,
    pub(super) source: String,
    pub(super) id: String,
    pub(super) version: Entity<InputState>,
    pub(super) location: Entity<InputState>,
    pub(super) install_args: Entity<InputState>,
    pub(super) update_args: Entity<InputState>,
    pub(super) uninstall_args: Entity<InputState>,
    pub(super) architecture: Option<String>,
    pub(super) scope: Option<String>,
    pub(super) versions: Vec<String>,
    pub(super) versions_loading: bool,
    pub(super) versions_error: Option<String>,
    pub(super) show_versions: bool,
    pub(super) error: Option<String>,
    /// Opened from the Installed tab: only uninstall fields show.
    pub(super) uninstall_only: bool,
}

impl OptionsDraft {
    /// Capabilities of the manager for this package's source.
    pub(super) fn capabilities(&self) -> managers::Capabilities {
        manager_capabilities(&self.source)
    }
}

/// Capabilities of a source's manager; empty when the source has no manager.
pub(super) fn manager_capabilities(source: &str) -> managers::Capabilities {
    let managers = managers::all_managers();
    let Some(manager) = managers.iter().find(|manager| manager.name() == source) else {
        return managers::Capabilities::default();
    };
    manager.capabilities()
}

/// One-line summary of saved options, or `None` when none are set.
pub(super) fn saved_options_summary(options: Option<&PackageOptions>) -> Option<String> {
    let options = options?;
    if options.is_empty() {
        return None;
    }
    let mut parts = Vec::new();
    if let Some(version) = &options.version {
        parts.push(format!("version {version}"));
    }
    if let Some(architecture) = &options.architecture {
        parts.push(format!("arch {architecture}"));
    }
    if let Some(scope) = &options.scope {
        parts.push(format!("scope {scope}"));
    }
    if let Some(location) = &options.location {
        parts.push(format!("location {location}"));
    }
    let args =
        options.install_args.len() + options.update_args.len() + options.uninstall_args.len();
    if args > 0 {
        parts.push(format!(
            "{args} extra {}",
            if args == 1 { "arg" } else { "args" }
        ));
    }
    Some(parts.join(" · "))
}

fn options_input(
    window: &mut Window,
    cx: &mut Context<PergoApp>,
    value: &str,
    placeholder: &'static str,
) -> Entity<InputState> {
    cx.new(|cx| {
        let mut state = InputState::new(window, cx).placeholder(placeholder);
        if !value.is_empty() {
            state.set_value(value.to_string(), window, cx);
        }
        state
    })
}

impl PergoApp {
    /// Open the options modal for one package. The fields start with the
    /// saved options, when there are any.
    pub(super) fn open_package_options(
        &mut self,
        name: String,
        source: String,
        id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_package_options_with(name, source, id, false, window, cx);
    }

    /// Open the options modal from the Installed tab, with only the
    /// uninstall argument field shown.
    pub(super) fn open_uninstall_options(
        &mut self,
        name: String,
        source: String,
        id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_package_options_with(name, source, id, true, window, cx);
    }

    fn open_package_options_with(
        &mut self,
        name: String,
        source: String,
        id: String,
        uninstall_only: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let saved = self
            .config
            .package_options_for(&source, &id)
            .cloned()
            .unwrap_or_default();
        let draft = OptionsDraft {
            name,
            source,
            id,
            version: options_input(
                window,
                cx,
                saved.version.as_deref().unwrap_or(""),
                "Default version",
            ),
            location: options_input(
                window,
                cx,
                saved.location.as_deref().unwrap_or(""),
                "Absolute folder path",
            ),
            install_args: options_input(
                window,
                cx,
                &util::join_args(&saved.install_args),
                "Extra install arguments",
            ),
            update_args: options_input(
                window,
                cx,
                &util::join_args(&saved.update_args),
                "Extra update arguments",
            ),
            uninstall_args: options_input(
                window,
                cx,
                &util::join_args(&saved.uninstall_args),
                "Extra uninstall arguments",
            ),
            architecture: saved.architecture,
            scope: saved.scope,
            versions: Vec::new(),
            versions_loading: false,
            versions_error: None,
            show_versions: false,
            error: None,
            uninstall_only,
        };
        self.modal = Some(Modal::PackageOptions(Box::new(draft)));
        cx.notify();
    }

    /// Validate and save the modal fields into the config.
    fn save_package_options(&mut self, cx: &mut Context<Self>) {
        let Some(Modal::PackageOptions(draft)) = &self.modal else {
            return;
        };
        let source = draft.source.clone();
        let id = draft.id.clone();
        let name = draft.name.clone();
        let architecture = draft.architecture.clone();
        let scope = draft.scope.clone();
        let version = draft.version.read(cx).value().trim().to_string();
        let location = draft.location.read(cx).value().trim().to_string();
        let install_text = draft.install_args.read(cx).value().to_string();
        let update_text = draft.update_args.read(cx).value().to_string();
        let uninstall_text = draft.uninstall_args.read(cx).value().to_string();
        let parsed = build_options(
            &source,
            &id,
            &version,
            architecture,
            scope,
            &location,
            [&install_text, &update_text, &uninstall_text],
        );
        let result = parsed.and_then(|options| self.config.set_package_options(options));
        match result {
            Ok(()) => {
                self.config.save();
                self.modal = None;
                self.push_log(format!("Saved options for {name}."));
            }
            Err(message) => {
                if let Some(Modal::PackageOptions(draft)) = &mut self.modal {
                    draft.error = Some(message);
                }
            }
        }
        cx.notify();
    }

    /// Clear the saved options for this package and empty the fields.
    fn reset_package_options(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Modal::PackageOptions(draft)) = &self.modal else {
            return;
        };
        let source = draft.source.clone();
        let id = draft.id.clone();
        let name = draft.name.clone();
        let inputs = [
            draft.version.clone(),
            draft.location.clone(),
            draft.install_args.clone(),
            draft.update_args.clone(),
            draft.uninstall_args.clone(),
        ];
        self.config.remove_package_options(&source, &id);
        self.config.save();
        self.push_log(format!("Cleared options for {name}."));
        for input in inputs {
            input.update(cx, |state, cx| state.set_value(String::new(), window, cx));
        }
        if let Some(Modal::PackageOptions(draft)) = &mut self.modal {
            draft.architecture = None;
            draft.scope = None;
            draft.versions.clear();
            draft.versions_error = None;
            draft.show_versions = false;
            draft.error = None;
        }
        cx.notify();
    }

    /// Ask the version worker for the package's available versions.
    fn load_package_versions(&mut self, cx: &mut Context<Self>) {
        let Some(Modal::PackageOptions(draft)) = &mut self.modal else {
            return;
        };
        if draft.versions_loading {
            return;
        }
        draft.versions_loading = true;
        draft.versions_error = None;
        workers::spawn_versions_lookup(self.tx.clone(), draft.source.clone(), draft.id.clone());
        cx.notify();
    }

    fn options_label(text: &'static str) -> Div {
        div()
            .text_size(theme::FS_12)
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(theme::text())
            .child(text)
    }

    fn options_hint(text: &'static str) -> Div {
        theme::type_caption(div())
            .text_color(theme::text_subtle())
            .child(text)
    }

    pub(super) fn render_package_options(
        &self,
        draft: &OptionsDraft,
        cx: &mut Context<Self>,
    ) -> Div {
        let draft = draft.clone();
        let caps = draft.capabilities();
        let mut body = div()
            .id("package-options-body")
            .flex()
            .flex_col()
            .gap(theme::GAP_MD)
            .max_h(super::modals::modal_list_height(
                self.viewport_height,
                250.0,
            ))
            .overflow_y_scrollbar();

        if !draft.uninstall_only && (caps.version_on_install || caps.version_on_update) {
            let mut block = div()
                .flex()
                .flex_col()
                .gap(theme::GAP_XS)
                .child(Self::options_label("Version"))
                .child(
                    div()
                        .flex()
                        .w_full()
                        .min_w_0()
                        .items_center()
                        .gap(theme::GAP_SM)
                        .child(div().flex_1().min_w_0().child(Input::new(&draft.version)))
                        .child(
                            theme::field_button(
                                "options-load-versions",
                                if draft.versions_loading {
                                    "Loading..."
                                } else {
                                    "Load versions"
                                },
                                if draft.versions_loading {
                                    ButtonKind::Disabled
                                } else {
                                    ButtonKind::Standard
                                },
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.load_package_versions(cx);
                            })),
                        ),
                )
                .child(Self::options_hint(
                    "Empty uses the package's default version.",
                ));
            if draft.show_versions {
                let mut list = div()
                    .id("options-versions")
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .max_h(px(140.))
                    .overflow_y_scrollbar()
                    .rounded(theme::R_8)
                    .border_1()
                    .border_color(theme::line())
                    .p(px(4.));
                if let Some(error) = &draft.versions_error {
                    list = list.child(
                        div()
                            .px(theme::GAP_SM)
                            .py(theme::GAP_XS)
                            .text_size(theme::FS_12)
                            .text_color(theme::danger())
                            .child(error.clone()),
                    );
                } else if draft.versions.is_empty() {
                    list = list.child(
                        div()
                            .px(theme::GAP_SM)
                            .py(theme::GAP_XS)
                            .text_size(theme::FS_12)
                            .text_color(theme::text_subtle())
                            .child("No versions found. Type a version above."),
                    );
                }
                for (index, version) in draft.versions.iter().enumerate() {
                    let label = if versions::is_prerelease(version) {
                        format!("{version} (pre-release)")
                    } else {
                        version.clone()
                    };
                    let value = version.clone();
                    let version_input = draft.version.clone();
                    list = list.child(
                        div()
                            .id(("option-version", index))
                            .flex_none()
                            .px(theme::GAP_SM)
                            .py(theme::GAP_XS)
                            .rounded(theme::R_8)
                            .cursor_pointer()
                            .hover(|style| style.bg(theme::wash()))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let value = value.clone();
                                version_input.update(cx, |state, cx| {
                                    state.set_value(value, window, cx);
                                });
                                if let Some(Modal::PackageOptions(draft)) = &mut this.modal {
                                    draft.show_versions = false;
                                }
                                cx.notify();
                            }))
                            .child(
                                truncated_text(("option-version-label", index), label)
                                    .text_size(theme::FS_12)
                                    .text_color(theme::text()),
                            ),
                    );
                }
                block = block.child(list);
            }
            body = body.child(block);
        }

        if !draft.uninstall_only && caps.architectures {
            body = body.child(Self::options_choices(
                "options-arch",
                "Architecture",
                draft.architecture.as_deref(),
                &[
                    ("Default", None),
                    ("x64", Some("x64")),
                    ("x86", Some("x86")),
                    ("ARM64", Some("arm64")),
                ],
                |draft, value| draft.architecture = value,
                cx,
            ));
        }
        if !draft.uninstall_only && caps.scopes {
            body = body.child(Self::options_choices(
                "options-scope",
                "Scope",
                draft.scope.as_deref(),
                &[
                    ("Default", None),
                    ("User", Some("user")),
                    ("Machine", Some("machine")),
                ],
                |draft, value| draft.scope = value,
                cx,
            ));
        }
        if !draft.uninstall_only && caps.location {
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(theme::GAP_XS)
                    .child(Self::options_label("Location"))
                    .child(
                        div()
                            .flex()
                            .w_full()
                            .min_w_0()
                            .items_center()
                            .gap(theme::GAP_SM)
                            .child(div().flex_1().min_w_0().child(Input::new(&draft.location)))
                            .child(
                                theme::field_button(
                                    "options-browse",
                                    "Browse...",
                                    ButtonKind::Standard,
                                )
                                .on_click(cx.listener(
                                    |this, _, window, cx| {
                                        let Some(hwnd) = dialogs::window_hwnd(window) else {
                                            return;
                                        };
                                        let Some(location_input) = this.location_input() else {
                                            return;
                                        };
                                        Self::run_native_dialog(
                                            window,
                                            cx,
                                            hwnd,
                                            dialogs::open_folder_dialog,
                                            move |_this, path, window, cx| {
                                                if let Some(path) = path {
                                                    location_input.update(cx, |state, cx| {
                                                        state.set_value(
                                                            path.to_string_lossy().to_string(),
                                                            window,
                                                            cx,
                                                        );
                                                    });
                                                    cx.notify();
                                                }
                                            },
                                        );
                                    },
                                )),
                            ),
                    )
                    .child(Self::options_hint(
                        "Absolute folder path. Empty uses the manager default.",
                    )),
            );
        }
        if caps.custom_install_args || caps.custom_update_args || caps.custom_uninstall_args {
            body = body.child(Self::options_label("Extra arguments"));
            let fields = [
                (
                    "Install",
                    &draft.install_args,
                    !draft.uninstall_only && caps.custom_install_args,
                ),
                (
                    "Update",
                    &draft.update_args,
                    !draft.uninstall_only && caps.custom_update_args,
                ),
                (
                    "Uninstall",
                    &draft.uninstall_args,
                    caps.custom_uninstall_args,
                ),
            ];
            for (label, input, enabled) in fields {
                if !enabled {
                    continue;
                }
                body = body.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(theme::GAP_XS)
                        .child(
                            div()
                                .text_size(theme::FS_12)
                                .text_color(theme::text_muted())
                                .child(label),
                        )
                        .child(Input::new(input))
                        .child(Self::options_hint("Added after Pergo's own flags.")),
                );
            }
        }
        if let Some(error) = &draft.error {
            body = body.child(
                div()
                    .text_size(theme::FS_12)
                    .text_color(theme::danger())
                    .child(error.clone()),
            );
        }
        super::modals::modal_panel_wide("Package options")
            .child(
                div()
                    .text_size(rems(0.8125))
                    .text_color(theme::text_muted())
                    .child(format!("{} · {} · {}", draft.name, draft.id, draft.source)),
            )
            .child(body)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        theme::button("options-cancel", "Cancel", ButtonKind::Standard).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.modal = None;
                                cx.notify();
                            }),
                        ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(theme::GAP_SM)
                            .child(
                                theme::button("options-reset", "Reset", ButtonKind::Standard)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.reset_package_options(window, cx);
                                    })),
                            )
                            .child(
                                theme::button("options-save", "Save", ButtonKind::Primary)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.save_package_options(cx);
                                    })),
                            ),
                    ),
            )
    }

    fn location_input(&self) -> Option<Entity<InputState>> {
        match &self.modal {
            Some(Modal::PackageOptions(draft)) => Some(draft.location.clone()),
            _ => None,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn options_choices<F>(
        id: &'static str,
        label: &'static str,
        current: Option<&str>,
        choices: &[(&'static str, Option<&'static str>)],
        apply: F,
        cx: &mut Context<Self>,
    ) -> Div
    where
        F: Fn(&mut OptionsDraft, Option<String>) + Copy + 'static,
    {
        let mut row = div().flex().flex_wrap().items_center().gap(theme::GAP_XS);
        for (index, choice) in choices.iter().enumerate() {
            let (choice_label, value) = *choice;
            let selected = current == value;
            let value = value.map(str::to_string);
            row = row.child(
                theme::button(
                    (id, index),
                    choice_label,
                    if selected {
                        ButtonKind::Primary
                    } else {
                        ButtonKind::Standard
                    },
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(Modal::PackageOptions(draft)) = &mut this.modal {
                        apply(draft, value.clone());
                    }
                    cx.notify();
                })),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap(theme::GAP_XS)
            .child(Self::options_label(label))
            .child(row)
    }
}

/// Parse the modal text fields into validated package options.
fn build_options(
    source: &str,
    id: &str,
    version: &str,
    architecture: Option<String>,
    scope: Option<String>,
    location: &str,
    args: [&str; 3],
) -> Result<PackageOptions, String> {
    let parse = |text: &str, label: &str| -> Result<Vec<String>, String> {
        util::split_args(text).map_err(|error| format!("{label}: {error}"))
    };
    Ok(PackageOptions {
        source: source.to_string(),
        id: id.to_string(),
        version: (!version.is_empty()).then(|| version.to_string()),
        architecture,
        scope,
        location: (!location.is_empty()).then(|| location.to_string()),
        install_args: parse(args[0], "Install arguments")?,
        update_args: parse(args[1], "Update arguments")?,
        uninstall_args: parse(args[2], "Uninstall arguments")?,
    })
}
