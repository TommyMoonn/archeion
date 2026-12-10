//! The saved-archive catalog: a bounded list on the navigation plane
//! (DAM-002 to DAM-005, CMP-036). Each row shows the archive's name above
//! its folder, the current archive and any availability problem; activating
//! it opens the archive and its separate overflow button offers the rest.

use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, ParentElement, Role, SharedString,
    StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder,
};
use ui::{
    Availability, ButtonVariant, Control, ControlSize, IconRole, Menu, MenuItem, Readiness,
    RowMark, Theme, TypeRole, Typography,
};

use super::{
    ArchiveId, ArchiveManager, ArchiveRequest, ArchiveStore, BUSY, Busy, CATALOG_WIDTH, Location,
    Open, Row, STACKED_CATALOG_HEIGHT, Unreadable, act, outcome::unreadable_guidance,
};

/// The type roles of a row's name and path, which the row measures to tell
/// whether either is clipped.
const NAME: TypeRole = TypeRole::Body;
const PATH: TypeRole = TypeRole::Caption;

impl ArchiveManager {
    /// The catalog beside the task, or above it at a fixed height when the
    /// window is narrow. Its frame is the same while the listing is pending,
    /// empty, populated or failed; only its contents change.
    pub(super) fn render_catalog(
        &mut self,
        available: Availability,
        stacked: bool,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = &theme.colors;
        let pending = matches!(self.listing.readiness(), Readiness::Pending);
        let frame = div()
            .id("archives")
            .debug_selector(|| "archive-catalog".into())
            .role(Role::Group)
            .aria_label("Archives")
            .flex()
            .flex_col()
            .flex_none()
            .bg(c.sidebar)
            .border_color(c.divider)
            .map(|frame| {
                if stacked {
                    frame
                        .w_full()
                        .h(STACKED_CATALOG_HEIGHT)
                        .border_b(ui::layout::BORDER)
                } else {
                    frame.w(CATALOG_WIDTH).h_full().border_r(ui::layout::BORDER)
                }
            });
        // The listing is the catalog's own wait (STATE-005).
        let frame = ui::loading(
            frame,
            &self.focus.list,
            pending,
            "Saved archives",
            theme,
            &self.modality,
        )
        .child(
            div()
                .id("archives-heading")
                .role(Role::Heading)
                .aria_level(2)
                .aria_label("Archives")
                .flex_none()
                // Aligned with the rows' text: the list's inset and the
                // row's own.
                .px_5()
                .pt_4()
                .pb_2()
                .typography(TypeRole::SmallTitle.style(), theme)
                .text_color(c.text_strong)
                .child("Archives"),
        );
        let body = self.render_listing(available, theme, window, cx);
        frame
            .child(div().flex().flex_col().flex_1().min_h_0().child(body))
            .into_any_element()
    }

    /// What the catalog holds: the rows, a confirmed empty list, a failure
    /// with its recovery, or nothing while the listing is unresolved
    /// (STATE-020).
    fn render_listing(
        &mut self,
        available: Availability,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let m = self.modality.clone();
        if let ArchiveStore::Unreadable(unreadable) = &self.store {
            let unreadable = *unreadable;
            let busy = if self.busy.is_some() {
                Availability::Unavailable(BUSY)
            } else {
                Availability::Available
            };
            let mut actions = vec![
                ui::button(
                    Control {
                        id: "reload-archives",
                        label: "Try again".into(),
                        description: None,
                        focus: &self.focus.retry,
                        availability: busy,
                    },
                    ButtonVariant::Secondary,
                    theme,
                    &m,
                    window,
                    act(cx, |view, _, cx| {
                        view.request(Busy::Reload, ArchiveRequest::Reload, cx)
                    }),
                )
                .into_any_element(),
            ];
            if unreadable != Unreadable::Inaccessible {
                actions.push(
                    ui::button(
                        Control {
                            id: "reset-archives",
                            label: "Start a new list".into(),
                            description: None,
                            focus: &self.focus.reset,
                            availability: busy,
                        },
                        ButtonVariant::Secondary,
                        theme,
                        &m,
                        window,
                        act(cx, |view, _, cx| {
                            view.request(Busy::Reset, ArchiveRequest::Reset, cx)
                        }),
                    )
                    .into_any_element(),
                );
            }
            return ui::panel_failure_state(
                "archives-unreadable",
                "Could not read the archive list",
                Some(unreadable_guidance(unreadable).into()),
                actions,
                &self.scroll,
                theme,
                &m,
            )
            .into_any_element();
        }
        let listing = match self.listing.readiness() {
            Readiness::Ready(current) => current.value,
            Readiness::Failed(_) => {
                return ui::panel_failure_state(
                    "archives-failed",
                    "Could not read the archive list",
                    None,
                    vec![
                        ui::button(
                            Control {
                                id: "reload-listing",
                                label: "Try again".into(),
                                description: None,
                                focus: &self.focus.retry,
                                availability: Availability::Available,
                            },
                            ButtonVariant::Secondary,
                            theme,
                            &m,
                            window,
                            act(cx, |view, _, cx| view.refresh(cx)),
                        )
                        .into_any_element(),
                    ],
                    &self.scroll,
                    theme,
                    &m,
                )
                .into_any_element();
            }
            Readiness::Idle | Readiness::Pending => return div().into_any_element(),
        };
        if listing.rows.is_empty() {
            // A compact message: the task beside it carries the actions.
            return ui::empty_state(
                "archives-empty",
                "No archives yet",
                Some("Open a folder of EPUB books, or create an empty archive.".into()),
                None,
                Vec::new(),
                &self.scroll,
                theme,
                &m,
            )
            .into_any_element();
        }
        let rows: Vec<Row> = listing.rows.clone();
        let active = listing.active;
        // A forgotten archive's row state goes with it.
        self.focus
            .rows
            .retain(|id, _| rows.iter().any(|row| row.id == *id));
        self.lines
            .retain(|id, _| rows.iter().any(|row| row.id == *id));
        for row in &rows {
            self.focus.rows.entry(row.id).or_insert_with(|| {
                [
                    cx.focus_handle().tab_stop(true),
                    cx.focus_handle().tab_stop(true),
                ]
            });
            self.lines.entry(row.id).or_default();
        }
        let rows: Vec<AnyElement> = rows
            .into_iter()
            .map(|row| self.render_row(row, active, available, theme, window, cx))
            .collect();
        ui::scroll_area(
            div().id("archive-list-region").size_full(),
            &self.scroll,
            theme,
            &m,
            div()
                .id("archive-list")
                .role(Role::ListBox)
                .aria_label("Saved archives")
                .flex()
                .flex_col()
                .gap_0p5()
                .pl_2()
                .pb_2()
                .children(rows),
        )
        .into_any_element()
    }

    fn render_row(
        &self,
        row: Row,
        active: Option<ArchiveId>,
        available: Availability,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = &theme.colors;
        let m = &self.modality;
        let [row_focus, menu_focus] = self.focus.rows[&row.id].clone();
        let [name_line, path_line] = self.lines[&row.id].clone();
        let id = row.id;
        let current = active == Some(id);
        let status = location_status(row.location);
        // On the current row's highlight, which a contrast theme paints in
        // the system highlight, text takes the highlight's own text color.
        let on_mark = |color| {
            if current && c.contrast {
                c.raised_text
            } else {
                color
            }
        };
        let (strong, muted, flagged) = (
            if current {
                c.raised_text
            } else {
                c.text_strong
            },
            on_mark(c.muted),
            on_mark(c.failure.text),
        );
        let description: SharedString = [
            Some(row.path.to_string()),
            status.map(|(_, full)| full.to_owned()),
        ]
        .into_iter()
        .chain([current.then(|| "Current archive".to_owned())])
        .flatten()
        .collect::<Vec<_>>()
        .join(". ")
        .into();
        // The full name and folder of a row that shows either cut short.
        let clipped: Vec<SharedString> = [
            name_line
                .clips(&row.name, NAME.style(), theme, window)
                .then(|| row.name.clone()),
            path_line
                .clips(&row.path, PATH.style(), theme, window)
                .then(|| row.path.clone()),
        ]
        .into_iter()
        .flatten()
        .collect();
        let menu = |cx: &Context<Self>| {
            let mut items = vec![
                MenuItem::new(
                    "open-archive",
                    "Open",
                    act(cx, move |view, _, cx| {
                        view.request(Busy::Open(id), ArchiveRequest::Open(id), cx)
                    }),
                )
                .availability(available),
            ];
            if row.location == Location::Available {
                items.push(
                    MenuItem::new(
                        "reveal-archive",
                        "Show in Explorer",
                        act(cx, move |view, _, cx| {
                            view.request(Busy::Reveal(id), ArchiveRequest::Reveal(id), cx)
                        }),
                    )
                    .icon(IconRole::FolderOpen)
                    .availability(available),
                );
            } else {
                items.push(
                    MenuItem::new(
                        "locate-archive",
                        "Locate folder…",
                        act(cx, move |view, _, cx| {
                            view.request(Busy::Locate(id), ArchiveRequest::Locate(id), cx)
                        }),
                    )
                    .icon(IconRole::Folder)
                    .availability(available),
                );
                items.push(
                    MenuItem::new(
                        "check-archive",
                        "Check again",
                        act(cx, |view, _, cx| view.refresh(cx)),
                    )
                    .icon(IconRole::Refresh)
                    .availability(available),
                );
            }
            items.push(
                MenuItem::new(
                    "rename-archive",
                    "Rename…",
                    act(cx, move |view, window, cx| {
                        view.open_dialog(Open::Rename(id), window, cx)
                    }),
                )
                .icon(IconRole::Edit)
                .availability(available),
            );
            Menu {
                label: format!("Actions for {}", row.name).into(),
                groups: vec![
                    items,
                    vec![
                        MenuItem::new(
                            "forget-archive",
                            "Forget…",
                            act(cx, move |view, window, cx| {
                                view.open_dialog(Open::Forget(id), window, cx)
                            }),
                        )
                        .icon(IconRole::Remove)
                        .availability(available)
                        .destructive(),
                    ],
                ],
            }
        };
        let name = div()
            .flex()
            .items_center()
            .gap_2()
            .child(
                name_line.track(
                    div()
                        .flex_1()
                        .min_w_0()
                        .typography(NAME.style(), theme)
                        .text_color(strong)
                        .truncate()
                        .child(row.name.clone()),
                ),
            )
            // A compact row-local flag on the name's line, not a badge or a
            // third line (DAM-005, CMP-031); the description carries it in
            // full.
            .when_some(status, |line, (flag, _)| {
                line.child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap_1()
                        .typography(TypeRole::Caption.style(), theme)
                        .text_color(flagged)
                        .child(
                            ui::icon(IconRole::Warning, theme).size(ControlSize::Compact.glyph()),
                        )
                        .child(flag),
                )
            });
        // Paths keep their drive and final folder when cut short.
        let path = path_line.track(
            div()
                .min_w_0()
                .typography(PATH.style(), theme)
                .text_color(muted)
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis_middle()
                .child(row.path.clone()),
        );
        let actions = ui::menu_button(
            Control {
                id: "archive-actions",
                label: format!("Actions for {}", row.name).into(),
                description: None,
                focus: &menu_focus,
                availability: Availability::Available,
            },
            IconRole::More,
            menu(cx),
            theme,
            m,
            window,
            cx,
        );
        let target = ui::list_row(
            Control {
                id: "archive",
                label: row.name.clone(),
                description: None,
                focus: &row_focus,
                availability: available,
            },
            // The current archive is the highlighted row (DAM-003).
            if current {
                RowMark::Current
            } else {
                RowMark::Plain
            },
            clipped,
            theme,
            m,
            window,
            act(cx, move |view, _, cx| {
                view.request(Busy::Open(id), ArchiveRequest::Open(id), cx)
            }),
        )
        .aria_description(description)
        // The overflow button sits inside the row's right edge, clear of
        // its own focus indicator.
        .pr_1p5()
        .py_1p5()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(name)
                .child(path),
        )
        .child(actions);
        div()
            .id(SharedString::from(format!("{}-row", row.id)))
            .child(ui::context_menu(
                target,
                &row_focus,
                menu(cx),
                theme,
                m,
                window,
                cx,
            ))
            .into_any_element()
    }
}

/// A short flag for the row and the full status for its description.
fn location_status(location: Location) -> Option<(&'static str, &'static str)> {
    match location {
        Location::Available => None,
        Location::Missing => Some(("Missing", "Folder not found")),
        Location::Inaccessible => Some(("No access", "Folder cannot be accessed")),
        Location::Unsupported => Some(("Unsupported", "Not a folder Archeion can open")),
    }
}
