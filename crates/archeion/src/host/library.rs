//! The host's Library readiness owner: it reconciles an archive's books
//! with its catalog off the UI thread and publishes the accepted snapshot
//! to the Library (ARC-012, ARC-013, BE-009, STATE-008, STATE-011,
//! STATE-050).
//!
//! Every reconciliation goes through here. A request for an archive that is
//! already being reconciled joins that work instead of starting another. A
//! result is published only for the archive and folder it was started for,
//! and work that nothing waits for any more is cancelled, so a retired
//! archive never publishes late counts.
//!
//! While live refresh is on, the presented archive is watched. The watch
//! starts with a reconciliation, before discovery, so a change the scan
//! misses is still reported. A reported change, including one lost to an
//! overflow, reconciles the whole archive after the current work. A watch
//! that stops is reported with a manual rescan and is not restarted
//! silently. An archive that is still being opened is watched too; a change
//! reported before it is presented reconciles it once it is (ARC-014).
//!
//! A refresh that fails keeps the accepted snapshot and is reported as such
//! until a later reconciliation succeeds (STATE-037). App-initiated changes
//! publish through [`reconcile_again`], whose scan starts after the change
//! (ST-015).

use std::{
    io,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use domain::{
    archive_registry::ArchiveId,
    archive_scan::ScanError,
    archive_watch::ArchiveWatch,
    book_catalog::{BookCatalog, PublishError, Reconciliation},
    book_query::BookFilters,
    operation_targets::ArchiveTargets,
    preferences::{
        BookSort, BookView, FolderSort, FolderView, PreferenceChange, ReadingStatus, SeriesSort,
    },
};
use gpui::{App, AppContext};
use views::{
    WindowKind,
    archive_manager::ActiveArchive,
    library::{Freshness, Library, LibraryProblem, Presentation},
};

use super::{Host, Services, archives::publish_active, quit_if_settled};

#[cfg(test)]
mod tests;

/// How often a scan is repeated when the catalog changed while it ran.
const STALE_ATTEMPTS: usize = 3;
/// How long reported changes gather before they are reconciled together.
/// A copy or a burst of moves is then one reconciliation, and a stream of
/// changes reconciles at most once per interval and scan.
const GATHER: Duration = Duration::from_millis(250);

pub(super) type Outcome = Result<Arc<Reconciliation>, Unready>;

#[derive(Clone, Copy, Debug)]
pub(super) enum Unready {
    Problem(LibraryProblem),
    /// Nothing waits for the result any more, or Archeion is exiting.
    Cancelled,
}

/// What a reconciliation describes: one registered archive at one folder.
/// Locating an archive's folder again is a new scope.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Scope {
    id: ArchiveId,
    root: PathBuf,
}

impl Scope {
    fn of(archive: &ActiveArchive) -> Self {
        Self {
            id: archive.id,
            root: archive.root.clone(),
        }
    }
}

struct Scan {
    scope: Scope,
    cancel: Arc<AtomicBool>,
    /// Requests besides the presented Library's that wait for the result.
    waiters: Vec<async_channel::Sender<Outcome>>,
    /// The archive changed after this work started: reconcile it again.
    again: bool,
    /// Requests that wait for the repeated reconciliation, since this one
    /// may have listed the archive before their change.
    followers: Vec<async_channel::Sender<Outcome>>,
}

impl Scan {
    /// Whether this is uncancelled work for `scope`, which a request can
    /// join. Cancelled work still settles, but never publishes.
    fn current(&self, scope: &Scope) -> bool {
        self.scope == *scope && !self.cancel.load(Ordering::Relaxed)
    }
}

/// The reconciliations in progress.
#[derive(Default)]
pub(super) struct Scans(Vec<Scan>);

/// Live refresh of one archive (ARC-013). The watch reports changes only;
/// the Library's snapshot stays with this owner.
pub(super) struct Watching {
    scope: Scope,
    /// The watch and the wakes for its news. `None` once live refresh
    /// stopped: the Library reports it until a manual rescan.
    live: Option<(ArchiveWatch, async_channel::Receiver<()>)>,
    /// Requests that wait to present the archive, such as opening it from
    /// Archive Manager. The watch is kept for them until they settle.
    holders: Vec<async_channel::Sender<Outcome>>,
    /// The watch reported a change while the archive was not presented, so
    /// the snapshot a holder received may predate it.
    behind: bool,
}

/// One in-flight write per preference. Repeated input replaces the waiting
/// choice, never the value currently being written.
pub(super) struct Choice<T> {
    chosen: Option<T>,
    saving: bool,
    unsaved: bool,
}

impl<T> Default for Choice<T> {
    fn default() -> Self {
        Self {
            chosen: None,
            saving: false,
            unsaved: false,
        }
    }
}

impl<T: Clone> Choice<T> {
    fn shown(&self, saved: &T) -> T {
        self.chosen.clone().unwrap_or_else(|| saved.clone())
    }
}

/// The Books sort and each filter category, saved independently (LIB-006,
/// LIB-008, LIB-009).
#[derive(Default)]
pub(super) struct BookQueryChoices {
    sort: Choice<BookSort>,
    series: Choice<Vec<String>>,
    subjects: Choice<Vec<String>>,
    languages: Choice<Vec<String>>,
    publishers: Choice<Vec<String>>,
    statuses: Choice<Vec<ReadingStatus>>,
    favorites_only: Choice<bool>,
    missing_metadata: Choice<bool>,
    missing_cover: Choice<bool>,
}

impl BookQueryChoices {
    fn saving(&self) -> bool {
        self.sort.saving
            || self.series.saving
            || self.subjects.saving
            || self.languages.saving
            || self.publishers.saving
            || self.statuses.saving
            || self.favorites_only.saving
            || self.missing_metadata.saving
            || self.missing_cover.saving
    }

    fn unsaved(&self) -> bool {
        self.sort.unsaved
            || self.series.unsaved
            || self.subjects.unsaved
            || self.languages.unsaved
            || self.publishers.unsaved
            || self.statuses.unsaved
            || self.favorites_only.unsaved
            || self.missing_metadata.unsaved
            || self.missing_cover.unsaved
    }
}

pub(super) fn saving(services: &Services) -> bool {
    services.books_view.saving
        || services.sidebar_width.saving
        || services.details_pinned.saving
        || services.details_width.saving
        || services.folders_view.saving
        || services.folders_sort.saving
        || services.series_view.saving
        || services.series_sort.saving
        || services.book_query.saving()
}

pub(super) fn presentation(services: &Services) -> Presentation {
    Presentation {
        series_view: services
            .series_view
            .chosen
            .unwrap_or(services.preferences.series_view),
        series_sort: services
            .series_sort
            .chosen
            .unwrap_or(services.preferences.series_sort),
        series_card_size: services.preferences.series_card_size,
        series_unsaved: services.series_view.unsaved || services.series_sort.unsaved,
        folder_view: services
            .folders_view
            .chosen
            .unwrap_or(services.preferences.folders_view),
        folder_sort: services
            .folders_sort
            .chosen
            .unwrap_or(services.preferences.folders_sort),
        folder_card_size: services.preferences.folders_card_size,
        folder_unsaved: services.folders_view.unsaved || services.folders_sort.unsaved,
        view: services
            .books_view
            .chosen
            .unwrap_or(services.preferences.books_view),
        sort: services
            .book_query
            .sort
            .shown(&services.preferences.books_sort),
        filters: filters(services),
        card_size: services.preferences.books_card_size,
        show_continue_reading: services.preferences.show_continue_reading,
        unsaved: services.books_view.unsaved || services.book_query.unsaved(),
        sidebar_width: services
            .sidebar_width
            .chosen
            .unwrap_or(services.preferences.sidebar_width),
        width_unsaved: services.sidebar_width.unsaved,
        details_pinned: services
            .details_pinned
            .chosen
            .unwrap_or(services.preferences.book_details_pinned),
        details_width: services
            .details_width
            .chosen
            .unwrap_or(services.preferences.book_details_width),
        details_unsaved: services.details_pinned.unsaved || services.details_width.unsaved,
    }
}

pub(super) fn choose_view(view: BookView, cx: &mut App) {
    choose(
        view,
        |s| (&mut s.books_view, &mut s.preferences.books_view),
        PreferenceChange::BooksView,
        cx,
    );
}

/// The filters shown: each category's pending choice, or its saved value.
fn filters(services: &Services) -> BookFilters {
    let (choices, saved) = (&services.book_query, &services.preferences);
    BookFilters {
        series: choices.series.shown(&saved.filter_series),
        subjects: choices.subjects.shown(&saved.filter_subjects),
        languages: choices.languages.shown(&saved.filter_languages),
        publishers: choices.publishers.shown(&saved.filter_publishers),
        statuses: choices.statuses.shown(&saved.filter_reading_statuses),
        favorites_only: choices.favorites_only.shown(&saved.filter_favorites_only),
        missing_metadata: choices
            .missing_metadata
            .shown(&saved.filter_missing_metadata),
        missing_cover: choices.missing_cover.shown(&saved.filter_missing_cover),
    }
}

pub(super) fn choose_sort(sort: BookSort, cx: &mut App) {
    choose(
        sort,
        |s| (&mut s.book_query.sort, &mut s.preferences.books_sort),
        PreferenceChange::BooksSort,
        cx,
    );
}

/// Saves each filter category that differs from the one shown, so a change
/// to one category never rewrites another.
pub(super) fn choose_filters(next: BookFilters, cx: &mut App) {
    let Ok(services) = &cx.global::<Host>().services else {
        return;
    };
    let shown = filters(services);
    if shown.series != next.series {
        pick(
            next.series,
            |s| (&mut s.book_query.series, &mut s.preferences.filter_series),
            PreferenceChange::FilterSeries,
            cx,
        );
    }
    if shown.subjects != next.subjects {
        pick(
            next.subjects,
            |s| {
                (
                    &mut s.book_query.subjects,
                    &mut s.preferences.filter_subjects,
                )
            },
            PreferenceChange::FilterSubjects,
            cx,
        );
    }
    if shown.languages != next.languages {
        pick(
            next.languages,
            |s| {
                (
                    &mut s.book_query.languages,
                    &mut s.preferences.filter_languages,
                )
            },
            PreferenceChange::FilterLanguages,
            cx,
        );
    }
    if shown.publishers != next.publishers {
        pick(
            next.publishers,
            |s| {
                (
                    &mut s.book_query.publishers,
                    &mut s.preferences.filter_publishers,
                )
            },
            PreferenceChange::FilterPublishers,
            cx,
        );
    }
    if shown.statuses != next.statuses {
        pick(
            next.statuses,
            |s| {
                (
                    &mut s.book_query.statuses,
                    &mut s.preferences.filter_reading_statuses,
                )
            },
            PreferenceChange::FilterReadingStatuses,
            cx,
        );
    }
    if shown.favorites_only != next.favorites_only {
        pick(
            next.favorites_only,
            |s| {
                (
                    &mut s.book_query.favorites_only,
                    &mut s.preferences.filter_favorites_only,
                )
            },
            PreferenceChange::FilterFavoritesOnly,
            cx,
        );
    }
    if shown.missing_metadata != next.missing_metadata {
        pick(
            next.missing_metadata,
            |s| {
                (
                    &mut s.book_query.missing_metadata,
                    &mut s.preferences.filter_missing_metadata,
                )
            },
            PreferenceChange::FilterMissingMetadata,
            cx,
        );
    }
    if shown.missing_cover != next.missing_cover {
        pick(
            next.missing_cover,
            |s| {
                (
                    &mut s.book_query.missing_cover,
                    &mut s.preferences.filter_missing_cover,
                )
            },
            PreferenceChange::FilterMissingCover,
            cx,
        );
    }
    publish_presentation(cx);
}

pub(super) fn choose_folder_view(view: FolderView, cx: &mut App) {
    choose(
        view,
        |s| (&mut s.folders_view, &mut s.preferences.folders_view),
        PreferenceChange::FoldersView,
        cx,
    );
}

pub(super) fn choose_folder_sort(sort: FolderSort, cx: &mut App) {
    choose(
        sort,
        |s| (&mut s.folders_sort, &mut s.preferences.folders_sort),
        PreferenceChange::FoldersSort,
        cx,
    );
}

pub(super) fn choose_series_view(view: BookView, cx: &mut App) {
    choose(
        view,
        |s| (&mut s.series_view, &mut s.preferences.series_view),
        PreferenceChange::SeriesView,
        cx,
    );
}
pub(super) fn choose_series_sort(sort: SeriesSort, cx: &mut App) {
    choose(
        sort,
        |s| (&mut s.series_sort, &mut s.preferences.series_sort),
        PreferenceChange::SeriesSort,
        cx,
    );
}

pub(super) fn resize_sidebar(width: u16, cx: &mut App) {
    choose(
        Some(width),
        |s| (&mut s.sidebar_width, &mut s.preferences.sidebar_width),
        PreferenceChange::SidebarWidth,
        cx,
    );
}

pub(super) fn pin_details(pinned: bool, cx: &mut App) {
    choose(
        pinned,
        |s| {
            (
                &mut s.details_pinned,
                &mut s.preferences.book_details_pinned,
            )
        },
        PreferenceChange::BookDetailsPinned,
        cx,
    );
}

pub(super) fn resize_details(width: u16, cx: &mut App) {
    choose(
        width,
        |s| (&mut s.details_width, &mut s.preferences.book_details_width),
        PreferenceChange::BookDetailsWidth,
        cx,
    );
}

type Field<T> = fn(&mut Services) -> (&mut Choice<T>, &mut T);

fn choose<T: Clone + PartialEq + 'static>(
    value: T,
    field: Field<T>,
    change: fn(T) -> PreferenceChange,
    cx: &mut App,
) {
    let Ok(services) = &mut cx.global_mut::<Host>().services else {
        return;
    };
    let (choice, _) = field(services);
    choice.chosen = Some(value);
    choice.unsaved = false;
    save(field, change, cx);
    publish_presentation(cx);
}

/// Like [`choose`], for one of several choices presented together.
fn pick<T: Clone + PartialEq + 'static>(
    value: T,
    field: Field<T>,
    change: fn(T) -> PreferenceChange,
    cx: &mut App,
) {
    let Ok(services) = &mut cx.global_mut::<Host>().services else {
        return;
    };
    let (choice, _) = field(services);
    choice.chosen = Some(value);
    choice.unsaved = false;
    save(field, change, cx);
}

fn save<T: Clone + PartialEq + 'static>(
    field: Field<T>,
    change: fn(T) -> PreferenceChange,
    cx: &mut App,
) {
    let Ok(services) = &mut cx.global_mut::<Host>().services else {
        return;
    };
    let (choice, saved) = field(services);
    if choice.saving {
        return;
    }
    let Some(value) = choice.chosen.clone().filter(|v| v != saved) else {
        choice.chosen = None;
        return;
    };
    choice.saving = true;
    let store = Arc::clone(&services.store);
    let mutation = change(value.clone());
    let write = cx.background_spawn(async move { store.update(mutation) });
    cx.spawn(async move |cx| {
        let result = write.await;
        cx.update(|cx| {
            let Ok(services) = &mut cx.global_mut::<Host>().services else {
                return;
            };
            let (choice, saved) = field(services);
            choice.saving = false;
            match result {
                Ok(_) => *saved = value,
                Err(error) => {
                    eprintln!("Could not save Library preference: {error}");
                    if choice.chosen == Some(value) {
                        choice.chosen = None;
                        choice.unsaved = true;
                    }
                }
            }
            save(field, change, cx);
            publish_presentation(cx);
            quit_if_settled(cx);
        });
    })
    .detach();
}

fn publish_presentation(cx: &mut App) {
    let host = cx.global::<Host>();
    let Ok(services) = &host.services else {
        return;
    };
    let presentation = presentation(services);
    if let Some(main) = host.windows.get(&WindowKind::Main).copied() {
        let _ = main.update(cx, |view, _, cx| view.set_presentation(presentation, cx));
    }
}

/// Whether the presented snapshot still follows the archive's folder
/// (ARC-013, STATE-037). A failed refresh says more than a stopped watch,
/// which usually accompanies it.
pub(super) fn freshness(archives: &super::archives::Archives) -> Freshness {
    if matches!(archives.library, Library::Ready(_))
        && let Some(active) = &archives.active
        && archives.scans.running(&Scope::of(active))
    {
        return Freshness::Refreshing;
    }
    match archives.refresh_failed {
        Some(problem) => Freshness::RefreshFailed(problem),
        None if matches!(&archives.library, Library::Ready(snapshot) if snapshot.is_restored()) => {
            if paused(archives) {
                Freshness::CachedPaused
            } else {
                Freshness::Cached
            }
        }
        None if paused(archives) => Freshness::Paused,
        None => Freshness::Current,
    }
}

/// Whether live refresh of the presented archive stopped.
fn paused(archives: &super::archives::Archives) -> bool {
    archives.watching.as_ref().is_some_and(|watching| {
        watching.live.is_none()
            && archives.active.as_ref().map(Scope::of).as_ref() == Some(&watching.scope)
    })
}

impl Scans {
    fn running(&self, scope: &Scope) -> bool {
        self.0.iter().any(|scan| scan.current(scope))
    }

    /// Cancels every reconciliation, as when Archeion exits.
    pub(super) fn cancel_all(&self) {
        for scan in &self.0 {
            scan.cancel.store(true, Ordering::Relaxed);
        }
    }
}

/// Reconciles `archive` for a request that waits for the result, such as
/// opening it from Archive Manager. Joins the reconciliation already running
/// for the same scope. The work is cancelled when the receiver is dropped,
/// unless the Library presents the archive.
pub(super) fn reconcile(archive: &ActiveArchive, cx: &mut App) -> async_channel::Receiver<Outcome> {
    let (sender, receiver) = async_channel::bounded(1);
    let scope = Scope::of(archive);
    let restore = cx
        .global::<Host>()
        .services
        .as_ref()
        .is_ok_and(|services| !services.preferences.scan_on_startup);
    let Some(scans) = scans(cx) else {
        return receiver;
    };
    match scans.0.iter_mut().find(|scan| scan.current(&scope)) {
        Some(scan) => scan.waiters.push(sender),
        None => start(scope, vec![sender], restore, cx),
    }
    receiver
}

/// Starts preparing the presented archive's Library when Main shows it and
/// it has no snapshot, keeps it watched while live refresh is on, and
/// cancels work and watches that nothing needs any more (RT-013).
pub(super) fn sync(cx: &mut App) {
    let host = cx.global_mut::<Host>();
    let main_open = host.windows.contains_key(&views::WindowKind::Main);
    let closing = host.closing();
    let Ok(services) = &mut host.services else {
        return;
    };
    let live = needs_watch(services.preferences.live_watcher, closing, main_open, false);
    let archives = &mut services.archives;
    let presented = archives.active.as_ref().map(Scope::of);
    for scan in &archives.scans.0 {
        let wanted = presented.as_ref() == Some(&scan.scope)
            || scan.waiters.iter().any(|waiter| !waiter.is_closed());
        if !wanted {
            scan.cancel.store(true, Ordering::Relaxed);
        }
    }
    let failed = matches!(archives.library, Library::Failed(_));
    let preference = services.preferences.live_watcher;
    if archives.watching.as_ref().is_some_and(|watching| {
        let shown = presented.as_ref() == Some(&watching.scope);
        let held = watching.holders.iter().any(|holder| !holder.is_closed());
        !needs_watch(preference, closing, main_open && shown, held) || (shown && failed)
    }) {
        archives.watching = None;
    }
    let Some(scope) = presented else {
        return;
    };
    if !main_open || closing {
        return;
    }
    // A change reported while the archive was being opened may be missing
    // from the snapshot it was opened with.
    if let Some(watching) = archives
        .watching
        .as_mut()
        .filter(|watching| watching.scope == scope && watching.behind)
    {
        watching.behind = false;
        refresh(scope, None, cx);
        return;
    }
    if archives.scans.running(&scope) {
        return;
    }
    // A snapshot that is not watched may be out of date: refresh it as the
    // watch starts.
    let unwatched = live && archives.watching.is_none();
    let begin = match archives.library {
        Library::Pending => true,
        Library::Ready(_) => unwatched,
        Library::Failed(_) => false,
    };
    if begin {
        let restore =
            matches!(archives.library, Library::Pending) && !services.preferences.scan_on_startup;
        start(scope, Vec::new(), restore, cx);
    }
}

/// Whether an archive needs a watch: live refresh is on, Archeion is not
/// closing, and Main presents the archive or a pending request will
/// present it (RT-013).
fn needs_watch(preference: bool, closing: bool, shown: bool, held: bool) -> bool {
    preference && !closing && (shown || held)
}

/// Reconciles the archive again, as for a reported change. Work already
/// running for it is repeated once it finishes, since it may have listed the
/// changed folder before the change; `follower` waits for that repetition.
fn refresh(scope: Scope, follower: Option<async_channel::Sender<Outcome>>, cx: &mut App) {
    let Some(scans) = scans(cx) else {
        // Archeion is exiting.
        if let Some(follower) = follower {
            let _ = follower.try_send(Err(Unready::Cancelled));
        }
        return;
    };
    match scans.0.iter_mut().find(|scan| scan.current(&scope)) {
        Some(scan) => {
            scan.again = true;
            scan.followers.extend(follower);
        }
        None => start(scope, follower.into_iter().collect(), false, cx),
    }
}

/// Reconciles the presented `archive` with a scan that starts after this
/// call, so its snapshot includes a change already made to the folder or
/// catalog, as by a rescan or an app-initiated move (ARC-014, ST-015).
///
/// Returns `None`, and does nothing, unless the Library presents `archive`:
/// a stale selection never refreshes another archive (BE-002). The result
/// is the reconciliation's outcome. A `Problem` means the change stands but
/// the Library still shows its previous snapshot and reports the failed
/// refresh; `Cancelled` means the archive was retired or Archeion is
/// exiting. A snapshot is presented only while the Library still presents
/// `archive`; a waiter for the same scan may receive it after a switch.
pub(super) fn reconcile_again(
    archive: &ActiveArchive,
    cx: &mut App,
) -> Option<async_channel::Receiver<Outcome>> {
    let scope = Scope::of(archive);
    let services = cx.global::<Host>().services.as_ref().ok()?;
    if services.archives.active.as_ref().map(Scope::of) != Some(scope.clone()) {
        return None;
    }
    let (sender, receiver) = async_channel::bounded(1);
    refresh(scope, Some(sender), cx);
    Some(receiver)
}

/// Reconciles the presented archive at the user's request, restarting
/// watching that stopped (ARC-013).
pub(super) fn rescan(_: &mut gpui::Window, cx: &mut App) {
    let Ok(services) = &mut cx.global_mut::<Host>().services else {
        return;
    };
    let archives = &mut services.archives;
    let Some(active) = archives.active.clone() else {
        return;
    };
    // A manual request can use the result already on its way. Only a
    // reported change needs a scan guaranteed to start after that change.
    if !matches!(archives.library, Library::Ready(_)) || archives.scans.running(&Scope::of(&active))
    {
        return;
    }
    if paused(archives) {
        archives.watching = None;
    }
    // The user sees the outcome in the Library, not through the request.
    let _ = reconcile_again(&active, cx);
}

/// Prepares a failed Library again (ARC-012).
pub(super) fn retry(_: &mut gpui::Window, cx: &mut App) {
    if let Ok(services) = &mut cx.global_mut::<Host>().services
        && matches!(services.archives.library, Library::Failed(_))
    {
        services.archives.library = Library::Pending;
        services.archives.watching = None;
        let scope = services.archives.active.as_ref().map(Scope::of);
        publish_active(cx);
        if let Some(scope) = scope {
            refresh(scope, None, cx);
        }
    }
}

fn scans(cx: &mut App) -> Option<&mut Scans> {
    let host = cx.global_mut::<Host>();
    if host.closing() {
        return None;
    }
    host.services
        .as_mut()
        .ok()
        .map(|services| &mut services.archives.scans)
}

fn start(scope: Scope, waiters: Vec<async_channel::Sender<Outcome>>, restore: bool, cx: &mut App) {
    let cancel = Arc::new(AtomicBool::new(false));
    let host = cx.global_mut::<Host>();
    let Ok(services) = &mut host.services else {
        return;
    };
    // An archive without a watch starts one with this work.
    let watch = services.preferences.live_watcher
        && !services
            .archives
            .watching
            .as_ref()
            .is_some_and(|watching| watching.scope == scope);
    let (wake, woken) = async_channel::bounded(1);
    services.archives.scans.0.push(Scan {
        scope: scope.clone(),
        cancel: Arc::clone(&cancel),
        waiters,
        again: false,
        followers: Vec::new(),
    });
    // The process waits for the catalog to settle before it exits.
    host.archive_work += 1;
    if matches!(services.archives.library, Library::Ready(_))
        && services.archives.active.as_ref().map(Scope::of).as_ref() == Some(&scope)
    {
        // A toolbar action already borrows Main. Publish once that window
        // is available again, reading the then-current scope.
        cx.defer(publish_active);
    }
    let root = scope.root.clone();
    let work = cx.background_spawn({
        let cancel = Arc::clone(&cancel);
        async move {
            // A full channel already holds a wake for the same news.
            let wake = watch.then_some(move || {
                let _ = wake.try_send(());
            });
            prepare(&root, &cancel, wake, restore)
        }
    });
    cx.spawn(async move |cx| {
        let (outcome, watch) = work.await;
        cx.update(|cx| settle(&cancel, outcome, watch.map(|watch| (watch, woken)), cx));
    })
    .detach();
}

/// Reconciles the archive at `root` with its catalog, first starting a watch
/// that calls `wake` if one is requested.
fn prepare(
    root: &Path,
    cancel: &AtomicBool,
    wake: Option<impl Fn() + Send + 'static>,
    restore: bool,
) -> (Outcome, Option<io::Result<ArchiveWatch>>) {
    let targets = ArchiveTargets::open(root);
    let watch = wake.map(|wake| match &targets {
        Ok(targets) => ArchiveWatch::start(targets, wake),
        Err(error) => Err(io::Error::new(error.kind(), error.to_string())),
    });
    let outcome = match targets {
        Ok(_) => prepare_catalog(root, cancel, restore),
        Err(error) => failed(LibraryProblem::Folder, &error),
    };
    (outcome, watch)
}

fn failed(problem: LibraryProblem, error: &dyn std::fmt::Display) -> Outcome {
    eprintln!("Could not prepare the Library: {error}");
    Err(Unready::Problem(problem))
}

fn prepare_catalog(root: &Path, cancel: &AtomicBool, restore: bool) -> Outcome {
    if !restore {
        return reconcile_catalog(root, cancel);
    }
    let catalog = match BookCatalog::open(root) {
        Ok(catalog) => catalog,
        Err(error) => return failed(LibraryProblem::Data, &error),
    };
    if cancel.load(Ordering::Relaxed) {
        return Err(Unready::Cancelled);
    }
    match catalog.restore_snapshot() {
        Ok(Some(snapshot)) if !cancel.load(Ordering::Relaxed) => return Ok(Arc::new(snapshot)),
        Ok(_) => {}
        Err(error) => {
            eprintln!("Could not restore the last Library snapshot; reconciling: {error}")
        }
    }
    reconcile_open_catalog(&catalog, cancel)
}

fn reconcile_catalog(root: &Path, cancel: &AtomicBool) -> Outcome {
    let catalog = match BookCatalog::open(root) {
        Ok(catalog) => catalog,
        Err(error) => return failed(LibraryProblem::Data, &error),
    };
    reconcile_open_catalog(&catalog, cancel)
}

fn reconcile_open_catalog(catalog: &BookCatalog, cancel: &AtomicBool) -> Outcome {
    if cancel.load(Ordering::Relaxed) {
        return Err(Unready::Cancelled);
    }
    for _ in 0..STALE_ATTEMPTS {
        let since = match catalog.generation() {
            Ok(since) => since,
            Err(error) => return failed(LibraryProblem::Data, &error),
        };
        let scan = match catalog.scan(cancel) {
            Ok(scan) => scan,
            Err(ScanError::Cancelled) => return Err(Unready::Cancelled),
            Err(error @ ScanError::Unavailable(_)) => {
                return failed(LibraryProblem::Folder, &error);
            }
        };
        for warning in &scan.cache_warnings {
            eprintln!("Archive cache warning: {warning:?}");
        }
        // Work retired by now is not published; a later cancel only keeps
        // its result from being shown.
        if cancel.load(Ordering::Relaxed) {
            return Err(Unready::Cancelled);
        }
        match catalog.publish(since, scan, now_ms()) {
            Ok(reconciliation) => {
                if !cancel.load(Ordering::Relaxed)
                    && let Err(error) = catalog.save_snapshot(&reconciliation, cancel)
                {
                    // Derived publication is not the durable catalog effect.
                    eprintln!("Could not save the last Library snapshot: {error}");
                }
                return Ok(Arc::new(reconciliation));
            }
            // Another change to the catalog finished first: scan again.
            Err(PublishError::Stale) => {}
            Err(error @ PublishError::Storage(_)) => {
                return failed(LibraryProblem::Data, &error);
            }
        }
    }
    failed(
        LibraryProblem::Data,
        &"the book catalog kept changing during the scan",
    )
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
        })
}

type StartedWatch = (io::Result<ArchiveWatch>, async_channel::Receiver<()>);

/// Delivers a finished reconciliation to its waiters and, if the Library
/// still presents its scope, to the Library.
fn settle(cancel: &Arc<AtomicBool>, outcome: Outcome, watch: Option<StartedWatch>, cx: &mut App) {
    cx.global_mut::<Host>().archive_work -= 1;
    deliver(cancel, outcome, watch, cx);
    quit_if_settled(cx);
}

fn deliver(cancel: &Arc<AtomicBool>, outcome: Outcome, watch: Option<StartedWatch>, cx: &mut App) {
    let host = cx.global_mut::<Host>();
    let closing = host.closing();
    let main_open = host.windows.contains_key(&views::WindowKind::Main);
    let Ok(services) = &mut host.services else {
        return;
    };
    let live_preference = services.preferences.live_watcher;
    let archives = &mut services.archives;
    let Some(index) = archives
        .scans
        .0
        .iter()
        .position(|scan| Arc::ptr_eq(&scan.cancel, cancel))
    else {
        return;
    };
    let scan = archives.scans.0.swap_remove(index);
    // A cancelled scan's result is never current, even if it completed.
    let outcome = if cancel.load(Ordering::Relaxed) {
        Err(Unready::Cancelled)
    } else {
        outcome
    };
    for waiter in &scan.waiters {
        let _ = waiter.try_send(outcome.clone());
    }
    let presented = archives.active.as_ref().map(Scope::of) == Some(scan.scope.clone());
    if presented {
        match &outcome {
            Ok(snapshot) => {
                archives.library = Library::Ready(Arc::clone(snapshot));
                archives.refresh_failed = None;
            }
            // A refresh that fails keeps the archive's accepted snapshot
            // and says that it may be out of date (STATE-037).
            Err(Unready::Problem(problem)) => {
                if matches!(archives.library, Library::Ready(_)) {
                    archives.refresh_failed = Some(*problem);
                } else {
                    archives.library = Library::Failed(*problem);
                }
            }
            Err(Unready::Cancelled) => {}
        }
    }
    let holders: Vec<_> = scan
        .waiters
        .iter()
        .filter(|waiter| !waiter.is_closed())
        .cloned()
        .collect();
    let watched = archives
        .watching
        .as_ref()
        .is_some_and(|watching| watching.scope == scan.scope);
    // A refresh that fails leaves the snapshot behind the folder: live
    // refresh stops and is reported, so the user can rescan.
    let behind = presented
        && matches!(archives.library, Library::Ready(_))
        && matches!(outcome, Err(Unready::Problem(_)));
    let state = match (watch, &outcome) {
        _ if behind => Some(None),
        (Some(_), _) if watched => None,
        (Some((Ok(watch), woken)), Ok(_)) => Some(Some((watch, woken))),
        (Some((Err(error), _)), Ok(_)) => {
            eprintln!("Live refresh is unavailable for this archive: {error}");
            Some(None)
        }
        _ => None,
    };
    if let Some(live) = state
        && needs_watch(
            live_preference,
            closing,
            main_open && presented,
            !holders.is_empty(),
        )
    {
        if let Some((_, woken)) = &live {
            listen(scan.scope.clone(), woken.clone(), cx);
        }
        if let Ok(services) = &mut cx.global_mut::<Host>().services {
            services.archives.watching = Some(Watching {
                scope: scan.scope.clone(),
                live,
                holders,
                behind: false,
            });
        }
    }
    if presented {
        publish_active(cx);
    } else if scan.again
        && let Ok(services) = &mut cx.global_mut::<Host>().services
        && let Some(watching) = services
            .archives
            .watching
            .as_mut()
            .filter(|watching| watching.scope == scan.scope)
    {
        // A request still opening the archive received a snapshot that may
        // predate a change; reconcile it once it is presented.
        watching.behind = true;
    }
    // Only the presented archive is reconciled again. Followers of work
    // that is retired or not repeated settle as cancelled.
    let cancelled = matches!(outcome, Err(Unready::Cancelled));
    if scan.again && presented && !closing && !cancelled {
        start(scan.scope, scan.followers, false, cx);
    } else {
        for follower in &scan.followers {
            let _ = follower.try_send(Err(Unready::Cancelled));
        }
    }
    // Work that settled without a watch may leave the presented archive
    // unwatched: watch it again.
    sync(cx);
}

/// Reconciles the watched archive when its watch has news, after letting
/// changes gather.
fn listen(scope: Scope, woken: async_channel::Receiver<()>, cx: &mut App) {
    cx.spawn(async move |cx| {
        // The channel closes when the watch is dropped.
        while woken.recv().await.is_ok() {
            cx.background_executor().timer(GATHER).await;
            cx.update(|cx| observe(&scope, &woken, cx));
        }
    })
    .detach();
}

fn observe(scope: &Scope, woken: &async_channel::Receiver<()>, cx: &mut App) {
    let Ok(services) = &mut cx.global_mut::<Host>().services else {
        return;
    };
    let presented = services.archives.active.as_ref().map(Scope::of).as_ref() == Some(scope);
    let Some(watching) = services
        .archives
        .watching
        .as_mut()
        .filter(|watching| watching.scope == *scope)
    else {
        return;
    };
    let Some((watch, _)) = watching
        .live
        .as_ref()
        .filter(|(_, current)| current.same_channel(woken))
    else {
        return;
    };
    let observed = watch.take();
    if observed.overflowed {
        eprintln!("Live refresh missed changes; reconciling the whole archive");
    }
    let interrupted = observed.interrupted.is_some();
    if let Some(error) = observed.interrupted {
        eprintln!("Live refresh stopped: {error}");
        watching.live = None;
    }
    // Changes made before watching stopped are reconciled too. An archive
    // that is still being opened is reconciled once it is presented.
    let changed = observed.changed || interrupted;
    if !presented {
        watching.behind |= changed;
        return;
    }
    if interrupted {
        publish_active(cx);
    }
    if changed && !cx.global::<Host>().closing() {
        refresh(scope.clone(), None, cx);
    }
}
