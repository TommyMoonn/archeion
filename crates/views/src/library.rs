//! The Library: the main window's archive navigation and its Books
//! and Favorites collections (DLIB-001, LAY-002).
//!
//! The host owns reconciliation and publishes the archive with one of the
//! [`Library`] states, so a count or an empty result is never shown before
//! the archive's accepted snapshot exists (STATE-008, STATE-050). This view
//! indexes that snapshot once, off the UI thread, and derives Books and
//! Favorites from it for the current search (LIB-005, LIB-007, BE-010).
//! Only the latest query publishes, and its books and count publish
//! together (STATE-027).

use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    io,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
};

use domain::{
    book_catalog::{BookId, Reconciliation},
    book_query::{
        BookFilters, BookIndex, BookQuery, Collection as BookCollection, ContinueBook,
        FilterOptions, IndexedBook, Outcome, Presence, QueryResult, SeriesEntry, SeriesIndex,
    },
    preferences::{BookSort, BookView, CardSize, FolderSort, FolderView, SeriesSort},
    reading_records::ReadingRecords,
};
use gpui::{
    AnyElement, App, AppContext, Context, Entity, FocusHandle, InteractiveElement, IntoElement,
    ParentElement, Pixels, Render, Role, SharedString, StatefulInteractiveElement, Styled,
    Subscription, Window, WindowControlArea, accesskit::Live, div, prelude::FluentBuilder, px,
    rems,
};
use ui::{
    Availability, ButtonVariant, Control, DisplayRole, Extent, FocusModality, IconRole, Readiness,
    Scoped, Scroll, Segment, TextInput, TextInputEvent, Theme, Tone, TypeRole, Typography,
};

use crate::{WindowKind, archive_manager::ActiveArchive};

mod actions;
mod collection;
mod covers;
mod details;
mod filters;
mod folders;
mod route;
mod selection;
mod series;
#[cfg(all(test, windows))]
mod tests;
mod tree;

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
    /// The startup policy restored the last accepted snapshot without scanning.
    Cached,
    /// The same cached result, with live refresh interrupted.
    CachedPaused,
    /// A scan is running while the accepted snapshot stays usable.
    Refreshing,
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
    pub choose_series_view: fn(BookView, &mut App),
    pub choose_series_sort: fn(SeriesSort, &mut App),
    pub choose_folder_view: fn(FolderView, &mut App),
    pub choose_folder_sort: fn(FolderSort, &mut App),
    pub resize_sidebar: fn(u16, &mut App),
    pub pin_details: fn(bool, &mut App),
    pub resize_details: fn(u16, &mut App),
    /// Opens or activates another window, such as Archive Manager.
    pub open: fn(WindowKind, &mut Window, &mut App) -> bool,
    /// Prepares a failed Library again.
    pub retry: fn(&mut Window, &mut App),
    /// Reconciles the archive again and resumes live refresh that stopped.
    pub rescan: fn(&mut Window, &mut App),
    /// Saves the Books view. The host presents the choice at once and
    /// reports a failure to save it (SET-002).
    pub choose_view: fn(BookView, &mut App),
    /// Saves the Books sort, presented and reported the same way.
    pub choose_sort: fn(BookSort, &mut App),
    /// Saves the Books filters, presented and reported the same way. Only
    /// the categories that change are written.
    pub choose_filters: fn(BookFilters, &mut App),
}

/// How the Books collection is presented: the saved book collection
/// preferences, which Library, Favorites and folder books share (LIB-006).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Presentation {
    pub series_view: BookView,
    pub series_sort: SeriesSort,
    pub series_card_size: CardSize,
    pub series_unsaved: bool,
    pub folder_view: FolderView,
    pub folder_sort: FolderSort,
    pub folder_card_size: CardSize,
    pub folder_unsaved: bool,
    pub sidebar_width: Option<u16>,
    pub width_unsaved: bool,
    pub details_pinned: bool,
    pub details_width: u16,
    pub details_unsaved: bool,
    pub view: BookView,
    pub sort: BookSort,
    pub filters: BookFilters,
    pub card_size: CardSize,
    pub show_continue_reading: bool,
    /// The last Books view, sort or filter chosen could not be saved; the
    /// saved one is shown.
    pub unsaved: bool,
}

mod sidebar;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Collection {
    #[default]
    Library,
    Favorites,
    Folders,
    Series,
    SeriesDetail,
}

/// The width of the sidebar and of the title-bar plane above it, for the
/// window's content width. A narrow window keeps more room for the books
/// (LAY-002, LAY-014).
fn sidebar_width(content: Pixels) -> Pixels {
    if content <= NARROW_WINDOW {
        ui::layout::SIDEBAR_NARROW_WIDTH
    } else {
        ui::layout::SIDEBAR_WIDTH
    }
}

/// The reference window width at or below which the sidebar narrows.
const NARROW_WINDOW: Pixels = px(820.);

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

type FavoriteCache = OnceLock<Result<HashSet<BookId>, Arc<io::Error>>>;

/// The active archive, its readiness and per-snapshot caches.
struct Presented {
    archive: ActiveArchive,
    library: Library,
    favorites: Arc<FavoriteCache>,
    /// The ready snapshot's index, built once by the first query that needs
    /// it.
    index: Arc<SnapshotIndex>,
}

/// One catalog index per accepted snapshot. Resolve durable membership or
/// continuation only when the corresponding destination or preview needs it.
#[derive(Default)]
struct SnapshotIndex {
    books: OnceLock<Arc<BookIndex>>,
    series: OnceLock<Result<Arc<domain::book_query::SeriesIndex>, Arc<io::Error>>>,
    folders: OnceLock<Arc<domain::book_query::FolderIndex>>,
    /// The archive's filter choices (LIB-008).
    options: OnceLock<Arc<FilterOptions>>,
    continuation: OnceLock<Result<Arc<[ContinueBook]>, Arc<io::Error>>>,
    details_preview_requested: AtomicBool,
    retired: AtomicBool,
}

fn read_favorites(
    root: &std::path::Path,
    index: &BookIndex,
    retired: &AtomicBool,
) -> io::Result<HashSet<BookId>> {
    if retired.load(Ordering::Relaxed) {
        return Err(io::ErrorKind::Interrupted.into());
    }
    if index.books().is_empty() {
        return Ok(HashSet::new());
    }
    let records = ReadingRecords::open(root)?;
    let mut favorites = HashSet::new();
    for book in index.books() {
        if retired.load(Ordering::Relaxed) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let record = records.read(book.id.as_str()).map_err(|error| {
            io::Error::new(
                error.kind(),
                format!("Reading record for {}: {error}", book.id.as_str()),
            )
        })?;
        if record.is_some_and(|record| record.is_favorite) {
            favorites.insert(book.id.clone());
        }
    }
    Ok(favorites)
}

type CollectionResult = Scoped<BooksScope, Arc<Books>, Arc<io::Error>>;

/// The question a collection result answers: one query of one snapshot.
#[derive(Clone)]
struct BooksScope {
    snapshot: Arc<Reconciliation>,
    query: BookQuery,
    continuation: bool,
    reading_revision: u64,
    folder: Option<PathBuf>,
    folder_sort: Option<FolderSort>,
    series: Option<String>,
}

impl PartialEq for BooksScope {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.snapshot, &other.snapshot)
            && self.query == other.query
            && self.continuation == other.continuation
            && self.reading_revision == other.reading_revision
            && self.folder == other.folder
            && self.folder_sort == other.folder_sort
            && self.series == other.series
    }
}

/// A query's result with the index its positions refer to.
pub(crate) struct Books {
    index: Arc<BookIndex>,
    /// The query the result answers: the scope's, with chosen metadata
    /// values the complete snapshot no longer has removed (LIB-008).
    applied: BookQuery,
    options: Arc<FilterOptions>,
    result: QueryResult,
    positions: HashMap<BookId, usize>,
    continuation: Result<Arc<[ContinueBook]>, Arc<io::Error>>,
    children: Option<Arc<folders::Folders>>,
    has_child_folders: bool,
    series: Option<(Arc<SeriesIndex>, usize)>,
}

impl Books {
    fn series_entry(&self) -> Option<&SeriesEntry> {
        self.series
            .as_ref()
            .map(|(index, position)| &index.entries()[*position])
    }
}

pub struct LibraryView {
    sidebar: sidebar::Sidebar,
    presented: Option<Presented>,
    freshness: Freshness,
    confirming_rescan: bool,
    details: details::Details,
    presentation: Presentation,
    actions: LibraryActions,
    modality: FocusModality,
    focus: Focus,
    archive_label: Extent,
    search: Entity<TextInput>,
    _search: Subscription,
    destination: Collection,
    /// Where the other destinations and archives were left.
    route: route::Route,
    /// Where the destination just entered returns to, once its result is
    /// ready.
    restore: Option<route::Position>,
    /// The collection's entrance, played when an entered destination's
    /// result first shows.
    entrance: ui::ViewEntry,
    /// Each destination retains its own result within the presented archive.
    books: CollectionResult,
    favorites: CollectionResult,
    folders: folders::ResultState,
    folder_books: CollectionResult,
    series_books: CollectionResult,
    series: series::ResultState,
    series_search: Entity<TextInput>,
    _series_search: Subscription,
    series_return_focus: Option<String>,
    series_selected: Option<(String, String)>,
    series_items: HashMap<String, series::Item>,
    series_anchor: Option<series::Anchor>,
    folder_navigation: tree::Navigation,
    folder_tree: tree::Tree,
    folder_search: Entity<TextInput>,
    folder_anchor: Option<folders::Anchor>,
    folder_items: HashMap<std::path::PathBuf, folders::Item>,
    _folder_search: Subscription,
    page_scroll: Scroll,
    /// Measured page header height, included in the virtual collection coordinates.
    header_height: Rc<Cell<Pixels>>,
    child_section_height: Pixels,
    covers: covers::Covers,
    cover_redraw_pending: bool,
    /// The focus and text measurements of the books drawn, by identity.
    items: HashMap<BookId, Item>,
    continuation_items: HashMap<BookId, Item>,
    item_frame: u64,
    /// The selected books by identity, including those out of view. A
    /// destination or archive change clears them (LIB-018).
    selected: selection::Selection,
    favorite_write: bool,
    reading_revision: u64,
    reading_failure: Option<BookId>,
    reset_target: Option<BookId>,
    /// Where the collection keeps its place across a layout change.
    anchor: Option<collection::Anchor>,
    filter_focus: filters::Focus,
    /// The sort chosen while only in-progress books are shown (LIB-009).
    in_progress_sort: Option<BookSort>,
    /// Pruned filters already handed to the host to save.
    pruning: Option<BookFilters>,
}

/// A drawn book's focus and the measured lines that tell whether its text
/// is clipped.
#[derive(Clone)]
struct Item {
    focus: FocusHandle,
    menu: FocusHandle,
    favorite: FocusHandle,
    title: Extent,
    detail: Extent,
    file: Extent,
    /// Pointer hover on the stationary collection item, not its moving cover.
    hovered: Rc<Cell<bool>>,
    /// The last frame that drew the book.
    drawn: u64,
}

struct Focus {
    toggle: FocusHandle,
    resize: FocusHandle,
    /// The workspace's loading owner.
    owner: FocusHandle,
    library: FocusHandle,
    series: FocusHandle,
    favorites: FocusHandle,
    folders: FocusHandle,
    series_sort: FocusHandle,
    series_back: FocusHandle,
    series_continue: FocusHandle,
    folder_sort: FocusHandle,
    folder_heading: FocusHandle,
    switcher: FocusHandle,
    about: FocusHandle,
    settings: FocusHandle,
    rescan: FocusHandle,
    refresh_status: FocusHandle,
    dialog: FocusHandle,
    cancel: FocusHandle,
    confirm: FocusHandle,
    retry: FocusHandle,
    /// Open Archive Manager when no archive is open.
    manage: FocusHandle,
    /// Clear the search that matched no books.
    clear_search: FocusHandle,
    select_books: FocusHandle,
    selection_add: FocusHandle,
    selection_more: FocusHandle,
    workspace_menu: FocusHandle,
    selection_all: FocusHandle,
    selection_clear: FocusHandle,
    selection_done: FocusHandle,
    grid_view: FocusHandle,
    list_view: FocusHandle,
}

impl LibraryView {
    pub fn new(
        archive: Option<(ActiveArchive, Library)>,
        freshness: Freshness,
        presentation: Presentation,
        actions: LibraryActions,
        modality: &FocusModality,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let stop = || cx.focus_handle().tab_stop(true);
        let focus = Focus {
            toggle: stop(),
            resize: stop(),
            library: stop(),
            series: stop(),
            favorites: stop(),
            folders: stop(),
            series_sort: stop(),
            series_back: stop(),
            series_continue: stop(),
            folder_sort: stop(),
            folder_heading: cx.focus_handle(),
            switcher: stop(),
            about: stop(),
            settings: stop(),
            rescan: stop(),
            refresh_status: cx.focus_handle(),
            dialog: cx.focus_handle(),
            cancel: stop(),
            confirm: stop(),
            retry: stop(),
            manage: stop(),
            clear_search: stop(),
            select_books: stop(),
            selection_add: stop(),
            selection_more: stop(),
            workspace_menu: stop(),
            selection_all: stop(),
            selection_clear: stop(),
            selection_done: stop(),
            grid_view: stop(),
            list_view: stop(),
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
        let folder_search = cx.new(|cx| {
            TextInput::search(
                "folder-search",
                "Search folders",
                "Clear folder search",
                modality,
                cx,
            )
            .placeholder("Search folders")
        });
        let folder_subscription = cx.subscribe_in(
            &folder_search,
            window,
            |view, search, event, window, cx| match event {
                TextInputEvent::Changed => view.request_folders(cx),
                TextInputEvent::Cancelled if !search.read(cx).text().is_empty() => {
                    search.update(cx, |search, cx| search.clear(window, cx));
                }
                TextInputEvent::Cancelled | TextInputEvent::Submitted => {}
            },
        );
        let series_search = cx.new(|cx| {
            TextInput::search(
                "series-search",
                "Search series",
                "Clear series search",
                modality,
                cx,
            )
            .placeholder("Search series")
        });
        let series_subscription = cx.subscribe_in(
            &series_search,
            window,
            |view, search, event, window, cx| match event {
                TextInputEvent::Changed => {
                    view.series_return_focus = None;
                    view.request_series(cx);
                }
                TextInputEvent::Cancelled if !search.read(cx).text().is_empty() => {
                    search.update(cx, |search, cx| search.clear(window, cx));
                }
                TextInputEvent::Cancelled | TextInputEvent::Submitted => {}
            },
        );
        cx.observe_window_activation(window, |view, window, cx| {
            if !window.is_window_active() {
                view.cancel_resize(cx);
                view.cancel_details_resize(cx);
            }
        })
        .detach();
        let mut view = Self {
            sidebar: sidebar::Sidebar::default(),
            presented: None,
            freshness,
            confirming_rescan: false,
            details: details::Details::default(),
            presentation,
            actions,
            modality: modality.clone(),
            focus,
            archive_label: Extent::default(),
            search,
            _search: subscription,
            destination: Collection::Library,
            route: route::Route::default(),
            restore: None,
            entrance: ui::ViewEntry::default(),
            books: Scoped::default(),
            favorites: Scoped::default(),
            folders: Scoped::default(),
            folder_books: Scoped::default(),
            series_books: Scoped::default(),
            series: Scoped::default(),
            series_search,
            _series_search: series_subscription,
            series_return_focus: None,
            series_selected: None,
            series_items: HashMap::new(),
            series_anchor: None,
            folder_navigation: tree::Navigation::default(),
            folder_tree: tree::Tree::default(),
            folder_search,
            folder_anchor: None,
            folder_items: HashMap::new(),
            _folder_search: folder_subscription,
            page_scroll: Scroll::default(),
            header_height: Rc::new(Cell::new(Pixels::ZERO)),
            child_section_height: Pixels::ZERO,
            covers: covers::Covers::default(),
            cover_redraw_pending: false,
            items: HashMap::new(),
            continuation_items: HashMap::new(),
            item_frame: 0,
            selected: selection::Selection::default(),
            favorite_write: false,
            reading_revision: 0,
            reading_failure: None,
            reset_target: None,
            anchor: None,
            filter_focus: filters::Focus::new(cx),
            in_progress_sort: None,
            pruning: None,
        };
        view.present(archive);
        view.request_books(cx);
        view
    }

    /// Presents the active archive with its Library. The two change
    /// together, so a name never shows over another archive's books
    /// (ST-002). A new snapshot of the same archive keeps the list and its
    /// scroll position until its own result replaces them. Another archive
    /// returns to the destination, search and places it was left with in
    /// this window, or starts at Library; the same archive at another
    /// folder starts afresh.
    pub fn set_archive(
        &mut self,
        archive: Option<(ActiveArchive, Library)>,
        freshness: Freshness,
        window: &mut Window,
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
        if !same_folder || !matches!(archive, Some((_, Library::Ready(_)))) {
            self.confirming_rescan = false;
            self.reset_target = None;
            self.reading_failure = None;
        }
        self.freshness = freshness;
        if !unchanged {
            self.books.cancel();
            self.favorites.cancel();
            self.folders.cancel();
            self.folder_books.cancel();
            self.series_books.cancel();
            self.series.cancel();
            if !same_folder {
                let position = self.leave();
                let folders = std::mem::take(&mut self.folder_navigation);
                let departing = self.presented.as_ref().map(|presented| {
                    let search = self.search.read(cx).text().to_owned();
                    (
                        presented.archive.id,
                        presented.archive.root.clone(),
                        route::Visit {
                            destination: self.destination,
                            search,
                            folder_search: self.folder_search.read(cx).text().to_owned(),
                            series_search: self.series_search.read(cx).text().to_owned(),
                            series_selected: self.series_selected.clone(),
                            folders,
                            position,
                        },
                    )
                });
                let arrival = self.route.switch(
                    departing,
                    archive
                        .as_ref()
                        .map(|(next, _)| (next.id, next.root.as_path())),
                );
                self.destination = arrival.destination;
                self.folder_navigation = arrival.folders;
                self.series_selected = arrival.series_selected;
                self.series_books = Scoped::default();
                self.series = Scoped::default();
                self.folder_tree = tree::Tree::default();
                self.folder_books = Scoped::default();
                // Even an equal text is replaced, so undo and composition
                // never carry one archive's search into another.
                self.search.update(cx, |search, cx| {
                    search.set_text(&arrival.search, window, cx)
                });
                self.folder_search.update(cx, |search, cx| {
                    search.set_text(&arrival.folder_search, window, cx)
                });
                self.series_search.update(cx, |search, cx| {
                    search.set_text(&arrival.series_search, window, cx)
                });
                self.enter(arrival.position);
                self.books = Scoped::default();
                self.favorites = Scoped::default();
                self.folders = Scoped::default();
            }
            if let Some((_, Library::Ready(snapshot))) = &archive {
                self.selected.reconcile(snapshot);
            }
            self.present(archive);
            self.reconcile_folder_path(window, cx);
            self.update_search_prompt(cx);
            self.request_books(cx);
        }
        cx.notify();
    }

    /// Presents `archive`, keeping the built index while the snapshot is the
    /// same one, such as after a rename.
    fn present(&mut self, archive: Option<(ActiveArchive, Library)>) {
        let current = self.presented.take();
        let same_snapshot = current.as_ref().zip(archive.as_ref()).is_some_and(
            |(current, (archive, library))| {
                current.archive.id == archive.id
                    && current.archive.root == archive.root
                    && matches!((&current.library, library),
                        (Library::Ready(current), Library::Ready(next)) if Arc::ptr_eq(current, next))
            },
        );
        let favorites = current
            .as_ref()
            .filter(|_| same_snapshot)
            .map(|old| old.favorites.clone())
            .unwrap_or_default();
        let index = if same_snapshot {
            current.map(|current| current.index).unwrap_or_default()
        } else {
            if let Some(current) = current {
                current.index.retired.store(true, Ordering::Relaxed);
            }
            Arc::default()
        };
        self.presented = archive.map(|(archive, library)| Presented {
            archive,
            library,
            favorites,
            index,
        });
    }

    /// Presents the Books collection as the saved preferences say.
    pub fn set_presentation(&mut self, presentation: Presentation, cx: &mut Context<Self>) {
        if self.presentation != presentation {
            let changed =
                self.presentation.show_continue_reading != presentation.show_continue_reading;
            let folder_sort_changed = self.presentation.folder_sort != presentation.folder_sort;
            let series_sort_changed = self.presentation.series_sort != presentation.series_sort;
            let query_changed = self.presentation.sort != presentation.sort
                || self.presentation.filters != presentation.filters;
            if !presentation.filters.in_progress_only() {
                self.in_progress_sort = None;
            }
            if self.presentation.filters != presentation.filters {
                self.pruning = None;
            }
            self.presentation = presentation;
            self.request_details_preview(cx);
            if series_sort_changed && self.destination == Collection::Series {
                self.request_series(cx);
            }
            if folder_sort_changed {
                self.request_folders(cx);
            }
            if changed
                || query_changed
                || (folder_sort_changed
                    && self.destination == Collection::Folders
                    && !self.folder_overview())
            {
                self.request_books(cx);
            }
            cx.notify();
        }
    }

    /// The drawn state of `book`, created when it is first drawn.
    fn item(&mut self, book: &IndexedBook, cx: &mut Context<Self>) -> Item {
        let frame = self.item_frame;
        let item = self.items.entry(book.id.clone()).or_insert_with(|| Item {
            focus: cx.focus_handle().tab_stop(true),
            menu: cx.focus_handle().tab_stop(true),
            favorite: cx.focus_handle().tab_stop(true),
            title: Extent::default(),
            detail: Extent::default(),
            file: Extent::default(),
            hovered: Rc::default(),
            drawn: frame,
        });
        item.drawn = frame;
        item.clone()
    }

    /// Fills the bounded worker pool from the latest frame, visible covers
    /// first. Each worker reuses its open catalog while work remains.
    fn read_covers(&mut self, window: &Window, cx: &mut Context<Self>) {
        while let Some(first) = self.covers.next() {
            cx.spawn_in(window, async move |view, cx| {
                let mut request = first;
                let mut catalog = None;
                loop {
                    let (open, loaded) = cx
                        .background_spawn(async move { covers::read(request, catalog) })
                        .await;
                    catalog = open;
                    let Ok((next, redraw)) = view.update(cx, |view, _| {
                        let redraw = view.covers.finish(loaded) && !view.cover_redraw_pending;
                        if redraw {
                            view.cover_redraw_pending = true;
                        }
                        (view.covers.next(), redraw)
                    }) else {
                        break;
                    };
                    if redraw {
                        // Several workers can finish between two display frames.
                        // Publish their images together rather than rebuilding
                        // the collection separately for each completed cover.
                        let view = view.clone();
                        cx.on_next_frame(move |_, cx| {
                            let _ = view.update(cx, |view, cx| {
                                view.cover_redraw_pending = false;
                                cx.notify();
                            });
                        });
                    }
                    let Some(next) = next else { break };
                    request = next;
                }
            })
            .detach();
        }
    }

    /// Moves keyboard focus to the search field (Focus search, CMD-005).
    pub fn focus_search(&self, window: &mut Window, cx: &mut Context<Self>) {
        let focus = if self.selected.mode {
            self.focus.selection_done.clone()
        } else if self.destination == Collection::SeriesDetail {
            self.focus.series_back.clone()
        } else {
            self.active_search().read(cx).focus_handle().clone()
        };
        window.focus(&focus, cx);
    }

    /// The collection query the controls ask for now. Series detail keeps
    /// its volume order, without the Books filters and sort.
    fn query(&self, cx: &App) -> BookQuery {
        let books = self.books_controls();
        BookQuery {
            collection: match self.destination {
                Collection::Library
                | Collection::Folders
                | Collection::Series
                | Collection::SeriesDetail => BookCollection::Library,
                Collection::Favorites => BookCollection::Favorites,
            },
            text: if self.destination == Collection::SeriesDetail {
                String::new()
            } else {
                self.active_search().read(cx).text().to_owned()
            },
            filters: if books {
                self.presentation.filters.clone()
            } else {
                BookFilters::default()
            },
            sort: if books {
                self.books_sort()
            } else {
                BookSort::Title
            },
        }
    }

    fn current_result(&self) -> &CollectionResult {
        match self.destination {
            Collection::Library => &self.books,
            Collection::Folders => &self.folder_books,
            Collection::Series | Collection::SeriesDetail => &self.series_books,
            Collection::Favorites => &self.favorites,
        }
    }

    fn current_result_mut(&mut self) -> &mut CollectionResult {
        match self.destination {
            Collection::Library => &mut self.books,
            Collection::Folders => &mut self.folder_books,
            Collection::Series | Collection::SeriesDetail => &mut self.series_books,
            Collection::Favorites => &mut self.favorites,
        }
    }

    /// Shows `destination` where it was left, keeping the one departed
    /// to return to (ST-005, INT-008). Both keep their results, so
    /// returning neither queries again nor waits when nothing changed.
    fn navigate(&mut self, destination: Collection, cx: &mut Context<Self>) {
        if self.destination == destination {
            return;
        }
        if self.destination == Collection::Series {
            self.series.cancel();
        } else {
            self.current_result_mut().cancel();
        }
        let place = self.leave();
        let next = self.route.navigate(self.destination, place, destination);
        self.destination = destination;
        self.update_search_prompt(cx);
        self.enter(next);
        self.request_books(cx);
        cx.notify();
    }

    /// Where the current destination is left: a return not yet made, or the
    /// first book in view. Leaving clears the selection (LIB-018).
    fn leave(&mut self) -> route::Position {
        self.reset_target = None;
        self.selected = selection::Selection::default();
        self.details = details::Details::default();
        self.restore.take().unwrap_or_else(|| {
            if self.destination == Collection::Series {
                return self.series_anchor.take().map_or_else(
                    || route::Position {
                        offset: self.page_scroll.offset(),
                        ..Default::default()
                    },
                    |anchor| anchor.position(),
                );
            }
            if self.folder_overview() {
                return self.folder_anchor.take().map_or_else(
                    || route::Position {
                        offset: self.page_scroll.offset(),
                        ..Default::default()
                    },
                    |anchor| anchor.position(),
                );
            }
            self.anchor.take().map_or_else(
                || route::Position {
                    offset: self.page_scroll.offset(),
                    ..Default::default()
                },
                |anchor| anchor.position(),
            )
        })
    }

    fn enter(&mut self, position: route::Position) {
        self.anchor = None;
        self.folder_anchor = None;
        self.folder_items.clear();
        self.series_anchor = None;
        self.series_return_focus = None;
        self.series_items.clear();
        self.continuation_items.clear();
        self.page_scroll.scroll_to(position.offset);
        self.restore = Some(position);
    }

    /// Where the entered destination returns to, once its result is ready.
    /// Taking it shows that result for the first time, so the collection
    /// enters then; a result that is empty clears it instead and enters
    /// without motion.
    fn arrive(&mut self, ready: bool) -> Option<route::Position> {
        let place = self.restore.take_if(|_| ready);
        if place.is_some() {
            self.entrance.start();
        }
        place
    }

    fn folder_overview(&self) -> bool {
        self.destination == Collection::Folders && self.folder_navigation.current.is_none()
    }

    fn update_search_prompt(&self, cx: &mut Context<Self>) {
        let prompt = if self.destination == Collection::Folders && !self.folder_overview() {
            "Search this folder"
        } else {
            "Search books"
        };
        self.search
            .update(cx, |search, cx| search.set_search_prompt(prompt, cx));
    }

    fn heading(&self) -> SharedString {
        match self.destination {
            Collection::Library => "Library".into(),
            Collection::Favorites => "Favorites".into(),
            Collection::Series => "Series".into(),
            Collection::SeriesDetail => self
                .series_selected
                .as_ref()
                .map_or_else(|| "Series".into(), |(_, name)| name.clone().into()),
            Collection::Folders => self
                .folder_navigation
                .current
                .as_deref()
                .and_then(Path::file_name)
                .map_or_else(
                    || "Folders".into(),
                    |name| name.to_string_lossy().into_owned().into(),
                ),
        }
    }

    /// Requests the current destination. Both destinations share the index
    /// but retain their own results; a late result cannot cross destinations.
    fn request_books(&mut self, cx: &mut Context<Self>) {
        self.request_details_preview(cx);
        // The sidebar uses the same prepared folder index as the overview.
        self.request_folders(cx);
        if self.destination == Collection::Series {
            self.request_series(cx);
            return;
        }
        if self.folder_overview() {
            return;
        }
        let Some((snapshot, index, root, favorites)) =
            self.presented
                .as_ref()
                .and_then(|presented| match &presented.library {
                    Library::Ready(snapshot) => Some((
                        snapshot.clone(),
                        presented.index.clone(),
                        presented.archive.root.clone(),
                        presented.favorites.clone(),
                    )),
                    Library::Pending | Library::Failed(_) => None,
                })
        else {
            self.books = Scoped::default();
            self.favorites = Scoped::default();
            self.folder_books = Scoped::default();
            self.series_books = Scoped::default();
            return;
        };
        let query = self.query(cx);
        let continuation = self.presentation.show_continue_reading
            && self.destination == Collection::Library
            && query.collection == BookCollection::Library
            && query.text.is_empty()
            && !query.filters.is_active();
        let scope = BooksScope {
            snapshot,
            query,
            continuation,
            reading_revision: self.reading_revision,
            folder: if self.destination == Collection::Folders {
                self.folder_navigation.current.clone()
            } else {
                None
            },
            series: (self.destination == Collection::SeriesDetail)
                .then(|| self.series_selected.as_ref().map(|(key, _)| key.clone()))
                .flatten(),
            folder_sort: (self.destination == Collection::Folders && !self.folder_overview())
                .then_some(self.presentation.folder_sort),
        };
        if self.current_result().scope() == Some(&scope)
            && !matches!(self.current_result().readiness(), Readiness::Idle)
        {
            return;
        }
        self.current_result_mut().cancel();
        let (snapshot, query, continuation) = (
            scope.snapshot.clone(),
            scope.query.clone(),
            scope.continuation,
        );
        let folder = scope.folder.clone();
        let folder_sort = scope.folder_sort;
        let series = scope.series.clone();
        let complete = scope.snapshot.scan.issues.is_empty();
        let work = cx.background_spawn(async move {
            let books = index
                .books
                .get_or_init(|| {
                    Arc::new(BookIndex::read_snapshot(&snapshot, &root, &index.retired))
                })
                .clone();
            let detail = if let Some(key) = &series {
                let series_index = index
                    .series
                    .get_or_init(|| {
                        SeriesIndex::new(&books, |book| {
                            if book.facts.reading_ready {
                                Ok(book.facts)
                            } else {
                                Err(io::Error::other("Reading records could not be loaded"))
                            }
                        })
                        .map(Arc::new)
                        .map_err(Arc::new)
                    })
                    .as_ref()
                    .map_err(Arc::clone)?
                    .clone();
                series_index
                    .position(key)
                    .map(|position| (series_index, position))
            } else {
                None
            };
            let options = index
                .options
                .get_or_init(|| Arc::new(books.filter_options()))
                .clone();
            // Only a complete snapshot establishes that a value is gone.
            let mut applied = query;
            if complete {
                applied.filters.retain_options(&options);
            }
            let query = &applied;
            let favorites =
                if query.collection == BookCollection::Favorites || query.filters.favorites_only {
                    Some(
                        favorites
                            .get_or_init(|| {
                                read_favorites(&root, &books, &index.retired).map_err(|error| {
                                    if !index.retired.load(Ordering::Relaxed) {
                                        eprintln!("Could not load archive favorites: {error}");
                                    }
                                    Arc::new(error)
                                })
                            })
                            .as_ref()
                            .map_err(Arc::clone)?,
                    )
                } else {
                    None
                };
            let result = if series.is_some() {
                detail.as_ref().map_or_else(
                    || QueryResult {
                        books: Vec::new(),
                        outcome: Outcome::Empty,
                    },
                    |(index, position)| index.entries()[*position].query(&books, &query.text),
                )
            } else if let Some(folder) = &folder {
                books.query_folder(folder, query, favorites)
            } else if let Some(favorites) = favorites {
                books.query_with_favorites(query, favorites)
            } else {
                books.query(query)
            };
            // Settle eligibility before publishing the ordinary Books result. A
            // reading-record failure must not turn an otherwise usable catalog into an error.
            let continuation = if continuation {
                index
                    .continuation
                    .get_or_init(|| {
                        books
                            .cached_continuation()
                            .map(Arc::<[ContinueBook]>::from)
                            .map_err(|error| {
                                if !index.retired.load(Ordering::Relaxed) {
                                    eprintln!("Could not load Continue reading: {error}");
                                }
                                Arc::new(error)
                            })
                    })
                    .clone()
            } else {
                Ok(Arc::from([]))
            };
            let mut has_child_folders = false;
            let children = folder.as_deref().zip(folder_sort).map(|(folder, sort)| {
                let folders = index
                    .folders
                    .get_or_init(|| {
                        Arc::new(domain::book_query::FolderIndex::of_snapshot(&snapshot))
                    })
                    .clone();
                has_child_folders = !folders.children(folder, sort).is_empty();
                let positions = folders.query_children(folder, &query.text, sort);
                Arc::new(folders::Folders::new(folders, positions))
            });
            let index = books;
            let positions = result
                .books
                .iter()
                .enumerate()
                .map(|(position, &at)| (index.books()[at].id.clone(), position))
                .collect();
            Ok(Arc::new(Books {
                index,
                applied,
                options,
                result,
                positions,
                continuation,
                children,
                has_child_folders,
                series: detail,
            }))
        });
        match self.destination {
            Collection::Library => {
                self.books
                    .load(scope, work, |view: &mut Self| &mut view.books, cx)
            }
            Collection::Folders => {
                self.folder_books
                    .load(scope, work, |view: &mut Self| &mut view.folder_books, cx)
            }
            Collection::SeriesDetail => {
                self.series_books
                    .load(scope, work, |view: &mut Self| &mut view.series_books, cx)
            }
            Collection::Series => unreachable!("series overview uses its own result"),
            Collection::Favorites => {
                self.favorites
                    .load(scope, work, |view: &mut Self| &mut view.favorites, cx)
            }
        }
    }

    /// A previous query may remain visible during search, but never its
    /// empty state, and its count must identify it as a previous result.
    fn shown_books(&self) -> Option<Arc<Books>> {
        if self.folder_overview() || self.destination == Collection::Series {
            return None;
        }
        let result = self.current_result();
        match result.readiness() {
            Readiness::Ready(current) => Some(current.value.clone()),
            Readiness::Pending | Readiness::Failed(_) => {
                let (scope, books) = result.retained()?;
                // A result whose pruned query is the current one answers it.
                let same_query = result.scope().is_some_and(|current| {
                    (current.query == scope.query || current.query == books.applied)
                        && current.folder == scope.folder
                        && current.series == scope.series
                });
                if same_query
                    || (matches!(result.readiness(), Readiness::Pending)
                        && result.scope().is_some_and(|current| {
                            current.folder == scope.folder && current.series == scope.series
                        })
                        && (books.result.outcome == Outcome::Found
                            || books
                                .children
                                .as_ref()
                                .is_some_and(|children| !children.positions.is_empty())))
                {
                    Some(books.clone())
                } else {
                    None
                }
            }
            Readiness::Idle => None,
        }
    }

    fn show_continuation(&self) -> bool {
        self.destination == Collection::Library
            && self.presentation.show_continue_reading
            && self
                .current_result()
                .scope()
                .is_some_and(|scope| scope.continuation)
    }

    /// What the count of a retained result shown for another query is
    /// from: an earlier search, or earlier filters or sort.
    fn previous_result(&self) -> Option<&'static str> {
        let result = self.current_result();
        if !matches!(result.readiness(), Readiness::Pending) {
            return None;
        }
        let (scope, books) = result.retained()?;
        let current = result.scope()?;
        if current.query == scope.query || current.query == books.applied {
            None
        } else if current.query.text != scope.query.text {
            Some("previous search")
        } else {
            Some("previous results")
        }
    }

    fn render_sidebar(
        &mut self,
        width: Pixels,
        revealed: bool,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tree = if !self.sidebar.collapsed && width >= window.rem_size() * (140. / 16.) {
            Some(self.render_folder_tree(theme, window, cx))
        } else {
            if self.folder_tree.has_focus(window) {
                window.focus(&self.focus.folders, cx);
            }
            None
        };
        let c = &theme.colors;
        let m = &self.modality;
        let open = self.actions.open;
        let opens = move |kind| {
            move |window: &mut Window, cx: &mut App| {
                open(kind, window, cx);
            }
        };
        let rail = self.sidebar.collapsed || width < window.rem_size() * (140. / 16.);
        let compact = self.sidebar.collapsed || width < window.rem_size() * 10.;
        let nav = |id: &'static str, label: &'static str, icon, focus, destination| {
            let view = cx.entity().downgrade();
            ui::nav_item(
                Control {
                    id,
                    label: label.into(),
                    description: None,
                    focus,
                    availability: Availability::Available,
                },
                icon,
                (self.destination == destination
                    || (destination == Collection::Series
                        && self.destination == Collection::SeriesDetail))
                    && (destination != Collection::Folders || self.folder_overview() || rail),
                !rail,
                theme,
                m,
                window,
                move |window, cx| {
                    let _ = view.update(cx, |view, cx| {
                        if destination == Collection::Folders {
                            view.open_folder(None, window, cx);
                        } else {
                            view.navigate(destination, cx);
                        }
                    });
                },
            )
            .debug_selector(move || id.into())
        };
        let library = nav(
            "nav-library",
            "Library",
            IconRole::Library,
            &self.focus.library,
            Collection::Library,
        );
        let favorites = nav(
            "nav-favorites",
            "Favorites",
            IconRole::Favorite,
            &self.focus.favorites,
            Collection::Favorites,
        );
        let folders = nav(
            "nav-folders",
            "Folders",
            IconRole::Folders,
            &self.focus.folders,
            Collection::Folders,
        );
        let series = nav(
            "nav-series",
            "Series",
            IconRole::Series,
            &self.focus.series,
            Collection::Series,
        );
        // Until H.8 adds direct switching, this footer action opens the
        // actual Archive Manager. The accepted name and the books reveal
        // together, so an archive change cannot flash a stale identity.
        let name = self
            .presented
            .as_ref()
            .filter(|_| revealed)
            .map(|presented| SharedString::from(presented.archive.name.clone()));
        let label = name.clone().unwrap_or_else(|| "Archives".into());
        let archive_control = Control {
            id: "open-archive-manager",
            label: match name {
                Some(name) => format!("{name}, open Archive Manager").into(),
                None => "Archives, open Archive Manager".into(),
            },
            description: None,
            focus: &self.focus.switcher,
            availability: Availability::Available,
        };
        let archive_action = if compact {
            ui::icon_button(
                archive_control,
                IconRole::Choose,
                theme,
                m,
                window,
                opens(WindowKind::ArchiveManager),
            )
        } else {
            ui::compact_icon_label_button(
                archive_control,
                (label, &self.archive_label),
                IconRole::Choose,
                theme,
                m,
                window,
                opens(WindowKind::ArchiveManager),
            )
        }
        .debug_selector(|| "open-archive-manager".into());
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
        // At enlarged text sizes the archive identity needs more room than
        // the two utility controls leave in one row. Reflow without reducing
        // their hit areas or losing the full archive name.
        let stacked_footer = compact || width < window.rem_size() * 12.;
        let sidebar_inset = if theme.density == ui::Density::Compact {
            rems(10. / 16.)
        } else {
            rems(12. / 16.)
        };
        let utilities = div()
            .flex()
            .when(compact, |row| row.flex_col().items_center())
            .flex_none()
            .justify_end()
            .gap(rems(3. / 16.))
            .child(utility(
                "open-about",
                "About Archeion",
                IconRole::Help,
                &self.focus.about,
                WindowKind::About,
            ))
            .child(utility(
                "open-settings",
                "Settings",
                IconRole::Settings,
                &self.focus.settings,
                WindowKind::Settings,
            ));
        div()
            .relative()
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
            .border_color(c.quiet_divider)
            .overflow_hidden()
            .child(
                div()
                    .id("library-navigation")
                    .role(Role::Group)
                    .aria_label("Library navigation")
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .px(rems(6. / 16.))
                    .pt(sidebar_inset)
                    .child(library)
                    .child(series)
                    .child(favorites)
                    .child(folders),
            )
            .child(div().flex_1().min_h_0().children(tree))
            .child(
                div()
                    .id("library-sidebar-footer")
                    .debug_selector(|| "library-sidebar-footer".into())
                    .role(Role::Group)
                    .aria_label("Library utilities")
                    .flex()
                    .flex_none()
                    .when(stacked_footer, |footer| footer.flex_col())
                    .when(!stacked_footer || compact, |footer| footer.items_center())
                    .gap(rems(3. / 16.))
                    .mx(rems(6. / 16.))
                    .pt(rems(10. / 16.))
                    .pb(if window.viewport_size().height <= px(640.) {
                        rems(10. / 16.)
                    } else {
                        sidebar_inset
                    })
                    .when(!compact, |footer| footer.pr_2())
                    .border_t(ui::layout::BORDER)
                    .border_color(c.quiet_divider)
                    .child(if compact {
                        archive_action
                    } else if stacked_footer {
                        archive_action.w_full()
                    } else {
                        archive_action.flex_1()
                    })
                    .child(utilities),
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

impl Drop for LibraryView {
    fn drop(&mut self) {
        if let Some(presented) = &self.presented {
            presented.index.retired.store(true, Ordering::Relaxed);
        }
    }
}

impl Render for LibraryView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.global::<Theme>().clone();
        let content = self.modality.content_size(window);
        let sidebar = self.sidebar.width;
        let (details_width, docked) =
            self.details_geometry(content.width, sidebar, window.rem_size());
        let workspace = content.width - sidebar - if docked { details_width } else { px(0.) };
        self.prune_filters(cx);
        self.prepare_filter_tokens(cx);
        let books = self.shown_books();
        if self.selected.mode
            && let Some(current) = self.ready_selection_books().cloned()
        {
            self.selected.sync_visible(&current);
        }
        let has_result = |result: &CollectionResult| {
            matches!(
                result.readiness(),
                Readiness::Ready(_) | Readiness::Failed(_)
            ) || result.retained().is_some()
        };
        let revealed = has_result(&self.books)
            || has_result(&self.favorites)
            || has_result(&self.folder_books)
            || has_result(&self.series_books)
            || matches!(
                self.series.readiness(),
                Readiness::Ready(_) | Readiness::Failed(_)
            )
            || self.series.retained().is_some()
            || (self.folder_overview()
                && (matches!(self.folders.readiness(), Readiness::Ready(_))
                    || self.folders.retained().is_some()))
            || self
                .presented
                .as_ref()
                .is_some_and(|presented| matches!(presented.library, Library::Failed(_)));
        let root = self
            .presented
            .as_ref()
            .map(|presented| presented.archive.root.clone());
        for image in self.covers.begin_frame(root.as_deref()) {
            cx.drop_image(image, Some(window));
        }
        let sidebar = self.render_sidebar(sidebar, revealed, &theme, window, cx);
        let workspace = self.render_workspace(workspace, content.width, books, &theme, window, cx);
        let details = self.render_details(details_width, docked, &theme, window, cx);
        for image in self.covers.end_frame() {
            cx.drop_image(image, Some(window));
        }
        if self.covers.idle_with_work() {
            self.read_covers(window, cx);
        }
        div()
            .id("library")
            .relative()
            .flex()
            .size_full()
            .bg(theme.colors.canvas)
            .on_key_down(cx.listener(|view, event: &gpui::KeyDownEvent, window, cx| {
                if view.confirming_rescan || event.is_held || ui::text_entry_focused(window) {
                    return;
                }
                let modifiers = event.keystroke.modifiers;
                let key = event.keystroke.key.as_str();
                if view.selected.mode
                    && !view.selected.busy()
                    && key == "escape"
                    && !modifiers.modified()
                {
                    cx.stop_propagation();
                    view.finish_selection(window, cx);
                    return;
                }
                if key == "a"
                    && (modifiers.control || modifiers.platform)
                    && !modifiers.alt
                    && !modifiers.shift
                    && view
                        .ready_selection_books()
                        .is_some_and(|books| !books.result.books.is_empty())
                    && (view.selected.mode
                        || view
                            .items
                            .values()
                            .any(|item| item.focus.is_focused(window)))
                {
                    cx.stop_propagation();
                    view.modality.keyboard_input(window);
                    view.select_current(false, window, cx);
                    return;
                }
                if view.destination != Collection::Folders || view.folder_overview() {
                    return;
                }
                if !modifiers.control
                    && !modifiers.shift
                    && !modifiers.platform
                    && ((!modifiers.alt && key == "backspace") || (modifiers.alt && key == "up"))
                {
                    cx.stop_propagation();
                    view.modality.keyboard_input(window);
                    view.open_parent_folder(window, cx);
                }
            }))
            .child(sidebar)
            .child(workspace)
            // The resize target belongs to the divider's workspace side,
            // not to the folder tree's scrollbar gutter.
            .when(self.sidebar.resizable, |root| {
                root.child(self.resize_handle(&theme, window, cx))
            })
            .children(details)
            .when(self.confirming_rescan, |root| {
                root.child(self.rescan_dialog(&theme, window, cx))
            })
            .when(self.reset_target.is_some(), |root| {
                root.child(self.reset_dialog(&theme, window, cx))
            })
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
/// Match the retained Tauri page-shell and collection width, measured inside
/// the stable scrollbar gutter. Header and virtual rows use the same region.
fn collection_geometry(width: Pixels, window_width: Pixels, rem: Pixels) -> (Pixels, Pixels) {
    let available = (width - ui::layout::SCROLL_GUTTER.to_pixels(rem)).max(px(1.));
    let padding = if window_width <= px(560.) {
        px(18.)
    } else if window_width <= NARROW_WINDOW {
        px(24.)
    } else {
        (window_width * 0.025).clamp(px(20.), px(40.))
    };
    let content = (available - padding * 2.).clamp(px(1.), px(1440.));
    ((available - content) / 2., content)
}

/// The page-shell's vertical padding in the retained web implementation.
fn page_padding(window: &Window, density: ui::Density) -> (Pixels, Pixels) {
    if density == ui::Density::Compact {
        (px(30.), px(28.))
    } else if window.viewport_size().width <= px(560.) {
        (px(34.), px(28.))
    } else if window.viewport_size().height <= px(640.) {
        (px(28.), px(26.))
    } else {
        (px(42.), px(36.))
    }
}
/// The control row under the title, which holds the count.
const CONTROL_ROW: Pixels = px(48.);
const SCAN_BUSY: &str = "Wait for the archive scan to finish.";

impl LibraryView {
    fn rescan_dialog(
        &self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let busy = self.freshness == Freshness::Refreshing;
        let respond = |confirm: bool| {
            let view = cx.entity().downgrade();
            move |window: &mut Window, cx: &mut App| {
                let action = view.update(cx, |view, cx| {
                    let open = std::mem::take(&mut view.confirming_rescan);
                    cx.notify();
                    (open && confirm).then_some(view.actions.rescan)
                });
                if let Ok(Some(rescan)) = action {
                    rescan(window, cx);
                }
            }
        };
        let button = |id, label: &'static str, focus, variant, confirm| {
            ui::button(
                Control {
                    id,
                    label: label.into(),
                    description: None,
                    focus,
                    availability: if busy {
                        Availability::Unavailable(SCAN_BUSY)
                    } else {
                        Availability::Available
                    },
                },
                variant,
                theme,
                &self.modality,
                window,
                respond(confirm),
            )
            .into_any_element()
        };
        ui::dialog(
            ui::Dialog {
                id: "rescan-dialog",
                title: "Rescan archive?".into(),
                description: Some(
                    "This refreshes book and missing-file records. EPUB files are not changed."
                        .into(),
                ),
                focus: &self.focus.dialog,
                initial: &self.focus.confirm,
                fallback: &self.focus.owner,
                dismiss: if busy {
                    ui::Dismiss::Unavailable(SCAN_BUSY)
                } else {
                    ui::Dismiss::Cancel(Rc::new(respond(false)))
                },
            },
            div(),
            vec![
                button(
                    "cancel-rescan",
                    "Cancel",
                    &self.focus.cancel,
                    ButtonVariant::Secondary,
                    false,
                ),
                button(
                    "confirm-rescan",
                    "Rescan archive",
                    &self.focus.confirm,
                    ButtonVariant::Primary,
                    true,
                ),
            ],
            theme,
            &self.modality,
            window,
            cx,
        )
        .into_any_element()
    }

    /// The current destination: its header with the search, the actions and
    /// the count, then the list or the state that stands in for it. The
    /// header keeps its geometry in every state and for every query
    /// (DLIB-004, DLIB-009, LAY-006).
    fn render_workspace(
        &mut self,
        width: Pixels,
        window_width: Pixels,
        books: Option<Arc<Books>>,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let series_back = (self.destination == Collection::SeriesDetail).then(|| {
            div()
                .flex()
                .child(self.render_series_back(theme, window, cx))
        });
        let c = &theme.colors;
        let m = &self.modality;
        let ready = self
            .presented
            .as_ref()
            .and_then(|presented| match &presented.library {
                Library::Ready(snapshot) => Some(snapshot),
                _ => None,
            });
        let folder_mode = self.folder_overview();
        let series_mode = self.destination == Collection::Series;
        let series_detail = self.destination == Collection::SeriesDetail;
        let detail = if series_detail {
            books.as_ref().and_then(|books| books.series_entry())
        } else {
            None
        };
        let series = if series_mode {
            self.shown_series()
        } else {
            None
        };
        let folders = if folder_mode {
            self.shown_folders()
        } else {
            None
        };
        let previous = if series_mode {
            self.previous_series_query().then_some("previous search")
        } else if folder_mode {
            self.previous_folder_query().then_some("previous results")
        } else {
            self.previous_result()
        };
        let count = if series_mode {
            series.as_ref().and_then(|series| {
                let count = series.positions.len();
                if count == 0 && ready.is_some_and(|snapshot| !snapshot.scan.issues.is_empty()) {
                    None
                } else {
                    Some(format!("{count} series"))
                }
            })
        } else if folder_mode {
            folders.as_ref().and_then(|folders| {
                let count = folders.positions.len();
                if count == 0 && ready.is_some_and(|snapshot| !snapshot.scan.issues.is_empty()) {
                    return None;
                }
                Some(if count == 1 {
                    "1 folder".into()
                } else {
                    format!("{count} folders")
                })
            })
        } else {
            books.as_ref().and_then(|books| {
                let count = books.result.books.len();
                // A partial scan cannot establish that there are no matching books.
                if count == 0
                    && ready.is_some_and(|snapshot| !snapshot.scan.issues.is_empty())
                    && books
                        .children
                        .as_ref()
                        .is_none_or(|children| children.positions.is_empty())
                {
                    return None;
                }
                let children = books
                    .children
                    .as_ref()
                    .map_or(0, |children| children.positions.len());
                if children == 0 {
                    Some(counted(count))
                } else {
                    let folders = if children == 1 {
                        "1 folder".into()
                    } else {
                        format!("{children} folders")
                    };
                    let qualifier =
                        if ready.is_some_and(|snapshot| !snapshot.scan.issues.is_empty()) {
                            " known"
                        } else {
                            ""
                        };
                    Some(format!("{folders} · {}{qualifier}", counted(count)))
                }
            })
        };
        let freshness = match self.freshness {
            _ if ready.is_none() => None,
            Freshness::Current | Freshness::Refreshing | Freshness::Cached => None,
            Freshness::CachedPaused => Some(
                "Showing the last saved library. Live refresh paused; rescan to check for changes.",
            ),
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
        // Whether the books shown are current outranks a view choice.
        let status: Option<(Tone, SharedString)> = if let Some(message) = &self.selected.feedback {
            Some((
                if self.selected.failed.is_empty() {
                    Tone::Info
                } else {
                    Tone::Warning
                },
                message.clone(),
            ))
        } else if let Some(message) = freshness {
            Some((Tone::Warning, message.into()))
        } else if books.is_some()
            && matches!(self.current_result().readiness(), Readiness::Failed(_))
        {
            Some((
                Tone::Warning,
                if series_detail {
                    "Series could not be refreshed. Return to Series to rescan."
                } else {
                    "Favorites could not be refreshed. Rescan to try again."
                }
                .into(),
            ))
        } else if series_mode
            && series.is_some()
            && matches!(self.series.readiness(), Readiness::Failed(_))
        {
            Some((
                Tone::Warning,
                "Series could not be refreshed. Rescan to try again.".into(),
            ))
        } else if series_mode && self.presentation.series_unsaved {
            Some((
                Tone::Warning,
                "Could not save series preferences. Choose the setting again to retry.".into(),
            ))
        } else if self.show_continuation()
            && books
                .as_ref()
                .is_some_and(|books| books.continuation.is_err())
        {
            Some((
                Tone::Warning,
                "Continue reading could not be refreshed. Rescan to try again.".into(),
            ))
        } else if self.presentation.details_unsaved {
            Some((
                Tone::Warning,
                "Could not save Book details preferences. Pin or resize the panel to try again."
                    .into(),
            ))
        } else if self.presentation.width_unsaved {
            Some((
                Tone::Warning,
                "Could not save the sidebar width. Resize it to try again.".into(),
            ))
        } else if folder_mode && self.presentation.folder_unsaved {
            Some((
                Tone::Warning,
                "Could not save folder preferences. Choose the setting again to retry.".into(),
            ))
        } else if !folder_mode && !series_mode && self.presentation.unsaved {
            Some((
                Tone::Warning,
                "Could not save Library preferences. Choose the setting again to retry.".into(),
            ))
        } else if ready.is_some_and(|snapshot| !snapshot.scan.issues.is_empty()) {
            Some((
                Tone::Warning,
                "Some folders or files could not be read.".into(),
            ))
        } else {
            None
        };
        let status = if ready.is_some() && self.freshness == Freshness::Cached {
            Some(match status {
                Some((tone, message)) => (
                    tone,
                    format!("Showing the last saved library. {message}").into(),
                ),
                None => (
                    Tone::Info,
                    "Showing the last saved library. Rescan to check for changes.".into(),
                ),
            })
        } else {
            status
        };
        let refreshing = self.freshness == Freshness::Refreshing;
        let view = cx.entity().downgrade();
        let grouped_utilities = !folder_mode && !series_mode;
        let rescan_button = if grouped_utilities {
            ui::grouped_icon_button
        } else {
            ui::icon_button
        };
        let rescan = rescan_button(
            Control {
                id: "rescan-library",
                label: "Rescan archive".into(),
                description: None,
                focus: &self.focus.rescan,
                availability: if refreshing {
                    Availability::Unavailable(SCAN_BUSY)
                } else if ready.is_some() {
                    Availability::Available
                } else {
                    Availability::Unavailable("Available once the archive's books are listed.")
                },
            },
            IconRole::Refresh,
            theme,
            m,
            window,
            move |_: &mut Window, cx: &mut App| {
                let _ = view.update(cx, |view, cx| {
                    view.request_rescan(cx);
                });
            },
        )
        .debug_selector(|| "rescan-library".into());
        // The actions take up to their share of the window beside the
        // title and move below it in a window or header too narrow for
        // both, at the reference's thresholds.
        let rem = window.rem_size();
        let scale = f32::from(rem) / 16.;
        let (inset, content_width) = collection_geometry(width, window_width, rem);
        let (top, _) = page_padding(window, theme.density);
        let title_min = HEADER_TITLE_MIN * scale;
        let header_gap = HEADER_GAP * scale;
        let stacked =
            window_width <= STACKED_WINDOW * scale || content_width <= STACKED_HEADER * scale;
        let actions_width = (window_width * HEADER_ACTIONS_SHARE)
            .min(HEADER_ACTIONS * scale)
            .min((content_width - title_min - header_gap).max(Pixels::ZERO));
        let title_style = DisplayRole::Compact.style(window_width);
        // Both modes reserve the current ordinary row, not the height of
        // a row last drawn at a different width or text scale. A genuinely
        // taller selection bar can still grow in the same page scroll area.
        let line_height =
            |style: ui::TypeStyle| window.pixel_snap(style.size.to_pixels(rem) * style.line_height);
        let title_height = line_height(TypeRole::Caption.style())
            + rems(2. / 16.).to_pixels(rem)
            + line_height(title_style)
            + if series_detail {
                rems(20. / 16.)
                    .to_pixels(rem)
                    .max(line_height(TypeRole::Meta.style()))
            } else {
                Pixels::ZERO
            };
        let actions_height = ui::ControlSize::Standard.height().to_pixels(rem).max(
            if grouped_utilities && !series_detail {
                ui::ControlSize::Compact.height().to_pixels(rem) + px(4.)
            } else {
                Pixels::ZERO
            },
        );
        let primary_height = rems(52. / 16.).to_pixels(rem).max(if stacked {
            title_height + rems(12. / 16.).to_pixels(rem) + actions_height
        } else {
            title_height.max(actions_height)
        });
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
                    .aria_label(if self.destination == Collection::Folders {
                        "Folder search"
                    } else if series_mode {
                        "Series search"
                    } else {
                        "Library search"
                    })
                    .flex_1()
                    .min_w_0()
                    .child(self.active_search().clone()),
            )
            .child(if grouped_utilities {
                div()
                    .id("library-utilities")
                    .role(Role::Group)
                    .aria_label("Library utilities")
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(2.))
                    .p(px(1.))
                    .rounded(ui::layout::radius::CONTROL)
                    .border(ui::layout::BORDER)
                    .border_color(c.divider)
                    .bg(c.surface)
                    .child(self.render_select_books(true, theme, window, cx))
                    .child(rescan)
                    .into_any_element()
            } else {
                div().flex_none().child(rescan).into_any_element()
            });
        let title = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .when(!stacked, |title| title.min_w(title_min))
            .child(
                div()
                    .typography(TypeRole::Caption.style(), theme)
                    .truncate()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(c.muted)
                    .child(gpui::Text::new_inaccessible(
                        if self.destination == Collection::Folders {
                            "LIBRARY FOLDERS".into()
                        } else if self.destination == Collection::SeriesDetail {
                            "SERIES".into()
                        } else {
                            "YOUR COLLECTION".into()
                        },
                    )),
            )
            .child(
                div()
                    .id("library-heading")
                    .when(
                        self.destination == Collection::Folders && !folder_mode,
                        |heading| heading.track_focus(&self.focus.folder_heading),
                    )
                    .role(Role::Heading)
                    .aria_level(1)
                    .aria_label(detail.map_or_else(
                        || self.heading(),
                        |entry| SharedString::from(entry.name.clone()),
                    ))
                    .truncate()
                    .mt(rems(2. / 16.))
                    .typography(title_style, theme)
                    .text_color(c.text_strong)
                    .child(detail.map_or_else(
                        || self.heading(),
                        |entry| SharedString::from(entry.name.clone()),
                    )),
            )
            .when(series_detail, |title| {
                title.child(
                    div()
                        .id("series-detail-summary")
                        .typography(TypeRole::Meta.style(), theme)
                        .text_color(c.muted)
                        .min_h(rems(20. / 16.))
                        .truncate()
                        .when_some(detail, |summary, entry| {
                            let volumes = if entry.volumes == 1 {
                                "1 volume".into()
                            } else {
                                format!("{} volumes", entry.volumes)
                            };
                            summary.child(gpui::text!(
                                id = "series-detail-summary-text",
                                format!("{volumes} · {}", entry.status_label())
                            ))
                        }),
                )
            });
        let books_controls = self.books_controls();
        let filter_trigger = books_controls.then(|| {
            let options = books
                .as_ref()
                .map(|books| books.options.clone())
                .unwrap_or_default();
            self.render_filters(&options, theme, window, cx)
        });
        let filter_tokens = if books_controls {
            self.render_filter_tokens(theme, window)
        } else {
            None
        };
        let header = div()
            .id("library-header")
            .debug_selector(|| "library-header".into())
            .flex()
            .flex_col()
            .flex_none()
            .gap_1()
            .w(content_width)
            .ml(inset)
            .pt(top)
            .children(series_back)
            .child(
                div()
                    .min_h(primary_height)
                    .when(self.selected.mode, |row| row.flex().items_center())
                    .w_full()
                    .child(if self.selected.mode {
                        self.render_selection(content_width, theme, window, cx)
                    } else {
                        div()
                            .flex()
                            .w_full()
                            .when(stacked, |row| row.flex_col().gap_3())
                            .when(!stacked, |row| row.items_end().gap(header_gap))
                            .child(title)
                            .child(if series_detail {
                                div()
                                    .flex()
                                    .gap_2()
                                    .items_center()
                                    .child(self.render_select_books(false, theme, window, cx))
                                    .child(self.render_series_continue(detail, theme, window))
                                    .into_any_element()
                            } else {
                                actions.into_any_element()
                            })
                            .into_any_element()
                    }),
            )
            .child(ui::loading(
                ui::status_line(
                    "library-status",
                    if refreshing { None } else { status },
                    theme,
                ),
                &self.focus.refresh_status,
                refreshing,
                "Archive scan",
                theme,
                m,
            ))
            .when(!series_detail, |header| {
                header
                    .child(
                        // The count's slot keeps its place before the result is
                        // ready and while a query is pending; it changes only with
                        // the books it counts (STATE-008, STATE-027).
                        div()
                            .id("library-controls")
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap(rems(10. / 16.))
                            .min_h(CONTROL_ROW)
                            .border_b(ui::layout::BORDER)
                            .border_color(c.divider)
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(rems(10. / 16.))
                                    .min_w_0()
                                    .children(filter_trigger)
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
                                                if let Some(label) = previous {
                                                    slot.aria_label(format!(
                                                        "{count} shown from {label}"
                                                    ))
                                                    .child(format!("{count} · {label}"))
                                                } else {
                                                    slot.aria_label(format!("{count} shown"))
                                                        .child(count)
                                                }
                                            }),
                                    ),
                            )
                            .child(if series_mode {
                                self.render_series_controls(theme, window, cx)
                            } else if folder_mode {
                                self.render_folder_controls(theme, window, cx)
                            } else {
                                self.render_display(theme, window, cx)
                            }),
                    )
                    .children(filter_tokens)
            })
            .when(series_detail, |header| {
                header
                    .child(
                        div()
                            .border_b(ui::layout::BORDER)
                            .border_color(c.divider)
                            .pb_2(),
                    )
                    .when_some(detail, |header, detail| {
                        header.children(Self::render_series_hints(detail, theme))
                    })
            });
        let children = books
            .as_ref()
            .and_then(|books| books.children.clone())
            .filter(|children| !children.positions.is_empty());
        let has_books = books
            .as_ref()
            .is_some_and(|books| books.result.outcome == Outcome::Found);
        let child_layout = children.as_ref().map(|children| {
            self.child_folder_layout(
                children.positions.len(),
                has_books,
                content_width,
                theme,
                window,
            )
        });
        self.child_section_height = child_layout
            .as_ref()
            .map_or(Pixels::ZERO, |(_, height)| *height);
        let body = if series_mode && ready.is_some() {
            self.render_series(series, width, window_width, theme, window, cx)
        } else if folder_mode && ready.is_some() {
            self.render_folders(folders, width, window_width, theme, window, cx)
        } else if !has_books && children.is_some() {
            // When searching leaves only folders, no old book may keep focus.
            if self
                .items
                .values()
                .any(|item| item.focus.is_focused(window))
            {
                self.focus_search(window, cx);
            }
            self.items.clear();
            self.continuation_items.clear();
            self.anchor = None;
            if matches!(self.current_result().readiness(), Readiness::Ready(_)) {
                let offset = self
                    .arrive(true)
                    .map_or(self.page_scroll.offset(), |place| place.offset);
                let max = (self.header_height.get() + self.child_section_height
                    - self.modality.content_size(window).height)
                    .max(Pixels::ZERO);
                let offset = offset.clamp(Pixels::ZERO, max);
                if self.page_scroll.offset() != offset {
                    self.page_scroll.scroll_to(offset);
                }
            }
            div().into_any_element()
        } else {
            self.render_books(books, width, window_width, theme, window, cx)
        };
        let child_section = children
            .zip(child_layout)
            .map(|(children, (layout, height))| {
                self.render_child_folders(
                    children, layout, height, inset, has_books, theme, window, cx,
                )
            });
        if child_section.is_none() && !folder_mode {
            self.clear_child_folder_items(window, cx);
        }
        let header_height = Rc::clone(&self.header_height);
        let owner = cx.entity_id();
        let page = div()
            .flex()
            .flex_col()
            .w_full()
            .min_h_full()
            .child(header)
            .child(
                self.entrance.render(
                    div()
                        .flex()
                        .flex_col()
                        .flex_auto()
                        .flex_shrink_0()
                        .children(child_section)
                        .child(body),
                    theme,
                    window,
                ),
            )
            .on_children_prepainted(move |children, window, cx| {
                // Use the actual header layout, including wrapped status text and
                // enlarged typography, rather than duplicating its size rules.
                if let Some(header) = children.first() {
                    let height = header.size.height;
                    if header_height.replace(height) != height {
                        window.defer(cx, move |_, cx| cx.notify(owner));
                    }
                }
            });
        div()
            .id("library-workspace")
            .debug_selector(|| "library-workspace".into())
            .role(Role::Main)
            .aria_label(self.heading())
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(ui::scroll_area(
                div()
                    .id("library-page-region")
                    .debug_selector(|| "library-page-region".into())
                    .size_full(),
                &self.page_scroll,
                theme,
                &self.modality,
                page,
            ))
            .into_any_element()
    }

    /// The presentation controls at the trailing end of the control row:
    /// the sort, then Grid or List (LIB-006, LIB-009, DLIB-009).
    fn render_display(
        &self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let choose = self.actions.choose_view;
        let sort = self.render_books_sort(theme, window, cx);
        let view = ui::icon_segmented(
            "library-view",
            "Library view",
            vec![
                (
                    IconRole::GridView,
                    Segment {
                        id: "library-view-grid",
                        value: BookView::Grid,
                        label: "Grid".into(),
                        focus: &self.focus.grid_view,
                        unavailable: None,
                    },
                ),
                (
                    IconRole::ListView,
                    Segment {
                        id: "library-view-list",
                        value: BookView::List,
                        label: "List".into(),
                        focus: &self.focus.list_view,
                        unavailable: None,
                    },
                ),
            ],
            self.presentation.view,
            theme,
            &self.modality,
            window,
            move |view, _, cx| choose(view, cx),
        )
        .debug_selector(|| "library-view".into())
        .flex_none();
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_end()
            .gap(rems(10. / 16.))
            .ml_auto()
            .min_w_0()
            .child(sort)
            .child(view)
            .into_any_element()
    }

    /// The collection, or the empty, no-match, pending or failed state in
    /// its place. The workspace's one wait is its loading owner (STATE-008,
    /// STATE-012, STATE-033, STATE-038).
    fn render_books(
        &mut self,
        books: Option<Arc<Books>>,
        width: Pixels,
        window_width: Pixels,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if books
            .as_ref()
            .is_none_or(|books| books.result.outcome != Outcome::Found)
        {
            if self
                .continuation_items
                .values()
                .chain(self.items.values())
                .any(|item| {
                    item.focus.is_focused(window)
                        || item.favorite.is_focused(window)
                        || item.menu.is_focused(window)
                })
            {
                self.focus_search(window, cx);
            }
            self.items.clear();
            self.continuation_items.clear();
            self.anchor = None;
        }
        // An entered destination returns to a place only in a collection.
        if let Readiness::Ready(current) = self.current_result().readiness()
            && current.value.result.outcome != Outcome::Found
        {
            self.restore = None;
        }
        let m = &self.modality;
        let region = div()
            .id("library-books")
            .flex()
            .flex_col()
            .flex_auto()
            .flex_shrink_0();
        let Some(presented) = &self.presented else {
            let open = self.actions.open;
            return region
                .child(ui::page_empty_state(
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
                    theme,
                ))
                .into_any_element();
        };
        let library = presented.library.clone();
        let name = presented.archive.name.clone();
        if matches!(
            self.destination,
            Collection::Favorites | Collection::SeriesDetail
        ) && books.is_none()
            && matches!(self.current_result().readiness(), Readiness::Failed(_))
        {
            return region
                .child(
                    ui::page_failure_state(
                        if self.destination == Collection::SeriesDetail {
                            "series-detail-failure"
                        } else {
                            "favorites-failure"
                        },
                        if self.destination == Collection::SeriesDetail {
                            "Could not load series volumes"
                        } else {
                            "Could not load favorites"
                        },
                        Some("Rescan the archive to try again.".into()),
                        Vec::new(),
                        theme,
                    )
                    .debug_selector(|| "favorites-failure".into()),
                )
                .into_any_element();
        }
        let region = match (&library, books.as_ref()) {
            (Library::Failed(problem), _) => region.child(ui::page_failure_state(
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
                theme,
            )),
            (Library::Pending, _) | (Library::Ready(_), None) => region,
            (Library::Ready(snapshot), Some(books)) => match if books.result.outcome == Outcome::Empty && books.has_child_folders {
                Outcome::NoSearchMatches
            } else {
                books.result.outcome
            } {
                Outcome::Found => {
                    region.child(self.render_collection(books, width, window_width, theme, window, cx))
                }
                // A partial scan can hide books, including favorites or matches.
                _ if !snapshot.scan.issues.is_empty() => region,
                Outcome::Empty if self.destination == Collection::Favorites => region.child(ui::page_empty_state(
                    "library-no-favorites",
                    "No favorites yet",
                    Some("Mark books as favorites to keep them here.".into()),
                    Some(IconRole::Favorite),
                    Vec::new(),
                    theme,
                ).debug_selector(|| "library-no-favorites".into())),
                Outcome::Empty => region.child(ui::page_empty_state(
                    "library-empty",
                    if self.destination == Collection::SeriesDetail { "Series not found" } else if self.destination == Collection::Folders {
                        "This folder is empty"
                    } else {
                        "No books in this archive"
                    },
                    Some(if self.destination == Collection::SeriesDetail { "Return to Series to choose another collection.".into() } else if self.destination == Collection::Folders {
                        "Choose another folder or add EPUB files to this folder.".into()
                    } else {
                        "Add EPUB files to the archive's folder.".into()
                    }),
                    Some(IconRole::Book),
                    Vec::new(),
                    theme,
                ).debug_selector(|| "library-empty".into())),
                Outcome::NoSearchMatches => {
                    let search = self.active_search().downgrade();
                    region.child(ui::page_empty_state(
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
                        theme,
                    ).debug_selector(|| "library-no-matches".into()))
                }
                Outcome::NoFilterMatches => {
                    let view = cx.weak_entity();
                    region.child(ui::page_empty_state(
                        "library-no-filter-matches",
                        "No matching books",
                        Some("Remove one or more filters to broaden this view.".into()),
                        None,
                        vec![
                            ui::button(
                                Control {
                                    id: "clear-library-filters",
                                    label: "Clear filters".into(),
                                    description: None,
                                    focus: &self.filter_focus.clear,
                                    availability: Availability::Available,
                                },
                                ButtonVariant::Secondary,
                                theme,
                                m,
                                window,
                                move |window, cx| Self::clear_filters(&view, window, cx),
                            )
                            .debug_selector(|| "clear-library-filters".into())
                            .into_any_element(),
                        ],
                        theme,
                    ).debug_selector(|| "library-no-filter-matches".into()))
                }
            },
        };
        let pending = match library {
            Library::Pending => true,
            Library::Ready(_) => books.is_none(),
            Library::Failed(_) => false,
        };
        ui::loading(
            region,
            &self.focus.owner,
            pending,
            name,
            theme,
            &self.modality,
        )
        .into_any_element()
    }
}
