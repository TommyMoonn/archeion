use std::{
    collections::{HashMap, HashSet},
    fs,
};

use archeion::{appearance::Appearance, system_appearance::SystemAppearance};
use domain::{
    archive_registry::ArchiveRegistry,
    preferences::{CardSize, Installation, PreferenceChange, PreferencesStore},
};
use gpui::{Task, TestAppContext};
use views::{HostWindow, WindowContent, WindowKind};

use super::super::{
    Services,
    archives::{Archives, presented},
    open as open_window,
};
use super::*;

fn archive(cx: &mut TestAppContext, root: &Path) -> ActiveArchive {
    let folder = root.join("Library");
    fs::create_dir(&folder).unwrap();
    let registry = ArchiveRegistry::open(root, Installation::Development).unwrap();
    let id = registry.register(&folder).unwrap().id;
    registry.activate(id).unwrap();
    let archives = Archives::open(root.to_path_buf(), Installation::Development);
    let active = archives.active.clone().unwrap();
    let store = Arc::new(PreferencesStore::open(root, Installation::Development).unwrap());
    store.update(PreferenceChange::LiveWatcher(false)).unwrap();
    cx.set_global(Host {
        services: Ok(Services {
            preferences: store.read().unwrap(),
            store,
            archives,
            books_view: Choice::default(),
            book_query: BookQueryChoices::default(),
            folders_view: Choice::default(),
            folders_sort: Choice::default(),
            series_view: Choice::default(),
            series_sort: Choice::default(),
            sidebar_width: Choice::default(),
            details_pinned: Choice::default(),
            details_width: Choice::default(),
        }),
        windows: HashMap::new(),
        opening: HashSet::new(),
        native_windows: 0,
        placement_busy: false,
        placement_prompt: false,
        placement_error: None,
        deferred_close: None,
        link_owner: None,
        picker_owner: None,
        archive_work: 0,
        launched: false,
        exiting: false,
        text_scale: 1.0,
        text_scale_task: None,
        appearance_changes: async_channel::bounded(1).0,
        _system_appearance: Task::ready(()),
    });
    active
}

fn add_book(root: &Path, name: &str) {
    fs::write(
        root.join(name),
        include_bytes!("../../../../domain/tests/fixtures/original.epub"),
    )
    .unwrap();
}

#[gpui::test]
fn a_new_request_for_a_retired_archive_gets_a_fresh_scan(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let active = archive(cx, root.path());
    add_book(&active.root, "One.epub");
    let latest = cx.update(|cx| {
        // No window presents the archive after the selection is retired.
        cx.global_mut::<Host>()
            .services
            .as_mut()
            .unwrap()
            .archives
            .active = None;
        let retired = reconcile(&active, cx);
        drop(retired);
        sync(cx);
        // Neither scheduled worker can run until the test dispatcher is pumped.
        let latest = reconcile(&active, cx);
        assert!(matches!(
            latest.try_recv(),
            Err(async_channel::TryRecvError::Empty)
        ));
        latest
    });
    cx.run_until_parked();
    let accepted = latest.try_recv().unwrap().unwrap();
    assert_eq!(accepted.present.len(), 1);
    assert_eq!(
        BookCatalog::open(&active.root)
            .unwrap()
            .generation()
            .unwrap(),
        accepted.generation
    );
}

#[gpui::test]
fn changes_during_a_scan_are_reconciled_after_its_snapshot_is_delivered(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let active = archive(cx, root.path());
    add_book(&active.root, "One.epub");
    let scope = Scope::of(&active);
    let cancel = Arc::new(AtomicBool::new(false));
    let first = reconcile_catalog(&active.root, &cancel).unwrap();
    add_book(&active.root, "Two.epub");
    cx.update(|cx| {
        // Discovery is finished, but the owner has not received its result.
        let host = cx.global_mut::<Host>();
        host.archive_work = 1;
        host.services.as_mut().unwrap().archives.scans.0.push(Scan {
            scope: scope.clone(),
            cancel: Arc::clone(&cancel),
            waiters: Vec::new(),
            again: false,
            followers: Vec::new(),
        });
        refresh(scope.clone(), None, cx);
        refresh(scope, None, cx);
        settle(&cancel, Ok(Arc::clone(&first)), None, cx);
        let (_, Library::Ready(snapshot)) =
            presented(&cx.global::<Host>().services.as_ref().unwrap().archives).unwrap()
        else {
            panic!("the first completed scan was not published");
        };
        assert_eq!(snapshot.present.len(), 1);
    });
    cx.run_until_parked();
    let (_, Library::Ready(refreshed)) = cx
        .read_global(|host: &Host, _| presented(&host.services.as_ref().unwrap().archives))
        .unwrap()
    else {
        panic!("the follow-up scan did not publish");
    };
    assert_eq!(refreshed.present.len(), 2);
    assert!(
        refreshed
            .present
            .iter()
            .any(|book| book.id == first.present[0].id)
    );
}

/// Opens a Main window that presents `active`, as the host does.
fn main_window(cx: &mut TestAppContext, active: &ActiveArchive) -> gpui::WindowHandle<HostWindow> {
    cx.update(|cx| {
        let services = cx.global::<Host>().services.as_ref().unwrap();
        let preferences = services.preferences.clone();
        Appearance::install(
            &preferences,
            None,
            SystemAppearance {
                dark: false,
                contrast: None,
                reduced_motion: false,
            },
            cx,
        );
        cx.on_window_closed(super::super::window_closed).detach();
    });
    let main = cx.add_window(|window, cx| {
        HostWindow::new(
            WindowContent::Library {
                archive: Some((active.clone(), Library::Pending)),
                freshness: Freshness::Current,
                presentation: Box::new(presentation(
                    cx.global::<Host>().services.as_ref().unwrap(),
                )),
                actions: views::library::LibraryActions {
                    open: |_, _, _| false,
                    retry,
                    rescan,
                    choose_view,
                    choose_sort,
                    choose_filters,
                    choose_folder_view,
                    choose_folder_sort,
                    choose_series_view,
                    choose_series_sort,
                    resize_sidebar,
                    pin_details,
                    resize_details,
                },
            },
            |_, _, _| false,
            super::super::caption(WindowKind::Main),
            window,
            cx,
        )
    });
    cx.update(|cx| {
        cx.global_mut::<Host>()
            .windows
            .insert(WindowKind::Main, main);
    });
    main
}

fn archives(cx: &TestAppContext) -> (Library, Freshness) {
    cx.read_global(|host: &Host, _| {
        let archives = &host.services.as_ref().unwrap().archives;
        (archives.library.clone(), freshness(archives))
    })
}

fn ready(library: Library) -> Arc<Reconciliation> {
    match library {
        Library::Ready(snapshot) => snapshot,
        other => panic!("the Library is not ready: {other:?}"),
    }
}

#[gpui::test]
fn a_change_made_during_a_scan_publishes_with_the_follow_up_scan(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let active = archive(cx, root.path());
    add_book(&active.root, "One.epub");
    main_window(cx, &active);
    let scope = Scope::of(&active);
    let cancel = Arc::new(AtomicBool::new(false));
    // A scan has listed the folder but its result has not reached the owner.
    let listed = reconcile_catalog(&active.root, &cancel).unwrap();
    cx.update(|cx| {
        let host = cx.global_mut::<Host>();
        host.archive_work = 1;
        host.services.as_mut().unwrap().archives.scans.0.push(Scan {
            scope,
            cancel: Arc::clone(&cancel),
            waiters: Vec::new(),
            again: false,
            followers: Vec::new(),
        });
    });
    // An app-initiated move commits, then asks for publication.
    let catalog = BookCatalog::open(&active.root).unwrap();
    catalog
        .expect_move(Path::new("One.epub"), Path::new("Moved.epub"))
        .unwrap();
    fs::rename(active.root.join("One.epub"), active.root.join("Moved.epub")).unwrap();
    let published = cx.update(|cx| {
        let published = reconcile_again(&active, cx).unwrap();
        settle(&cancel, Ok(Arc::clone(&listed)), None, cx);
        // The older scan's result is not the change's publication.
        assert!(published.try_recv().is_err());
        published
    });
    cx.run_until_parked();
    let moved = published.try_recv().unwrap().unwrap();
    let (library, freshness) = archives(cx);
    assert!(Arc::ptr_eq(&ready(library), &moved));
    assert_eq!(freshness, Freshness::Current);
    // One book, moved with its identity: coherent topology and count.
    assert_eq!(moved.present.len(), 1);
    assert!(moved.absent.is_empty());
    assert_eq!(moved.present[0].id, listed.present[0].id);
    assert_eq!(moved.scan.books[0].path, Path::new("Moved.epub"));
}

#[gpui::test]
fn a_failed_refresh_keeps_the_snapshot_and_reports_it_until_one_succeeds(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let active = archive(cx, root.path());
    add_book(&active.root, "One.epub");
    let main = main_window(cx, &active);
    gpui::VisualTestContext::from_window(main.into(), cx).simulate_accessibility_activation();
    cx.update(sync);
    cx.run_until_parked();
    let accepted = ready(archives(cx).0);

    // The folder disappears after the change it was asked to publish.
    let away = root.path().join("Away");
    fs::rename(&active.root, &away).unwrap();
    let refreshed = cx.update(|cx| reconcile_again(&active, cx).unwrap());
    cx.run_until_parked();
    assert!(matches!(
        refreshed.try_recv().unwrap(),
        Err(Unready::Problem(LibraryProblem::Folder))
    ));
    let (library, freshness) = archives(cx);
    assert!(Arc::ptr_eq(&ready(library), &accepted));
    assert_eq!(freshness, Freshness::RefreshFailed(LibraryProblem::Folder));

    fs::rename(&away, &active.root).unwrap();
    add_book(&active.root, "Two.epub");
    let retried = main
        .update(cx, |_, window, cx| {
            rescan(window, cx);
            let archives = &cx.global::<Host>().services.as_ref().unwrap().archives;
            assert_eq!(super::freshness(archives), Freshness::Refreshing);
            assert!(Arc::ptr_eq(&ready(archives.library.clone()), &accepted));
            let joined = reconcile(&active, cx);
            rescan(window, cx);
            joined
        })
        .unwrap();
    // Draw after the toolbar releases Main, before the executor can
    // deliver the scan. A synchronous publish would miss this window.
    cx.update_window(main.into(), |_, window, cx| {
        window.draw(cx).clear(cx);
        let tree = window.debug_a11y_tree_json().unwrap();
        assert!(tree.contains("Wait for the archive scan to finish"));
    })
    .unwrap();
    cx.run_until_parked();
    let retried = retried.try_recv().unwrap().unwrap();
    let (library, freshness) = archives(cx);
    assert!(Arc::ptr_eq(&ready(library), &retried));
    assert_eq!(retried.present.len(), 2);
    assert_eq!(freshness, Freshness::Current);
}

#[gpui::test]
fn a_change_to_a_retired_archive_settles_as_cancelled_without_a_rescan(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let active = archive(cx, root.path());
    main_window(cx, &active);
    let cancel = Arc::new(AtomicBool::new(false));
    let listed = reconcile_catalog(&active.root, &cancel).unwrap();
    cx.update(|cx| {
        let host = cx.global_mut::<Host>();
        host.archive_work = 1;
        host.services.as_mut().unwrap().archives.scans.0.push(Scan {
            scope: Scope::of(&active),
            cancel: Arc::clone(&cancel),
            waiters: Vec::new(),
            again: false,
            followers: Vec::new(),
        });
        let published = reconcile_again(&active, cx).unwrap();
        // Another selection retires the archive before the scan settles.
        cx.global_mut::<Host>()
            .services
            .as_mut()
            .unwrap()
            .archives
            .active = None;
        settle(&cancel, Ok(listed), None, cx);
        assert!(matches!(published.try_recv(), Ok(Err(Unready::Cancelled))));
        let archives = &cx.global::<Host>().services.as_ref().unwrap().archives;
        assert!(archives.scans.0.is_empty());
    });
}

#[gpui::test]
fn only_the_presented_archive_accepts_a_change_to_publish(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let active = archive(cx, root.path());
    let elsewhere = ActiveArchive {
        root: root.path().join("Elsewhere"),
        ..active.clone()
    };
    cx.update(|cx| {
        assert!(reconcile_again(&elsewhere, cx).is_none());
        assert!(reconcile_again(&active, cx).is_some());
    });
}

#[gpui::test]
fn a_change_reported_while_an_archive_opens_is_reconciled_once_presented(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let active = archive(cx, root.path());
    add_book(&active.root, "One.epub");
    let opened = cx.update(|cx| {
        // Another archive is presented while this one is being opened.
        cx.global_mut::<Host>()
            .services
            .as_mut()
            .unwrap()
            .archives
            .active = None;
        reconcile(&active, cx)
    });
    cx.run_until_parked();
    let prepared = opened.try_recv().unwrap().unwrap();

    let (wake, woken) = async_channel::bounded::<()>(1);
    let targets = ArchiveTargets::open(&active.root).unwrap();
    let watch = ArchiveWatch::start(&targets, move || {
        let _ = wake.try_send(());
    })
    .unwrap();
    add_book(&active.root, "Two.epub");
    // The native watch thread reports the copy; never wait for it unbounded.
    let reported = std::time::Instant::now();
    while woken.is_empty() {
        assert!(
            reported.elapsed() < Duration::from_secs(10),
            "the watch reported the new book"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    let (holder, _held) = async_channel::bounded(1);
    cx.update(|cx| {
        let services = cx.global_mut::<Host>().services.as_mut().unwrap();
        services
            .store
            .update(PreferenceChange::LiveWatcher(true))
            .unwrap();
        services.preferences = services.store.read().unwrap();
        services.archives.watching = Some(Watching {
            scope: Scope::of(&active),
            live: Some((watch, woken.clone())),
            holders: vec![holder],
            behind: false,
        });
        observe(&Scope::of(&active), &woken, cx);
        let archives = &cx.global::<Host>().services.as_ref().unwrap().archives;
        assert!(
            archives.scans.0.is_empty(),
            "a held archive is not reconciled yet"
        );
        assert!(archives.watching.as_ref().unwrap().behind);
    });

    // The open commits with the snapshot it prepared, then the Library
    // presents it.
    main_window(cx, &active);
    cx.update(|cx| {
        let archives = &mut cx.global_mut::<Host>().services.as_mut().unwrap().archives;
        archives.active = Some(active.clone());
        archives.library = Library::Ready(prepared);
        sync(cx);
    });
    cx.run_until_parked();
    assert_eq!(ready(archives(cx).0).present.len(), 2);
}

#[gpui::test]
fn the_library_owns_live_refresh_only_while_open_and_enabled(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let active = archive(cx, root.path());
    add_book(&active.root, "One.epub");
    let main = main_window(cx, &active);
    let about = cx.add_window(|window, cx| {
        HostWindow::new(
            WindowContent::About(views::AboutContent {
                version: "test",
                open_link: |_, _, _| {},
                opening: false,
            }),
            |_, _, _| false,
            super::super::caption(WindowKind::About),
            window,
            cx,
        )
    });
    cx.update(|cx| {
        cx.global_mut::<Host>()
            .windows
            .insert(WindowKind::About, about);
        sync(cx);
    });
    cx.run_until_parked();
    cx.read_global(|host: &Host, _| {
        let archives = &host.services.as_ref().unwrap().archives;
        assert!(
            matches!(&archives.library, Library::Ready(snapshot) if snapshot.present.len() == 1)
        );
        assert!(archives.watching.is_none());
    });

    let (wake, woken) = async_channel::bounded::<()>(1);
    let targets = ArchiveTargets::open(&active.root).unwrap();
    let watch = ArchiveWatch::start(&targets, move || {
        let _ = wake.try_send(());
    })
    .unwrap();
    cx.update(|cx| {
        let services = cx.global_mut::<Host>().services.as_mut().unwrap();
        services
            .store
            .update(PreferenceChange::LiveWatcher(true))
            .unwrap();
        services.preferences = services.store.read().unwrap();
        // Model a watch that is already running. Its native thread must
        // never wake the single-threaded GPUI test scheduler.
        services.archives.watching = Some(Watching {
            scope: Scope::of(&active),
            live: Some((watch, woken.clone())),
            holders: Vec::new(),
            behind: false,
        });
        sync(cx);
    });
    assert!(!woken.is_closed());
    main.update(cx, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
    assert!(
        woken.is_closed(),
        "closing the Library must release the native watch"
    );
    assert!(cx.windows().contains(&about.into()));
}

#[gpui::test]
fn a_pending_library_window_is_reused_and_keeps_archeion_open(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    archive(cx, root.path());
    let (first, second) = cx.update(|cx| {
        let preferences = cx
            .global::<Host>()
            .services
            .as_ref()
            .unwrap()
            .preferences
            .clone();
        Appearance::install(
            &preferences,
            None,
            SystemAppearance {
                dark: false,
                contrast: None,
                reduced_motion: false,
            },
            cx,
        );
        // GPUI creates windows asynchronously. Until it has, a second request
        // reuses the pending window and nothing open does not mean exit.
        let first = open_window(WindowKind::Main, None, cx).unwrap();
        let second = open_window(WindowKind::Main, None, cx).unwrap();
        super::super::settle(cx);
        assert!(!cx.global::<Host>().exiting);
        (first, second)
    });
    cx.run_until_parked();
    assert!(cx.foreground_executor().block_test(first));
    assert!(cx.foreground_executor().block_test(second));
    assert_eq!(cx.windows().len(), 1);
    cx.read_global(|host: &Host, _| {
        assert!(host.opening.is_empty());
        assert!(host.windows.contains_key(&WindowKind::Main));
        assert!(!host.exiting);
    });
}

fn shown_view(cx: &TestAppContext) -> Presentation {
    cx.read_global(|host: &Host, _| presentation(host.services.as_ref().unwrap()))
}

/// A chosen view shows at once and the latest of several quick choices is
/// the one saved. A save that fails brings back the saved view and says so
/// until the next choice (LIB-006, SET-002, ST-014).
#[gpui::test]
fn library_choices_save_independently_and_recover_after_a_failed_write(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let store = PreferencesStore::open(root.path(), Installation::Development).unwrap();
    store
        .update(PreferenceChange::SeriesCardSize(CardSize::Small))
        .unwrap();
    store
        .update(PreferenceChange::FoldersCardSize(CardSize::Large))
        .unwrap();
    store
        .update(PreferenceChange::FilterPublishers(vec!["Orbit".into()]))
        .unwrap();
    archive(cx, root.path());
    let saved = |cx: &TestAppContext| {
        cx.read_global(|host: &Host, _| {
            host.services
                .as_ref()
                .unwrap()
                .store
                .read()
                .unwrap()
                .books_view
        })
    };
    let initial = shown_view(cx);
    assert_eq!(initial.view, BookView::Grid);
    assert_eq!(
        (
            initial.folder_view,
            initial.folder_sort,
            initial.folder_card_size
        ),
        (FolderView::List, FolderSort::Name, CardSize::Large)
    );
    assert_eq!(
        (
            initial.series_view,
            initial.series_sort,
            initial.series_card_size
        ),
        (BookView::Grid, SeriesSort::Title, CardSize::Small)
    );
    cx.update(|cx| {
        choose_series_view(BookView::List, cx);
        choose_series_sort(SeriesSort::RecentlyOpened, cx);
        choose_folder_view(FolderView::Cards, cx);
        choose_folder_sort(FolderSort::MostBooks, cx);
        resize_sidebar(280, cx);
        pin_details(true, cx);
        resize_details(360, cx);
        resize_details(416, cx);
        choose_view(BookView::List, cx);
        resize_sidebar(312, cx);
        choose_view(BookView::Grid, cx);
        choose_sort(BookSort::Author, cx);
        choose_sort(BookSort::RecentlyAdded, cx);
        choose_filters(
            BookFilters {
                languages: vec!["en".into()],
                statuses: vec![ReadingStatus::InProgress],
                missing_cover: true,
                ..initial.filters.clone()
            },
            cx,
        );
    });
    // List is being written when Grid is chosen; Grid is written after it.
    assert_eq!(shown_view(cx).view, BookView::Grid);
    assert_eq!(shown_view(cx).sort, BookSort::RecentlyAdded);
    assert_eq!(shown_view(cx).filters.languages, ["en"]);
    cx.run_until_parked();
    assert_eq!(saved(cx), BookView::Grid);
    assert!(!shown_view(cx).unsaved);
    let reopened = PreferencesStore::open(root.path(), Installation::Development).unwrap();
    let prefs = reopened.read().unwrap();
    assert_eq!(prefs.sidebar_width, Some(312));
    assert!(prefs.book_details_pinned);
    assert_eq!(prefs.book_details_width, 416);
    assert!(!shown_view(cx).details_unsaved);
    assert_eq!(
        (prefs.series_view, prefs.series_sort, prefs.series_card_size),
        (BookView::List, SeriesSort::RecentlyOpened, CardSize::Small)
    );
    assert!(!shown_view(cx).series_unsaved);
    assert_eq!(
        (
            prefs.folders_view,
            prefs.folders_sort,
            prefs.folders_card_size
        ),
        (FolderView::Cards, FolderSort::MostBooks, CardSize::Large)
    );
    assert_eq!(
        (prefs.books_view, prefs.books_card_size),
        (BookView::Grid, CardSize::Medium)
    );
    assert_eq!(prefs.books_sort, BookSort::RecentlyAdded);
    // Only the changed categories are written; the saved publisher stays.
    assert_eq!(
        (
            &prefs.filter_languages,
            &prefs.filter_reading_statuses,
            prefs.filter_missing_cover,
            &prefs.filter_publishers,
            prefs.filter_favorites_only,
        ),
        (
            &vec!["en".to_owned()],
            &vec![ReadingStatus::InProgress],
            true,
            &vec!["Orbit".to_owned()],
            false
        )
    );
    assert_eq!(shown_view(cx).filters.publishers, ["Orbit"]);

    let file = root
        .path()
        .join(Installation::Development.identity())
        .join("data/records/preferences.json");
    let mut permissions = fs::metadata(&file).unwrap().permissions();
    permissions.set_readonly(true);
    fs::set_permissions(&file, permissions.clone()).unwrap();
    cx.update(|cx| resize_sidebar(248, cx));
    assert_eq!(shown_view(cx).sidebar_width, Some(248));
    cx.run_until_parked();
    let failed = shown_view(cx);
    assert_eq!(
        (failed.sidebar_width, failed.width_unsaved),
        (Some(312), true)
    );
    assert_eq!(reopened.read().unwrap().sidebar_width, Some(312));
    assert!(!failed.unsaved);
    #[allow(clippy::permissions_set_readonly_false)]
    permissions.set_readonly(false);
    fs::set_permissions(&file, permissions).unwrap();
    cx.update(|cx| resize_sidebar(248, cx));
    cx.run_until_parked();
    assert!(!shown_view(cx).width_unsaved);
    assert_eq!(reopened.read().unwrap().sidebar_width, Some(248));
}

#[gpui::test]
fn a_failed_view_choice_restores_the_saved_view_until_retry(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    // Each case has one failed edit. Two failures in a single store leave
    // both recovery drafts occupied, which requires explicit recovery before retry.
    let english = || BookFilters {
        languages: vec!["en".into()],
        ..BookFilters::default()
    };
    for (name, choose, view, sort, filters) in [
        (
            "books",
            (|cx: &mut App| choose_view(BookView::List, cx)) as fn(&mut App),
            BookView::List,
            FolderSort::Name,
            BookFilters::default(),
        ),
        (
            "folders",
            |cx: &mut App| choose_folder_sort(FolderSort::Path, cx),
            BookView::Grid,
            FolderSort::Path,
            BookFilters::default(),
        ),
        (
            "filters",
            |cx: &mut App| {
                choose_filters(
                    BookFilters {
                        languages: vec!["en".into()],
                        ..BookFilters::default()
                    },
                    cx,
                )
            },
            BookView::Grid,
            FolderSort::Name,
            english(),
        ),
    ] {
        let local = root.path().join(name);
        fs::create_dir(&local).unwrap();
        archive(cx, &local);
        let store = PreferencesStore::open(&local, Installation::Development).unwrap();
        let file = local
            .join(Installation::Development.identity())
            .join("data/records/preferences.json");
        let mut permissions = fs::metadata(&file).unwrap().permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&file, permissions.clone()).unwrap();
        cx.update(choose);
        let optimistic = shown_view(cx);
        assert_eq!(
            (optimistic.view, optimistic.folder_sort, &optimistic.filters),
            (view, sort, &filters)
        );
        cx.run_until_parked();
        let failed = shown_view(cx);
        assert_eq!(
            (failed.view, failed.folder_sort, &failed.filters),
            (BookView::Grid, FolderSort::Name, &BookFilters::default())
        );
        assert_eq!(
            (failed.unsaved, failed.folder_unsaved),
            (
                view == BookView::List || filters.is_active(),
                sort == FolderSort::Path
            )
        );
        let saved = store.read().unwrap();
        assert_eq!(
            (
                saved.books_view,
                saved.folders_sort,
                &saved.filter_languages
            ),
            (BookView::Grid, FolderSort::Name, &Vec::new())
        );

        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
        fs::set_permissions(&file, permissions).unwrap();
        cx.update(choose);
        cx.run_until_parked();
        let retried = shown_view(cx);
        assert_eq!(
            (retried.view, retried.folder_sort, &retried.filters),
            (view, sort, &filters)
        );
        assert!(!retried.unsaved && !retried.folder_unsaved);
        let saved = store.read().unwrap();
        assert_eq!(
            (
                saved.books_view,
                saved.folders_sort,
                &saved.filter_languages
            ),
            (view, sort, &filters.languages)
        );
    }
}

#[gpui::test]
fn startup_scan_off_restores_the_last_snapshot_until_manual_rescan(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let active = archive(cx, root.path());
    add_book(&active.root, "One.epub");
    let accepted = reconcile_catalog(&active.root, &AtomicBool::new(false)).unwrap();
    add_book(&active.root, "Two.epub");
    cx.update(|cx| {
        let services = cx.global_mut::<Host>().services.as_mut().unwrap();
        services
            .store
            .update(PreferenceChange::ScanOnStartup(false))
            .unwrap();
        services.preferences = services.store.read().unwrap();
    });
    let main = main_window(cx, &active);
    cx.update(sync);
    cx.run_until_parked();
    let (library, freshness) = archives(cx);
    let restored = ready(library);
    assert!(restored.is_restored());
    assert_eq!(restored.present, accepted.present);
    assert_eq!(freshness, Freshness::Cached);

    main.update(cx, |_, window, cx| rescan(window, cx)).unwrap();
    cx.run_until_parked();
    let (library, freshness) = archives(cx);
    let refreshed = ready(library);
    assert!(!refreshed.is_restored());
    assert_eq!(refreshed.present.len(), 2);
    assert_eq!(freshness, Freshness::Current);
    let saved = BookCatalog::open(&active.root)
        .unwrap()
        .restore_snapshot()
        .unwrap()
        .unwrap();
    assert_eq!(saved.present, refreshed.present);
}

#[test]
fn preparation_scans_when_enabled_or_when_the_snapshot_is_unusable() {
    let root = tempfile::tempdir().unwrap();
    let cancel = AtomicBool::new(false);
    add_book(root.path(), "One.epub");
    let initial = prepare_catalog(root.path(), &cancel, true).unwrap();
    assert!(!initial.is_restored());
    assert_eq!(initial.present.len(), 1);

    add_book(root.path(), "Two.epub");
    let scanned = prepare_catalog(root.path(), &cancel, false).unwrap();
    assert!(!scanned.is_restored());
    assert_eq!(scanned.present.len(), 2);

    fs::write(
        root.path().join(".archeion-native/cache/library.snapshot"),
        b"damaged",
    )
    .unwrap();
    add_book(root.path(), "Three.epub");
    let recovered = prepare_catalog(root.path(), &cancel, true).unwrap();
    assert!(!recovered.is_restored());
    assert_eq!(recovered.present.len(), 3);
    assert!(
        BookCatalog::open(root.path())
            .unwrap()
            .restore_snapshot()
            .unwrap()
            .is_some()
    );
}
