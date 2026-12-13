//! The selected book's details. Catalog facts are already inspected by the
//! accepted snapshot; only the selected book's reading record needs a read.
use std::{io, rc::Rc, sync::Arc};

use domain::{
    book_catalog::BookId,
    book_query::{BookIndex, IndexedBook, Presence, local_date},
    reading_records::{ReadingDetails, ReadingRecords, ReadingStatus},
};
use gpui::{
    AnyElement, App, AppContext, Context, Div, FocusHandle, InteractiveElement, IntoElement,
    MouseButton, MouseMoveEvent, MouseUpEvent, ParentElement, Pixels, Role,
    StatefulInteractiveElement, Styled, Window, canvas, div, px, rems, size,
};
use ui::{
    Availability, ButtonVariant, Control, IconRole, Readiness, Scoped, Theme, TypeRole, Typography,
};

use super::{Freshness, Library, LibraryView, collection::cover};

#[derive(Default)]
pub(super) struct Details {
    closing: bool,
    selected: Option<BookId>,
    index: Option<Arc<BookIndex>>,
    at: Option<usize>,
    reading: Scoped<BookId, ReadingDetails, io::Error>,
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
                view.set_details_book(index, Some(at), cx);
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
            true, theme, &self.modality, window,
            move |value, _, cx| {
                let _ = view.update(cx, |view, cx| {
                    view.cancel_details_resize(cx);
                    view.commit_details_width(px(value as f32), cx);
                });
            },
        )
        .debug_selector(|| "resize-details".into())
        .absolute().left_0().top_0().h_full().w(px(6.))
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

    fn set_details_book(
        &mut self,
        index: Arc<BookIndex>,
        at: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        self.details.index = Some(index.clone());
        self.details.at = at;
        self.details.reading = Scoped::default();
        let (Some(at), Some(presented)) = (at, &self.presented) else {
            return;
        };
        let book = &index.books()[at];
        let id = book.id.clone();
        let path = (book.presence == Presence::Available).then(|| book.path.clone());
        let root = presented.archive.root.clone();
        let scope = id.clone();
        let work = cx.background_spawn(async move {
            ReadingRecords::open(&root)?.details(id.as_str(), path.as_deref())
        });
        self.details
            .reading
            .load(scope, work, |view: &mut Self| &mut view.details.reading, cx);
    }

    /// Resolve selection against a replacement index exactly once. While a
    /// replacement is preparing, old identity and reading data stay hidden.
    fn sync_details(&mut self, cx: &mut Context<Self>) {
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
                self.set_details_book(index, at, cx);
            }
        } else if self.details.index.take().is_some() {
            self.details.at = None;
            self.details.reading = Scoped::default();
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
        self.sync_details(cx);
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
            let reading = self.details.reading.readiness();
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
                false,
                theme,
            );
            let available = book.presence == Presence::Available;
            let reading_label = match reading {
                Readiness::Ready(ref value) => match value.value.status {
                    Some(ReadingStatus::Unread) => Some("Unread".to_owned()),
                    Some(ReadingStatus::Completed) => Some("Completed · 100%".to_owned()),
                    Some(ReadingStatus::InProgress(progress)) => Some(format!(
                        "Reading · {}%",
                        ((progress.basis_points() + 50) / 100).clamp(1, 99)
                    )),
                    None => Some("Saved progress is unavailable".to_owned()),
                },
                Readiness::Failed(_) => Some("Could not load reading information".to_owned()),
                _ => None,
            };
            let reading_region = ui::loading(
                div()
                    .id("details-reading")
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .min_h(rems(32. / 16.))
                    .children(reading_label.map(|label| gpui::text!(label))),
                &focus.reading,
                matches!(reading, Readiness::Pending | Readiness::Idle),
                "Reading information",
                theme,
                &self.modality,
            );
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
                let (label, reason) = match reading {
                    Readiness::Ready(ref value) if value.value.has_current_position => (
                        "Continue reading",
                        "Reading is not available in the native Library yet.",
                    ),
                    Readiness::Ready(_) => (
                        "Read book",
                        "Reading is not available in the native Library yet.",
                    ),
                    Readiness::Failed(_) => {
                        ("Read book", "Reading information could not be loaded.")
                    }
                    _ => ("Read book", "Reading information is not ready."),
                };
                body = body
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
                            IconRole::Play,
                            theme,
                            &self.modality,
                            window,
                            |_, _| {},
                        )
                        .w_full(),
                    )
                    .child(
                        div()
                            .text_color(theme.colors.muted)
                            .typography(TypeRole::Caption.style(), theme)
                            .child(gpui::text!(reason)),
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
            if let Readiness::Ready(value) = reading
                && value.value.position_unverified
            {
                body = body.child(div().text_color(theme.colors.muted).child(gpui::text!(
                    "The saved reading position could not be verified against the current book file."
                )));
            }
            body.child(metadata(book, &self.details.reading, theme))
                .into_any_element()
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

fn field(label: &'static str, value: String, theme: &Theme) -> Div {
    div()
        .flex()
        .min_w_0()
        .gap(rems(12. / 16.))
        .border_t(ui::layout::BORDER)
        .border_color(theme.colors.divider)
        .py(rems(12. / 16.))
        .typography(TypeRole::Meta.style(), theme)
        .child(
            div()
                .flex_none()
                .w(rems(88. / 16.))
                .text_color(theme.colors.muted)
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
                .child(gpui::text!(value)),
        )
}

fn metadata(
    book: &IndexedBook,
    reading: &Scoped<BookId, ReadingDetails, io::Error>,
    theme: &Theme,
) -> Div {
    let data = &book.metadata;
    let mut content = div().flex().flex_col().min_w_0();
    if let Some(description) = data
        .description
        .as_ref()
        .filter(|text| !text.trim().is_empty())
    {
        content = content.child(
            div()
                .flex()
                .flex_col()
                .min_w_0()
                .gap(rems(6. / 16.))
                .mb(rems(1.))
                .child(
                    div()
                        .id("details-description")
                        .role(Role::Heading)
                        .aria_level(3)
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
    for (label, value) in [
        ("Series", &data.series),
        ("Volume", &data.volume),
        ("Publisher", &data.publisher),
        ("Language", &data.language),
        ("Published", &data.date),
        ("Identifier", &data.identifier),
    ] {
        if let Some(value) = value.as_ref().filter(|text| !text.trim().is_empty()) {
            content = content.child(div().id(label).child(field(label, value.clone(), theme)));
        }
    }
    if !data.subjects.is_empty() {
        content = content.child(div().id("subjects").child(field(
            "Subjects",
            data.subjects.join(", "),
            theme,
        )));
    }
    content = content.child(div().id("file").child(field(
        "File",
        book.path.to_string_lossy().into_owned(),
        theme,
    )));
    if let Some(source) = book.source {
        let bytes = source.bytes;
        // Preserve the exact byte count for small files.
        content = content.child(div().id("file-size").child(field(
            "Size",
            file_size(bytes),
            theme,
        )));
    }
    if let Readiness::Ready(value) = reading.readiness()
        && let Some(date) = value.value.last_opened_at_ms.and_then(local_date)
    {
        content = content.child(
            div()
                .id("last-opened")
                .child(field("Last opened", date, theme)),
        );
    }
    content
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
