//! Archive Manager: the registered archives, opening, creation and recovery
//! of the archive list (DAM-001 to DAM-010, ARC-001 to ARC-008).
//!
//! The view owns its presentation, drafts and the single operation it has
//! asked for. The host owns the registry, its operations and their
//! publication to other windows: the view emits an [`ArchiveRequest`] and
//! the host answers with [`ArchiveManager::finish`]. The listing is a
//! read-only projection of the host's registry, loaded off the UI thread
//! with each archive's availability (ST-001, RT-006).

use std::{collections::HashMap, path::PathBuf, rc::Rc, sync::Arc};

use crate::library::LibraryProblem;

use domain::archive_registry::{
    ArchiveError, ArchiveId, ArchiveRegistry, Availability as Location, NameProblem,
    create_destination, validate_folder_name,
};
use gpui::{
    AnyElement, App, AppContext, Context, Entity, EventEmitter, FocusHandle, InteractiveElement,
    IntoElement, ParentElement, Render, Role, SharedString, StatefulInteractiveElement, Styled,
    Subscription, Window, div, prelude::FluentBuilder,
};
use ui::{
    Availability, ButtonVariant, Control, Dialog, Dismiss, FocusModality, IconRole, Menu, MenuItem,
    Readiness, Scoped, Scroll, TextInput, TextInputEvent, Theme, Tone, TypeRole, Typography,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Open {
    Rename(ArchiveId),
    Forget(ArchiveId),
}

/// A message about the last operation, shown under the page's actions.
#[derive(Clone, Debug, PartialEq)]
struct Feedback {
    tone: Tone,
    title: SharedString,
    detail: Option<SharedString>,
}

impl Feedback {
    fn error(title: impl Into<SharedString>, detail: impl Into<SharedString>) -> Self {
        Self {
            tone: Tone::Error,
            title: title.into(),
            detail: Some(detail.into()),
        }
    }
}

/// Problems with the create form, each shown beside its field.
#[derive(Default)]
struct CreateErrors {
    name: Option<SharedString>,
    location: Option<SharedString>,
    form: Option<SharedString>,
}

struct Focus {
    owner: FocusHandle,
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
    rows: HashMap<ArchiveId, [FocusHandle; 2]>,
}

pub struct ArchiveManager {
    store: ArchiveStore,
    listing: ListingState,
    modality: FocusModality,
    focus: Focus,
    scroll: Scroll,
    page: Page,
    busy: Option<Busy>,
    feedback: Option<Feedback>,
    dialog: Option<Open>,
    dialog_error: Option<SharedString>,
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
        let rename =
            cx.new(|cx| TextInput::new("rename-archive", "Archive name", modality, cx).required());
        let name = cx.new(|cx| {
            TextInput::new("new-archive-name", "Folder name", modality, cx)
                .required()
                .placeholder("Light novels")
        });
        let keyboard = modality.clone();
        let rename_events =
            cx.subscribe_in(
                &rename,
                window,
                move |view, _, event, window, cx| match event {
                    TextInputEvent::Submitted => {
                        keyboard.keyboard_input(window);
                        if let Some(Open::Rename(id)) = view.dialog {
                            view.save_name(id, cx);
                        }
                    }
                    TextInputEvent::Cancelled => {
                        keyboard.keyboard_input(window);
                        view.close_dialog(cx);
                    }
                    TextInputEvent::Changed => {
                        view.dialog_error = None;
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
            rows: HashMap::new(),
        };
        let mut view = Self {
            store,
            listing: Scoped::default(),
            modality: modality.clone(),
            focus,
            scroll: Scroll::default(),
            page: Page::List,
            busy: None,
            feedback: None,
            dialog: None,
            dialog_error: None,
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

    /// Settles the operation the view asked for.
    pub fn finish(&mut self, result: ArchiveResult, window: &mut Window, cx: &mut Context<Self>) {
        let Some(busy) = self.busy.take() else {
            return;
        };
        match (busy, result) {
            (_, Ok(ArchiveDone::Cancelled)) => {}
            (_, Ok(ArchiveDone::Opened)) => {
                self.feedback = None;
                self.reset_form(window, cx);
            }
            (_, Ok(ArchiveDone::Parent(parent))) => {
                self.parent = Some(parent);
                self.errors.location = None;
                self.errors.form = None;
                self.check_destination(cx);
            }
            (Busy::Locate(id), Ok(ArchiveDone::Located)) => {
                self.feedback = Some(Feedback {
                    tone: Tone::Success,
                    title: format!("{} is available again.", self.name_of(id)).into(),
                    detail: None,
                });
            }
            (_, Ok(ArchiveDone::Renamed | ArchiveDone::Forgotten)) => {
                self.dialog = None;
                self.dialog_error = None;
            }
            (_, Ok(ArchiveDone::Located | ArchiveDone::Revealed | ArchiveDone::Reloaded)) => {}
            (_, Ok(ArchiveDone::Reset(kept))) => {
                self.feedback = Some(Feedback {
                    tone: Tone::Success,
                    title: "Started a new archive list.".into(),
                    detail: kept.map(|kept| {
                        format!("The unreadable list was kept as {kept} in Archeion's data folder.")
                            .into()
                    }),
                });
            }
            (_, Err(ArchiveFailure::Added(error))) => {
                // The new archive is in the list now; a retried form would
                // only meet it as a conflict.
                self.reset_form(window, cx);
                let detail = match error {
                    ArchiveError::Location(_) => saved_location_problem(&error),
                    _ => "Open it from the list to try again.",
                };
                self.feedback = Some(Feedback::error(
                    "The archive was added to the list but could not be opened",
                    detail,
                ));
            }
            (busy, Err(ArchiveFailure::Library { problem, added })) => {
                // A new archive is in the list now; a retried form would
                // only meet it as a conflict.
                if added {
                    self.reset_form(window, cx);
                }
                let title = match busy {
                    Busy::Open(id) => format!("Could not open {}", self.name_of(id)),
                    _ => "Could not open the archive".into(),
                };
                let detail = match problem {
                    LibraryProblem::Folder => {
                        "Archeion could not read the archive's folder. Check that it is available, then try again."
                    }
                    LibraryProblem::Data => {
                        "Archeion could not read the archive's list of books. Try again."
                    }
                };
                let detail = if added {
                    format!(
                        "{detail} The archive was added to the list, so you can open it from there."
                    )
                } else {
                    detail.into()
                };
                self.feedback = Some(Feedback::error(title, detail));
            }
            (busy, Err(failure)) => self.failed(busy, failure),
        }
        cx.notify();
    }

    fn failed(&mut self, busy: Busy, failure: ArchiveFailure) {
        let unreadable = match failure {
            ArchiveFailure::Store(unreadable) => unreadable,
            ArchiveFailure::Picker => {
                let message = "The Windows folder picker could not open. Try again.";
                match busy {
                    Busy::ChooseParent => self.errors.location = Some(message.into()),
                    _ => {
                        self.feedback = Some(Feedback::error("Could not choose a folder", message))
                    }
                }
                return;
            }
            ArchiveFailure::Added(_) | ArchiveFailure::Library { .. } => return,
            ArchiveFailure::Window => {
                self.feedback = Some(Feedback::error(
                    "Could not show the Library",
                    "Archeion could not open its main window. Try again.",
                ));
                return;
            }
            ArchiveFailure::Explorer => {
                let Busy::Reveal(id) = busy else { return };
                self.feedback = Some(Feedback::error(
                    format!("Could not show {} in Explorer", self.name_of(id)),
                    "Explorer did not open the folder. Try again.",
                ));
                return;
            }
            ArchiveFailure::Refused(error) => {
                self.refused(busy, error);
                return;
            }
        };
        self.store = ArchiveStore::Unreadable(unreadable);
        self.listing = Scoped::default();
        self.feedback = Some(Feedback::error(
            match busy {
                Busy::Reset => "Could not start a new archive list",
                _ => "The archive list still cannot be read",
            },
            unreadable_guidance(unreadable),
        ));
    }

    /// Copy for a refused operation, beside the field or target it concerns
    /// (DAM-007, COPY-012 to COPY-015). Entered values stay.
    fn refused(&mut self, busy: Busy, error: ArchiveError) {
        match busy {
            Busy::Create => match error {
                ArchiveError::InvalidName(problem) => {
                    self.errors.name = Some(folder_name_problem(problem).into());
                }
                ArchiveError::DestinationExists => {
                    self.errors.name = Some(
                        "A file or folder with this name already exists in this location. Choose another name."
                            .into(),
                    );
                }
                ArchiveError::Location(_) => {
                    self.errors.location = Some(
                        "Archeion cannot create a folder in this location. Choose another location."
                            .into(),
                    );
                }
                ArchiveError::Conflict(_) => {
                    self.errors.name = Some(
                        "A saved archive uses this folder. Choose another name or location.".into(),
                    );
                }
                ArchiveError::Incomplete { destination, .. } => {
                    self.errors.form = Some(
                        format!(
                            "The archive could not be created, and Archeion could not remove the new folder {}. Delete it if you do not need it.",
                            destination.display()
                        )
                        .into(),
                    );
                }
                _ => {
                    self.errors.form = Some("The archive could not be created. Try again.".into());
                }
            },
            Busy::Rename(_) => {
                self.dialog_error = Some(match error {
                    ArchiveError::InvalidName(problem) => display_name_problem(problem).into(),
                    ArchiveError::NotRegistered => "This archive is no longer in the list.".into(),
                    _ => "The name could not be saved. Try again.".into(),
                });
            }
            Busy::Forget(_) => {
                self.dialog_error = Some(match error {
                    ArchiveError::NotRegistered => "This archive is no longer in the list.".into(),
                    _ => "The archive list could not be updated. Try again.".into(),
                });
            }
            Busy::Open(id) | Busy::Reveal(id) => {
                let name = self.name_of(id);
                let title = match busy {
                    Busy::Reveal(_) => format!("Could not show {name} in Explorer"),
                    _ => format!("Could not open {name}"),
                };
                self.feedback = Some(Feedback::error(title, saved_location_problem(&error)));
            }
            Busy::OpenFolder | Busy::Locate(_) => {
                let title = match busy {
                    Busy::Locate(id) => format!("Could not locate {}", self.name_of(id)),
                    _ => "Could not open this folder".to_owned(),
                };
                let detail = match error {
                    ArchiveError::Conflict(other) => format!(
                        "This folder is already saved as {}. Choose this archive's own folder.",
                        self.name_of(other)
                    ),
                    ArchiveError::StillAvailable => {
                        "Its saved folder is available again. Open it from the list.".to_owned()
                    }
                    ArchiveError::Location(Location::Unsupported) => "Choose an ordinary folder. Archeion cannot open its own storage folders, links to other locations or files as archives.".to_owned(),
                    ArchiveError::Location(_) => {
                        "Archeion cannot access this folder. Check the drive and your permissions, then try again.".to_owned()
                    }
                    ArchiveError::NotRegistered => "This archive is no longer in the list.".to_owned(),
                    _ => "The archive list could not be updated. Try again.".to_owned(),
                };
                self.feedback = Some(Feedback::error(title, detail));
            }
            Busy::ChooseParent | Busy::Reload | Busy::Reset => {
                self.feedback = Some(Feedback::error(
                    "The operation did not complete",
                    "Try again.",
                ));
            }
        }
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
        if !matches!(busy, Busy::Rename(_) | Busy::Forget(_)) {
            self.feedback = None;
        }
        cx.emit(request);
        cx.notify();
    }

    fn open_dialog(&mut self, open: Open, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        if let Open::Rename(id) = open {
            let name = self.name_of(id);
            self.rename
                .update(cx, |input, cx| input.set_text(&name, window, cx));
        }
        self.dialog = Some(open);
        self.dialog_error = None;
        cx.notify();
    }

    fn close_dialog(&mut self, cx: &mut Context<Self>) {
        if matches!(self.busy, Some(Busy::Rename(_) | Busy::Forget(_))) {
            return;
        }
        self.dialog = None;
        self.dialog_error = None;
        cx.notify();
    }

    fn save_name(&mut self, id: ArchiveId, cx: &mut Context<Self>) {
        let name = self.rename.read(cx).text().trim().to_owned();
        if name.is_empty() {
            return;
        }
        self.request(Busy::Rename(id), ArchiveRequest::Rename(id, name), cx);
    }

    fn show_create(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        self.page = Page::Create;
        self.feedback = None;
        let name = self.name.read(cx).focus_handle().clone();
        window.focus(&name, cx);
        cx.notify();
    }

    fn show_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.page != Page::Create || self.busy.is_some() {
            return;
        }
        self.page = Page::List;
        // The form keeps its values for a later return (DAM-007).
        window.focus(&self.focus.create, cx);
        cx.notify();
    }

    fn reset_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.page = Page::List;
        self.parent = None;
        self.errors = CreateErrors::default();
        self.destination = Scoped::default();
        self.name
            .update(cx, |input, cx| input.set_text("", window, cx));
    }

    /// Checks the new folder's destination as the name or parent changes. The
    /// filesystem is consulted off the UI thread; only the latest check
    /// publishes.
    fn check_destination(&mut self, cx: &mut Context<Self>) {
        let name = self.name.read(cx).text().to_owned();
        let Some(parent) = self.parent.clone() else {
            self.destination = Scoped::default();
            cx.notify();
            return;
        };
        if validate_folder_name(&name).is_err() {
            self.destination = Scoped::default();
            cx.notify();
            return;
        }
        let scope = (parent.clone(), name.clone());
        let work = cx.background_spawn(async move { create_destination(&parent, &name) });
        self.destination
            .load(scope, work, |view: &mut Self| &mut view.destination, cx);
    }

    /// Why the form cannot be submitted now, if it cannot.
    fn create_blocked(&self, cx: &App) -> Option<&'static str> {
        let name = self.name.read(cx).text();
        if name.trim().is_empty() {
            return Some("Enter a folder name.");
        }
        if validate_folder_name(name).is_err() {
            return Some("Correct the folder name.");
        }
        if self.parent.is_none() {
            return Some("Choose a location.");
        }
        match self.destination.readiness() {
            Readiness::Ready(current) if current.refresh_failed.is_none() => None,
            Readiness::Failed(_) | Readiness::Ready(_) => Some("Correct the problem shown above."),
            Readiness::Idle | Readiness::Pending => {
                Some("The new folder's location is not confirmed yet.")
            }
        }
    }

    fn create(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        let name = self.name.read(cx).text().to_owned();
        if let Err(problem) = validate_folder_name(&name) {
            self.errors.name = Some(folder_name_problem(problem).into());
            let field = self.name.read(cx).focus_handle().clone();
            window.focus(&field, cx);
            cx.notify();
            return;
        }
        let Some(parent) = self.parent.clone() else {
            self.errors.location = Some("Choose a location for the new archive folder.".into());
            window.focus(&self.focus.browse, cx);
            cx.notify();
            return;
        };
        if self.create_blocked(cx).is_some() {
            return;
        }
        self.errors = CreateErrors::default();
        self.request(Busy::Create, ArchiveRequest::Create { parent, name }, cx);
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

fn folder_name_problem(problem: NameProblem) -> &'static str {
    match problem {
        NameProblem::Empty => "Enter a folder name.",
        NameProblem::TooLong => "Use a folder name of 255 characters or fewer.",
        NameProblem::ControlCharacter => "Remove the control characters from the folder name.",
        NameProblem::TrailingSpaceOrPeriod => "A folder name cannot end with a space or a period.",
        NameProblem::PathSeparator => "A folder name cannot contain \\ or /.",
        NameProblem::InvalidCharacter => "A folder name cannot contain < > : \" | ? or *.",
        NameProblem::ReservedDevice => "Windows reserves this name. Choose another folder name.",
        NameProblem::AppOwned => {
            "Archeion reserves this name for its storage. Choose another folder name."
        }
    }
}

fn display_name_problem(problem: NameProblem) -> &'static str {
    match problem {
        NameProblem::TooLong => "Use a name of 255 characters or fewer.",
        NameProblem::ControlCharacter => "Remove the control characters from the name.",
        _ => "Enter a name.",
    }
}

/// Why a saved archive's folder cannot be used now (DAM-005, ARC-005).
fn saved_location_problem(error: &ArchiveError) -> &'static str {
    match error {
        ArchiveError::Location(Location::Missing) => {
            "Its folder was not found at the saved location. Reconnect its drive, or locate the folder if it moved."
        }
        ArchiveError::Location(Location::Inaccessible) => {
            "Archeion cannot access its folder. Check the drive, network location and your permissions, then try again."
        }
        ArchiveError::Location(Location::Unsupported) => {
            "Its saved location is no longer a folder Archeion can open. Locate the archive's folder."
        }
        ArchiveError::NotRegistered => "This archive is no longer in the list.",
        _ => "The archive list could not be updated. Try again.",
    }
}

fn location_status(location: Location) -> Option<&'static str> {
    match location {
        Location::Available => None,
        Location::Missing => Some("Folder not found"),
        Location::Inaccessible => Some("Folder cannot be accessed"),
        Location::Unsupported => Some("Not a folder Archeion can open"),
    }
}

fn unreadable_guidance(unreadable: Unreadable) -> &'static str {
    match unreadable {
        Unreadable::Damaged => {
            "The saved archive list is damaged. Start a new list to continue; Archeion keeps the damaged list in its data folder. Your archive folders and books are not changed."
        }
        Unreadable::Newer => {
            "A newer version of Archeion saved the archive list. Use that version, or start a new list; Archeion keeps the newer list in its data folder."
        }
        Unreadable::Inaccessible => {
            "Archeion could not read the archive list. Close other copies of Archeion and check your access to its data folder, then try again."
        }
    }
}

impl Render for ArchiveManager {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.global::<Theme>().clone();
        let available = self.availability();
        let header = div()
            .flex()
            .flex_col()
            .items_start()
            .gap_2()
            .child(ui::logo(ui::layout::ARCHIVE_MANAGER_LOGO, &theme))
            .child(
                div()
                    .id("product-name")
                    .role(Role::Heading)
                    .aria_level(1)
                    .aria_label("Archeion")
                    .typography(TypeRole::PageTitle.style(), &theme)
                    .child("Archeion"),
            )
            .child(
                div()
                    .text_color(theme.colors.muted)
                    .child("Manage archives"),
            );
        let list = self.render_list(available, &theme, window, cx);
        let page = match self.page {
            Page::List => self.render_actions(available, &theme, window, cx),
            Page::Create => self.render_form(&theme, window, cx),
        };
        let feedback = self.feedback.clone().map(|feedback| {
            ui::notice(
                "archive-feedback",
                feedback.tone,
                feedback.title,
                feedback.detail,
                Vec::new(),
                None,
                &theme,
            )
        });
        let dialog = self.render_dialog(&theme, window, cx);
        // One owner waits for the listing and for an archive that is opening,
        // so the window shows at most one indicator (STATE-006, DAM-009).
        let pending = matches!(self.listing.readiness(), Readiness::Pending)
            || self.busy.is_some_and(Busy::opens);
        let body = div()
            .id("archive-manager-body")
            .flex()
            .flex_wrap()
            .items_start()
            .gap_6()
            .child(list)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .flex_basis(gpui::rems(20.))
                    .flex_grow(1.)
                    .min_w_0()
                    .child(page)
                    .children(feedback),
            );
        div()
            .id("archive-manager")
            .flex()
            .flex_col()
            .gap_6()
            .w_full()
            .child(header)
            .child(ui::loading(
                body,
                &self.focus.owner,
                pending,
                "Archive Manager",
                &theme,
                &self.modality,
            ))
            .children(dialog)
    }
}

impl ArchiveManager {
    fn render_list(
        &mut self,
        available: Availability,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let m = self.modality.clone();
        let region = div()
            .id("archives")
            .track_focus(&self.focus.list)
            .role(Role::Group)
            .aria_label("Archives")
            .flex()
            .flex_col()
            .gap_2()
            .flex_basis(gpui::rems(18.))
            .flex_grow(1.)
            .min_w_0()
            .child(
                div()
                    .id("archives-heading")
                    .role(Role::Heading)
                    .aria_level(2)
                    .aria_label("Archives")
                    .typography(TypeRole::SmallTitle.style(), theme)
                    .child("Archives"),
            );
        let unreadable = match &self.store {
            ArchiveStore::Unreadable(unreadable) => Some(*unreadable),
            ArchiveStore::Open(_) => None,
        };
        if let Some(unreadable) = unreadable {
            let busy = if self.busy.is_some() {
                Availability::Unavailable(BUSY)
            } else {
                Availability::Available
            };
            let mut actions = vec![
                ui::button(
                    Control {
                        id: "reload-archives",
                        label: "Try again".into(),
                        description: None,
                        focus: &self.focus.retry,
                        availability: busy,
                    },
                    ButtonVariant::Secondary,
                    theme,
                    &m,
                    window,
                    act(cx, |view, _, cx| {
                        view.request(Busy::Reload, ArchiveRequest::Reload, cx)
                    }),
                )
                .into_any_element(),
            ];
            if unreadable != Unreadable::Inaccessible {
                actions.push(
                    ui::button(
                        Control {
                            id: "reset-archives",
                            label: "Start a new list".into(),
                            description: None,
                            focus: &self.focus.reset,
                            availability: busy,
                        },
                        ButtonVariant::Secondary,
                        theme,
                        &m,
                        window,
                        act(cx, |view, _, cx| {
                            view.request(Busy::Reset, ArchiveRequest::Reset, cx)
                        }),
                    )
                    .into_any_element(),
                );
            }
            return region
                .child(ui::failure_state(
                    "archives-unreadable",
                    "The archive list could not be read",
                    Some(unreadable_guidance(unreadable).into()),
                    actions,
                    &self.scroll,
                    theme,
                    &m,
                ))
                .into_any_element();
        }
        let listing = match self.listing.readiness() {
            Readiness::Ready(current) => Some(current.value),
            Readiness::Failed(_) => {
                return region
                    .child(ui::failure_state(
                        "archives-failed",
                        "The archive list could not be read",
                        Some("Archeion could not read the saved archives. Try again.".into()),
                        vec![
                            ui::button(
                                Control {
                                    id: "reload-listing",
                                    label: "Try again".into(),
                                    description: None,
                                    focus: &self.focus.retry,
                                    availability: Availability::Available,
                                },
                                ButtonVariant::Secondary,
                                theme,
                                &m,
                                window,
                                act(cx, |view, _, cx| view.refresh(cx)),
                            )
                            .into_any_element(),
                        ],
                        &self.scroll,
                        theme,
                        &m,
                    ))
                    .into_any_element();
            }
            // Unresolved: nothing is shown in its place (STATE-020).
            Readiness::Idle | Readiness::Pending => None,
        };
        let Some(listing) = listing else {
            return region.min_h(gpui::rems(8.)).into_any_element();
        };
        if listing.rows.is_empty() {
            return region
                .child(ui::empty_state(
                    "archives-empty",
                    "No archives yet",
                    Some("Open a folder of EPUB books, or create an empty archive.".into()),
                    Some(IconRole::Archive),
                    Vec::new(),
                    &self.scroll,
                    theme,
                    &m,
                ))
                .into_any_element();
        }
        let rows: Vec<Row> = listing.rows.clone();
        let active = listing.active;
        for row in &rows {
            self.focus.rows.entry(row.id).or_insert_with(|| {
                [
                    cx.focus_handle().tab_stop(true),
                    cx.focus_handle().tab_stop(true),
                ]
            });
        }
        let rows: Vec<AnyElement> = rows
            .into_iter()
            .map(|row| self.render_row(row, active, available, theme, window, cx))
            .collect();
        region
            .child(
                div()
                    .id("archive-list")
                    .role(Role::ListBox)
                    .aria_label("Saved archives")
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .children(rows),
            )
            .into_any_element()
    }

    fn render_row(
        &self,
        row: Row,
        active: Option<ArchiveId>,
        available: Availability,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = &theme.colors;
        let m = &self.modality;
        let [row_focus, menu_focus] = self.focus.rows[&row.id].clone();
        let id = row.id;
        let current = active == Some(id);
        let status = location_status(row.location);
        let description: SharedString = [Some(row.path.to_string()), status.map(str::to_owned)]
            .into_iter()
            .chain([current.then(|| "Current archive".to_owned())])
            .flatten()
            .collect::<Vec<_>>()
            .join(". ")
            .into();
        let menu = |cx: &Context<Self>| {
            let mut items = vec![
                MenuItem::new(
                    "open-archive",
                    "Open",
                    act(cx, move |view, _, cx| {
                        view.request(Busy::Open(id), ArchiveRequest::Open(id), cx)
                    }),
                )
                .availability(available),
            ];
            if row.location == Location::Available {
                items.push(
                    MenuItem::new(
                        "reveal-archive",
                        "Show in Explorer",
                        act(cx, move |view, _, cx| {
                            view.request(Busy::Reveal(id), ArchiveRequest::Reveal(id), cx)
                        }),
                    )
                    .icon(IconRole::FolderOpen)
                    .availability(available),
                );
            } else {
                items.push(
                    MenuItem::new(
                        "locate-archive",
                        "Locate folder…",
                        act(cx, move |view, _, cx| {
                            view.request(Busy::Locate(id), ArchiveRequest::Locate(id), cx)
                        }),
                    )
                    .icon(IconRole::Folder)
                    .availability(available),
                );
                items.push(
                    MenuItem::new(
                        "check-archive",
                        "Check again",
                        act(cx, |view, _, cx| view.refresh(cx)),
                    )
                    .icon(IconRole::Refresh)
                    .availability(available),
                );
            }
            items.push(
                MenuItem::new(
                    "rename-archive",
                    "Rename…",
                    act(cx, move |view, window, cx| {
                        view.open_dialog(Open::Rename(id), window, cx)
                    }),
                )
                .icon(IconRole::Edit)
                .availability(available),
            );
            Menu {
                label: format!("Actions for {}", row.name).into(),
                groups: vec![
                    items,
                    vec![
                        MenuItem::new(
                            "forget-archive",
                            "Forget…",
                            act(cx, move |view, window, cx| {
                                view.open_dialog(Open::Forget(id), window, cx)
                            }),
                        )
                        .icon(IconRole::Remove)
                        .availability(available)
                        .destructive(),
                    ],
                ],
            }
        };
        let text = div()
            .flex_1()
            .min_w_0()
            .py_1()
            .flex()
            .flex_col()
            .gap_0p5()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(div().text_color(c.text_strong).child(row.name.clone()))
                    .when(current, |line| {
                        line.child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .typography(TypeRole::Meta.style(), theme)
                                .child(ui::icon(IconRole::Check, theme).text_color(c.accent))
                                .child("Current"),
                        )
                    }),
            )
            .child(
                div()
                    .typography(TypeRole::Meta.style(), theme)
                    .text_color(c.muted)
                    .child(row.path.clone()),
            )
            .children(status.map(|status| {
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .typography(TypeRole::Meta.style(), theme)
                    .text_color(c.failure.text)
                    .child(ui::icon(IconRole::Warning, theme))
                    .child(status)
            }));
        let target = ui::list_row(
            Control {
                id: "archive",
                label: row.name.clone(),
                description: None,
                focus: &row_focus,
                availability: available,
            },
            false,
            theme,
            m,
            window,
            act(cx, move |view, _, cx| {
                view.request(Busy::Open(id), ArchiveRequest::Open(id), cx)
            }),
        )
        .aria_description(description)
        .child(text);
        let target = ui::context_menu(target, &row_focus, menu(cx), theme, m, window, cx);
        let actions = ui::menu_button(
            Control {
                id: "archive-actions",
                label: format!("Actions for {}", row.name).into(),
                description: None,
                focus: &menu_focus,
                availability: Availability::Available,
            },
            IconRole::More,
            menu(cx),
            theme,
            m,
            window,
            cx,
        );
        div()
            .id(SharedString::from(format!("{}-row", row.id)))
            .flex()
            .items_center()
            .gap_1()
            .child(div().flex_1().min_w_0().child(target))
            .child(actions)
            .into_any_element()
    }

    fn render_actions(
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
            .items_stretch()
            .gap_3()
            .max_w(gpui::rems(24.))
            .child(ui::button(
                Control {
                    id: "open-folder",
                    label: "Open existing folder…".into(),
                    description: Some("Use a folder that contains your EPUB books."),
                    focus: &self.focus.open_folder,
                    availability: available,
                },
                ButtonVariant::Primary,
                theme,
                m,
                window,
                act(cx, |view, _, cx| {
                    view.request(Busy::OpenFolder, ArchiveRequest::OpenFolder, cx)
                }),
            ))
            .child(ui::button(
                Control {
                    id: "create-archive",
                    label: "Create new archive…".into(),
                    description: Some("Start with a new, empty folder."),
                    focus: &self.focus.create,
                    availability: available,
                },
                ButtonVariant::Secondary,
                theme,
                m,
                window,
                act(cx, |view, window, cx| view.show_create(window, cx)),
            ))
            .into_any_element()
    }

    fn render_form(
        &mut self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = &theme.colors;
        let m = &self.modality;
        let creating = self.busy == Some(Busy::Create);
        let busy = if self.busy.is_some() {
            Availability::Unavailable(BUSY)
        } else {
            Availability::Available
        };
        let field_availability = busy;
        self.name.update(cx, |input, cx| {
            input.set_availability(field_availability, window, cx)
        });
        let typed = self.name.read(cx).text().to_owned();
        // A name problem shows as soon as there is a name to judge.
        let name_error = self.errors.name.clone().or_else(|| {
            (!typed.is_empty())
                .then(|| validate_folder_name(&typed).err())
                .flatten()
                .map(|problem| folder_name_problem(problem).into())
        });
        let destination_error = match self.destination.readiness() {
            Readiness::Failed(error) => Some(error),
            Readiness::Ready(current) => current.refresh_failed,
            _ => None,
        };
        let (name_error, location_error) = match destination_error {
            Some(ArchiveError::DestinationExists) if name_error.is_none() => (
                Some(
                    "A file or folder with this name already exists in this location. Choose another name."
                        .into(),
                ),
                self.errors.location.clone(),
            ),
            Some(ArchiveError::InvalidName(problem)) if name_error.is_none() => {
                (Some(folder_name_problem(*problem).into()), self.errors.location.clone())
            }
            Some(ArchiveError::Location(_)) if self.errors.location.is_none() => (
                name_error,
                Some(
                    "Archeion cannot create a folder in this location. Choose another location."
                        .into(),
                ),
            ),
            Some(ArchiveError::Failed(_)) if self.errors.location.is_none() => (
                name_error,
                Some("Archeion could not check this location. Choose it again.".into()),
            ),
            _ => (name_error, self.errors.location.clone()),
        };
        let preview = match self.destination.readiness() {
            Readiness::Ready(current) if current.refresh_failed.is_none() => {
                Some(SharedString::from(current.value.display().to_string()))
            }
            _ => None,
        };
        let create = match self.create_blocked(cx) {
            _ if self.busy.is_some() => Availability::Unavailable(BUSY),
            Some(reason) => Availability::Blocked(reason),
            None => Availability::Available,
        };
        let error_line = |id: &'static str, message: Option<SharedString>| {
            div()
                .id(id)
                .role(Role::Status)
                .min_h(gpui::rems(1.25))
                .typography(TypeRole::Meta.style(), theme)
                .text_color(c.error)
                .when_some(message, |line, message| {
                    line.aria_label(message.clone()).child(message)
                })
        };
        let label = |text: &'static str| {
            div()
                .typography(TypeRole::ControlLabel.style(), theme)
                .text_color(c.text)
                .child(text)
        };
        let muted = |text: SharedString| {
            div()
                .typography(TypeRole::Meta.style(), theme)
                .text_color(c.muted)
                .child(text)
        };
        let location = self.parent.as_ref().map_or_else(
            || "No location chosen".into(),
            |parent| SharedString::from(parent.display().to_string()),
        );
        div()
            .id("create-archive-form")
            .role(Role::Group)
            .aria_label("Create archive")
            .on_key_down(cx.listener(|view, event: &gpui::KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" && !event.keystroke.modifiers.modified() {
                    view.show_list(window, cx);
                }
            }))
            .flex()
            .flex_col()
            .gap_3()
            .max_w(gpui::rems(30.))
            .child(div().flex().child(ui::button(
                Control {
                    id: "create-back",
                    label: "Back".into(),
                    description: Some("Return to the archive list."),
                    focus: &self.focus.back,
                    availability: busy,
                },
                ButtonVariant::Ghost,
                theme,
                m,
                window,
                act(cx, |view, window, cx| view.show_list(window, cx)),
            )))
            .child(
                div()
                    .id("create-heading")
                    .role(Role::Heading)
                    .aria_level(2)
                    .aria_label("Create archive")
                    .typography(TypeRole::Heading.style(), theme)
                    .child("Create archive"),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(self.name.clone())
                    .child(muted("Archeion creates a folder with this name.".into()))
                    .child(error_line("new-archive-name-error", name_error)),
            )
            .child(
                div()
                    .id("new-archive-location")
                    .role(Role::Group)
                    .aria_label("Location")
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(label("Location"))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_3()
                            .child(div().flex_1().min_w(gpui::rems(10.)).child(muted(location)))
                            .child(ui::button(
                                Control {
                                    id: "choose-location",
                                    label: "Browse…".into(),
                                    description: Some(
                                        "Choose the folder that will contain the new archive.",
                                    ),
                                    focus: &self.focus.browse,
                                    availability: busy,
                                },
                                ButtonVariant::Secondary,
                                theme,
                                m,
                                window,
                                act(cx, |view, _, cx| {
                                    let parent = view.parent.clone();
                                    view.request(
                                        Busy::ChooseParent,
                                        ArchiveRequest::ChooseParent(parent),
                                        cx,
                                    )
                                }),
                            )),
                    )
                    .child(error_line("new-archive-location-error", location_error)),
            )
            .child(
                div()
                    .id("new-archive-destination")
                    .role(Role::Group)
                    .aria_label("New archive folder")
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(label("New archive folder"))
                    // Reserved while unresolved; never a guessed path (STATE-020).
                    .child(
                        div()
                            .min_h(gpui::rems(1.25))
                            .typography(TypeRole::Meta.style(), theme)
                            .text_color(c.text)
                            .children(
                                preview.map(|path| gpui::text!(id = "new-archive-path", path)),
                            ),
                    ),
            )
            .child(error_line("create-archive-error", self.errors.form.clone()))
            .child(div().flex().child(ui::button(
                Control {
                    id: "submit-archive",
                    label: "Create archive".into(),
                    description: None,
                    focus: &self.focus.submit,
                    availability: create,
                },
                ButtonVariant::Primary,
                theme,
                m,
                window,
                act(cx, |view, window, cx| view.create(window, cx)),
            )))
            .when(creating, |form| {
                form.aria_description("The new archive is being created.")
            })
            .into_any_element()
    }

    fn render_dialog(
        &mut self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let open = self.dialog?;
        let m = self.modality.clone();
        let busy = matches!(self.busy, Some(Busy::Rename(_) | Busy::Forget(_)));
        let actions_availability = if busy {
            Availability::Unavailable(BUSY)
        } else {
            Availability::Available
        };
        let cancel: ui::Request = Rc::new(act(cx, |view, _, cx| view.close_dialog(cx)));
        let dismiss = if busy {
            Dismiss::Unavailable(BUSY)
        } else {
            Dismiss::Cancel(cancel)
        };
        let error = ui::status("archive-dialog-error", self.dialog_error.clone(), theme)
            .text_color(theme.colors.error);
        let (id, row_focus) = match open {
            Open::Rename(id) | Open::Forget(id) => {
                (id, self.focus.rows.get(&id).map(|[row, _]| row.clone()))
            }
        };
        let fallback = row_focus.unwrap_or_else(|| self.focus.list.clone());
        let name = self.name_of(id);
        let cancel_button = ui::button(
            Control {
                id: "dialog-cancel",
                label: "Cancel".into(),
                description: None,
                focus: &self.focus.dialog_cancel,
                availability: actions_availability,
            },
            ButtonVariant::Secondary,
            theme,
            &m,
            window,
            act(cx, |view, _, cx| view.close_dialog(cx)),
        )
        .into_any_element();
        let element = match open {
            Open::Rename(id) => {
                self.rename.update(cx, |input, cx| {
                    input.set_availability(actions_availability, window, cx)
                });
                let empty = self.rename.read(cx).text().trim().is_empty();
                let save = if busy {
                    Availability::Unavailable(BUSY)
                } else if empty {
                    Availability::Blocked("Enter a name.")
                } else {
                    Availability::Available
                };
                let initial = self.rename.read(cx).focus_handle().clone();
                ui::dialog(
                    Dialog {
                        id: "rename-dialog",
                        title: format!("Rename {name}").into(),
                        description: Some(
                            "This changes the name Archeion shows. The folder keeps its name."
                                .into(),
                        ),
                        focus: &self.focus.dialog,
                        initial: &initial,
                        fallback: &fallback,
                        dismiss,
                    },
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(self.rename.clone())
                        .child(error),
                    vec![
                        cancel_button,
                        ui::button(
                            Control {
                                id: "dialog-save",
                                label: "Save".into(),
                                description: None,
                                focus: &self.focus.dialog_confirm,
                                availability: save,
                            },
                            ButtonVariant::Primary,
                            theme,
                            &m,
                            window,
                            act(cx, move |view, _, cx| view.save_name(id, cx)),
                        )
                        .into_any_element(),
                    ],
                    theme,
                    &m,
                    window,
                    cx,
                )
                .into_any_element()
            }
            Open::Forget(id) => ui::dialog(
                Dialog {
                    id: "forget-dialog",
                    title: format!("Forget {name}?").into(),
                    description: Some(
                        "Archeion removes this archive from the list. Its folder, books and reading data stay where they are, and you can open the folder again later."
                            .into(),
                    ),
                    focus: &self.focus.dialog,
                    initial: &self.focus.dialog_cancel,
                    fallback: &self.focus.list,
                    dismiss,
                },
                div().child(error),
                vec![
                    cancel_button,
                    ui::button(
                        Control {
                            id: "dialog-forget",
                            label: "Forget".into(),
                            description: None,
                            focus: &self.focus.dialog_confirm,
                            availability: actions_availability,
                        },
                        ButtonVariant::Destructive,
                        theme,
                        &m,
                        window,
                        act(cx, move |view, _, cx| {
                            view.request(Busy::Forget(id), ArchiveRequest::Forget(id), cx)
                        }),
                    )
                    .into_any_element(),
                ],
                theme,
                &m,
                window,
                cx,
            )
            .into_any_element(),
        };
        Some(element)
    }
}
