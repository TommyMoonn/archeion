use std::{fs, path::Path, sync::atomic::AtomicBool};

use domain::{
    archive_registry::ArchiveRegistry,
    book_catalog::BookCatalog,
    preferences::{Installation, ShortcutOverrides},
};
use gpui::{Bounds, Global, TestAppContext, VisualTestContext, WindowHandle, px, size};

use super::*;
use crate::{HostWindow, Shortcuts, WindowContent};

fn fixture(name: &str) -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../domain/tests/fixtures")
        .join(name)
}

fn add(root: &Path, file: &str, fixture_name: Option<&str>) {
    let path = root.join(file);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    match fixture_name {
        Some(name) => {
            fs::copy(fixture(name), path).unwrap();
        }
        None => fs::write(path, b"not an EPUB").unwrap(),
    }
}

/// Reconciles `root` with its catalog as the host does.
fn reconcile(root: &Path) -> Arc<Reconciliation> {
    let catalog = BookCatalog::open(root).unwrap();
    let since = catalog.generation().unwrap();
    let scan = catalog.scan(&AtomicBool::new(false)).unwrap();
    Arc::new(catalog.publish(since, scan, 1).unwrap())
}

/// The index names each known book once, present or not, by title with
/// the file's name standing in for a missing one, and says which cannot be
/// used (LIB-001, LIB-004, LAY-016).
#[test]
fn the_index_lists_present_and_absent_books_by_title_with_their_presence() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    add(root, "b.epub", Some("original.epub"));
    add(root, "gone.epub", Some("original.epub"));
    add(root, "Fiction/c.epub", Some("other-publication.epub"));
    add(root, "aardvark.epub", None);
    reconcile(root);
    fs::remove_file(root.join("gone.epub")).unwrap();
    let index = BookIndex::of_snapshot(&reconcile(root), |_| BookFacts::default());
    let result = index.query(&BookQuery {
        collection: Collection::Library,
        text: String::new(),
        filters: BookFilters::default(),
        sort: BookSort::Title,
    });
    let books: Vec<_> = result.books.iter().map(|&at| &index.books()[at]).collect();
    let seen: Vec<_> = books
        .iter()
        .map(|book| (book.title.as_str(), book.presence))
        .collect();
    assert_eq!(
        seen,
        [
            ("aardvark", Presence::Unreadable),
            ("Original", Presence::Available),
            ("Original", Presence::Missing),
            ("Replacement", Presence::Available),
        ]
    );
    // Equal titles keep a stable order by file.
    assert_eq!(books[1].path, Path::new("b.epub"));
    assert_eq!(books[2].path, Path::new("gone.epub"));
    assert_eq!(books[3].path, Path::new("Fiction/c.epub"));
    assert!(books.iter().all(|book| book.author.is_none()));
}

#[derive(Default)]
struct Opened(Vec<WindowKind>);

impl Global for Opened {}

const ACTIONS: LibraryActions = LibraryActions {
    open: |kind, _, cx| {
        cx.global_mut::<Opened>().0.push(kind);
        true
    },
    retry: |_, _| {},
    rescan: |_, _| {},
};

const MAIN: ui::Caption = ui::Caption {
    bar: ui::TitleBar::Main,
    maximizable: true,
    command: |_, _, _| {},
};

fn active(root: &Path) -> ActiveArchive {
    named_archive(root, "Alpha")
}

fn named_archive(root: &Path, name: &str) -> ActiveArchive {
    let folder = root.join(name);
    fs::create_dir_all(&folder).unwrap();
    let registry = ArchiveRegistry::open(root, Installation::Development).unwrap();
    ActiveArchive {
        id: registry.register(&folder).unwrap().id,
        name: name.to_owned(),
        path: folder.clone(),
        root: folder,
    }
}

fn library(
    cx: &mut TestAppContext,
    archive: Option<(ActiveArchive, Library)>,
) -> (WindowHandle<HostWindow>, VisualTestContext) {
    crate::tests::prepare(cx);
    cx.set_global(Opened::default());
    let window = cx.add_window(|window, cx| {
        HostWindow::new(
            WindowContent::Library {
                archive,
                freshness: Freshness::Current,
                actions: ACTIONS,
            },
            |_, _, _| false,
            MAIN,
            window,
            cx,
        )
    });
    let input = VisualTestContext::from_window(window.into(), cx);
    (window, input)
}

fn bounds(input: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    input.run_until_parked();
    input
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"))
}

/// The title bar's Library plane is exactly as wide as the sidebar under it,
/// whichever width the window gives the sidebar, and never moves the caption
/// targets (LAY-001, LAY-002).
#[gpui::test]
fn the_title_bar_plane_tracks_the_sidebar_width(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let archive = active(root.path());
    let (_, mut input) = library(cx, Some((archive, Library::Pending)));
    let mut widths = Vec::new();
    for width in [1280., 760.] {
        input.simulate_resize(size(px(width), px(720.)));
        let plane = bounds(&mut input, "library-title");
        let sidebar = bounds(&mut input, "library-sidebar");
        assert_eq!(plane.left(), sidebar.left());
        assert_eq!(plane.right(), sidebar.right());
        assert!(plane.bottom() <= sidebar.top());
        widths.push(sidebar.size.width);
    }
    assert_eq!(
        widths,
        [ui::layout::SIDEBAR_WIDTH, ui::layout::SIDEBAR_NARROW_WIDTH]
    );
}

/// At one viewport, the snapshot arriving and refreshing keeps the header
/// and its action in place, and a refresh of the same archive keeps the
/// list where the reader scrolled it, while another archive starts at its
/// top with its own books. Long titles stay inside the workspace (LAY-006,
/// LAY-015, LAY-016, STATE-008).
#[gpui::test]
fn snapshot_changes_keep_the_header_and_the_scroll_position(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let archive = active(root.path());
    for index in 0..30 {
        add(
            &archive.root,
            &format!("{index:02} {}.epub", "A very long file name ".repeat(6)),
            None,
        );
    }
    let (window, mut input) = library(cx, Some((archive.clone(), Library::Pending)));
    input.simulate_resize(size(px(900.), px(600.)));
    let header = bounds(&mut input, "library-header");
    let rescan = bounds(&mut input, "rescan-library");

    let show = |window: WindowHandle<HostWindow>,
                archive: &ActiveArchive,
                library: Library,
                freshness: Freshness,
                cx: &mut VisualTestContext| {
        window
            .update(cx, |view, _, cx| {
                view.set_archive(Some((archive.clone(), library)), freshness, cx)
            })
            .unwrap();
    };
    let present =
        |window: WindowHandle<HostWindow>, archive: &ActiveArchive, cx: &mut VisualTestContext| {
            let library = Library::Ready(reconcile(&archive.root));
            show(window, archive, library, Freshness::Current, cx);
        };
    present(window, &archive, &mut input);
    assert_eq!(bounds(&mut input, "library-header"), header);
    assert_eq!(bounds(&mut input, "rescan-library"), rescan);
    let workspace = bounds(&mut input, "library-workspace");
    let first = bounds(&mut input, "book-0");
    assert!(
        first.right() <= workspace.right(),
        "{first:?} in {workspace:?}"
    );

    // Scroll the list, then refresh the same archive.
    let list = bounds(&mut input, "library-list-region");
    input.simulate_click(list.center(), gpui::Modifiers::none());
    crate::tests::press(&mut input, "pagedown");
    let scrolled = bounds(&mut input, "book-10");
    assert!(
        scrolled.top() < first.top() + px(10. * ROW_HEIGHT),
        "the list scrolled"
    );
    present(window, &archive, &mut input);
    assert_eq!(bounds(&mut input, "book-10"), scrolled);
    assert_eq!(bounds(&mut input, "library-header"), header);
    assert_eq!(bounds(&mut input, "rescan-library"), rescan);

    // A failed refresh keeps the same snapshot where it was and reports the
    // failure in the header's reserved status line (STATE-037).
    let kept = Library::Ready(reconcile(&archive.root));
    for problem in [LibraryProblem::Folder, LibraryProblem::Data] {
        show(
            window,
            &archive,
            kept.clone(),
            Freshness::RefreshFailed(problem),
            &mut input,
        );
        assert_eq!(bounds(&mut input, "book-10"), scrolled);
        assert_eq!(bounds(&mut input, "library-header"), header);
        assert_eq!(bounds(&mut input, "rescan-library"), rescan);
    }

    // Another archive starts at the top of its own, shorter list.
    let other = named_archive(root.path(), "Beta");
    add(&other.root, "Only.epub", Some("original.epub"));
    present(window, &other, &mut input);
    assert_eq!(bounds(&mut input, "book-0"), first);
    input.run_until_parked();
    assert!(input.debug_bounds("book-1").is_none());
    assert_eq!(bounds(&mut input, "library-header"), header);
}

/// Tab reaches the sidebar's actions in reading order before the Library
/// content: Archive Manager, Library, About, then Settings.
#[gpui::test]
fn tab_reaches_the_sidebar_actions_in_reading_order(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let archive = active(root.path());
    let ready = Library::Ready(reconcile(&archive.root));
    let (_, mut input) = library(cx, Some((archive, ready)));
    input.run_until_parked();
    crate::tests::press(&mut input, "tab enter");
    crate::tests::press(&mut input, "tab tab tab enter");
    cx.read_global(|opened: &Opened, _| {
        assert_eq!(opened.0, [WindowKind::ArchiveManager, WindowKind::Settings]);
    });
}

/// The sidebar's actions open the windows they name, and without an
/// archive the Library offers Archive Manager rather than an empty list.
#[gpui::test]
fn sidebar_and_empty_actions_open_their_windows(cx: &mut TestAppContext) {
    let (_, mut input) = library(cx, None);
    input.simulate_resize(size(px(1024.), px(720.)));
    input.run_until_parked();
    for selector in [
        "open-archive-manager",
        "open-about",
        "open-settings",
        "choose-archive",
    ] {
        let target = input
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is drawn"));
        input.simulate_click(target.center(), gpui::Modifiers::none());
        input.run_until_parked();
    }
    cx.read_global(|opened: &Opened, _| {
        assert_eq!(
            opened.0,
            [
                WindowKind::ArchiveManager,
                WindowKind::About,
                WindowKind::Settings,
                WindowKind::ArchiveManager,
            ]
        );
    });
}

/// The presented Library view and the count of the books it shows.
fn shown(window: WindowHandle<HostWindow>, input: &mut VisualTestContext) -> Option<usize> {
    window
        .update(input, |host, _, cx| {
            host.library()
                .unwrap()
                .read(cx)
                .shown_books()
                .map(|books| books.result.books.len())
        })
        .unwrap()
}

fn titles_shown(window: WindowHandle<HostWindow>, input: &mut VisualTestContext) -> Vec<String> {
    window
        .update(input, |host, _, cx| {
            let books = host.library().unwrap().read(cx).shown_books().unwrap();
            books
                .result
                .books
                .iter()
                .map(|&at| books.index.books()[at].title.clone())
                .collect()
        })
        .unwrap()
}

fn search_text(window: WindowHandle<HostWindow>, input: &mut VisualTestContext) -> String {
    window
        .update(input, |host, _, cx| {
            host.library()
                .unwrap()
                .read(cx)
                .search
                .read(cx)
                .text()
                .to_owned()
        })
        .unwrap()
}

/// Searching narrows the Books list and its count together, a search
/// without matches says so instead of claiming an empty archive, and
/// clearing restores the whole collection. The header, search field and
/// actions stay where they are throughout (LIB-007, LIB-010, CMP-013,
/// DLIB-004, DLIB-009, STATE-033).
#[gpui::test]
fn search_narrows_the_books_and_their_count_together(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let archive = active(root.path());
    add(&archive.root, "Shelf/b.epub", Some("original.epub"));
    add(&archive.root, "c.epub", Some("other-publication.epub"));
    add(&archive.root, "Les Misérables.epub", None);
    let ready = Library::Ready(reconcile(&archive.root));
    let (window, mut input) = library(cx, Some((archive, ready)));
    input.simulate_resize(size(px(1100.), px(700.)));
    input.run_until_parked();
    assert_eq!(shown(window, &mut input), Some(3));
    // The count's width follows its text; its place does not move.
    let geometry = |input: &mut VisualTestContext| {
        (
            bounds(input, "library-header"),
            bounds(input, "library-search"),
            bounds(input, "rescan-library"),
            bounds(input, "library-count").origin,
        )
    };
    let settled = geometry(&mut input);

    let field = bounds(&mut input, "library-search");
    input.simulate_click(field.center(), gpui::Modifiers::none());
    for (typed, expected) in [
        ("miserables", vec!["Les Misérables"]),
        // A folder name matches as well; the query is now "miserables shelf".
        (" shelf", vec![]),
    ] {
        input.simulate_input(typed);
        input.run_until_parked();
        assert_eq!(titles_shown(window, &mut input), expected, "{typed:?}");
        assert_eq!(geometry(&mut input), settled);
    }
    // No matches is its own state with a way back, not an empty archive.
    assert!(input.debug_bounds("library-no-matches").is_some());
    assert!(input.debug_bounds("library-empty").is_none());
    assert_eq!(shown(window, &mut input), Some(0));

    let clear = bounds(&mut input, "clear-library-search");
    input.simulate_click(clear.center(), gpui::Modifiers::none());
    input.run_until_parked();
    assert_eq!(search_text(window, &mut input), "");
    assert_eq!(shown(window, &mut input), Some(3));
    assert!(input.debug_bounds("library-no-matches").is_none());
    assert_eq!(geometry(&mut input), settled);
    // Clearing leaves focus in the field, so typing starts the next query.
    input.simulate_input("orig");
    input.run_until_parked();
    assert_eq!(titles_shown(window, &mut input), ["Original"]);

    // Escape empties the field.
    crate::tests::press(&mut input, "escape");
    assert_eq!(search_text(window, &mut input), "");
    assert_eq!(shown(window, &mut input), Some(3));
}

/// A query that has not resolved keeps the previous result and its count
/// in place, and only the latest query publishes (STATE-027).
#[gpui::test]
fn a_held_query_keeps_the_last_result_until_the_latest_one_publishes(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let archive = active(root.path());
    add(&archive.root, "b.epub", Some("original.epub"));
    add(&archive.root, "c.epub", Some("other-publication.epub"));
    let ready = Library::Ready(reconcile(&archive.root));
    let (window, mut input) = library(cx, Some((archive, ready)));
    input.run_until_parked();
    let header = bounds(&mut input, "library-header");
    let before = window
        .update(&mut input, |host, window, cx| {
            let library = host.library().unwrap().clone();
            let search = library.read(cx).search.clone();
            let before = library.read(cx).shown_books().unwrap();
            // Two queries in a row, neither resolved yet.
            search.update(cx, |search, cx| search.set_text("orig", window, cx));
            library.update(cx, |library, cx| library.request_books(cx));
            search.update(cx, |search, cx| search.set_text("repl", window, cx));
            library.update(cx, |library, cx| library.request_books(cx));
            let held = library.read(cx).shown_books().unwrap();
            assert!(Arc::ptr_eq(&before, &held), "the last result stays");
            assert!(matches!(
                library.read(cx).books.readiness(),
                Readiness::Pending
            ));
            before.result.books.len()
        })
        .unwrap();
    assert_eq!(before, 2);
    input.run_until_parked();
    assert_eq!(titles_shown(window, &mut input), ["Replacement"]);
    assert_eq!(bounds(&mut input, "library-header"), header);
}

/// An empty archive is empty whatever the search, and the count appears
/// only with a result (LIB-005, LIB-010, STATE-020).
#[gpui::test]
fn an_empty_archive_is_not_a_search_without_matches(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let archive = active(root.path());
    let (window, mut input) = library(cx, Some((archive.clone(), Library::Pending)));
    input.run_until_parked();
    assert_eq!(shown(window, &mut input), None);
    let field = bounds(&mut input, "library-search");
    input.simulate_click(field.center(), gpui::Modifiers::none());
    input.simulate_input("anything");
    window
        .update(&mut input, |view, _, cx| {
            let ready = Library::Ready(reconcile(&archive.root));
            view.set_archive(Some((archive.clone(), ready)), Freshness::Current, cx)
        })
        .unwrap();
    input.run_until_parked();
    assert_eq!(shown(window, &mut input), Some(0));
    assert!(input.debug_bounds("library-empty").is_some());
    assert!(input.debug_bounds("library-no-matches").is_none());
}

/// Focus search moves keyboard focus to the search field with a visible
/// indicator, and typing then searches (CMD-005, A11Y-003).
#[gpui::test]
fn focus_search_moves_focus_to_the_search_field(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let archive = active(root.path());
    add(&archive.root, "b.epub", Some("original.epub"));
    let ready = Library::Ready(reconcile(&archive.root));
    let (window, mut input) = library(cx, Some((archive, ready)));
    cx.set_global(Shortcuts(ShortcutOverrides::default()));
    input.run_until_parked();
    crate::tests::press(&mut input, "ctrl-f");
    window
        .update(&mut input, |host, window, cx| {
            let library = host.library().unwrap().read(cx);
            let field = library.search.read(cx).focus_handle();
            assert!(field.is_focused(window));
            assert!(library.modality.indicates(field, window));
        })
        .unwrap();
    input.simulate_input("zzz");
    input.run_until_parked();
    assert_eq!(shown(window, &mut input), Some(0));
}

/// The search field's context menu offers the standard edit commands, each
/// only when it would act, from Shift+F10 as from the pointer (A11Y-006).
#[gpui::test]
fn the_search_field_context_menu_edits_the_query(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let archive = active(root.path());
    add(&archive.root, "b.epub", Some("original.epub"));
    add(&archive.root, "c.epub", Some("other-publication.epub"));
    let ready = Library::Ready(reconcile(&archive.root));
    let (window, mut input) = library(cx, Some((archive, ready)));
    input.run_until_parked();
    let field = bounds(&mut input, "library-search");
    input.simulate_click(field.center(), gpui::Modifiers::none());
    input.simulate_input("orig");
    input.run_until_parked();

    // Nothing is selected, so the menu opens on Paste; Select all follows.
    crate::tests::press(&mut input, "shift-f10 down enter");
    // With the query selected it opens on Cut.
    crate::tests::press(&mut input, "shift-f10 enter");
    assert_eq!(search_text(window, &mut input), "");
    assert_eq!(shown(window, &mut input), Some(2));
    assert_eq!(
        cx.read(|cx| cx.read_from_clipboard().and_then(|item| item.text())),
        Some("orig".to_owned())
    );
    // An empty field opens on Paste, which brings the query back.
    crate::tests::press(&mut input, "shift-f10 enter");
    assert_eq!(search_text(window, &mut input), "orig");
    assert_eq!(titles_shown(window, &mut input), ["Original"]);
    // Escape closes the menu alone; the query stays and typing continues.
    crate::tests::press(&mut input, "shift-f10 escape");
    input.simulate_input("inal");
    assert_eq!(search_text(window, &mut input), "original");
}

/// Before the new result publishes, a refresh of the same archive keeps the
/// last result in place, while another archive, or the same one at another
/// folder, shows nothing of the previous books: no rows, count or name
/// (ST-002, STATE-023, STATE-025, STATE-053).
#[gpui::test]
fn a_switch_retains_nothing_and_a_refresh_keeps_the_last_result(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let alpha = active(root.path());
    add(&alpha.root, "b.epub", Some("original.epub"));
    add(&alpha.root, "c.epub", Some("other-publication.epub"));
    let ready = Library::Ready(reconcile(&alpha.root));
    let (window, mut input) = library(cx, Some((alpha.clone(), ready)));
    let field = bounds(&mut input, "library-search");
    input.simulate_click(field.center(), gpui::Modifiers::none());
    input.simulate_input("orig");
    input.run_until_parked();
    assert_eq!(titles_shown(window, &mut input), ["Original"]);

    let present = |window: WindowHandle<HostWindow>,
                   archive: &ActiveArchive,
                   input: &mut VisualTestContext| {
        let ready = Library::Ready(reconcile(&archive.root));
        window
            .update(input, |host, _, cx| {
                host.set_archive(Some((archive.clone(), ready)), Freshness::Current, cx);
                let library = host.library().unwrap().read(cx);
                let shown = library.shown_books();
                let pending = match library
                    .presented
                    .as_ref()
                    .map(|presented| &presented.library)
                {
                    Some(Library::Ready(_)) => shown.is_none(),
                    _ => true,
                };
                (shown, pending)
            })
            .unwrap()
    };

    // A refresh of the same archive keeps the last result, not a loader.
    let before = window
        .update(&mut input, |host, _, cx| {
            host.library().unwrap().read(cx).shown_books()
        })
        .unwrap()
        .unwrap();
    let (held, pending) = present(window, &alpha, &mut input);
    assert!(Arc::ptr_eq(&before, &held.unwrap()));
    assert!(!pending);
    input.run_until_parked();
    let after = window
        .update(&mut input, |host, _, cx| {
            host.library().unwrap().read(cx).shown_books()
        })
        .unwrap()
        .unwrap();
    assert!(!Arc::ptr_eq(&before, &after));
    assert_eq!(titles_shown(window, &mut input), ["Original"]);

    // Another archive and the same archive at another folder start afresh.
    let beta = named_archive(root.path(), "Beta");
    add(&beta.root, "d.epub", Some("original.epub"));
    let moved = ActiveArchive {
        root: root.path().join("Moved"),
        path: root.path().join("Moved"),
        ..alpha.clone()
    };
    fs::create_dir_all(&moved.root).unwrap();
    add(&moved.root, "e.epub", Some("original.epub"));
    for (next, previous) in [(&beta, &alpha), (&moved, &beta), (&alpha, &moved)] {
        let (shown, pending) = present(window, next, &mut input);
        assert!(
            shown.is_none(),
            "nothing of {} under {}",
            previous.name,
            next.name
        );
        assert!(pending);
        input.run_until_parked();
        assert_eq!(titles_shown(window, &mut input), ["Original"]);
    }
}
