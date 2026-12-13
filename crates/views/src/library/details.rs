//! The selected book's details. Catalog facts are already inspected by the
//! accepted snapshot, including the accepted reading projection.
use std::{rc::Rc, sync::Arc};

use domain::{
    book_catalog::BookId,
    book_query::{BookIndex, IndexedBook, Presence, local_date},
    reading_records::ReadingStatus,
};
use gpui::{
    AnyElement, App, Context, Div, FocusHandle, InteractiveElement, IntoElement, MouseButton,
    MouseMoveEvent, MouseUpEvent, ParentElement, Pixels, Role, StatefulInteractiveElement, Styled,
    Window, canvas, div, px, rems, size,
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

    fn set_details_book(&mut self, index: Arc<BookIndex>, at: Option<usize>) {
        self.details.index = Some(index);
        self.details.at = at;
    }

    /// Resolve selection against a replacement index exactly once. While a
    /// replacement is preparing, old identity and reading data stay hidden.
    fn sync_details(&mut self) {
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
        let focus = self.details.focus.as_ref()?;
        let book = self
            .details
            .index
            .as_ref()
            .zip(self.details.at)
            .map(|(index, at)| &index.books()[at]);
        let body = if self.selected.mode || self.details.selected.is_none() {
            let (heading, description) = if self.selected.mode {
                (
                    if self.selected.len() == 1 {
                        "1 book selected".to_owned()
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
                .gap(rems(8. / 16.))
                .pt(rems(54. / 16.))
                .child(
                    div()
                        .typography(TypeRole::DialogTitle.style(), theme)
                        .child(gpui::text!(heading)),
                )
                .child(
                    div()
                        .text_color(theme.colors.muted)
                        .child(gpui::text!(description)),
                )
                .into_any_element()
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
                    ReadingStatus::InProgress(progress) => format!(
                        "Reading · {}%",
                        ((progress.basis_points() + 50) / 100).clamp(1, 99)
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
                        self.reading_action(book.id.clone(), ReadingAction::Reset, cx),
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
                                self.reading_action(book.id.clone(), action, cx),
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
                    if pinned && view.details.selected.is_none() {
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
            .filter(|_| !self.selected.mode && !self.details.closing)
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
