use domain::preferences::{ShortcutCommand, ShortcutContext, StartupBehavior};
use gpui::{
    App, AppContext, Context, Entity, FocusHandle, InteractiveElement, IntoElement, ParentElement,
    Render, Styled, Window, div,
};
use ui::{FocusModality, Scroll, Typography};

use crate::{
    archive_manager::{ActiveArchive, ArchiveManager, ArchiveStore},
    commands::{Dispatch, dispatch_commands},
    library::{Freshness, Library, LibraryActions, LibraryView, Presentation},
};

mod about;
mod settings;
#[cfg(test)]
mod tests;

pub use about::AboutLink;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum WindowKind {
    Main,
    ArchiveManager,
    Settings,
    About,
}

impl WindowKind {
    pub fn title(self) -> &'static str {
        match self {
            Self::Main => "Archeion",
            Self::ArchiveManager => "Archive Manager",
            Self::Settings => "Settings",
            Self::About => "About Archeion",
        }
    }
}

pub enum WindowContent {
    /// The Main window's Library with the active archive, if there is one.
    Library {
        archive: Option<(ActiveArchive, Library)>,
        freshness: Freshness,
        presentation: Box<Presentation>,
        actions: LibraryActions,
    },
    /// Main when the preferences could not be loaded.
    StartupFailed,
    ArchiveManager(ArchiveStore),
    Settings(SettingsContent),
    About(AboutContent),
}

/// The settings this build supports and the host operation that commits a
/// change to one of them.
pub struct SettingsContent {
    pub startup: StartupBehavior,
    pub remember_placement: bool,
    pub animations: bool,
    /// A settings write is in progress; the controls wait for it.
    pub busy: bool,
    pub error: Option<&'static str>,
    pub change: fn(Setting, &mut App),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Setting {
    Startup(StartupBehavior),
    ToggleRememberPlacement,
    ToggleAnimations,
    ResetWindow,
}

pub struct AboutContent {
    pub version: &'static str,
    /// Opens a link in the default browser. The host reports the outcome
    /// through [`HostWindow::finish_link`].
    pub open_link: fn(AboutLink, &mut Window, &mut App),
    /// A link is still opening, possibly for an earlier About window; the
    /// links wait for it.
    pub opening: bool,
}

pub struct HostWindow {
    body: Body,
    open: fn(WindowKind, &mut Window, &mut App) -> bool,
    /// The capabilities of the native window the host created for this
    /// content and the operation behind its caption buttons.
    caption: ui::Caption,
    navigation: FocusHandle,
    modality: FocusModality,
    /// The scroll owner of a page that is not a feature view.
    scroll: Scroll,
}

enum Body {
    Library(Entity<LibraryView>),
    StartupFailed,
    ArchiveManager(Entity<ArchiveManager>),
    Settings(settings::Settings),
    About(about::About),
}

impl HostWindow {
    pub fn new(
        content: WindowContent,
        open: fn(WindowKind, &mut Window, &mut App) -> bool,
        caption: ui::Caption,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let navigation = cx.focus_handle();
        window.focus(&navigation, cx);
        let modality = FocusModality::default();
        let body = match content {
            WindowContent::Library {
                archive,
                freshness,
                presentation,
                actions,
            } => Body::Library(cx.new(|cx| {
                LibraryView::new(
                    archive,
                    freshness,
                    *presentation,
                    actions,
                    &modality,
                    window,
                    cx,
                )
            })),
            WindowContent::StartupFailed => Body::StartupFailed,
            WindowContent::ArchiveManager(store) => {
                Body::ArchiveManager(cx.new(|cx| ArchiveManager::new(store, &modality, window, cx)))
            }
            WindowContent::Settings(content) => {
                Body::Settings(settings::Settings::new(content, cx))
            }
            WindowContent::About(content) => Body::About(about::About::new(content, cx)),
        };
        Self {
            body,
            open,
            caption,
            navigation,
            modality,
            scroll: Scroll::default(),
        }
    }

    /// The Archive Manager this window presents, if it is that window.
    pub fn archive_manager(&self) -> Option<&Entity<ArchiveManager>> {
        match &self.body {
            Body::ArchiveManager(manager) => Some(manager),
            _ => None,
        }
    }

    #[cfg(test)]
    pub(crate) fn library(&self) -> Option<&Entity<LibraryView>> {
        match &self.body {
            Body::Library(library) => Some(library),
            _ => None,
        }
    }

    /// Presents the active archive and its Library in the Main window.
    pub fn set_archive(
        &mut self,
        presented: Option<(ActiveArchive, Library)>,
        freshness: Freshness,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Body::Library(library) = &self.body {
            library.update(cx, |library, cx| {
                library.set_archive(presented, freshness, window, cx)
            });
        }
    }

    /// Presents the Books collection as the saved preferences say.
    pub fn set_presentation(&mut self, presentation: Presentation, cx: &mut Context<Self>) {
        if let Body::Library(library) = &self.body {
            library.update(cx, |library, cx| library.set_presentation(presentation, cx));
        }
    }

    /// The command context of windows that support configurable commands.
    fn command_context(&self) -> Option<ShortcutContext> {
        match self.body {
            Body::Library(_) | Body::StartupFailed => Some(ShortcutContext::Library),
            Body::Settings(_) => Some(ShortcutContext::Settings),
            Body::ArchiveManager(_) | Body::About(_) => None,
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
            ShortcutCommand::OpenSettings => match self.body {
                // Settings needs the preferences that failed to load.
                Body::StartupFailed => Dispatch::Refused,
                _ if (self.open)(WindowKind::Settings, window, cx) => Dispatch::Ran,
                _ => Dispatch::Refused,
            },
            ShortcutCommand::FocusSearch => match &self.body {
                Body::Library(library) => {
                    library.update(cx, |library, cx| library.focus_search(window, cx));
                    Dispatch::Ran
                }
                _ => Dispatch::Unhandled,
            },
            ShortcutCommand::ToggleSidebar => match &self.body {
                Body::Library(library) => {
                    library.update(cx, |view, cx| view.toggle_sidebar(window, cx));
                    Dispatch::Ran
                }
                _ => Dispatch::Unhandled,
            },
            ShortcutCommand::OpenQuickActions
            | ShortcutCommand::ToggleBookNavigation
            | ShortcutCommand::ToggleAnnotations
            | ShortcutCommand::ToggleBookmark
            | ShortcutCommand::ToggleReaderSettings => Dispatch::Unhandled,
        }
    }
}

impl Render for HostWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The host installs the theme before opening any window.
        let theme = cx.global::<ui::Theme>().clone();
        // The Library's title-bar plane tracks its sidebar (LAY-002).
        let leading = match &self.body {
            Body::Library(library) => Some(ui::TitleBarLeading::Sidebar(
                library.update(cx, |view, cx| view.title_leading(&theme, window, cx)),
            )),
            _ => None,
        };
        // The shared title bar frames the window. It goes first, so anything
        // placed below the chrome sees its height in this frame.
        let title_bar = ui::title_bar(&self.caption, leading, &theme, &self.modality, window);
        let modality = &self.modality;
        let root = modality.track(div().id("host-window"), &self.navigation);
        let root = match self.command_context() {
            Some(context) => dispatch_commands(root, context, modality, cx, Self::run_command),
            None => root,
        };
        let root = root
            .tab_group()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.colors.canvas)
            .text_color(theme.colors.text)
            .typography(ui::TypeRole::Body.style(), &theme)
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
            .child(title_bar);
        // A feature view composes the whole content region below the title
        // bar and owns its scrolling (LAY-004, LAY-012).
        let page = match &mut self.body {
            Body::Library(library) => {
                return root.child(div().flex_1().min_h_0().child(library.clone()));
            }
            Body::ArchiveManager(manager) => {
                return root.child(div().flex_1().min_h_0().child(manager.clone()));
            }
            Body::StartupFailed => {
                return root.child(div().flex_1().min_h_0().child(ui::failure_state(
                    "startup-failure",
                    "Could not load preferences",
                    Some(
                        "Archeion could not read its preferences. Restore access to them, then reopen Archeion."
                            .into(),
                    ),
                    Vec::new(),
                    &self.scroll,
                    &theme,
                    modality,
                )));
            }
            Body::Settings(settings) => settings.render(&theme, modality, window),
            Body::About(about) => about.render(&theme, modality, window),
        };
        root.child(ui::scroll_area(
            div().id("window-content").flex_1().min_h_0(),
            &self.scroll,
            &theme,
            modality,
            page,
        ))
    }
}
