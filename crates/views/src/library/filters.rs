//! The Books header's filters and sort: the filter popover beside the count,
//! the active filter tokens below the control row and the sort before the
//! Grid and List switch (LIB-008, LIB-009, DLIB-004, DLIB-009).
//!
//! The saved Books preferences own the chosen filters and sort; Library,
//! Favorites and folder books share them (LIB-006). Every control asks the
//! host to save a change and the query follows the presentation the host
//! publishes, so a control never filters rows on its own.

use domain::{
    book_query::{BookFilters, FilterOptions},
    preferences::{BookSort, ReadingStatus},
};
use gpui::{
    AnyElement, App, Context, FocusHandle, FontWeight, InteractiveElement, IntoElement,
    ParentElement, Role, SharedString, StatefulInteractiveElement, Styled, Window, div,
    prelude::FluentBuilder, rems,
};
use ui::{
    Availability, ButtonVariant, CheckState, Choice, Control, IconRole, Readiness, Theme, TypeRole,
    Typography,
};

use super::{Collection, LibraryView};

const SORTS: [(BookSort, &str); 4] = [
    (BookSort::Title, "Title"),
    (BookSort::Author, "Author"),
    (BookSort::RecentlyOpened, "Recently opened"),
    (BookSort::RecentlyAdded, "Recently added"),
];

const STATUSES: [(ReadingStatus, &str); 3] = [
    (ReadingStatus::Unread, "Unread"),
    (ReadingStatus::InProgress, "In progress"),
    (ReadingStatus::Completed, "Completed"),
];

/// A metadata filter category, whose values come from the archive.
#[derive(Clone, Copy)]
enum Category {
    Series,
    Subjects,
    Languages,
    Publishers,
}

impl Category {
    const ALL: [Self; 4] = [
        Self::Series,
        Self::Subjects,
        Self::Languages,
        Self::Publishers,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Series => "Series",
            Self::Subjects => "Tag",
            Self::Languages => "Language",
            Self::Publishers => "Publisher",
        }
    }

    fn id(self) -> &'static str {
        match self {
            Self::Series => "filter-series",
            Self::Subjects => "filter-subjects",
            Self::Languages => "filter-languages",
            Self::Publishers => "filter-publishers",
        }
    }

    fn chosen(self, filters: &BookFilters) -> &Vec<String> {
        match self {
            Self::Series => &filters.series,
            Self::Subjects => &filters.subjects,
            Self::Languages => &filters.languages,
            Self::Publishers => &filters.publishers,
        }
    }

    fn chosen_mut(self, filters: &mut BookFilters) -> &mut Vec<String> {
        match self {
            Self::Series => &mut filters.series,
            Self::Subjects => &mut filters.subjects,
            Self::Languages => &mut filters.languages,
            Self::Publishers => &mut filters.publishers,
        }
    }

    /// The archive's values not yet chosen. The saved values must stay
    /// distinct regardless of case.
    fn remaining<'a>(self, options: &'a FilterOptions, filters: &BookFilters) -> Vec<&'a String> {
        let chosen = self.chosen(filters);
        self.options(options)
            .iter()
            .filter(|option| {
                let option = option.to_lowercase();
                !chosen.iter().any(|value| value.to_lowercase() == option)
            })
            .collect()
    }

    fn options(self, options: &FilterOptions) -> &[String] {
        match self {
            Self::Series => &options.series,
            Self::Subjects => &options.subjects,
            Self::Languages => &options.languages,
            Self::Publishers => &options.publishers,
        }
    }
}

/// A yes-or-no filter.
#[derive(Clone, Copy)]
enum Flag {
    Favorites,
    MissingMetadata,
    MissingCover,
}

impl Flag {
    const ALL: [Self; 3] = [Self::Favorites, Self::MissingMetadata, Self::MissingCover];

    fn label(self) -> &'static str {
        match self {
            Self::Favorites => "Favorites",
            Self::MissingMetadata => "Missing metadata",
            Self::MissingCover => "Missing cover",
        }
    }

    fn value(self, filters: &mut BookFilters) -> &mut bool {
        match self {
            Self::Favorites => &mut filters.favorites_only,
            Self::MissingMetadata => &mut filters.missing_metadata,
            Self::MissingCover => &mut filters.missing_cover,
        }
    }
}

/// The focus of each filter and sort control.
pub(super) struct Focus {
    pub trigger: FocusHandle,
    clear_all: FocusHandle,
    categories: [FocusHandle; 4],
    statuses: [FocusHandle; 3],
    flags: [FocusHandle; 3],
    pub sort: FocusHandle,
    /// Clear filters in the no-match state.
    pub clear: FocusHandle,
    /// One remove action per active filter token, by position.
    tokens: Vec<FocusHandle>,
}

impl Focus {
    pub fn new(cx: &mut App) -> Self {
        let stop = || cx.focus_handle().tab_stop(true);
        Self {
            trigger: stop(),
            clear_all: stop(),
            categories: [stop(), stop(), stop(), stop()],
            statuses: [stop(), stop(), stop()],
            flags: [stop(), stop(), stop()],
            sort: stop(),
            clear: stop(),
            tokens: Vec::new(),
        }
    }
}

/// One active filter value, removable on its own.
struct Token {
    label: SharedString,
    without: BookFilters,
}

/// The active filters in the reference order: metadata values, reading
/// statuses, then the yes-or-no filters.
fn tokens(filters: &BookFilters) -> Vec<Token> {
    let mut tokens = Vec::new();
    for category in Category::ALL {
        for (at, value) in category.chosen(filters).iter().enumerate() {
            let mut without = filters.clone();
            category.chosen_mut(&mut without).remove(at);
            tokens.push(Token {
                label: format!("{}: {value}", category.label()).into(),
                without,
            });
        }
    }
    for (status, label) in STATUSES {
        if filters.statuses.contains(&status) {
            let mut without = filters.clone();
            without.statuses.retain(|chosen| *chosen != status);
            tokens.push(Token {
                label: label.into(),
                without,
            });
        }
    }
    for flag in Flag::ALL {
        let mut without = filters.clone();
        if std::mem::take(flag.value(&mut without)) {
            tokens.push(Token {
                label: flag.label().into(),
                without,
            });
        }
    }
    tokens
}

/// How many filters apply, counting each chosen value.
fn active(filters: &BookFilters) -> usize {
    Category::ALL
        .iter()
        .map(|category| category.chosen(filters).len())
        .sum::<usize>()
        + filters.statuses.len()
        + usize::from(filters.favorites_only)
        + usize::from(filters.missing_metadata)
        + usize::from(filters.missing_cover)
}

impl LibraryView {
    /// The sort the Books query uses. A view of only in-progress books
    /// orders them by Recently opened until a sort is chosen there, without
    /// changing the saved sort (LIB-009).
    pub(super) fn books_sort(&self) -> BookSort {
        if self.presentation.filters.in_progress_only() {
            self.in_progress_sort.unwrap_or(BookSort::RecentlyOpened)
        } else {
            self.presentation.sort
        }
    }

    /// Whether the destination shows the Books filters and sort.
    pub(super) fn books_controls(&self) -> bool {
        match self.destination {
            Collection::Library | Collection::Favorites => true,
            Collection::Folders => !self.folder_overview(),
            Collection::Series | Collection::SeriesDetail => false,
        }
    }

    /// Asks the host to save `filters`. The host presents them at once and
    /// restores the saved filters if they cannot be saved.
    fn choose_filters(
        view: &gpui::WeakEntity<Self>,
        change: impl FnOnce(&mut BookFilters),
        cx: &mut App,
    ) {
        let Some(view) = view.upgrade() else {
            return;
        };
        let (choose, mut filters) = {
            let view = view.read(cx);
            (
                view.actions.choose_filters,
                view.presentation.filters.clone(),
            )
        };
        change(&mut filters);
        choose(filters, cx);
    }

    /// Removes every filter, from the popover or the no-match state. Focus
    /// moves to the Filters trigger, since the action leaves with the state.
    pub(super) fn clear_filters(view: &gpui::WeakEntity<Self>, window: &mut Window, cx: &mut App) {
        let Some(view) = view.upgrade() else {
            return;
        };
        let (trigger, choose) = {
            let view = view.read(cx);
            (
                view.filter_focus.trigger.clone(),
                view.actions.choose_filters,
            )
        };
        window.focus(&trigger, cx);
        choose(BookFilters::default(), cx);
    }

    /// Prunes chosen metadata values the archive no longer has, once a
    /// result of its complete snapshot is accepted (LIB-008). The result
    /// already applied the pruned filters; saving them makes the
    /// presentation agree.
    pub(super) fn prune_filters(&mut self, cx: &mut Context<Self>) {
        // After a failed write the host shows the saved filters again; a
        // prune waits for the next accepted save rather than retrying it.
        if !self.books_controls() || self.presentation.unsaved {
            return;
        }
        let Readiness::Ready(current) = self.current_result().readiness() else {
            return;
        };
        let applied = &current.value.applied.filters;
        if *applied == self.presentation.filters || self.pruning.as_ref() == Some(applied) {
            return;
        }
        let applied = applied.clone();
        self.pruning = Some(applied.clone());
        let choose = self.actions.choose_filters;
        cx.defer(move |cx| choose(applied, cx));
    }

    /// Creates a remove action's focus for each active filter token.
    pub(super) fn prepare_filter_tokens(&mut self, cx: &mut Context<Self>) {
        let count = tokens(&self.presentation.filters).len();
        while self.filter_focus.tokens.len() < count {
            self.filter_focus
                .tokens
                .push(cx.focus_handle().tab_stop(true));
        }
    }

    /// The Filters trigger and its popover, which shows the archive's
    /// `options` (DLIB-009).
    pub(super) fn render_filters(
        &self,
        options: &FilterOptions,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let filters = &self.presentation.filters;
        let count = active(filters);
        let entity = cx.weak_entity();
        ui::popover(
            Control {
                id: "library-filters",
                label: if count == 0 {
                    "Filter library".into()
                } else {
                    format!("Filter library, {count} active").into()
                },
                description: None,
                focus: &self.filter_focus.trigger,
                availability: Availability::Available,
            },
            "Filters".into(),
            IconRole::Filter,
            (count > 0).then(|| count.to_string().into()),
            theme,
            &self.modality,
            window,
            cx,
            |window, cx| ui::Panel {
                label: "Library filters".into(),
                // The first control that takes input.
                initial: Category::ALL
                    .into_iter()
                    .zip(&self.filter_focus.categories)
                    .find(|(category, _)| !category.remaining(options, filters).is_empty())
                    .map_or(&self.filter_focus.statuses[0], |(_, focus)| focus)
                    .clone(),
                content: self.render_filter_panel(entity, options, theme, window, cx),
            },
        )
        .debug_selector(|| "library-filters".into())
        .into_any_element()
    }

    fn render_filter_panel(
        &self,
        entity: gpui::WeakEntity<Self>,
        options: &FilterOptions,
        theme: &Theme,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let c = &theme.colors;
        let m = &self.modality;
        let filters = &self.presentation.filters;
        let label = |text: &'static str| {
            div()
                .typography(TypeRole::Caption.style(), theme)
                .font_weight(FontWeight::MEDIUM)
                .text_color(c.muted)
                .child(gpui::Text::new_inaccessible(text.to_uppercase().into()))
        };
        let legend = |text: &'static str| {
            div()
                .px(rems(2. / 16.))
                .typography(TypeRole::Caption.style(), theme)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(c.muted)
                .child(gpui::Text::new_inaccessible(text.to_uppercase().into()))
        };
        let heading = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(rems(12. / 16.))
            .min_h(rems(28. / 16.))
            .child(
                div()
                    .typography(TypeRole::Body.style(), theme)
                    .font_weight(FontWeight::BOLD)
                    .text_color(c.text_strong)
                    .child(gpui::Text::new_inaccessible("Filters".into())),
            )
            .when(filters.is_active(), |heading| {
                let view = entity.clone();
                heading.child(
                    ui::button(
                        Control {
                            id: "filter-clear-all",
                            label: "Clear all".into(),
                            description: None,
                            focus: &self.filter_focus.clear_all,
                            availability: Availability::Available,
                        },
                        ButtonVariant::Ghost,
                        theme,
                        m,
                        window,
                        move |window, cx| Self::clear_filters(&view, window, cx),
                    )
                    .debug_selector(|| "filter-clear-all".into())
                    .min_h(rems(28. / 16.))
                    .typography(TypeRole::Caption.style(), theme),
                )
            });
        let metadata = Category::ALL.into_iter().enumerate().map(|(at, category)| {
            let available = category.remaining(options, filters);
            let none_left = available.is_empty();
            let choices = std::iter::once(Choice {
                value: String::new(),
                label: if none_left { "No more options" } else { "Any" }.into(),
                unavailable: None,
            })
            .chain(available.into_iter().map(|option| Choice {
                value: option.clone(),
                label: option.clone().into(),
                unavailable: None,
            }))
            .collect();
            let view = entity.clone();
            let select = ui::select(
                Control {
                    id: category.id(),
                    label: format!("Add {} filter", category.label().to_lowercase()).into(),
                    description: None,
                    focus: &self.filter_focus.categories[at],
                    availability: if category.options(options).is_empty() {
                        Availability::Unavailable("No book in this archive has a value here.")
                    } else if none_left {
                        Availability::Unavailable("Every value is already chosen.")
                    } else {
                        Availability::Available
                    },
                },
                choices,
                &String::new(),
                theme,
                m,
                window,
                cx,
                move |value: String, _, cx| {
                    Self::choose_filters(
                        &view,
                        |filters| {
                            let chosen = category.chosen_mut(filters);
                            if !value.is_empty() && !chosen.contains(&value) {
                                chosen.push(value);
                            }
                        },
                        cx,
                    );
                },
            )
            .debug_selector(move || category.id().into())
            // The panel's compact filter field: caption text in a 34px row.
            .min_w_0()
            .w_full()
            .min_h(rems(34. / 16.))
            .px(rems(9. / 16.))
            .typography(TypeRole::Caption.style(), theme);
            div()
                .flex()
                .flex_col()
                .gap(rems(5. / 16.))
                .min_w_0()
                .child(label(category.label()))
                .child(select)
        });
        let checks = |group: &'static str,
                      title: &'static str,
                      items: Vec<(&'static str, &'static str, &FocusHandle, bool, BookFilters)>,
                      window: &Window| {
            div()
                .id(group)
                .role(Role::Group)
                .aria_label(title)
                .flex()
                .flex_col()
                .gap(rems(3. / 16.))
                .child(legend(title))
                .child(
                    div()
                        .grid()
                        .grid_cols(2)
                        .gap_x(rems(12. / 16.))
                        .gap_y(rems(8. / 16.))
                        .children(items.into_iter().map(|(id, text, focus, on, next)| {
                            let view = entity.clone();
                            ui::checkbox(
                                Control {
                                    id,
                                    label: text.into(),
                                    description: None,
                                    focus,
                                    availability: Availability::Available,
                                },
                                if on {
                                    CheckState::Checked
                                } else {
                                    CheckState::Unchecked
                                },
                                theme,
                                m,
                                window,
                                move |_, cx| {
                                    let next = next.clone();
                                    Self::choose_filters(&view, |filters| *filters = next, cx);
                                },
                            )
                            .debug_selector(move || id.into())
                            .min_h(rems(26. / 16.))
                            .gap(rems(7. / 16.))
                            .typography(TypeRole::Caption.style(), theme)
                        })),
                )
        };
        let statuses = STATUSES
            .into_iter()
            .zip(&self.filter_focus.statuses)
            .zip(["filter-unread", "filter-in-progress", "filter-completed"])
            .map(|(((status, text), focus), id)| {
                let on = filters.statuses.contains(&status);
                let mut next = filters.clone();
                if on {
                    next.statuses.retain(|chosen| *chosen != status);
                } else {
                    next.statuses.push(status);
                }
                (id, text, focus, on, next)
            })
            .collect();
        let flags = Flag::ALL
            .into_iter()
            .zip(&self.filter_focus.flags)
            .zip([
                "filter-favorites",
                "filter-missing-metadata",
                "filter-missing-cover",
            ])
            .map(|((flag, focus), id)| {
                let mut next = filters.clone();
                let value = flag.value(&mut next);
                let on = *value;
                *value = !on;
                (id, flag.label(), focus, on, next)
            })
            .collect();
        div()
            .flex()
            .flex_col()
            .gap(rems(1.))
            .p(rems(10. / 16.))
            .child(heading)
            .child(
                div()
                    .grid()
                    .grid_cols(2)
                    .gap(rems(10. / 16.))
                    .children(metadata),
            )
            .child(checks(
                "filter-statuses",
                "Reading status",
                statuses,
                window,
            ))
            .child(checks("filter-other", "Other", flags, window))
            .into_any_element()
    }

    /// The sort before the Grid and List switch, showing the sort the
    /// query uses.
    pub(super) fn render_books_sort(
        &self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let entity = cx.weak_entity();
        ui::select(
            Control {
                id: "library-sort",
                label: "Sort library".into(),
                description: None,
                focus: &self.filter_focus.sort,
                availability: Availability::Available,
            },
            SORTS
                .into_iter()
                .map(|(value, label)| Choice {
                    value,
                    label: label.into(),
                    unavailable: None,
                })
                .collect(),
            &self.books_sort(),
            theme,
            &self.modality,
            window,
            cx,
            move |sort, _, cx| {
                let Some(view) = entity.upgrade() else {
                    return;
                };
                let choose = view.update(cx, |view, cx| {
                    if view.presentation.filters.in_progress_only() {
                        view.in_progress_sort = Some(sort);
                        view.request_books(cx);
                        cx.notify();
                    }
                    view.actions.choose_sort
                });
                choose(sort, cx);
            },
        )
        .debug_selector(|| "library-sort".into())
        .min_w(rems(178. / 16.))
        .into_any_element()
    }

    /// The active filter tokens below the control row, each with its own
    /// remove action, or nothing while no filter applies.
    pub(super) fn render_filter_tokens(
        &self,
        theme: &Theme,
        window: &mut Window,
    ) -> Option<AnyElement> {
        let tokens = tokens(&self.presentation.filters);
        if tokens.is_empty() {
            return None;
        }
        let choose = self.actions.choose_filters;
        let trigger = self.filter_focus.trigger.clone();
        Some(
            div()
                .id("library-filter-tokens")
                .debug_selector(|| "library-filter-tokens".into())
                .role(Role::Group)
                .aria_label("Active filters")
                .flex()
                .flex_wrap()
                .gap(rems(7. / 16.))
                .pt(rems(10. / 16.))
                .children(
                    tokens
                        .into_iter()
                        .zip(&self.filter_focus.tokens)
                        .enumerate()
                        .map(|(at, (token, focus))| {
                            let trigger = trigger.clone();
                            let without = token.without;
                            div()
                                .id(("filter-token", at))
                                .debug_selector(move || format!("filter-token-{at}"))
                                .max_w_full()
                                .child(ui::removable_token(
                                    token.label.clone(),
                                    Control {
                                        id: "remove-filter",
                                        label: format!("Remove {} filter", token.label).into(),
                                        description: None,
                                        focus,
                                        availability: Availability::Available,
                                    },
                                    theme,
                                    &self.modality,
                                    window,
                                    move |window, cx| {
                                        // The token leaves with its filter.
                                        window.focus(&trigger, cx);
                                        choose(without.clone(), cx);
                                    },
                                ))
                        }),
                )
                .into_any_element(),
        )
    }
}
