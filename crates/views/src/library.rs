//! The Library: the main window's archive navigation and its Books
//! collection (DLIB-001, LAY-002).
//!
//! The host owns reconciliation and publishes the archive with one of the
//! [`Library`] states, so a count or an empty result is never shown before
//! the archive's accepted snapshot exists (STATE-008, STATE-050). This view
//! indexes that snapshot once, off the UI thread, and derives the Books
//! collection from it for the current search (LIB-005, LIB-007, BE-010).
//! Only the latest query publishes, and its books and count publish
//! together (STATE-027).

use std::{
    convert::Infallible,
    sync::{Arc, OnceLock},
};

use domain::{
    book_catalog::Reconciliation,
    book_query::{
        BookFacts, BookFilters, BookIndex, BookQuery, Collection, Outcome, Presence, QueryResult,
    },
    preferences::BookSort,
};
use gpui::{
    AnyElement, App, AppContext, Context, Entity, FocusHandle, InteractiveElement, IntoElement,
    ParentElement, Pixels, Render, Role, SharedString, StatefulInteractiveElement, Styled,
    Subscription, Window, WindowControlArea, accesskit::Live, div, prelude::FluentBuilder, px,
    rems,
};
use ui::{
    Availability, ButtonVariant, Control, FocusModality, IconRole, Readiness, Scoped, Scroll,
    TextInput, TextInputEvent, Theme, Tone, TypeRole, Typography,
};

use crate::{WindowKind, archive_manager::ActiveArchive};

#[cfg(all(test, windows))]
mod tests;

#[derive(Clone, Debug)]
pub enum Library {
    /// No accepted snapshot of this archive yet.
    Pending,
    /// The accepted snapshot. It stays presented while the same archive is
    /// reconciled again.
    Ready(Arc<Reconciliation>),
    /// Reconciliation failed and there is no snapshot of this archive to keep.
    Failed(LibraryProblem),
}

/// Why an archive's Library could not be prepared.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LibraryProblem {
    /// The archive folder could not be opened or listed.
    Folder,
    /// The archive's book catalog could not be read or saved.
    Data,
}

/// Whether a ready snapshot still follows the archive's folder.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Freshness {
    #[default]
    Current,
    /// Live refresh stopped; changes made outside Archeion appear only
    /// after a rescan (ARC-013).
    Paused,
    /// The last refresh failed, so the snapshot may be out of date
    /// (STATE-037).
    RefreshFailed(LibraryProblem),
}

/// The host operations behind the Library's actions.
#[derive(Clone, Copy)]
pub struct LibraryActions {
    /// Opens or activates another window, such as Archive Manager.
    pub open: fn(WindowKind, &mut Window, &mut App) -> bool,
    /// Prepares a failed Library again.
    pub retry: fn(&mut Window, &mut App),
    /// Reconciles the archive again and resumes live refresh that stopped.
    pub rescan: fn(&mut Window, &mut App),
}

/// The width of the sidebar and of the title-bar plane above it, for the
/// window's content width. A narrow window keeps more room for the books
/// (LAY-002, LAY-014).
pub fn sidebar_width(content: Pixels) -> Pixels {
    if content <= NARROW_WINDOW {
        ui::layout::SIDEBAR_NARROW_WIDTH
    } else {
        ui::layout::SIDEBAR_WIDTH
    }
}

/// The reference window width at or below which the sidebar narrows.
const NARROW_WINDOW: Pixels = px(820.);
/// Below this workspace width a row drops its file column.
const FILE_COLUMN_WORKSPACE: Pixels = px(640.);
/// Room for the longest flag at the Meta size, in rems.
const FLAG_COLUMN: f32 = 6.;
const ROW_HEIGHT: f32 = 56.;

/// A book's flag in its row, which is also part of its accessible
/// description.
fn flag(presence: Presence) -> Option<&'static str> {
    match presence {
        Presence::Available => None,
        Presence::Unreadable => Some("Can't be read"),
        Presence::Missing => Some("Missing"),
        Presence::Unchecked => Some("Not checked"),
    }
}

/// A count with its noun, such as `1 book` or `12 books`.
fn counted(count: usize) -> String {
    match count {
        1 => "1 book".to_owned(),
        count => format!("{count} books"),
    }
}

/// What the Library presents: the active archive with its readiness, or
/// none.
struct Presented {
    archive: ActiveArchive,
    library: Library,
    /// The ready snapshot's index, built once by the first query that needs
    /// it.
    index: Arc<OnceLock<Arc<BookIndex>>>,
}

/// The question a Books result answers: one query of one snapshot.
#[derive(Clone)]
struct BooksScope {
    snapshot: Arc<Reconciliation>,
    query: BookQuery,
}

impl PartialEq for BooksScope {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.snapshot, &other.snapshot) && self.query == other.query
    }
}

/// A query's result with the index its positions refer to.
pub(crate) struct Books {
    index: Arc<BookIndex>,
    result: QueryResult,
}

pub struct LibraryView {
    presented: Option<Presented>,
    freshness: Freshness,
    actions: LibraryActions,
    modality: FocusModality,
    focus: Focus,
    search: Entity<TextInput>,
    _search: Subscription,
    /// The Books result of the presented archive. Another archive starts a
    /// new one, so no result of the previous archive is ever retained.
    books: Scoped<BooksScope, Arc<Books>, Infallible>,
    books_scroll: Scroll,
    state_scroll: Scroll,
}

struct Focus {
    /// The workspace's loading owner.
    owner: FocusHandle,
    library: FocusHandle,
    switcher: FocusHandle,
    about: FocusHandle,
    settings: FocusHandle,
    rescan: FocusHandle,
    retry: FocusHandle,
    /// Open Archive Manager when no archive is open.
    manage: FocusHandle,
    /// Clear the search that matched no books.
    clear_search: FocusHandle,
    /// The Books list, which takes focus so the keyboard can scroll it.
    books: FocusHandle,
}

impl LibraryView {
    pub fn new(
        archive: Option<(ActiveArchive, Library)>,
        freshness: Freshness,
        actions: LibraryActions,
        modality: &FocusModality,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let stop = || cx.focus_handle().tab_stop(true);
        let focus = Focus {
            library: stop(),
            switcher: stop(),
            about: stop(),
            settings: stop(),
            rescan: stop(),
            retry: stop(),
            manage: stop(),
            clear_search: stop(),
            books: stop(),
            owner: cx.focus_handle(),
        };
        let search = cx.new(|cx| {
            TextInput::search(
                "library-search",
                "Search library",
                "Clear search",
                modality,
                cx,
            )
            .placeholder("Search books")
        });
        let subscription = cx.subscribe_in(&search, window, |view, search, event, window, cx| {
            match event {
                TextInputEvent::Changed => view.request_books(cx),
                // Escape empties a search field that holds a query.
                TextInputEvent::Cancelled if !search.read(cx).text().is_empty() => {
                    search.update(cx, |search, cx| search.clear(window, cx));
                }
                TextInputEvent::Cancelled | TextInputEvent::Submitted => {}
            }
        });
        let mut view = Self {
            presented: None,
            freshness,
            actions,
            modality: modality.clone(),
            focus,
            search,
            _search: subscription,
            books: Scoped::default(),
            books_scroll: Scroll::default(),
            state_scroll: Scroll::default(),
        };
        view.present(archive);
        view.request_books(cx);
        view
    }

    /// Presents the active archive with its Library. The two change
    /// together, so a name never shows over another archive's books
    /// (ST-002). A new snapshot of the same archive keeps the list and its
    /// scroll position until its own result replaces them; another archive,
    /// or the same one at another folder, starts afresh.
    pub fn set_archive(
        &mut self,
        archive: Option<(ActiveArchive, Library)>,
        freshness: Freshness,
        cx: &mut Context<Self>,
    ) {
        let same = match (&self.presented, &archive) {
            (Some(current), Some((next, _))) => current.archive.id == next.id,
            _ => false,
        };
        let same_folder = same
            && self.presented.as_ref().map(|current| &current.archive.root)
                == archive.as_ref().map(|(next, _)| &next.root);
        let unchanged = match (&self.presented, &archive) {
            (Some(current), Some((next, library))) => {
                current.archive == *next && same_library(&current.library, library)
            }
            (None, None) => true,
            _ => false,
        };
        self.freshness = freshness;
        if !unchanged {
            if !same {
                self.books_scroll = Scroll::default();
            }
            if !same_folder {
                self.books = Scoped::default();
            }
            self.present(archive);
            self.request_books(cx);
        }
        cx.notify();
    }

    /// Presents `archive`, keeping the built index while the snapshot is the
    /// same one, such as after a rename.
    fn present(&mut self, archive: Option<(ActiveArchive, Library)>) {
        let current = self.presented.take();
        self.presented = archive.map(|(archive, library)| {
            let index = current
                .filter(|current| match (&current.library, &library) {
                    (Library::Ready(current), Library::Ready(next)) => Arc::ptr_eq(current, next),
                    _ => false,
                })
                .map(|current| current.index)
                .unwrap_or_default();
            Presented {
                archive,
                library,
                index,
            }
        });
    }

    /// Moves keyboard focus to the search field (Focus search, CMD-005).
    pub fn focus_search(&self, window: &mut Window, cx: &mut Context<Self>) {
        let focus = self.search.read(cx).focus_handle().clone();
        window.focus(&focus, cx);
    }

    /// The Books query the controls ask for now. Filters and the saved sort
    /// join it with their controls.
    fn query(&self, cx: &App) -> BookQuery {
        BookQuery {
            collection: Collection::Library,
            text: self.search.read(cx).text().to_owned(),
            filters: BookFilters::default(),
            sort: BookSort::Title,
        }
    }

    /// Requests the Books result for the presented snapshot and the current
    /// query, unless it is already the current request. Indexing and the
    /// query run off the UI thread; a later request supersedes this one.
    fn request_books(&mut self, cx: &mut Context<Self>) {
        let Some((snapshot, index)) =
            self.presented
                .as_ref()
                .and_then(|presented| match &presented.library {
                    Library::Ready(snapshot) => Some((snapshot.clone(), presented.index.clone())),
                    Library::Pending | Library::Failed(_) => None,
                })
        else {
            self.books.cancel();
            return;
        };
        let scope = BooksScope {
            snapshot,
            query: self.query(cx),
        };
        if self.books.scope() == Some(&scope) {
            return;
        }
        let (snapshot, query) = (scope.snapshot.clone(), scope.query.clone());
        let work = cx.background_spawn(async move {
            // Reading records and covers join the facts with their owners.
            let index = index
                .get_or_init(|| {
                    Arc::new(BookIndex::of_snapshot(&snapshot, |_| BookFacts::default()))
                })
                .clone();
            let result = index.query(&query);
            Ok(Arc::new(Books { index, result }))
        });
        self.books
            .load(scope, work, |view: &mut Self| &mut view.books, cx);
    }

    /// The Books result to show: the current query's, or while it is
    /// pending the last one of the same archive (STATE-025, STATE-027).
    fn shown_books(&self) -> Option<Arc<Books>> {
        match self.books.readiness() {
            Readiness::Ready(current) => Some(current.value.clone()),
            _ => self.books.retained().map(|(_, books)| books.clone()),
        }
    }

    /// The Library's title-bar plane: the product name above the sidebar,
    /// its width tracking the sidebar's, and one divider at the sidebar's
    /// edge. It holds no action, so it moves the window like the rest of the
    /// caption (LAY-001, LAY-002).
    pub fn title_leading(&self, theme: &Theme, window: &Window) -> AnyElement {
        let c = &theme.colors;
        let width = sidebar_width(self.modality.content_size(window).width);
        div()
            .id("library-title")
            .debug_selector(|| "library-title".into())
            .flex()
            .flex_none()
            .items_center()
            .w(width)
            .h_full()
            .px(rems(1.))
            .bg(c.sidebar)
            .border_r(ui::layout::BORDER)
            .border_color(c.divider)
            .window_control_area(WindowControlArea::Drag)
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .typography(TypeRole::ApplicationTitle.style(), theme)
                    .text_color(c.text_strong)
                    .child("Archeion"),
            )
            .into_any_element()
    }

    fn render_sidebar(
        &self,
        width: Pixels,
        revealed: bool,
        theme: &Theme,
        window: &Window,
    ) -> AnyElement {
        let c = &theme.colors;
        let m = &self.modality;
        let open = self.actions.open;
        let opens = move |kind| {
            move |window: &mut Window, cx: &mut App| {
                open(kind, window, cx);
            }
        };
        let library = ui::nav_item(
            Control {
                id: "nav-library",
                label: "Library".into(),
                description: None,
                focus: &self.focus.library,
                availability: Availability::Available,
            },
            IconRole::Library,
            true,
            theme,
            m,
            window,
            |_, _| {},
        );
        // The archive the Library presents, with the way to another. The
        // name appears with the archive's books or its failure, never
        // before, in a slot that keeps its height (STATE-008, STATE-021).
        let name = self
            .presented
            .as_ref()
            .filter(|_| revealed)
            .map(|presented| SharedString::from(presented.archive.name.clone()));
        let caption = TypeRole::Caption.style();
        let identity = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .child(
                div()
                    .typography(caption, theme)
                    .text_color(c.muted)
                    .child("Archive"),
            )
            .child(
                div()
                    .id("archive-name")
                    .min_h(rems(
                        TypeRole::SmallTitle.style().size.0
                            * TypeRole::SmallTitle.style().line_height,
                    ))
                    .truncate()
                    .typography(TypeRole::SmallTitle.style(), theme)
                    .text_color(c.text_strong)
                    .when_some(name, |element, name| {
                        element
                            .role(Role::Heading)
                            .aria_level(2)
                            .aria_label(name.clone())
                            .child(name)
                    }),
            );
        let utility = |id, label: &'static str, role, focus, kind| {
            ui::icon_button(
                Control {
                    id,
                    label: label.into(),
                    description: None,
                    focus,
                    availability: Availability::Available,
                },
                role,
                theme,
                m,
                window,
                opens(kind),
            )
            .debug_selector(move || id.into())
        };
        div()
            .id("library-sidebar")
            .debug_selector(|| "library-sidebar".into())
            .role(Role::Navigation)
            .aria_label("Library sidebar")
            .flex()
            .flex_col()
            .flex_none()
            .w(width)
            .h_full()
            .bg(c.sidebar)
            .border_r(ui::layout::BORDER)
            .border_color(c.divider)
            .overflow_hidden()
            .child(
                div()
                    .id("library-archive")
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_4()
                    .pt_3()
                    .pb_2()
                    .child(identity)
                    .child(utility(
                        "open-archive-manager",
                        "Archive Manager",
                        IconRole::Archive,
                        &self.focus.switcher,
                        WindowKind::ArchiveManager,
                    )),
            )
            .child(
                div()
                    .id("library-navigation")
                    .role(Role::Group)
                    .aria_label("Library navigation")
                    .flex()
                    .flex_col()
                    .gap_1()
                    .px_3()
                    .py_2()
                    .child(library),
            )
            .child(div().flex_1().min_h_0())
            .child(
                div()
                    .id("library-sidebar-footer")
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap_1()
                    .px_3()
                    .py_2()
                    .border_t(ui::layout::BORDER)
                    .border_color(c.quiet_divider)
                    .child(utility(
                        "open-about",
                        "About Archeion",
                        IconRole::Info,
                        &self.focus.about,
                        WindowKind::About,
                    ))
                    .child(utility(
                        "open-settings",
                        "Settings",
                        IconRole::Settings,
                        &self.focus.settings,
                        WindowKind::Settings,
                    )),
            )
            .into_any_element()
    }
}

/// Whether two presentations of the same archive show the same Library, so
/// a republished state keeps the derived rows.
fn same_library(current: &Library, next: &Library) -> bool {
    match (current, next) {
        (Library::Pending, Library::Pending) => true,
        (Library::Ready(current), Library::Ready(next)) => Arc::ptr_eq(current, next),
        (Library::Failed(current), Library::Failed(next)) => current == next,
        _ => false,
    }
}

impl Render for LibraryView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.global::<Theme>().clone();
        let content = self.modality.content_size(window);
        let sidebar = sidebar_width(content.width);
        let workspace = content.width - sidebar;
        let books = self.shown_books();
        let revealed = books.is_some()
            || self
                .presented
                .as_ref()
                .is_some_and(|presented| matches!(presented.library, Library::Failed(_)));
        div()
            .id("library")
            .flex()
            .size_full()
            .bg(theme.colors.canvas)
            .child(self.render_sidebar(sidebar, revealed, &theme, window))
            .child(self.render_workspace(
                workspace,
                content.width,
                books.as_deref(),
                &theme,
                window,
            ))
    }
}

/// The widest the header's search and actions grow beside the title, and
/// the window and header widths at or below which they move below it
/// (DLIB-004).
const HEADER_ACTIONS: Pixels = px(680.);
const HEADER_ACTIONS_SHARE: f32 = 0.58;
const STACKED_WINDOW: Pixels = px(1100.);
const STACKED_HEADER: Pixels = px(900.);
const HEADER_TITLE_MIN: Pixels = px(180.);
const HEADER_GAP: Pixels = px(24.);
const HEADER_INSET: Pixels = px(24.);
/// The control row under the title, which holds the count.
const CONTROL_ROW: Pixels = px(48.);

impl LibraryView {
    /// The Books destination: its header with the search, the actions and
    /// the count, then the list or the state that stands in for it. The
    /// header keeps its geometry in every state and for every query
    /// (DLIB-004, DLIB-009, LAY-006).
    fn render_workspace(
        &self,
        width: Pixels,
        window_width: Pixels,
        books: Option<&Books>,
        theme: &Theme,
        window: &Window,
    ) -> AnyElement {
        let c = &theme.colors;
        let m = &self.modality;
        let ready = self
            .presented
            .as_ref()
            .and_then(|presented| match &presented.library {
                Library::Ready(snapshot) => Some(snapshot),
                _ => None,
            });
        let count = books.map(|books| counted(books.result.books.len()));
        let freshness = match self.freshness {
            _ if ready.is_none() => None,
            Freshness::Current => None,
            Freshness::Paused => {
                Some("Live refresh paused. Rescan to show changes made outside Archeion.")
            }
            // The list stays, so say it was not refreshed; Rescan beside it
            // tries again (STATE-037).
            Freshness::RefreshFailed(LibraryProblem::Folder) => {
                Some("Refresh failed because the archive's folder could not be read.")
            }
            Freshness::RefreshFailed(LibraryProblem::Data) => {
                Some("Refresh failed because the archive's list of books could not be updated.")
            }
        };
        let status = if let Some(message) = freshness {
            Some((Tone::Warning, message.into()))
        } else if ready.is_some_and(|snapshot| !snapshot.scan.issues.is_empty()) {
            Some((
                Tone::Warning,
                "Some folders or files could not be read.".into(),
            ))
        } else {
            None
        };
        let rescan = ui::icon_label_button(
            Control {
                id: "rescan-library",
                label: "Rescan archive".into(),
                description: None,
                focus: &self.focus.rescan,
                availability: if ready.is_some() {
                    Availability::Available
                } else {
                    Availability::Unavailable("Available once the archive's books are listed.")
                },
            },
            ButtonVariant::Secondary,
            IconRole::Refresh,
            theme,
            m,
            window,
            self.actions.rescan,
        )
        .debug_selector(|| "rescan-library".into());
        // The actions take up to their share of the window beside the
        // title and move below it in a window or header too narrow for
        // both, at the reference's thresholds.
        let actions_width = (window_width * HEADER_ACTIONS_SHARE).min(HEADER_ACTIONS);
        let stacked = window_width <= STACKED_WINDOW || width - HEADER_INSET * 2. <= STACKED_HEADER;
        let actions = div()
            .id("library-actions")
            .flex()
            .items_center()
            .gap_2()
            .min_w_0()
            .map(|actions| {
                if stacked {
                    actions.w_full()
                } else {
                    actions.flex_none().w(actions_width)
                }
            })
            .child(
                div()
                    .id("library-search-region")
                    .debug_selector(|| "library-search".into())
                    .role(Role::Search)
                    .aria_label("Library search")
                    .flex_1()
                    .min_w_0()
                    .child(self.search.clone()),
            )
            .child(div().flex_none().child(rescan));
        let title = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w(HEADER_TITLE_MIN)
            .child(
                div()
                    .typography(TypeRole::Caption.style(), theme)
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(c.muted)
                    .child(gpui::Text::new_inaccessible("YOUR COLLECTION".into())),
            )
            .child(
                div()
                    .id("library-heading")
                    .role(Role::Heading)
                    .aria_level(1)
                    .aria_label("Library")
                    .truncate()
                    .typography(TypeRole::PageTitle.style(), theme)
                    .text_color(c.text_strong)
                    .child("Library"),
            );
        let header = div()
            .id("library-header")
            .debug_selector(|| "library-header".into())
            .flex()
            .flex_col()
            .flex_none()
            .gap_1()
            .px(HEADER_INSET)
            .pt_5()
            .child(
                div()
                    .flex()
                    .when(stacked, |row| row.flex_col().gap_3())
                    .when(!stacked, |row| row.items_end().gap(HEADER_GAP))
                    .child(title)
                    .child(actions),
            )
            .child(ui::status_line("library-status", status, theme))
            .child(
                // The count's slot keeps its place before the result is
                // ready and while a query is pending; it changes only with
                // the books it counts (STATE-008, STATE-027).
                div()
                    .id("library-controls")
                    .flex()
                    .items_center()
                    .h(CONTROL_ROW)
                    .border_b(ui::layout::BORDER)
                    .border_color(c.divider)
                    .child(
                        div()
                            .id("library-count")
                            .debug_selector(|| "library-count".into())
                            .role(Role::Status)
                            .a11y_synthetic_children(|tree| {
                                tree.parent_node().set_live(Live::Polite)
                            })
                            .typography(TypeRole::Meta.style(), theme)
                            .text_color(c.muted)
                            .when_some(count, |slot, count| {
                                slot.aria_label(format!("{count} shown")).child(count)
                            }),
                    ),
            );
        let body = self.render_books(books, width, theme, window);
        div()
            .id("library-workspace")
            .debug_selector(|| "library-workspace".into())
            .role(Role::Main)
            .aria_label("Books")
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(header)
            .child(body)
            .into_any_element()
    }

    /// The list, or the empty, no-match, pending or failed state in its
    /// place. The workspace's one wait is its loading owner (STATE-008,
    /// STATE-012, STATE-033, STATE-038).
    fn render_books(
        &self,
        books: Option<&Books>,
        width: Pixels,
        theme: &Theme,
        window: &Window,
    ) -> AnyElement {
        let m = &self.modality;
        let region = div()
            .id("library-books")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0();
        let Some(presented) = &self.presented else {
            let open = self.actions.open;
            return region
                .child(ui::empty_state(
                    "library-no-archive",
                    "No archive is open",
                    Some("Open or create an archive in Archive Manager.".into()),
                    Some(IconRole::Archive),
                    vec![
                        ui::button(
                            Control {
                                id: "choose-archive",
                                label: "Open Archive Manager".into(),
                                description: None,
                                focus: &self.focus.manage,
                                availability: Availability::Available,
                            },
                            ButtonVariant::Primary,
                            theme,
                            m,
                            window,
                            move |window, cx| {
                                open(WindowKind::ArchiveManager, window, cx);
                            },
                        )
                        .debug_selector(|| "choose-archive".into())
                        .into_any_element(),
                    ],
                    &self.state_scroll,
                    theme,
                    m,
                ))
                .into_any_element();
        };
        let region = match (&presented.library, books) {
            (Library::Failed(problem), _) => region.child(ui::failure_state(
                "library-failure",
                "Could not open this archive",
                Some(
                    match problem {
                        LibraryProblem::Folder => {
                            "Archeion could not read the archive's folder. Check that it is available, then try again."
                        }
                        LibraryProblem::Data => {
                            "Archeion could not read the archive's list of books. Try again."
                        }
                    }
                    .into(),
                ),
                vec![
                    ui::button(
                        Control {
                            id: "retry-library",
                            label: "Try again".into(),
                            description: None,
                            focus: &self.focus.retry,
                            availability: Availability::Available,
                        },
                        ButtonVariant::Primary,
                        theme,
                        m,
                        window,
                        self.actions.retry,
                    )
                    .into_any_element(),
                ],
                &self.state_scroll,
                theme,
                m,
            )),
            (Library::Pending, _) | (Library::Ready(_), None) => region,
            (Library::Ready(snapshot), Some(books)) => match books.result.outcome {
                Outcome::Found => region.child(self.render_list(books, width, theme, window)),
                // A listing with unread folders may hide books, so it is
                // not confirmed empty; the status line says so.
                Outcome::Empty if !snapshot.scan.issues.is_empty() => region,
                Outcome::Empty => region.child(ui::empty_state(
                    "library-empty",
                    "No books in this archive",
                    Some("Add EPUB files to the archive's folder.".into()),
                    Some(IconRole::Book),
                    Vec::new(),
                    &self.state_scroll,
                    theme,
                    m,
                ).debug_selector(|| "library-empty".into())),
                Outcome::NoSearchMatches => {
                    let search = self.search.downgrade();
                    region.child(ui::empty_state(
                        "library-no-matches",
                        "No search results",
                        Some("Try another title, author, or folder name.".into()),
                        None,
                        vec![
                            ui::button(
                                Control {
                                    id: "clear-library-search",
                                    label: "Clear search".into(),
                                    description: None,
                                    focus: &self.focus.clear_search,
                                    availability: Availability::Available,
                                },
                                ButtonVariant::Secondary,
                                theme,
                                m,
                                window,
                                move |window, cx| {
                                    // Clearing focuses the field, since this
                                    // action leaves with the state.
                                    search
                                        .update(cx, |search, cx| search.clear(window, cx))
                                        .ok();
                                },
                            )
                            .debug_selector(|| "clear-library-search".into())
                            .into_any_element(),
                        ],
                        &self.state_scroll,
                        theme,
                        m,
                    ).debug_selector(|| "library-no-matches".into()))
                }
                Outcome::NoFilterMatches => region.child(ui::empty_state(
                    "library-no-filter-matches",
                    "No matching books",
                    Some("Remove one or more filters to broaden this view.".into()),
                    None,
                    Vec::new(),
                    &self.state_scroll,
                    theme,
                    m,
                ).debug_selector(|| "library-no-filter-matches".into())),
            },
        };
        let pending = match presented.library {
            Library::Pending => true,
            Library::Ready(_) => books.is_none(),
            Library::Failed(_) => false,
        };
        ui::loading(
            region,
            &self.focus.owner,
            pending,
            presented.archive.name.clone(),
            theme,
            m,
        )
        .into_any_element()
    }

    fn render_list(
        &self,
        books: &Books,
        width: Pixels,
        theme: &Theme,
        window: &Window,
    ) -> AnyElement {
        let c = &theme.colors;
        let m = &self.modality;
        let file_column = width >= FILE_COLUMN_WORKSPACE;
        let rows: Vec<_> = books
            .result
            .books
            .iter()
            .map(|&at| &books.index.books()[at])
            .collect();
        // Every row reserves the flag column when any row has a flag, so
        // the file column stays aligned down the list.
        let flagged = rows.iter().any(|book| flag(book.presence).is_some());
        let title = TypeRole::Body.style();
        let detail = TypeRole::Meta.style();
        let items = rows.into_iter().enumerate().map(|(index, book)| {
            let flag = flag(book.presence);
            let file = SharedString::from(book.path.display().to_string());
            let description: SharedString = [book.author.as_deref(), Some(&*file), flag]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(". ")
                .into();
            let author: SharedString = book
                .author
                .clone()
                .map_or_else(|| "Unknown author".into(), SharedString::from);
            div()
                .id(("book", index))
                .debug_selector(move || format!("book-{index}"))
                .role(Role::ListItem)
                .aria_label(SharedString::from(book.title.clone()))
                .aria_description(description)
                .flex()
                .items_center()
                .gap_4()
                .h(rems(ROW_HEIGHT / 16.))
                .px_6()
                .border_b(ui::layout::BORDER)
                .border_color(c.quiet_divider)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .truncate()
                                .typography(title, theme)
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(if book.presence == Presence::Available {
                                    c.text_strong
                                } else {
                                    c.muted
                                })
                                .child(SharedString::from(book.title.clone())),
                        )
                        .child(
                            div()
                                .truncate()
                                .typography(detail, theme)
                                .text_color(c.muted)
                                .child(author),
                        ),
                )
                .when(file_column, |row| {
                    row.child(
                        div()
                            .flex_none()
                            .w(rems(14.))
                            .truncate()
                            .typography(detail, theme)
                            .text_color(c.muted)
                            .child(file.clone()),
                    )
                })
                .when(flagged, |row| {
                    row.child(
                        div()
                            .flex_none()
                            .w(rems(FLAG_COLUMN))
                            .flex()
                            .justify_end()
                            .typography(detail, theme)
                            .text_color(c.failure.text)
                            .children(flag),
                    )
                })
        });
        let indicated = m.indicates(&self.focus.books, window);
        ui::scroll_area(
            div()
                .id("library-list-region")
                .debug_selector(|| "library-list-region".into())
                .size_full()
                .track_focus(&self.focus.books)
                .border_1()
                .border_color(if indicated {
                    c.focus
                } else {
                    gpui::transparent_black()
                }),
            &self.books_scroll,
            theme,
            m,
            div()
                .id("library-list")
                .role(Role::List)
                .aria_label("Books")
                .flex()
                .flex_col()
                .w_full()
                .children(items),
        )
        .into_any_element()
    }
}
