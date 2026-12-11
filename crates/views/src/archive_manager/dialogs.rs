//! The Forget confirmation, a blocking dialog over the manager (DAM-004,
//! ARC-004, COPY-017).

use std::rc::Rc;

use gpui::{AnyElement, Context, FocusHandle, IntoElement, ParentElement, Styled, Window, div};
use ui::{Availability, ButtonVariant, Control, Dialog, Dismiss, Theme};

use super::{ArchiveId, ArchiveManager, ArchiveRequest, BUSY, Busy, act};

impl ArchiveManager {
    pub(super) fn confirm_forget(&mut self, id: ArchiveId, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        self.forgetting = Some(id);
        self.forget_error = None;
        cx.notify();
    }

    pub(super) fn close_dialog(&mut self, cx: &mut Context<Self>) {
        if matches!(self.busy, Some(Busy::Forget(_))) {
            return;
        }
        self.forgetting = None;
        self.forget_error = None;
        cx.notify();
    }

    /// Where focus goes once an archive's row leaves the list: the row that
    /// takes its place, the one before it, or the entry actions when the
    /// list is left empty (INT-009).
    pub(super) fn after_removal(&self, id: ArchiveId) -> FocusHandle {
        let rows = self.rows().map_or(&[][..], |listing| &listing.rows[..]);
        let neighbor = rows.iter().position(|row| row.id == id).and_then(|at| {
            rows.get(at + 1)
                .or_else(|| at.checked_sub(1).and_then(|before| rows.get(before)))
        });
        neighbor
            .and_then(|row| self.focus.rows.get(&row.id))
            .map_or_else(|| self.focus.open_folder.clone(), |[row, _]| row.clone())
    }

    pub(super) fn render_dialog(
        &mut self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let id = self.forgetting?;
        let m = self.modality.clone();
        let busy = matches!(self.busy, Some(Busy::Forget(_)));
        let availability = if busy {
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
        let error = ui::status("archive-dialog-error", self.forget_error.clone(), theme)
            .text_color(theme.colors.error);
        let fallback = self.after_removal(id);
        let name = self.name_of(id);
        Some(
            ui::dialog(
                Dialog {
                    id: "forget-dialog",
                    title: format!("Forget {name}?").into(),
                    description: Some(
                        "Archeion removes this archive from the list. Its folder, books and reading data stay where they are, and you can open the folder again later."
                            .into(),
                    ),
                    focus: &self.focus.dialog,
                    // Never the irreversible action first (A11Y-014).
                    initial: &self.focus.dialog_cancel,
                    fallback: &fallback,
                    dismiss,
                },
                div().child(error),
                vec![
                    ui::button(
                        Control {
                            id: "dialog-cancel",
                            label: "Cancel".into(),
                            description: None,
                            focus: &self.focus.dialog_cancel,
                            availability,
                        },
                        ButtonVariant::Secondary,
                        theme,
                        &m,
                        window,
                        act(cx, |view, _, cx| view.close_dialog(cx)),
                    )
                    .into_any_element(),
                    ui::button(
                        Control {
                            id: "dialog-forget",
                            label: "Forget".into(),
                            description: None,
                            focus: &self.focus.dialog_confirm,
                            availability,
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
        )
    }
}
