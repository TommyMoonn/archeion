//! Series overview and detail composition; the domain owns volume decisions.
use super::{
    Collection, Library, LibraryView,
    collection::{Layout, cover},
    collection_geometry, page_padding, route,
};
use domain::{
    book_catalog::Reconciliation,
    book_query::{BookIndex, SeriesEntry, SeriesIndex, SeriesTarget},
    preferences::{BookView, CardSize, SeriesSort},
};
use gpui::{
    AnyElement, AppContext, Context, FontWeight, InteractiveElement, IntoElement, ParentElement,
    Pixels, Role, SharedString, StatefulInteractiveElement, Styled, Window, div,
    prelude::FluentBuilder, rems, size,
};
use std::{collections::HashMap, io, sync::Arc};
use ui::{
    Availability, ButtonVariant, Choice, Control, IconRole, Readiness, Scoped, Segment, Theme,
    TypeRole, TypeStyle, Typography,
};

#[derive(Clone)]
pub(super) struct Scope {
    snapshot: Arc<Reconciliation>,
    text: String,
    sort: SeriesSort,
    reading_revision: u64,
}
impl PartialEq for Scope {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.snapshot, &other.snapshot)
            && self.text == other.text
            && self.sort == other.sort
            && self.reading_revision == other.reading_revision
    }
}
pub(super) struct Series {
    index: Arc<SeriesIndex>,
    books: Arc<BookIndex>,
    pub positions: Vec<usize>,
    by_key: HashMap<String, usize>,
}
pub(super) type ResultState = Scoped<Scope, Arc<Series>, Arc<io::Error>>;
pub(super) struct Item {
    focus: gpui::FocusHandle,
    title: ui::Extent,
    status: ui::Extent,
}
pub(super) struct Anchor {
    result: Arc<Series>,
    layout: Layout,
    offset: Pixels,
    first: Option<String>,
}
impl Anchor {
    pub(super) fn position(&self) -> route::Position {
        let series = self.first.as_ref().and_then(|key| {
            let row = self.result.by_key.get(key)? / self.layout.columns;
            Some((
                key.clone(),
                (self.offset - self.layout.row_top(row)) / self.layout.item.height,
            ))
        });
        route::Position {
            offset: self.offset,
            series,
            ..Default::default()
        }
    }
}
impl LibraryView {
    pub(super) fn request_series(&mut self, cx: &mut Context<Self>) {
        if self.destination != Collection::Series {
            return;
        }
        let Some((snapshot, index, root)) =
            self.presented
                .as_ref()
                .and_then(|presented| match &presented.library {
                    Library::Ready(snapshot) => Some((
                        snapshot.clone(),
                        presented.index.clone(),
                        presented.archive.root.clone(),
                    )),
                    _ => None,
                })
        else {
            self.series = Scoped::default();
            return;
        };
        let scope = Scope {
            snapshot,
            text: self.series_search.read(cx).text().to_owned(),
            sort: self.presentation.series_sort,
            reading_revision: self.reading_revision,
        };
        if self.series.scope() == Some(&scope)
            && !matches!(self.series.readiness(), Readiness::Idle)
        {
            return;
        }
        let query = scope.clone();
        let work = cx.background_spawn(async move {
            let books = index
                .books
                .get_or_init(|| {
                    Arc::new(BookIndex::read_snapshot(
                        &query.snapshot,
                        &root,
                        &index.retired,
                    ))
                })
                .clone();
            let index = index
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
            let positions = index.query(&query.text, query.sort);
            let by_key = positions
                .iter()
                .enumerate()
                .map(|(position, &at)| (index.entries()[at].key.clone(), position))
                .collect();
            Ok(Arc::new(Series {
                index,
                books,
                positions,
                by_key,
            }))
        });
        self.series
            .load(scope, work, |view: &mut Self| &mut view.series, cx);
    }
    pub(super) fn shown_series(&self) -> Option<Arc<Series>> {
        match self.series.readiness() {
            Readiness::Ready(current) => Some(current.value.clone()),
            Readiness::Pending => self
                .series
                .retained()
                .and_then(|(_, result)| (!result.positions.is_empty()).then(|| result.clone())),
            Readiness::Failed(_) => self.series.retained().and_then(|(previous, result)| {
                self.series
                    .scope()
                    .filter(|current| {
                        current.text == previous.text && current.sort == previous.sort
                    })
                    .and_then(|_| (!result.positions.is_empty()).then(|| result.clone()))
            }),
            _ => None,
        }
    }
    pub(super) fn previous_series_query(&self) -> bool {
        matches!(self.series.readiness(), Readiness::Pending)
            && self.series.retained().is_some_and(|(previous, _)| {
                self.series.scope().is_some_and(|current| {
                    current.text != previous.text || current.sort != previous.sort
                })
            })
    }
    fn open_series(&mut self, key: String, window: &mut Window, cx: &mut Context<Self>) {
        let Readiness::Ready(current) = self.series.readiness() else {
            return;
        };
        let Some(&position) = current.value.by_key.get(&key) else {
            return;
        };
        let name = current.value.index.entries()[current.value.positions[position]]
            .name
            .clone();
        self.series_selected = Some((key, name));
        self.series_books = Scoped::default();
        self.navigate(Collection::SeriesDetail, cx);
        self.enter(route::Position::default());
        window.focus(&self.focus.series_back, cx);
    }
    pub(super) fn render_series_back(
        &self,
        theme: &Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let view = cx.weak_entity();
        ui::icon_label_button(
            Control {
                id: "series-back",
                label: "All series".into(),
                description: None,
                focus: &self.focus.series_back,
                availability: Availability::Available,
            },
            ButtonVariant::Ghost,
            IconRole::Back,
            theme,
            &self.modality,
            window,
            move |window, cx| {
                let _ = view.update(cx, |view, cx| {
                    let origin = view.series_selected.as_ref().map(|(key, _)| key.clone());
                    view.navigate(Collection::Series, cx);
                    view.series_return_focus = origin;
                    window.focus(&view.series_search.read(cx).focus_handle().clone(), cx);
                });
            },
        )
        .debug_selector(|| "series-back".into())
        .justify_start()
        .gap(rems(7. / 16.))
        .px(rems(9. / 16.))
        .typography(TypeRole::Meta.style(), theme)
        .into_any_element()
    }
    pub(super) fn render_series_continue(
        &self,
        entry: Option<&SeriesEntry>,
        theme: &Theme,
        window: &Window,
    ) -> AnyElement {
        let current = matches!(self.series_books.readiness(), Readiness::Ready(_));
        let (reason, description) = match entry.map(|entry| &entry.continuation) {
            _ if matches!(self.series_books.readiness(), Readiness::Failed(_)) => {
                ("Could not load current series information.", None)
            }
            _ if !current => ("Series information is being updated.", None),
            Some(SeriesTarget::Eligible(id)) => {
                let title = self.shown_books().and_then(|books| {
                    let entry = books.series_entry()?;
                    let volume = entry.target_volume(id)?;
                    Some(books.index.books()[volume.at].title.clone())
                });
                (
                    "Reading is not available in the native Library yet.",
                    title.map(|title| format!("Next to read: {title}")),
                )
            }
            Some(SeriesTarget::Ambiguous) => (
                "Volume order is uncertain. Inspect the volumes below.",
                None,
            ),
            Some(SeriesTarget::Unavailable) => ("The continuation volume is unavailable.", None),
            Some(SeriesTarget::NoTarget) => ("There are no unread or in-progress volumes.", None),
            None => ("This series is unavailable.", None),
        };
        ui::icon_label_button(
            Control {
                id: "series-continue",
                label: "Continue Series".into(),
                description: None,
                focus: &self.focus.series_continue,
                availability: Availability::Blocked(reason),
            },
            ButtonVariant::Primary,
            IconRole::Play,
            theme,
            &self.modality,
            window,
            |_, _| {},
        )
        .when_some(description, |button, description| {
            button.aria_description(format!("{description}. {reason}"))
        })
        .debug_selector(|| "series-continue".into())
        .flex_none()
        .into_any_element()
    }

    pub(super) fn render_series_hints(entry: &SeriesEntry, theme: &Theme) -> Vec<AnyElement> {
        [
            ("Possible gaps", &entry.gap_hints),
            ("Repeated volumes", &entry.repeated_hints),
        ]
        .into_iter()
        .filter(|(_, hints)| !hints.is_empty())
        .map(|(label, hints)| {
            // Keep advisory text compact even for pathological metadata; the
            // complete volume list remains available for inspection.
            let mut copy = hints
                .iter()
                .take(3)
                .cloned()
                .collect::<Vec<_>>()
                .join(" · ");
            if hints.len() > 3 {
                copy.push_str(&format!(" · {} more", hints.len() - 3));
            }
            div()
                .flex()
                .items_start()
                .gap_2()
                .typography(TypeRole::Meta.style(), theme)
                .text_color(theme.colors.muted)
                .child(
                    ui::icon(IconRole::Warning, theme)
                        .size(rems(14. / 16.))
                        .text_color(theme.colors.accent),
                )
                .child(div().flex_1().min_w_0().child(format!("{label}: {copy}")))
                .into_any_element()
        })
        .collect()
    }

    pub(super) fn render_series_controls(
        &self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let sort = self.actions.choose_series_sort;
        let view = self.actions.choose_series_view;
        let m = &self.modality;
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_end()
            .gap_2()
            .min_w_0()
            .child(
                ui::select(
                    Control {
                        id: "series-sort",
                        label: "Sort series".into(),
                        description: None,
                        focus: &self.focus.series_sort,
                        availability: Availability::Available,
                    },
                    [
                        (SeriesSort::Title, "Title"),
                        (SeriesSort::RecentlyOpened, "Recently opened"),
                        (SeriesSort::MostVolumes, "Most volumes"),
                    ]
                    .into_iter()
                    .map(|(value, label)| Choice {
                        value,
                        label: label.into(),
                        unavailable: None,
                    })
                    .collect(),
                    &self.presentation.series_sort,
                    theme,
                    m,
                    window,
                    cx,
                    move |value, _, cx| sort(value, cx),
                )
                .debug_selector(|| "series-sort".into())
                .min_w(rems(140. / 16.)),
            )
            .child(
                ui::icon_segmented(
                    "series-view",
                    "Series view",
                    vec![
                        (
                            IconRole::GridView,
                            Segment {
                                id: "series-view-grid",
                                value: BookView::Grid,
                                label: "Grid".into(),
                                focus: &self.focus.grid_view,
                                unavailable: None,
                            },
                        ),
                        (
                            IconRole::ListView,
                            Segment {
                                id: "series-view-list",
                                value: BookView::List,
                                label: "List".into(),
                                focus: &self.focus.list_view,
                                unavailable: None,
                            },
                        ),
                    ],
                    self.presentation.series_view,
                    theme,
                    m,
                    window,
                    move |value, _, cx| view(value, cx),
                )
                .debug_selector(|| "series-view".into())
                .flex_none(),
            )
            .into_any_element()
    }
    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_series(
        &mut self,
        result: Option<Arc<Series>>,
        width: Pixels,
        window_width: Pixels,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let region = div()
            .id("library-series")
            .flex()
            .flex_col()
            .flex_auto()
            .flex_shrink_0();
        let Some(result) = result else {
            if matches!(self.series.readiness(), Readiness::Failed(_)) {
                return region
                    .child(ui::page_failure_state(
                        "series-failure",
                        "Could not load series",
                        Some("Rescan the archive to try again.".into()),
                        Vec::new(),
                        theme,
                    ))
                    .into_any_element();
            }
            return ui::loading(
                region,
                &self.focus.owner,
                true,
                "Loading series",
                theme,
                &self.modality,
            )
            .into_any_element();
        };
        let count = result.positions.len();
        let ready = matches!(self.series.readiness(), Readiness::Ready(_));
        if count == 0 {
            self.series_anchor = None;
            if self
                .series_items
                .values()
                .any(|item| item.focus.is_focused(window))
            {
                window.focus(&self.series_search.read(cx).focus_handle().clone(), cx);
            }
            self.series_items.clear();
            self.restore = None;
            self.page_scroll.scroll_to(Pixels::ZERO);
            if self.presented.as_ref().is_some_and(|presented| matches!(&presented.library, Library::Ready(snapshot) if !snapshot.scan.issues.is_empty())) { return region.into_any_element(); }
            let searching = !result.index.entries().is_empty();
            let actions = if searching {
                let search = self.series_search.downgrade();
                vec![
                    ui::button(
                        Control {
                            id: "clear-series-search",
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
                    .debug_selector(|| "clear-series-search".into())
                    .into_any_element(),
                ]
            } else {
                Vec::new()
            };
            return region
                .child(
                    ui::page_empty_state(
                        "series-empty",
                        if searching {
                            "No matching series"
                        } else {
                            "No series metadata"
                        },
                        Some(if searching {
                            "Try another series name.".into()
                        } else {
                            "Add series metadata to EPUBs to group their volumes here.".into()
                        }),
                        (!searching).then_some(IconRole::Series),
                        actions,
                        theme,
                    )
                    .debug_selector(|| "series-empty".into()),
                )
                .into_any_element();
        }
        let header = self.header_height.get();
        let rem = window.rem_size();
        let (inset, content_width) = collection_geometry(width, window_width, rem);
        let (_, bottom) = page_padding(window, theme.density);
        let layout = Layout::series(
            self.presentation.series_view,
            self.presentation.series_card_size,
            content_width,
            theme.density,
            rem,
            header,
            bottom,
        );
        let viewport = self.modality.content_size(window).height;
        let current = self.page_scroll.offset();
        let restore = |place: route::Position| {
            place
                .series
                .and_then(|(key, within)| {
                    result.by_key.get(&key).map(|position| {
                        layout.row_top(*position / layout.columns) + layout.item.height * within
                    })
                })
                .unwrap_or(place.offset)
        };
        let restored = self.arrive(ready).map(restore);
        let preserved = self
            .series_anchor
            .as_ref()
            .filter(|anchor| {
                anchor.offset == current
                    && (!Arc::ptr_eq(&anchor.result, &result) || anchor.layout != layout)
            })
            .map(|anchor| restore(anchor.position()));
        let offset = restored
            .or(preserved)
            .unwrap_or(current)
            .clamp(Pixels::ZERO, layout.max_offset(count, viewport));
        if offset != current {
            self.page_scroll.scroll_to(offset);
        }
        let drawn = layout.drawn(count, offset, viewport);
        let first = (offset >= layout.top).then(|| {
            result.index.entries()
                [result.positions[(layout.row_at(offset) * layout.columns).min(count - 1)]]
            .key
            .clone()
        });
        self.series_anchor = Some(Anchor {
            result: result.clone(),
            layout,
            offset,
            first,
        });
        let visible = drawn.start * layout.columns..(drawn.end * layout.columns).min(count);
        let focused = self
            .series_items
            .iter()
            .find(|(_, item)| item.focus.is_focused(window))
            .map(|(key, _)| result.by_key.get(key).copied());
        if matches!(focused, Some(None)) {
            window.focus(&self.series_search.read(cx).focus_handle().clone(), cx);
        }
        let away = focused
            .flatten()
            .filter(|position| !visible.contains(position));
        self.series_items.retain(|key, item| {
            result
                .by_key
                .get(key)
                .is_some_and(|position| visible.contains(position) || item.focus.is_focused(window))
        });
        self.covers.prioritize(visible.clone().map(|position| {
            &result.books.books()[result.index.entries()[result.positions[position]].representative]
        }));
        let card_size = if self.presentation.series_view == BookView::List {
            CardSize::Medium
        } else {
            self.presentation.series_card_size
        };
        let (cover_width, padding, gap) = match card_size {
            CardSize::Small => (58., 10., 12.),
            CardSize::Medium => (72., 13., 16.),
            CardSize::Large => (88., 16., 19.),
        };
        let mut entry = |position: usize| {
            let series = &result.index.entries()[result.positions[position]];
            let book = &result.books.books()[series.representative];
            let shown = self.covers.show(book);
            let item = self
                .series_items
                .entry(series.key.clone())
                .or_insert_with(|| Item {
                    focus: cx.focus_handle().tab_stop(true),
                    title: ui::Extent::default(),
                    status: ui::Extent::default(),
                });
            let status = series.status_label();
            let count = format!(
                "{} {}",
                series.volumes,
                if series.volumes == 1 {
                    "volume"
                } else {
                    "volumes"
                }
            );
            let title_style = TypeStyle {
                weight: FontWeight::SEMIBOLD,
                ..TypeRole::Body.style()
            };
            let status_style = TypeRole::Caption.style();
            let mut clipped = Vec::new();
            if item.title.clips(&series.name, title_style, theme, window) {
                clipped.push(series.name.clone().into());
            }
            if item.status.clips(&status, status_style, theme, window) {
                clipped.push(status.clone().into());
            }
            let key = series.key.clone();
            let view = cx.weak_entity();
            let activate = move |window: &mut Window, cx: &mut gpui::App| {
                let _ = view.update(cx, |view, cx| view.open_series(key.clone(), window, cx));
            };
            let accessible = activate.clone();
            let c = &theme.colors;
            let cover_width = rems(cover_width / 16.).to_pixels(rem);
            div()
                .id(SharedString::from(format!("series:{}", series.key)))
                .flex_none()
                .child(
                    ui::collection_item(
                        Control {
                            id: "series-item",
                            label: format!("Open {}", series.name).into(),
                            description: None,
                            focus: &item.focus,
                            availability: if ready {
                                Availability::Available
                            } else {
                                Availability::Unavailable("Updating series results.")
                            },
                        },
                        Some(format!("{count}, {status}").into()),
                        false,
                        clipped,
                        ui::layout::radius::CARD.to_pixels(rem),
                        theme,
                        &self.modality,
                        window,
                    )
                    .debug_selector({
                        let key = series.key.clone();
                        move || format!("series:{key}")
                    })
                    .role(Role::Button)
                    .when(ready, |item| item.cursor_pointer())
                    .flex()
                    .items_center()
                    .flex_none()
                    .w(layout.item.width)
                    .h(layout.item.height)
                    .min_w_0()
                    .p(rems(padding / 16.))
                    .gap(rems(gap / 16.))
                    .rounded(ui::layout::radius::CARD)
                    .border(ui::layout::BORDER)
                    .border_color(if c.contrast { c.line } else { c.divider })
                    .bg(c.tinted_surface(0.72))
                    .hover({
                        let fill = c.raised;
                        let border = c.line;
                        move |style| style.bg(fill).border_color(border)
                    })
                    .child({
                        let bounds = size(cover_width, cover_width * 1.5);
                        cover(
                            shown,
                            bounds,
                            self.modality.card_inset(&item.focus, theme, window, bounds),
                            ui::layout::radius::CONTROL,
                            rems(20. / 16.).to_pixels(rem),
                            None,
                            false,
                            theme,
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .gap_1()
                            .child(
                                item.title.track(
                                    div()
                                        .truncate()
                                        .typography(title_style, theme)
                                        .text_color(c.text_strong)
                                        .child(series.name.clone()),
                                ),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .typography(status_style, theme)
                                    .text_color(c.muted)
                                    .child(count),
                            )
                            .child(
                                item.status.track(
                                    div()
                                        .truncate()
                                        .typography(status_style, theme)
                                        .text_color(c.muted)
                                        .child(status),
                                ),
                            ),
                    )
                    .child(
                        ui::icon(IconRole::Next, theme)
                            .size(rems(14. / 16.))
                            .text_color(c.muted),
                    )
                    .on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        activate(window, cx);
                    })
                    .on_a11y_action(
                        gpui::AccessibleAction::Click,
                        self.modality
                            .guard(&item.focus, move |_, window, cx| accessible(window, cx)),
                    ),
                )
                .into_any_element()
        };
        let rows: Vec<_> = drawn
            .clone()
            .map(|row| {
                div()
                    .flex()
                    .flex_none()
                    .h(layout.item.height)
                    .gap(layout.gap.width)
                    .children(
                        (row * layout.columns..((row + 1) * layout.columns).min(count))
                            .map(&mut entry),
                    )
            })
            .collect();
        let away = away.map(|position| {
            #[allow(clippy::cast_precision_loss)]
            let column = (position % layout.columns) as f32;
            div()
                .absolute()
                .top(layout.row_top(position / layout.columns) - header)
                .left(inset + (layout.item.width + layout.gap.width) * column)
                .child(entry(position))
        });
        if ready
            && let Some(key) = self.series_return_focus.take()
            && self
                .series_search
                .read(cx)
                .focus_handle()
                .is_focused(window)
            && let Some(item) = self.series_items.get(&key)
        {
            window.focus(&item.focus, cx);
        }
        region
            .child(
                div()
                    .relative()
                    .flex_none()
                    .w_full()
                    .h(layout.extent(count) - header)
                    .child(
                        div()
                            .id("series-list")
                            .role(Role::List)
                            .aria_label("Series")
                            .absolute()
                            .left(inset)
                            .top(layout.row_top(drawn.start) - header)
                            .w(layout.span())
                            .flex()
                            .flex_col()
                            .gap(layout.gap.height)
                            .children(rows),
                    )
                    .children(away),
            )
            .into_any_element()
    }
}
