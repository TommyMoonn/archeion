use std::{fs, path::Path, sync::atomic::AtomicBool};

use domain::{
    archive_registry::ArchiveRegistry, book_catalog::BookCatalog, preferences::Installation,
};
use gpui::{Bounds, Global, TestAppContext, VisualTestContext, WindowHandle, px, size};

use super::*;
use crate::{HostWindow, WindowContent};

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

/// The list names each known book once, present or not, by title with the
/// file's name standing in for a missing one, and says which cannot be used
/// (LIB-001, LAY-016).
#[test]
fn the_books_list_orders_present_and_absent_books_by_title_with_their_state() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    add(root, "b.epub", Some("original.epub"));
    add(root, "gone.epub", Some("original.epub"));
    add(root, "Fiction/c.epub", Some("other-publication.epub"));
    add(root, "aardvark.epub", None);
    reconcile(root);
    fs::remove_file(root.join("gone.epub")).unwrap();
    let rows = book_rows(&reconcile(root));
    let seen: Vec<_> = rows
        .iter()
        .map(|row| (row.title.as_ref(), row.state))
        .collect();
    assert_eq!(
        seen,
        [
            ("aardvark", BookState::Unreadable),
            ("Original", BookState::Available),
            ("Original", BookState::Missing),
            ("Replacement", BookState::Available),
        ]
    );
    // Equal titles keep a stable order by file.
    assert_eq!(rows[1].file.as_ref(), "b.epub");
    assert_eq!(rows[2].file.as_ref(), "gone.epub");
    assert!(rows[3].file.ends_with("c.epub") && rows[3].file.starts_with("Fiction"));
    assert!(rows.iter().all(|row| row.author.is_none()));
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
