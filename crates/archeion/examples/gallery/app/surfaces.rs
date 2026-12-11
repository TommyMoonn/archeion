//! Dialogs, tooltips, regions and scrolling.

use std::{rc::Rc, time::Duration};

use gpui::{
    AnyElement, AppContext, Context, Entity, InteractiveElement, IntoElement, ParentElement, Role,
    StatefulInteractiveElement, Styled, Task, Window, div, px,
};
use ui::{
    Availability, ButtonVariant, Choice, Dialog, Dismiss, FocusModality, IconRole, Menu, MenuItem,
    Readiness, Scoped, Scroll, TextInput, Theme, TypeRole, Typography,
};

use super::{
    BUSY, Gallery, action, block, caption, control, labelled, logged, mock, on, on_value, row,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Open {
    Delete,
    Edit,
    Review,
    Details,
}

const SAVING: &str = "Unavailable while the archive settings are saved.";

pub(super) struct State {
    open: Option<Open>,
    discarding: bool,
    saving: bool,
    save: Option<Task<()>>,
    deleted: bool,
    sort: usize,
    scan: bool,
    rename: Entity<TextInput>,
    details: Scoped<u32, Vec<(&'static str, String)>, String>,
    requests: u32,
    list: Scroll,
    short: Scroll,
    outer: Scroll,
    inner: Scroll,
    selected: usize,
}

impl State {
    pub(super) fn new(modality: &FocusModality, cx: &mut Context<Gallery>) -> Self {
        let rename =
            cx.new(|cx| TextInput::new("dialog-name", "Archive name", modality, cx).required());
        Self {
            open: None,
            discarding: false,
            saving: false,
            save: None,
            deleted: false,
            sort: 0,
            scan: true,
            rename,
            details: Scoped::default(),
            requests: 0,
            list: Scroll::default(),
            short: Scroll::default(),
            outer: Scroll::default(),
            inner: Scroll::default(),
            selected: 0,
        }
    }
}

impl Gallery {
    fn open_dialog(&mut self, open: Open, window: &mut Window, cx: &mut Context<Self>) {
        let state = &mut self.surfaces;
        state.open = Some(open);
        match open {
            Open::Edit => {
                state.discarding = false;
                state
                    .rename
                    .update(cx, |input, cx| input.set_text("Classics", window, cx));
            }
            Open::Details => {
                state.requests += 1;
                let request = state.requests;
                let executor = cx.background_executor().clone();
                state.details.load(
                    request,
                    async move {
                        executor.timer(Duration::from_millis(1500)).await;
                        Ok(vec![
                            ("Title", "Moby-Dick; or, The Whale".to_string()),
                            ("Author", "Herman Melville".to_string()),
                            ("Published", "1851".to_string()),
                            ("File", "moby-dick.epub, 1.2 MB".to_string()),
                            ("Request", format!("#{request}")),
                        ])
                    },
                    |gallery: &mut Gallery| &mut gallery.surfaces.details,
                    cx,
                );
            }
            Open::Delete | Open::Review => {}
        }
        self.log(format!("Opened {open:?} dialog"));
    }

    fn close_dialog(&mut self, message: &str) {
        let state = &mut self.surfaces;
        state.open = None;
        state.discarding = false;
        state.details.cancel();
        self.log(message.to_string());
    }

    pub(super) fn overlays(
        &mut self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let m = self.modality.clone();
        let [delete, restore, edit, review, details, held] = self.focus.many(
            [
                "open-delete",
                "restore-book",
                "open-edit",
                "open-review",
                "open-details",
                "tooltip-held",
            ],
            cx,
        );
        let opener = |id, label: &'static str, focus, open: Open, variant| {
            ui::button(
                control(id, label, focus, Availability::Available),
                variant,
                theme,
                &m,
                window,
                on(cx, move |gallery, window, cx| {
                    gallery.open_dialog(open, window, cx)
                }),
            )
        };
        let delete_control = if self.surfaces.deleted {
            ui::button(
                control(
                    "restore-book",
                    "Restore Moby-Dick",
                    &restore,
                    Availability::Available,
                ),
                ButtonVariant::Secondary,
                theme,
                &m,
                window,
                on(cx, |gallery, _, _| {
                    gallery.surfaces.deleted = false;
                    gallery.log("Restored Moby-Dick");
                }),
            )
        } else {
            opener(
                "open-delete",
                "Delete Moby-Dick…",
                &delete,
                Open::Delete,
                ButtonVariant::Secondary,
            )
        };
        let openers = row(theme)
            .child(delete_control)
            .child(opener(
                "open-edit",
                "Edit archive…",
                &edit,
                Open::Edit,
                ButtonVariant::Secondary,
            ))
            .child(opener(
                "open-review",
                "Review changes…",
                &review,
                Open::Review,
                ButtonVariant::Secondary,
            ))
            .child(opener(
                "open-details",
                "Book details…",
                &details,
                Open::Details,
                ButtonVariant::Secondary,
            ));
        let tips: [(&'static str, IconRole, &'static str, Availability); 5] = [
            (
                "tip-bookmark",
                IconRole::Bookmark,
                "Add bookmark",
                Availability::Available,
            ),
            (
                "tip-notes",
                IconRole::Notes,
                "Show annotations",
                Availability::Available,
            ),
            (
                "tip-text",
                IconRole::TextSettings,
                "Text settings",
                Availability::Available,
            ),
            (
                "tip-blocked",
                IconRole::Highlight,
                "Highlight selection",
                Availability::Blocked("Select text to highlight it."),
            ),
            (
                "tip-unavailable",
                IconRole::Refresh,
                "Rescan archive",
                Availability::Unavailable(BUSY),
            ),
        ];
        let tips = tips.map(|(id, role, label, availability)| {
            let focus = self.focus.get(id, cx);
            ui::icon_button(
                control(id, label, &focus, availability),
                role,
                theme,
                &m,
                window,
                logged(cx, format!("Tooltip demo: {label}")),
            )
        });
        let held_menu = Menu {
            label: "View options".into(),
            groups: vec![vec![
                MenuItem::new("held-grid", "Grid", logged(cx, "View: grid"))
                    .icon(IconRole::GridView),
                MenuItem::new("held-list", "List", logged(cx, "View: list"))
                    .icon(IconRole::ListView),
            ]],
        };
        let held_button = ui::menu_button(
            control(
                "tooltip-held",
                "View options",
                &held,
                Availability::Available,
            ),
            IconRole::Adjust,
            held_menu,
            theme,
            &m,
            window,
            cx,
        );
        div()
            .flex()
            .flex_col()
            .gap(px(28.))
            .child(
                block(
                    "overlays-dialogs",
                    "Dialogs",
                    "Each dialog dims the window once, keeps every key and press from what is behind it, and focuses a useful control rather than an irreversible one. Escape, the close button or a press on the backdrop cancel. Closing returns focus to the button that opened it; after Delete, that button is gone, so focus goes to the dialog's fallback.",
                    theme,
                )
                .child(openers)
                .child(caption(
                    "Edit archive: its select opens a popup above the dialog; Discard changes opens a nested confirmation, whose Escape closes only itself; Save keeps the dialog open and undismissable for two seconds. Review changes has a body long enough to scroll. Book details shows the loading indicator inside the dialog.",
                    theme,
                )),
            )
            .child(
                block(
                    "overlays-tooltips",
                    "Tooltips",
                    "Hover after a short delay, or Tab to a control: keyboard focus shows the hint, a pointer press does not. A tooltip never takes focus or blocks a click, moves to stay inside the window, and dismisses with Escape. Blocked and unavailable controls add their reason. An open menu holds its button's tooltip back.",
                    theme,
                )
                .child(row(theme).children(tips).child(held_button)),
            )
            .child(
                block(
                    "overlays-regions",
                    "Regions",
                    "F6 and Shift+F6 move focus between the Sections, Appearance and page regions without tabbing through their controls. They do nothing while a dialog is open.",
                    theme,
                )
                .child(caption("Press F6 now.", theme)),
            )
            .into_any_element()
    }

    /// The open dialog, drawn in front of every section.
    pub(super) fn dialogs(
        &mut self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let open = self.surfaces.open?;
        let m = self.modality.clone();
        let [
            dialog,
            initial,
            details_owner,
            confirm,
            keep,
            discard_confirm,
            sort,
            scan,
            discard,
            cancel,
            save,
            close,
        ] = self.focus.many(
            [
                "dialog",
                "dialog-initial",
                "dialog-details-owner",
                "dialog-confirm",
                "dialog-keep",
                "dialog-discard-confirm",
                "dialog-sort",
                "dialog-scan",
                "dialog-discard",
                "dialog-cancel",
                "dialog-save",
                "dialog-close",
            ],
            cx,
        );
        let opener = |key: &'static str, cx: &Context<Self>| self.focus.get(key, cx);
        let cancel_request = |message: &'static str, cx: &Context<Self>| -> ui::Request {
            Rc::new(on(cx, move |gallery, _, _| gallery.close_dialog(message)))
        };
        let element = match open {
            Open::Delete => {
                let actions = vec![
                    action(
                        "dialog-cancel",
                        "Cancel",
                        &initial,
                        ButtonVariant::Secondary,
                        Availability::Available,
                        theme,
                        &m,
                        window,
                        Box::new(on(cx, |gallery, _, _| {
                            gallery.close_dialog("Delete cancelled")
                        })),
                    ),
                    action(
                        "dialog-delete",
                        "Move to Recycle Bin",
                        &save,
                        ButtonVariant::Destructive,
                        Availability::Available,
                        theme,
                        &m,
                        window,
                        Box::new(on(cx, |gallery, _, _| {
                            gallery.surfaces.deleted = true;
                            gallery.close_dialog("Moved Moby-Dick to the Recycle Bin");
                        })),
                    ),
                ];
                let request = cancel_request("Delete dismissed", cx);
                ui::dialog(
                    Dialog {
                        id: "delete-dialog",
                        title: "Move Moby-Dick to the Recycle Bin?".into(),
                        description: Some(
                            "You can restore it from the Recycle Bin. Its annotations stay in the archive."
                                .into(),
                        ),
                        focus: &dialog,
                        initial: &initial,
                        // The opener disappears once the book is deleted.
                        fallback: &self.focus.get("region-page", cx),
                        dismiss: Dismiss::Cancel(request),
                    },
                    div(),
                    actions,
                    theme,
                    &m,
                    window,
                    cx,
                )
                .into_any_element()
            }
            Open::Edit => {
                let name_focus = self.surfaces.rename.read(cx).focus_handle().clone();
                let saving = self.surfaces.saving;
                let busy = if saving {
                    Availability::Unavailable(SAVING)
                } else {
                    Availability::Available
                };
                let choose_sort = on_value(cx, |gallery, value: usize, _, _| {
                    gallery.surfaces.sort = value;
                    gallery.log(format!("Archive sort: {}", SORTS[value]));
                });
                let sort_select = ui::select(
                    control("dialog-sort", "Default sort", &sort, busy),
                    SORTS
                        .iter()
                        .enumerate()
                        .map(|(value, &label)| Choice {
                            value,
                            label: label.into(),
                            unavailable: None,
                        })
                        .collect(),
                    &self.surfaces.sort,
                    theme,
                    &m,
                    window,
                    cx,
                    choose_sort,
                );
                let confirm_dialog = self.surfaces.discarding.then(|| {
                    let keep_editing = || {
                        on(cx, |gallery, _, _| {
                            gallery.surfaces.discarding = false;
                            gallery.log("Kept editing");
                        })
                    };
                    let actions = vec![
                        action(
                            "confirm-keep",
                            "Keep editing",
                            &keep,
                            ButtonVariant::Secondary,
                            Availability::Available,
                            theme,
                            &m,
                            window,
                            keep_editing(),
                        ),
                        action(
                            "confirm-discard",
                            "Discard",
                            &discard_confirm,
                            ButtonVariant::Destructive,
                            Availability::Available,
                            theme,
                            &m,
                            window,
                            Box::new(on(cx, |gallery, _, _| {
                                gallery.close_dialog("Discarded archive changes");
                            })),
                        ),
                    ];
                    ui::dialog(
                        Dialog {
                            id: "discard-dialog",
                            title: "Discard changes?".into(),
                            description: Some("Your edits to this archive will be lost.".into()),
                            focus: &confirm,
                            initial: &keep,
                            fallback: &discard,
                            dismiss: Dismiss::Cancel(Rc::new(keep_editing())),
                        },
                        div(),
                        actions,
                        theme,
                        &m,
                        window,
                        cx,
                    )
                });
                let body = div()
                    .flex()
                    .flex_col()
                    .items_stretch()
                    .gap_3()
                    .child(self.surfaces.rename.clone())
                    .child(labelled("Default sort", sort_select, theme))
                    .child(ui::switch(
                        control("dialog-scan", "Scan on startup", &scan, busy),
                        self.surfaces.scan,
                        theme,
                        &m,
                        window,
                        on(cx, |gallery, _, _| {
                            gallery.surfaces.scan = !gallery.surfaces.scan
                        }),
                    ))
                    .child(div().flex().child(ui::button(
                        control("dialog-discard", "Discard changes…", &discard, busy),
                        ButtonVariant::Ghost,
                        theme,
                        &m,
                        window,
                        on(cx, |gallery, _, _| gallery.surfaces.discarding = true),
                    )))
                    .children(confirm_dialog);
                let actions = vec![
                    action(
                        "dialog-cancel",
                        "Cancel",
                        &cancel,
                        ButtonVariant::Secondary,
                        busy,
                        theme,
                        &m,
                        window,
                        Box::new(on(cx, |gallery, _, _| {
                            gallery.close_dialog("Edit cancelled")
                        })),
                    ),
                    action(
                        "dialog-save",
                        "Save",
                        &save,
                        ButtonVariant::Primary,
                        busy,
                        theme,
                        &m,
                        window,
                        Box::new(on(cx, |gallery, _, cx| {
                            let name = gallery.surfaces.rename.read(cx).text().trim().to_string();
                            if name.is_empty() {
                                gallery.log("Save refused: the archive needs a name");
                                return;
                            }
                            gallery.surfaces.saving = true;
                            gallery.log(format!("Saving archive \"{name}\""));
                            gallery.surfaces.save = Some(cx.spawn(async move |this, cx| {
                                cx.background_executor().timer(Duration::from_secs(2)).await;
                                this.update(cx, |gallery, cx| {
                                    gallery.surfaces.saving = false;
                                    gallery.close_dialog("Saved archive settings");
                                    cx.notify();
                                })
                                .ok();
                            }));
                        })),
                    ),
                ];
                let request = cancel_request("Edit dismissed", cx);
                ui::dialog(
                    Dialog {
                        id: "edit-dialog",
                        title: "Edit archive".into(),
                        description: Some("Changes apply to this archive only.".into()),
                        focus: &dialog,
                        initial: &name_focus,
                        fallback: &opener("open-edit", cx),
                        dismiss: if saving {
                            Dismiss::Unavailable(SAVING)
                        } else {
                            Dismiss::Cancel(request)
                        },
                    },
                    body,
                    actions,
                    theme,
                    &m,
                    window,
                    cx,
                )
                .into_any_element()
            }
            Open::Review => {
                let body = div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .children((0..24).map(|index| {
                        let book = mock::BOOKS[index % mock::BOOKS.len()];
                        div()
                            .flex()
                            .gap_2()
                            .child(ui::icon(IconRole::FileValid, theme))
                            .child(format!(
                                "{} by {}: metadata will be written to the EPUB.",
                                book.title, book.author
                            ))
                    }));
                let actions = vec![
                    action(
                        "review-close",
                        "Close",
                        &close,
                        ButtonVariant::Secondary,
                        Availability::Available,
                        theme,
                        &m,
                        window,
                        Box::new(on(cx, |gallery, _, _| {
                            gallery.close_dialog("Review closed")
                        })),
                    ),
                    action(
                        "review-apply",
                        "Apply 24 changes",
                        &save,
                        ButtonVariant::Primary,
                        Availability::Available,
                        theme,
                        &m,
                        window,
                        Box::new(on(cx, |gallery, _, _| {
                            gallery.close_dialog("Applied 24 changes")
                        })),
                    ),
                ];
                let request = cancel_request("Review dismissed", cx);
                ui::dialog(
                    Dialog {
                        id: "review-dialog",
                        title: "Review metadata changes".into(),
                        description: Some("These books will be updated.".into()),
                        focus: &dialog,
                        initial: &close,
                        fallback: &opener("open-review", cx),
                        dismiss: Dismiss::Cancel(request),
                    },
                    body,
                    actions,
                    theme,
                    &m,
                    window,
                    cx,
                )
                .into_any_element()
            }
            Open::Details => {
                let details = &self.surfaces.details;
                let pending = matches!(details.readiness(), Readiness::Pending);
                let content = match details.readiness() {
                    Readiness::Ready(current) => {
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .children(current.value.iter().map(|(name, value)| {
                                div()
                                    .flex()
                                    .gap_3()
                                    .child(
                                        div()
                                            .w(px(90.))
                                            .text_color(theme.colors.muted)
                                            .child(*name),
                                    )
                                    .child(value.clone())
                            }))
                    }
                    Readiness::Failed(error) => div().child(error.clone()),
                    Readiness::Idle | Readiness::Pending => div(),
                };
                let body = ui::loading(
                    div()
                        .id("details-body")
                        .role(Role::Group)
                        .aria_label("Book details")
                        .min_h(px(150.))
                        .child(content),
                    &details_owner,
                    pending,
                    "Book details",
                    theme,
                    &m,
                );
                let actions = vec![action(
                    "details-close",
                    "Close",
                    &close,
                    ButtonVariant::Secondary,
                    Availability::Available,
                    theme,
                    &m,
                    window,
                    Box::new(on(cx, |gallery, _, _| {
                        gallery.close_dialog("Details closed")
                    })),
                )];
                let request = cancel_request("Details dismissed", cx);
                ui::dialog(
                    Dialog {
                        id: "details-dialog",
                        title: "Book details".into(),
                        description: None,
                        focus: &dialog,
                        initial: &close,
                        fallback: &opener("open-details", cx),
                        dismiss: Dismiss::Cancel(request),
                    },
                    body,
                    actions,
                    theme,
                    &m,
                    window,
                    cx,
                )
                .into_any_element()
            }
        };
        Some(element)
    }

    pub(super) fn scrolling(
        &mut self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let m = self.modality.clone();
        let c = &theme.colors;
        let selected = self.surfaces.selected;
        let rows = mock::long_rows().iter().enumerate().map(|(index, row)| {
            let focus = self.focus.get(row.id, cx);
            let favorite = self.focus.get(row.favorite, cx);
            let title = row.title.clone();
            ui::list_row(
                control(row.id, row.title.clone(), &focus, Availability::Available),
                selected == index,
                Vec::new(),
                theme,
                &m,
                window,
                on(cx, move |gallery, _, _| {
                    gallery.surfaces.selected = index;
                    gallery.log(format!("Row selected: {title}"));
                }),
            )
            .child(div().flex_1().min_w_0().py_1().child(row.title.clone()))
            .child(
                div()
                    .typography(TypeRole::Meta.style(), theme)
                    .text_color(if selected == index {
                        c.raised_text
                    } else {
                        c.muted
                    })
                    .child(row.author),
            )
            .child(ui::icon_button(
                control(
                    row.favorite,
                    "Show in Explorer",
                    &favorite,
                    Availability::Available,
                ),
                IconRole::FolderOpen,
                theme,
                &m,
                window,
                logged(cx, format!("Show in Explorer: {}", row.title)),
            ))
        });
        let frame = |id: &'static str| {
            div()
                .id(id)
                .rounded(ui::layout::radius::CONTROL)
                .border_1()
                .border_color(c.divider)
                .overflow_hidden()
        };
        let list = ui::scroll_area(
            frame("long-list").w(px(560.)).h(px(360.)),
            &self.surfaces.list,
            theme,
            &m,
            div().flex().flex_col().p_1().gap_0p5().children(rows),
        );
        let short = ui::scroll_area(
            frame("short-list").w(px(560.)).h(px(140.)),
            &self.surfaces.short,
            theme,
            &m,
            div()
                .flex()
                .flex_col()
                .p_3()
                .gap_1()
                .children(mock::BOOKS[..3].iter().map(|book| div().child(book.title))),
        );
        let paragraphs = |count: usize| {
            div().flex().flex_col().gap_3().p_3().children((0..count).map(|index| {
                div().child(format!(
                    "Paragraph {}. Call me Ishmael. Some years ago, never mind how long precisely, having little or no money in my purse, and nothing particular to interest me on shore, I thought I would sail about a little and see the watery part of the world.",
                    index + 1
                ))
            }))
        };
        let inner = ui::scroll_area(
            frame("inner-region").mx_3().h(px(160.)),
            &self.surfaces.inner,
            theme,
            &m,
            paragraphs(6),
        );
        let outer = ui::scroll_area(
            frame("outer-region").w(px(560.)).h(px(320.)),
            &self.surfaces.outer,
            theme,
            &m,
            div()
                .flex()
                .flex_col()
                .child(paragraphs(2))
                .child(inner)
                .child(paragraphs(4)),
        );
        div()
            .flex()
            .flex_col()
            .gap(px(28.))
            .child(
                block(
                    "scroll-long",
                    "Long list",
                    "Drag the thumb, press the track to page, or use the wheel or touchpad without acceleration. With focus in the list, Tab through rows and their buttons: the focused control scrolls into view with room for its ring. Arrow keys, Page Up, Page Down, Home and End scroll the region.",
                    theme,
                )
                .child(list),
            )
            .child(
                block(
                    "scroll-short",
                    "Content that fits",
                    "The gutter is reserved even with nothing to scroll, so content never shifts when it starts to overflow.",
                    theme,
                )
                .child(short),
            )
            .child(
                block(
                    "scroll-nested",
                    "Nested regions",
                    "The wheel moves the region under the pointer and passes to the outer one only at an end.",
                    theme,
                )
                .child(outer),
            )
            .into_any_element()
    }
}

const SORTS: [&str; 3] = ["Title", "Author", "Recently added"];
