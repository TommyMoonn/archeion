//! The Library: the main window's archive navigation and its Books
//! collection (DLIB-001, LAY-002).
//!
//! The host owns reconciliation and publishes the archive with one of the
//! [`Library`] states, so a count or an empty result is never shown before
//! the archive's accepted snapshot exists (STATE-008, STATE-050). This view
//! presents that snapshot read-only; H extends it with queries, covers,
//! selection and the remaining navigation.

use std::{cmp::Ordering, path::Path, sync::Arc};

use domain::{
    archive_scan::Inspection,
    book_catalog::{Absence, Reconciliation},
};
use gpui::{
    AnyElement, App, Context, FocusHandle, InteractiveElement, IntoElement, ParentElement, Pixels,
    Render, Role, SharedString, StatefulInteractiveElement, Styled, Window, WindowControlArea, div,
    prelude::FluentBuilder, px, rems,
};
use ui::{
    Availability, ButtonVariant, Control, FocusModality, IconRole, Scroll, Theme, Tone, TypeRole,
    Typography,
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

/// One book as the Books list shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct BookRow {
    pub(crate) title: SharedString,
    pub(crate) author: Option<SharedString>,
    /// Where the book is, relative to the archive's folder.
    pub(crate) file: SharedString,
    pub(crate) state: BookState,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BookState {
    Available,
    /// The file is there but is not a usable EPUB or could not be read.
    Unreadable,
    /// The archive no longer has the book where it was.
    Missing,
    /// The book's folder or file could not be examined, so it may still
    /// exist.
    Unchecked,
}

impl BookState {
    /// The row's flag, which is also part of its accessible description.
    fn flag(self) -> Option<&'static str> {
        match self {
            Self::Available => None,
            Self::Unreadable => Some("Can't be read"),
            Self::Missing => Some("Missing"),
            Self::Unchecked => Some("Not checked"),
        }
    }
}

/// The books of an accepted snapshot, present and absent, by title. The
/// title falls back to the file's name when the package names none.
pub(crate) fn book_rows(snapshot: &Reconciliation) -> Vec<BookRow> {
    let present = snapshot.scan.books.iter().map(|book| {
        let (metadata, state) = match &book.inspection {
            Inspection::Metadata(metadata) => (
                Some((&metadata.title, &metadata.author)),
                BookState::Available,
            ),
            Inspection::Invalid(_) | Inspection::Unreadable(_) => (None, BookState::Unreadable),
        };
        let (title, author) = metadata.unzip();
        row(
            &book.path,
            title.and_then(Option::as_deref),
            author.and_then(Option::as_deref),
            state,
        )
    });
    let absent = snapshot.absent.iter().map(|book| {
        let state = match book.absence {
            Absence::Missing | Absence::Replaced => BookState::Missing,
            Absence::Unavailable => BookState::Unchecked,
        };
        row(
            &book.path,
            book.title.as_deref(),
            book.author.as_deref(),
            state,
        )
    });
    let mut rows: Vec<(String, BookRow)> = present
        .chain(absent)
        .map(|row| (row.title.to_lowercase(), row))
        .collect();
    rows.sort_by(|(a, first), (b, second)| match a.cmp(b) {
        Ordering::Equal => first.file.cmp(&second.file),
        order => order,
    });
    rows.into_iter().map(|(_, row)| row).collect()
}

fn row(path: &Path, title: Option<&str>, author: Option<&str>, state: BookState) -> BookRow {
    let named = |text: Option<&str>| {
        text.map(str::trim)
            .filter(|text| !text.is_empty())
            .map(|text| SharedString::from(text.to_owned()))
    };
    let stem = path
        .file_stem()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned();
    BookRow {
        title: named(title).unwrap_or_else(|| stem.into()),
        author: named(author),
        file: path.display().to_string().into(),
        state,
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
    /// The Books list of a ready snapshot, derived once when it arrives.
    rows: Arc<[BookRow]>,
}

pub struct LibraryView {
    presented: Option<Presented>,
    freshness: Freshness,
    actions: LibraryActions,
    modality: FocusModality,
    focus: Focus,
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
    /// The Books list, which takes focus so the keyboard can scroll it.
    books: FocusHandle,
}

impl LibraryView {
    pub fn new(
        archive: Option<(ActiveArchive, Library)>,
        freshness: Freshness,
        actions: LibraryActions,
        modality: &FocusModality,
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
            books: stop(),
            owner: cx.focus_handle(),
        };
        let mut view = Self {
            presented: None,
            freshness,
            actions,
            modality: modality.clone(),
            focus,
            books_scroll: Scroll::default(),
            state_scroll: Scroll::default(),
        };
        view.present(archive);
        view
    }

    /// Presents the active archive with its Library. The two change
    /// together, so a name never shows over another archive's books
    /// (ST-002). A new snapshot of the same archive keeps the list's scroll
    /// position; another archive starts at the top.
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
            self.present(archive);
        }
        cx.notify();
    }

    fn present(&mut self, archive: Option<(ActiveArchive, Library)>) {
        self.presented = archive.map(|(archive, library)| {
            let rows = match &library {
                Library::Ready(snapshot) => book_rows(snapshot).into(),
                Library::Pending | Library::Failed(_) => Arc::from([]),
            };
            Presented {
                archive,
                library,
                rows,
            }
        });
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

    fn render_sidebar(&self, width: Pixels, theme: &Theme, window: &Window) -> AnyElement {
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
        // name appears with the archive's Library, never before it, in a
        // slot that keeps its height (STATE-008).
        let name = self
            .presented
            .as_ref()
            .filter(|presented| !matches!(presented.library, Library::Pending))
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
        div()
            .id("library")
            .flex()
            .size_full()
            .bg(theme.colors.canvas)
            .child(self.render_sidebar(sidebar, &theme, window))
            .child(self.render_workspace(workspace, &theme, window))
    }
}

impl LibraryView {
    /// The Books destination: its header with the count and the rescan
    /// action, then the list or the state that stands in for it. The header
    /// keeps its geometry in every state (DLIB-004, LAY-006).
    fn render_workspace(&self, width: Pixels, theme: &Theme, window: &Window) -> AnyElement {
        let c = &theme.colors;
        let m = &self.modality;
        let ready = self
            .presented
            .as_ref()
            .and_then(|presented| match &presented.library {
                Library::Ready(snapshot) => Some((presented, snapshot)),
                _ => None,
            });
        let count = ready.map(|(presented, _)| counted(presented.rows.len()));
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
        } else if ready.is_some_and(|(_, snapshot)| !snapshot.scan.issues.is_empty()) {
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
        let header = div()
            .id("library-header")
            .debug_selector(|| "library-header".into())
            .flex()
            .flex_col()
            .flex_none()
            .gap_1()
            .px_6()
            .pt_5()
            .pb_3()
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap_4()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .id("library-heading")
                                    .role(Role::Heading)
                                    .aria_level(1)
                                    .aria_label("Library")
                                    .typography(TypeRole::PageTitle.style(), theme)
                                    .text_color(c.text_strong)
                                    .child("Library"),
                            )
                            .child(
                                // The count's slot keeps its height before the
                                // snapshot is ready (STATE-008).
                                div()
                                    .min_h(rems(
                                        TypeRole::Meta.style().size.0
                                            * TypeRole::Meta.style().line_height,
                                    ))
                                    .typography(TypeRole::Meta.style(), theme)
                                    .text_color(c.muted)
                                    .children(
                                        count.map(|count| gpui::text!(id = "library-count", count)),
                                    ),
                            ),
                    )
                    .child(div().flex_none().child(rescan)),
            )
            .child(ui::status_line("library-status", status, theme));
        let body = self.render_books(width, theme, window);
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

    /// The list, or the empty, pending or failed state in its place. The
    /// workspace's one wait is its loading owner (STATE-008, STATE-012,
    /// STATE-033, STATE-038).
    fn render_books(&self, width: Pixels, theme: &Theme, window: &Window) -> AnyElement {
        let m = &self.modality;
        let region = div()
            .id("library-books")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .border_t(ui::layout::BORDER)
            .border_color(theme.colors.quiet_divider);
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
        let region = match &presented.library {
            Library::Pending => region,
            Library::Failed(problem) => region.child(ui::failure_state(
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
            Library::Ready(snapshot)
                if presented.rows.is_empty() && snapshot.scan.issues.is_empty() =>
            {
                region.child(ui::empty_state(
                    "library-empty",
                    "No books in this archive",
                    Some("Add EPUB files to the archive's folder.".into()),
                    Some(IconRole::Book),
                    Vec::new(),
                    &self.state_scroll,
                    theme,
                    m,
                ))
            }
            Library::Ready(_) => region.child(self.render_list(&presented.rows, width, theme, window)),
        };
        ui::loading(
            region,
            &self.focus.owner,
            matches!(presented.library, Library::Pending),
            presented.archive.name.clone(),
            theme,
            m,
        )
        .into_any_element()
    }

    fn render_list(
        &self,
        rows: &[BookRow],
        width: Pixels,
        theme: &Theme,
        window: &Window,
    ) -> AnyElement {
        let c = &theme.colors;
        let m = &self.modality;
        let file_column = width >= FILE_COLUMN_WORKSPACE;
        // Every row reserves the flag column when any row has a flag, so
        // the file column stays aligned down the list.
        let flagged = rows.iter().any(|book| book.state.flag().is_some());
        let title = TypeRole::Body.style();
        let detail = TypeRole::Meta.style();
        let items = rows.iter().enumerate().map(|(index, book)| {
            let flag = book.state.flag();
            let description: Option<SharedString> = {
                let parts: Vec<&str> = [book.author.as_deref(), Some(&*book.file), flag]
                    .into_iter()
                    .flatten()
                    .collect();
                (!parts.is_empty()).then(|| parts.join(". ").into())
            };
            div()
                .id(("book", index))
                .debug_selector(move || format!("book-{index}"))
                .role(Role::ListItem)
                .aria_label(book.title.clone())
                .when_some(description, |row, description| {
                    row.aria_description(description)
                })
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
                                .text_color(if book.state == BookState::Available {
                                    c.text_strong
                                } else {
                                    c.muted
                                })
                                .child(book.title.clone()),
                        )
                        .child(
                            div()
                                .truncate()
                                .typography(detail, theme)
                                .text_color(c.muted)
                                .child(
                                    book.author
                                        .clone()
                                        .unwrap_or_else(|| "Unknown author".into()),
                                ),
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
                            .child(book.file.clone()),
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
