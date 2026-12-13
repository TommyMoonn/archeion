//! The Books collection in Grid and List: stable identity cards and rows,
//! drawn only for the part of the collection in and near view (LIB-004,
//! LIB-006, DLIB-007, DLIB-008, QLT-013).
//!
//! Every item of one layout has the same size, so the collection's extent,
//! the rows in view and the position of any book follow from the layout and
//! the scroll offset alone. The count and the scroll extent describe the
//! whole result; only the drawn rows exist as elements. Items keep their
//! focus and text measurements by book identity, never by position.

use std::{ops::Range, sync::Arc};

use domain::{
    book_query::{ContinueBook, IndexedBook, Presence, SeriesTarget, SeriesVolume, local_date},
    preferences::{BookView, CardSize, FolderView},
    reading_records::ReadingStatus,
};
use gpui::{
    AnyElement, BoxShadow, Context, Div, FontWeight, Hsla, InteractiveElement, IntoElement,
    ObjectFit, ParentElement, Pixels, Role, SharedString, Size, StatefulInteractiveElement, Styled,
    Window, div, point, prelude::FluentBuilder, px, relative, rems, size,
};
use ui::{
    Availability, Control, IconRole, Readiness, Theme, TypeRole, TypeStyle, Typography,
    layout::Density,
};

use super::{Books, Item, LibraryView, covers::Shown, flag, route::Position};

/// The reference minimum width of a grid card at each size.
fn card_min(size: CardSize) -> f32 {
    match size {
        CardSize::Small => 120.,
        CardSize::Medium => 150.,
        CardSize::Large => 190.,
    }
}

/// The text block under a card's cover: two title lines and an author line.
const CARD_COPY: f32 = 78.;
const CARD_COPY_TOP: f32 = 13.;
/// Space between a card's title and author, and a row's title and author.
const COPY_GAP: f32 = 5.;
/// Collection text uses a tighter line than ordinary body text.
const COPY_LINE: f32 = 1.4;
const ROW_COVER: f32 = 42.;
const ROW_INSET_BLOCK: f32 = 9.;
const ROW_INSET_INLINE: f32 = 10.;
const ROW_GAP: f32 = 16.;
/// The trailing area of a row that holds its selection mark.
const ROW_ACTIONS: f32 = 68.;
const ROW_TITLE_MIN: f32 = 180.;
const ROW_FILE_MIN: f32 = 150.;
/// The added-date column, wide and when the row drops its file column.
const ROW_DATE: f32 = 120.;
const ROW_DATE_STACKED: f32 = 110.;
/// The inset of a card's overlays from its cover edge.
const OVERLAY_INSET: f32 = 8.;
const PROGRESS_HEIGHT: f32 = 22.;
/// The window widths at or below which a row drops its file column, then
/// its date (the reference's stacked and narrow viewports).
pub(super) const STACKED_ROWS: Pixels = px(1100.);
pub(super) const NARROW_ROWS: Pixels = px(820.);

fn reference(pixels: f32, rem: Pixels) -> Pixels {
    rems(pixels / 16.).to_pixels(rem)
}

/// How the collection lays out at its width, presentation and density.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Layout {
    pub mode: BookView,
    /// Items in each row: one in List.
    pub columns: usize,
    pub item: Size<Pixels>,
    /// The space between columns and between rows.
    pub gap: Size<Pixels>,
    /// The space above the first row and below the last.
    pub top: Pixels,
    pub bottom: Pixels,
    section: Pixels,
    header: Pixels,
}

impl Layout {
    /// The layout of items across `width`, at the root text size `rem`. A
    /// grid fits as many columns of at least the card size as the width
    /// holds, and shares the rest among them, so cards stay proportional
    /// and never narrower than their size (LAY-014, DLIB-008).
    pub fn new(
        mode: BookView,
        card_size: CardSize,
        width: Pixels,
        density: Density,
        rem: Pixels,
    ) -> Self {
        let compact = density == Density::Compact;
        let top = density.content_inset().to_pixels(rem);
        match mode {
            BookView::Grid => {
                let gap = size(
                    reference(if compact { 18. } else { 20. }, rem),
                    reference(if compact { 22. } else { 28. }, rem),
                );
                let min = reference(card_min(card_size), rem);
                let fits = ((width + gap.width) / (min + gap.width)).floor();
                // At least one column; the count is small and non-negative.
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                let columns = fits.max(1.) as usize;
                #[allow(clippy::cast_precision_loss)]
                let card = ((width - gap.width * (columns as f32 - 1.)) / columns as f32).max(min);
                Self {
                    mode,
                    columns,
                    item: size(card, card * 1.5 + reference(CARD_COPY, rem)),
                    gap,
                    top,
                    section: Pixels::ZERO,
                    header: Pixels::ZERO,
                    bottom: reference(if compact { 28. } else { 32. }, rem),
                }
            }
            BookView::List => Self {
                mode,
                columns: 1,
                item: size(
                    width,
                    reference(ROW_COVER * 1.5 + ROW_INSET_BLOCK * 2., rem) + ui::layout::BORDER,
                ),
                gap: size(Pixels::ZERO, Pixels::ZERO),
                top,
                section: Pixels::ZERO,
                header: Pixels::ZERO,
                bottom: reference(40., rem),
            },
        }
    }

    pub(super) fn folders(
        mode: FolderView,
        card_size: CardSize,
        width: Pixels,
        density: Density,
        rem: Pixels,
        header: Pixels,
        bottom: Pixels,
    ) -> Self {
        let (minimum, height) = match card_size {
            CardSize::Small => (220., 100.),
            CardSize::Medium => (260., 116.),
            CardSize::Large => (320., 136.),
        };
        let top = density.content_inset().to_pixels(rem) + header;
        if mode == FolderView::List {
            return Self {
                mode: BookView::List,
                columns: 1,
                item: size(width, reference(58., rem) + ui::layout::BORDER),
                gap: size(Pixels::ZERO, Pixels::ZERO),
                top,
                bottom,
                header,
                section: Pixels::ZERO,
            };
        }
        let gap = reference(12., rem);
        let min = reference(minimum, rem);
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let columns = (((width + gap) / (min + gap)).floor().max(1.)) as usize;
        #[allow(clippy::cast_precision_loss)]
        let card = (width - gap * (columns as f32 - 1.)) / columns as f32;
        Self {
            mode: BookView::Grid,
            columns,
            item: size(card, reference(height, rem)),
            gap: size(gap, gap),
            top,
            bottom,
            header,
            section: Pixels::ZERO,
        }
    }

    pub(super) fn series(
        mode: BookView,
        card_size: CardSize,
        width: Pixels,
        density: Density,
        rem: Pixels,
        header: Pixels,
        bottom: Pixels,
    ) -> Self {
        let (minimum, cover, inset) = match (mode, card_size) {
            (BookView::List, _) | (_, CardSize::Medium) => (320., 72., 13.),
            (_, CardSize::Small) => (260., 58., 10.),
            (_, CardSize::Large) => (400., 88., 16.),
        };
        let gap = reference(12., rem);
        let min = reference(minimum, rem);
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let columns = if mode == BookView::List {
            1
        } else {
            (((width + gap) / (min + gap)).floor().max(1.)) as usize
        };
        #[allow(clippy::cast_precision_loss)]
        let card = (width - gap * (columns as f32 - 1.)) / columns as f32;
        Self {
            mode,
            columns,
            item: size(
                card,
                reference(cover * 1.5 + inset * 2., rem) + ui::layout::BORDER * 2.,
            ),
            gap: size(gap, gap),
            top: density.content_inset().to_pixels(rem) + header,
            bottom,
            header,
            section: Pixels::ZERO,
        }
    }

    /// The distance from one row's top to the next.
    fn pitch(&self) -> Pixels {
        self.item.height + self.gap.height
    }

    /// The width of a full row of items.
    pub fn span(&self) -> Pixels {
        #[allow(clippy::cast_precision_loss)]
        let columns = self.columns as f32;
        self.item.width * columns + self.gap.width * (columns - 1.)
    }

    pub fn rows(&self, count: usize) -> usize {
        count.div_ceil(self.columns)
    }

    /// The top of `row` within the collection.
    pub fn row_top(&self, row: usize) -> Pixels {
        #[allow(clippy::cast_precision_loss)]
        let row = row as f32;
        self.top + self.pitch() * row
    }

    /// The height of the whole collection of `count` items.
    pub fn extent(&self, count: usize) -> Pixels {
        match self.rows(count) {
            0 => Pixels::ZERO,
            rows => self.row_top(rows) - self.gap.height + self.bottom,
        }
    }

    /// The row at `offset` below the collection's top.
    pub fn row_at(&self, offset: Pixels) -> usize {
        // Non-negative and within the collection's row count by the clamp.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let row = ((offset - self.top) / self.pitch()).floor().max(0.) as usize;
        row
    }

    /// The furthest the collection of `count` items scrolls in a `viewport`
    /// that high.
    pub fn max_offset(&self, count: usize, viewport: Pixels) -> Pixels {
        (self.extent(count) - viewport).max(Pixels::ZERO)
    }

    /// Draw the visible rows and a neighboring row on each side for keyboard
    /// traversal. Cover prefetch does not need to build extra UI elements.
    pub fn drawn(&self, count: usize, offset: Pixels, viewport: Pixels) -> Range<usize> {
        let rows = self.rows(count);
        let first = self.row_at(offset).saturating_sub(1).min(rows);
        let last = (self.row_at(offset + viewport) + 2).min(rows);
        first..last
    }
}

/// Where the collection keeps its place when its layout changes: the first
/// book in view, by identity, or the top.
pub(super) struct Anchor {
    books: Arc<Books>,
    layout: Layout,
    /// Where the collection was scrolled when the anchor was taken.
    offset: Pixels,
    pub(super) first: Option<domain::book_catalog::BookId>,
}

impl Anchor {
    /// Where the collection is, by the first book in view, so it can return
    /// there after the result or its layout changes (INT-008). Above the
    /// first row, in the header or Continue Reading, the page offset itself
    /// is the place. From a row's bottom edge through the gap below it, the
    /// place is the next row's first book, with the share of an item height
    /// still above it as a negative value, so no book that was in view is
    /// hidden on return.
    pub(super) fn position(&self) -> Position {
        let layout = &self.layout;
        let rows = self.offset >= layout.top;
        let first = self.first.as_ref().filter(|_| rows).and_then(|id| {
            let mut row = self.books.positions.get(id)? / layout.columns;
            let in_gap = self.offset - layout.row_top(row) >= layout.item.height;
            let next = self
                .books
                .result
                .books
                .get((row + 1) * layout.columns)
                .filter(|_| in_gap);
            let id = match next {
                Some(&at) => {
                    row += 1;
                    self.books.index.books()[at].id.clone()
                }
                None => id.clone(),
            };
            let within = (self.offset - layout.row_top(row)) / layout.item.height;
            Some((id, within.clamp(-layout.pitch() / layout.item.height, 1.)))
        });
        Position {
            offset: self.offset,
            first,
            folder: None,
            series: None,
        }
    }
}

/// The reading progress a book shows, as a whole percent: none for an
/// unread book, never a fabricated zero, and at least 1 once started
/// (LIB-016).
pub(super) fn progress_percent(book: &IndexedBook) -> Option<u16> {
    if !book.facts.reading_ready || !book.facts.status_known {
        return None;
    }
    let basis_points = book.facts.status.displayed_progress()?.basis_points();
    Some(basis_points.div_ceil(100).clamp(1, 100))
}

/// Reference Continue Reading cards use 220–260px columns, a 42px cover,
/// and a compact three-line identity. The section shares the main scroll extent.
#[derive(Clone, Copy)]
struct ContinueLayout {
    columns: usize,
    width: Pixels,
    card_height: Pixels,
    gap: Pixels,
    extent: Pixels,
}

impl ContinueLayout {
    fn new(count: usize, width: Pixels, rem: Pixels) -> Self {
        let gap = reference(9., rem);
        let max = reference(260., rem);
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let columns = (((width + gap) / (max + gap)).floor().max(1.) as usize).min(count.max(1));
        #[allow(clippy::cast_precision_loss)]
        let card_width = ((width + gap) / columns as f32 - gap).min(max);
        let card_height = reference(79., rem) + ui::layout::BORDER * 2.;
        let rows = count.div_ceil(columns);
        #[allow(clippy::cast_precision_loss)]
        let extent = if rows == 0 {
            Pixels::ZERO
        } else {
            reference(20. + 16. + 22., rem) + (card_height + gap) * rows as f32 - gap
                + ui::layout::BORDER
                + reference(20., rem)
        };
        Self {
            columns,
            width: card_width,
            card_height,
            gap,
            extent,
        }
    }
}

impl LibraryView {
    fn is_inspected(&self, book: &IndexedBook) -> bool {
        !self.selected.mode && self.details.inspects(&book.id)
    }

    fn render_continuation(
        &mut self,
        books: &Books,
        entries: &[ContinueBook],
        layout: ContinueLayout,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let mut stranded = false;
        self.continuation_items.retain(|id, item| {
            let keep = entries
                .iter()
                .any(|entry| &books.index.books()[entry.at].id == id);
            stranded |= !keep && item.focus.is_focused(window);
            keep
        });
        if stranded {
            self.focus_search(window, cx);
        }
        if entries.is_empty() {
            return None;
        }
        let rem = window.rem_size();
        let c = &theme.colors;
        let mut rows = Vec::new();
        for chunk in entries.chunks(layout.columns) {
            let mut row = div().flex().gap(layout.gap).h(layout.card_height);
            for entry in chunk {
                let book = &books.index.books()[entry.at];
                let shown = self.covers.show(book);
                let inspected = self.is_inspected(book);
                let item = self
                    .continuation_items
                    .entry(book.id.clone())
                    .or_insert_with(|| Item {
                        focus: cx.focus_handle().tab_stop(true),
                        menu: cx.focus_handle().tab_stop(true),
                        favorite: cx.focus_handle().tab_stop(true),
                        title: ui::Extent::default(),
                        detail: ui::Extent::default(),
                        file: ui::Extent::default(),
                        hovered: Default::default(),
                        drawn: 0,
                    });
                let title_style = TypeStyle {
                    weight: FontWeight::SEMIBOLD,
                    ..TypeRole::Caption.style()
                };
                let detail_style = TypeRole::Caption.style();
                let mut clipped = Vec::new();
                if item.title.clips(&book.title, title_style, theme, window) {
                    clipped.push(book.title.clone().into());
                }
                if let Some(author) = &book.author
                    && item.detail.clips(author, detail_style, theme, window)
                {
                    clipped.push(author.clone().into());
                }
                let progress = ((entry.progress.basis_points() + 50) / 100).clamp(1, 99);
                let description = format!(
                    "{}Reading progress {progress} percent",
                    book.author
                        .as_ref()
                        .map_or_else(String::new, |author| format!("{author}. "))
                );
                let card = ui::collection_activation(
                    ui::collection_item(
                        Control {
                            id: "continue-book",
                            label: book.title.clone().into(),
                            description: None,
                            focus: &item.focus,
                            availability: Availability::Available,
                        },
                        Some(description.into()),
                        inspected,
                        clipped,
                        reference(6., rem),
                        theme,
                        &self.modality,
                        window,
                    ),
                    &item.focus,
                    &self.modality,
                    Self::details_action(book.id.clone(), cx),
                )
                .flex_none()
                .flex()
                .items_center()
                .gap(reference(10., rem))
                .w(layout.width)
                .h(layout.card_height)
                .p(reference(8., rem))
                .rounded(ui::layout::radius::CONTROL)
                .border(ui::layout::BORDER)
                .border_color(c.divider)
                .bg(c.tinted_surface(0.46))
                .child({
                    let bounds = size(reference(42., rem), reference(63., rem));
                    cover(
                        shown,
                        bounds,
                        self.modality.card_inset(&item.focus, theme, window, bounds),
                        ui::layout::radius::SMALL,
                        reference(16., rem),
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
                        .gap(reference(3., rem))
                        .child(
                            item.title.track(
                                div()
                                    .truncate()
                                    .typography(title_style, theme)
                                    .text_color(c.text_strong)
                                    .child(book.title.clone()),
                            ),
                        )
                        .when_some(book.author.clone(), |copy, author| {
                            copy.child(
                                item.detail.track(
                                    div()
                                        .truncate()
                                        .typography(detail_style, theme)
                                        .text_color(c.muted)
                                        .child(author),
                                ),
                            )
                        })
                        .child(
                            div()
                                .typography(detail_style, theme)
                                .text_color(c.accent)
                                .child(format!("{progress}%")),
                        ),
                )
                .when(inspected, |card| {
                    card.shadow(inspection_shadow(theme))
                        .child(inspection_outline(theme, ui::layout::radius::CONTROL))
                });
                row = row.child(
                    div()
                        .id(SharedString::from(format!(
                            "continuation:{}",
                            book.id.as_str()
                        )))
                        .child(card),
                );
            }
            rows.push(row);
        }
        Some(
            div()
                .id("continue-reading")
                .debug_selector(|| "continue-reading".into())
                .role(Role::Group)
                .aria_label("Continue Reading")
                .flex()
                .flex_col()
                .w_full()
                .border_b(ui::layout::BORDER)
                .border_color(c.divider)
                .pb(reference(22., rem))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(layout.gap)
                        .h(reference(20., rem))
                        .mb(reference(16., rem))
                        .child(
                            div()
                                .id("continue-reading-heading")
                                .role(Role::Heading)
                                .typography(TypeRole::Body.style(), theme)
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(c.text_strong)
                                .child("Continue reading"),
                        )
                        .child(
                            div()
                                .typography(TypeRole::Caption.style(), theme)
                                .text_color(c.muted)
                                .child(entries.len().to_string()),
                        ),
                )
                .child(
                    div()
                        .id("continue-reading-items")
                        .role(Role::List)
                        .aria_label(if entries.len() == 1 {
                            "1 book to continue".to_owned()
                        } else {
                            format!("{} books to continue", entries.len())
                        })
                        .flex()
                        .flex_col()
                        .gap(layout.gap)
                        .children(rows),
                )
                .into_any_element(),
        )
    }

    /// The collection of `books`, laid out across `width`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_collection(
        &mut self,
        books: &Arc<Books>,
        width: Pixels,
        window_width: Pixels,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let rem = window.rem_size();
        let (inset, content_width) = super::collection_geometry(width, window_width, rem);
        let mut layout = Layout::new(
            self.presentation.view,
            self.presentation.card_size,
            content_width,
            theme.density,
            rem,
        );
        let series_detail = self.destination == super::Collection::SeriesDetail;
        if series_detail {
            layout.mode = BookView::List;
            layout.columns = 1;
            layout.item = size(content_width, reference(106., rem));
            layout.gap = size(Pixels::ZERO, reference(8., rem));
        }
        let continuation = if self.show_continuation() {
            books.continuation.as_deref().unwrap_or_default()
        } else {
            &[]
        };
        let preview = ContinueLayout::new(continuation.len(), content_width, rem);
        // Layout uses page coordinates, while the virtual block is placed
        // below the actual, normally laid out header.
        let header = self.header_height.get() + self.child_section_height;
        layout.header = header;
        layout.top += header;
        let preview_top = layout.top;
        layout.section = preview.extent;
        layout.top += preview.extent;
        let (_, bottom) = super::page_padding(window, theme.density);
        layout.bottom += bottom;
        let positions = &books.result.books;
        let count = positions.len();
        let viewport = self.modality.content_size(window).height;
        // A destination entered again returns to its first book in view once
        // its current result is ready. A book no longer in the result leaves
        // the view near where it was (INT-009).
        let ready = matches!(self.current_result().readiness(),
            Readiness::Ready(current) if Arc::ptr_eq(current.value, books));
        let restored = self.arrive(ready).map(|position| {
            position
                .first
                .and_then(|(id, within)| {
                    let at = books.positions.get(&id)?;
                    Some(layout.row_top(at / layout.columns) + layout.item.height * within)
                })
                .unwrap_or(position.offset)
        });
        // Layout clamps the scroll only after this frame draws, so a shorter
        // result or a new layout drawn at the old offset would show nothing.
        let offset = restored
            .unwrap_or_else(|| self.anchored_offset(books, &layout))
            .min(layout.max_offset(count, viewport));
        if offset != self.page_scroll.offset() {
            self.page_scroll.scroll_to(offset);
        }
        let drawn = layout.drawn(count, offset, viewport);
        let destination = self.page_scroll.destination();
        let backwards = destination < offset
            || (destination == offset
                && self.anchor.as_ref().is_some_and(|anchor| {
                    Arc::ptr_eq(&anchor.books, books)
                        && anchor.layout == layout
                        && offset < anchor.offset
                }));
        // The anchor holds until the collection scrolls, so a series of
        // layouts keeps the same book in view rather than drifting to the
        // start of its row each time.
        let kept = self
            .anchor
            .as_ref()
            .filter(|anchor| {
                Arc::ptr_eq(&anchor.books, books)
                    && (anchor.layout != layout || anchor.offset == offset)
            })
            .map(|anchor| anchor.first.clone());
        let first = kept.unwrap_or_else(|| {
            (offset >= layout.header && offset > Pixels::ZERO)
                .then(|| {
                    let at = (layout.row_at(offset) * layout.columns).min(count.saturating_sub(1));
                    positions
                        .get(at)
                        .map(|&at| books.index.books()[at].id.clone())
                })
                .flatten()
        });
        self.anchor = Some(Anchor {
            books: Arc::clone(books),
            layout,
            offset,
            first,
        });

        let section = self
            .render_continuation(books, continuation, preview, theme, window, cx)
            .map(|section| {
                div()
                    .absolute()
                    .top(preview_top - header)
                    .left(inset)
                    .w(content_width)
                    .child(section)
            });
        let items = drawn.start * layout.columns..(drawn.end * layout.columns).min(count);
        // A focused book scrolled out of the drawn rows stays drawn where it
        // is, so keys still reach the collection through it.
        let focused = self
            .items
            .iter()
            .find(|(_, item)| {
                item.focus.is_focused(window)
                    || item.menu.is_focused(window)
                    || item.favorite.is_focused(window)
            })
            .map(|(id, _)| books.positions.get(id).copied());
        // A focused book the result no longer holds passes focus to the
        // first book in view, so the keyboard stays in the collection and
        // the view does not move.
        let stranded = matches!(focused, Some(None));
        let focused = focused
            .flatten()
            .filter(|position| !items.contains(position));
        let first_in_view = Some((layout.row_at(offset) * layout.columns).max(items.start))
            .filter(|position| items.contains(position))
            .map(|position| books.index.books()[positions[position]].id.clone());
        let mut rows = Vec::with_capacity(drawn.len());
        let mut row = Vec::with_capacity(layout.columns);
        for position in items {
            row.push(self.collection_entry(
                position,
                books,
                &layout,
                window_width,
                theme,
                window,
                cx,
            ));
            if row.len() == layout.columns {
                rows.push(std::mem::take(&mut row));
            }
        }
        if !row.is_empty() {
            rows.push(row);
        }
        if stranded && let Some(item) = first_in_view.and_then(|id| self.items.get(&id)) {
            window.focus(&item.focus.clone(), cx);
        }
        self.retain_items(window);
        let away = focused.map(|position| {
            let entry =
                self.collection_entry(position, books, &layout, window_width, theme, window, cx);
            let column = (position % layout.columns) as f32;
            div()
                .absolute()
                .top(layout.row_top(position / layout.columns) - header)
                .left(inset + (layout.item.width + layout.gap.width) * column)
                .child(entry)
        });
        // Overscan above the viewport is drawn first but must not delay
        // covers currently visible to the user.
        let visible_start = (layout.row_at(offset) * layout.columns).min(count);
        let visible_end = ((layout.row_at(offset + viewport) + 1) * layout.columns).min(count);
        self.covers.prioritize(
            continuation
                .iter()
                .filter(|_| offset < preview_top + preview.extent)
                .map(|entry| &books.index.books()[entry.at])
                .chain(
                    positions[visible_start..visible_end]
                        .iter()
                        .map(|&at| &books.index.books()[at]),
                ),
        );
        // Read artwork without creating or measuring offscreen cards. A
        // large wheel burst can move the destination beyond the next viewport:
        // queue its landing viewport before the ordinary directional lookahead.
        let destination_rows = layout.drawn(count, destination, viewport);
        for row in destination_rows.clone().filter(|row| !drawn.contains(row)) {
            for &at in &positions[row * layout.columns..((row + 1) * layout.columns).min(count)] {
                self.covers.prefetch(&books.index.books()[at]);
            }
        }
        let ahead = if backwards {
            layout.row_at((offset - viewport).max(Pixels::ZERO))..drawn.start
        } else {
            drawn.end..(layout.row_at(offset + viewport * 2.) + 1).min(layout.rows(count))
        };
        let start = ahead.start.min(layout.rows(count));
        let end = ahead.end.min(layout.rows(count));
        for row in (start..end).filter(|row| !destination_rows.contains(row)) {
            for &at in &positions[row * layout.columns..((row + 1) * layout.columns).min(count)] {
                self.covers.prefetch(&books.index.books()[at]);
            }
        }
        let c = &theme.colors;
        let block = div()
            .absolute()
            .left(inset)
            .top(layout.row_top(drawn.start) - header)
            .w(layout.span())
            .flex()
            .flex_col()
            .gap(layout.gap.height)
            .children(rows.into_iter().map(|row| {
                div()
                    .flex()
                    .flex_none()
                    .gap(layout.gap.width)
                    .h(layout.item.height)
                    .children(row)
            }));
        let list = div()
            .id("library-list")
            .role(Role::List)
            .aria_label(if series_detail {
                "Series volumes"
            } else {
                "Books"
            })
            .on_key_down(cx.listener(|view, event: &gpui::KeyDownEvent, window, cx| {
                if view.selection_navigation(event, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .absolute()
            .inset_0()
            .child(block)
            // Keep the leading divider out of row layout. Adding a border
            // to the first virtual block shifted every row when overscan
            // crossed from row zero to row one.
            .when(
                layout.mode == BookView::List && drawn.start == 0 && !series_detail,
                |content| {
                    content.child(
                        div()
                            .absolute()
                            .left(inset)
                            .top(layout.top - header)
                            .w(layout.span())
                            .h(ui::layout::BORDER)
                            .bg(c.divider),
                    )
                },
            )
            .children(away);
        let list = self.workspace_menu(list, theme, window, cx);
        div()
            .relative()
            .flex_none()
            .w_full()
            .h(layout.extent(count) - header)
            .children(section)
            .child(list)
            .into_any_element()
    }

    /// Arrow navigation while selecting uses the complete result and its
    /// layout, rather than just the virtualized rows that currently exist.
    fn selection_navigation(
        &mut self,
        event: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let modifiers = event.keystroke.modifiers;
        if self.confirming_rescan || modifiers.alt || !(self.selected.mode || modifiers.shift) {
            return false;
        }
        let Some(books) = self.ready_selection_books().cloned() else {
            return false;
        };
        let Some(anchor) = self
            .anchor
            .as_ref()
            .filter(|anchor| Arc::ptr_eq(&anchor.books, &books))
        else {
            return false;
        };
        let layout = anchor.layout;
        let Some((id, &position)) = self
            .items
            .iter()
            .find(|(_, item)| item.focus.is_focused(window))
            .and_then(|(id, _)| {
                books
                    .positions
                    .get(id)
                    .map(|position| (id.clone(), position))
            })
        else {
            return false;
        };
        let count = books.result.books.len();
        let next = match event.keystroke.key.as_str() {
            "up" => position.saturating_sub(layout.columns),
            "down" => (position + layout.columns).min(count - 1),
            "left" if layout.columns > 1 => position.saturating_sub(1),
            "right" if layout.columns > 1 => (position + 1).min(count - 1),
            "home" if modifiers.shift => 0,
            "end" if modifiers.shift => count - 1,
            _ => return false,
        };
        let book = &books.index.books()[books.result.books[next]];
        if modifiers.shift {
            self.begin_selection(window, cx);
            self.selected.anchor_from(&id, &books);
            self.selected.toggle(book.id.clone(), true, &books);
        }
        let item = self.item(book, cx);
        self.modality.keyboard_input(window);
        window.focus(&item.focus, cx);
        let top = layout.row_top(next / layout.columns);
        let bottom = top + layout.item.height;
        let offset = self.page_scroll.offset();
        let viewport = self.modality.content_size(window).height;
        if top < offset {
            self.page_scroll.scroll_to(top);
        } else if bottom > offset + viewport {
            self.page_scroll.scroll_to(bottom - viewport);
        }
        cx.notify();
        true
    }

    /// The card or row of the book at `position`, keyed by the book so its
    /// element state follows the book, not its position.
    #[allow(clippy::too_many_arguments)]
    fn collection_entry(
        &mut self,
        position: usize,
        books: &Books,
        layout: &Layout,
        window_width: Pixels,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let book = &books.index.books()[books.result.books[position]];
        let item = if let Some((entry, volume)) = books.series_entry().and_then(|entry| {
            entry
                .volume(books.result.books[position])
                .map(|volume| (entry, volume))
        }) {
            let marker = match &entry.continuation {
                SeriesTarget::Eligible(id) if id == &volume.id => Some(match volume.status {
                    ReadingStatus::InProgress(_) => "Current volume",
                    _ => "First unread",
                }),
                _ => None,
            };
            self.volume_row(position, book, volume, marker, layout, theme, window, cx)
        } else {
            match layout.mode {
                BookView::Grid => self.card(position, book, layout, theme, window, cx),
                BookView::List => self.row(position, book, layout, window_width, theme, window, cx),
            }
        };
        let hovered = self.items[&book.id].hovered.clone();
        let target = div()
            .id(SharedString::from(format!("book:{}", book.id.as_str())))
            .flex_none()
            .on_hover(move |over, window, _| {
                if hovered.replace(*over) != *over {
                    window.refresh();
                }
            })
            .child(item);
        self.book_menu(
            target,
            book,
            layout.mode == BookView::Grid && books.series_entry().is_none(),
            theme,
            window,
            cx,
        )
        .into_any_element()
    }

    /// The offset to draw at: where the collection is scrolled, or, when the
    /// same result takes another layout, where its first book in view is now
    /// (LAY-015).
    fn anchored_offset(&self, books: &Arc<Books>, layout: &Layout) -> Pixels {
        let offset = self.page_scroll.offset();
        let Some(anchor) = self.anchor.as_ref().filter(|anchor| {
            anchor.layout != *layout
                && (Arc::ptr_eq(&anchor.books, books)
                    || anchor.layout.section != layout.section
                    || anchor.layout.header != layout.header)
        }) else {
            return offset;
        };
        if offset == Pixels::ZERO {
            return offset;
        }
        if offset < anchor.layout.header {
            return offset.min(layout.header);
        }
        if offset < anchor.layout.top && anchor.layout.section > Pixels::ZERO {
            return layout.header + (offset - anchor.layout.header).min(layout.section);
        }
        let at = anchor
            .first
            .as_ref()
            .and_then(|first| books.positions.get(first).copied());
        let offset = at.map_or(offset, |at| {
            if anchor.layout.top == layout.top {
                layout.row_top(at / layout.columns)
            } else {
                let old_at = anchor
                    .first
                    .as_ref()
                    .and_then(|id| anchor.books.positions.get(id).copied());
                let relative = old_at.map_or(Pixels::ZERO, |old_at| {
                    offset - anchor.layout.row_top(old_at / anchor.layout.columns)
                });
                (layout.row_top(at / layout.columns) + relative).max(Pixels::ZERO)
            }
        });
        self.page_scroll.scroll_to(offset);
        offset
    }

    /// Keeps the focus and text measurements of the items this frame drew,
    /// and of a focused item scrolled out of view.
    fn retain_items(&mut self, window: &Window) {
        let frame = self.item_frame;
        self.items.retain(|_, item| {
            if item.drawn != frame {
                item.hovered.set(false);
            }
            item.drawn == frame
                || item.focus.is_focused(window)
                || item.menu.is_focused(window)
                || item.favorite.is_focused(window)
        });
        self.item_frame += 1;
    }

    fn book_flag(&self, book: &IndexedBook) -> Option<&'static str> {
        if self.reading_failure.as_ref() == Some(&book.id) {
            Some("Reading change not saved")
        } else if self.selected.failed.contains(&book.id) {
            Some("Favorite not saved")
        } else if !book.facts.reading_ready {
            Some("Reading information unavailable")
        } else {
            flag(book.presence)
        }
    }
    /// The accessible name, description and clipped text of `book`.
    fn identity(&self, book: &IndexedBook) -> (SharedString, Option<SharedString>) {
        let progress =
            progress_percent(book).map(|percent| format!("Reading progress {percent} percent"));
        let description: Vec<String> = [
            book.author.clone(),
            progress,
            book.facts.favorite.then(|| "Favorite".to_owned()),
            self.book_flag(book).map(str::to_owned),
        ]
        .into_iter()
        .flatten()
        .collect();
        (
            SharedString::from(book.title.clone()),
            (!description.is_empty()).then(|| description.join(". ").into()),
        )
    }

    /// A grid card: the cover in its reserved portrait bounds with its
    /// overlays, then the title on up to two lines and the author.
    fn card(
        &mut self,
        position: usize,
        book: &IndexedBook,
        layout: &Layout,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = &theme.colors;
        let rem = window.rem_size();
        let shown = self.covers.show(book);
        let selected = self.selected.contains(&book.id);
        let selection_mode = self.selected.mode;
        let inspected = self.is_inspected(book);
        let item = self.item(book, cx);
        let title_style = TypeStyle {
            weight: FontWeight::SEMIBOLD,
            ..TypeRole::Body.style()
        };
        let detail = TypeRole::Meta.style();
        let mut clipped = Vec::new();
        if item
            .title
            .clips_lines(&book.title, 2, title_style, theme, window)
        {
            clipped.push(SharedString::from(book.title.clone()));
        }
        if let Some(author) = &book.author
            && item.detail.clips(author, detail, theme, window)
        {
            clipped.push(SharedString::from(author.clone()));
        }
        let (label, description) = self.identity(book);
        let width = layout.item.width;
        let cover_height = width * 1.5;
        let hover = ui::tween(
            SharedString::from(format!("book-cover-hover:{}", book.id.as_str())),
            if item.hovered.get() && !selection_mode && !inspected {
                1.
            } else {
                0.
            },
            ui::STANDARD,
            theme.animate,
            window,
            cx,
        );
        let lift = if theme.animate {
            px(hover)
        } else {
            Pixels::ZERO
        };
        let available = book.presence == Presence::Available;
        let line = |pixels: f32, style: TypeStyle| style.size.to_pixels(rem) * pixels;
        let title = item.title.track(
            div()
                .debug_selector(move || format!("book-title-{position}"))
                .h(line(COPY_LINE * 2., title_style))
                .line_clamp(2)
                .text_ellipsis()
                .typography(title_style, theme)
                .line_height(relative(COPY_LINE))
                .text_color(if available { c.text } else { c.muted })
                .child(label.clone()),
        );
        let meta = self.meta_line(book, &item.detail, theme);
        ui::collection_activation_with_modifiers(
            ui::collection_item(
                Control {
                    id: "book",
                    label,
                    description: None,
                    focus: &item.focus,
                    availability: Availability::Available,
                },
                description,
                selected || inspected,
                clipped,
                rems(12. / 16.).to_pixels(rem),
                theme,
                &self.modality,
                window,
            ),
            &item.focus,
            &self.modality,
            Self::book_action(book.id.clone(), cx),
        )
        .debug_selector(move || format!("book-{position}"))
        .flex_none()
        .flex()
        .flex_col()
        .w(width)
        .h(layout.item.height)
        .when(selected, |card| {
            card.rounded(ui::layout::radius::MENU)
                .when(!c.contrast, |card| card.bg(c.raised))
        })
        .child({
            let bounds = size(width, cover_height);
            // Reserve the original cover geometry: only the artwork moves,
            // while the card, text, hit target and overlay controls stay put.
            div()
                .relative()
                .flex_none()
                .w(bounds.width)
                .h(bounds.height)
                .debug_selector(move || format!("book-cover-{position}"))
                .child(
                    cover(
                        shown,
                        bounds,
                        self.modality.card_inset(&item.focus, theme, window, bounds),
                        ui::layout::radius::MENU,
                        reference(30., rem),
                        progress_percent(book),
                        inspected,
                        theme,
                    )
                    .absolute()
                    .left_0()
                    .top(-lift)
                    .rounded(ui::layout::radius::MENU)
                    .when(hover > 0. && !c.contrast, |cover| {
                        cover.shadow(vec![BoxShadow {
                            color: c.text.opacity(0.18 * hover),
                            offset: point(px(0.), px(1.)),
                            blur_radius: px(8.),
                            spread_radius: Pixels::ZERO,
                            inset: false,
                        }])
                    })
                    .when(hover > 0. && c.contrast, |cover| {
                        cover.child(
                            div()
                                .absolute()
                                .inset_0()
                                .rounded(ui::layout::radius::MENU)
                                .border(ui::layout::BORDER)
                                .border_color(c.text),
                        )
                    }),
                )
        })
        .when(selection_mode, |card| {
            card.child(
                div()
                    .absolute()
                    .top(reference(OVERLAY_INSET, rem))
                    .left(reference(OVERLAY_INSET, rem))
                    .child(ui::selection_mark(selected, theme)),
            )
        })
        .child(
            div()
                .flex()
                .flex_col()
                .gap(reference(COPY_GAP, rem))
                .h(reference(CARD_COPY, rem))
                .pt(reference(CARD_COPY_TOP, rem))
                .px(px(2.))
                .overflow_hidden()
                .child(title)
                .child(meta),
        )
        .when(selected && c.contrast, |card| {
            card.child(inspection_outline(theme, ui::layout::radius::MENU))
        })
        .into_any_element()
    }

    /// Series detail uses the reference's compact volume row, but shares
    /// catalog identity, focus, covers and virtualization with Books.
    #[allow(clippy::too_many_arguments)]
    fn volume_row(
        &mut self,
        position: usize,
        book: &IndexedBook,
        volume: &SeriesVolume,
        marker: Option<&'static str>,
        layout: &Layout,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = &theme.colors;
        let rem = window.rem_size();
        let shown = self.covers.show(book);
        let selected = self.selected.contains(&book.id);
        let selection_mode = self.selected.mode;
        let inspected = self.is_inspected(book);
        let item = self.item(book, cx);
        let title_style = TypeStyle {
            weight: FontWeight::SEMIBOLD,
            ..TypeRole::Body.style()
        };
        let label = book
            .metadata
            .volume
            .as_deref()
            .filter(|label| !label.trim().is_empty())
            .unwrap_or("Volume unknown");
        let status = if !volume.status_known {
            "Reading information unavailable".to_owned()
        } else {
            match volume.status {
                ReadingStatus::Unread => "Unread".to_owned(),
                ReadingStatus::InProgress(progress) => {
                    format!("{:.1}% read", f32::from(progress.basis_points()) / 100.)
                }
                ReadingStatus::Completed => "Completed".to_owned(),
            }
        };
        let description = [
            Some(label.to_owned()),
            book.author.clone(),
            Some(status.clone()),
            marker.map(str::to_owned),
            self.book_flag(book).map(str::to_owned),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(". ");
        let mut clipped = Vec::new();
        if item.title.clips(&book.title, title_style, theme, window) {
            clipped.push(book.title.clone().into());
        }
        let cover_width = reference(
            if layout.item.width < reference(420., rem) {
                46.
            } else {
                54.
            },
            rem,
        );
        ui::collection_activation_with_modifiers(
            ui::collection_item(
                Control {
                    id: "book",
                    label: book.title.clone().into(),
                    description: None,
                    focus: &item.focus,
                    availability: Availability::Available,
                },
                Some(description.into()),
                selected || inspected,
                clipped,
                ui::layout::radius::CONTROL.to_pixels(rem),
                theme,
                &self.modality,
                window,
            ),
            &item.focus,
            &self.modality,
            Self::book_action(book.id.clone(), cx),
        )
        .debug_selector(move || format!("book-{position}"))
        .flex()
        .items_center()
        .gap(reference(15., rem))
        .w(layout.item.width)
        .h(layout.item.height)
        .pl(reference(14., rem))
        .pr(reference(14. + ROW_ACTIONS + ROW_GAP, rem))
        .rounded(ui::layout::radius::MENU)
        .border(ui::layout::BORDER)
        .border_color(c.divider)
        .bg(c.tinted_surface(0.60))
        .hover(|row| row.bg(c.hover))
        .when(selected && !c.contrast, |row| row.bg(c.raised))
        .child(cover(
            shown,
            size(cover_width, cover_width * 1.5),
            Size::default(),
            ui::layout::radius::SMALL,
            reference(18., rem),
            None,
            false,
            theme,
        ))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap(reference(3., rem))
                .child(
                    div()
                        .truncate()
                        .typography(TypeRole::Caption.style(), theme)
                        .text_color(c.muted)
                        .child(marker.map_or_else(
                            || label.to_owned(),
                            |marker| format!("{label} · {marker}"),
                        )),
                )
                .child(
                    item.title.track(
                        div()
                            .truncate()
                            .typography(title_style, theme)
                            .text_color(c.text_strong)
                            .child(book.title.clone()),
                    ),
                )
                .child(self.meta_line(book, &item.detail, theme))
                .child(
                    div()
                        .truncate()
                        .typography(TypeRole::Meta.style(), theme)
                        .text_color(c.muted)
                        .child(status),
                ),
        )
        .when(selection_mode, |row| {
            row.child(
                div()
                    .absolute()
                    .right(reference(11., rem))
                    .top_0()
                    .bottom_0()
                    .flex()
                    .items_center()
                    .child(ui::selection_mark(selected, theme)),
            )
        })
        .when(selected && c.contrast, |row| {
            row.child(inspection_outline(theme, ui::layout::radius::MENU))
        })
        .when(inspected && !selected, |row| {
            row.shadow(inspection_shadow(theme))
                .child(inspection_outline(theme, ui::layout::radius::MENU))
        })
        .into_any_element()
    }

    /// A list row: a compact cover, the title over the author, the file and
    /// the date added, at the reference's columns for the window's width.
    #[allow(clippy::too_many_arguments)]
    fn row(
        &mut self,
        position: usize,
        book: &IndexedBook,
        layout: &Layout,
        window_width: Pixels,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = &theme.colors;
        let rem = window.rem_size();
        let shown = self.covers.show(book);
        let selected = self.selected.contains(&book.id);
        let selection_mode = self.selected.mode;
        let inspected = self.is_inspected(book);
        let item = self.item(book, cx);
        let title_style = TypeStyle {
            weight: FontWeight::SEMIBOLD,
            ..TypeRole::Body.style()
        };
        let detail = TypeRole::Meta.style();
        let stacked = window_width <= STACKED_ROWS;
        let narrow = window_width <= NARROW_ROWS;
        let file = book
            .path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let mut clipped = Vec::new();
        if item.title.clips(&book.title, title_style, theme, window) {
            clipped.push(SharedString::from(book.title.clone()));
        }
        if let Some(author) = &book.author
            && item.detail.clips(author, detail, theme, window)
        {
            clipped.push(SharedString::from(author.clone()));
        }
        if !stacked && item.file.clips(&file, detail, theme, window) {
            clipped.push(SharedString::from(file.clone()));
        }
        let added = local_date(book.added_at_ms);
        let (label, description) = self.identity(book);
        // The row's columns are part of what it says.
        let description = Some(SharedString::from(
            description
                .into_iter()
                .map(String::from)
                .chain(Some(file.clone()))
                .chain(added.as_ref().map(|date| format!("Added {date}")))
                .collect::<Vec<_>>()
                .join(". "),
        ));
        let available = book.presence == Presence::Available;
        let muted = |text: SharedString| {
            div()
                .min_w_0()
                .truncate()
                .typography(detail, theme)
                .line_height(relative(COPY_LINE))
                .text_color(c.muted)
                .child(text)
        };
        let title = item.title.track(
            div()
                .min_w_0()
                .truncate()
                .typography(title_style, theme)
                .line_height(relative(COPY_LINE))
                .text_color(if available { c.text } else { c.muted })
                .child(label.clone()),
        );
        let mut identity = div()
            .flex()
            .flex_col()
            .gap(reference(COPY_GAP, rem))
            .min_w(reference(ROW_TITLE_MIN, rem))
            .flex_basis(px(0.))
            .child(title)
            .child(self.meta_line(book, &item.detail, theme));
        identity.style().flex_grow = Some(1.2);
        identity.style().flex_shrink = Some(1.);
        ui::collection_activation_with_modifiers(
            ui::collection_item(
                Control {
                    id: "book",
                    label,
                    description: None,
                    focus: &item.focus,
                    availability: Availability::Available,
                },
                description,
                selected || inspected,
                clipped,
                ui::layout::radius::CONTROL.to_pixels(rem),
                theme,
                &self.modality,
                window,
            ),
            &item.focus,
            &self.modality,
            Self::book_action(book.id.clone(), cx),
        )
        .debug_selector(move || format!("book-{position}"))
        .flex()
        .items_center()
        .gap(reference(ROW_GAP, rem))
        .w(layout.item.width)
        .h(layout.item.height)
        .pl(reference(ROW_INSET_INLINE, rem))
        // The trailing actions keep their place whether shown or not, so
        // selecting a row moves none of its columns.
        .pr(reference(ROW_INSET_INLINE + ROW_ACTIONS + ROW_GAP, rem))
        .border_b(ui::layout::BORDER)
        .border_color(c.divider)
        .hover(|row| row.bg(c.hover))
        .when(selected && !c.contrast, |row| row.bg(c.raised))
        .child(cover(
            shown,
            size(reference(ROW_COVER, rem), reference(ROW_COVER * 1.5, rem)),
            Size::default(),
            ui::layout::radius::SMALL,
            reference(18., rem),
            None,
            false,
            theme,
        ))
        .child(identity)
        .when(!stacked, |row| {
            let mut column = item
                .file
                .track(muted(file.into()))
                .min_w(reference(ROW_FILE_MIN, rem))
                .flex_basis(px(0.));
            column.style().flex_grow = Some(1.);
            column.style().flex_shrink = Some(1.);
            row.child(column)
        })
        .when(!narrow, |row| {
            row.child(
                muted(added.unwrap_or_else(|| "—".to_owned()).into())
                    .flex_none()
                    .w(reference(
                        if stacked { ROW_DATE_STACKED } else { ROW_DATE },
                        rem,
                    )),
            )
        })
        .when(selection_mode, |row| {
            row.child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .right(reference(11., rem))
                    .flex()
                    .items_center()
                    .child(ui::selection_mark(selected, theme)),
            )
        })
        .when(selected && c.contrast, |row| {
            row.child(inspection_outline(theme, ui::layout::radius::MENU))
        })
        .when(inspected && !selected, |row| {
            row.shadow(inspection_shadow(theme))
                .child(inspection_outline(theme, rems(0.)))
        })
        .into_any_element()
    }

    /// The line under a title: a book that cannot be used says so first,
    /// beside its author, so the cue reads with the book's identity.
    fn meta_line(&self, book: &IndexedBook, extent: &ui::Extent, theme: &Theme) -> Div {
        let c = &theme.colors;
        let detail = TypeRole::Meta.style();
        div()
            .flex()
            .items_center()
            .gap_1()
            .min_w_0()
            .typography(detail, theme)
            .line_height(relative(COPY_LINE))
            .when_some(self.book_flag(book), |line, flag| {
                line.child(
                    div()
                        .flex_none()
                        .text_color(c.failure.text)
                        .child(gpui::Text::new_inaccessible(flag.into())),
                )
            })
            .when_some(book.author.clone(), |line, author| {
                line.child(
                    extent.track(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_color(c.muted)
                            .child(SharedString::from(author)),
                    ),
                )
            })
    }
}

/// The inspected item gets a restrained foreground glow. A one-pixel
/// downward offset keeps it reading as depth rather than a flat halo; forced
/// contrast relies on the crisp outline instead of a shadow.
fn inspection_shadow(theme: &Theme) -> Vec<BoxShadow> {
    if theme.colors.contrast {
        return Vec::new();
    }
    vec![BoxShadow {
        color: theme.colors.text.opacity(0.18),
        offset: point(px(0.), px(1.)),
        blur_radius: px(6.),
        spread_radius: px(0.),
        inset: false,
    }]
}

/// An inset, two-pixel outline that does not change the item's geometry.
fn inspection_outline(theme: &Theme, radius: gpui::Rems) -> Div {
    let color = if theme.colors.contrast {
        theme.colors.text
    } else {
        theme.colors.text.opacity(0.72)
    };
    div()
        .absolute()
        .inset_0()
        .rounded(radius)
        .border_2()
        .border_color(color)
}

/// A cover in its reserved bounds: the artwork, a static placeholder until
/// it arrives, or the fallback when there is none. Overlays never change
/// the bounds (STATE-028, DLIB-007).
#[allow(clippy::too_many_arguments)]
pub(super) fn cover(
    shown: Shown,
    bounds: Size<Pixels>,
    inset: Size<Pixels>,
    radius: gpui::Rems,
    glyph: Pixels,
    progress: Option<u16>,
    selected: bool,
    theme: &Theme,
) -> Div {
    let c = &theme.colors;
    let fallback = matches!(shown, Shown::Fallback);
    let panel = c.surface;
    let line = c.line;
    let accent = c.accent;
    div()
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .w(bounds.width)
        .h(bounds.height)
        .child(
            gpui::canvas(
                |_, _, _| (),
                move |slot, _, window, _| {
                    let radius = radius.to_pixels(window.rem_size());
                    let border = ui::layout::BORDER;
                    let face = inset_face(slot, inset, window.scale_factor());
                    window.paint_quad(gpui::quad(
                        face,
                        radius,
                        panel,
                        border,
                        line,
                        gpui::BorderStyle::Solid,
                    ));
                    let inside = face.dilate(-border);
                    match shown {
                        Shown::Image(image) => {
                            // Compute the source crop from the original slot. Fitting to
                            // each rounded frame can move the crop sideways by a texel.
                            let fitted = cover_crop(slot.dilate(-border), inside, image.size(0));
                            if let Err(error) =
                                window.paint_image(inside, fitted, radius.into(), image, 0, false)
                            {
                                eprintln!("Could not paint book cover: {error}");
                            }
                        }
                        Shown::Pending | Shown::Fallback => {
                            let spine = gpui::Bounds::new(
                                point(
                                    inside.left() + inside.size.width * 0.11,
                                    inside.top() + inside.size.height * 0.09,
                                ),
                                size(border, inside.size.height * 0.82),
                            );
                            window.paint_quad(gpui::fill(spine, line));
                        }
                    }
                    if selected {
                        window.paint_quad(gpui::quad(
                            inside,
                            radius,
                            gpui::transparent_black(),
                            px(2.),
                            accent,
                            gpui::BorderStyle::Solid,
                        ));
                    }
                },
            )
            .absolute()
            .inset_0(),
        )
        .when(fallback, |cover| {
            cover.child(
                ui::icon(IconRole::Book, theme)
                    .size(glyph)
                    .text_color(c.muted),
            )
        })
        .when_some(progress, |cover, percent| {
            cover.child(progress_badge(percent, theme))
        })
}

// Move opposite edges by the same whole device pixels, even at fractional DPI.
fn inset_face(
    mut slot: gpui::Bounds<Pixels>,
    inset: Size<Pixels>,
    scale: f32,
) -> gpui::Bounds<Pixels> {
    let delta = inset.map(|v| (v * scale).round() / scale);
    slot.origin.x += delta.width;
    slot.origin.y += delta.height;
    slot.size.width -= delta.width * 2.;
    slot.size.height -= delta.height * 2.;
    slot
}

fn cover_crop(
    slot: gpui::Bounds<Pixels>,
    face: gpui::Bounds<Pixels>,
    image: Size<gpui::DevicePixels>,
) -> gpui::Bounds<Pixels> {
    let fitted = ObjectFit::Cover.get_bounds(slot, image);
    let width = face.size.width * (fitted.size.width / slot.size.width);
    let height = face.size.height * (fitted.size.height / slot.size.height);
    gpui::Bounds::new(
        face.center() - point(width / 2., height / 2.),
        size(width, height),
    )
}

/// A book's reading progress over its cover. Fixed colors keep it legible on
/// any artwork; a contrast theme uses its own.
fn progress_badge(percent: u16, theme: &Theme) -> Div {
    let c = &theme.colors;
    let (fill, line, text): (Hsla, Hsla, Hsla) = if c.contrast {
        (c.canvas, c.text, c.text)
    } else {
        (
            gpui::rgba(0x0a0b_0dd6).into(),
            gpui::rgba(0xffff_ff33).into(),
            gpui::rgb(0x00f1_f3f5).into(),
        )
    };
    div()
        .absolute()
        .right(rems(OVERLAY_INSET / 16.))
        .bottom(rems(OVERLAY_INSET / 16.))
        .flex()
        .items_center()
        .h(rems(PROGRESS_HEIGHT / 16.))
        .px(rems(7. / 16.))
        .rounded_full()
        .border(ui::layout::BORDER)
        .border_color(line)
        .bg(fill)
        .typography(TypeRole::Caption.style(), theme)
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(text)
        .child(gpui::Text::new_inaccessible(format!("{percent}%").into()))
}

#[cfg(all(test, windows))]
mod tests;

#[cfg(test)]
mod press_tests {
    use super::*;
    use gpui::{Bounds, DevicePixels};

    #[test]
    fn fractional_dpi_keeps_the_artwork_center_and_source_crop_stationary() {
        let slot = Bounds::new(point(px(8.25), px(17.75)), size(px(151.), px(226.5)));
        let image = size(DevicePixels(600), DevicePixels(720));
        let original = ObjectFit::Cover.get_bounds(slot, image);
        for scale in [1., 1.25, 1.5, 1.75, 2.] {
            for step in 0..=100 {
                let depth = step as f32 / 100.;
                let face = inset_face(slot, size(px(depth), px(1.5 * depth)), scale);
                let crop = cover_crop(slot, face, image);
                assert!((face.center().x - slot.center().x).abs() < px(0.001));
                assert!((crop.center().x - slot.center().x).abs() < px(0.001));
                assert!(
                    (face.size.width / crop.size.width - slot.size.width / original.size.width)
                        .abs()
                        < 1e-5
                );
            }
        }
    }
}
