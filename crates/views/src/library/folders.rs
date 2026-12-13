//! Read-only Folders overview. Filesystem actions belong to Branch I.
use std::{collections::HashMap, ops::Range, path::PathBuf, sync::Arc};

use domain::{
    book_catalog::Reconciliation,
    book_query::{FolderEntry, FolderIndex},
    preferences::{CardSize, FolderSort, FolderView},
};
use gpui::{
    AnyElement, AppContext, Context, FontWeight, InteractiveElement, IntoElement, ParentElement,
    Pixels, Role, SharedString, StatefulInteractiveElement, Styled, Window, div,
    prelude::FluentBuilder, rems,
};
use ui::{
    Availability, ButtonVariant, Choice, Control, IconRole, Readiness, Scoped, Segment, Theme,
    TypeRole, TypeStyle, Typography,
};

use super::{Library, LibraryView, collection::Layout, collection_geometry, counted, page_padding};

#[derive(Clone)]
pub(super) struct Scope {
    snapshot: Arc<Reconciliation>,
    text: String,
    sort: FolderSort,
}

impl PartialEq for Scope {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.snapshot, &other.snapshot)
            && self.text == other.text
            && self.sort == other.sort
    }
}

pub(super) struct Folders {
    index: Arc<FolderIndex>,
    pub positions: Vec<usize>,
    by_path: HashMap<PathBuf, usize>,
}

impl Folders {
    pub(super) fn new(index: Arc<FolderIndex>, positions: Vec<usize>) -> Self {
        let by_path = positions
            .iter()
            .enumerate()
            .map(|(position, &at)| (index.entries()[at].path.clone(), position))
            .collect();
        Self {
            index,
            positions,
            by_path,
        }
    }
}

pub(super) type ResultState = Scoped<Scope, Arc<Folders>, std::convert::Infallible>;

pub(super) struct Anchor {
    result: Arc<Folders>,
    layout: Layout,
    offset: Pixels,
    first: Option<PathBuf>,
}

impl Anchor {
    pub(super) fn position(&self) -> super::route::Position {
        let folder = self.first.as_ref().and_then(|path| {
            let row = self.result.by_path.get(path)? / self.layout.columns;
            let within = (self.offset - self.layout.row_top(row)) / self.layout.item.height;
            Some((path.clone(), within))
        });
        super::route::Position {
            offset: self.offset,
            first: None,
            folder,
            series: None,
        }
    }
}

#[derive(Clone)]
pub(super) struct Item {
    pub(super) focus: gpui::FocusHandle,
    name: ui::Extent,
    path: ui::Extent,
}

impl LibraryView {
    pub(super) fn active_search(&self) -> &gpui::Entity<ui::TextInput> {
        if self.destination == super::Collection::Series {
            &self.series_search
        } else if self.folder_overview() {
            &self.folder_search
        } else {
            &self.search
        }
    }

    pub(super) fn request_folders(&mut self, cx: &mut Context<Self>) {
        let Some((snapshot, index)) =
            self.presented
                .as_ref()
                .and_then(|presented| match &presented.library {
                    Library::Ready(snapshot) => Some((snapshot.clone(), presented.index.clone())),
                    _ => None,
                })
        else {
            self.folders = Scoped::default();
            return;
        };
        let scope = Scope {
            snapshot,
            text: self.folder_search.read(cx).text().to_owned(),
            sort: self.presentation.folder_sort,
        };
        if self.folders.scope() == Some(&scope)
            && !matches!(self.folders.readiness(), Readiness::Idle)
        {
            return;
        }
        let query = scope.clone();
        let work = cx.background_spawn(async move {
            let index = index
                .folders
                .get_or_init(|| Arc::new(FolderIndex::of_snapshot(&query.snapshot)))
                .clone();
            let positions = index.query(&query.text, query.sort);
            Ok(Arc::new(Folders::new(index, positions)))
        });
        self.folders
            .load(scope, work, |view: &mut Self| &mut view.folders, cx);
    }

    pub(super) fn shown_folders(&self) -> Option<Arc<Folders>> {
        match self.folders.readiness() {
            Readiness::Ready(current) => Some(current.value.clone()),
            Readiness::Pending => {
                let (_, result) = self.folders.retained()?;
                (!result.positions.is_empty()).then(|| result.clone())
            }
            Readiness::Idle | Readiness::Failed(_) => None,
        }
    }

    pub(super) fn previous_folder_query(&self) -> bool {
        matches!(self.folders.readiness(), Readiness::Pending)
            && self.folders.retained().is_some_and(|(previous, _)| {
                self.folders.scope().is_some_and(|current| {
                    current.text != previous.text || current.sort != previous.sort
                })
            })
    }

    pub(super) fn render_folder_controls(
        &self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let sort = self.actions.choose_folder_sort;
        let view = self.actions.choose_folder_view;
        let m = &self.modality;
        let select = ui::select(
            Control {
                id: "folder-sort",
                label: "Sort folders".into(),
                description: None,
                focus: &self.focus.folder_sort,
                availability: Availability::Available,
            },
            [
                (FolderSort::Name, "Name"),
                (FolderSort::Path, "Path"),
                (FolderSort::MostBooks, "Most books"),
            ]
            .into_iter()
            .map(|(value, label)| Choice {
                value,
                label: label.into(),
                unavailable: None,
            })
            .collect(),
            &self.presentation.folder_sort,
            theme,
            m,
            window,
            cx,
            move |value, _, cx| sort(value, cx),
        )
        .debug_selector(|| "folder-sort".into())
        .min_w(rems(100. / 16.));
        let controls = div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_end()
            .gap_2()
            .min_w_0()
            .child(select);
        controls
            .child(
                ui::icon_segmented(
                    "folder-view",
                    "Folder view",
                    vec![
                        (
                            IconRole::GridView,
                            Segment {
                                id: "folder-view-cards",
                                value: FolderView::Cards,
                                label: "Cards".into(),
                                focus: &self.focus.grid_view,
                                unavailable: None,
                            },
                        ),
                        (
                            IconRole::ListView,
                            Segment {
                                id: "folder-view-list",
                                value: FolderView::List,
                                label: "List".into(),
                                focus: &self.focus.list_view,
                                unavailable: None,
                            },
                        ),
                    ],
                    self.presentation.folder_view,
                    theme,
                    m,
                    window,
                    move |value, _, cx| view(value, cx),
                )
                .debug_selector(|| "folder-view".into())
                .flex_none(),
            )
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_folders(
        &mut self,
        result: Option<Arc<Folders>>,
        width: Pixels,
        window_width: Pixels,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let region = div()
            .id("library-folders")
            .flex()
            .flex_col()
            .flex_auto()
            .flex_shrink_0();
        let Some(result) = result else {
            return ui::loading(
                region,
                &self.focus.owner,
                true,
                "Loading folders",
                theme,
                &self.modality,
            )
            .into_any_element();
        };
        let count = result.positions.len();
        let ready = matches!(self.folders.readiness(), Readiness::Ready(_));
        if count == 0 {
            self.folder_anchor = None;
            if self
                .folder_items
                .values()
                .any(|item| item.focus.is_focused(window))
            {
                let focus = self.folder_search.read(cx).focus_handle().clone();
                window.focus(&focus, cx);
            }
            self.folder_items.clear();
            self.restore = None;
            if self.presented.as_ref().is_some_and(|presented| matches!(&presented.library, Library::Ready(snapshot) if !snapshot.scan.issues.is_empty())) {
                return region.into_any_element();
            }
            let searching = !self.folder_search.read(cx).text().is_empty();
            let mut actions = Vec::new();
            if searching {
                let search = self.folder_search.downgrade();
                actions.push(
                    ui::button(
                        Control {
                            id: "clear-folder-search",
                            label: "Clear search".into(),
                            description: None,
                            focus: &self.focus.clear_search,
                            availability: Availability::Available,
                        },
                        ButtonVariant::Secondary,
                        theme,
                        &self.modality,
                        window,
                        move |window, cx| {
                            let _ = search.update(cx, |search, cx| search.clear(window, cx));
                        },
                    )
                    .debug_selector(|| "clear-folder-search".into())
                    .into_any_element(),
                );
            }
            return region
                .child(
                    ui::page_empty_state(
                        "folders-empty",
                        if searching {
                            "No folders found"
                        } else {
                            "No folders yet"
                        },
                        Some(if searching {
                            "No folder matches that search.".into()
                        } else {
                            "Folders from this library will appear here.".into()
                        }),
                        (!searching).then_some(IconRole::Folder),
                        actions,
                        theme,
                    )
                    .debug_selector(|| "folders-empty".into()),
                )
                .into_any_element();
        }
        let rem = window.rem_size();
        let header = self.header_height.get();
        let (inset, content_width) = collection_geometry(width, window_width, rem);
        let (_, bottom) = page_padding(window, theme.density);
        let layout = Layout::folders(
            self.presentation.folder_view,
            self.presentation.folder_card_size,
            content_width,
            theme.density,
            rem,
            header,
            bottom,
        );
        let viewport = self.modality.content_size(window).height;
        let current = self.page_scroll.offset();
        let restored = self.arrive(ready).map(|place| {
            place
                .folder
                .and_then(|(path, within)| {
                    let row = result.by_path.get(&path)? / layout.columns;
                    Some(layout.row_top(row) + layout.item.height * within)
                })
                .unwrap_or(place.offset)
        });
        let preserved = self.folder_anchor.as_ref().and_then(|anchor| {
            if anchor.offset != current
                || (Arc::ptr_eq(&anchor.result, &result) && anchor.layout == layout)
            {
                return None;
            }
            let path = anchor.first.as_ref()?;
            let before = anchor.result.by_path.get(path)? / anchor.layout.columns;
            let after = result.by_path.get(path)? / layout.columns;
            let within =
                (anchor.offset - anchor.layout.row_top(before)) / anchor.layout.item.height;
            Some(layout.row_top(after) + layout.item.height * within)
        });
        let offset = restored
            .or(preserved)
            .unwrap_or(current)
            .clamp(Pixels::ZERO, layout.max_offset(count, viewport));
        if offset != current {
            self.page_scroll.scroll_to(offset);
        }
        let drawn = layout.drawn(count, offset, viewport);
        let first = (offset >= layout.top).then(|| {
            let position = (layout.row_at(offset) * layout.columns).min(count - 1);
            result.index.entries()[result.positions[position]]
                .path
                .clone()
        });
        self.folder_anchor = Some(Anchor {
            result: result.clone(),
            layout,
            offset,
            first,
        });
        region
            .child(self.folder_rows(
                &result, &layout, drawn, inset, header, false, theme, window, cx,
            ))
            .into_any_element()
    }

    /// Compact child folders share the page's coordinates with the books below.
    /// The full extent is reserved, but only nearby rows and the focused item
    /// are built. The main collection owns scroll restoration and clamping.
    pub(super) fn child_folder_layout(
        &self,
        count: usize,
        has_books: bool,
        width: Pixels,
        theme: &Theme,
        window: &Window,
    ) -> (Layout, Pixels) {
        let rem = window.rem_size();
        let header = self.header_height.get();
        let heading = rems(28. / 16.).to_pixels(rem);
        let (_, bottom) = page_padding(window, theme.density);
        let mut layout = Layout::folders(
            FolderView::Cards,
            CardSize::Small,
            width,
            theme.density,
            rem,
            header,
            if has_books {
                heading + rems(12. / 16.).to_pixels(rem)
            } else {
                bottom
            },
        );
        layout.item.height = rems(66. / 16.).to_pixels(rem);
        layout.top += heading;
        (layout, layout.extent(count) - header)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_child_folders(
        &mut self,
        result: Arc<Folders>,
        layout: Layout,
        height: Pixels,
        inset: Pixels,
        has_books: bool,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let header = self.header_height.get();
        let rem = window.rem_size();
        let heading_height = rems(28. / 16.).to_pixels(rem);
        let drawn = layout.drawn(
            result.positions.len(),
            self.page_scroll.offset(),
            self.modality.content_size(window).height,
        );
        let heading = |id: &'static str, text: &'static str| {
            div()
                .absolute()
                .left(inset)
                .w(layout.span())
                .h(heading_height)
                .flex()
                .items_center()
                .id(id)
                .role(Role::Heading)
                .aria_level(2)
                .aria_label(text)
                .typography(TypeRole::Body.style(), theme)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.colors.text_strong)
                .child(text)
        };
        div()
            .id("child-folder-section")
            .relative()
            .flex_none()
            .w_full()
            .h(height)
            .child(
                heading("child-folders-heading", "Folders")
                    .top(layout.top - header - heading_height),
            )
            .child(self.folder_rows(
                &result, &layout, drawn, inset, header, true, theme, window, cx,
            ))
            .when(has_books, |section| {
                section.child(heading("child-books-heading", "Books").bottom(gpui::px(0.)))
            })
            .into_any_element()
    }

    pub(super) fn clear_child_folder_items(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .folder_items
            .values()
            .any(|item| item.focus.is_focused(window))
        {
            window.focus(&self.search.read(cx).focus_handle().clone(), cx);
        }
        self.folder_items.clear();
    }

    #[allow(clippy::too_many_arguments)]
    fn folder_rows(
        &mut self,
        result: &Folders,
        layout: &Layout,
        drawn: Range<usize>,
        inset: Pixels,
        header: Pixels,
        compact: bool,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let cards = compact || self.presentation.folder_view == FolderView::Cards;
        let size = self.presentation.folder_card_size;
        let count = result.positions.len();
        let visible = drawn.start * layout.columns..(drawn.end * layout.columns).min(count);
        let focused = self
            .folder_items
            .iter()
            .find(|(_, item)| item.focus.is_focused(window))
            .map(|(path, _)| result.by_path.get(path).copied());
        if matches!(focused, Some(None)) {
            let focus = self.active_search().read(cx).focus_handle().clone();
            window.focus(&focus, cx);
        }
        let away = focused
            .flatten()
            .filter(|position| !visible.contains(position));
        self.folder_items.retain(|path, item| {
            result
                .by_path
                .get(path)
                .is_some_and(|position| visible.contains(position) || item.focus.is_focused(window))
        });
        let mut entry = |position: usize| {
            let folder = &result.index.entries()[result.positions[position]];
            let item = self
                .folder_items
                .entry(folder.path.clone())
                .or_insert_with(|| Item {
                    focus: cx.focus_handle().tab_stop(true),
                    name: ui::Extent::default(),
                    path: ui::Extent::default(),
                });
            let path = folder.path.clone();
            let view = cx.weak_entity();
            let activate = move |window: &mut Window, cx: &mut gpui::App| {
                let _ = view.update(cx, |view, cx| {
                    view.open_folder(Some(path.clone()), window, cx)
                });
            };
            let accessible = activate.clone();
            let menu = ui::Menu {
                label: format!("Actions for {}", folder.display_path).into(),
                groups: vec![vec![
                    ui::MenuItem::new("open-folder", "Open folder", activate.clone())
                        .icon(ui::IconRole::FolderOpen),
                ]],
            };
            let target = div()
                .id(SharedString::from(format!(
                    "folder:{}",
                    folder.display_path
                )))
                .flex_none()
                .child(
                    folder_item(
                        folder,
                        item,
                        layout,
                        size,
                        cards,
                        compact,
                        theme,
                        &self.modality,
                        window,
                    )
                    .role(Role::Button)
                    .cursor_pointer()
                    .on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        activate(window, cx);
                    })
                    .on_a11y_action(
                        gpui::AccessibleAction::Click,
                        self.modality.guard(&item.focus, move |_, window, cx| {
                            accessible(window, cx);
                        }),
                    ),
                );
            ui::context_menu(target, &item.focus, menu, theme, &self.modality, window, cx)
                .into_any_element()
        };
        let mut rows = Vec::with_capacity(drawn.len());
        for row in drawn.clone() {
            let start = row * layout.columns;
            let end = (start + layout.columns).min(count);
            rows.push(
                div()
                    .flex()
                    .flex_none()
                    .h(layout.item.height)
                    .gap(layout.gap.width)
                    .children((start..end).map(&mut entry)),
            );
        }
        let away = away.map(|position| {
            #[allow(clippy::cast_precision_loss)]
            let column = (position % layout.columns) as f32;
            div()
                .absolute()
                .top(layout.row_top(position / layout.columns) - header)
                .left(inset + (layout.item.width + layout.gap.width) * column)
                .child(entry(position))
        });
        div()
            .relative()
            .flex_none()
            .w_full()
            .h(layout.extent(count) - header)
            .child(
                div()
                    .id("folder-list")
                    .role(Role::List)
                    .aria_label("Folders")
                    .absolute()
                    .left(inset)
                    .top(layout.row_top(drawn.start) - header)
                    .w(layout.span())
                    .flex()
                    .flex_col()
                    .gap(layout.gap.height)
                    .children(rows),
            )
            .children(away)
            .into_any_element()
    }
}

#[allow(clippy::too_many_arguments)]
fn folder_item(
    folder: &FolderEntry,
    item: &Item,
    layout: &Layout,
    size: CardSize,
    cards: bool,
    compact: bool,
    theme: &Theme,
    modality: &ui::FocusModality,
    window: &Window,
) -> gpui::Stateful<gpui::Div> {
    let c = &theme.colors;
    // Match the legacy folder-card tint over the workspace, not the recessed panel.
    let (card_fill, card_line) = if c.contrast {
        (c.surface, c.line)
    } else {
        (c.text_strong.opacity(0.018), c.divider)
    };
    let count = if folder.complete {
        counted(folder.book_count)
    } else {
        format!("{} known", counted(folder.book_count))
    };
    let icon = div()
        .flex()
        .flex_none()
        .size(rems(30. / 16.))
        .items_center()
        .justify_center()
        .bg(c.accent_soft)
        .rounded(ui::layout::radius::CONTROL)
        .child(
            ui::icon(IconRole::Folder, theme)
                .size(rems(if cards { 22. / 16. } else { 19. / 16. }))
                .text_color(c.accent),
        );
    let icon = if cards || compact {
        let side = rems(30. / 16.).to_pixels(window.rem_size());
        let delta = modality.card_inset(&item.focus, theme, window, gpui::size(side, side));
        div().relative().flex_none().size(side).child(
            icon.absolute()
                .left(delta.width)
                .top(delta.height)
                .size(side - delta.width * 2.),
        )
    } else {
        icon
    };
    let title_style = TypeStyle {
        weight: FontWeight::SEMIBOLD,
        ..TypeRole::Body.style()
    };
    let path_style = TypeRole::Caption.style();
    let show_path = !compact && folder.name != folder.display_path;
    let mut clipped = Vec::new();
    if item.name.clips(&folder.name, title_style, theme, window) {
        clipped.push(folder.name.clone().into());
    }
    if show_path
        && item
            .path
            .clips(&folder.display_path, path_style, theme, window)
    {
        clipped.push(folder.display_path.clone().into());
    }
    let copy = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .gap(rems(3. / 16.))
        .child(
            item.name.track(
                div()
                    .truncate()
                    .typography(title_style, theme)
                    .text_color(c.text_strong)
                    .child(folder.name.clone()),
            ),
        )
        .when(show_path, |copy| {
            copy.child(
                item.path.track(
                    div()
                        .truncate()
                        .typography(path_style, theme)
                        .text_color(c.muted)
                        .child(folder.display_path.clone()),
                ),
            )
        });
    let count_label = div()
        .flex_none()
        .typography(TypeRole::Meta.style(), theme)
        .text_color(c.muted)
        .child(count.clone());
    let entry = ui::collection_item(
        Control {
            id: "folder-item",
            label: folder.name.clone().into(),
            description: None,
            focus: &item.focus,
            availability: Availability::Available,
        },
        Some(format!("{}, {count}", folder.display_path).into()),
        false,
        clipped,
        ui::layout::radius::CONTROL.to_pixels(window.rem_size()),
        theme,
        modality,
        window,
    )
    .debug_selector({
        let path = folder.display_path.clone();
        move || format!("folder:{path}")
    })
    .flex()
    .flex_none()
    .w(layout.item.width)
    .h(layout.item.height)
    .min_w_0();
    if compact {
        entry
            .items_center()
            .gap_3()
            .px(rems(12. / 16.))
            .rounded(ui::layout::radius::CARD)
            .border(ui::layout::BORDER)
            .border_color(card_line)
            .bg(card_fill)
            .hover({
                let fill = c.hover;
                move |style| style.bg(fill)
            })
            .active({
                let fill = c.pressed;
                move |style| style.bg(fill)
            })
            .child(icon)
            .child(copy.child(count_label))
    } else if cards {
        let inset = match size {
            CardSize::Small => 13.,
            CardSize::Medium => 17.,
            CardSize::Large => 21.,
        };
        entry
            .flex_col()
            .justify_between()
            .p(rems(inset / 16.))
            .rounded(ui::layout::radius::CARD)
            .border(ui::layout::BORDER)
            .border_color(card_line)
            .bg(card_fill)
            .hover({
                let fill = c.hover;
                let line = c.line;
                move |style| style.bg(fill).border_color(line)
            })
            .active({
                let fill = c.pressed;
                move |style| style.bg(fill)
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .min_w_0()
                    .gap_3()
                    .child(icon)
                    .child(copy),
            )
            .child(count_label)
    } else {
        entry
            .items_center()
            .gap_3()
            .px(rems(10. / 16.))
            .border_b(ui::layout::BORDER)
            .border_color(c.line)
            .hover({
                let fill = c.hover;
                move |style| style.bg(fill)
            })
            .active({
                let fill = c.pressed;
                move |style| style.bg(fill)
            })
            .child(icon)
            .child(copy)
            .child(count_label)
    }
}
