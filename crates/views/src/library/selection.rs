//! Selection belongs to the accepted archive, not to drawn rows or a query.
use std::{
    cell::RefCell,
    collections::HashSet,
    sync::{Arc, Weak},
};

use domain::{
    book_catalog::{BookId, Reconciliation},
    book_query::BookIndex,
};
use gpui::{
    AnyElement, App, Context, FocusHandle, InteractiveElement, IntoElement, Modifiers,
    ParentElement, Pixels, Role, StatefulInteractiveElement, Styled, TextRun, Window, div,
    prelude::FluentBuilder, px, rems,
};
use ui::{Availability, ButtonVariant, Control, IconRole, Readiness, Theme, TypeRole, Typography};

use super::{Books, Collection, LibraryView};

#[derive(Default)]
pub(super) struct Selection {
    pub(super) ids: HashSet<BookId>,
    pub(super) saving: bool,
    pub(super) feedback: Option<gpui::SharedString>,
    pub(super) failed: HashSet<BookId>,
    pub(super) favorite_retry: Option<bool>,
    // Cached by accepted index and invalidated when selected identities change.
    favorite_eligibility: RefCell<Option<(Weak<BookIndex>, [bool; 2])>>,
    anchor: Option<BookId>,
    pub mode: bool,
    origin: Option<FocusHandle>,
    // The accepted result and its selected count. Scrolling and unrelated
    // redraws never walk the complete selected set.
    visible: Option<(Weak<Books>, usize)>,
}

impl Selection {
    pub(super) fn invalidate_count(&mut self) {
        self.visible = None;
        self.anchor = None;
        self.favorite_eligibility.get_mut().take();
    }

    pub(super) fn favorite_eligible(&self, index: &Arc<BookIndex>, value: bool) -> bool {
        let mut cache = self.favorite_eligibility.borrow_mut();
        if cache
            .as_ref()
            .is_none_or(|(old, _)| !std::ptr::eq(old.as_ptr(), Arc::as_ptr(index)))
        {
            let mut eligible = [false; 2];
            for book in index.books() {
                if self.ids.contains(&book.id) && book.facts.reading_ready {
                    eligible[usize::from(!book.facts.favorite)] = true;
                    if eligible == [true, true] {
                        break;
                    }
                }
            }
            *cache = Some((Arc::downgrade(index), eligible));
        }
        cache
            .as_ref()
            .is_some_and(|(_, eligible)| eligible[usize::from(value)])
            || (self.favorite_retry == Some(value) && !self.failed.is_empty())
    }

    pub fn busy(&self) -> bool {
        self.saving
    }
    pub fn contains(&self, id: &BookId) -> bool {
        self.ids.contains(id)
    }
    pub fn len(&self) -> usize {
        self.ids.len()
    }
    pub fn clear(&mut self) {
        self.feedback = None;
        self.failed.clear();
        self.favorite_retry = None;
        self.favorite_eligibility.get_mut().take();
        self.ids.clear();
        self.anchor = None;
        self.visible = None;
    }

    pub fn reconcile(&mut self, snapshot: &Reconciliation) {
        if self.ids.is_empty() && self.anchor.is_none() {
            return;
        }
        // Absent catalog records still have identities and remain selectable
        // (for example, to remove their metadata). Only obsolete IDs are dropped.
        let retained: HashSet<_> = snapshot
            .present
            .iter()
            .map(|book| &book.id)
            .chain(snapshot.absent.iter().map(|book| &book.book.id))
            .collect();
        self.ids.retain(|id| retained.contains(id));
        self.failed.retain(|id| retained.contains(id));
        self.favorite_eligibility.get_mut().take();
        self.visible = None;
        if self
            .anchor
            .as_ref()
            .is_some_and(|id| !retained.contains(id))
        {
            self.anchor = None;
        }
    }

    pub fn toggle(&mut self, id: BookId, range: bool, books: &Arc<Books>) {
        let Some(&target) = books.positions.get(&id) else {
            return;
        };
        if self.busy() {
            return;
        }
        self.feedback = None;
        self.failed.clear();
        self.favorite_retry = None;
        self.favorite_eligibility.get_mut().take();
        self.mode = true;
        let mut visible = self.sync_visible(books);
        if range && let Some(&anchor) = self.anchor.as_ref().and_then(|id| books.positions.get(id))
        {
            for &at in &books.result.books[anchor.min(target)..=anchor.max(target)] {
                visible += usize::from(self.ids.insert(books.index.books()[at].id.clone()));
            }
        } else {
            if self.ids.remove(&id) {
                visible -= 1;
            } else {
                self.ids.insert(id.clone());
                visible += 1;
            }
            self.anchor = Some(id);
        }
        self.visible = Some((Arc::downgrade(books), visible));
    }

    pub fn anchor_from(&mut self, id: &BookId, books: &Books) {
        if self
            .anchor
            .as_ref()
            .is_none_or(|anchor| !books.positions.contains_key(anchor))
        {
            self.anchor = Some(id.clone());
        }
    }

    fn visible_count(&self, books: &Arc<Books>) -> Option<usize> {
        self.visible
            .as_ref()
            .filter(|(source, _)| std::ptr::eq(source.as_ptr(), Arc::as_ptr(books)))
            .map(|(_, count)| *count)
    }

    pub(super) fn sync_visible(&mut self, books: &Arc<Books>) -> usize {
        if let Some(count) = self.visible_count(books) {
            return count;
        }
        let count = self
            .ids
            .iter()
            .filter(|id| books.positions.contains_key(*id))
            .count();
        self.visible = Some((Arc::downgrade(books), count));
        count
    }

    pub(super) fn select_all(&mut self, books: &Arc<Books>, deselect: bool) {
        if self.busy() {
            return;
        }
        self.feedback = None;
        self.failed.clear();
        self.favorite_retry = None;
        self.favorite_eligibility.get_mut().take();
        self.mode = true;
        if deselect {
            self.ids.retain(|id| !books.positions.contains_key(id));
            self.visible = Some((Arc::downgrade(books), 0));
            if self
                .anchor
                .as_ref()
                .is_some_and(|id| !self.ids.contains(id))
            {
                self.anchor = None;
            }
        } else {
            self.ids.extend(
                books
                    .result
                    .books
                    .iter()
                    .map(|&at| books.index.books()[at].id.clone()),
            );
            self.visible = Some((Arc::downgrade(books), books.result.books.len()));
            if self.anchor.is_none() {
                self.anchor = books
                    .result
                    .books
                    .last()
                    .map(|&at| books.index.books()[at].id.clone());
            }
        }
    }
}

impl LibraryView {
    pub(super) fn ready_selection_books(&self) -> Option<&Arc<Books>> {
        if self.folder_overview() || self.destination == Collection::Series {
            return None;
        }
        match self.current_result().readiness() {
            Readiness::Ready(current) => Some(current.value),
            _ => None,
        }
    }

    pub(super) fn begin_selection(&mut self, window: &Window, cx: &mut Context<Self>) {
        if !self.selected.mode {
            self.selected.origin = window.focused(cx);
            self.clear_details_inspection();
            self.selected.mode = true;
        }
    }

    pub(super) fn finish_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let origin = self.selected.origin.take();
        self.selected = Selection::default();
        self.clear_details_inspection();
        if let Some(origin) = origin.filter(|origin| {
            (*origin == self.focus.select_books && !self.folder_overview())
                || self.items.values().any(|item| item.focus == *origin)
        }) {
            window.focus(&origin, cx);
        } else if !self.folder_overview() && self.destination != Collection::SeriesDetail {
            self.focus_search(window, cx);
        } else if self.destination == Collection::SeriesDetail {
            window.focus(&self.focus.series_back, cx);
        } else {
            window.focus(&self.focus.folders, cx);
        }
        cx.notify();
    }

    pub(super) fn book_action(
        id: BookId,
        cx: &mut Context<Self>,
    ) -> impl Fn(Modifiers, &mut Window, &mut App) + 'static + use<> {
        let inspect = Self::details_action(id.clone(), cx);
        let entity = cx.weak_entity();
        move |modifiers, window, cx| {
            let selection = entity
                .update(cx, |view, cx| {
                    if view.confirming_rescan {
                        return true;
                    }
                    if !(view.selected.mode
                        || modifiers.control
                        || modifiers.platform
                        || modifiers.shift)
                    {
                        return false;
                    }
                    let Some(books) = view.ready_selection_books().cloned() else {
                        return true;
                    };
                    if books.positions.contains_key(&id) {
                        view.begin_selection(window, cx);
                        view.selected.toggle(id.clone(), modifiers.shift, &books);
                        cx.notify();
                    }
                    true
                })
                .unwrap_or(true);
            if !selection {
                inspect(window, cx);
            }
        }
    }

    pub(super) fn select_current(
        &mut self,
        deselect: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(books) = self.ready_selection_books().cloned() else {
            return;
        };
        if books.result.books.is_empty() {
            return;
        }
        self.begin_selection(window, cx);
        self.selected.select_all(&books, deselect);
        cx.notify();
    }

    pub(super) fn render_select_books(
        &self,
        grouped: bool,
        theme: &Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let entity = cx.weak_entity();
        let button = if grouped {
            ui::grouped_icon_button
        } else {
            ui::icon_button
        };
        button(
            Control {
                id: "select-books",
                label: "Select books".into(),
                description: None,
                focus: &self.focus.select_books,
                availability: if self
                    .ready_selection_books()
                    .is_some_and(|books| !books.result.books.is_empty())
                {
                    Availability::Available
                } else {
                    Availability::Unavailable("No books to select in this view.")
                },
            },
            IconRole::Selected,
            theme,
            &self.modality,
            window,
            move |window: &mut Window, cx: &mut App| {
                let _ = entity.update(cx, |view, cx| {
                    if view
                        .ready_selection_books()
                        .is_some_and(|books| !books.result.books.is_empty())
                    {
                        view.begin_selection(window, cx);
                        window.focus(&view.focus.selection_done, cx);
                        cx.notify();
                    }
                });
            },
        )
        .debug_selector(|| "select-books".into())
        .into_any_element()
    }

    pub(super) fn render_selection(
        &self,
        width: Pixels,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ready = self.ready_selection_books();
        let visible = ready.and_then(|books| self.selected.visible_count(books));
        let all = ready.is_some_and(|books| {
            !books.result.books.is_empty() && visible == Some(books.result.books.len())
        });
        let count = self.selected.len();
        let c = &theme.colors;
        let hidden = match visible {
            Some(visible) => count.saturating_sub(visible),
            None if self.folder_overview() => count,
            _ => 0,
        };
        let count_label = format!("{count} selected");
        let status = if hidden > 0 {
            format!("{count_label} · {hidden} outside this view")
        } else {
            count_label.clone()
        };
        let rem = window.rem_size();
        let measure = |label: &str, style: ui::TypeStyle| {
            let mut font = gpui::font(style.font.family(theme));
            font.weight = style.weight;
            let line = window.text_system().shape_line(
                label.to_owned().into(),
                style.size.to_pixels(rem),
                &[TextRun {
                    len: label.len(),
                    font,
                    color: gpui::black(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                }],
                None,
            );
            px(f32::from(line.width).ceil()) + px(1.)
        };
        let label_style = ui::TypeStyle {
            weight: gpui::FontWeight::MEDIUM,
            ..TypeRole::Meta.style()
        };
        let button_width = |label: &str| {
            measure(label, label_style) + rems(22. / 16.).to_pixels(rem) + ui::layout::BORDER * 2.
        };
        let all_width = button_width("Select all").max(button_width("Deselect all"));
        let clear_width = button_width("Clear");
        let done_width = button_width("Done");
        // Size the count for the accepted archive, not the current filtered
        // result or the longest hidden-selection explanation. This keeps the
        // bulk actions next to the count even on a wide workspace.
        let capacity = self
            .presented
            .as_ref()
            .and_then(|presented| presented.index.books.get())
            .map_or(count, |index| index.books().len().max(count));
        let digits = capacity.max(1).ilog10() as usize + 1;
        let count_style = ui::TypeStyle {
            weight: gpui::FontWeight::SEMIBOLD,
            ..TypeRole::Body.style()
        };
        let count_width = ('0'..='9')
            .map(|digit| {
                measure(
                    &format!("{} selected", digit.to_string().repeat(digits)),
                    count_style,
                )
            })
            .fold(measure(&count_label, count_style), Pixels::max);
        let gap = rems(8. / 16.).to_pixels(rem);
        let actions_width = all_width + clear_width + done_width + rems(12. / 16.).to_pixels(rem);
        let inner_width =
            (width - rems(24. / 16.).to_pixels(rem) - ui::layout::BORDER * 2.).max(Pixels::ZERO);
        let fixed_left = rems((18. + 2. + 2. * 8.) / 16.).to_pixels(rem)
            + ui::ControlSize::Compact.height().to_pixels(rem) * 2.;
        let left_min = count_width + fixed_left;
        let stacked = inner_width < left_min + gap + actions_width;
        let left_width = if stacked {
            inner_width
        } else {
            inner_width - gap - actions_width
        };
        let count_width = count_width.min((left_width - fixed_left).max(Pixels::ZERO));
        let show_hidden = hidden > 0 && left_width > left_min + gap;
        let bulk = self.bulk_controls(theme, window, cx).flex_none();
        let entity = cx.weak_entity();
        let button = |id: &'static str,
                      label: &'static str,
                      width: Pixels,
                      focus: &FocusHandle,
                      available: bool,
                      variant,
                      action: fn(&mut Self, &mut Window, &mut Context<Self>)| {
            let entity = entity.clone();
            ui::button(
                Control {
                    id,
                    label: label.into(),
                    description: None,
                    focus,
                    availability: if self.selected.busy() {
                        Availability::Unavailable("Updating favorites.")
                    } else if available {
                        Availability::Available
                    } else {
                        Availability::Unavailable("No applicable books.")
                    },
                },
                variant,
                theme,
                &self.modality,
                window,
                move |window, cx| {
                    let _ = entity.update(cx, |view, cx| action(view, window, cx));
                },
            )
            .flex_none()
            .w(width)
            .max_w_full()
            .min_h(ui::ControlSize::Compact.height())
            .px(rems(11. / 16.))
            .typography(TypeRole::Meta.style(), theme)
            .font_weight(gpui::FontWeight::MEDIUM)
            .debug_selector(move || id.into())
        };
        let select_action: fn(&mut Self, &mut Window, &mut Context<Self>) = if all {
            |view: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                view.select_current(true, window, cx)
            }
        } else {
            |view: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                view.select_current(false, window, cx)
            }
        };
        div()
            .id("selection-bar")
            .role(Role::Group)
            .aria_label("Book selection actions")
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .when(stacked, |bar| bar.flex_col())
            .w_full()
            .min_h(rems(52. / 16.))
            .px_3()
            .py_1()
            .rounded(ui::layout::radius::MENU)
            .border(ui::layout::BORDER)
            .border_color(c.divider)
            .bg(c.surface)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .min_w_0()
                    .when(stacked, |group| group.w_full())
                    .when(!stacked, |group| group.flex_1())
                    .child(
                        ui::icon(IconRole::Selected, theme)
                            .size(rems(18. / 16.))
                            .flex_none()
                            .text_color(c.text_strong),
                    )
                    .child(
                        div()
                            .id("selection-count")
                            .flex_none()
                            .w(count_width)
                            .min_w_0()
                            .truncate()
                            .role(Role::Status)
                            .a11y_synthetic_children(|tree| {
                                tree.parent_node().set_live(gpui::accesskit::Live::Polite)
                            })
                            .aria_label(status)
                            .typography(count_style, theme)
                            .text_color(c.text_strong)
                            .child(count_label),
                    )
                    .child(bulk)
                    .when(show_hidden, |group| {
                        group.child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .typography(TypeRole::Meta.style(), theme)
                                .text_color(c.muted)
                                .child(gpui::Text::new_inaccessible(
                                    format!("{hidden} outside this view").into(),
                                )),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .flex_none()
                    .min_w_0()
                    .justify_end()
                    .when(stacked, |group| group.w_full())
                    .when(inner_width < actions_width, |group| group.flex_wrap())
                    .child(button(
                        "selection-all",
                        if all { "Deselect all" } else { "Select all" },
                        all_width,
                        &self.focus.selection_all,
                        ready.is_some_and(|books| !books.result.books.is_empty()),
                        ButtonVariant::Secondary,
                        select_action,
                    ))
                    .child(button(
                        "selection-clear",
                        "Clear",
                        clear_width,
                        &self.focus.selection_clear,
                        count > 0,
                        ButtonVariant::Secondary,
                        |view, _, cx| {
                            view.selected.clear();
                            cx.notify();
                        },
                    ))
                    .child(button(
                        "selection-done",
                        "Done",
                        done_width,
                        &self.focus.selection_done,
                        true,
                        ButtonVariant::Primary,
                        Self::finish_selection,
                    )),
            )
            .into_any_element()
    }
}
