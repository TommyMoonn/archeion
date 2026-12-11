//! Archive Manager: the registered archives, opening, creation and recovery
//! of the archive list (DAM-001 to DAM-010, ARC-001 to ARC-008).
//!
//! The view owns its presentation, drafts and the single operation it has
//! asked for. The host owns the registry, its operations and their
//! publication to other windows: the view emits an [`ArchiveRequest`] and
//! the host answers with [`ArchiveManager::finish`]. The listing is a
//! read-only projection of the host's registry, loaded off the UI thread
//! with each archive's availability (ST-001, RT-006).
//!
//! The window is a compact utility (DAM-002, LAY-004): the saved-archive
//! catalog on its own plane at the leading edge, beside a centered task
//! column with the product identity above the entry actions or the create
//! form. When the window is too narrow for both, the catalog stacks above
//! the task at a fixed height, so neither hides the other's actions.
//! [`catalog`] draws the catalog and its inline rename, [`create`] the
//! create form, [`dialogs`] the Forget confirmation, and [`outcome`] turns
//! the host's answers into the view's state and copy.
//!
//! Each outcome shows where it belongs (CMP-031): a field's problem beside
//! that field, a row's problem in that row, and anything else in one
//! compact status line under the task. Success that is already visible,
//! such as a renamed or reconnected row, adds no message.

mod catalog;
mod create;
mod dialogs;
mod outcome;

use std::{collections::HashMap, path::PathBuf, sync::Arc, time::Instant};

use crate::library::LibraryProblem;

use domain::archive_registry::{
    ArchiveError, ArchiveId, ArchiveRegistry, Availability as Location,
};
use gpui::{
    AnyElement, App, AppContext, Context, Entity, EventEmitter, FocusHandle, InteractiveElement,
    IntoElement, ParentElement, Pixels, Rems, Render, Role, SharedString,
    StatefulInteractiveElement, Styled, Subscription, Window, div, px, rems,
};
use ui::{
    Availability, Control, ControlSize, DisplayRole, Extent, FocusModality, IconRole, Readiness,
    Scoped, Scroll, TextInput, TextInputEvent, Theme, Tone, Typography,
};

#[cfg(all(test, windows))]
mod tests;

/// The registry as the host opened it.
#[derive(Clone)]
pub enum ArchiveStore {
    Open(Arc<ArchiveRegistry>),
    /// The archive list could not be opened. Nothing in it can be listed or
    /// changed until it is reloaded or set aside.
    Unreadable(Unreadable),
}

/// Why the archive list could not be opened (PERS-012).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unreadable {
    /// Its contents are not a valid archive list.
    Damaged,
    /// A newer version of Archeion saved it.
    Newer,
    /// It could not be read now, such as while another program holds it.
    Inaccessible,
}

/// An operation the view asks its host to run. The view asks for one at a
/// time and keeps its controls unavailable until the host finishes it.
#[derive(Clone, Debug)]
pub enum ArchiveRequest {
    /// Make a registered archive active and present it.
    Open(ArchiveId),
    /// Choose a folder and open it as an archive.
    OpenFolder,
    /// Choose the folder of an unavailable archive.
    Locate(ArchiveId),
    /// Choose the parent of a new archive, starting at the current one.
    ChooseParent(Option<PathBuf>),
    /// Create, register and open a new archive.
    Create {
        parent: PathBuf,
        name: String,
    },
    Rename(ArchiveId, String),
    Forget(ArchiveId),
    /// Show the archive's folder in Explorer.
    Reveal(ArchiveId),
    /// Open the unreadable archive list again.
    Reload,
    /// Set the unreadable archive list aside and start an empty one.
    Reset,
}

/// What the host did for a request.
#[derive(Debug)]
pub enum ArchiveDone {
    /// The picker was dismissed. Nothing changed.
    Cancelled,
    /// The archive is active and presented; the host closes this window.
    Opened,
    Parent(PathBuf),
    Located,
    Renamed,
    Forgotten,
    Revealed,
    /// The host offers the store again with [`ArchiveManager::set_store`].
    Reloaded,
    /// The unreadable list was kept under this name in Archeion's data folder.
    Reset(Option<String>),
}

/// Why a request did not complete.
#[derive(Debug)]
pub enum ArchiveFailure {
    Refused(ArchiveError),
    /// The Windows folder picker could not open.
    Picker,
    /// Explorer could not open the archive's folder.
    Explorer,
    /// The archive list could still not be opened or set aside.
    Store(Unreadable),
    /// The archive is active, but the Library window could not open.
    Window,
    /// The archive was added to the list but could not be opened. The host
    /// refreshes the list, from which it can be opened again.
    Added(ArchiveError),
    /// The archive's Library could not be prepared, so the archive was not
    /// opened and the Library keeps what it presented. `added` when the
    /// archive was newly added to the list, from which it can be opened again.
    Library {
        problem: LibraryProblem,
        added: bool,
    },
}

pub type ArchiveResult = Result<ArchiveDone, ArchiveFailure>;

/// The archive the Library presents: its identity, name and folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActiveArchive {
    pub id: ArchiveId,
    pub name: String,
    pub path: PathBuf,
    /// The registered root the Library reads, which may be a verbatim path.
    pub root: PathBuf,
}

/// One registered archive as listed, with the availability checked for this
/// listing.
#[derive(Clone, Debug, PartialEq)]
struct Row {
    id: ArchiveId,
    name: SharedString,
    path: SharedString,
    location: Location,
}

#[derive(Debug, PartialEq)]
struct Listing {
    rows: Vec<Row>,
    active: Option<ArchiveId>,
}

/// The listing has one scope: the archive list. A refresh keeps the rows
/// shown until its replacement publishes (STATE-025).
type ListingState = Scoped<(), Listing, std::io::ErrorKind>;

/// The destination a create form shows, for its parent and typed name.
type Destination = Scoped<(PathBuf, String), PathBuf, ArchiveError>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Page {
    List,
    Create,
}

/// The operation the view is waiting for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Busy {
    Open(ArchiveId),
    OpenFolder,
    Locate(ArchiveId),
    ChooseParent,
    Create,
    Rename(ArchiveId),
    Forget(ArchiveId),
    Reveal(ArchiveId),
    Reload,
    Reset,
}

impl Busy {
    /// Operations after which the archive opens: the window waits for them.
    fn opens(self) -> bool {
        matches!(self, Self::Open(_) | Self::OpenFolder | Self::Create)
    }
}

/// The outcome of the last operation that belongs to no field or row,
/// shown in the status line under the task.
type Feedback = (Tone, SharedString);

fn error(message: impl Into<SharedString>) -> Option<Feedback> {
    Some((Tone::Error, message.into()))
}

/// A registered archive whose name is being edited in its row.
struct Renaming {
    id: ArchiveId,
    /// Why the last attempt to save was refused, until the next edit.
    error: Option<SharedString>,
}

/// Problems with the create form, each shown beside its field.
#[derive(Default)]
struct CreateErrors {
    name: Option<SharedString>,
    location: Option<SharedString>,
    form: Option<SharedString>,
}

struct Focus {
    /// The task region, which waits while an archive opens.
    owner: FocusHandle,
    /// The catalog, which waits for the listing.
    list: FocusHandle,
    open_folder: FocusHandle,
    create: FocusHandle,
    back: FocusHandle,
    browse: FocusHandle,
    submit: FocusHandle,
    retry: FocusHandle,
    reset: FocusHandle,
    dialog: FocusHandle,
    dialog_cancel: FocusHandle,
    dialog_confirm: FocusHandle,
    rename_save: FocusHandle,
    rows: HashMap<ArchiveId, [FocusHandle; 2]>,
}

/// The catalog's width: the reference 286 logical pixels, in rems so that
/// enlarged text widens it with its rows.
const CATALOG_WIDTH: Rems = rems(286. / 16.);
/// The widest the task column grows: the reference 440 logical pixels.
const TASK_WIDTH: Rems = rems(440. / 16.);
/// Narrower than this, the catalog stacks above the task: the reference
/// layout's 760-pixel breakpoint, in rems so enlarged text stacks sooner.
const STACK_WIDTH: Rems = rems(760. / 16.);
/// The stacked catalog's fixed height, which keeps the task below it in
/// place whether the list is empty, short or long.
const STACKED_CATALOG_HEIGHT: Rems = rems(220. / 16.);

pub struct ArchiveManager {
    store: ArchiveStore,
    listing: ListingState,
    modality: FocusModality,
    focus: Focus,
    /// The catalog's list.
    scroll: Scroll,
    /// The task region, or the whole window when the catalog stacks.
    page_scroll: Scroll,
    /// The laid-out width of each row's name and path, to tell when either
    /// is clipped.
    lines: HashMap<ArchiveId, [Extent; 2]>,
    page: Page,
    /// When the shown page last changed and whether it moved forward, for
    /// its entry.
    turned: Option<(Instant, bool)>,
    busy: Option<Busy>,
    feedback: Option<Feedback>,
    /// The archive whose row reports why its last operation failed, such as
    /// a folder Explorer could not show (DAM-005).
    row_issue: Option<(ArchiveId, SharedString)>,
    renaming: Option<Renaming>,
    /// The archive the Forget confirmation is open for.
    forgetting: Option<ArchiveId>,
    forget_error: Option<SharedString>,
    rename: Entity<TextInput>,
    name: Entity<TextInput>,
    parent: Option<PathBuf>,
    destination: Destination,
    errors: CreateErrors,
    _events: [Subscription; 2],
}

impl EventEmitter<ArchiveRequest> for ArchiveManager {}

/// While another archive operation runs, every action that would start one
/// is unavailable, so none can be submitted twice (DAM-008).
const BUSY: &str = "Unavailable while an archive operation is in progress.";
const UNREADABLE: &str = "Unavailable until the archive list can be read.";

impl ArchiveManager {
    pub fn new(
        store: ArchiveStore,
        modality: &FocusModality,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let rename = cx.new(|cx| {
            TextInput::new("rename-archive", "Archive name", modality, cx)
                .required()
                .labelled_by_row()
        });
        let name = cx.new(|cx| {
            TextInput::new("new-archive-name", "Folder name", modality, cx)
                .required()
                .placeholder("Light novels")
                .labelled_by_row()
        });
        let keyboard = modality.clone();
        let rename_events =
            cx.subscribe_in(
                &rename,
                window,
                move |view, _, event, window, cx| match event {
                    TextInputEvent::Submitted => {
                        keyboard.keyboard_input(window);
                        view.save_name(window, cx);
                    }
                    TextInputEvent::Cancelled => {
                        keyboard.keyboard_input(window);
                        view.cancel_rename(window, cx);
                    }
                    TextInputEvent::Changed => {
                        if let Some(renaming) = &mut view.renaming {
                            renaming.error = None;
                        }
                        cx.notify();
                    }
                },
            );
        let keyboard = modality.clone();
        let name_events = cx.subscribe_in(&name, window, move |view, _, event, window, cx| {
            match event {
                TextInputEvent::Submitted => {
                    keyboard.keyboard_input(window);
                    view.create(window, cx);
                }
                // Escape in the form returns to the list, as Back does.
                TextInputEvent::Cancelled => {
                    keyboard.keyboard_input(window);
                    view.show_list(window, cx);
                }
                TextInputEvent::Changed => {
                    view.errors.name = None;
                    view.errors.form = None;
                    view.check_destination(cx);
                }
            }
        });
        let tab = |cx: &mut Context<Self>| cx.focus_handle().tab_stop(true);
        let focus = Focus {
            owner: cx.focus_handle(),
            list: cx.focus_handle(),
            open_folder: tab(cx),
            create: tab(cx),
            back: tab(cx),
            browse: tab(cx),
            submit: tab(cx),
            retry: tab(cx),
            reset: tab(cx),
            dialog: cx.focus_handle(),
            dialog_cancel: tab(cx),
            dialog_confirm: tab(cx),
            rename_save: tab(cx),
            rows: HashMap::new(),
        };
        let mut view = Self {
            store,
            listing: Scoped::default(),
            modality: modality.clone(),
            focus,
            scroll: Scroll::default(),
            page_scroll: Scroll::default(),
            lines: HashMap::new(),
            page: Page::List,
            turned: None,
            busy: None,
            feedback: None,
            row_issue: None,
            renaming: None,
            forgetting: None,
            forget_error: None,
            rename,
            name,
            parent: None,
            destination: Scoped::default(),
            errors: CreateErrors::default(),
            _events: [rename_events, name_events],
        };
        view.refresh(cx);
        view
    }

    /// Reads the archive list again, as after the host published a change.
    /// The rows already shown stay until the new listing replaces them.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        let ArchiveStore::Open(registry) = &self.store else {
            self.listing.cancel();
            return;
        };
        let registry = Arc::clone(registry);
        let work = cx.background_spawn(async move {
            let current = registry.read().map_err(|error| error.kind())?;
            let mut archives: Vec<_> = current.archives().iter().collect();
            // Most recently opened first, then most recently added.
            archives.sort_by(|left, right| {
                right
                    .last_opened_at_ms
                    .cmp(&left.last_opened_at_ms)
                    .then(right.registered_at_ms.cmp(&left.registered_at_ms))
            });
            let rows = archives
                .into_iter()
                .map(|archive| Row {
                    id: archive.id,
                    name: archive.display_name.clone().into(),
                    path: archive.display_path().to_string_lossy().into_owned().into(),
                    location: archive.availability(),
                })
                .collect();
            Ok(Listing {
                rows,
                active: current.active().map(|archive| archive.id),
            })
        });
        self.listing
            .load((), work, |view: &mut Self| &mut view.listing, cx);
    }

    /// Replaces the store after the host reopened or reset it.
    pub fn set_store(&mut self, store: ArchiveStore, cx: &mut Context<Self>) {
        self.store = store;
        self.listing = Scoped::default();
        self.refresh(cx);
        cx.notify();
    }

    fn name_of(&self, id: ArchiveId) -> SharedString {
        self.rows()
            .and_then(|listing| listing.rows.iter().find(|row| row.id == id))
            .map_or_else(|| "the archive".into(), |row| row.name.clone())
    }

    fn rows(&self) -> Option<&Listing> {
        match self.listing.readiness() {
            Readiness::Ready(current) => Some(current.value),
            _ => None,
        }
    }

    fn request(&mut self, busy: Busy, request: ArchiveRequest, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        self.busy = Some(busy);
        // A new operation replaces the report of the last one.
        self.feedback = None;
        self.row_issue = None;
        cx.emit(request);
        cx.notify();
    }

    fn availability(&self) -> Availability {
        match (&self.store, self.busy) {
            (_, Some(_)) => Availability::Unavailable(BUSY),
            (ArchiveStore::Unreadable(_), None) => Availability::Unavailable(UNREADABLE),
            (ArchiveStore::Open(_), None) => Availability::Available,
        }
    }
}

/// Requests an action of the view from a control.
fn act(
    cx: &Context<ArchiveManager>,
    action: impl Fn(&mut ArchiveManager, &mut Window, &mut Context<ArchiveManager>) + 'static,
) -> impl Fn(&mut Window, &mut App) + 'static {
    let view = cx.entity().downgrade();
    move |window, cx| {
        let _ = view.update(cx, |view, cx| action(view, window, cx));
    }
}

impl Render for ArchiveManager {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.global::<Theme>().clone();
        let available = self.availability();
        // The window's content region, below its title bar.
        let viewport = self.modality.content_size(window);
        let stacked = viewport.width < STACK_WIDTH.to_pixels(window.rem_size());
        let catalog = self.render_catalog(available, stacked, &theme, window, cx);
        let task = self.render_task(available, viewport.height, &theme, window, cx);
        let dialog = self.render_dialog(&theme, window, cx);
        let root = div()
            .id("archive-manager")
            .size_full()
            .bg(theme.colors.canvas);
        let m = &self.modality;
        let root = if stacked {
            // One scroll owner for the window; the catalog keeps its own
            // list inside its fixed height (LAY-012, LAY-014).
            root.child(ui::scroll_area(
                div().id("archive-manager-page").size_full(),
                &self.page_scroll,
                &theme,
                m,
                div().flex().flex_col().w_full().child(catalog).child(task),
            ))
        } else {
            root.flex().child(catalog).child(ui::scroll_area(
                div().id("archive-task-region").flex_1().min_w_0().h_full(),
                &self.page_scroll,
                &theme,
                m,
                task,
            ))
        };
        root.children(dialog)
    }
}

impl ArchiveManager {
    /// The centered task column: the product identity above the entry
    /// actions or the create form, and the task's status beneath. Its top
    /// edge depends only on the window's height, so feedback that appears
    /// below never moves the identity or the actions (DSN-004).
    fn render_task(
        &mut self,
        available: Availability,
        height: Pixels,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = &theme.colors;
        let identity = div()
            .flex()
            .flex_col()
            .items_center()
            .gap_3()
            .text_center()
            .child(ui::logo(ui::layout::ARCHIVE_MANAGER_LOGO, theme, window))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .id("product-name")
                            .role(Role::Heading)
                            .aria_level(1)
                            .aria_label("Archeion")
                            .typography(DisplayRole::Compact.style(px(0.)), theme)
                            .text_color(c.text_strong)
                            .child("Archeion"),
                    )
                    .child(div().text_color(c.muted).child("Manage archives")),
            );
        let page = match self.page {
            Page::List => self.render_entry(available, theme, window, cx),
            Page::Create => self.render_form(theme, window, cx),
        };
        let page = ui::page_entry(div().child(page), self.turned, theme, window);
        let feedback = ui::status_line("archive-feedback", self.feedback.clone(), theme);
        // An archive that is opening is this window's one wait: the
        // indicator stands in the status slot under the action that started
        // it, which keeps its height whether or not anything shows there
        // (STATE-006, STATE-014, DAM-009).
        let opening = self.busy.is_some_and(Busy::opens);
        let status = ui::loading(
            div()
                .id("archive-status")
                .flex()
                .flex_col()
                .min_h(ControlSize::Prominent.height()),
            &self.focus.owner,
            opening,
            "Archive Manager",
            theme,
            &self.modality,
        )
        .child(feedback);
        // A taller window lowers the column a little, within limits.
        let top = (height * 0.06).clamp(px(24.), px(64.));
        div()
            .flex()
            .flex_col()
            .items_center()
            .w_full()
            .pt(top)
            .pb_8()
            .px_8()
            .child(
                div()
                    .debug_selector(|| "archive-task".into())
                    .flex()
                    .flex_col()
                    .gap_6()
                    .w_full()
                    .max_w(TASK_WIDTH)
                    .min_w_0()
                    .child(identity)
                    .child(page)
                    .child(status),
            )
            .into_any_element()
    }

    /// Open existing and Create new as one action group (DAM-005, DAM-006).
    fn render_entry(
        &mut self,
        available: Availability,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let m = &self.modality;
        div()
            .id("archive-actions")
            .flex()
            .flex_col()
            .gap_0p5()
            .p_1p5()
            .rounded(ui::layout::radius::MENU)
            .border(ui::layout::BORDER)
            // A contrast theme draws each row's own boundary; a second one
            // around them would nest frames.
            .border_color(if theme.colors.contrast {
                gpui::transparent_black()
            } else {
                theme.colors.divider
            })
            .bg(theme.colors.panel)
            .child(ui::action_row(
                Control {
                    id: "open-folder",
                    label: "Open existing folder…".into(),
                    description: Some("Use a folder that contains your EPUB books."),
                    focus: &self.focus.open_folder,
                    availability: available,
                },
                IconRole::FolderOpen,
                theme,
                m,
                window,
                act(cx, |view, _, cx| {
                    view.request(Busy::OpenFolder, ArchiveRequest::OpenFolder, cx)
                }),
            ))
            .child(ui::action_row(
                Control {
                    id: "create-archive",
                    label: "Create new archive…".into(),
                    description: Some("Start with a new, empty folder."),
                    focus: &self.focus.create,
                    availability: available,
                },
                IconRole::AddFolder,
                theme,
                m,
                window,
                act(cx, |view, window, cx| view.show_create(window, cx)),
            ))
            .into_any_element()
    }
}
