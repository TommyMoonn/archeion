use std::path::PathBuf;

use epub::Publication;
use gpui::{
    AccessibleAction, App, Context, FocusHandle, InteractiveElement, IntoElement, ParentElement,
    Render, Role, StatefulInteractiveElement, Styled, Window, div,
};

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum WindowKind {
    Main,
    ArchiveManager,
    Settings,
    ThemeManager,
    About,
}

impl WindowKind {
    pub fn title(self) -> &'static str {
        match self {
            Self::Main => "Archeion",
            Self::ArchiveManager => "Archive Manager",
            Self::Settings => "Settings",
            Self::ThemeManager => "Theme Manager",
            Self::About => "About Archeion",
        }
    }
}

pub enum WindowContent {
    Workspace,
    StartupFailed,
    ArchiveManager,
    Settings {
        startup: &'static str,
        scan_on_startup: bool,
        remember_placement: bool,
        placement_busy: bool,
        change_window_setting: fn(WindowSetting, &mut App),
    },
    ThemeManager,
    About(&'static str),
    Standalone(Box<StandaloneSource>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum WindowSetting {
    ToggleRemember,
    Reset,
}

/// The authorized input to a standalone Reader. The view owns its pinned source.
pub struct StandaloneSource {
    path: PathBuf,
    _publication: Publication,
}

impl StandaloneSource {
    pub fn new(path: PathBuf, publication: Publication) -> Self {
        Self {
            path,
            _publication: publication,
        }
    }

    pub fn title(&self) -> String {
        let name = self.path.file_name().unwrap_or(self.path.as_os_str());
        format!("{} - Archeion Reader", name.to_string_lossy())
    }
}

pub struct HostWindow {
    content: WindowContent,
    open: fn(WindowKind, &mut Window, &mut App),
    navigation: FocusHandle,
    utilities: Vec<(WindowKind, FocusHandle)>,
    window_settings: Option<[FocusHandle; 2]>,
    placement_error: Option<&'static str>,
}

impl HostWindow {
    pub fn new(
        content: WindowContent,
        open: fn(WindowKind, &mut Window, &mut App),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let destinations: &[WindowKind] = match content {
            WindowContent::Workspace => &[
                WindowKind::ArchiveManager,
                WindowKind::Settings,
                WindowKind::ThemeManager,
                WindowKind::About,
            ],
            WindowContent::ArchiveManager => &[WindowKind::Main],
            _ => &[],
        };
        let utilities = destinations
            .iter()
            .copied()
            .map(|kind| (kind, cx.focus_handle().tab_stop(true)))
            .collect();
        let navigation = cx.focus_handle();
        window.focus(&navigation, cx);
        Self {
            window_settings: matches!(content, WindowContent::Settings { .. })
                .then(|| std::array::from_fn(|_| cx.focus_handle().tab_stop(true))),
            placement_error: None,
            content,
            open,
            navigation,
            utilities,
        }
    }

    pub fn set_placement_settings(
        &mut self,
        remember: bool,
        busy: bool,
        error: Option<&'static str>,
        cx: &mut Context<Self>,
    ) {
        if let WindowContent::Settings {
            remember_placement,
            placement_busy,
            ..
        } = &mut self.content
        {
            *remember_placement = remember;
            *placement_busy = busy;
            self.placement_error = error;
            cx.notify();
        }
    }
}

impl Render for HostWindow {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let text = match &self.content {
            WindowContent::Workspace | WindowContent::ArchiveManager => "No archive is open.".into(),
            WindowContent::StartupFailed => {
                "Archeion could not load preferences. Restore access to the preferences and reopen Archeion.".into()
            }
            WindowContent::Settings { startup, scan_on_startup, .. } => {
                let scan = if *scan_on_startup { "On" } else { "Off" };
                format!("Startup: {startup}\nScan on startup: {scan}")
            }
            WindowContent::ThemeManager => "Theme management is unavailable in this build.".into(),
            WindowContent::About(version) => format!("Archeion {version}"),
            WindowContent::Standalone(_) => "Reading is unavailable in this build.".into(),
        };
        let open = self.open;
        div()
            .id("host-window")
            .track_focus(&self.navigation)
            .tab_group()
            .size_full()
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .text_base()
            .p_6()
            .gap_4()
            .on_key_down(|event, window, cx| {
                if event.keystroke.key == "tab" {
                    if event.keystroke.modifiers.shift {
                        window.focus_prev(cx);
                    } else {
                        window.focus_next(cx);
                    }
                    cx.stop_propagation();
                }
            })
            .child(div().child(text))
            .children(self.utilities.iter().map(|(kind, focus)| {
                let kind = *kind;
                let label = if kind == WindowKind::Main {
                    "Open Archeion"
                } else {
                    kind.title()
                };
                host_button(label, label, focus, false, move |window, cx| {
                    open(kind, window, cx)
                })
            }))
            .children(self.window_settings.iter().filter_map(|[toggle, reset]| {
                let WindowContent::Settings {
                    remember_placement,
                    placement_busy,
                    change_window_setting,
                    ..
                } = self.content
                else {
                    return None;
                };
                let label = if remember_placement {
                    "Remember window size and position: On"
                } else {
                    "Remember window size and position: Off"
                };
                Some(
                    div()
                        .flex()
                        .flex_col()
                        .gap_4()
                        .child(host_button(
                            "remember-placement",
                            label,
                            toggle,
                            placement_busy,
                            move |_, cx| change_window_setting(WindowSetting::ToggleRemember, cx),
                        ))
                        .child(host_button(
                            "reset-placement",
                            "Reset window",
                            reset,
                            placement_busy,
                            move |_, cx| change_window_setting(WindowSetting::Reset, cx),
                        ))
                        .child(
                            div().children(
                                self.placement_error
                                    .or(placement_busy.then_some("Saving window settings…")),
                            ),
                        ),
                )
            }))
    }
}

fn host_button(
    id: &'static str,
    label: &'static str,
    focus: &FocusHandle,
    disabled: bool,
    activate: impl Fn(&mut Window, &mut App) + Copy + 'static,
) -> impl IntoElement {
    let button = div()
        .id(id)
        .track_focus(focus)
        .role(Role::Button)
        .aria_label(label)
        .p_2()
        .rounded_sm()
        .border_2()
        .border_color(gpui::transparent_black())
        .focus_visible(|style| style.border_color(gpui::black()))
        .child(label);
    if disabled {
        return button;
    }
    button
        .cursor_pointer()
        .on_click(move |_, window, cx| activate(window, cx))
        .on_a11y_action(AccessibleAction::Click, move |_, window, cx| {
            activate(window, cx)
        })
        .on_key_down(move |event, window, cx| {
            if !event.is_held && matches!(event.keystroke.key.as_str(), "enter" | "space") {
                activate(window, cx);
                cx.stop_propagation();
            }
        })
}
