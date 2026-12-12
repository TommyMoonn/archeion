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
    ParentElement, Role, StatefulInteractiveElement, Styled, Window, div, rems, size,
};
use ui::{
    Availability, ButtonVariant, Control, IconRole, Readiness, Scoped, Theme, TypeRole, Typography,
};

use super::{Freshness, Library, LibraryView, collection::cover};

#[derive(Default)]
pub(super) struct Details {
    selected: Option<BookId>,
    index: Option<Arc<BookIndex>>,
    at: Option<usize>,
    reading: Scoped<BookId, ReadingDetails, io::Error>,
    focus: Option<Focus>,
}

struct Focus {
    panel: FocusHandle,
    close: FocusHandle,
    reading: FocusHandle,
    read: FocusHandle,
    rescan: FocusHandle,
}

impl LibraryView {
    pub(super) fn details_action(
        id: BookId,
        cx: &mut Context<Self>,
    ) -> impl Fn(&mut Window, &mut App) + 'static {
        let view = cx.weak_entity();
        move |_, cx| {
            let _ = view.update(cx, |view, cx| {
                if view.confirming_rescan || !view.selected.is_empty() {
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
                if view.details.selected.as_ref() == Some(&id) {
                    return;
                }
                view.details = Details {
                    selected: Some(id.clone()),
                    focus: Some(Focus {
                        panel: cx.focus_handle(),
                        close: cx.focus_handle().tab_stop(true),
                        reading: cx.focus_handle(),
                        read: cx.focus_handle(),
                        rescan: cx.focus_handle().tab_stop(true),
                    }),
                    ..Default::default()
                };
                view.set_details_book(index, Some(at), cx);
                cx.notify();
            });
        }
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
                self.set_details_book(index, at, cx);
            }
        } else if self.details.index.take().is_some() {
            self.details.at = None;
            self.details.reading = Scoped::default();
        }
    }

    pub(super) fn render_details(
        &mut self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.details.selected.as_ref()?;
        self.sync_details(cx);
        let focus = self.details.focus.as_ref()?;
        let book = self
            .details
            .index
            .as_ref()
            .zip(self.details.at)
            .map(|(index, at)| &index.books()[at]);
        let body = if let Some(book) = book {
            let shown = self.covers.show(book);
            let reading = self.details.reading.readiness();
            let width = rems(164. / 16.).to_pixels(window.rem_size()).min(
                (self.modality.content_size(window).width
                    - rems(60. / 16.).to_pixels(window.rem_size()))
                .max(gpui::px(1.)),
            );
            let picture = cover(
                shown,
                size(width, width * 1.5),
                ui::layout::radius::MENU,
                gpui::px(30.),
                None,
                false,
                theme,
            );
            let available = book.presence == Presence::Available;
            let reading_status = match reading {
                Readiness::Ready(ref value) => match value.value.status {
                    Some(ReadingStatus::Unread) if value.value.has_current_position => None,
                    Some(ReadingStatus::Unread) => {
                        Some(progress_pill("Unread".into(), None, theme))
                    }
                    Some(ReadingStatus::Completed) => {
                        Some(progress_pill("100%".into(), Some(100), theme))
                    }
                    Some(ReadingStatus::InProgress(progress)) => {
                        let percent = ((progress.basis_points() + 50) / 100).clamp(1, 99);
                        Some(progress_pill(
                            format!("{percent}%"),
                            Some(percent.into()),
                            theme,
                        ))
                    }
                    None => Some(reading_note(
                        "Saved reading position could not be verified.",
                        theme,
                    )),
                },
                Readiness::Failed(_) => {
                    Some(reading_note("Could not load reading information", theme))
                }
                _ => None,
            };
            let reading_region = ui::loading(
                div()
                    .id("details-reading")
                    .flex()
                    .items_center()
                    .justify_center()
                    .mt(rems(13. / 16.))
                    .min_h(rems(24. / 16.))
                    .children(reading_status),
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
                .gap(rems(22. / 16.))
                .child(div().flex().justify_center().child(picture))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .min_w_0()
                        .w_full()
                        .overflow_hidden()
                        .text_center()
                        .gap(rems(8. / 16.))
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
                body = body.child(
                    ui::icon_label_button(
                        Control {
                            id: "details-read",
                            label: label.into(),
                            description: None,
                            focus: &focus.read,
                            availability: Availability::Unavailable(reason),
                        },
                        ButtonVariant::Primary,
                        IconRole::Read,
                        theme,
                        &self.modality,
                        window,
                        |_, _| {},
                    )
                    .w_full(),
                );
            } else {
                let message = match book.presence {
                    Presence::Missing => "Book file missing",
                    Presence::Unreadable => "Book file cannot be read",
                    Presence::Unchecked => "Book file could not be checked",
                    Presence::Available => unreachable!(),
                };
                let view = cx.weak_entity();
                let rescan = ui::button(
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
                );
                body = body.child(ui::notice(
                    "details-unavailable",
                    ui::Tone::Error,
                    message,
                    (book.presence == Presence::Missing)
                        .then(|| "This book was not found in the archive folder.".into()),
                    vec![rescan.into_any_element()],
                    None,
                    theme,
                ));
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
        Some(
            ui::drawer(
                ui::Dialog {
                    id: "book-details",
                    title: "Book details".into(),
                    description: None,
                    focus: &focus.panel,
                    initial: &focus.close,
                    fallback: &self.focus.owner,
                    dismiss: ui::Dismiss::Cancel(Rc::new(move |_, cx| {
                        let _ = view.update(cx, |view, cx| {
                            view.details = Details::default();
                            cx.notify();
                        });
                    })),
                },
                body,
                theme,
                &self.modality,
                window,
                cx,
            )
            .into_any_element(),
        )
    }
}

fn reading_note(message: &'static str, theme: &Theme) -> Div {
    div()
        .min_w_0()
        .whitespace_normal()
        .typography(TypeRole::Caption.style(), theme)
        .text_color(theme.colors.muted)
        .child(gpui::text!(message))
}

fn progress_pill(label: String, percent: Option<u32>, theme: &Theme) -> Div {
    div().child(
        div()
            .id("details-progress-pill")
            .role(Role::Label)
            .aria_label(percent.map_or_else(|| label.clone(), |n| format!("Reading progress {n}%")))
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
            .child(gpui::Text::new_inaccessible(label.into())),
    )
}

fn field(label: &'static str, icon: IconRole, value: Div, theme: &Theme) -> Div {
    div()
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

fn metadata(
    book: &IndexedBook,
    reading: &Scoped<BookId, ReadingDetails, io::Error>,
    theme: &Theme,
) -> Div {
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
        .child(field("File", IconRole::File, file, theme));
    if let Readiness::Ready(value) = reading.readiness()
        && let Some(date) = value.value.last_opened_at_ms.and_then(local_date)
    {
        facts = facts.child(field(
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
