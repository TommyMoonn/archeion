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
    },
    ThemeManager,
    About(&'static str),
    Standalone(Box<StandaloneSource>),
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
    open: fn(WindowKind, &mut App),
    navigation: FocusHandle,
    utilities: Vec<(WindowKind, FocusHandle)>,
}

impl HostWindow {
    pub fn new(
        content: WindowContent,
        open: fn(WindowKind, &mut App),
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
            content,
            open,
            navigation,
            utilities,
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
            WindowContent::Settings { startup, scan_on_startup } => {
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
                div()
                    .id(label)
                    .track_focus(focus)
                    .role(Role::Button)
                    .aria_label(label)
                    .p_2()
                    .rounded_sm()
                    .border_2()
                    .border_color(gpui::transparent_black())
                    .focus_visible(|style| style.border_color(gpui::black()))
                    .cursor_pointer()
                    .on_click(move |_, _, cx| open(kind, cx))
                    .on_a11y_action(AccessibleAction::Click, move |_, _, cx| open(kind, cx))
                    .on_key_down(move |event, _, cx| {
                        if !event.is_held
                            && matches!(event.keystroke.key.as_str(), "enter" | "space")
                        {
                            open(kind, cx);
                            cx.stop_propagation();
                        }
                    })
                    .child(label)
            }))
    }
}
