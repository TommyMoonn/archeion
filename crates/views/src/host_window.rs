use std::{cell::Cell, path::PathBuf, rc::Rc};

use domain::preferences::{ShortcutCommand, ShortcutContext};
use epub::Publication;
use gpui::{
    App, AppContext, Bounds, Context, Entity, FocusHandle, InteractiveElement, IntoElement,
    ParentElement, Pixels, Render, Role, StatefulInteractiveElement, Styled, Window, canvas, div,
    prelude::FluentBuilder,
};
use ui::{Availability, ButtonVariant, Control, FocusModality, Scroll, Typography};

use crate::{
    archive_manager::{ActiveArchive, ArchiveManager, ArchiveStore},
    commands::{Dispatch, dispatch_commands},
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
    /// The Main window's shell until H replaces it with the Library. It
    /// presents the active archive and carries the interim D.4 file input.
    Workspace {
        archive: Option<ActiveArchive>,
        input: fn(FileInput, &mut Window, &mut App),
        drop_bounds: EpubDropBounds,
        input_busy: bool,
    },
    StartupFailed,
    ArchiveManager(ArchiveStore),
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
    open: fn(WindowKind, &mut Window, &mut App) -> bool,
    navigation: FocusHandle,
    modality: FocusModality,
    scroll: Scroll,
    utilities: Vec<(WindowKind, FocusHandle)>,
    window_settings: Option<[FocusHandle; 2]>,
    placement_error: Option<&'static str>,
    file_controls: Option<FileControls>,
    website: Option<WebsiteControl>,
    archive_manager: Option<Entity<ArchiveManager>>,
}

struct WebsiteControl {
    focus: FocusHandle,
    opening: bool,
    failed: bool,
}

impl HostWindow {
    pub fn new(
        content: WindowContent,
        open: fn(WindowKind, &mut Window, &mut App) -> bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let destinations: &[WindowKind] = match content {
            WindowContent::Workspace { .. } => &[
                WindowKind::ArchiveManager,
                WindowKind::Settings,
                WindowKind::ThemeManager,
                WindowKind::About,
            ],
            _ => &[],
        };
        let utilities = destinations
            .iter()
            .copied()
            .map(|kind| (kind, cx.focus_handle().tab_stop(true)))
            .collect();
        let navigation = cx.focus_handle();
        window.focus(&navigation, cx);
        let modality = FocusModality::default();
        let archive_manager = match &content {
            WindowContent::ArchiveManager(store) => {
                let store = store.clone();
                Some(cx.new(|cx| ArchiveManager::new(store, &modality, window, cx)))
            }
            _ => None,
        };
        Self {
            file_controls: if let WindowContent::Workspace { input_busy, .. } = &content {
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
            modality,
            scroll: Scroll::default(),
            utilities,
            archive_manager,
        }
    }

    /// The Archive Manager this window presents, if it is that window.
    pub fn archive_manager(&self) -> Option<&Entity<ArchiveManager>> {
        self.archive_manager.as_ref()
    }

    /// Presents the active archive in the Main window.
    pub fn set_archive(&mut self, active: Option<ActiveArchive>, cx: &mut Context<Self>) {
        if let WindowContent::Workspace { archive, .. } = &mut self.content
            && *archive != active
        {
            *archive = active;
            cx.notify();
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
        if let WindowContent::Workspace { drop_bounds, .. } = &self.content {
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

    /// The command context of windows that support configurable commands.
    fn command_context(&self) -> Option<ShortcutContext> {
        match self.content {
            // The Main window is the Library until H replaces this shell.
            WindowContent::Workspace { .. } | WindowContent::StartupFailed => {
                Some(ShortcutContext::Library)
            }
            WindowContent::Settings { .. } => Some(ShortcutContext::Settings),
            WindowContent::Standalone(_) => Some(ShortcutContext::Reader),
            WindowContent::ArchiveManager { .. }
            | WindowContent::ThemeManager
            | WindowContent::About { .. } => None,
        }
    }

    /// Runs a command through the operation its visible control uses. A
    /// command without an operation in this build leaves its key unhandled.
    fn run_command(
        &mut self,
        command: ShortcutCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Dispatch {
        match command {
            ShortcutCommand::OpenSettings => match self.content {
                // Settings needs the preferences that failed to load.
                WindowContent::StartupFailed => Dispatch::Refused,
                _ if (self.open)(WindowKind::Settings, window, cx) => Dispatch::Ran,
                _ => Dispatch::Refused,
            },
            ShortcutCommand::OpenQuickActions
            | ShortcutCommand::FocusSearch
            | ShortcutCommand::ToggleSidebar
            | ShortcutCommand::ToggleBookNavigation
            | ShortcutCommand::ToggleAnnotations
            | ShortcutCommand::ToggleBookmark
            | ShortcutCommand::ToggleReaderSettings => Dispatch::Unhandled,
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

fn available_unless(busy: bool) -> Availability {
    if busy {
        Availability::Unavailable("Unavailable while an operation is in progress.")
    } else {
        Availability::Available
    }
}
/// The in-app product name is text, never the README wordmark (DSN-007).
const PRODUCT: &str = "Archeion";

impl Render for HostWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The host installs the theme before opening any window.
        let theme = cx.global::<ui::Theme>().clone();
        let text = match &self.content {
            WindowContent::Workspace { archive, .. } => match archive {
                Some(archive) => archive.path.display().to_string(),
                None => "No archive is open.".into(),
            },
            WindowContent::ArchiveManager(_) => String::new(),
            WindowContent::StartupFailed => {
                "Archeion could not load preferences. Restore access to the preferences and reopen Archeion.".into()
            }
            WindowContent::Settings { startup, scan_on_startup, .. } => {
                let scan = if *scan_on_startup { "On" } else { "Off" };
                format!("Startup: {startup}\nScan on startup: {scan}")
            }
            WindowContent::ThemeManager => "Theme management is unavailable in this build.".into(),
            WindowContent::About { version, .. } => format!("Version {version}"),
            WindowContent::Standalone(_) => "Reading is unavailable in this build.".into(),
        };
        // About opens with the product identity (DSN-007); Archive Manager
        // presents its own.
        let logo = match self.content {
            WindowContent::About { .. } => Some(ui::layout::ABOUT_LOGO),
            _ => None,
        };
        let archive_name = match &self.content {
            WindowContent::Workspace {
                archive: Some(archive),
                ..
            } => Some(archive.name.clone()),
            _ => None,
        };
        let open = self.open;
        let modality = &self.modality;
        let button = |variant: ButtonVariant,
                      id: &'static str,
                      label: &'static str,
                      focus: &FocusHandle,
                      busy: bool,
                      activate: Activate| {
            ui::button(
                Control {
                    id,
                    label: label.into(),
                    description: None,
                    focus,
                    availability: available_unless(busy),
                },
                variant,
                &theme,
                modality,
                window,
                activate,
            )
        };
        let body = ui::TypeRole::Body.style();
        let content = div()
            .flex()
            .flex_col()
            .gap_4()
            // Long copy keeps a readable line length in a wide window
            // (TYP-016). Archive Manager lays out its own columns.
            .when_some(
                body.measure(&theme, window)
                    .filter(|_| self.archive_manager.is_none()),
                |content, measure| content.max_w(measure),
            )
            .children(logo.map(|logo| {
                div()
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap_2()
                    .child(ui::logo(logo, &theme))
                    .child(
                        div()
                            .id("product-name")
                            .role(Role::Heading)
                            .aria_level(1)
                            .aria_label(PRODUCT)
                            .typography(ui::TypeRole::PageTitle.style(), &theme)
                            .child(PRODUCT),
                    )
            }))
            .children(archive_name.map(|name| {
                div()
                    .id("archive-name")
                    .role(Role::Heading)
                    .aria_level(1)
                    .aria_label(name.clone())
                    .typography(ui::TypeRole::PageTitle.style(), &theme)
                    .child(name)
            }))
            .when(self.archive_manager.is_none(), |content| {
                content.child(gpui::text!(id = "window-message", text))
            })
            .children(self.archive_manager.clone())
            .children(self.utilities.iter().map(|(kind, focus)| {
                let kind = *kind;
                let label = kind.title();
                button(
                    ButtonVariant::Secondary,
                    label,
                    label,
                    focus,
                    false,
                    Box::new(move |window, cx| {
                        open(kind, window, cx);
                    }),
                )
            }))
            .children(self.file_controls.iter().filter_map(|controls| {
                let WindowContent::Workspace {
                    input, drop_bounds, ..
                } = &self.content
                else {
                    return None;
                };
                let input = *input;
                let drop_bounds = Rc::clone(drop_bounds);
                let busy = controls.busy;
                let [epub, folder, paste, copy, show] = &controls.focus;
                let accepts_drop = controls.drop_available && !busy;
                let action = |request: fn() -> FileInput| -> Activate {
                    Box::new(move |window, cx| input(request(), window, cx))
                };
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
                                .rounded(ui::layout::radius::CONTROL)
                                .border_color(if controls.drop_hover {
                                    theme.colors.focus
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
                                .child(button(
                                    ButtonVariant::Secondary,
                                    "open-epub",
                                    "Open EPUB",
                                    epub,
                                    busy,
                                    action(|| FileInput::PickEpub),
                                ))
                                .children(controls.drop_available.then(|| {
                                    div()
                                        .px_2()
                                        .pb_2()
                                        .child(gpui::text!("Or drop one EPUB here."))
                                })),
                        )
                        .child(button(
                            ButtonVariant::Secondary,
                            "choose-folder",
                            "Choose folder",
                            folder,
                            busy,
                            action(|| FileInput::PickFolder),
                        ))
                        .child(button(
                            ButtonVariant::Secondary,
                            "paste-folder",
                            "Paste folder path",
                            paste,
                            busy,
                            action(|| FileInput::PasteFolder),
                        ))
                        .child(
                            div()
                                .children(controls.folder.is_some().then(|| {
                                    button(
                                        ButtonVariant::Secondary,
                                        "copy-folder",
                                        "Copy folder path",
                                        copy,
                                        busy,
                                        action(|| FileInput::CopyFolder),
                                    )
                                }))
                                .children(
                                    controls
                                        .folder
                                        .is_none()
                                        .then(|| div().min_h(ui::ControlSize::Standard.height())),
                                ),
                        )
                        .child(
                            div()
                                .children(controls.folder.is_some().then(|| {
                                    button(
                                        ButtonVariant::Secondary,
                                        "show-folder",
                                        "Open in Explorer",
                                        show,
                                        busy,
                                        action(|| FileInput::OpenFolder),
                                    )
                                }))
                                .children(
                                    controls
                                        .folder
                                        .is_none()
                                        .then(|| div().min_h(ui::ControlSize::Standard.height())),
                                ),
                        )
                        .child(div().min_h_6().children(controls.folder.iter().map(|path| {
                            gpui::text!(id = "selected-folder", path.display().to_string())
                        })))
                        .child(ui::status(
                            "file-input-feedback",
                            controls.status.clone().map(Into::into),
                            &theme,
                        )),
                )
            }))
            .children(self.website.iter().filter_map(|website| {
                let WindowContent::About { open_website, .. } = self.content else {
                    return None;
                };
                Some(
                    div()
                        .child(button(
                            ButtonVariant::Secondary,
                            "open-website",
                            "Open Archeion website",
                            &website.focus,
                            website.opening,
                            Box::new(open_website),
                        ))
                        .child(ui::status(
                            "website-feedback",
                            website
                                .failed
                                .then_some("Could not open the website. Try again.".into()),
                            &theme,
                        )),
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
                Some(
                    ui::group("window-behavior", "Window behavior", &theme)
                        .child(ui::switch(
                            Control {
                                id: "remember-placement",
                                label: "Remember window size and position".into(),
                                description: Some(
                                    "Restores the previous window layout when supported.",
                                ),
                                focus: toggle,
                                availability: available_unless(placement_busy),
                            },
                            remember_placement,
                            &theme,
                            modality,
                            window,
                            move |_, cx| change_window_setting(WindowSetting::ToggleRemember, cx),
                        ))
                        .child(button(
                            ButtonVariant::Secondary,
                            "reset-placement",
                            "Reset window",
                            reset,
                            placement_busy,
                            Box::new(move |_, cx| change_window_setting(WindowSetting::Reset, cx)),
                        ))
                        .child(
                            ui::status(
                                "window-setting-feedback",
                                self.placement_error.map(Into::into),
                                &theme,
                            )
                            // The pending write is announced, never shown:
                            // its controls keep their labels and stay
                            // unavailable until it settles (STATE-016,
                            // STATE-031, COPY-011).
                            .when(placement_busy && self.placement_error.is_none(), |status| {
                                status.aria_label("Saving window settings")
                            }),
                        ),
                )
            }));
        // The native caption frames the window; the content below it is the
        // window's single scroll owner (LAY-001, LAY-012).
        let root = modality.track(div().id("host-window"), &self.navigation);
        let root = match self.command_context() {
            Some(context) => dispatch_commands(root, context, modality, cx, Self::run_command),
            None => root,
        };
        let root = root
            .tab_group()
            .size_full()
            .bg(theme.colors.canvas)
            .text_color(theme.colors.text)
            .typography(body, &theme)
            .p(theme.density.content_inset())
            .on_key_down(|event, window, cx| {
                if event.keystroke.key == "tab" {
                    if event.keystroke.modifiers.shift {
                        window.focus_prev(cx);
                    } else {
                        window.focus_next(cx);
                    }
                    cx.stop_propagation();
                }
            });
        ui::scroll_area(root, &self.scroll, &theme, modality, content)
    }
}

type Activate = Box<dyn Fn(&mut Window, &mut App)>;
