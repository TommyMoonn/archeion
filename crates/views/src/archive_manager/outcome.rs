//! The host's answers to the view's requests, and the copy for each outcome
//! (COPY-012 to COPY-015).
//!
//! Each outcome is reported once, where it belongs (CMP-031, STATE-039): a
//! field's problem beside that field, a registered archive's problem in its
//! row, and anything else in the task's status line. A success the window
//! already shows, such as a renamed, reconnected or forgotten row, adds no
//! message. Focus returns to the control that asked, or to the field or row
//! that needs attention (A11Y-015).

use domain::archive_registry::NameProblem;
use gpui::{Context, SharedString, Window};

use super::{
    ArchiveDone, ArchiveError, ArchiveFailure, ArchiveId, ArchiveManager, ArchiveResult,
    ArchiveStore, Busy, LibraryProblem, Location, Scoped, Tone, Unreadable,
    create::folder_name_problem, error,
};

impl ArchiveManager {
    /// Settles the operation the view asked for.
    pub fn finish(&mut self, result: ArchiveResult, window: &mut Window, cx: &mut Context<Self>) {
        let Some(busy) = self.busy.take() else {
            return;
        };
        match (busy, result) {
            (_, Ok(ArchiveDone::Cancelled)) => self.return_focus(busy, window, cx),
            (_, Ok(ArchiveDone::Opened)) => self.reset_form(window, cx),
            (_, Ok(ArchiveDone::Parent(parent))) => {
                self.parent = Some(parent);
                self.errors.location = None;
                self.errors.form = None;
                self.check_destination(cx);
                window.focus(&self.focus.browse, cx);
            }
            (_, Ok(ArchiveDone::Renamed)) => {
                self.renaming = None;
                self.return_focus(busy, window, cx);
            }
            (_, Ok(ArchiveDone::Forgotten)) => {
                // The dialog's fallback takes focus to the neighboring row.
                self.forgetting = None;
                self.forget_error = None;
            }
            // The reconnected row loses its flag when the list refreshes.
            (_, Ok(ArchiveDone::Located)) => self.return_focus(busy, window, cx),
            (_, Ok(ArchiveDone::Revealed | ArchiveDone::Reloaded)) => {}
            (_, Ok(ArchiveDone::Reset(kept))) => {
                let message = match kept {
                    Some(kept) => {
                        format!("Started a new archive list. The old one was kept as {kept}.")
                    }
                    None => "Started a new archive list.".to_owned(),
                };
                self.feedback = Some((Tone::Success, message.into()));
            }
            (_, Err(ArchiveFailure::Added(error))) => {
                // The new archive is in the list now; a retried form would
                // only meet it as a conflict.
                self.reset_form(window, cx);
                let next = match error {
                    ArchiveError::Location(location) => location_problem(location),
                    _ => "Open it from the list to try again.",
                };
                self.feedback = super::error(format!(
                    "The archive was added to the list but could not be opened. {next}"
                ));
            }
            (busy, Err(ArchiveFailure::Library { problem, added })) => {
                // A new archive is in the list now; a retried form would
                // only meet it as a conflict.
                if added {
                    self.reset_form(window, cx);
                }
                let what = match problem {
                    LibraryProblem::Folder => "Its folder could not be read.",
                    LibraryProblem::Data => "Its book list could not be read.",
                };
                match busy {
                    Busy::Open(id) => {
                        let message = match problem {
                            LibraryProblem::Folder => "Could not read its folder.",
                            LibraryProblem::Data => "Could not read its book list.",
                        };
                        self.report_row(id, message, window, cx);
                    }
                    _ if added => {
                        self.feedback = error(format!(
                            "Could not open the archive. {what} It was added to the list, so you can open it from there."
                        ));
                    }
                    _ => {
                        self.feedback =
                            error(format!("Could not open the archive. {what} Try again."));
                    }
                }
            }
            (busy, Err(failure)) => self.failed(busy, failure, window, cx),
        }
        cx.notify();
    }

    /// Returns focus to the control that asked, as after a dismissed picker
    /// (DAM-006).
    fn return_focus(&mut self, busy: Busy, window: &mut Window, cx: &mut Context<Self>) {
        let target = match busy {
            Busy::OpenFolder => Some(self.focus.open_folder.clone()),
            Busy::ChooseParent => Some(self.focus.browse.clone()),
            Busy::Locate(id) | Busy::Rename(id) => self.row_focus(id),
            _ => None,
        };
        if let Some(target) = target {
            window.focus(&target, cx);
        }
    }

    /// Shows why an operation on a registered archive failed in that
    /// archive's row, for a failure its availability flag does not already
    /// state (DAM-005).
    fn report_row(
        &mut self,
        id: ArchiveId,
        message: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.row_issue = Some((id, message.into()));
        // A failed switch returns to a useful selection (DAM-009).
        if let Some(row) = self.row_focus(id) {
            window.focus(&row, cx);
        }
    }

    /// The archive left the list elsewhere: whatever was under way on its row
    /// ends, and focus moves to where its row was (INT-009).
    fn gone(&mut self, id: ArchiveId, window: &mut Window, cx: &mut Context<Self>) {
        self.renaming = None;
        self.forgetting = None;
        self.forget_error = None;
        self.row_issue = None;
        self.feedback = error("That archive is no longer in the list.");
        window.focus(&self.after_removal(id), cx);
    }

    fn failed(
        &mut self,
        busy: Busy,
        failure: ArchiveFailure,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let unreadable = match failure {
            ArchiveFailure::Store(unreadable) => unreadable,
            ArchiveFailure::Picker => {
                let message = "The folder picker could not open. Try again.";
                match busy {
                    Busy::ChooseParent => {
                        self.errors.location = Some(message.into());
                        window.focus(&self.focus.browse, cx);
                    }
                    Busy::Locate(id) => {
                        self.report_row(id, "The folder picker did not open.", window, cx)
                    }
                    _ => {
                        self.feedback = error(message);
                        self.return_focus(busy, window, cx);
                    }
                }
                return;
            }
            ArchiveFailure::Added(_) | ArchiveFailure::Library { .. } => return,
            ArchiveFailure::Window => {
                self.feedback =
                    error("The archive is open, but the Library window could not open. Try again.");
                return;
            }
            ArchiveFailure::Explorer => {
                if let Busy::Reveal(id) = busy {
                    self.report_row(id, "Explorer could not show it.", window, cx);
                }
                return;
            }
            ArchiveFailure::Refused(error) => {
                self.refused(busy, error, window, cx);
                return;
            }
        };
        // The catalog explains the unreadable list and offers its recovery;
        // this line only reports that the attempt did not change it.
        self.store = ArchiveStore::Unreadable(unreadable);
        self.listing = Scoped::default();
        // No row remains to edit, confirm or explain; the failure's own
        // recovery takes focus.
        self.renaming = None;
        self.forgetting = None;
        self.forget_error = None;
        self.row_issue = None;
        window.focus(&self.focus.retry, cx);
        self.feedback = error(match busy {
            Busy::Reset => "Could not start a new archive list. Try again.",
            _ => "The archive list still cannot be read.",
        });
    }

    /// Copy for a refused operation, beside the field or row it concerns
    /// (DAM-007, COPY-012 to COPY-015). Entered values stay.
    fn refused(
        &mut self,
        busy: Busy,
        refusal: ArchiveError,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A registered archive that has gone, or whose folder has, is shown
        // as it is now.
        if matches!(
            refusal,
            ArchiveError::NotRegistered | ArchiveError::Location(_) | ArchiveError::StillAvailable
        ) && !matches!(busy, Busy::Create | Busy::OpenFolder)
        {
            self.refresh(cx);
        }
        match busy {
            Busy::Create => {
                let name = self.name.read(cx).focus_handle().clone();
                let field = match refusal {
                    ArchiveError::InvalidName(problem) => {
                        self.errors.name = Some(folder_name_problem(problem).into());
                        name
                    }
                    ArchiveError::DestinationExists => {
                        self.errors.name = Some("This name is already taken here.".into());
                        name
                    }
                    ArchiveError::Conflict(_) => {
                        self.errors.name = Some("A saved archive already uses this folder.".into());
                        name
                    }
                    ArchiveError::Location(_) => {
                        self.errors.location = Some("A folder cannot be created here.".into());
                        self.focus.browse.clone()
                    }
                    ArchiveError::Incomplete { destination, .. } => {
                        self.errors.form = Some(
                            format!(
                                "Could not create the archive or remove the new folder {}. Delete it if unneeded.",
                                destination.display()
                            )
                            .into(),
                        );
                        self.focus.submit.clone()
                    }
                    _ => {
                        self.errors.form = Some("Could not create the archive. Try again.".into());
                        self.focus.submit.clone()
                    }
                };
                window.focus(&field, cx);
            }
            Busy::Rename(id)
            | Busy::Forget(id)
            | Busy::Open(id)
            | Busy::Reveal(id)
            | Busy::Locate(id)
                if matches!(refusal, ArchiveError::NotRegistered) =>
            {
                self.gone(id, window, cx)
            }
            Busy::Rename(_) => {
                if let Some(renaming) = &mut self.renaming {
                    renaming.error = Some(match refusal {
                        ArchiveError::InvalidName(problem) => display_name_problem(problem).into(),
                        _ => "Could not save the name. Try again.".into(),
                    });
                }
                let field = self.rename.read(cx).focus_handle().clone();
                window.focus(&field, cx);
            }
            Busy::Forget(_) => {
                self.forget_error = Some("Could not update the archive list. Try again.".into());
            }
            Busy::Open(id) | Busy::Reveal(id) => match refusal {
                // The refreshed row's own flag states the folder's
                // availability; a second message would repeat it.
                ArchiveError::Location(_) => {
                    if let Some(row) = self.row_focus(id) {
                        window.focus(&row, cx);
                    }
                }
                _ => {
                    let message = match busy {
                        Busy::Open(_) => "Could not open it. Try again.",
                        _ => "Could not show it. Try again.",
                    };
                    self.report_row(id, message, window, cx)
                }
            },
            Busy::Locate(id) => {
                let message: SharedString = match refusal {
                    ArchiveError::Conflict(other) => {
                        format!("Already saved as {}.", self.name_of(other)).into()
                    }
                    ArchiveError::StillAvailable => "Its folder is available again.".into(),
                    ArchiveError::Location(Location::Unsupported) => {
                        "Choose an ordinary folder.".into()
                    }
                    ArchiveError::Location(_) => "Cannot access that folder.".into(),
                    _ => "The archive list was not updated.".into(),
                };
                self.report_row(id, message, window, cx);
            }
            Busy::OpenFolder => {
                let next = match refusal {
                    ArchiveError::Conflict(other) => {
                        format!("It is already saved as {}.", self.name_of(other))
                    }
                    ArchiveError::Location(Location::Unsupported) => {
                        "Choose an ordinary folder, not a link, file or Archeion storage folder."
                            .to_owned()
                    }
                    ArchiveError::Location(_) => {
                        "Check that its drive is connected and that you can open it.".to_owned()
                    }
                    _ => "The archive list could not be updated. Try again.".to_owned(),
                };
                self.feedback = error(format!("Could not open the folder. {next}"));
                window.focus(&self.focus.open_folder, cx);
            }
            Busy::ChooseParent | Busy::Reload | Busy::Reset => {
                self.feedback = error("The operation did not complete. Try again.");
            }
        }
    }
}

pub(super) fn display_name_problem(problem: NameProblem) -> &'static str {
    match problem {
        NameProblem::TooLong => "Use 255 characters or fewer.",
        NameProblem::ControlCharacter => "Remove the control characters.",
        _ => "Enter a name.",
    }
}

/// Why a newly added archive's folder cannot be used now, and what to do
/// (DAM-005, ARC-005). Locate folder… and Check again are in its row's menu.
fn location_problem(location: Location) -> &'static str {
    match location {
        Location::Missing => "Folder not found. Locate it.",
        Location::Inaccessible => "Cannot access its folder.",
        Location::Unsupported | Location::Available => "Not a usable folder. Locate it.",
    }
}

pub(super) fn unreadable_guidance(unreadable: Unreadable) -> &'static str {
    match unreadable {
        Unreadable::Damaged => {
            "The list is damaged. Start a new one; your folders and books are unchanged."
        }
        Unreadable::Newer => {
            "A newer Archeion saved this list. Use that version, or start a new list."
        }
        Unreadable::Inaccessible => "Close other copies of Archeion, then try again.",
    }
}
