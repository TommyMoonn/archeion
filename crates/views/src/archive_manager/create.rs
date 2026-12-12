//! The create form: a folder name, its location and the actual new folder
//! (DAM-007, DAM-008, ARC-002). It takes the task column's width.
//!
//! One reserved line between the fields and Create shows the actual new
//! folder or, in its place, the form's first problem, so no message moves
//! Create and several never stack up. The field a problem concerns also
//! carries it: the name field reads as invalid and the location group is
//! described by it (A11Y-021).

use domain::archive_registry::{NameProblem, create_destination, validate_folder_name};
use gpui::{
    AnyElement, AppContext, Context, InteractiveElement, IntoElement, ParentElement, Role,
    SharedString, StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder, px,
};
use ui::{
    Availability, ButtonVariant, Control, IconRole, Readiness, Scoped, Theme, TypeRole, Typography,
};

use super::{ArchiveError, ArchiveManager, ArchiveRequest, BUSY, Busy, CreateErrors, Page, act};

impl ArchiveManager {
    pub(super) fn show_create(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.page == Page::Create || self.busy.is_some() {
            return;
        }
        self.page = Page::Create;
        self.transition.turn(true);
        self.feedback = None;
        let name = self.name.read(cx).focus_handle().clone();
        window.focus(&name, cx);
        cx.notify();
    }

    pub(super) fn show_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.page != Page::Create || self.busy.is_some() {
            return;
        }
        self.page = Page::List;
        self.transition.turn(false);
        // The form keeps its values for a later return (DAM-007).
        window.focus(&self.focus.create, cx);
        cx.notify();
    }

    pub(super) fn reset_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.page = Page::List;
        self.transition = ui::PageEntry::default();
        self.parent = None;
        self.errors = CreateErrors::default();
        self.destination = Scoped::default();
        self.name
            .update(cx, |input, cx| input.set_text("", window, cx));
    }

    /// Checks the new folder's destination as the name or parent changes. The
    /// filesystem is consulted off the UI thread; only the latest check
    /// publishes.
    pub(super) fn check_destination(&mut self, cx: &mut Context<Self>) {
        let name = self.name.read(cx).text().to_owned();
        let Some(parent) = self.parent.clone() else {
            self.destination = Scoped::default();
            cx.notify();
            return;
        };
        if validate_folder_name(&name).is_err() {
            self.destination = Scoped::default();
            cx.notify();
            return;
        }
        let scope = (parent.clone(), name.clone());
        let work = cx.background_spawn(async move { create_destination(&parent, &name) });
        self.destination
            .load(scope, work, |view: &mut Self| &mut view.destination, cx);
    }

    pub(super) fn create(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        let name = self.name.read(cx).text().to_owned();
        if let Err(problem) = validate_folder_name(&name) {
            self.errors.name = Some(folder_name_problem(problem).into());
            let field = self.name.read(cx).focus_handle().clone();
            window.focus(&field, cx);
            cx.notify();
            return;
        }
        let Some(parent) = self.parent.clone() else {
            self.errors.location = Some("Choose a location.".into());
            window.focus(&self.focus.browse, cx);
            cx.notify();
            return;
        };
        // Only a confirmed, available destination is created; a failed one
        // already shows its problem, and a pending one settles shortly.
        let confirmed = matches!(
            self.destination.readiness(),
            Readiness::Ready(current) if current.refresh_failed.is_none()
        );
        if !confirmed {
            return;
        }
        self.errors = CreateErrors::default();
        self.request(Busy::Create, ArchiveRequest::Create { parent, name }, cx);
    }

    pub(super) fn render_form(
        &mut self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = &theme.colors;
        let m = &self.modality;
        let creating = self.busy == Some(Busy::Create);
        let busy = if self.busy.is_some() {
            Availability::Unavailable(BUSY)
        } else {
            Availability::Available
        };
        let field_availability = busy;
        self.name.update(cx, |input, cx| {
            input.set_availability(field_availability, window, cx)
        });
        let typed = self.name.read(cx).text().to_owned();
        // A name problem shows as soon as there is a name to judge.
        let name_error = self.errors.name.clone().or_else(|| {
            (!typed.is_empty())
                .then(|| validate_folder_name(&typed).err())
                .flatten()
                .map(|problem| folder_name_problem(problem).into())
        });
        let destination_error = match self.destination.readiness() {
            Readiness::Failed(error) => Some(error),
            Readiness::Ready(current) => current.refresh_failed,
            _ => None,
        };
        let (name_error, location_error) = match destination_error {
            Some(ArchiveError::DestinationExists) if name_error.is_none() => (
                Some("This name is already taken here.".into()),
                self.errors.location.clone(),
            ),
            Some(ArchiveError::InvalidName(problem)) if name_error.is_none() => (
                Some(folder_name_problem(*problem).into()),
                self.errors.location.clone(),
            ),
            Some(ArchiveError::Location(_)) if self.errors.location.is_none() => {
                (name_error, Some("A folder cannot be created here.".into()))
            }
            Some(ArchiveError::Failed(_)) if self.errors.location.is_none() => (
                name_error,
                Some("Could not check this location. Choose it again.".into()),
            ),
            _ => (name_error, self.errors.location.clone()),
        };
        let preview = match self.destination.readiness() {
            Readiness::Ready(current) if current.refresh_failed.is_none() => {
                Some(SharedString::from(current.value.display().to_string()))
            }
            _ => None,
        };
        // Create stays available, as Browse does: pressing it reports what is
        // missing beside the field and moves focus there (DAM-007).
        let create = busy;
        // The name field reads as invalid and carries its problem in its
        // description, so returning to it repeats the message (A11Y-021).
        self.name
            .update(cx, |input, cx| input.set_error(name_error.clone(), cx));
        let location_description = location_error.clone();
        let problem = name_error
            .clone()
            .or(location_error)
            .or_else(|| self.errors.form.clone());
        let showing_problem = problem.is_some();
        let error = div()
            .id("create-archive-error")
            .role(Role::Status)
            .typography(TypeRole::Meta.style(), theme)
            .text_color(c.error)
            .when_some(problem, |line, message| {
                line.aria_label(message.clone()).child(message)
            });
        // The label and its description beside the row's control.
        let field_label = |label: &'static str, description: SharedString| {
            div()
                .flex()
                .flex_col()
                .gap(px(3.))
                .flex_1()
                .min_w(gpui::rems(9.))
                .child(
                    div()
                        .flex()
                        .gap_1p5()
                        .typography(TypeRole::ControlLabel.style(), theme)
                        .text_color(c.text_strong)
                        .child(label)
                        .child(
                            div()
                                .typography(TypeRole::Caption.style(), theme)
                                .text_color(c.muted)
                                .child("Required"),
                        ),
                )
                .child(
                    div()
                        .min_w_0()
                        .typography(TypeRole::Caption.style(), theme)
                        .text_color(c.muted)
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis_middle()
                        .child(description),
                )
        };
        let form_row = || {
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_3()
                .min_h(gpui::rems(3.5))
                .px_3()
                .py_2()
        };
        let location = self.parent.as_ref().map_or_else(
            || "Choose a parent folder".into(),
            |parent| SharedString::from(parent.display().to_string()),
        );
        let location_description: SharedString = match location_description {
            Some(error) => format!("{location}. {error}").into(),
            None => location.clone(),
        };
        let fields = div()
            .flex()
            .flex_col()
            .rounded(ui::layout::radius::MENU)
            .border(ui::layout::BORDER)
            .border_color(c.divider)
            .bg(c.panel)
            .child(
                form_row()
                    .child(field_label(
                        "Folder name",
                        "Creates a folder with this name.".into(),
                    ))
                    .child(
                        div()
                            .w(gpui::rems(12.25))
                            .flex_none()
                            .child(self.name.clone()),
                    ),
            )
            .child(
                form_row()
                    .id("new-archive-location")
                    .debug_selector(|| "create-location".into())
                    .role(Role::Group)
                    .aria_label("Location")
                    .aria_description(location_description)
                    .border_t(ui::layout::BORDER)
                    .border_color(c.line)
                    .child(field_label("Location", location))
                    .child(ui::icon_label_button(
                        Control {
                            id: "choose-location",
                            label: "Browse".into(),
                            description: Some(
                                "Choose the folder that will contain the new archive.",
                            ),
                            focus: &self.focus.browse,
                            availability: busy,
                        },
                        ButtonVariant::Secondary,
                        IconRole::FolderOpen,
                        theme,
                        m,
                        window,
                        act(cx, |view, _, cx| {
                            let parent = view.parent.clone();
                            view.request(
                                Busy::ChooseParent,
                                ArchiveRequest::ChooseParent(parent),
                                cx,
                            )
                        }),
                    )),
            );
        // The actual new folder, shown once resolved and never guessed
        // (STATE-020). It shares the reserved line with the first problem,
        // which takes its place.
        let destination = div()
            .id("new-archive-destination")
            .role(Role::Group)
            .aria_label("New archive folder")
            .typography(TypeRole::Caption.style(), theme)
            .text_color(c.muted)
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis_middle()
            .when_some(preview.clone(), |line, path| line.aria_description(path))
            .children(preview.map(|path| gpui::text!(id = "new-archive-path", path)));
        let slot = div()
            .flex()
            .flex_col()
            .min_w_0()
            .min_h(gpui::rems(1.25))
            .px_1()
            .child(error)
            .when(!showing_problem, |slot| slot.child(destination));
        div()
            .id("create-archive-form")
            .role(Role::Group)
            .aria_label("Create archive")
            .on_key_down(cx.listener(|view, event: &gpui::KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" && !event.keystroke.modifiers.modified() {
                    view.show_list(window, cx);
                }
            }))
            .flex()
            .flex_col()
            .gap_3()
            .child(div().flex().child(ui::icon_label_button(
                Control {
                    id: "create-back",
                    label: "Back".into(),
                    description: Some("Return to the archive list."),
                    focus: &self.focus.back,
                    availability: busy,
                },
                ButtonVariant::Ghost,
                IconRole::Back,
                theme,
                m,
                window,
                act(cx, |view, window, cx| view.show_list(window, cx)),
            )))
            .child(
                div()
                    .id("create-heading")
                    .role(Role::Heading)
                    .aria_level(2)
                    .aria_label("Create archive")
                    .typography(TypeRole::DialogTitle.style(), theme)
                    .text_color(c.text_strong)
                    .child("Create archive"),
            )
            .child(div().flex().flex_col().gap_1().child(fields).child(slot))
            .child(
                div()
                    .debug_selector(|| "create-submit".into())
                    .flex()
                    .justify_center()
                    .child(
                        ui::icon_label_button(
                            Control {
                                id: "submit-archive",
                                label: "Create".into(),
                                description: None,
                                focus: &self.focus.submit,
                                availability: create,
                            },
                            ButtonVariant::Primary,
                            IconRole::AddFolder,
                            theme,
                            m,
                            window,
                            act(cx, |view, window, cx| view.create(window, cx)),
                        )
                        .min_w(gpui::rems(6.)),
                    ),
            )
            .when(creating, |form| {
                form.aria_description("The new archive is being created.")
            })
            .into_any_element()
    }
}

pub(super) fn folder_name_problem(problem: NameProblem) -> &'static str {
    match problem {
        NameProblem::Empty => "Enter a folder name.",
        NameProblem::TooLong => "Use 255 characters or fewer.",
        NameProblem::ControlCharacter => "Remove control characters.",
        NameProblem::TrailingSpaceOrPeriod => "Cannot end with a space or period.",
        NameProblem::PathSeparator => "Cannot contain \\ or /.",
        NameProblem::InvalidCharacter => "Cannot contain < > : \" | ? or *.",
        NameProblem::ReservedDevice => "Windows reserves this name.",
        NameProblem::AppOwned => "Archeion reserves this name.",
    }
}
