use std::{fs, path::Path, sync::atomic::AtomicBool};

use domain::{
    archive_registry::ArchiveRegistry,
    book_catalog::BookCatalog,
    book_query::BookFacts,
    preferences::{Installation, ReadingStatus, ShortcutOverrides},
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
        collection: BookCollection::Library,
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

/// The views chosen in the Library, in order.
#[derive(Default)]
struct Chosen(Vec<BookView>);

impl Global for Chosen {}

/// The Books sorts and filters chosen in the Library, in order.
#[derive(Default)]
struct QueryChoices {
    sorts: Vec<BookSort>,
    filters: Vec<BookFilters>,
}
impl Global for QueryChoices {}

#[derive(Default)]
struct Widths(Vec<u16>);
impl Global for Widths {}

#[derive(Default)]
struct DetailsChoices {
    pins: Vec<bool>,
    widths: Vec<u16>,
}
impl Global for DetailsChoices {}

fn grid() -> Presentation {
    Presentation {
        series_view: BookView::Grid,
        series_sort: SeriesSort::Title,
        series_card_size: CardSize::Medium,
        series_unsaved: false,
        folder_view: FolderView::List,
        folder_sort: FolderSort::Name,
        folder_card_size: CardSize::Medium,
        folder_unsaved: false,
        sidebar_width: None,
        width_unsaved: false,
        details_pinned: false,
        details_width: 336,
        details_unsaved: false,
        view: BookView::Grid,
        sort: BookSort::Title,
        filters: BookFilters {
            series: Vec::new(),
            subjects: Vec::new(),
            languages: Vec::new(),
            publishers: Vec::new(),
            statuses: Vec::new(),
            favorites_only: false,
            missing_metadata: false,
            missing_cover: false,
        },
        card_size: CardSize::Medium,
        show_continue_reading: true,
        unsaved: false,
    }
}

fn list() -> Presentation {
    Presentation {
        view: BookView::List,
        ..grid()
    }
}

#[derive(Default)]
struct Rescans(usize);
impl Global for Rescans {}

const ACTIONS: LibraryActions = LibraryActions {
    resize_sidebar: |width, cx| cx.global_mut::<Widths>().0.push(width),
    pin_details: |pinned, cx| cx.global_mut::<DetailsChoices>().pins.push(pinned),
    resize_details: |width, cx| cx.global_mut::<DetailsChoices>().widths.push(width),
    open: |kind, _, cx| {
        cx.global_mut::<Opened>().0.push(kind);
        true
    },
    retry: |_, _| {},
    rescan: |_, cx| cx.global_mut::<Rescans>().0 += 1,
    choose_view: |view, cx| cx.global_mut::<Chosen>().0.push(view),
    choose_sort: |sort, cx| cx.global_mut::<QueryChoices>().sorts.push(sort),
    choose_filters: |filters, cx| cx.global_mut::<QueryChoices>().filters.push(filters),
    choose_folder_view: |_, _| {},
    choose_folder_sort: |_, _| {},
    choose_series_view: |_, _| {},
    choose_series_sort: |_, _| {},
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
    presented_library(cx, archive, grid())
}

fn presented_library(
    cx: &mut TestAppContext,
    archive: Option<(ActiveArchive, Library)>,
    presentation: Presentation,
) -> (WindowHandle<HostWindow>, VisualTestContext) {
    crate::tests::prepare(cx);
    cx.set_global(Opened::default());
    cx.set_global(Chosen::default());
    cx.set_global(QueryChoices::default());
    cx.set_global(Rescans::default());
    cx.set_global(Widths::default());
    cx.set_global(DetailsChoices::default());
    let window = cx.add_window(|window, cx| {
        HostWindow::new(
            WindowContent::Library {
                archive,
                freshness: Freshness::Current,
                presentation: Box::new(presentation),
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

fn wait_for_face(input: &mut VisualTestContext, slot: Bounds<Pixels>, contracted: bool) {
    let start = std::time::Instant::now();
    loop {
        input.run_until_parked();
        let face = input.update(|window, _| {
            window
                .painted_quads()
                .into_iter()
                .map(|quad| quad.bounds.map(|v| px(v.0 / window.scale_factor())))
                .find(|bounds| {
                    (bounds.left() - slot.left()).abs() < px(4.)
                        && (bounds.top() - slot.top()).abs() < px(4.)
                        && (bounds.size.width - slot.size.width).abs() < px(6.)
                        && (bounds.size.height - slot.size.height).abs() < px(6.)
                })
        });
        if let Some(face) = face {
            assert_eq!(face.center(), slot.center(), "paint must stay centered");
            if (face.size.height < slot.size.height) == contracted {
                return;
            }
        }
        assert!(
            start.elapsed() < std::time::Duration::from_secs(1),
            "expected contracted={contracted} in {slot:?}, got {face:?}"
        );
        input.update(|window, cx| {
            window.simulate_next_frame(cx);
        });
    }
}

#[gpui::test]
fn press_feedback_preserves_targets_and_stops_when_motion_is_disabled(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let archive = active(root.path());
    add(&archive.root, "first.epub", Some("original.epub"));
    let ready = Library::Ready(reconcile(&archive.root));
    let (_, mut input) = library(cx, Some((archive, ready)));
    input.update(|window, cx| {
        window.activate_window();
        cx.global_mut::<ui::Theme>().animate = true;
        window.refresh();
    });
    let left = gpui::MouseButton::Left;
    let modifiers = gpui::Modifiers::none();
    for selector in ["nav-library", "toggle-sidebar"] {
        let target = bounds(&mut input, selector);
        input.simulate_mouse_down(target.center(), left, modifiers);
        assert_eq!(bounds(&mut input, selector), target);
        input.simulate_mouse_up(gpui::point(px(1.), px(1.)), left, modifiers);
    }
    for selector in ["library-view-grid", "library-view-list"] {
        let target = bounds(&mut input, selector);
        input.simulate_mouse_down(target.center(), left, modifiers);
        wait_for_face(&mut input, target, true);
        assert_eq!(bounds(&mut input, selector), target);
        input.simulate_mouse_up(target.center(), left, modifiers);
    }
    assert_eq!(
        cx.read_global(|chosen: &Chosen, _| chosen.0.clone()),
        [BookView::List]
    );
    let card = bounds(&mut input, "book-0");
    let title = bounds(&mut input, "book-title-0");
    let cover = bounds(&mut input, "book-cover-0");
    input.simulate_mouse_down(card.center(), left, modifiers);
    wait_for_face(&mut input, cover, true);
    assert_eq!(bounds(&mut input, "book-0"), card);
    assert_eq!(bounds(&mut input, "book-title-0"), title);
    input.simulate_mouse_up(gpui::point(px(1.), px(1.)), left, modifiers);
    wait_for_face(&mut input, cover, false);
    assert_eq!(bounds(&mut input, "book-title-0"), title);
    input.simulate_mouse_down(card.center(), left, modifiers);
    wait_for_face(&mut input, cover, true);
    input.update(|window, cx| {
        cx.global_mut::<ui::Theme>().animate = false;
        window.refresh();
    });
    assert_eq!(bounds(&mut input, "book-cover-0"), cover);
    wait_for_face(&mut input, cover, false);
    input.simulate_mouse_up(card.center(), left, modifiers);
    assert!(input.debug_bounds("book-details").is_some());
}

#[gpui::test]
fn sidebar_drag_previews_reverses_and_only_commits_the_release(cx: &mut TestAppContext) {
    use gpui::{Modifiers, MouseButton, point};
    let (_, mut input) = library(cx, None);
    input.simulate_resize(size(px(1280.), px(720.)));
    let m = Modifiers::none();
    let left = MouseButton::Left;
    let start = bounds(&mut input, "resize-sidebar").center();
    let at = |dx| start + point(px(dx), px(0.));
    input.simulate_mouse_down(start, left, m);
    for (dx, expected) in [(180., 360.), (-90., 200.), (40., 288.)] {
        input.simulate_mouse_move(at(dx), left, m);
        assert_eq!(
            bounds(&mut input, "library-sidebar").size.width,
            px(expected)
        );
        assert_eq!(bounds(&mut input, "library-title").size.width, px(expected));
    }
    crate::tests::press(&mut input, "escape");
    input.simulate_mouse_up(at(40.), left, m);
    assert_eq!(bounds(&mut input, "library-sidebar").size.width, px(248.));
    cx.read_global(|w: &Widths, _| assert!(w.0.is_empty()));
    input.simulate_mouse_down(start, left, m);
    input.simulate_mouse_move(at(70.), left, m);
    input.simulate_mouse_up(at(52.), left, m);
    assert_eq!(bounds(&mut input, "library-sidebar").size.width, px(300.));
    cx.read_global(|w: &Widths, _| assert_eq!(w.0, [300]));
}

/// Dragging the folder tree's edge scrollbar must scroll the tree rather
/// than resize its sidebar, even when the thumb is flush with the divider.
#[gpui::test]
fn folder_tree_scrollbar_drag_does_not_resize_sidebar(cx: &mut TestAppContext) {
    use gpui::{Modifiers, MouseButton, point};
    let root = tempfile::tempdir().unwrap();
    let archive = active(root.path());
    for i in 0..48 {
        fs::create_dir_all(archive.root.join(format!("Folder {i:02}"))).unwrap();
    }
    let ready = Library::Ready(reconcile(&archive.root));
    let (_, mut input) = library(cx, Some((archive, ready)));
    input.simulate_resize(size(px(1280.), px(720.)));
    input.run_until_parked();

    let sidebar = bounds(&mut input, "library-sidebar");
    let first = bounds(&mut input, "tree:Folder 00");
    let start = point(sidebar.right() - px(3.), first.center().y);
    let end = start + point(px(0.), px(100.));
    let m = Modifiers::none();
    let left = MouseButton::Left;
    input.simulate_mouse_down(start, left, m);
    input.simulate_mouse_move(end, left, m);
    input.simulate_mouse_up(end, left, m);
    input.run_until_parked();
    assert!(
        input
            .debug_bounds("tree:Folder 00")
            .is_none_or(|after| after.top() < first.top()),
        "Dragging the scrollbar did not move the folder tree"
    );
    assert_eq!(bounds(&mut input, "library-sidebar"), sidebar);
    cx.read_global(|w: &Widths, _| assert!(w.0.is_empty()));
}

#[gpui::test]
fn releasing_the_expanding_sidebar_without_dragging_resumes_from_the_handle(
    cx: &mut TestAppContext,
) {
    use gpui::{Modifiers, MouseButton};
    let (_, mut input) = presented_library(
        cx,
        None,
        Presentation {
            sidebar_width: Some(360),
            ..grid()
        },
    );
    input.simulate_resize(size(px(1280.), px(720.)));
    click(&mut input, "toggle-sidebar");
    input.update(|_, cx| cx.global_mut::<ui::Theme>().animate = true);
    click(&mut input, "toggle-sidebar");
    let start = std::time::Instant::now();
    while input.debug_bounds("resize-sidebar").is_none() {
        assert!(start.elapsed() < std::time::Duration::from_secs(2));
        input.update(|window, cx| window.simulate_next_frame(cx));
        input.run_until_parked();
    }
    let edge = bounds(&mut input, "resize-sidebar").center();
    input.simulate_mouse_down(edge, MouseButton::Left, Modifiers::none());
    let held = bounds(&mut input, "library-sidebar").size.width;
    assert!(held < px(360.));
    input.simulate_mouse_up(edge, MouseButton::Left, Modifiers::none());
    let released = bounds(&mut input, "library-sidebar").size.width;
    assert!(released >= held && released < px(360.));
    assert_eq!(bounds(&mut input, "library-title").size.width, released);
    cx.read_global(|w: &Widths, _| assert!(w.0.is_empty()));
}

#[gpui::test]
fn sidebar_keyboard_adjustment_collapse_focus_and_narrow_restore(cx: &mut TestAppContext) {
    let (_, mut input) = presented_library(
        cx,
        None,
        Presentation {
            sidebar_width: Some(312),
            ..grid()
        },
    );
    cx.set_global(Shortcuts(ShortcutOverrides::default()));
    input.simulate_resize(size(px(1280.), px(720.)));
    input.simulate_accessibility_activation();
    let caption = bounds(&mut input, "caption-minimize");
    let handle = bounds(&mut input, "resize-sidebar");
    input.simulate_click(handle.center(), gpui::Modifiers::none());
    for (key, width) in [
        ("left", 304.),
        ("shift-right", 328.),
        ("home", 200.),
        ("end", 360.),
    ] {
        crate::tests::press(&mut input, key);
        assert_eq!(bounds(&mut input, "library-title").size.width, px(width));
    }
    crate::tests::press(&mut input, "ctrl-b");
    assert_eq!(bounds(&mut input, "library-sidebar").size.width, px(56.));
    assert_eq!(bounds(&mut input, "caption-minimize"), caption);
    assert!(input.debug_bounds("resize-sidebar").is_none());
    let tree = input.update(|window, _| window.debug_a11y_tree_json().unwrap());
    for label in [
        "Expand sidebar",
        "Library",
        "Favorites",
        "Settings",
        "About Archeion",
    ] {
        assert!(tree.contains(label), "{label}");
    }
    // The retired splitter transferred focus to the surviving toggle.
    crate::tests::press(&mut input, "enter");
    assert_eq!(bounds(&mut input, "library-title").size.width, px(360.));
    input.simulate_resize(size(px(760.), px(720.)));
    assert_eq!(bounds(&mut input, "library-title").size.width, px(220.));
    input.simulate_resize(size(px(1280.), px(720.)));
    assert_eq!(bounds(&mut input, "library-title").size.width, px(360.));
    cx.read_global(|w: &Widths, _| assert_eq!(w.0, [304, 328, 200, 360]));
}

#[gpui::test]
fn enlarged_sidebar_icons_stay_inside_their_rows_and_align_with_the_rail(cx: &mut TestAppContext) {
    let (_, mut input) = library(cx, None);
    input.update(|window, _| window.set_rem_size(px(24.)));
    input.simulate_resize(size(px(1280.), px(800.)));
    let expanded = bounds(&mut input, "nav-library-icon");
    let toggle = bounds(&mut input, "toggle-sidebar");
    input.simulate_click(toggle.center(), gpui::Modifiers::none());
    let rail = bounds(&mut input, "library-sidebar");
    let row = bounds(&mut input, "nav-library");
    let icon = bounds(&mut input, "nav-library-icon");
    assert_eq!(icon.center().x, expanded.center().x);
    assert!(icon.left() >= row.left() && icon.right() <= row.right());
    for selector in [
        "toggle-sidebar",
        "open-archive-manager",
        "open-about",
        "open-settings",
    ] {
        let target = bounds(&mut input, selector);
        assert!(target.left() >= rail.left() && target.right() <= rail.right());
        assert!(
            (target.center().x - icon.center().x).abs() <= px(1.),
            "{selector}"
        );
    }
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
    for width in [760., 1280., 1600.] {
        input.simulate_resize(size(px(width), px(720.)));
        let plane = bounds(&mut input, "library-title");
        let sidebar = bounds(&mut input, "library-sidebar");
        let footer = bounds(&mut input, "library-sidebar-footer");
        let navigation = bounds(&mut input, "nav-library");
        let archive = bounds(&mut input, "open-archive-manager");
        let about = bounds(&mut input, "open-about");
        let settings = bounds(&mut input, "open-settings");
        let drag = bounds(&mut input, "title-bar-drag");
        assert_eq!(plane.left(), sidebar.left());
        assert_eq!(plane.right(), sidebar.right());
        assert_eq!(plane.bottom(), sidebar.top());
        assert_eq!(plane.right(), drag.left());
        let minimize = bounds(&mut input, "caption-minimize");
        let close = bounds(&mut input, "caption-close");
        assert_eq!(drag.right(), minimize.left());
        assert_eq!(close.right(), px(width));
        widths.push(sidebar.size.width);
        assert!(navigation.bottom() <= footer.top());
        assert!(archive.left() >= footer.left() && archive.right() <= about.left());
        assert!(about.right() <= settings.left() && settings.right() <= sidebar.right());
        assert!(footer.bottom() <= sidebar.bottom());
    }
    assert_eq!(
        widths,
        [
            ui::layout::SIDEBAR_NARROW_WIDTH,
            ui::layout::SIDEBAR_WIDTH,
            ui::layout::SIDEBAR_WIDTH
        ]
    );
}

/// The destination header and books move together in one scroll region,
/// while the sidebar and title bar stay fixed. Same-archive refresh keeps
/// the page position; a different archive starts at its top (DLIB-004,
/// LAY-006, LAY-012, LAY-015, STATE-008).
#[gpui::test]
fn snapshot_changes_keep_the_page_scroll_position(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let archive = active(root.path());
    for index in 0..30 {
        add(
            &archive.root,
            &format!("{index:02} {}.epub", "A very long file name ".repeat(6)),
            None,
        );
    }
    let (window, mut input) =
        presented_library(cx, Some((archive.clone(), Library::Pending)), list());
    input.simulate_resize(size(px(900.), px(600.)));
    let header = bounds(&mut input, "library-header");
    let rescan = bounds(&mut input, "rescan-library");

    let show = |window: WindowHandle<HostWindow>,
                archive: &ActiveArchive,
                library: Library,
                freshness: Freshness,
                cx: &mut VisualTestContext| {
        window
            .update(cx, |view, window, cx| {
                view.set_archive(Some((archive.clone(), library)), freshness, window, cx)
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

    // Scroll the list, then identify a book actually visible in the viewport.
    // A particular row is not guaranteed to be drawn after Page Down: the
    // viewport, row height and virtualization overscan determine that.
    let list = bounds(&mut input, "library-page-region");
    let view = library_view(window, &mut input);
    let offset =
        |input: &mut VisualTestContext| input.update(|_, cx| view.read(cx).page_scroll.offset());
    let before = offset(&mut input);
    let sidebar = bounds(&mut input, "library-sidebar");
    let title_bar = bounds(&mut input, "library-title");
    // A precise wheel event over the header must move the entire page,
    // not just the book grid or list. Keep both in view for comparison.
    input.simulate_mouse_move(header.center(), None, gpui::Modifiers::none());
    input.simulate_event(gpui::ScrollEvent {
        position: header.center(),
        delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(-32.))),
        ..Default::default()
    });
    input.run_until_parked();
    let moved = offset(&mut input) - before;
    assert!(moved > px(0.));
    let shifted_header = bounds(&mut input, "library-header");
    let shifted_book = bounds(&mut input, "book-0");
    assert!((header.top() - shifted_header.top() - moved).abs() <= px(1.));
    assert!((first.top() - shifted_book.top() - moved).abs() <= px(1.));
    assert_eq!(bounds(&mut input, "library-sidebar"), sidebar);
    assert_eq!(bounds(&mut input, "library-title"), title_bar);
    focus_first_book(window, &mut input);
    crate::tests::press(&mut input, "pagedown");
    input.run_until_parked();
    let position = offset(&mut input);
    assert!(position > before, "Page Down must move the viewport");
    let (selector, scrolled) = drawn(&mut input, 30)
        .into_iter()
        .find_map(|at| {
            let selector: &'static str = format!("book-{at}").leak();
            let row = input.debug_bounds(selector)?;
            (row.top() >= list.top() && row.bottom() <= list.bottom()).then_some((selector, row))
        })
        .expect("a scrolled list must contain visible books");
    present(window, &archive, &mut input);
    assert_eq!(bounds(&mut input, selector), scrolled);
    assert_eq!(offset(&mut input), position);
    // The header remains offscreen rather than reappearing.
    assert!(
        input
            .debug_bounds("library-header")
            .is_none_or(|header| header.bottom() <= list.top())
    );
    assert_eq!(bounds(&mut input, "library-sidebar"), sidebar);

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
        assert_eq!(bounds(&mut input, selector), scrolled);
        assert_eq!(offset(&mut input), position);
        assert!(
            input
                .debug_bounds("library-header")
                .is_none_or(|header| header.bottom() <= list.top())
        );
        assert_eq!(bounds(&mut input, "library-sidebar"), sidebar);
    }

    // Another archive starts at the top of its own, shorter list.
    let other = named_archive(root.path(), "Beta");
    add(&other.root, "Only.epub", Some("original.epub"));
    present(window, &other, &mut input);
    assert_eq!(bounds(&mut input, "book-0"), first);
    assert_eq!(offset(&mut input), px(0.));
    input.run_until_parked();
    assert!(input.debug_bounds("book-1").is_none());
    assert_eq!(bounds(&mut input, "library-header"), header);
}

/// Tab reaches the sidebar's actions in reading order before the Library
/// content: Library, Favorites, Archive Manager, About, then Settings.
#[gpui::test]
fn tab_reaches_the_sidebar_actions_in_reading_order(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let archive = active(root.path());
    let ready = Library::Ready(reconcile(&archive.root));
    let (_, mut input) = library(cx, Some((archive, ready)));
    input.run_until_parked();
    crate::tests::press(&mut input, "tab enter");
    assert_eq!(
        bounds(&mut input, "library-sidebar").size.width,
        ui::layout::SIDEBAR_COLLAPSED_WIDTH.to_pixels(px(16.))
    );
    crate::tests::press(&mut input, "tab enter");
    assert!(input.debug_bounds("library-no-favorites").is_none());
    crate::tests::press(&mut input, "tab enter");
    assert!(input.debug_bounds("series-empty").is_some());
    crate::tests::press(&mut input, "tab enter");
    assert!(input.debug_bounds("library-no-favorites").is_some());
    crate::tests::press(&mut input, "tab enter");
    assert!(input.debug_bounds("folders-empty").is_some());
    for _ in 0..3 {
        crate::tests::press(&mut input, "tab enter");
    }
    cx.read_global(|opened: &Opened, _| {
        assert_eq!(
            opened.0,
            [
                WindowKind::ArchiveManager,
                WindowKind::About,
                WindowKind::Settings
            ]
        );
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

/// The count announced by the rendered header, not a count calculated
/// from its backing query. This tests the same semantic label a reader uses.
fn assert_count(input: &mut VisualTestContext, expected: &str) {
    input.run_until_parked();
    let tree = input.update(|window, _| window.debug_a11y_tree_json().unwrap());
    assert!(
        tree.contains(&format!("\"label\": \"{expected}\"")),
        "Missing count: {expected}"
    );
}

/// Both destinations use the same accepted catalog and durable favorite facts.
/// Missing favorites stay visible; search and refresh cannot cross destinations.
#[gpui::test]
fn favorites_use_saved_records_and_keep_their_scope_on_refresh(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let archive = active(root.path());
    add(&archive.root, "b.epub", Some("original.epub"));
    add(&archive.root, "c.epub", Some("other-publication.epub"));
    let initial = reconcile(&archive.root);
    let id = initial
        .scan
        .books
        .iter()
        .zip(&initial.present)
        .find(|(book, _)| book.path == Path::new("b.epub"))
        .unwrap()
        .1
        .id
        .clone();
    let records = ReadingRecords::open(&archive.root).unwrap();
    records.set_favorite(id.as_str(), true).unwrap();
    let (window, mut input) = library(cx, Some((archive.clone(), Library::Ready(initial))));
    input.simulate_resize(size(px(1024.), px(720.)));
    let search = bounds(&mut input, "library-search");
    let rescan = bounds(&mut input, "rescan-library");
    let click = |input: &mut VisualTestContext, selector| {
        let target = bounds(input, selector);
        input.simulate_click(target.center(), gpui::Modifiers::none());
        input.run_until_parked();
    };
    input.simulate_accessibility_activation();
    assert_count(&mut input, "2 books shown");
    click(&mut input, "nav-favorites");
    assert_eq!(titles_shown(window, &mut input), ["Original"]);
    assert_count(&mut input, "1 book shown");
    assert_eq!(bounds(&mut input, "library-search"), search);
    assert_eq!(bounds(&mut input, "rescan-library"), rescan);

    click(&mut input, "library-search");
    input.simulate_input("replacement");
    input.run_until_parked();
    assert_count(&mut input, "0 books shown");
    assert!(input.debug_bounds("library-no-matches").is_some());
    click(&mut input, "nav-library");
    assert_eq!(titles_shown(window, &mut input), ["Replacement"]);
    click(&mut input, "nav-favorites");
    click(&mut input, "clear-library-search");
    assert_eq!(titles_shown(window, &mut input), ["Original"]);

    fs::remove_file(archive.root.join("b.epub")).unwrap();
    let next = reconcile(&archive.root);
    window
        .update(&mut input, |host, window, cx| {
            host.set_archive(
                Some((archive.clone(), Library::Ready(next))),
                Freshness::Current,
                window,
                cx,
            );
            let library = host.library().unwrap().read(cx);
            assert_eq!(library.shown_books().unwrap().result.books.len(), 1);
        })
        .unwrap();
    input.run_until_parked();
    window
        .update(&mut input, |host, _, cx| {
            let books = host.library().unwrap().read(cx).shown_books().unwrap();
            let book = &books.index.books()[books.result.books[0]];
            assert_eq!(book.id, id);
            assert_eq!(book.presence, Presence::Missing);
        })
        .unwrap();

    assert_count(&mut input, "1 book shown");
    records.set_favorite(id.as_str(), false).unwrap();
    let next = reconcile(&archive.root);
    window
        .update(&mut input, |host, window, cx| {
            host.set_archive(
                Some((archive.clone(), Library::Ready(next))),
                Freshness::Current,
                window,
                cx,
            );
        })
        .unwrap();
    input.run_until_parked();
    assert_count(&mut input, "0 books shown");
    assert!(input.debug_bounds("library-no-favorites").is_some());
    assert!(input.debug_bounds("library-empty").is_none());
    assert!(input.debug_bounds("library-no-matches").is_none());
}

/// A failed record read is not an empty Favorites collection. The ordinary
/// catalog is still usable and restoring the record permits a real refresh.
#[gpui::test]
fn unreadable_favorite_records_do_not_publish_a_false_empty_collection(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let archive = active(root.path());
    add(&archive.root, "b.epub", Some("original.epub"));
    let initial = reconcile(&archive.root);
    let records = ReadingRecords::open(&archive.root).unwrap();
    records
        .set_favorite(initial.present[0].id.as_str(), true)
        .unwrap();
    let path = fs::read_dir(archive.root.join(".archeion-native/records"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| {
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("reading-")
        })
        .unwrap();
    let saved = fs::read(&path).unwrap();

    let (window, mut input) = presented_library(
        cx,
        Some((archive.clone(), Library::Ready(initial))),
        Presentation {
            show_continue_reading: false,
            ..grid()
        },
    );
    input.run_until_parked();
    assert_eq!(titles_shown(window, &mut input), ["Original"]);
    // A newly requested Favorites collection must report a failed record read.
    fs::write(&path, b"invalid record").unwrap();
    let favorites = bounds(&mut input, "nav-favorites");
    input.simulate_click(favorites.center(), gpui::Modifiers::none());
    input.run_until_parked();
    assert_eq!(shown(window, &mut input), None);
    assert!(input.debug_bounds("favorites-failure").is_some());
    assert!(input.debug_bounds("library-no-favorites").is_none());

    fs::write(path, saved).unwrap();
    let next = reconcile(&archive.root);
    window
        .update(&mut input, |host, window, cx| {
            host.set_archive(
                Some((archive.clone(), Library::Ready(next))),
                Freshness::Current,
                window,
                cx,
            );
        })
        .unwrap();
    input.run_until_parked();
    assert_eq!(titles_shown(window, &mut input), ["Original"]);
    assert!(input.debug_bounds("favorites-failure").is_none());
}

/// A partial scan is not proof that an archive or its Favorites is empty.
#[gpui::test]
fn an_incomplete_scan_does_not_claim_empty_collections(cx: &mut TestAppContext) {
    use domain::archive_scan::{IssueKind, ScanIssue};

    let root = tempfile::tempdir().unwrap();
    let archive = active(root.path());
    let mut snapshot = reconcile(&archive.root);
    // Supply a controlled listing failure at the accepted-snapshot boundary.
    Arc::get_mut(&mut snapshot)
        .unwrap()
        .scan
        .issues
        .push(ScanIssue {
            path: "unavailable".into(),
            kind: IssueKind::Unreadable(io::ErrorKind::PermissionDenied),
        });
    let (_, mut input) = library(cx, Some((archive, Library::Ready(snapshot))));
    input.simulate_accessibility_activation();
    let assert_incomplete = |input: &mut VisualTestContext| {
        input.run_until_parked();
        let tree = input.update(|window, _| window.debug_a11y_tree_json().unwrap());
        assert!(tree.contains("Some folders or files could not be read"));
        assert!(!tree.contains("0 books shown"));
        assert!(input.debug_bounds("library-empty").is_none());
        assert!(input.debug_bounds("library-no-favorites").is_none());
    };
    assert_incomplete(&mut input);
    let favorites = bounds(&mut input, "nav-favorites");
    input.simulate_click(favorites.center(), gpui::Modifiers::none());
    assert_incomplete(&mut input);
}

/// Navigation while Favorites is unresolved must not publish a result from
/// the departed archive, and returning to an interrupted destination must
/// actually start its requested work.
#[gpui::test]
fn leaving_pending_favorites_restarts_only_the_current_archive(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let alpha = active(root.path());
    add(&alpha.root, "b.epub", Some("original.epub"));
    let first = reconcile(&alpha.root);
    ReadingRecords::open(&alpha.root)
        .unwrap()
        .set_favorite(first.present[0].id.as_str(), true)
        .unwrap();
    let beta = named_archive(root.path(), "Beta");
    add(&beta.root, "c.epub", Some("other-publication.epub"));
    let next = reconcile(&beta.root);
    ReadingRecords::open(&beta.root)
        .unwrap()
        .set_favorite(next.present[0].id.as_str(), true)
        .unwrap();
    let (window, mut input) = library(cx, Some((alpha.clone(), Library::Ready(first))));
    input.run_until_parked();
    // Issue both destination requests in a single update, before the
    // executor can publish the first. Do not rely on timing or sleeps.
    window
        .update(&mut input, |host, _, cx| {
            let library = host.library().unwrap().clone();
            library.update(cx, |view, cx| {
                view.navigate(Collection::Favorites, cx);
                assert!(view.shown_books().is_none());
                view.navigate(Collection::Library, cx);
                view.navigate(Collection::Favorites, cx);
            });
        })
        .unwrap();
    input.run_until_parked();
    assert_eq!(titles_shown(window, &mut input), ["Original"]);

    // Start another Favorites request and replace its archive before
    // either request publishes. No earlier accepted value crosses the switch.
    let refreshed = reconcile(&alpha.root);
    window
        .update(&mut input, |host, window, cx| {
            host.set_archive(
                Some((alpha, Library::Ready(refreshed))),
                Freshness::Current,
                window,
                cx,
            );
            assert!(host.library().unwrap().read(cx).shown_books().is_some());
            host.set_archive(
                Some((beta, Library::Ready(next))),
                Freshness::Current,
                window,
                cx,
            );
            assert!(host.library().unwrap().read(cx).shown_books().is_none());
        })
        .unwrap();
    input.run_until_parked();
    assert_eq!(titles_shown(window, &mut input), ["Replacement"]);
    input.simulate_accessibility_activation();
    assert_count(&mut input, "1 book shown");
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
    input.simulate_accessibility_activation();
    window
        .update(&mut input, |host, window, cx| {
            let library = host.library().unwrap().clone();
            let search = library.read(cx).search.clone();
            // Both requests are issued before the executor can publish.
            search.update(cx, |search, cx| search.set_text("orig", window, cx));
            library.update(cx, |library, cx| library.request_books(cx));
            search.update(cx, |search, cx| search.set_text("repl", window, cx));
            library.update(cx, |library, cx| library.request_books(cx));
        })
        .unwrap();
    assert_eq!(
        titles_shown(window, &mut input),
        ["Original", "Replacement"]
    );
    // Draw the pending frame without advancing the executor to completion.
    let tree = input.update(|window, cx| {
        window.draw(cx).clear(cx);
        window.debug_a11y_tree_json().unwrap()
    });
    assert!(tree.contains("2 books shown from previous search"));
    input.run_until_parked();
    assert_eq!(titles_shown(window, &mut input), ["Replacement"]);
    assert_count(&mut input, "1 book shown");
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
        .update(&mut input, |view, window, cx| {
            let ready = Library::Ready(reconcile(&archive.root));
            view.set_archive(
                Some((archive.clone(), ready)),
                Freshness::Current,
                window,
                cx,
            )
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
            .update(input, |host, window, cx| {
                host.set_archive(
                    Some((archive.clone(), ready)),
                    Freshness::Current,
                    window,
                    cx,
                );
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
    // Each starts with its own empty search, so Alpha at its first folder,
    // whose origin did not survive the move, lists both of its books.
    for (next, previous, titles) in [
        (&beta, &alpha, &["Original"][..]),
        (&moved, &beta, &["Original"]),
        (&alpha, &moved, &["Original", "Replacement"]),
    ] {
        let (shown, pending) = present(window, next, &mut input);
        assert!(
            shown.is_none(),
            "nothing of {} under {}",
            previous.name,
            next.name
        );
        assert!(pending);
        input.run_until_parked();
        assert_eq!(search_text(window, &mut input), "");
        assert_eq!(titles_shown(window, &mut input), titles);
    }
}

/// Presents an archive of `count` unreadable books with long file names.
fn many_books(
    cx: &mut TestAppContext,
    count: usize,
    presentation: Presentation,
) -> (
    tempfile::TempDir,
    WindowHandle<HostWindow>,
    VisualTestContext,
) {
    let root = tempfile::tempdir().unwrap();
    let archive = active(root.path());
    for index in 0..count {
        add(
            &archive.root,
            &format!("{index:04} {}.epub", "Long title ".repeat(index % 4 * 3)),
            None,
        );
    }
    let ready = Library::Ready(reconcile(&archive.root));
    let (window, input) = presented_library(cx, Some((archive, ready)), presentation);
    input.simulate_resize(size(px(1280.), px(800.)));
    input.run_until_parked();
    (root, window, input)
}

fn drawn(input: &mut VisualTestContext, count: usize) -> Vec<usize> {
    input.run_until_parked();
    (0..count)
        .filter(|at| {
            let selector: &'static str = format!("book-{at}").leak();
            input.debug_bounds(selector).is_some()
        })
        .collect()
}

fn library_view(
    window: WindowHandle<HostWindow>,
    input: &mut VisualTestContext,
) -> Entity<LibraryView> {
    window
        .update(input, |host, _, _| host.library().unwrap().clone())
        .unwrap()
}

/// Establish keyboard focus without activating Book Details. Scroll tests
/// are concerned with traversal, not the action attached to the book.
fn focus_first_book(window: WindowHandle<HostWindow>, input: &mut VisualTestContext) {
    input.run_until_parked();
    let view = library_view(window, input);
    input.update(|window, cx| {
        let library = view.read(cx);
        let books = library.shown_books().unwrap();
        let book = &books.index.books()[books.result.books[0]];
        let focus = library.items.get(&book.id).unwrap().focus.clone();
        window.focus(&focus, cx);
    });
}

/// Ordinary wheel scrolling stays continuous with decorative animations off
/// (INT-018, INT-024). Drive the real wheel handler and display-frame callback
/// using the test clock, rather than testing an easing implementation.
#[gpui::test]
fn wheel_scroll_glides_with_decorative_animations_disabled(cx: &mut TestAppContext) {
    let (_root, window, mut input) = many_books(cx, 60, list());
    let region = bounds(&mut input, "library-page-region");
    let view = library_view(window, &mut input);
    input.update(|_, cx| cx.set_reduce_motion(false));
    let offset =
        |input: &mut VisualTestContext| input.update(|_, cx| view.read(cx).page_scroll.offset());
    let start = offset(&mut input);
    input.simulate_mouse_move(region.center(), None, gpui::Modifiers::none());
    input.simulate_event(gpui::ScrollEvent {
        position: region.center(),
        delta: gpui::ScrollDelta::Lines(gpui::point(0., -3.)),
        ..Default::default()
    });
    let target = input.update(|_, cx| view.read(cx).page_scroll.destination());
    assert!(target > start, "the wheel must move the collection");
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    input.update(|window, cx| window.simulate_next_frame(cx));
    input.run_until_parked();
    let intermediate = offset(&mut input);
    assert!(
        intermediate > start && intermediate < target,
        "wheel motion must pass through intermediate positions, not jump to its destination"
    );
    // A bounded simulated clock is a guard against motion that never settles,
    // not an assertion about a particular easing curve or frame count.
    for _ in 0..120 {
        if offset(&mut input) == target {
            break;
        }
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        input.update(|window, cx| window.simulate_next_frame(cx));
        input.run_until_parked();
    }
    assert_eq!(offset(&mut input), target);
}

/// A large collection draws only the books in and near the view, in Grid
/// and List, while its count names every book. Moving to the end and back
/// draws the books there, and the items kept for focus and measurement
/// stay bounded (DLIB-008, LIB-005, QLT-013, FE-008).
#[gpui::test]
fn a_large_collection_draws_only_the_books_near_the_view(cx: &mut TestAppContext) {
    let count = 400;
    for presentation in [grid(), list()] {
        let (_root, window, mut input) = many_books(cx, count, presentation.clone());
        assert_eq!(shown(window, &mut input), Some(count));
        let label = window
            .update(&mut input, |host, _, cx| {
                host.library()
                    .unwrap()
                    .read(cx)
                    .shown_books()
                    .map(|books| counted(books.result.books.len()))
            })
            .unwrap();
        assert_eq!(label.as_deref(), Some("400 books"));
        let first = drawn(&mut input, count);
        assert_eq!(first.first(), Some(&0));
        assert!(first.len() < 80, "{} drawn", first.len());

        let header = bounds(&mut input, "library-header");
        let viewport = bounds(&mut input, "library-page-region");
        focus_first_book(window, &mut input);
        crate::tests::press(&mut input, "end");
        assert!(
            input
                .debug_bounds("library-header")
                .is_none_or(|header| header.bottom() <= viewport.top())
        );
        let end = drawn(&mut input, count);
        assert_eq!(end.last(), Some(&(count - 1)), "{presentation:?}");
        // The focused first book stays drawn where it is, alone.
        assert!(!end.contains(&1) && end.len() < 80);
        crate::tests::press(&mut input, "home");
        assert_eq!(bounds(&mut input, "library-header"), header);
        assert_eq!(drawn(&mut input, count).first(), Some(&0));
        let view = library_view(window, &mut input);
        let kept = input.update(|_, cx| view.read(cx).items.len());
        assert!(kept < 80, "{kept} items kept");
    }
}

/// Changing between Grid and List, or the card size, keeps the first book
/// in view, and the choice goes to the host to save (LIB-006,
/// LAY-015).
#[gpui::test]
fn a_new_presentation_keeps_the_first_book_in_view(cx: &mut TestAppContext) {
    let count = 400;
    let (_root, window, mut input) = many_books(cx, count, grid());
    focus_first_book(window, &mut input);
    crate::tests::press(&mut input, "pagedown pagedown pagedown");
    let view = library_view(window, &mut input);
    let anchored = |input: &mut VisualTestContext| {
        input.update(|_, cx| {
            let view = view.read(cx);
            let books = view.shown_books().unwrap();
            let first = view.anchor.as_ref().unwrap().first.clone().unwrap();
            books
                .result
                .books
                .iter()
                .position(|&at| books.index.books()[at].id == first)
                .unwrap()
        })
    };
    let first = anchored(&mut input);
    assert!(first > 0);
    let region = bounds(&mut input, "library-page-region");
    // Layout and scrolling can land on different fractional pixels.
    // Allow one physical pixel at the clip edge, not a partially hidden row.
    let device_pixel = input.update(|window, _| px(1. / window.scale_factor()));
    for presentation in [
        Presentation {
            sidebar_width: Some(360),
            ..grid()
        },
        Presentation {
            sidebar_width: Some(200),
            ..grid()
        },
        list(),
        Presentation {
            card_size: CardSize::Small,
            ..grid()
        },
        Presentation {
            card_size: CardSize::Large,
            ..grid()
        },
    ] {
        window
            .update(&mut input, |host, _, cx| {
                host.set_presentation(presentation.clone(), cx)
            })
            .unwrap();
        input.run_until_parked();
        let selector: &'static str = format!("book-{first}").leak();
        let kept = bounds(&mut input, selector);
        assert!(
            kept.top() >= region.top() - device_pixel
                && kept.top() < region.top() + px(40.)
                && kept.bottom() <= region.bottom() + device_pixel,
            "{presentation:?}: {kept:?} in {region:?}"
        );
    }

    // Selection entered from a visible card must not scroll the header
    // back into view. Esc restores ordinary navigation at the same book.
    let selector: &'static str = format!("book-{first}").leak();
    let before = bounds(&mut input, selector);
    input.simulate_click(
        before.center(),
        gpui::Modifiers {
            control: true,
            ..Default::default()
        },
    );
    input.run_until_parked();
    assert!(input.update(|_, cx| view.read(cx).selected.mode));
    assert!((bounds(&mut input, selector).top() - before.top()).abs() <= device_pixel);
    crate::tests::press(&mut input, "escape");
    assert!(!input.update(|_, cx| view.read(cx).selected.mode));
    assert!((bounds(&mut input, selector).top() - before.top()).abs() <= device_pixel);

    // The view control is part of the scrolling page. Return to its top
    // before activating the control that asks the host to save the choice.
    crate::tests::press(&mut input, "home");
    let control = bounds(&mut input, "library-view");
    let list = gpui::point(control.right() - px(12.), control.center().y);
    input.simulate_click(list, gpui::Modifiers::none());
    input.run_until_parked();
    assert_eq!(
        input.update(|_, cx| cx.global::<Chosen>().0.clone()),
        [BookView::List]
    );
}

/// At every card size and in List, books with long or short titles keep one
/// item geometry, and selecting a book moves no item (DLIB-007, DLIB-012,
/// DSN-004).
#[gpui::test]
fn items_keep_one_geometry_whatever_their_content_or_selection(cx: &mut TestAppContext) {
    let (_root, window, mut input) = many_books(cx, 12, grid());
    let view = library_view(window, &mut input);
    for presentation in [
        grid(),
        Presentation {
            card_size: CardSize::Small,
            ..grid()
        },
        Presentation {
            card_size: CardSize::Large,
            ..grid()
        },
        list(),
    ] {
        window
            .update(&mut input, |host, _, cx| {
                host.set_presentation(presentation.clone(), cx)
            })
            .unwrap();
        let items = |input: &mut VisualTestContext| {
            drawn(input, 12)
                .into_iter()
                .map(|at| bounds(input, format!("book-{at}").leak()))
                .collect::<Vec<_>>()
        };
        let before = items(&mut input);
        assert!(before.len() >= 3);
        assert!(
            before
                .iter()
                .all(|item| item.size.height == before[0].size.height)
        );
        assert!(
            before
                .iter()
                .all(|item| item.size.width == before[0].size.width)
        );
        input.simulate_mouse_move(before[0].center(), None, gpui::Modifiers::none());
        input.run_until_parked();
        assert_eq!(items(&mut input), before, "hover: {presentation:?}");
        let first_id = input.update(|_, cx| {
            let books = view.read(cx).shown_books().unwrap();
            books.index.books()[books.result.books[0]].id.clone()
        });
        input.update(|_, cx| {
            view.update(cx, |view, cx| {
                let books = view.shown_books().unwrap();
                view.selected.toggle(first_id.clone(), false, &books);
                cx.notify();
            })
        });
        assert_eq!(items(&mut input), before, "{presentation:?}");
        input.update(|_, cx| {
            view.update(cx, |view, cx| {
                view.selected = selection::Selection::default();
                cx.notify();
            })
        });
    }
}

/// The same archive found at another folder is another collection: it
/// starts at its top (G.14 F8).
#[gpui::test]
fn the_same_archive_at_another_folder_starts_at_its_top(cx: &mut TestAppContext) {
    let (root, window, mut input) = many_books(cx, 60, list());
    let book = bounds(&mut input, "book-0");
    focus_first_book(window, &mut input);
    crate::tests::press(&mut input, "pagedown");
    let view = library_view(window, &mut input);
    assert!(input.update(|_, cx| view.read(cx).page_scroll.offset()) > px(0.));
    let archive = input.update(|_, cx| view.read(cx).presented.as_ref().unwrap().archive.clone());
    let moved = root.path().join("Moved");
    fs::rename(&archive.root, &moved).unwrap();
    let relocated = ActiveArchive {
        root: moved.clone(),
        path: moved.clone(),
        ..archive
    };
    let ready = Library::Ready(reconcile(&moved));
    window
        .update(&mut input, |host, window, cx| {
            host.set_archive(Some((relocated, ready)), Freshness::Current, window, cx)
        })
        .unwrap();
    input.run_until_parked();
    assert_eq!(
        input.update(|_, cx| view.read(cx).page_scroll.offset()),
        px(0.)
    );
    assert_eq!(bounds(&mut input, "book-0"), book);
}

/// The title of the first book in view, in the top row the viewport shows
/// any of.
fn top_book(window: WindowHandle<HostWindow>, input: &mut VisualTestContext) -> String {
    let region = bounds(input, "library-page-region");
    let titles = titles_shown(window, input);
    let at = drawn(input, titles.len())
        .into_iter()
        .find(|at| bounds(input, format!("book-{at}").leak()).bottom() > region.top())
        .expect("a book is in view");
    titles[at].clone()
}

/// Whether the book titled `title` is in the top row in view.
fn in_top_row(
    window: WindowHandle<HostWindow>,
    input: &mut VisualTestContext,
    title: &str,
) -> bool {
    let titles = titles_shown(window, input);
    let row_top = |input: &mut VisualTestContext, title: &str| {
        let at = titles.iter().position(|shown| shown == title).unwrap();
        input
            .debug_bounds(format!("book-{at}").leak())
            .map(|book| book.top())
    };
    let top = top_book(window, input);
    row_top(input, title).is_some_and(|row| Some(row) == row_top(input, &top))
}

fn selected_titles(window: WindowHandle<HostWindow>, input: &mut VisualTestContext) -> Vec<String> {
    let view = library_view(window, input);
    input.update(|_, cx| {
        let view = view.read(cx);
        let Some(books) = view.shown_books() else {
            return Vec::new();
        };
        let mut titles: Vec<_> = books
            .index
            .books()
            .iter()
            .filter(|book| view.selected.contains(&book.id))
            .map(|book| book.title.clone())
            .collect();
        titles.sort();
        titles
    })
}

fn select_book(window: WindowHandle<HostWindow>, input: &mut VisualTestContext, title: &str) {
    let view = library_view(window, input);
    input.update(|_, cx| {
        view.update(cx, |view, cx| {
            let books = view.shown_books().unwrap();
            let book = books.index.books().iter().find(|book| book.title == title);
            view.selected
                .toggle(book.unwrap().id.clone(), false, &books);
            cx.notify();
        })
    });
}

fn click(input: &mut VisualTestContext, selector: &'static str) {
    let target = bounds(input, selector);
    input.simulate_click(target.center(), gpui::Modifiers::none());
    input.run_until_parked();
}

/// Selection uses the whole accepted result, not just the rows currently
/// drawn. Filtering hides selected IDs without deselecting them (LIB-018).
#[gpui::test]
fn multiselection_pointer_range_offscreen_and_filtered_actions(cx: &mut TestAppContext) {
    let count = 60;
    let (_root, window, mut input) = many_books(cx, count, list());
    let view = library_view(window, &mut input);
    let selected =
        |input: &mut VisualTestContext| input.update(|_, cx| view.read(cx).selected.len());
    assert!(!drawn(&mut input, count).contains(&(count - 1)));
    let first = bounds(&mut input, "book-0");
    input.simulate_click(
        first.center(),
        gpui::Modifiers {
            control: true,
            ..Default::default()
        },
    );
    input.run_until_parked();
    assert_eq!(selected(&mut input), 1);
    let third = bounds(&mut input, "book-2");
    input.simulate_click(
        third.center(),
        gpui::Modifiers {
            shift: true,
            ..Default::default()
        },
    );
    input.run_until_parked();
    assert_eq!(selected(&mut input), 3);
    let middle = bounds(&mut input, "book-1");
    input.simulate_click(
        middle.center(),
        gpui::Modifiers {
            control: true,
            ..Default::default()
        },
    );
    input.run_until_parked();
    assert_eq!(selected(&mut input), 2);
    crate::tests::press(&mut input, "ctrl-a");
    assert_eq!(selected(&mut input), count);

    // Use the actual search owner while the toolbar occupies the header.
    window
        .update(&mut input, |host, window, cx| {
            let library = host.library().unwrap().clone();
            let search = library.read(cx).search.clone();
            search.update(cx, |search, cx| search.set_text("0000", window, cx));
            library.update(cx, |library, cx| library.request_books(cx));
        })
        .unwrap();
    input.run_until_parked();
    assert_eq!(shown(window, &mut input), Some(1));
    assert_eq!(selected(&mut input), count);
    let action_bounds = |input: &mut VisualTestContext| {
        [
            "selection-all",
            "selection-clear",
            "selection-done",
            "add-favorites",
            "selection-more",
        ]
        .map(|selector| bounds(input, selector))
    };
    let slots = action_bounds(&mut input);
    click(&mut input, "selection-all");
    assert_eq!(selected(&mut input), count - 1);
    assert_eq!(action_bounds(&mut input), slots);
    click(&mut input, "selection-all");
    assert_eq!(selected(&mut input), count);
    assert_eq!(action_bounds(&mut input), slots);
    click(&mut input, "selection-clear");
    assert_eq!(selected(&mut input), 0);
    assert_eq!(action_bounds(&mut input), slots);
    assert!(input.update(|_, cx| view.read(cx).selected.mode));
    click(&mut input, "selection-done");
    assert!(!input.update(|_, cx| view.read(cx).selected.mode));
    assert_eq!(search_text(window, &mut input), "0000");

    // The explicit toolbar action must enter selection without changing the
    // active search or selecting a book on the user's behalf.
    click(&mut input, "select-books");
    assert!(input.update(|_, cx| view.read(cx).selected.mode));
    assert_eq!(selected(&mut input), 0);
    assert_eq!(search_text(window, &mut input), "0000");
    // Resize with selection already active, including a docked panel and
    // enlarged text. Exiting at the new size must not reveal an old height.
    for (width, rem, pinned) in [(1600., 16., true), (760., 24., false), (1440., 16., false)] {
        input.update(|window, _| window.set_rem_size(px(rem)));
        input.simulate_resize(size(px(width), px(800.)));
        window
            .update(&mut input, |host, _, cx| {
                host.set_presentation(
                    Presentation {
                        details_pinned: pinned,
                        ..list()
                    },
                    cx,
                )
            })
            .unwrap();
        let header = bounds(&mut input, "library-header");
        let slots = action_bounds(&mut input);
        for target in slots {
            assert!(target.left() >= header.left() && target.right() <= header.right());
            assert!(target.top() >= header.top() && target.bottom() <= header.bottom());
        }
        for (i, target) in slots.iter().enumerate() {
            for other in &slots[i + 1..] {
                assert!(
                    target.right() <= other.left()
                        || other.right() <= target.left()
                        || target.bottom() <= other.top()
                        || other.bottom() <= target.top(),
                    "selection action targets overlap: {target:?} and {other:?}"
                );
            }
        }
        click(&mut input, "selection-all");
        assert_eq!(selected(&mut input), 1);
        assert_eq!(action_bounds(&mut input), slots);
        click(&mut input, "selection-clear");
        assert_eq!(selected(&mut input), 0);
        assert_eq!(action_bounds(&mut input), slots);
        click(&mut input, "selection-done");
        assert!(!input.update(|_, cx| view.read(cx).selected.mode));
        let normal = bounds(&mut input, "library-header");
        let device_pixel = input.update(|window, _| px(1. / window.scale_factor()));
        assert!(
            (normal.size.height - header.size.height).abs() <= device_pixel,
            "toolbar moved at {width}px with {rem}px text root: {header:?} vs {normal:?}"
        );
        assert_eq!(search_text(window, &mut input), "0000");
        click(&mut input, "select-books");
    }
    click(&mut input, "selection-done");
    assert!(!input.update(|_, cx| view.read(cx).selected.mode));
}

#[gpui::test]
fn book_context_uses_the_invoked_book_and_respects_multiselection(cx: &mut TestAppContext) {
    let (_root, window, mut input) = many_books(cx, 6, grid());
    input.simulate_accessibility_activation();
    focus_first_book(window, &mut input);
    let origin = input.update(|window, cx| window.focused(cx).unwrap());
    crate::tests::press(&mut input, "shift-f10 escape");
    assert!(input.update(|window, _| origin.is_focused(window)));
    crate::tests::press(&mut input, "shift-f10 end enter");
    let first = selected_titles(window, &mut input);
    assert_eq!(first.len(), 1);
    let view = library_view(window, &mut input);
    let trigger = input.update(|window, cx| {
        let library = view.read(cx);
        let books = library.shown_books().unwrap();
        let id = &books.index.books()[books.result.books[0]].id;
        let trigger = library.items[id].menu.clone();
        window.focus(&trigger, cx);
        trigger
    });
    crate::tests::press(&mut input, "enter");
    assert!(input.update(|window, _| {
        window
            .debug_a11y_tree_json()
            .unwrap()
            .contains("Deselect book")
    }));
    crate::tests::press(&mut input, "escape");
    assert!(input.update(|window, _| trigger.is_focused(window)));
    let second = bounds(&mut input, "book-1");
    input.simulate_mouse_down(
        second.center(),
        gpui::MouseButton::Right,
        gpui::Modifiers::none(),
    );
    input.simulate_mouse_up(
        second.center(),
        gpui::MouseButton::Right,
        gpui::Modifiers::none(),
    );
    input.run_until_parked();
    crate::tests::press(&mut input, "home enter");
    let both = selected_titles(window, &mut input);
    assert_eq!(both.len(), 2);
    assert!(both.contains(&first[0]));
    assert!(input.update(|window, _| {
        window
            .debug_a11y_tree_json()
            .unwrap()
            .contains("Actions for 0000")
    }));
    crate::tests::press(&mut input, "shift-f10");
    assert!(input.update(|_, cx| view.read(cx).selected.feedback.is_some()));
    assert!(input.update(|window, _| {
        window
            .debug_a11y_tree_json()
            .unwrap()
            .contains("Single-book actions are unavailable")
    }));
    assert_eq!(selected_titles(window, &mut input), both);
    window
        .update(&mut input, |host, _, cx| host.set_presentation(list(), cx))
        .unwrap();
    input.run_until_parked();
    assert!(input.update(|window, _| {
        let tree = window.debug_a11y_tree_json().unwrap();
        tree.contains("More bulk actions") && !tree.contains("Actions for 0000")
    }));
    click(&mut input, "selection-done");
    assert!(input.update(|window, _| {
        window
            .debug_a11y_tree_json()
            .unwrap()
            .contains("Actions for 0000")
    }));
}

#[gpui::test]
fn bulk_favorites_retry_only_failed_records_and_include_missing_books(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let archive = active(root.path());
    add(&archive.root, "gone.epub", Some("original.epub"));
    add(
        &archive.root,
        "present.epub",
        Some("other-publication.epub"),
    );
    add(&archive.root, "already.epub", Some("series-moon.epub"));
    reconcile(&archive.root);
    fs::remove_file(archive.root.join("gone.epub")).unwrap();
    let snapshot = reconcile(&archive.root);
    let missing = snapshot.absent[0].book.id.clone();
    let identity = |path: &str| {
        snapshot
            .scan
            .books
            .iter()
            .zip(&snapshot.present)
            .find(|(book, _)| book.path == Path::new(path))
            .unwrap()
            .1
            .id
            .clone()
    };
    let present = identity("present.epub");
    let already = identity("already.epub");
    let records = ReadingRecords::open(&archive.root).unwrap();
    records.set_favorite(present.as_str(), false).unwrap();
    let record = fs::read_dir(archive.root.join(".archeion-native/records"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| {
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("reading-")
        })
        .unwrap();
    let original = fs::read(&record).unwrap();
    fs::write(&record, b"damaged").unwrap();
    records.set_favorite(already.as_str(), true).unwrap();
    let (window, mut input) =
        presented_library(cx, Some((archive, Library::Ready(snapshot))), grid());
    input.simulate_accessibility_activation();
    input.run_until_parked();
    click(&mut input, "select-books");
    click(&mut input, "selection-all");
    click(&mut input, "add-favorites");
    assert_eq!(selected_titles(window, &mut input), ["Replacement"]);
    let tree = input.update(|window, _| window.debug_a11y_tree_json().unwrap());
    assert!(tree.contains("1 saved · 1 failed · 1 skipped"), "{tree}");
    assert!(records.read(missing.as_str()).unwrap().unwrap().is_favorite);
    assert_eq!(fs::read(&record).unwrap(), b"damaged");
    fs::write(record, original).unwrap();
    click(&mut input, "add-favorites");
    assert!(input.debug_bounds("select-books").is_some());
    click(&mut input, "nav-favorites");
    assert_eq!(titles_shown(window, &mut input).len(), 3);
    click(&mut input, "select-books");
    click(&mut input, "selection-all");
    click(&mut input, "add-favorites");
    assert_eq!(selected_titles(window, &mut input).len(), 3);
    click(&mut input, "selection-more");
    crate::tests::press(&mut input, "home enter");
    assert_eq!(shown(window, &mut input), Some(0));
    for id in [missing, present, already] {
        assert!(!records.read(id.as_str()).unwrap().unwrap().is_favorite);
    }
}

/// The model reconciles stable IDs rather than discarding selection on every
/// result change. An absent record remains selectable until it is forgotten.
#[test]
fn multiselection_reconciles_known_absent_records() {
    let root = tempfile::tempdir().unwrap();
    add(root.path(), "a.epub", None);
    add(root.path(), "b.epub", None);
    let snapshot = reconcile(root.path());
    let index = Arc::new(BookIndex::of_snapshot(&snapshot, |_| BookFacts::default()));
    let query = BookQuery {
        collection: BookCollection::Library,
        text: String::new(),
        filters: BookFilters::default(),
        sort: BookSort::Title,
    };
    let result = index.query(&query);
    let positions = result
        .books
        .iter()
        .enumerate()
        .map(|(position, &at)| (index.books()[at].id.clone(), position))
        .collect();
    let books = Arc::new(Books {
        options: Arc::new(index.filter_options()),
        applied: query,
        index,
        result,
        positions,
        continuation: Ok(Arc::from([])),
        children: None,
        has_child_folders: false,
        series: None,
    });
    let mut selection = selection::Selection::default();
    selection.select_all(&books, false);
    assert_eq!(selection.len(), 2);
    fs::remove_file(root.path().join("a.epub")).unwrap();
    selection.reconcile(&reconcile(root.path()));
    assert_eq!(selection.len(), 2);
    let other = tempfile::tempdir().unwrap();
    selection.reconcile(&reconcile(other.path()));
    assert_eq!(selection.len(), 0);
}

#[gpui::test]
fn rescan_requires_confirmation_for_the_current_archive(cx: &mut TestAppContext) {
    let (root, window, mut input) = many_books(cx, 2, grid());
    let view = library_view(window, &mut input);
    input.update(|window, cx| window.focus(&view.read(cx).focus.workspace_menu.clone(), cx));
    crate::tests::press(&mut input, "shift-f10 end enter");
    assert!(input.update(|_, cx| view.read(cx).confirming_rescan));
    crate::tests::press(&mut input, "escape");
    cx.read_global(|calls: &Rescans, _| assert_eq!(calls.0, 0));
    click(&mut input, "rescan-library");
    crate::tests::press(&mut input, "enter");
    cx.read_global(|calls: &Rescans, _| assert_eq!(calls.0, 1));

    click(&mut input, "rescan-library");
    let beta = named_archive(root.path(), "Beta");
    let ready = Library::Ready(reconcile(&beta.root));
    let publish = |input: &mut VisualTestContext, freshness| {
        window
            .update(input, |host, window, cx| {
                host.set_archive(Some((beta.clone(), ready.clone())), freshness, window, cx);
            })
            .unwrap();
        input.run_until_parked();
    };
    input.simulate_accessibility_activation();
    let dialog_open = |input: &mut VisualTestContext| {
        input.update(|window, _| {
            window
                .debug_a11y_tree_json()
                .unwrap()
                .contains("Rescan archive?")
        })
    };
    publish(&mut input, Freshness::Current);
    assert!(!dialog_open(&mut input));

    publish(&mut input, Freshness::Refreshing);
    click(&mut input, "rescan-library");
    assert!(!dialog_open(&mut input));

    publish(&mut input, Freshness::Current);
    click(&mut input, "rescan-library");
    assert!(dialog_open(&mut input));
    let confirm = input.update(|window, cx| window.focused(cx).unwrap());
    publish(&mut input, Freshness::Refreshing);
    crate::tests::press(&mut input, "escape enter");
    assert!(input.update(|window, _| confirm.is_focused(window)));
    cx.read_global(|calls: &Rescans, _| assert_eq!(calls.0, 1));
    publish(&mut input, Freshness::Current);
    crate::tests::press(&mut input, "enter");
    cx.read_global(|calls: &Rescans, _| assert_eq!(calls.0, 2));
}

/// Each destination returns to the book that was first in view, even after
/// the window narrows while it is away, and without querying again. A
/// destination not visited before starts at its top. Changing destination
/// clears the selection and returning does not bring it back (ST-005,
/// INT-008, LIB-003, LIB-018).
#[gpui::test]
fn a_destination_returns_to_its_first_book_without_its_selection(cx: &mut TestAppContext) {
    let (_root, window, mut input) = many_books(cx, 400, grid());
    focus_first_book(window, &mut input);
    crate::tests::press(&mut input, "pagedown pagedown pagedown");
    let first = top_book(window, &mut input);
    assert!(!first.starts_with("0000"), "{first}");
    select_book(window, &mut input, &first);
    assert_eq!(
        selected_titles(window, &mut input),
        std::slice::from_ref(&first)
    );
    let view = library_view(window, &mut input);
    let result = input.update(|_, cx| view.read(cx).shown_books().unwrap());

    click(&mut input, "nav-favorites");
    assert!(input.debug_bounds("library-no-favorites").is_some());
    assert!(selected_titles(window, &mut input).is_empty());
    assert_eq!(
        input.update(|_, cx| view.read(cx).page_scroll.offset()),
        px(0.)
    );

    // A narrow window changes the sidebar, the columns and the row heights.
    input.simulate_resize(size(px(760.), px(800.)));
    click(&mut input, "nav-library");
    assert!(in_top_row(window, &mut input, &first));
    assert!(selected_titles(window, &mut input).is_empty());
    let returned = input.update(|_, cx| view.read(cx).shown_books().unwrap());
    assert!(Arc::ptr_eq(&result, &returned), "returning queried again");

    // In List, where each row is one book, the round trip returns to the
    // exact book, and Favorites stays at its own top whatever Library did.
    window
        .update(&mut input, |host, _, cx| host.set_presentation(list(), cx))
        .unwrap();
    let listed = top_book(window, &mut input);
    click(&mut input, "nav-favorites");
    assert_eq!(
        input.update(|_, cx| view.read(cx).page_scroll.offset()),
        px(0.)
    );
    click(&mut input, "nav-library");
    assert_eq!(top_book(window, &mut input), listed);
}

/// Left in the gap between two Grid rows, a destination returns to that
/// gap, and after its columns change the first book below the gap is still
/// in view at the top rather than scrolled past (INT-008).
#[gpui::test]
fn a_return_from_between_rows_keeps_the_next_row_in_view(cx: &mut TestAppContext) {
    let (_root, window, mut input) = many_books(cx, 400, grid());
    focus_first_book(window, &mut input);
    crate::tests::press(&mut input, "pagedown pagedown");
    let view = library_view(window, &mut input);
    let offset =
        |input: &mut VisualTestContext| input.update(|_, cx| view.read(cx).page_scroll.offset());
    let region = bounds(&mut input, "library-page-region");
    let titles = titles_shown(window, &mut input);
    let rows: Vec<_> = drawn(&mut input, titles.len())
        .into_iter()
        .map(|at| (at, bounds(&mut input, format!("book-{at}").leak())))
        .filter(|(_, book)| book.top() > region.top())
        .collect();
    let (_, upper) = rows[0];
    let (below, lower) = *rows
        .iter()
        .find(|(_, book)| book.top() > upper.bottom())
        .unwrap();
    assert!(lower.top() > upper.bottom(), "rows have a gap");
    let gap =
        offset(&mut input) + upper.bottom() - region.top() + (lower.top() - upper.bottom()) / 2.;
    input.update(|window, cx| {
        view.read(cx).page_scroll.scroll_to(gap);
        window.refresh();
    });
    input.run_until_parked();
    let next = titles[below].clone();
    assert_eq!(top_book(window, &mut input), next);

    click(&mut input, "nav-favorites");
    click(&mut input, "nav-library");
    assert_eq!(offset(&mut input), gap);

    click(&mut input, "nav-favorites");
    input.simulate_resize(size(px(760.), px(800.)));
    click(&mut input, "nav-library");
    let region = bounds(&mut input, "library-page-region");
    let at = titles.iter().position(|title| *title == next).unwrap();
    let book = bounds(&mut input, format!("book-{at}").leak());
    assert!(book.top() >= region.top(), "{next} was scrolled past");
    assert!(in_top_row(window, &mut input, &next));

    // Exactly at a row's bottom edge that row is out of view: a return at
    // more columns keeps the first book below it in view too. The edge is
    // measured from the top, where book geometry is exact.
    input.update(|window, cx| {
        view.read(cx).page_scroll.scroll_to(px(0.));
        window.refresh();
    });
    input.run_until_parked();
    let titles = titles_shown(window, &mut input);
    let region = bounds(&mut input, "library-page-region");
    let first = bounds(&mut input, "book-0");
    let below = bounds(&mut input, "book-2");
    assert!(below.top() > first.bottom(), "two columns at this width");
    let edge = first.top() - region.top() + (below.top() - first.top()) * 12. + first.size.height;
    input.update(|window, cx| {
        view.read(cx).page_scroll.scroll_to(edge);
        window.refresh();
    });
    input.run_until_parked();
    let next = top_book(window, &mut input);
    click(&mut input, "nav-favorites");
    input.simulate_resize(size(px(1600.), px(800.)));
    click(&mut input, "nav-library");
    let region = bounds(&mut input, "library-page-region");
    let at = titles.iter().position(|title| *title == next).unwrap();
    let book = bounds(&mut input, format!("book-{at}").leak());
    assert!(book.top() >= region.top(), "{next} was scrolled past");
    assert!(in_top_row(window, &mut input, &next));
}

/// A destination whose first book no longer matches its search returns to
/// the top of its result. One whose books return with new identities stays
/// near where it was (INT-009, LIB-020).
#[gpui::test]
fn a_return_reconciles_a_changed_or_removed_target(cx: &mut TestAppContext) {
    let (_root, window, mut input) = many_books(cx, 60, list());
    focus_first_book(window, &mut input);
    crate::tests::press(&mut input, "pagedown");
    let view = library_view(window, &mut input);
    let archive = input.update(|_, cx| view.read(cx).presented.as_ref().unwrap().archive.clone());

    // Library and Favorites share the search. A search made in Favorites
    // that excludes the first book leaves Library at the top of its result.
    click(&mut input, "nav-favorites");
    click(&mut input, "library-search");
    input.simulate_input("0003");
    click(&mut input, "nav-library");
    assert_eq!(titles_shown(window, &mut input).len(), 1);
    assert!(top_book(window, &mut input).starts_with("0003"));

    // Clearing the search returns the whole list at its top, as a new
    // query does; the place was used by the return it was kept for.
    click(&mut input, "library-search");
    crate::tests::press(&mut input, "escape");
    assert!(top_book(window, &mut input).starts_with("0000"));
    focus_first_book(window, &mut input);
    crate::tests::press(&mut input, "pagedown");
    let deep = top_book(window, &mut input);
    assert!(!deep.starts_with("0000"));

    // The archive forgets its books while Library is away, so every book
    // returns with a new identity: the view stays near where it was rather
    // than jumping elsewhere.
    click(&mut input, "nav-favorites");
    let offset =
        |input: &mut VisualTestContext| input.update(|_, cx| view.read(cx).page_scroll.offset());
    for entry in fs::read_dir(archive.root.join(".archeion-native")).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() && path.join("books.json").exists() {
            fs::remove_file(path.join("books.json")).unwrap();
        }
    }
    let renewed = Library::Ready(reconcile(&archive.root));
    window
        .update(&mut input, |host, window, cx| {
            host.set_archive(
                Some((archive.clone(), renewed)),
                Freshness::Current,
                window,
                cx,
            );
        })
        .unwrap();
    click(&mut input, "nav-library");
    assert_eq!(top_book(window, &mut input), deep);
    assert!(offset(&mut input) > px(0.));
}

/// Another archive starts at Library with its own empty search at its top;
/// returning to an archive restores its destination, search and place. No
/// state crosses between archives (ST-002, ST-005, ARC-007).
#[gpui::test]
fn each_archive_returns_to_its_own_destination_search_and_place(cx: &mut TestAppContext) {
    let (root, window, mut input) = many_books(cx, 80, list());
    let view = library_view(window, &mut input);
    let alpha = input.update(|_, cx| view.read(cx).presented.as_ref().unwrap().archive.clone());
    let beta = named_archive(root.path(), "Beta");
    add(&beta.root, "b.epub", Some("original.epub"));
    let present = |archive: &ActiveArchive, input: &mut VisualTestContext| {
        let ready = Library::Ready(reconcile(&archive.root));
        window
            .update(input, |host, window, cx| {
                host.set_archive(
                    Some((archive.clone(), ready)),
                    Freshness::Current,
                    window,
                    cx,
                );
            })
            .unwrap();
        input.run_until_parked();
    };
    click(&mut input, "library-search");
    input.simulate_input("Long");
    input.run_until_parked();
    focus_first_book(window, &mut input);
    crate::tests::press(&mut input, "pagedown");
    let first = top_book(window, &mut input);
    assert!(first.contains("Long"));

    present(&beta, &mut input);
    assert_eq!(search_text(window, &mut input), "");
    assert_eq!(titles_shown(window, &mut input), ["Original"]);
    click(&mut input, "nav-favorites");
    assert!(input.debug_bounds("library-no-favorites").is_some());

    present(&alpha, &mut input);
    assert_eq!(search_text(window, &mut input), "Long");
    assert_eq!(top_book(window, &mut input), first);
    assert!(input.debug_bounds("library-no-favorites").is_none());

    present(&beta, &mut input);
    assert_eq!(search_text(window, &mut input), "");
    assert!(input.debug_bounds("library-no-favorites").is_some());
}

/// Another archive's search starts with its own history: undo cannot bring
/// back the previous archive's query, even when both searches are empty.
#[gpui::test]
fn undo_does_not_carry_a_search_across_archives(cx: &mut TestAppContext) {
    let (root, window, mut input) = many_books(cx, 4, list());
    let beta = named_archive(root.path(), "Beta");
    add(&beta.root, "b.epub", Some("original.epub"));
    click(&mut input, "library-search");
    input.simulate_input("0001");
    crate::tests::press(&mut input, "escape");
    assert_eq!(search_text(window, &mut input), "");
    let ready = Library::Ready(reconcile(&beta.root));
    window
        .update(&mut input, |host, window, cx| {
            host.set_archive(Some((beta.clone(), ready)), Freshness::Current, window, cx);
        })
        .unwrap();
    input.run_until_parked();
    click(&mut input, "library-search");
    crate::tests::press(&mut input, "ctrl-z");
    assert_eq!(search_text(window, &mut input), "");
    assert_eq!(titles_shown(window, &mut input), ["Original"]);
}

/// A narrower result found deep in a long collection shows at once: it is
/// drawn at its own top, not left blank below its end until the next input.
#[gpui::test]
fn a_short_result_deep_in_a_long_collection_is_drawn(cx: &mut TestAppContext) {
    let count = 400;
    let (_root, window, mut input) = many_books(cx, count, grid());
    focus_first_book(window, &mut input);
    crate::tests::press(&mut input, "end");
    assert!(drawn(&mut input, count).contains(&(count - 1)));
    // Apply the query through the existing owner without focusing the
    // now-offscreen search field (focus would first reveal the header).
    window
        .update(&mut input, |host, window, cx| {
            let library = host.library().unwrap().clone();
            let search = library.read(cx).search.clone();
            search.update(cx, |search, cx| search.set_text("0397", window, cx));
            library.update(cx, |library, cx| library.request_books(cx));
        })
        .unwrap();
    input.run_until_parked();
    assert_eq!(shown(window, &mut input), Some(1));
    assert_eq!(drawn(&mut input, count), [0]);
    let viewport = bounds(&mut input, "library-page-region");
    let match_book = bounds(&mut input, "book-0");
    assert!(match_book.top() < viewport.bottom() && match_book.bottom() > viewport.top());
}

/// Saves 34 percent reading progress for the EPUB `file` as the Reader
/// does, so the book continues reading.
fn record_progress(root: &Path, id: &BookId, file: &str) -> ReadingRecords {
    use domain::reading_records::BookProgress;
    use epub::location::{
        Address, Boundary, Endpoint, Location, RecoveryContext, TextProjection, VerifiedPoint,
    };
    let records = ReadingRecords::open(root).unwrap();
    let (mut publication, opening) = records.open_managed(id.as_str(), Path::new(file)).unwrap();
    let chapter = "Archeion test publication.";
    let point = Location::new(
        id.as_str(),
        publication.source_revision().unwrap(),
        Address::Point(Endpoint {
            document: publication.spine_document(0).unwrap(),
            text_revision: TextProjection::from_blocks([chapter]).unwrap().revision(),
            boundary: Boundary::Text(9),
        }),
        RecoveryContext::default(),
    )
    .unwrap();
    let point = VerifiedPoint::verify(point, &mut publication, |_, _, _| {
        TextProjection::from_blocks([chapter])
    })
    .unwrap();
    let reader = opening.ready(&point).unwrap();
    reader.record_opened(1).unwrap();
    reader
        .accept_position(&point, Some(BookProgress::try_from(3400).unwrap()))
        .unwrap()
        .commit()
        .unwrap();
    drop((reader, publication));
    records
}

/// The cost of drawing the collection while it scrolls, at the reference
/// collection sizes, in Grid and List: each sample scrolls a third of a
/// view and draws one frame. Run with
/// `cargo test --locked -p views --release --lib measures_collection_frames -- --ignored --nocapture`.
#[gpui::test]
#[ignore = "measurement; reports timings without enforcing them"]
fn measures_collection_frames(cx: &mut TestAppContext) {
    for count in [500, 2_000, 10_000] {
        for presentation in [grid(), list()] {
            let (_root, window, mut input) = many_books(cx, count, presentation.clone());
            let view = library_view(window, &mut input);
            let step = px(800. / 3.);
            let mut frames: Vec<f64> = (1..=120)
                .map(|at| {
                    let start = std::time::Instant::now();
                    input.update(|window, cx| {
                        view.read(cx).page_scroll.scroll_to(step * at as f32);
                        window.refresh();
                    });
                    input.run_until_parked();
                    start.elapsed().as_secs_f64() * 1000.
                })
                .collect();
            frames.sort_by(f64::total_cmp);
            let kept = input.update(|_, cx| view.read(cx).items.len());
            eprintln!(
                "{count} books, {:?}: frame median {:.2} ms, p95 {:.2} ms, max {:.2} ms; items kept {kept}",
                presentation.view,
                frames[frames.len() / 2],
                frames[frames.len() * 95 / 100],
                frames[frames.len() - 1],
            );
        }
    }
}

/// The real persisted continuation is part of the initial Library content,
/// not Favorites or filtered results. Toggling the preference and refreshing
/// after progress is cleared remove the section without changing book count.
#[gpui::test]
fn continue_reading_preview_follows_scope_preference_and_saved_progress(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let archive = active(root.path());
    add(&archive.root, "book.epub", Some("original.epub"));
    let initial = reconcile(&archive.root);
    let id = initial.present[0].id.clone();
    let records = record_progress(&archive.root, &id, "book.epub");
    let (window, mut input) = library(cx, Some((archive.clone(), Library::Ready(initial))));
    input.simulate_resize(size(px(1280.), px(800.)));
    input.simulate_accessibility_activation();
    let preview = bounds(&mut input, "continue-reading");
    let book = bounds(&mut input, "book-0");
    assert!(preview.bottom() <= book.top());
    let tree = input.update(|window, _| window.debug_a11y_tree_json().unwrap());
    assert!(tree.contains("Reading progress 34 percent"));
    assert_count(&mut input, "1 book shown");
    let click = |input: &mut VisualTestContext, selector| {
        let target = bounds(input, selector);
        input.simulate_click(target.center(), gpui::Modifiers::none());
        input.run_until_parked();
    };
    click(&mut input, "library-search");
    input.simulate_input("Original");
    input.run_until_parked();
    assert!(input.debug_bounds("continue-reading").is_none());
    assert_count(&mut input, "1 book shown");
    crate::tests::press(&mut input, "escape");
    assert!(input.debug_bounds("continue-reading").is_some());
    click(&mut input, "nav-favorites");
    assert!(input.debug_bounds("continue-reading").is_none());
    click(&mut input, "nav-library");
    assert!(input.debug_bounds("continue-reading").is_some());
    window
        .update(&mut input, |host, _, cx| {
            host.set_presentation(
                Presentation {
                    show_continue_reading: false,
                    ..grid()
                },
                cx,
            )
        })
        .unwrap();
    input.run_until_parked();
    assert!(input.debug_bounds("continue-reading").is_none());
    window
        .update(&mut input, |host, _, cx| host.set_presentation(grid(), cx))
        .unwrap();
    input.run_until_parked();
    assert!(input.debug_bounds("continue-reading").is_some());

    // The pinned panel's idle preview is independent of the header preference.
    window
        .update(&mut input, |host, _, cx| {
            host.set_presentation(
                Presentation {
                    details_pinned: true,
                    show_continue_reading: false,
                    ..grid()
                },
                cx,
            )
        })
        .unwrap();
    input.simulate_resize(size(px(1440.), px(800.)));
    input.run_until_parked();
    assert!(input.debug_bounds("continue-reading").is_none());
    let tree = input.update(|window, _| window.debug_a11y_tree_json().unwrap());
    assert!(tree.contains("Last read"), "{tree}");
    assert!(tree.contains("34% read"), "{tree}");
    click(&mut input, "details-preview-inspect");
    assert!(input.debug_bounds("details-completion").is_some());
    click(&mut input, "select-books");
    let tree = input.update(|window, _| window.debug_a11y_tree_json().unwrap());
    assert!(tree.contains("No books selected"), "{tree}");
    assert!(input.debug_bounds("details-completion").is_none());
    click(&mut input, "selection-all");
    let tree = input.update(|window, _| window.debug_a11y_tree_json().unwrap());
    assert!(tree.contains("Reading · 34%"), "{tree}");
    assert!(input.debug_bounds("details-completion").is_some());
    click(&mut input, "selection-done");
    assert!(input.debug_bounds("details-preview-inspect").is_some());

    records.clear_progress(id.as_str()).unwrap();
    let next = reconcile(&archive.root);
    window
        .update(&mut input, |host, window, cx| {
            host.set_archive(
                Some((archive.clone(), Library::Ready(next))),
                Freshness::Current,
                window,
                cx,
            )
        })
        .unwrap();
    input.run_until_parked();
    assert!(input.debug_bounds("continue-reading").is_none());
    assert!(input.debug_bounds("details-preview-inspect").is_none());
    assert_count(&mut input, "1 book shown");
}

/// A return to a place within Continue Reading, above the collection's first
/// row, comes back to that place rather than to the first book.
#[gpui::test]
fn a_return_within_continue_reading_keeps_its_place(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let archive = active(root.path());
    add(&archive.root, "book.epub", Some("original.epub"));
    let id = reconcile(&archive.root).present[0].id.clone();
    let _records = record_progress(&archive.root, &id, "book.epub");
    for index in 0..40 {
        add(&archive.root, &format!("{index:04} Shelf.epub"), None);
    }
    let ready = Library::Ready(reconcile(&archive.root));
    let (window, mut input) = library(cx, Some((archive, ready)));
    input.simulate_resize(size(px(1280.), px(800.)));
    input.run_until_parked();
    let region = bounds(&mut input, "library-page-region");
    let preview = bounds(&mut input, "continue-reading");
    let book = bounds(&mut input, "book-0");
    let inside = preview.top() - region.top() + px(20.);
    assert!(inside < book.top() - region.top());
    let view = library_view(window, &mut input);
    let offset =
        |input: &mut VisualTestContext| input.update(|_, cx| view.read(cx).page_scroll.offset());
    input.update(|window, cx| {
        view.read(cx).page_scroll.scroll_to(inside);
        window.refresh();
    });
    input.run_until_parked();
    assert_eq!(offset(&mut input), inside);
    click(&mut input, "nav-favorites");
    assert_eq!(offset(&mut input), px(0.));
    click(&mut input, "nav-library");
    assert_eq!(offset(&mut input), inside);
    assert!(input.debug_bounds("continue-reading").is_some());
}

/// The overview is a distinct destination with an independent query and
/// presentation. It includes empty directories and exposes paths/counts.
#[gpui::test]
fn folders_show_real_topology_and_keep_their_search_separate_from_books(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let archive = active(root.path());
    add(
        &archive.root,
        "Fiction/Volume One/story.epub",
        Some("original.epub"),
    );
    fs::create_dir_all(archive.root.join("Empty")).unwrap();
    let (window, mut input) = library(
        cx,
        Some((archive.clone(), Library::Ready(reconcile(&archive.root)))),
    );
    input.simulate_resize(size(px(1280.), px(800.)));
    input.simulate_accessibility_activation();
    click(&mut input, "nav-folders");
    assert_count(&mut input, "3 folders shown");
    let tree = input.update(|window, _| window.debug_a11y_tree_json().unwrap());
    assert!(tree.contains("Fiction/Volume One"));
    assert!(!tree.contains("Folder card size"));
    assert!(tree.contains("0 books"));
    assert!(tree.contains("1 book"));
    click(&mut input, "library-search");
    input.simulate_input("fiction volume");
    input.run_until_parked();
    assert_count(&mut input, "1 folder shown");
    window
        .update(&mut input, |host, _, cx| {
            host.set_presentation(
                Presentation {
                    folder_view: FolderView::Cards,
                    folder_card_size: CardSize::Large,
                    ..grid()
                },
                cx,
            )
        })
        .unwrap();
    input.run_until_parked();
    assert_count(&mut input, "1 folder shown");
    click(&mut input, "nav-library");
    assert_count(&mut input, "1 book shown");
    click(&mut input, "nav-folders");
    assert_count(&mut input, "1 folder shown");
    click(&mut input, "library-search");
    crate::tests::press(&mut input, "escape");
    assert_count(&mut input, "3 folders shown");
}

/// Empty folders retain the same disclosure intent as other folders when
/// a subsequent scan discovers their first children.
#[gpui::test]
fn empty_folder_disclosure_survives_a_topology_update(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let archive = active(root.path());
    add(&archive.root, "book.epub", Some("original.epub"));
    for folder in ["Open", "Closed"] {
        fs::create_dir_all(archive.root.join(folder)).unwrap();
    }
    let (window, mut input) = library(
        cx,
        Some((archive.clone(), Library::Ready(reconcile(&archive.root)))),
    );
    input.simulate_resize(size(px(1280.), px(800.)));
    input.simulate_accessibility_activation();
    input.run_until_parked();

    click(&mut input, "tree-disclosure:Open");
    assert_count(&mut input, "1 book shown");
    click(&mut input, "tree:Closed");
    assert_count(&mut input, "0 books shown");
    click(&mut input, "tree-disclosure:Closed");
    click(&mut input, "tree-disclosure:Closed");
    assert_count(&mut input, "0 books shown");
    assert!(input.debug_bounds("library-empty").is_some());

    for folder in ["Open/Child", "Closed/Child"] {
        fs::create_dir_all(archive.root.join(folder)).unwrap();
    }
    let next = reconcile(&archive.root);
    window
        .update(&mut input, |host, window, cx| {
            host.set_archive(
                Some((archive.clone(), Library::Ready(next))),
                Freshness::Current,
                window,
                cx,
            );
        })
        .unwrap();
    input.run_until_parked();
    assert!(input.debug_bounds("tree:Open/Child").is_some());
    assert!(input.debug_bounds("tree:Closed/Child").is_none());
    assert_count(&mut input, "1 folder · 0 books shown");
    assert!(input.debug_bounds("folder:Closed/Child").is_some());
}

/// Folder detail exposes direct children and books without flattening the
/// hierarchy. Tree disclosure, card navigation and ancestor recovery share
/// one route and cannot activate a neighboring folder.
#[gpui::test]
fn nested_folders_follow_the_real_hierarchy_and_repair_a_removed_route(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let archive = active(root.path());
    add(&archive.root, "Fiction/direct.epub", Some("original.epub"));
    add(
        &archive.root,
        "Fiction/Volume One/story.epub",
        Some("other-publication.epub"),
    );
    add(&archive.root, "Fictional/other.epub", Some("original.epub"));
    fs::create_dir_all(archive.root.join("Fiction/Volume One/Part/Empty")).unwrap();
    let (window, mut input) = library(
        cx,
        Some((archive.clone(), Library::Ready(reconcile(&archive.root)))),
    );
    input.simulate_resize(size(px(1280.), px(800.)));
    input.simulate_accessibility_activation();
    input.run_until_parked();
    assert!(input.debug_bounds("tree:Fiction/Volume One").is_none());

    // Disclosure changes the tree without changing the active collection.
    let sibling = bounds(&mut input, "tree:Fictional");
    click(&mut input, "tree-disclosure:Fiction");
    let child = bounds(&mut input, "tree:Fiction/Volume One");
    assert!(bounds(&mut input, "tree:Fictional").top() >= child.bottom());
    assert_count(&mut input, "3 books shown");
    click(&mut input, "tree-disclosure:Fiction");
    assert!(input.debug_bounds("tree:Fiction/Volume One").is_none());
    assert_eq!(bounds(&mut input, "tree:Fictional"), sibling);
    assert_count(&mut input, "3 books shown");

    // A press crossing the two regions must not trigger either action,
    // and cannot leave a pending click that activates the row later.
    let disclosure = bounds(&mut input, "tree-disclosure:Fiction").center();
    let row = bounds(&mut input, "tree:Fiction").center();
    let modifiers = gpui::Modifiers::none();
    input.simulate_mouse_down(disclosure, gpui::MouseButton::Left, modifiers);
    input.simulate_mouse_move(row, gpui::MouseButton::Left, modifiers);
    input.simulate_mouse_up(row, gpui::MouseButton::Left, modifiers);
    input.run_until_parked();
    assert_count(&mut input, "3 books shown");
    assert!(input.debug_bounds("tree:Fiction/Volume One").is_none());

    click(&mut input, "tree:Fiction");
    assert_count(&mut input, "1 folder · 1 book shown");
    assert!(input.debug_bounds("tree:Fiction/Volume One").is_none());
    assert!(input.debug_bounds("folder:Fiction/Volume One").is_some());
    assert!(
        input
            .debug_bounds("folder:Fiction/Volume One/Part")
            .is_none()
    );
    assert_eq!(titles_shown(window, &mut input), ["Original"]);
    click(&mut input, "tree-disclosure:Fiction");
    assert!(input.debug_bounds("tree:Fiction/Volume One").is_some());
    click(&mut input, "tree:Fiction");
    assert!(input.debug_bounds("tree:Fiction/Volume One").is_some());
    click(&mut input, "tree-disclosure:Fiction");
    assert!(input.debug_bounds("tree:Fiction/Volume One").is_none());
    assert_count(&mut input, "1 folder · 1 book shown");

    // A matching child is searchable alongside the direct books, and
    // editing Backspace must not be treated as a parent-navigation shortcut.
    click(&mut input, "library-search");
    input.simulate_input("Volume One");
    assert_count(&mut input, "1 folder · 0 books shown");
    crate::tests::press(&mut input, "backspace");
    assert_count(&mut input, "1 folder · 0 books shown");
    assert_eq!(search_text(window, &mut input), "Volume On");
    crate::tests::press(&mut input, "escape");
    assert_count(&mut input, "1 folder · 1 book shown");
    click(&mut input, "folder:Fiction/Volume One");
    assert_count(&mut input, "1 folder · 1 book shown");
    assert_eq!(titles_shown(window, &mut input), ["Replacement"]);
    assert!(input.debug_bounds("tree:Fiction/Volume One").is_some());

    // Keyboard disclosure still traverses the hierarchy. A folder with
    // only subfolders must not advertise itself as empty.
    click(&mut input, "tree:Fiction/Volume One");
    // Right opens the collapsed node, then moves to its first child.
    crate::tests::press(&mut input, "right right enter");
    assert_count(&mut input, "1 folder · 0 books shown");
    assert!(
        input
            .debug_bounds("folder:Fiction/Volume One/Part/Empty")
            .is_some()
    );
    assert!(input.debug_bounds("library-empty").is_none());

    // Reveal Part's children without leaving its collection. A leaf's
    // chevron also leaves the collection unchanged, while Left still
    // traverses to its parent.
    click(&mut input, "tree-disclosure:Fiction/Volume One/Part");
    click(&mut input, "tree-disclosure:Fiction/Volume One/Part/Empty");
    assert_count(&mut input, "1 folder · 0 books shown");
    assert!(input.debug_bounds("library-empty").is_none());
    crate::tests::press(&mut input, "left enter");
    assert_count(&mut input, "1 folder · 0 books shown");
    assert!(
        input
            .debug_bounds("folder:Fiction/Volume One/Part/Empty")
            .is_some()
    );

    click(&mut input, "library-search");
    input.simulate_input("not present");
    assert_count(&mut input, "0 books shown");
    assert!(input.debug_bounds("library-no-matches").is_some());
    crate::tests::press(&mut input, "escape");
    assert_count(&mut input, "1 folder · 0 books shown");
    click(&mut input, "folder:Fiction/Volume One/Part/Empty");
    assert_count(&mut input, "0 books shown");
    assert!(input.debug_bounds("library-empty").is_some());

    fs::remove_dir(archive.root.join("Fiction/Volume One/Part/Empty")).unwrap();
    let next = reconcile(&archive.root);
    window
        .update(&mut input, |host, window, cx| {
            host.set_archive(
                Some((archive.clone(), Library::Ready(next))),
                Freshness::Current,
                window,
                cx,
            );
        })
        .unwrap();
    input.run_until_parked();
    assert_count(&mut input, "0 books shown");
    assert!(input.debug_bounds("library-empty").is_some());
    assert!(
        input
            .debug_bounds("tree:Fiction/Volume One/Part/Empty")
            .is_none()
    );
    let tree = a11y(&mut input);
    assert!(!tree.contains("Folder path"), "{tree}");
    assert!(!tree.contains("Back to Fiction/Volume One"), "{tree}");
    click(&mut input, "tree:Fiction/Volume One");
    assert_count(&mut input, "1 folder · 1 book shown");
    assert_eq!(titles_shown(window, &mut input), ["Replacement"]);
    crate::tests::press(&mut input, "alt-up");
    assert_count(&mut input, "1 folder · 1 book shown");
    assert_eq!(titles_shown(window, &mut input), ["Original"]);
    click(&mut input, "nav-folders");
    assert_count(&mut input, "4 folders shown");
}

/// Real EPUB series metadata and saved reading records drive the overview.
/// Presentation and searches remain independent of the Books collection.
#[gpui::test]
fn series_overview_keeps_scope_and_presentation_independent(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let archive = active(root.path());
    add(&archive.root, "one/a.epub", Some("series-star-a.epub"));
    add(&archive.root, "two/b.epub", Some("series-star-b.epub"));
    add(&archive.root, "moon.epub", Some("series-moon.epub"));
    add(&archive.root, "solo.epub", Some("original.epub"));
    let snapshot = reconcile(&archive.root);
    // Use the accepted catalog identity, not a filename-derived synthetic ID.
    let book_index = BookIndex::of_snapshot(&snapshot, |_| BookFacts::default());
    let first = book_index
        .books()
        .iter()
        .find(|book| book.path == Path::new("one/a.epub"))
        .unwrap();
    ReadingRecords::open(&archive.root)
        .unwrap()
        .set_manual_completion(first.id.as_str(), true)
        .unwrap();
    let (window, mut input) = library(cx, Some((archive, Library::Ready(snapshot))));
    input.simulate_resize(size(px(1280.), px(800.)));
    input.simulate_accessibility_activation();
    click(&mut input, "library-search");
    input.simulate_input("Original");
    assert_count(&mut input, "1 book shown");
    click(&mut input, "nav-series");
    assert_count(&mut input, "2 series shown");
    let library_top = bounds(&mut input, "nav-library").top();
    let series_top = bounds(&mut input, "nav-series").top();
    let favorites_top = bounds(&mut input, "nav-favorites").top();
    let folders_top = bounds(&mut input, "nav-folders").top();
    assert!(library_top < series_top && series_top < favorites_top && favorites_top < folders_top);
    let tree = input.update(|window, _| window.debug_a11y_tree_json().unwrap());
    assert!(tree.contains("Open Star Saga"));
    assert!(!tree.contains("Series card size"));
    assert!(tree.contains("2 volumes, 1 complete · 1 unread"));
    click(&mut input, "library-search");
    input.simulate_input("STAR");
    assert_count(&mut input, "1 series shown");
    window
        .update(&mut input, |host, _, cx| {
            host.set_presentation(
                Presentation {
                    series_view: BookView::List,
                    series_sort: SeriesSort::MostVolumes,
                    series_card_size: CardSize::Large,
                    ..grid()
                },
                cx,
            )
        })
        .unwrap();
    assert_count(&mut input, "1 series shown");
    click(&mut input, "series:star saga");
    input.run_until_parked();
    let tree = input.update(|window, _| window.debug_a11y_tree_json().unwrap());
    assert!(tree.contains("All series"));
    assert!(tree.contains("2 volumes · 1 complete · 1 unread"));
    assert!(tree.contains("Continue Series"));
    assert!(tree.contains("Completed"));
    assert!(tree.contains("Unread"));
    assert!(input.debug_bounds("book-0").is_some());
    assert!(input.debug_bounds("book-1").is_some());
    assert!(input.debug_bounds("library-search").is_none());
    let volume_before = bounds(&mut input, "book-0");
    click(&mut input, "book-0");
    assert_eq!(bounds(&mut input, "book-0"), volume_before);
    let tree = input.update(|window, _| window.debug_a11y_tree_json().unwrap());
    assert_eq!(tree.matches("\"selected\": true").count(), 1, "{tree}");
    crate::tests::press(&mut input, "escape");
    let tree = input.update(|window, _| window.debug_a11y_tree_json().unwrap());
    assert_eq!(tree.matches("\"selected\": true").count(), 0, "{tree}");
    click(&mut input, "series-back");
    assert_count(&mut input, "1 series shown");
    click(&mut input, "nav-library");
    assert_count(&mut input, "1 book shown");
    click(&mut input, "nav-series");
    assert_count(&mut input, "1 series shown");
    click(&mut input, "library-search");
    crate::tests::press(&mut input, "escape");
    assert_count(&mut input, "2 series shown");
    input.simulate_input("no such series");
    assert_count(&mut input, "0 series shown");
    assert!(input.debug_bounds("series-empty").is_some());
}

#[gpui::test]
fn grabbing_the_entering_drawer_keeps_its_edge_under_the_pointer(cx: &mut TestAppContext) {
    use gpui::{Modifiers, MouseButton, point};
    let (_root, _, mut input) = many_books(cx, 2, grid());
    input.update(|_, cx| cx.global_mut::<ui::Theme>().animate = true);
    click(&mut input, "book-0");
    let start = std::time::Instant::now();
    let edge = loop {
        let edge = bounds(&mut input, "resize-details").center();
        if edge.x < px(1260.) {
            break edge;
        }
        assert!(start.elapsed() < std::time::Duration::from_secs(2));
        input.update(|window, cx| window.simulate_next_frame(cx));
    };
    let left = MouseButton::Left;
    let m = Modifiers::none();
    input.simulate_mouse_down(edge, left, m);
    let moved = edge - point(px(24.), px(0.));
    input.simulate_mouse_move(moved, left, m);
    let handle = bounds(&mut input, "resize-details");
    assert!((handle.center().x - moved.x).abs() <= px(1.));
    assert!(px(1280.) - handle.left() < *ui::layout::DETAILS_WIDTHS.start());
    input.simulate_mouse_up(moved, left, m);
    cx.read_global(|choices: &DetailsChoices, _| assert!(choices.widths.is_empty()));
    input.update(|window, cx| {
        cx.global_mut::<ui::Theme>().animate = false;
        window.refresh();
    });
    assert_eq!(bounds(&mut input, "book-details").size.width, px(336.));
}

#[gpui::test]
fn releasing_an_entering_drawer_above_minimum_resumes_the_slide(cx: &mut TestAppContext) {
    use gpui::{Modifiers, MouseButton};
    let (_root, _, mut input) = many_books(
        cx,
        2,
        Presentation {
            details_width: 480,
            ..grid()
        },
    );
    input.update(|_, cx| cx.global_mut::<ui::Theme>().animate = true);
    click(&mut input, "book-0");
    let start = std::time::Instant::now();
    let edge = loop {
        let handle = bounds(&mut input, "resize-details");
        if px(1280.) - handle.left() >= *ui::layout::DETAILS_WIDTHS.start() {
            break handle.center();
        }
        assert!(start.elapsed() < std::time::Duration::from_secs(2));
        input.update(|window, cx| window.simulate_next_frame(cx));
    };
    input.simulate_mouse_down(edge, MouseButton::Left, Modifiers::none());
    let held = bounds(&mut input, "book-details");
    assert_eq!(held.size.width, px(480.));
    assert!(held.left() > px(800.));
    input.simulate_mouse_up(edge, MouseButton::Left, Modifiers::none());
    let released = bounds(&mut input, "book-details");
    assert!(released.left() <= held.left() && released.left() > px(800.));
    cx.read_global(|choices: &DetailsChoices, _| assert!(choices.widths.is_empty()));
}

#[gpui::test]
fn a_book_can_reopen_details_during_the_exit(cx: &mut TestAppContext) {
    let (_root, _, mut input) = many_books(cx, 2, grid());
    click(&mut input, "book-0");
    let open = bounds(&mut input, "book-details");
    let close = input.update(|window, cx| window.focused(cx).unwrap());
    input.update(|_, cx| cx.global_mut::<ui::Theme>().animate = true);
    crate::tests::press(&mut input, "escape");
    assert!(!input.update(|window, _| close.is_focused(window)));
    let departing = bounds(&mut input, "book-details");
    assert!(departing.left() < open.right());
    click(&mut input, "book-0");
    assert!(input.update(|window, _| close.is_focused(window)));
    assert!(bounds(&mut input, "book-details").left() < open.right());
    input.update(|window, cx| {
        cx.global_mut::<ui::Theme>().animate = false;
        window.refresh();
    });
    assert_eq!(bounds(&mut input, "book-details"), open);
    crate::tests::press(&mut input, "escape");
    assert!(input.debug_bounds("book-details").is_none());
}

#[gpui::test]
fn book_details_slide_back_to_the_right_on_dismissal(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let archive = active(root.path());
    add(&archive.root, "first.epub", Some("original.epub"));
    let ready = Library::Ready(reconcile(&archive.root));
    let (_, mut input) = library(cx, Some((archive, ready)));
    click(&mut input, "book-0");
    let open = bounds(&mut input, "book-details");
    input.update(|_, cx| cx.global_mut::<ui::Theme>().animate = true);
    crate::tests::press(&mut input, "escape");
    let start = std::time::Instant::now();
    let mut slid = false;
    while let Some(panel) = input.debug_bounds("book-details") {
        assert_eq!(panel.size, open.size);
        slid |= panel.left() > open.left() && panel.left() < open.right();
        assert!(start.elapsed() < std::time::Duration::from_secs(2));
        input.update(|window, cx| window.simulate_next_frame(cx));
        input.run_until_parked();
    }
    assert!(slid, "the drawer should slide right before disappearing");
}

/// Book inspection must preserve collection geometry and show only the
/// selected book's accepted metadata and current reading record.
#[gpui::test]
fn book_details_keep_collection_geometry_and_selected_identity(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let archive = active(root.path());
    add(&archive.root, "first.epub", Some("original.epub"));
    add(&archive.root, "second.epub", Some("other-publication.epub"));
    let snapshot = reconcile(&archive.root);
    let (_, first) = snapshot
        .scan
        .books
        .iter()
        .zip(&snapshot.present)
        .find(|(book, _)| book.path == Path::new("first.epub"))
        .unwrap();
    record_progress(&archive.root, &first.id, "first.epub");
    let (window, mut input) = library(cx, Some((archive.clone(), Library::Ready(snapshot))));
    input.simulate_resize(size(px(1280.), px(800.)));
    input.simulate_accessibility_activation();
    input.run_until_parked();
    let view = library_view(window, &mut input);
    let first_position = input.update(|_, cx| {
        let books = view.read(cx).shown_books().unwrap();
        books
            .result
            .books
            .iter()
            .position(|&at| books.index.books()[at].path == Path::new("first.epub"))
            .unwrap()
    });
    let (first, second) = if first_position == 0 {
        ("book-0", "book-1")
    } else {
        ("book-1", "book-0")
    };
    let before = bounds(&mut input, first);
    let origin = input.update(|_, cx| {
        let library = view.read(cx);
        let books = library.shown_books().unwrap();
        let id = &books.index.books()[books.result.books[first_position]].id;
        library.items[id].focus.clone()
    });
    click(&mut input, first);
    assert_eq!(bounds(&mut input, first), before);
    let tree = input.update(|window, _| window.debug_a11y_tree_json().unwrap());
    assert_eq!(tree.matches("\"selected\": true").count(), 2, "{tree}");
    assert!(tree.contains("Reading · 34%"), "{tree}");
    assert!(tree.contains("first.epub"));
    assert!(tree.contains("\"value\": \"File\""), "{tree}");
    assert!(tree.contains("\"value\": \"Last opened\""), "{tree}");
    // The real EPUB has an identifier and language. Advanced metadata
    // belongs in the editor, not the ordinary Book Details surface.
    assert!(!tree.contains("urn:archeion:c6"), "{tree}");
    assert!(!tree.contains("\"label\": \"Language\""), "{tree}");
    crate::tests::press(&mut input, "escape");
    assert!(input.debug_bounds("book-details").is_none());
    input.update(|window, cx| {
        assert!(origin.is_focused(window));
        assert!(!view.read(cx).modality.indicates(&origin, window));
    });
    let tree = input.update(|window, _| window.debug_a11y_tree_json().unwrap());
    assert_eq!(tree.matches("\"selected\": true").count(), 0, "{tree}");
    // Keyboard activation from the restored item must still work, and its
    // focus indicator must return after the keyboard-opened drawer closes.
    crate::tests::press(&mut input, "enter");
    assert!(input.debug_bounds("book-details").is_some());
    crate::tests::press(&mut input, "escape");
    input.update(|window, cx| {
        assert!(origin.is_focused(window));
        assert!(view.read(cx).modality.indicates(&origin, window));
    });
    // A pointer click inside the occluding drawer also switches modality.
    // Closing it by mouse must not leave the restored card ring visible.
    crate::tests::press(&mut input, "enter");
    click(&mut input, "drawer-close");
    assert!(input.debug_bounds("book-details").is_none());
    input.update(|window, cx| {
        assert!(origin.is_focused(window));
        assert!(!view.read(cx).modality.indicates(&origin, window));
    });
    click(&mut input, second);
    let tree = input.update(|window, _| window.debug_a11y_tree_json().unwrap());
    assert_eq!(tree.matches("\"selected\": true").count(), 1, "{tree}");
    assert!(tree.contains("second.epub"));
    assert!(tree.contains("Unread"));
    assert!(!tree.contains("Reading · 34%"));
    crate::tests::press(&mut input, "escape");
    window
        .update(&mut input, |host, _, cx| {
            host.set_presentation(
                Presentation {
                    details_pinned: true,
                    ..grid()
                },
                cx,
            )
        })
        .unwrap();
    input.simulate_resize(size(px(1440.), px(800.)));
    input.run_until_parked();
    click(&mut input, "select-books");
    click(&mut input, "selection-all");
    let tree = input.update(|window, _| window.debug_a11y_tree_json().unwrap());
    assert!(tree.contains("2 books selected"), "{tree}");
    assert!(input.debug_bounds("details-completion").is_none());
    click(&mut input, second);
    let tree = input.update(|window, _| window.debug_a11y_tree_json().unwrap());
    assert!(tree.contains("Reading · 34%"), "{tree}");
    assert!(tree.contains("first.epub"), "{tree}");
    assert_eq!(selected_titles(window, &mut input), ["Original"]);
    click(&mut input, "selection-done");
    assert!(input.debug_bounds("details-preview-inspect").is_some());
    window
        .update(&mut input, |host, _, cx| host.set_presentation(grid(), cx))
        .unwrap();
    input.simulate_resize(size(px(1280.), px(800.)));
    input.run_until_parked();
    fs::remove_file(archive.root.join("second.epub")).unwrap();
    window
        .update(&mut input, |host, window, cx| {
            host.set_archive(
                Some((archive.clone(), Library::Ready(reconcile(&archive.root)))),
                Freshness::Current,
                window,
                cx,
            );
        })
        .unwrap();
    input.run_until_parked();
    // Catalog reconciliation may order a missing title differently. Use
    // its accepted identity, not its former position, to choose the row.
    let missing_position = input.update(|_, cx| {
        let books = view.read(cx).shown_books().unwrap();
        books
            .result
            .books
            .iter()
            .position(|&at| books.index.books()[at].path == Path::new("second.epub"))
            .unwrap()
    });
    click(
        &mut input,
        if missing_position == 0 {
            "book-0"
        } else {
            "book-1"
        },
    );
    let tree = input.update(|window, _| window.debug_a11y_tree_json().unwrap());
    assert_eq!(tree.matches("\"selected\": true").count(), 1, "{tree}");
    assert!(tree.contains("Book file missing"));
    assert!(!tree.contains("Continue reading"));
    window
        .update(&mut input, |host, window, cx| {
            host.set_archive(None, Freshness::Current, window, cx);
        })
        .unwrap();
    input.run_until_parked();
    assert!(input.debug_bounds("book-details").is_none());
}

/// Native actions must update the same durable record without moving its
/// saved position on completion or losing unrelated state on reset.
#[gpui::test]
fn reading_actions_preserve_position_and_update_favorites(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let archive = active(root.path());
    add(&archive.root, "book.epub", Some("original.epub"));
    let snapshot = reconcile(&archive.root);
    let id = snapshot.present[0].id.clone();
    let records = record_progress(&archive.root, &id, "book.epub");
    let before = records.read(id.as_str()).unwrap().unwrap();
    let (window, mut input) = presented_library(
        cx,
        Some((archive.clone(), Library::Ready(snapshot))),
        Presentation {
            show_continue_reading: false,
            ..list()
        },
    );
    input.simulate_resize(size(px(1280.), px(800.)));
    input.simulate_accessibility_activation();
    input.run_until_parked();
    let row = bounds(&mut input, "book-0");
    let favorite = bounds(&mut input, "favorite-book");
    // A real invalid record rejects the edit, without a false active heart.
    let record = fs::read_dir(archive.root.join(".archeion-native/records"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| {
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("reading-")
        })
        .unwrap();
    let saved = fs::read(&record).unwrap();
    fs::write(&record, b"damaged").unwrap();
    click(&mut input, "favorite-book");
    let tree = input.update(|window, _| window.debug_a11y_tree_json().unwrap());
    assert!(tree.contains("Reading change not saved"), "{tree}");
    assert_eq!(fs::read(&record).unwrap(), b"damaged");
    assert!(input.debug_bounds("book-details").is_none());
    fs::write(record, saved).unwrap();
    click(&mut input, "favorite-book");
    assert!(records.read(id.as_str()).unwrap().unwrap().is_favorite);
    assert_eq!(bounds(&mut input, "book-0"), row);
    assert_eq!(bounds(&mut input, "favorite-book"), favorite);
    assert!(input.debug_bounds("book-details").is_none());
    click(&mut input, "nav-favorites");
    click(&mut input, "book-0");
    click(&mut input, "details-completion");
    let completed = records.read(id.as_str()).unwrap().unwrap();
    assert!(completed.manually_marked_read);
    assert_eq!(completed.position, before.position);
    assert_eq!(completed.progress, before.progress);
    let tree = input.update(|window, _| window.debug_a11y_tree_json().unwrap());
    assert!(tree.contains("Completed · 100%"), "{tree}");
    click(&mut input, "details-completion");
    let undone = records.read(id.as_str()).unwrap().unwrap();
    assert!(!undone.manually_marked_read);
    assert_eq!(undone.position, before.position);
    assert_eq!(undone.progress, before.progress);
    click(&mut input, "details-clear-progress");
    click(&mut input, "cancel-clear-progress");
    assert_eq!(records.read(id.as_str()).unwrap().unwrap(), undone);
    click(&mut input, "details-clear-progress");
    click(&mut input, "confirm-clear-progress");
    let reset = ReadingRecords::open(&archive.root)
        .unwrap()
        .read(id.as_str())
        .unwrap()
        .unwrap();
    assert!(reset.position.is_none());
    assert!(reset.progress.is_none());
    assert!(!reset.manually_marked_read);
    assert!(reset.is_favorite);
    assert_eq!(reset.last_opened_at_ms, before.last_opened_at_ms);
    assert!(input.debug_bounds("book-details").is_some());
    click(&mut input, "details-favorite");
    assert!(!records.read(id.as_str()).unwrap().unwrap().is_favorite);
    assert!(input.debug_bounds("book-details").is_some());
    crate::tests::press(&mut input, "escape");
    assert!(input.debug_bounds("library-no-favorites").is_some());
    // Returning to Library must show the same book, not stale Favorites membership.
    click(&mut input, "nav-library");
    assert!(input.debug_bounds("book-0").is_some());
    let view = library_view(window, &mut input);
    assert!(input.update(|_, cx| {
        !view.read(cx).shown_books().unwrap().index.books()[0]
            .facts
            .favorite
    }));
}

/// A cover action is independent of inspection, including a cancelled press.
#[gpui::test]
fn reading_actions_grid_favorite_does_not_activate_cover(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let archive = active(root.path());
    add(&archive.root, "book.epub", Some("original.epub"));
    let snapshot = reconcile(&archive.root);
    let id = snapshot.present[0].id.clone();
    let records = record_progress(&archive.root, &id, "book.epub");
    let (_, mut input) = presented_library(
        cx,
        Some((archive, Library::Ready(snapshot))),
        Presentation {
            show_continue_reading: false,
            ..grid()
        },
    );
    input.simulate_resize(size(px(1280.), px(800.)));
    input.simulate_accessibility_activation();
    input.run_until_parked();
    let cover = bounds(&mut input, "book-cover-0");
    let favorite = bounds(&mut input, "favorite-book");
    let left = gpui::MouseButton::Left;
    let modifiers = gpui::Modifiers::none();
    input.simulate_mouse_move(favorite.center(), None, modifiers);
    input.simulate_mouse_down(favorite.center(), left, modifiers);
    input.simulate_mouse_move(cover.center(), left, modifiers);
    input.simulate_mouse_up(cover.center(), left, modifiers);
    input.run_until_parked();
    assert!(!records.read(id.as_str()).unwrap().unwrap().is_favorite);
    assert!(input.debug_bounds("book-details").is_none());

    input.simulate_mouse_move(favorite.center(), None, modifiers);
    click(&mut input, "favorite-book");
    assert!(records.read(id.as_str()).unwrap().unwrap().is_favorite);
    assert!(input.debug_bounds("book-details").is_none());
    assert_eq!(bounds(&mut input, "favorite-book"), favorite);
    assert_eq!(bounds(&mut input, "book-cover-0"), cover);

    // A later press in the same slot removes the saved favorite, without
    // consuming the ordinary cover's independent inspection action.
    click(&mut input, "favorite-book");
    assert!(!records.read(id.as_str()).unwrap().unwrap().is_favorite);
    assert!(input.debug_bounds("book-details").is_none());
    input.simulate_click(cover.center(), modifiers);
    input.run_until_parked();
    assert!(input.debug_bounds("book-details").is_some());
}

/// The inspected book remains identifiable in List without changing row geometry.
#[gpui::test]
fn book_details_marks_the_inspected_list_row_without_reflow(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let archive = active(root.path());
    add(&archive.root, "first.epub", Some("original.epub"));
    add(&archive.root, "second.epub", Some("other-publication.epub"));
    let snapshot = reconcile(&archive.root);
    let (window, mut input) =
        presented_library(cx, Some((archive, Library::Ready(snapshot))), list());
    input.simulate_resize(size(px(1280.), px(800.)));
    input.simulate_accessibility_activation();
    input.run_until_parked();
    let view = library_view(window, &mut input);
    let first_position = input.update(|_, cx| {
        let books = view.read(cx).shown_books().unwrap();
        books
            .result
            .books
            .iter()
            .position(|&at| books.index.books()[at].path == Path::new("first.epub"))
            .unwrap()
    });
    let selector = if first_position == 0 {
        "book-0"
    } else {
        "book-1"
    };
    let before = bounds(&mut input, selector);
    click(&mut input, selector);
    assert_eq!(bounds(&mut input, selector), before);
    let tree = input.update(|window, _| window.debug_a11y_tree_json().unwrap());
    assert_eq!(tree.matches("\"selected\": true").count(), 1, "{tree}");
    crate::tests::press(&mut input, "escape");
    let tree = input.update(|window, _| window.debug_a11y_tree_json().unwrap());
    assert_eq!(tree.matches("\"selected\": true").count(), 0, "{tree}");
}

/// The same selected book survives pinning and temporary fallback. Only a
/// dock consumes workspace width, and a cancelled resize never saves a width.
#[gpui::test]
fn details_pin_resize_and_narrow_fallback(cx: &mut TestAppContext) {
    use gpui::{Modifiers, MouseButton, point};
    let root = tempfile::tempdir().unwrap();
    let archive = active(root.path());
    add(&archive.root, "first.epub", Some("original.epub"));
    let (_, mut input) = library(
        cx,
        Some((archive.clone(), Library::Ready(reconcile(&archive.root)))),
    );
    input.simulate_resize(size(px(1440.), px(800.)));
    input.simulate_accessibility_activation();
    let workspace = bounds(&mut input, "library-workspace");
    click(&mut input, "book-0");
    assert_eq!(bounds(&mut input, "library-workspace"), workspace);
    click(&mut input, "pin-details");
    let dock = bounds(&mut input, "book-details");
    assert_eq!(dock.size.width, px(336.));
    assert_eq!(
        bounds(&mut input, "library-workspace").size.width,
        workspace.size.width - dock.size.width
    );
    let start = bounds(&mut input, "resize-details").center();
    let m = Modifiers::none();
    let left = MouseButton::Left;
    let wider = start - point(px(40.), px(0.));
    input.simulate_mouse_down(start, left, m);
    input.simulate_mouse_move(wider, left, m);
    assert_eq!(bounds(&mut input, "book-details").size.width, px(376.));
    cx.read_global(|choices: &DetailsChoices, _| assert!(choices.widths.is_empty()));
    crate::tests::press(&mut input, "escape");
    input.simulate_mouse_up(wider, left, m);
    assert_eq!(bounds(&mut input, "book-details").size.width, px(336.));
    input.simulate_mouse_down(start, left, m);
    input.simulate_mouse_move(wider, left, m);
    input.simulate_mouse_up(wider, left, m);
    assert_eq!(bounds(&mut input, "book-details").size.width, px(376.));
    click(&mut input, "resize-details");
    crate::tests::press(&mut input, "left");
    assert_eq!(bounds(&mut input, "book-details").size.width, px(384.));
    input.simulate_resize(size(px(1000.), px(800.)));
    let narrow = bounds(&mut input, "library-workspace");
    assert_eq!(
        narrow.size.width + bounds(&mut input, "library-sidebar").size.width,
        px(1000.)
    );
    assert_eq!(bounds(&mut input, "book-details").size.width, px(384.));
    let tree = input.update(|window, _| window.debug_a11y_tree_json().unwrap());
    assert!(tree.contains("first.epub"), "{tree}");
    assert!(tree.contains("Unpin book details"));
    input.simulate_resize(size(px(1440.), px(800.)));
    assert_eq!(
        bounds(&mut input, "library-workspace").size.width,
        workspace.size.width - px(384.)
    );
    click(&mut input, "pin-details");
    assert_eq!(bounds(&mut input, "library-workspace"), workspace);
    assert_eq!(bounds(&mut input, "book-details").size.width, px(384.));
    click(&mut input, "pin-details");
    click(&mut input, "nav-favorites");
    let tree = input.update(|window, _| window.debug_a11y_tree_json().unwrap());
    assert!(
        tree.contains("Select a book to see its description"),
        "{tree}"
    );
    assert!(input.debug_bounds("details-read").is_none());
    click(&mut input, "pin-details");
    assert!(input.debug_bounds("book-details").is_none());
    assert_eq!(bounds(&mut input, "library-workspace"), workspace);
    cx.read_global(|choices: &DetailsChoices, _| {
        assert_eq!(choices.pins, [true, false, true, false]);
        assert_eq!(choices.widths, [376, 384]);
    });
}

fn filter_archive(
    cx: &mut TestAppContext,
    presentation: Presentation,
) -> (
    tempfile::TempDir,
    WindowHandle<HostWindow>,
    VisualTestContext,
) {
    let root = tempfile::tempdir().unwrap();
    let archive = active(root.path());
    add(&archive.root, "one/a.epub", Some("series-star-a.epub"));
    add(&archive.root, "two/b.epub", Some("series-star-b.epub"));
    add(&archive.root, "moon.epub", Some("series-moon.epub"));
    add(&archive.root, "solo.epub", Some("original.epub"));
    let snapshot = reconcile(&archive.root);
    let book_index = BookIndex::of_snapshot(&snapshot, |_| BookFacts::default());
    let first = book_index
        .books()
        .iter()
        .find(|book| book.path == Path::new("one/a.epub"))
        .unwrap();
    ReadingRecords::open(&archive.root)
        .unwrap()
        .set_manual_completion(first.id.as_str(), true)
        .unwrap();
    let (window, mut input) =
        presented_library(cx, Some((archive, Library::Ready(snapshot))), presentation);
    input.simulate_resize(size(px(1280.), px(800.)));
    input.simulate_accessibility_activation();
    input.run_until_parked();
    (root, window, input)
}

fn last_filters(input: &mut VisualTestContext) -> BookFilters {
    input.update(|_, cx| cx.global::<QueryChoices>().filters.last().unwrap().clone())
}

/// Apply what the view asked the host to save, as the host does once the
/// preference is accepted.
fn present_filters(
    window: WindowHandle<HostWindow>,
    input: &mut VisualTestContext,
    filters: BookFilters,
) {
    let view = library_view(window, input);
    let current = input.update(|_, cx| view.read(cx).presentation.clone());
    window
        .update(input, |host, _, cx| {
            host.set_presentation(Presentation { filters, ..current }, cx)
        })
        .unwrap();
    input.run_until_parked();
}

fn a11y(input: &mut VisualTestContext) -> String {
    input.run_until_parked();
    input.update(|window, _| window.debug_a11y_tree_json().unwrap())
}

/// The real filter controls narrow results, their count and select-all from
/// one accepted result. Values combine with OR within a category and AND
/// across categories; each token removes only its own value (LIB-008).
#[gpui::test]
fn filters_narrow_results_count_and_selection_together(cx: &mut TestAppContext) {
    let (_root, window, mut input) = filter_archive(cx, grid());
    assert_count(&mut input, "4 books shown");
    let sort = bounds(&mut input, "library-sort");
    let row = bounds(&mut input, "library-count").top();

    // Pressing the open panel's trigger closes it rather than reopening it.
    click(&mut input, "library-filters");
    assert!(input.debug_bounds("filter-series").is_some());
    click(&mut input, "library-filters");
    assert!(input.debug_bounds("filter-series").is_none());
    click(&mut input, "library-filters");
    input.update(|window, cx| window.simulate_next_frame(cx));
    assert!(a11y(&mut input).contains("Library filters"));
    // The panel opens on its first control; the series select lists the
    // archive's own values after "Any".
    crate::tests::press(&mut input, "enter");
    assert!(a11y(&mut input).contains("Star Saga"));
    crate::tests::press(&mut input, "end");
    crate::tests::press(&mut input, "enter");
    let star = last_filters(&mut input);
    assert_eq!(star.series, ["Star Saga"]);
    // Choosing inside the nested select keeps the panel open.
    assert!(input.debug_bounds("filter-series").is_some());
    present_filters(window, &mut input, star);
    assert_count(&mut input, "2 books shown");
    assert!(a11y(&mut input).contains("Filter library, 1 active"));

    click(&mut input, "filter-completed");
    let completed = last_filters(&mut input);
    assert_eq!(completed.statuses, [ReadingStatus::Completed]);
    present_filters(window, &mut input, completed.clone());
    assert_eq!(titles_shown(window, &mut input).len(), 1);
    assert_count(&mut input, "1 book shown");
    // A second status widens the same category.
    click(&mut input, "filter-unread");
    let widened = last_filters(&mut input);
    present_filters(window, &mut input, widened);
    assert_count(&mut input, "2 books shown");
    present_filters(window, &mut input, completed);
    crate::tests::press(&mut input, "escape");
    assert!(input.debug_bounds("filter-series").is_none());
    let view = library_view(window, &mut input);
    input.update(|window, cx| {
        let library = view.read(cx);
        let trigger = &library.filter_focus.trigger;
        assert!(trigger.is_focused(window));
        assert!(!library.modality.indicates(trigger, window));
    });

    // The controls row keeps its place; tokens follow below it.
    assert_eq!(bounds(&mut input, "library-sort"), sort);
    assert_eq!(bounds(&mut input, "library-count").top(), row);
    let tree = a11y(&mut input);
    assert!(tree.contains("Remove Series: Star Saga filter"));
    assert!(tree.contains("Remove Completed filter"));
    assert!(
        bounds(&mut input, "filter-token-0").top() > bounds(&mut input, "library-count").bottom()
    );

    // Select-all covers the filtered result, and clearing filters keeps the
    // selected identities.
    click(&mut input, "select-books");
    click(&mut input, "selection-all");
    assert_eq!(input.update(|_, cx| view.read(cx).selected.len()), 1);

    // Removing the status token keeps the series filter.
    let token = bounds(&mut input, "filter-token-1");
    input.simulate_click(
        gpui::point(token.right() - px(12.), token.center().y),
        gpui::Modifiers::none(),
    );
    input.run_until_parked();
    let series_only = last_filters(&mut input);
    assert_eq!(
        (
            series_only.series.as_slice(),
            series_only.statuses.as_slice()
        ),
        (["Star Saga".to_owned()].as_slice(), [].as_slice())
    );

    // Filters that match nothing explain themselves and offer the way back.
    present_filters(
        window,
        &mut input,
        BookFilters {
            series: vec!["Moon Tales".into()],
            statuses: vec![ReadingStatus::Completed],
            ..BookFilters::default()
        },
    );
    assert_count(&mut input, "0 books shown");
    assert!(input.debug_bounds("library-no-filter-matches").is_some());
    click(&mut input, "clear-library-filters");
    assert_eq!(last_filters(&mut input), BookFilters::default());
    present_filters(window, &mut input, BookFilters::default());
    assert_count(&mut input, "4 books shown");
    assert!(input.debug_bounds("library-filter-tokens").is_none());
    assert_eq!(input.update(|_, cx| view.read(cx).selected.len()), 1);
}

/// The sort select saves the Books sort. An in-progress-only view starts on
/// Recently opened without saving it, and the Series overview and detail use
/// neither the Books sort nor its filters (LIB-009).
#[gpui::test]
fn the_books_sort_and_filters_follow_their_scopes(cx: &mut TestAppContext) {
    let (_root, window, mut input) = filter_archive(cx, grid());
    click(&mut input, "library-sort");
    crate::tests::press(&mut input, "down");
    crate::tests::press(&mut input, "enter");
    assert_eq!(
        input.update(|_, cx| cx.global::<QueryChoices>().sorts.clone()),
        [BookSort::Author]
    );

    let in_progress = BookFilters {
        statuses: vec![ReadingStatus::InProgress],
        ..BookFilters::default()
    };
    present_filters(window, &mut input, in_progress);
    let view = library_view(window, &mut input);
    let (shown, query) = input.update(|_, cx| {
        let view = view.read(cx);
        (view.books_sort(), view.query(cx).sort)
    });
    assert_eq!(
        (shown, query),
        (BookSort::RecentlyOpened, BookSort::RecentlyOpened)
    );
    assert_eq!(
        input.update(|_, cx| cx.global::<QueryChoices>().sorts.len()),
        1,
        "the default is not saved"
    );

    // Favorites shares the Books controls; Series does not show them, and its
    // detail keeps every volume despite a filter that excludes them.
    present_filters(
        window,
        &mut input,
        BookFilters {
            series: vec!["Moon Tales".into()],
            ..BookFilters::default()
        },
    );
    click(&mut input, "nav-favorites");
    assert!(input.debug_bounds("library-filters").is_some());
    assert!(input.debug_bounds("library-sort").is_some());
    click(&mut input, "nav-series");
    assert!(input.debug_bounds("library-filters").is_none());
    assert!(input.debug_bounds("library-sort").is_none());
    click(&mut input, "series:star saga");
    assert!(input.debug_bounds("book-1").is_some());
    assert!(input.debug_bounds("library-filters").is_none());
}

/// Selections the archive no longer offers are pruned and saved once the
/// archive has loaded completely, without a false empty state; an
/// incomplete scan keeps them (LIB-008).
#[gpui::test]
fn obsolete_filter_values_are_pruned_only_after_a_complete_scan(cx: &mut TestAppContext) {
    use domain::archive_scan::{IssueKind, ScanIssue};

    let gone = Presentation {
        filters: BookFilters {
            series: vec!["Gone".into(), "Star Saga".into()],
            ..BookFilters::default()
        },
        ..grid()
    };
    // After a failed write the host shows the saved filters again; the
    // prune must not retry the write on every result.
    let (_root, _window, mut input) = filter_archive(
        cx,
        Presentation {
            unsaved: true,
            ..gone.clone()
        },
    );
    assert_count(&mut input, "2 books shown");
    assert!(input.update(|_, cx| cx.global::<QueryChoices>().filters.is_empty()));

    let (_root, _window, mut input) = filter_archive(cx, gone.clone());
    assert_eq!(last_filters(&mut input).series, ["Star Saga"]);
    assert_count(&mut input, "2 books shown");
    assert!(input.debug_bounds("library-no-filter-matches").is_none());

    let root = tempfile::tempdir().unwrap();
    let archive = active(root.path());
    add(&archive.root, "moon.epub", Some("series-moon.epub"));
    let mut snapshot = reconcile(&archive.root);
    Arc::get_mut(&mut snapshot)
        .unwrap()
        .scan
        .issues
        .push(ScanIssue {
            path: "unavailable".into(),
            kind: IssueKind::Unreadable(io::ErrorKind::PermissionDenied),
        });
    let (_, mut input) = presented_library(cx, Some((archive, Library::Ready(snapshot))), gone);
    input.run_until_parked();
    assert!(input.update(|_, cx| cx.global::<QueryChoices>().filters.is_empty()));
}
