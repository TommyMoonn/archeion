//! The selected book's details. Catalog facts are already inspected by the
//! accepted snapshot, including the accepted reading projection.
use std::{
    rc::Rc,
    sync::{Arc, atomic::Ordering},
};

use domain::{
    book_catalog::BookId,
    book_query::{BookIndex, IndexedBook, Presence, local_date},
    reading_records::ReadingStatus,
};
use gpui::{
    AnyElement, App, AppContext, Context, Div, FocusHandle, InteractiveElement, IntoElement,
    MouseButton, MouseMoveEvent, MouseUpEvent, ParentElement, Pixels, Role,
    StatefulInteractiveElement, Styled, Window, canvas, div, px, rems, size,
};
use ui::{Availability, ButtonVariant, Control, IconRole, Theme, TypeRole, Typography};

use super::{Freshness, Library, LibraryView, actions::ReadingAction, collection::cover};

#[derive(Default)]
pub(super) struct Details {
    closing: bool,
    selected: Option<BookId>,
    index: Option<Arc<BookIndex>>,
    at: Option<usize>,
    focus: Option<Focus>,
    origin: Option<FocusHandle>,
    scroll: ui::Scroll,
    drag: Option<Resize>,
}

impl Details {
    pub(super) fn inspects(&self, id: &BookId) -> bool {
        !self.closing && self.selected.as_ref() == Some(id)
    }
}

struct Resize {
    start: Pixels,
    offset: Pixels,
    width: Pixels,
    pending: bool,
}

#[derive(Clone)]
struct Focus {
    panel: FocusHandle,
    close: FocusHandle,
    pin: FocusHandle,
    resize: FocusHandle,
    reading: FocusHandle,
    favorite: FocusHandle,
    reset: FocusHandle,
    completion: FocusHandle,
    read: FocusHandle,
    rescan: FocusHandle,
    preview_read: FocusHandle,
    preview_inspect: FocusHandle,
    preview_items: [FocusHandle; 3],
}

impl LibraryView {
    pub(super) fn details_action(
        id: BookId,
        cx: &mut Context<Self>,
    ) -> impl Fn(&mut Window, &mut App) + 'static + use<> {
        let view = cx.weak_entity();
        move |window, cx| {
            let _ = view.update(cx, |view, cx| {
                if view.confirming_rescan || view.selected.mode {
                    return;
                }
                // A retained result must not open details for a retired
                // snapshot, even if it still draws the old book.
                let Some(index) = view
                    .presented
                    .as_ref()
                    .and_then(|presented| presented.index.books.get())
                    .cloned()
                else {
                    return;
                };
                let Some(at) = index.books().iter().position(|book| book.id == id) else {
                    return;
                };
                if view.details.inspects(&id) {
                    return;
                }
                view.details.closing = false;
                view.details.selected = Some(id.clone());
                view.details.origin = window.focused(cx);
                view.details.scroll.scroll_to(px(0.));
                view.details.drag = None;
                view.ensure_details_focus(cx);
                view.set_details_book(index, Some(at));
                cx.notify();
            });
        }
    }

    fn ensure_details_focus(&mut self, cx: &mut Context<Self>) {
        self.details.focus.get_or_insert_with(|| Focus {
            panel: cx.focus_handle(),
            close: cx.focus_handle().tab_stop(true),
            pin: cx.focus_handle().tab_stop(true),
            resize: cx.focus_handle().tab_stop(true),
            reading: cx.focus_handle(),
            favorite: cx.focus_handle().tab_stop(true),
            reset: cx.focus_handle().tab_stop(true),
            completion: cx.focus_handle().tab_stop(true),
            read: cx.focus_handle(),
            rescan: cx.focus_handle().tab_stop(true),
            preview_read: cx.focus_handle(),
            preview_inspect: cx.focus_handle().tab_stop(true),
            preview_items: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
        });
    }

    pub(super) fn details_geometry(
        &mut self,
        content: Pixels,
        sidebar: Pixels,
        rem: Pixels,
    ) -> (Pixels, bool) {
        let requested = self
            .details
            .drag
            .as_mut()
            .map(|drag| {
                drag.pending = false;
                // A grab alone pauses the slide. Keep its full layout width
                // until the drag actually previews a legal new size.
                if drag.width == drag.start || drag.width < *ui::layout::DETAILS_WIDTHS.start() {
                    px(f32::from(self.presentation.details_width))
                } else {
                    drag.width
                }
            })
            .unwrap_or_else(|| px(f32::from(self.presentation.details_width)));
        let width = requested.min(content).max(px(1.));
        let docked = self.presentation.details_pinned
            && content >= ui::layout::DETAILS_DOCK_WIDTH.to_pixels(rem)
            && content - sidebar - width >= rem * (540. / 16.);
        (width, docked)
    }

    pub(super) fn cancel_details_resize(&mut self, cx: &mut Context<Self>) {
        if self.details.drag.take().is_some() {
            cx.notify();
        }
    }

    fn commit_details_width(&mut self, width: Pixels, cx: &mut Context<Self>) {
        let width = width.clamp(
            *ui::layout::DETAILS_WIDTHS.start(),
            *ui::layout::DETAILS_WIDTHS.end(),
        );
        let value = f32::from(width).round() as u16;
        if self.presentation.details_width != value || self.presentation.details_unsaved {
            self.presentation.details_width = value;
            let save = self.actions.resize_details;
            cx.defer(move |cx| save(value, cx));
            cx.notify();
        }
    }

    fn details_resize_handle(
        &self,
        focus: &FocusHandle,
        revealed: Pixels,
        theme: &Theme,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let range = &ui::layout::DETAILS_WIDTHS;
        let min = *range.start();
        let max = *range.end();
        let view = cx.weak_entity();
        let moved = cx.weak_entity();
        let released = cx.weak_entity();
        ui::splitter(
            Control { id: "resize-details", label: "Resize book details".into(), description: Some("Use Left and Right to resize, Shift for larger steps, Home or End for the limits."), focus, availability: Availability::Available },
            f64::from(f32::from(revealed.clamp(min, max))),
            ui::SliderRange::new(f64::from(f32::from(min)), f64::from(f32::from(max)), 8.),
            true, self.details.drag.is_some(), theme, &self.modality, window,
            move |value, _, cx| {
                let _ = view.update(cx, |view, cx| {
                    view.cancel_details_resize(cx);
                    view.commit_details_width(px(value as f32), cx);
                });
            },
        )
        .debug_selector(|| "resize-details".into())
        .absolute().left(-ui::layout::BORDER).top_0().h_full().w(px(6.))
        .on_mouse_down(MouseButton::Left, cx.listener(move |view, event: &gpui::MouseDownEvent, _, cx| {
            // The shared splitter still needs this press to take keyboard focus.
            view.details.drag = Some(Resize { start: revealed, offset: revealed + event.position.x, width: revealed, pending: false });
            cx.notify();
        }))
        .on_key_down(cx.listener(|view, event: &gpui::KeyDownEvent, _, cx| {
            if event.keystroke.key == "escape" && view.details.drag.is_some() {
                view.cancel_details_resize(cx);
                cx.stop_propagation();
            }
        }))
        .child(canvas(|_, _, _| {}, move |_, _, window, _| {
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                if !phase.capture() { return; }
                let _ = moved.update(cx, |view, cx| {
                    let Some(drag) = &mut view.details.drag else { return; };
                    if event.pressed_button != Some(MouseButton::Left) {
                        view.cancel_details_resize(cx);
                        return;
                    }
                    cx.stop_propagation();
                    let next = (drag.offset - event.position.x).round().clamp(min.min(drag.start), max);
                    if next != drag.width {
                        drag.width = next;
                        if !drag.pending { drag.pending = true; cx.notify(); }
                    }
                });
            });
            window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                if !phase.capture() || event.button != MouseButton::Left { return; }
                let _ = released.update(cx, |view, cx| {
                    if let Some(drag) = view.details.drag.take() {
                        cx.stop_propagation();
                        let next = (drag.offset - event.position.x).round().clamp(min.min(drag.start), max);
                        if next >= min && next != drag.start {
                            view.commit_details_width(next, cx);
                        } else if view.presentation.details_unsaved {
                            // Retry the chosen width, never a partial slide position.
                            view.commit_details_width(px(f32::from(view.presentation.details_width)), cx);
                        }
                        cx.notify();
                    }
                });
            });
        }).absolute().size_full())
        .into_any_element()
    }

    pub(super) fn clear_details_inspection(&mut self) {
        self.details.selected = None;
        self.details.index = None;
        self.details.at = None;
        self.details.origin = None;
        self.details.drag = None;
        self.details.closing = false;
        self.details.scroll.scroll_to(px(0.));
    }

    /// The pinned idle panel uses the same accepted archive-wide projection as
    /// Continue Reading, independent of the header preview preference/search.
    pub(super) fn request_details_preview(&self, cx: &mut Context<Self>) {
        if !self.presentation.details_pinned {
            return;
        }
        let Some(presented) = &self.presented else {
            return;
        };
        let Library::Ready(snapshot) = &presented.library else {
            return;
        };
        let index = presented.index.clone();
        if index.continuation.get().is_some()
            || index.details_preview_requested.swap(true, Ordering::AcqRel)
        {
            return;
        }
        let snapshot = snapshot.clone();
        let root = presented.archive.root.clone();
        let work = cx.background_spawn(async move {
            let books = index.books.get_or_init(|| {
                Arc::new(BookIndex::read_snapshot(&snapshot, &root, &index.retired))
            });
            if !index.retired.load(Ordering::Acquire) {
                index.continuation.get_or_init(|| {
                    books
                        .cached_continuation()
                        .map(Arc::<[domain::book_query::ContinueBook]>::from)
                        .map_err(Arc::new)
                });
            }
            index
        });
        cx.spawn(async move |view, cx| {
            let index = work.await;
            let _ = view.update(cx, |view, cx| {
                if view
                    .presented
                    .as_ref()
                    .is_some_and(|p| Arc::ptr_eq(&p.index, &index))
                {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn set_details_book(&mut self, index: Arc<BookIndex>, at: Option<usize>) {
        self.details.index = Some(index);
        self.details.at = at;
    }

    /// Resolve selection against a replacement index exactly once. While a
    /// replacement is preparing, old identity and reading data stay hidden.
    fn sync_details(&mut self) {
        if self.selected.mode {
            let selected = if self.presentation.details_pinned && self.selected.len() == 1 {
                self.selected.ids.iter().next().cloned()
            } else {
                None
            };
            if selected != self.details.selected {
                self.clear_details_inspection();
                self.details.selected = selected;
            }
        }
        let Some(id) = self.details.selected.clone() else {
            return;
        };
        let current = self
            .presented
            .as_ref()
            .and_then(|presented| presented.index.books.get())
            .cloned();
        if let Some(index) = current {
            if self
                .details
                .index
                .as_ref()
                .is_none_or(|previous| !Arc::ptr_eq(previous, &index))
            {
                let at = index.books().iter().position(|book| book.id == id);
                if at.is_none() && self.presentation.details_pinned {
                    self.details.selected = None;
                    self.details.origin = None;
                }
                self.set_details_book(index, at);
            }
        } else if self.details.index.take().is_some() {
            self.details.at = None;
        }
    }

    fn idle_details(
        &mut self,
        panel_width: Pixels,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let index = self.presented.as_ref()?.index.clone();
        let (Some(books), Some(entries)) = (index.books.get(), index.continuation.get()) else {
            if matches!(self.presented.as_ref()?.library, Library::Ready(_)) {
                return Some(
                    ui::loading(
                        div().id("details-preview-pending").min_h(rems(160. / 16.)),
                        &self.details.focus.as_ref()?.reading,
                        true,
                        "Book details",
                        theme,
                        &self.modality,
                    )
                    .into_any_element(),
                );
            }
            return None;
        };
        let entries = match entries {
            Ok(entries) => entries,
            Err(_) => {
                return Some(
                    div()
                        .id("details-preview-error")
                        .text_color(theme.colors.muted)
                        .child(gpui::text!("Reading information could not be loaded."))
                        .into_any_element(),
                );
            }
        };
        let (first, rest) = entries.split_first()?;
        let rest = &rest[..rest.len().min(3)];
        let book = &books.books()[first.at];
        let progress = super::collection::progress_percent(book)?;
        let focus = self.details.focus.as_ref()?.clone();
        let width = rems(164. / 16.)
            .to_pixels(window.rem_size())
            .min((panel_width - rems(60. / 16.).to_pixels(window.rem_size())).max(px(1.)));
        let picture = cover(
            self.covers.show(book),
            size(width, width * 1.5),
            gpui::Size::default(),
            ui::layout::radius::MENU,
            px(30.),
            None,
            None,
            theme,
        );
        let mut body = div()
            .id("details-last-read")
            .flex()
            .flex_col()
            .min_w_0()
            .gap(rems(14. / 16.))
            .child(div().flex().justify_center().child(picture))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .text_center()
                    .gap(rems(5. / 16.))
                    .child(
                        div()
                            .id("details-preview-title")
                            .role(Role::Heading)
                            .aria_level(2)
                            .typography(TypeRole::SectionTitle.style(), theme)
                            .text_color(theme.colors.text_strong)
                            .aria_label(book.title.clone())
                            .child(gpui::text!(book.title.clone())),
                    )
                    .children(book.author.clone().map(|author| {
                        div()
                            .text_color(theme.colors.muted)
                            .child(gpui::text!(author))
                    }))
                    .child(
                        div()
                            .text_color(theme.colors.muted)
                            .child(gpui::text!(format!("Last read · {progress}% read"))),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(rems(8. / 16.))
                    .child(
                        ui::icon_label_button(
                            Control {
                                id: "details-preview-read",
                                label: "Continue reading".into(),
                                description: None,
                                focus: &focus.preview_read,
                                availability: Availability::Unavailable(
                                    "Reading is not available in the native Library yet.",
                                ),
                            },
                            ButtonVariant::Primary,
                            IconRole::Book,
                            theme,
                            &self.modality,
                            window,
                            |_, _| {},
                        )
                        .w_full(),
                    )
                    .child(
                        ui::icon_label_button(
                            Control {
                                id: "details-preview-inspect",
                                label: "View book details".into(),
                                description: None,
                                focus: &focus.preview_inspect,
                                availability: Availability::Available,
                            },
                            ButtonVariant::Secondary,
                            IconRole::Info,
                            theme,
                            &self.modality,
                            window,
                            Self::details_action(book.id.clone(), cx),
                        )
                        .w_full()
                        .debug_selector(|| "details-preview-inspect".into()),
                    ),
            );
        if let Some(description) = book
            .metadata
            .description
            .as_ref()
            .filter(|text| !text.trim().is_empty())
        {
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(rems(8. / 16.))
                    .child(
                        div()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(gpui::text!("Description")),
                    )
                    .child(
                        div()
                            .text_color(theme.colors.muted)
                            .child(gpui::text!(description.clone())),
                    ),
            );
        }
        if let Some(date) = book.facts.last_opened_at_ms.and_then(local_date) {
            body = body.child(
                div()
                    .text_center()
                    .text_color(theme.colors.muted)
                    .child(gpui::text!(format!("Last opened {date}"))),
            );
        }
        if !rest.is_empty() {
            let mut list = div()
                .id("details-also-in-progress")
                .role(Role::Group)
                .aria_label("Also in progress")
                .flex()
                .flex_col()
                .gap(rems(8. / 16.))
                .child(
                    div()
                        .id("details-also-heading")
                        .role(Role::Heading)
                        .aria_level(3)
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(gpui::text!("Also in progress")),
                );
            for (entry, focus) in rest.iter().zip(&focus.preview_items) {
                let book = &books.books()[entry.at];
                let Some(percent) = super::collection::progress_percent(book) else {
                    continue;
                };
                let bounds = size(
                    rems(42. / 16.).to_pixels(window.rem_size()),
                    rems(63. / 16.).to_pixels(window.rem_size()),
                );
                let picture = cover(
                    self.covers.show(book),
                    bounds,
                    gpui::Size::default(),
                    ui::layout::radius::SMALL,
                    px(16.),
                    None,
                    None,
                    theme,
                );
                let card = ui::collection_activation(
                    ui::collection_item(
                        Control {
                            id: "details-preview-book",
                            label: book.title.clone().into(),
                            description: None,
                            focus,
                            availability: Availability::Available,
                        },
                        Some(format!("Reading progress {percent} percent").into()),
                        false,
                        Vec::new(),
                        rems(6. / 16.).to_pixels(window.rem_size()),
                        theme,
                        &self.modality,
                        window,
                    ),
                    focus,
                    &self.modality,
                    Self::details_action(book.id.clone(), cx),
                )
                .flex()
                .items_center()
                .gap(rems(10. / 16.))
                .p(rems(8. / 16.))
                .w_full()
                .rounded(ui::layout::radius::CONTROL)
                .border(ui::layout::BORDER)
                .border_color(theme.colors.divider)
                .bg(theme.colors.tinted_surface(0.46))
                .child(picture)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .min_w_0()
                        .flex_1()
                        .gap(rems(3. / 16.))
                        .child(
                            div()
                                .truncate()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .child(book.title.clone()),
                        )
                        .children(book.author.clone().map(|author| {
                            div()
                                .truncate()
                                .text_color(theme.colors.muted)
                                .child(gpui::text!(author))
                        }))
                        .child(
                            div()
                                .text_color(theme.colors.accent)
                                .child(format!("{percent}%")),
                        ),
                );
                list = list.child(
                    div()
                        .id(gpui::SharedString::from(format!(
                            "details-resume:{}",
                            book.id.as_str()
                        )))
                        .child(card),
                );
            }
            body = body.child(list);
        }
        Some(
            body.child(
                div()
                    .text_center()
                    .text_color(theme.colors.muted)
                    .child(gpui::text!("Select another book to view its details.")),
            )
            .into_any_element(),
        )
    }

    pub(super) fn render_details(
        &mut self,
        panel_width: Pixels,
        docked: bool,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.sync_details();
        let visible = self.details.selected.is_some() && !self.selected.mode;
        let open = docked || (visible && !self.details.closing);
        let progress = ui::tween(
            "book-details-slide",
            if !open {
                0.
            } else if let Some(drag) = &self.details.drag {
                (drag.width / panel_width).min(1.)
            } else {
                1.
            },
            ui::EMPHASIZED,
            theme.animate && visible && !docked && self.details.drag.is_none(),
            window,
            cx,
        );
        if self.details.closing && (progress <= 0. || docked) {
            self.details = Details {
                focus: self.details.focus.take(),
                ..Default::default()
            };
        }
        if !open && progress <= 0. {
            return None;
        }
        self.ensure_details_focus(cx);
        let focus = self.details.focus.as_ref()?.clone();
        let details_index = self.details.index.clone();
        let book = details_index
            .as_ref()
            .zip(self.details.at)
            .map(|(index, at)| &index.books()[at]);
        let body = if (self.selected.mode && self.selected.len() != 1)
            || self.details.selected.is_none()
        {
            if docked
                && !self.selected.mode
                && let Some(preview) = self.idle_details(panel_width, theme, window, cx)
            {
                preview
            } else {
                let (heading, description) = if self.selected.mode {
                    (
                        if self.selected.len() == 0 {
                            "No books selected".to_owned()
                        } else {
                            format!("{} books selected", self.selected.len())
                        },
                        "Use the selection bar to manage your selection.",
                    )
                } else {
                    (
                        "Book details".to_owned(),
                        if self
                            .presented
                            .as_ref()
                            .and_then(|p| p.index.books.get())
                            .is_some_and(|index| index.books().is_empty())
                        {
                            "Book details appear here after you add and select a book."
                        } else {
                            "Select a book to see its description, reading progress, and metadata."
                        },
                    )
                };
                div()
                    .id("details-empty")
                    .flex()
                    .flex_col()
                    .items_center()
                    .text_center()
                    .pt(rems(54. / 16.))
                    .children((!self.selected.mode || self.selected.len() == 0).then(|| {
                        ui::icon(IconRole::Book, theme)
                            .size(rems(32. / 16.))
                            .text_color(theme.colors.muted)
                            .mb(rems(12. / 16.))
                    }))
                    .child(
                        div()
                            .id("details-empty-heading")
                            .role(Role::Heading)
                            .aria_level(2)
                            .typography(TypeRole::SmallTitle.style(), theme)
                            .text_color(theme.colors.text_strong)
                            .child(gpui::text!(heading)),
                    )
                    .child(
                        div()
                            .mt(rems(8. / 16.))
                            .typography(TypeRole::SupportingBody.style(), theme)
                            .text_color(theme.colors.muted)
                            .child(gpui::text!(description)),
                    )
                    .into_any_element()
            }
        } else if let Some(book) = book {
            let shown = self.covers.show(book);
            let reading = book.facts;
            let width = rems(164. / 16.).to_pixels(window.rem_size()).min(
                (panel_width - rems(60. / 16.).to_pixels(window.rem_size())).max(gpui::px(1.)),
            );
            let picture = cover(
                shown,
                size(width, width * 1.5),
                gpui::Size::default(),
                ui::layout::radius::MENU,
                gpui::px(30.),
                None,
                None,
                theme,
            );
            let available = book.presence == Presence::Available;
            let reading_label = if !reading.reading_ready {
                "Could not load reading information".to_owned()
            } else if !reading.status_known {
                "Saved progress is unavailable".to_owned()
            } else {
                match reading.status {
                    ReadingStatus::Unread => "Unread".to_owned(),
                    ReadingStatus::Completed => "Completed · 100%".to_owned(),
                    ReadingStatus::InProgress(_) => super::collection::progress_percent(book)
                        .map_or_else(
                            || "Reading".to_owned(),
                            |percent| format!("Reading · {percent}%"),
                        ),
                }
            };
            let reading_region = div()
                .id("details-reading")
                .flex()
                .items_center()
                .justify_center()
                .gap(rems(6. / 16.))
                .min_h(rems(32. / 16.))
                .child(
                    div()
                        .id("details-progress-pill")
                        .role(Role::Label)
                        .aria_label(reading_label.clone())
                        .flex()
                        .items_center()
                        .justify_center()
                        .min_h(rems(24. / 16.))
                        .px(rems(10. / 16.))
                        .rounded_full()
                        .border(ui::layout::BORDER)
                        .border_color(theme.colors.accent_border)
                        .bg(theme.colors.accent_soft)
                        .typography(TypeRole::Meta.style(), theme)
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(theme.colors.text)
                        .child(gpui::Text::new_inaccessible(reading_label.into())),
                )
                .children(reading.can_clear_progress.then(|| {
                    ui::icon_button(
                        Control {
                            id: "details-clear-progress",
                            label: "Clear reading progress".into(),
                            description: None,
                            focus: &focus.reset,
                            availability: self.details_reading_availability(book),
                        },
                        IconRole::Reset,
                        theme,
                        &self.modality,
                        window,
                        self.reading_action_for(book.id.clone(), ReadingAction::Reset, true, cx),
                    )
                    .size(ui::ControlSize::Compact.height())
                    .min_h(ui::ControlSize::Compact.height())
                    .debug_selector(|| "details-clear-progress".into())
                }));
            // Reset removes its own control. Keep focus in the inspected panel.
            if (!reading.can_clear_progress && focus.reset.is_focused(window))
                || (Self::completion_action(book).is_none() && focus.completion.is_focused(window))
            {
                window.focus(&focus.favorite, cx);
            }
            let mut body = div()
                .flex()
                .flex_col()
                .min_w_0()
                .gap(rems(14. / 16.))
                .child(div().flex().justify_center().child(picture))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .min_w_0()
                        .w_full()
                        .overflow_hidden()
                        .text_center()
                        .gap(rems(5. / 16.))
                        .child(
                            div()
                                .id("details-title")
                                .role(Role::Heading)
                                .aria_level(2)
                                .aria_label(book.title.clone())
                                .min_w_0()
                                .w_full()
                                .whitespace_normal()
                                .typography(TypeRole::SectionTitle.style(), theme)
                                .text_color(theme.colors.text_strong)
                                .child(gpui::text!(book.title.clone())),
                        )
                        .children(book.author.as_ref().map(|author| {
                            div()
                                .min_w_0()
                                .w_full()
                                .whitespace_normal()
                                .text_color(theme.colors.muted)
                                .child(gpui::text!(author.clone()))
                        }))
                        .child(reading_region),
                );
            if available {
                let label = if reading.has_current_position {
                    "Continue reading"
                } else {
                    "Read book"
                };
                let reason = if reading.reading_ready {
                    "Reading is not available in the native Library yet."
                } else {
                    "Reading information could not be loaded."
                };
                body = body.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(rems(8. / 16.))
                        .child(
                            ui::icon_label_button(
                                Control {
                                    id: "details-read",
                                    label: label.into(),
                                    description: None,
                                    focus: &focus.read,
                                    availability: Availability::Unavailable(reason),
                                },
                                ButtonVariant::Primary,
                                IconRole::Book,
                                theme,
                                &self.modality,
                                window,
                                |_, _| {},
                            )
                            .w_full(),
                        )
                        .children(Self::completion_action(book).map(|action| {
                            ui::icon_label_button(
                                Control {
                                    id: "details-completion",
                                    label: if book.facts.manually_marked_read {
                                        "Undo mark as read"
                                    } else {
                                        "Mark as read"
                                    }
                                    .into(),
                                    description: None,
                                    focus: &focus.completion,
                                    availability: self.details_reading_availability(book),
                                },
                                ButtonVariant::Secondary,
                                IconRole::Check,
                                theme,
                                &self.modality,
                                window,
                                self.reading_action_for(book.id.clone(), action, true, cx),
                            )
                            .w_full()
                            .debug_selector(|| "details-completion".into())
                        })),
                );
            } else {
                let message = match book.presence {
                    Presence::Missing => "Book file missing",
                    Presence::Unreadable => "Book file cannot be read",
                    Presence::Unchecked => "Book file could not be checked",
                    Presence::Available => unreachable!(),
                };
                let view = cx.weak_entity();
                body = body.child(
                    div()
                        .id("details-unavailable")
                        .role(Role::Status)
                        .flex()
                        .flex_col()
                        .gap(rems(6. / 16.))
                        .border(ui::layout::BORDER)
                        .border_color(theme.colors.divider)
                        .rounded(ui::layout::radius::CONTROL)
                        .p(rems(12. / 16.))
                        .child(
                            div()
                                .text_color(theme.colors.text_strong)
                                .child(gpui::text!(message)),
                        )
                        .child(ui::button(
                            Control {
                                id: "details-rescan",
                                label: "Rescan".into(),
                                description: None,
                                focus: &focus.rescan,
                                availability: if self.freshness == Freshness::Refreshing {
                                    Availability::Unavailable(super::SCAN_BUSY)
                                } else {
                                    Availability::Available
                                },
                            },
                            ButtonVariant::Secondary,
                            theme,
                            &self.modality,
                            window,
                            move |_, cx| {
                                let _ = view.update(cx, |view, cx| {
                                    view.details = Details::default();
                                    view.confirming_rescan = true;
                                    cx.notify();
                                });
                            },
                        )),
                );
            }
            if reading.reading_ready && reading.position_unverified {
                body = body.child(div().text_color(theme.colors.muted).child(gpui::text!(
                    "The saved reading position could not be verified against the current book file."
                )));
            }
            if self.reading_failure.as_ref() == Some(&book.id) {
                body = body.child(
                    div()
                        .id("details-reading-failure")
                        .role(Role::Status)
                        .text_color(theme.colors.failure.text)
                        .child(gpui::text!("Reading change could not be saved.")),
                );
            }
            body.child(metadata(book, theme)).into_any_element()
        } else {
            let pending = self.details.index.is_none()
                && self
                    .presented
                    .as_ref()
                    .is_some_and(|presented| matches!(presented.library, Library::Ready(_)));
            ui::loading(
                div()
                    .id("details-pending")
                    .flex_1()
                    .min_h(rems(160. / 16.))
                    .children((!pending).then(|| gpui::text!("This book is no longer available."))),
                &focus.reading,
                pending,
                "Book details",
                theme,
                &self.modality,
            )
            .into_any_element()
        };
        let view = cx.weak_entity();
        let pinned = self.presentation.details_pinned;
        let pin_view = cx.weak_entity();
        let pin = ui::icon_button(
            Control {
                id: "pin-details",
                label: if pinned {
                    "Unpin book details"
                } else {
                    "Pin book details"
                }
                .into(),
                description: None,
                focus: &focus.pin,
                availability: Availability::Available,
            },
            if pinned {
                IconRole::Unpin
            } else {
                IconRole::Pin
            },
            theme,
            &self.modality,
            window,
            move |window, cx| {
                let _ = pin_view.update(cx, |view, cx| {
                    view.cancel_details_resize(cx);
                    view.presentation.details_pinned = !pinned;
                    view.request_details_preview(cx);
                    if pinned && (view.details.selected.is_none() || view.selected.mode) {
                        window.focus(&view.focus.owner, cx);
                    }
                    let save = view.actions.pin_details;
                    cx.defer(move |cx| save(!pinned, cx));
                    cx.notify();
                });
            },
        )
        .aria_toggled(gpui::Toggled::from(pinned))
        .debug_selector(|| "pin-details".into());
        let favorite = book
            .filter(|_| !self.details.closing && (!self.selected.mode || self.selected.len() == 1))
            .map(|book| {
                self.favorite_button(
                    ui::FavoritePlacement::Details,
                    book,
                    &focus.favorite,
                    theme,
                    window,
                    cx,
                )
                .into_any_element()
            });
        let resize = self.details_resize_handle(
            &focus.resize,
            (panel_width * progress).round(),
            theme,
            window,
            cx,
        );
        Some(ui::drawer(
            ui::Dialog {
                id: "book-details",
                title: "Book details".into(),
                description: None,
                focus: &focus.panel,
                initial: &focus.close,
                fallback: self.details.origin.as_ref().unwrap_or(&self.focus.owner),
                dismiss: ui::Dismiss::Cancel(Rc::new(move |_, cx| {
                    let _ = view.update(cx, |view, cx| {
                        view.details.drag = None;
                        view.details.closing = true;
                        cx.notify();
                    });
                })),
            },
            body,
            ui::Drawer {
                width: panel_width,
                docked,
                progress,
                closing: self.details.closing,
                header_action: pin.into_any_element(),
                secondary_action: favorite,
                resize,
                scroll: self.details.scroll.clone(),
            },
            theme,
            &self.modality,
            window,
            cx,
        ))
    }
}

fn field(
    id: &'static str,
    label: &'static str,
    icon: IconRole,
    value: Div,
    theme: &Theme,
) -> gpui::Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_start()
        .min_w_0()
        .gap(rems(18. / 16.))
        .border_t(ui::layout::BORDER)
        .border_color(theme.colors.divider)
        .py(rems(13. / 16.))
        .typography(TypeRole::Meta.style(), theme)
        .child(
            div()
                .flex_none()
                .flex()
                .items_start()
                .gap(rems(8. / 16.))
                .text_color(theme.colors.muted)
                .child(ui::icon(icon, theme).text_color(theme.colors.muted))
                .child(gpui::text!(label)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .whitespace_normal()
                .overflow_hidden()
                .text_right()
                .text_color(theme.colors.text)
                .child(value),
        )
}

fn metadata(book: &IndexedBook, theme: &Theme) -> Div {
    let mut content = div().flex().flex_col().min_w_0();
    if let Some(description) = book
        .metadata
        .description
        .as_ref()
        .filter(|text| !text.trim().is_empty())
    {
        content = content.child(
            div()
                .flex()
                .flex_col()
                .min_w_0()
                .gap(rems(8. / 16.))
                .mb(rems(20. / 16.))
                .child(
                    div()
                        .id("details-description")
                        .role(Role::Heading)
                        .aria_level(3)
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(gpui::text!("Description")),
                )
                .child(
                    div()
                        .min_w_0()
                        .whitespace_normal()
                        .overflow_hidden()
                        .text_color(theme.colors.muted)
                        .child(gpui::text!(description.clone())),
                ),
        );
    }
    // As in the legacy drawer, the path and file size share a single File
    // row. Other EPUB fields belong to the metadata editor (Branch J).
    let mut file = div()
        .flex()
        .flex_col()
        .min_w_0()
        .gap(rems(5. / 16.))
        .child(gpui::text!(book.path.to_string_lossy().into_owned()));
    if let Some(source) = book.source {
        file = file.child(
            div()
                .text_color(theme.colors.muted)
                .child(gpui::text!(file_size(source.bytes))),
        );
    }
    let mut facts = div()
        .flex()
        .flex_col()
        .min_w_0()
        .border_b(ui::layout::BORDER)
        .border_color(theme.colors.divider)
        .child(field("details-file", "File", IconRole::File, file, theme));
    if book.facts.reading_ready
        && let Some(date) = book.facts.last_opened_at_ms.and_then(local_date)
    {
        facts = facts.child(field(
            "details-last-opened",
            "Last opened",
            IconRole::Time,
            div().child(gpui::text!(date)),
            theme,
        ));
    }
    content.child(facts)
}

fn file_size(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} bytes")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KiB", bytes as f64 / 1024.)
    } else if bytes < 1024 * 1024 * 1024 {
        format!("{:.1} MiB", bytes as f64 / (1024. * 1024.))
    } else {
        format!("{:.1} GiB", bytes as f64 / (1024. * 1024. * 1024.))
    }
}
