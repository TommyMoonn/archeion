use std::{cell::Cell, path::PathBuf, rc::Rc};

use epub::Publication;
use gpui::{
    AccessibleAction, App, Bounds, Context, FocusHandle, InteractiveElement, IntoElement,
    ParentElement, Pixels, Render, Role, StatefulInteractiveElement, Styled, Window, canvas, div,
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
    ArchiveManager {
        input: fn(FileInput, &mut Window, &mut App),
        drop_bounds: EpubDropBounds,
        input_busy: bool,
    },
    Settings {
        startup: &'static str,
        scan_on_startup: bool,
        remember_placement: bool,
        placement_busy: bool,
        placement_error: Option<&'static str>,
        change_window_setting: fn(WindowSetting, &mut App),
    },
    ThemeManager,
    About {
        version: &'static str,
        open_website: fn(&mut Window, &mut App),
        website_busy: bool,
    },
    Standalone(Box<StandaloneSource>),
}

pub type EpubDropBounds = Rc<Cell<Option<Bounds<Pixels>>>>;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum WindowSetting {
    ToggleRemember,
    Reset,
}

pub enum FileInput {
    PickEpub,
    DropEpub(PathBuf),
    PickFolder,
    PasteFolder,
    CopyFolder,
    OpenFolder,
}

pub enum FileInputResult {
    Cancelled,
    Opened,
    Folder(PathBuf),
    Copied,
    Failed(String),
}

struct FileControls {
    focus: [FocusHandle; 5],
    folder: Option<PathBuf>,
    status: Option<String>,
    busy: bool,
    drop_hover: bool,
    drop_available: bool,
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
    file_controls: Option<FileControls>,
    website: Option<WebsiteControl>,
}

struct WebsiteControl {
    focus: FocusHandle,
    opening: bool,
    failed: bool,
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
            WindowContent::ArchiveManager { .. } => &[WindowKind::Main],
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
            file_controls: if let WindowContent::ArchiveManager { input_busy, .. } = &content {
                Some(FileControls {
                    focus: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
                    folder: None,
                    status: None,
                    busy: *input_busy,
                    drop_hover: false,
                    drop_available: true,
                })
            } else {
                None
            },
            window_settings: matches!(content, WindowContent::Settings { .. })
                .then(|| std::array::from_fn(|_| cx.focus_handle().tab_stop(true))),
            placement_error: match &content {
                WindowContent::Settings {
                    placement_error, ..
                } => *placement_error,
                _ => None,
            },
            website: if let WindowContent::About { website_busy, .. } = &content {
                Some(WebsiteControl {
                    focus: cx.focus_handle().tab_stop(true),
                    opening: *website_busy,
                    failed: false,
                })
            } else {
                None
            },
            content,
            open,
            navigation,
            utilities,
        }
    }

    pub fn begin_website(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(website) = self.website.as_mut() else {
            return false;
        };
        if website.opening {
            return false;
        }
        website.opening = true;
        website.failed = false;
        cx.notify();
        true
    }

    pub fn finish_website(&mut self, failed: bool, cx: &mut Context<Self>) {
        if let Some(website) = self.website.as_mut() {
            website.opening = false;
            website.failed = failed;
            cx.notify();
        }
    }

    pub fn begin_file_input(&mut self, cx: &mut Context<Self>) -> Option<Option<PathBuf>> {
        let controls = self.file_controls.as_mut()?;
        if controls.busy {
            return None;
        }
        controls.busy = true;
        controls.drop_hover = false;
        if let WindowContent::ArchiveManager { drop_bounds, .. } = &self.content {
            drop_bounds.set(None);
        }
        cx.notify();
        Some(controls.folder.clone())
    }

    pub fn update_epub_drop(&mut self, hover: bool, cx: &mut Context<Self>) {
        if let Some(controls) = &mut self.file_controls {
            controls.drop_hover = hover && !controls.busy;
            cx.notify();
        }
    }

    pub fn disable_epub_drop(&mut self, cx: &mut Context<Self>) {
        if let Some(controls) = &mut self.file_controls {
            controls.drop_available = false;
            controls.status = Some("Drag and drop is unavailable. Use Open EPUB instead.".into());
            cx.notify();
        }
    }

    pub fn finish_file_input(&mut self, result: FileInputResult, cx: &mut Context<Self>) {
        let Some(controls) = self.file_controls.as_mut() else {
            return;
        };
        controls.busy = false;
        match result {
            FileInputResult::Cancelled => {}
            FileInputResult::Opened => controls.status = None,
            FileInputResult::Folder(path) => {
                controls.folder = Some(path);
                controls.status = None;
            }
            FileInputResult::Copied => controls.status = Some("Folder path copied.".into()),
            FileInputResult::Failed(message) => controls.status = Some(message),
        }
        cx.notify();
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
            WindowContent::Workspace | WindowContent::ArchiveManager { .. } => "No archive is open.".into(),
            WindowContent::StartupFailed => {
                "Archeion could not load preferences. Restore access to the preferences and reopen Archeion.".into()
            }
            WindowContent::Settings { startup, scan_on_startup, .. } => {
                let scan = if *scan_on_startup { "On" } else { "Off" };
                format!("Startup: {startup}\nScan on startup: {scan}")
            }
            WindowContent::ThemeManager => "Theme management is unavailable in this build.".into(),
            WindowContent::About { version, .. } => format!("Archeion {version}"),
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
            .children(self.file_controls.iter().filter_map(|controls| {
                let WindowContent::ArchiveManager {
                    input, drop_bounds, ..
                } = &self.content
                else {
                    return None;
                };
                let input = *input;
                let drop_bounds = Rc::clone(drop_bounds);
                let busy = controls.busy;
                let [epub, folder, paste, copy, show] = &controls
                    .focus
                    .each_ref()
                    .map(|focus| focus.clone().tab_stop(!busy));
                let accepts_drop = controls.drop_available && !busy;
                Some(
                    div()
                        .flex()
                        .flex_col()
                        .gap_4()
                        .child(
                            div()
                                .id("open-epub-drop")
                                .relative()
                                .border_2()
                                .rounded_sm()
                                .border_color(if controls.drop_hover {
                                    gpui::black()
                                } else {
                                    gpui::transparent_black()
                                })
                                .child(
                                    canvas(
                                        move |bounds, window, _| {
                                            drop_bounds.set(accepts_drop.then(|| {
                                                bounds.intersect(&window.content_mask().bounds)
                                            }));
                                        },
                                        |_, _, _, _| {},
                                    )
                                    .absolute()
                                    .size_full()
                                    .top_0()
                                    .left_0(),
                                )
                                .child(host_button(
                                    "open-epub",
                                    "Open EPUB",
                                    epub,
                                    busy,
                                    move |window, cx| {
                                        input(FileInput::PickEpub, window, cx);
                                    },
                                ))
                                .children(controls.drop_available.then(|| {
                                    div()
                                        .px_2()
                                        .pb_2()
                                        .child(gpui::text!("Or drop one EPUB here."))
                                })),
                        )
                        .child(host_button(
                            "choose-folder",
                            "Choose folder",
                            folder,
                            busy,
                            move |window, cx| {
                                input(FileInput::PickFolder, window, cx);
                            },
                        ))
                        .child(host_button(
                            "paste-folder",
                            "Paste folder path",
                            paste,
                            busy,
                            move |window, cx| {
                                input(FileInput::PasteFolder, window, cx);
                            },
                        ))
                        .child(
                            div()
                                .children(controls.folder.is_some().then(|| {
                                    host_button(
                                        "copy-folder",
                                        "Copy folder path",
                                        copy,
                                        busy,
                                        move |window, cx| {
                                            input(FileInput::CopyFolder, window, cx);
                                        },
                                    )
                                }))
                                .children(controls.folder.is_none().then(|| {
                                    div().p_2().border_2().invisible().child("Copy folder path")
                                })),
                        )
                        .child(
                            div()
                                .children(controls.folder.is_some().then(|| {
                                    host_button(
                                        "show-folder",
                                        "Open in Explorer",
                                        show,
                                        busy,
                                        move |window, cx| input(FileInput::OpenFolder, window, cx),
                                    )
                                }))
                                .children(controls.folder.is_none().then(|| {
                                    div().p_2().border_2().invisible().child("Open in Explorer")
                                })),
                        )
                        .child(div().min_h_6().children(controls.folder.iter().map(|path| {
                            gpui::text!(id = "selected-folder", path.display().to_string())
                        })))
                        .child(
                            div()
                                .id("file-input-feedback")
                                .min_h_6()
                                .role(Role::Status)
                                .children(controls.status.iter().map(|status| {
                                    gpui::text!(id = "file-input-message", status.clone())
                                })),
                        ),
                )
            }))
            .children(self.website.iter().filter_map(|website| {
                let WindowContent::About { open_website, .. } = self.content else {
                    return None;
                };
                Some(
                    div()
                        .child(host_button(
                            "open-website",
                            "Open Archeion website",
                            &website.focus,
                            website.opening,
                            open_website,
                        ))
                        .child(
                            div()
                                .id("website-feedback")
                                .min_h_6()
                                .role(Role::Status)
                                .children(
                                    website
                                        .failed
                                        .then_some("Could not open the website. Try again."),
                                ),
                        ),
                )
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
                            div()
                                .id("window-setting-feedback")
                                .role(Role::Status)
                                .children(
                                    self.placement_error
                                        .or(placement_busy.then_some("Saving window settings…"))
                                        .map(|message| {
                                            gpui::text!(id = "window-setting-message", message)
                                        }),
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
        return button.aria_description("Unavailable while an operation is in progress.");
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
