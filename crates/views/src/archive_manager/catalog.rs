//! The saved-archive catalog: a bounded list on the navigation plane
//! (DAM-002 to DAM-005, CMP-036). Each row shows the archive's name above
//! its folder, the current archive and any availability problem; activating
//! it opens the archive and its separate overflow button offers the rest.
//! Rename edits the name in place, in the row's own width (DAM-004).

use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, ParentElement, Role, SharedString,
    StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder,
};
use ui::{
    Availability, ButtonVariant, Control, ControlSize, IconRole, Menu, MenuItem, Readiness,
    RowMark, Theme, TypeRole, Typography,
};

use domain::archive_registry::check_display_name;

use super::{
    ArchiveId, ArchiveManager, ArchiveRequest, ArchiveStore, BUSY, Busy, CATALOG_WIDTH, Location,
    Renaming, Row, STACKED_CATALOG_HEIGHT, Tone, Unreadable, act,
    outcome::{display_name_problem, unreadable_guidance},
};

/// The type roles of a row's name and path, which the row measures to tell
/// whether either is clipped.
const NAME: TypeRole = TypeRole::Body;
const PATH: TypeRole = TypeRole::Caption;

impl ArchiveManager {
    pub(super) fn row_focus(&self, id: ArchiveId) -> Option<gpui::FocusHandle> {
        self.focus.rows.get(&id).map(|[row, _]| row.clone())
    }

    /// Edits the archive's name in its row, starting from the current name.
    fn start_rename(&mut self, id: ArchiveId, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        let name = self.name_of(id);
        self.rename
            .update(cx, |input, cx| input.set_text(&name, window, cx));
        self.renaming = Some(Renaming { id, error: None });
        self.row_issue = None;
        let field = self.rename.read(cx).focus_handle().clone();
        window.focus(&field, cx);
        cx.notify();
    }

    /// Leaves the row's name as it was and returns focus to the row.
    pub(super) fn cancel_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.busy, Some(Busy::Rename(_))) {
            return;
        }
        if let Some(renaming) = self.renaming.take()
            && let Some(row) = self.row_focus(renaming.id)
        {
            window.focus(&row, cx);
        }
        cx.notify();
    }

    pub(super) fn save_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(renaming) = &mut self.renaming else {
            return;
        };
        let id = renaming.id;
        let name = self.rename.read(cx).text().trim().to_owned();
        if let Err(problem) = check_display_name(&name) {
            renaming.error = Some(display_name_problem(problem).into());
            let field = self.rename.read(cx).focus_handle().clone();
            window.focus(&field, cx);
            cx.notify();
            return;
        }
        self.request(Busy::Rename(id), ArchiveRequest::Rename(id, name), cx);
    }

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
            return ui::panel_empty_state(
                "archives-empty",
                "No archives yet",
                Some("Open a folder of EPUB books, or create an empty archive.".into()),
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
        let renaming = self.renaming.as_ref().map(|renaming| renaming.id);
        let rows: Vec<AnyElement> = rows
            .into_iter()
            .map(|row| {
                if renaming == Some(row.id) {
                    self.render_rename(row, theme, window, cx)
                } else {
                    self.render_row(row, active, available, theme, window, cx)
                }
            })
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
                .py_2()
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
        // A row whose folder cannot be used stays reachable with the reason
        // and the way forward, rather than failing when activated (A11Y-011,
        // DAM-005).
        let open = match (available, status) {
            (Availability::Available, Some((_, reason))) => Availability::Blocked(reason),
            _ => available,
        };
        // Why this row's last operation failed takes the folder's line
        // until the next operation; the folder stays in the description.
        let issue = self
            .row_issue
            .as_ref()
            .filter(|(issue, _)| *issue == id)
            .map(|(_, message)| message.clone());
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
        // Its parts are sentences; each loses its own period to the joint.
        let description: SharedString = [
            Some(row.path.as_ref()),
            status.map(|(_, reason)| reason),
            issue.as_deref(),
            current.then_some("Current archive"),
        ]
        .into_iter()
        .flatten()
        .map(|part| part.trim_end_matches('.'))
        .collect::<Vec<_>>()
        .join(". ")
        .into();
        // The full text of whatever the row shows cut short.
        let second = issue.clone().unwrap_or_else(|| row.path.clone());
        let clipped: Vec<SharedString> = [
            name_line
                .clips(&row.name, NAME.style(), theme, window)
                .then(|| row.name.clone()),
            path_line
                .clips(&second, PATH.style(), theme, window)
                .then(|| second.clone()),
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
                .icon(IconRole::Library)
                .availability(open),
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
                        act(cx, |view, _, cx| {
                            view.row_issue = None;
                            view.refresh(cx);
                        }),
                    )
                    .icon(IconRole::Refresh)
                    .availability(available),
                );
            }
            items.push(
                MenuItem::new(
                    "rename-archive",
                    "Rename",
                    act(cx, move |view, window, cx| {
                        view.start_rename(id, window, cx)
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
                            act(cx, move |view, _, cx| view.confirm_forget(id, cx)),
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
                // The name takes only its own width, so the flag follows it.
                name_line.track(
                    div()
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
        let path = match issue {
            Some(issue) => div()
                .id("archive-issue")
                .role(Role::Alert)
                .aria_label(issue.clone())
                .flex()
                .items_center()
                .gap_1()
                .min_w_0()
                .typography(PATH.style(), theme)
                .text_color(flagged)
                .child(
                    ui::icon(IconRole::Error, theme)
                        .flex_none()
                        .size(ControlSize::Compact.glyph()),
                )
                .child(
                    path_line.track(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(issue),
                    ),
                ),
            None => path_line.track(
                div()
                    .id("archive-path")
                    .min_w_0()
                    .typography(PATH.style(), theme)
                    .text_color(muted)
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis_middle()
                    .child(row.path.clone()),
            ),
        };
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
                availability: open,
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
            .debug_selector(|| "archive-row".into())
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

    /// A row whose name is being edited: the name field where the name and
    /// folder were and Save where the overflow button was, in the row's own
    /// width. While it edits, the row also keeps a line for the name's
    /// problem, so a message never moves the rows below (DAM-004, CMP-012).
    fn render_rename(
        &self,
        row: Row,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = &theme.colors;
        let availability = if self.busy.is_some() {
            Availability::Unavailable(BUSY)
        } else {
            Availability::Available
        };
        let typed = self.rename.read(cx).text().trim().to_owned();
        // A problem shows as soon as there is a name to judge, and a refused
        // save until the next edit.
        let error = self
            .renaming
            .as_ref()
            .and_then(|renaming| renaming.error.clone())
            .or_else(|| {
                (!typed.is_empty())
                    .then(|| check_display_name(&typed).err())
                    .flatten()
                    .map(|problem| display_name_problem(problem).into())
            });
        self.rename.update(cx, |input, cx| {
            input.set_availability(availability, window, cx);
            input.set_error(error.clone(), cx);
        });
        div()
            .id(SharedString::from(format!("{}-row", row.id)))
            .debug_selector(|| "archive-row".into())
            .role(Role::ListBoxOption)
            .aria_label(row.name.clone())
            .aria_description(row.path.clone())
            .flex()
            .items_start()
            .gap(theme.density.control_gap())
            .w_full()
            .pl_1p5()
            .pr_1p5()
            .py_1p5()
            .rounded(ui::layout::radius::CONTROL)
            .bg(c.hover)
            // Escape leaves the name as it was from Save too, not only from
            // the field.
            .on_key_down(cx.listener(|view, event: &gpui::KeyDownEvent, window, cx| {
                let keystroke = &event.keystroke;
                if keystroke.key == "escape" && !keystroke.modifiers.modified() {
                    cx.stop_propagation();
                    view.cancel_rename(window, cx);
                }
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(self.rename.clone())
                    .child(
                        ui::status_line(
                            "rename-problem",
                            error.map(|error| (Tone::Error, error)),
                            theme,
                        )
                        .px_1(),
                    ),
            )
            .child(ui::button(
                Control {
                    id: "rename-save",
                    label: "Save".into(),
                    description: None,
                    focus: &self.focus.rename_save,
                    availability,
                },
                ButtonVariant::Secondary,
                theme,
                &self.modality,
                window,
                act(cx, |view, window, cx| view.save_name(window, cx)),
            ))
            .into_any_element()
    }
}

/// A short flag for the row, and why it cannot open with what to do, which
/// its description and blocked Open carry.
fn location_status(location: Location) -> Option<(&'static str, &'static str)> {
    match location {
        Location::Available => None,
        Location::Missing => Some((
            "Missing",
            "Folder not found. Locate it to open the archive.",
        )),
        Location::Inaccessible => Some((
            "No access",
            "Folder cannot be accessed. Check its drive, then check again.",
        )),
        Location::Unsupported => Some((
            "Unsupported",
            "Not a folder Archeion can open. Locate another folder.",
        )),
    }
}
