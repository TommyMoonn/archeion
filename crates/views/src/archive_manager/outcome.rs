//! The host's answers to the view's requests, and the copy for each outcome
//! (COPY-012 to COPY-015).

use domain::archive_registry::NameProblem;
use gpui::{Context, Window};

use super::{
    ArchiveDone, ArchiveError, ArchiveFailure, ArchiveManager, ArchiveResult, ArchiveStore, Busy,
    Feedback, LibraryProblem, Location, Scoped, Tone, Unreadable, create::folder_name_problem,
};

impl ArchiveManager {
    /// Settles the operation the view asked for.
    pub fn finish(&mut self, result: ArchiveResult, window: &mut Window, cx: &mut Context<Self>) {
        let Some(busy) = self.busy.take() else {
            return;
        };
        match (busy, result) {
            (_, Ok(ArchiveDone::Cancelled)) => {}
            (_, Ok(ArchiveDone::Opened)) => {
                self.feedback = None;
                self.reset_form(window, cx);
            }
            (_, Ok(ArchiveDone::Parent(parent))) => {
                self.parent = Some(parent);
                self.errors.location = None;
                self.errors.form = None;
                self.check_destination(cx);
            }
            (Busy::Locate(id), Ok(ArchiveDone::Located)) => {
                self.feedback = Some(Feedback {
                    tone: Tone::Success,
                    title: format!("{} is available again.", self.name_of(id)).into(),
                    detail: None,
                });
            }
            (_, Ok(ArchiveDone::Renamed | ArchiveDone::Forgotten)) => {
                self.dialog = None;
                self.dialog_error = None;
            }
            (_, Ok(ArchiveDone::Located | ArchiveDone::Revealed | ArchiveDone::Reloaded)) => {}
            (_, Ok(ArchiveDone::Reset(kept))) => {
                self.feedback = Some(Feedback {
                    tone: Tone::Success,
                    title: "Started a new archive list.".into(),
                    detail: kept.map(|kept| format!("The old list was kept as {kept}.").into()),
                });
            }
            (_, Err(ArchiveFailure::Added(error))) => {
                // The new archive is in the list now; a retried form would
                // only meet it as a conflict.
                self.reset_form(window, cx);
                let detail = match error {
                    ArchiveError::Location(_) => saved_location_problem(&error),
                    _ => "Open it from the list to try again.",
                };
                self.feedback = Some(Feedback::error(
                    "The archive was added to the list but could not be opened",
                    detail,
                ));
            }
            (busy, Err(ArchiveFailure::Library { problem, added })) => {
                // A new archive is in the list now; a retried form would
                // only meet it as a conflict.
                if added {
                    self.reset_form(window, cx);
                }
                let title = match busy {
                    Busy::Open(id) => format!("Could not open {}", self.name_of(id)),
                    _ => "Could not open the archive".into(),
                };
                let detail = match problem {
                    LibraryProblem::Folder => {
                        "Its folder could not be read. Check that it is available."
                    }
                    LibraryProblem::Data => "Its book list could not be read. Try again.",
                };
                let detail = if added {
                    format!(
                        "{detail} The archive was added to the list, so you can open it from there."
                    )
                } else {
                    detail.into()
                };
                self.feedback = Some(Feedback::error(title, detail));
            }
            (busy, Err(failure)) => self.failed(busy, failure),
        }
        cx.notify();
    }

    fn failed(&mut self, busy: Busy, failure: ArchiveFailure) {
        let unreadable = match failure {
            ArchiveFailure::Store(unreadable) => unreadable,
            ArchiveFailure::Picker => {
                let message = "The folder picker could not open. Try again.";
                match busy {
                    Busy::ChooseParent => self.errors.location = Some(message.into()),
                    _ => {
                        self.feedback = Some(Feedback::error("Could not choose a folder", message))
                    }
                }
                return;
            }
            ArchiveFailure::Added(_) | ArchiveFailure::Library { .. } => return,
            ArchiveFailure::Window => {
                self.feedback = Some(Feedback::error(
                    "Could not show the Library",
                    "The main window could not open. Try again.",
                ));
                return;
            }
            ArchiveFailure::Explorer => {
                let Busy::Reveal(id) = busy else { return };
                self.feedback = Some(Feedback::error(
                    format!("Could not show {} in Explorer", self.name_of(id)),
                    "Explorer did not open the folder. Try again.",
                ));
                return;
            }
            ArchiveFailure::Refused(error) => {
                self.refused(busy, error);
                return;
            }
        };
        self.store = ArchiveStore::Unreadable(unreadable);
        self.listing = Scoped::default();
        self.feedback = Some(Feedback::error(
            match busy {
                Busy::Reset => "Could not start a new archive list",
                _ => "The archive list still cannot be read",
            },
            unreadable_guidance(unreadable),
        ));
    }

    /// Copy for a refused operation, beside the field or target it concerns
    /// (DAM-007, COPY-012 to COPY-015). Entered values stay.
    fn refused(&mut self, busy: Busy, error: ArchiveError) {
        match busy {
            Busy::Create => match error {
                ArchiveError::InvalidName(problem) => {
                    self.errors.name = Some(folder_name_problem(problem).into());
                }
                ArchiveError::DestinationExists => {
                    self.errors.name = Some("This name is already taken here.".into());
                }
                ArchiveError::Location(_) => {
                    self.errors.location = Some("A folder cannot be created here.".into());
                }
                ArchiveError::Conflict(_) => {
                    self.errors.name = Some("A saved archive already uses this folder.".into());
                }
                ArchiveError::Incomplete { destination, .. } => {
                    self.errors.form = Some(
                        format!(
                            "Could not create the archive or remove the new folder {}. Delete it if unneeded.",
                            destination.display()
                        )
                        .into(),
                    );
                }
                _ => {
                    self.errors.form = Some("The archive could not be created. Try again.".into());
                }
            },
            Busy::Rename(_) => {
                self.dialog_error = Some(match error {
                    ArchiveError::InvalidName(problem) => display_name_problem(problem).into(),
                    ArchiveError::NotRegistered => "This archive is no longer in the list.".into(),
                    _ => "The name could not be saved. Try again.".into(),
                });
            }
            Busy::Forget(_) => {
                self.dialog_error = Some(match error {
                    ArchiveError::NotRegistered => "This archive is no longer in the list.".into(),
                    _ => "The archive list could not be updated. Try again.".into(),
                });
            }
            Busy::Open(id) | Busy::Reveal(id) => {
                let name = self.name_of(id);
                let title = match busy {
                    Busy::Reveal(_) => format!("Could not show {name} in Explorer"),
                    _ => format!("Could not open {name}"),
                };
                self.feedback = Some(Feedback::error(title, saved_location_problem(&error)));
            }
            Busy::OpenFolder | Busy::Locate(_) => {
                let title = match busy {
                    Busy::Locate(id) => format!("Could not locate {}", self.name_of(id)),
                    _ => "Could not open this folder".to_owned(),
                };
                let detail = match error {
                    ArchiveError::Conflict(other) => {
                        format!("This folder is already saved as {}.", self.name_of(other))
                    }
                    ArchiveError::StillAvailable => {
                        "Its saved folder is available again. Open it from the list.".to_owned()
                    }
                    ArchiveError::Location(Location::Unsupported) => {
                        "Choose an ordinary folder, not a link, file or Archeion storage folder."
                            .to_owned()
                    }
                    ArchiveError::Location(_) => {
                        "This folder cannot be accessed. Check the drive and permissions."
                            .to_owned()
                    }
                    ArchiveError::NotRegistered => {
                        "This archive is no longer in the list.".to_owned()
                    }
                    _ => "The archive list could not be updated. Try again.".to_owned(),
                };
                self.feedback = Some(Feedback::error(title, detail));
            }
            Busy::ChooseParent | Busy::Reload | Busy::Reset => {
                self.feedback = Some(Feedback::error(
                    "The operation did not complete",
                    "Try again.",
                ));
            }
        }
    }
}

fn display_name_problem(problem: NameProblem) -> &'static str {
    match problem {
        NameProblem::TooLong => "Use a name of 255 characters or fewer.",
        NameProblem::ControlCharacter => "Remove the control characters from the name.",
        _ => "Enter a name.",
    }
}

/// Why a saved archive's folder cannot be used now (DAM-005, ARC-005).
fn saved_location_problem(error: &ArchiveError) -> &'static str {
    match error {
        ArchiveError::Location(Location::Missing) => {
            "Its folder was not found. Reconnect the drive or locate the folder."
        }
        ArchiveError::Location(Location::Inaccessible) => {
            "Its folder cannot be accessed. Check the drive and permissions."
        }
        ArchiveError::Location(Location::Unsupported) => {
            "Its location is no longer a usable folder. Locate the folder."
        }
        ArchiveError::NotRegistered => "This archive is no longer in the list.",
        _ => "The archive list could not be updated. Try again.",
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
