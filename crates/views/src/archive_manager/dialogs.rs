//! Rename and Forget, each a blocking dialog over the manager (DAM-004,
//! ARC-004).

use std::rc::Rc;

use gpui::{AnyElement, Context, IntoElement, ParentElement, Styled, Window, div};
use ui::{Availability, ButtonVariant, Control, Dialog, Dismiss, Theme};

use super::{ArchiveId, ArchiveManager, ArchiveRequest, BUSY, Busy, Open, act};

impl ArchiveManager {
    pub(super) fn open_dialog(&mut self, open: Open, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        if let Open::Rename(id) = open {
            let name = self.name_of(id);
            self.rename
                .update(cx, |input, cx| input.set_text(&name, window, cx));
        }
        self.dialog = Some(open);
        self.dialog_error = None;
        cx.notify();
    }

    pub(super) fn close_dialog(&mut self, cx: &mut Context<Self>) {
        if matches!(self.busy, Some(Busy::Rename(_) | Busy::Forget(_))) {
            return;
        }
        self.dialog = None;
        self.dialog_error = None;
        cx.notify();
    }

    pub(super) fn save_name(&mut self, id: ArchiveId, cx: &mut Context<Self>) {
        let name = self.rename.read(cx).text().trim().to_owned();
        if name.is_empty() {
            return;
        }
        self.request(Busy::Rename(id), ArchiveRequest::Rename(id, name), cx);
    }

    pub(super) fn render_dialog(
        &mut self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let open = self.dialog?;
        let m = self.modality.clone();
        let busy = matches!(self.busy, Some(Busy::Rename(_) | Busy::Forget(_)));
        let actions_availability = if busy {
            Availability::Unavailable(BUSY)
        } else {
            Availability::Available
        };
        let cancel: ui::Request = Rc::new(act(cx, |view, _, cx| view.close_dialog(cx)));
        let dismiss = if busy {
            Dismiss::Unavailable(BUSY)
        } else {
            Dismiss::Cancel(cancel)
        };
        let error = ui::status("archive-dialog-error", self.dialog_error.clone(), theme)
            .text_color(theme.colors.error);
        let (id, row_focus) = match open {
            Open::Rename(id) | Open::Forget(id) => {
                (id, self.focus.rows.get(&id).map(|[row, _]| row.clone()))
            }
        };
        let fallback = row_focus.unwrap_or_else(|| self.focus.list.clone());
        let name = self.name_of(id);
        let cancel_button = ui::button(
            Control {
                id: "dialog-cancel",
                label: "Cancel".into(),
                description: None,
                focus: &self.focus.dialog_cancel,
                availability: actions_availability,
            },
            ButtonVariant::Secondary,
            theme,
            &m,
            window,
            act(cx, |view, _, cx| view.close_dialog(cx)),
        )
        .into_any_element();
        let element = match open {
            Open::Rename(id) => {
                self.rename.update(cx, |input, cx| {
                    input.set_availability(actions_availability, window, cx)
                });
                let empty = self.rename.read(cx).text().trim().is_empty();
                let save = if busy {
                    Availability::Unavailable(BUSY)
                } else if empty {
                    Availability::Blocked("Enter a name.")
                } else {
                    Availability::Available
                };
                let initial = self.rename.read(cx).focus_handle().clone();
                ui::dialog(
                    Dialog {
                        id: "rename-dialog",
                        title: format!("Rename {name}").into(),
                        description: Some(
                            "This changes the name Archeion shows. The folder keeps its name."
                                .into(),
                        ),
                        focus: &self.focus.dialog,
                        initial: &initial,
                        fallback: &fallback,
                        dismiss,
                    },
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(self.rename.clone())
                        .child(error),
                    vec![
                        cancel_button,
                        ui::button(
                            Control {
                                id: "dialog-save",
                                label: "Save".into(),
                                description: None,
                                focus: &self.focus.dialog_confirm,
                                availability: save,
                            },
                            ButtonVariant::Primary,
                            theme,
                            &m,
                            window,
                            act(cx, move |view, _, cx| view.save_name(id, cx)),
                        )
                        .into_any_element(),
                    ],
                    theme,
                    &m,
                    window,
                    cx,
                )
                .into_any_element()
            }
            Open::Forget(id) => ui::dialog(
                Dialog {
                    id: "forget-dialog",
                    title: format!("Forget {name}?").into(),
                    description: Some(
                        "Archeion removes this archive from the list. Its folder, books and reading data stay where they are, and you can open the folder again later."
                            .into(),
                    ),
                    focus: &self.focus.dialog,
                    initial: &self.focus.dialog_cancel,
                    fallback: &self.focus.list,
                    dismiss,
                },
                div().child(error),
                vec![
                    cancel_button,
                    ui::button(
                        Control {
                            id: "dialog-forget",
                            label: "Forget".into(),
                            description: None,
                            focus: &self.focus.dialog_confirm,
                            availability: actions_availability,
                        },
                        ButtonVariant::Destructive,
                        theme,
                        &m,
                        window,
                        act(cx, move |view, _, cx| {
                            view.request(Busy::Forget(id), ArchiveRequest::Forget(id), cx)
                        }),
                    )
                    .into_any_element(),
                ],
                theme,
                &m,
                window,
                cx,
            )
            .into_any_element(),
        };
        Some(element)
    }
}
