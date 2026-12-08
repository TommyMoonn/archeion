//! Scoped readiness, the routine loading indicator, empty and failure
//! states, notices and long-running operations.

use std::time::Duration;

use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, ParentElement, Role, SharedString,
    StatefulInteractiveElement, Styled, Task, Window, div, px,
};
use ui::{
    Availability, ButtonVariant, CheckState, ControlSize, Expiry, IconRole, Operation, Progress,
    Readiness, Scoped, Scroll, Stage, Theme, Tone, TypeRole, Typography,
};

use super::{
    Gallery, action, block, caption, control, labelled, logged, mock, on, on_value, row, segment,
};

/// The archive a destination asks for: its readiness scope.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shelf {
    Fiction,
    Reference,
    Empty,
}

impl Shelf {
    fn books(self) -> Vec<mock::Book> {
        match self {
            Self::Fiction => mock::BOOKS[..8].to_vec(),
            Self::Reference => mock::BOOKS[8..].to_vec(),
            Self::Empty => Vec::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Latency {
    Fast,
    Slow,
    Stalled,
}

impl Latency {
    fn duration(self) -> Duration {
        match self {
            // Within the indicator's delay: no indicator flashes.
            Self::Fast => Duration::from_millis(100),
            Self::Slow => Duration::from_millis(1200),
            Self::Stalled => Duration::from_secs(5),
        }
    }
}

const TOTAL: u64 = 12;

#[derive(Default)]
struct Import {
    started: bool,
    done: u64,
    outcome: Option<(Tone, SharedString)>,
    fail: bool,
    task: Option<Task<()>>,
}

pub(super) struct State {
    shelf: Scoped<Shelf, Vec<mock::Book>, String>,
    choice: Shelf,
    latency: Latency,
    fail_next: bool,
    shelf_scroll: Scroll,
    no_match: Scroll,
    failure: Scroll,
    transient: Option<(Tone, Expiry)>,
    import: Import,
    checking: bool,
}

impl Default for State {
    fn default() -> Self {
        Self {
            shelf: Scoped::default(),
            choice: Shelf::Fiction,
            latency: Latency::Slow,
            fail_next: false,
            shelf_scroll: Scroll::default(),
            no_match: Scroll::default(),
            failure: Scroll::default(),
            transient: None,
            import: Import::default(),
            checking: true,
        }
    }
}

impl Gallery {
    fn load_shelf(&mut self, cx: &mut Context<Self>) {
        let state = &mut self.states;
        let scope = state.choice;
        let delay = state.latency.duration();
        let fail = state.fail_next;
        let executor = cx.background_executor().clone();
        state.shelf.load(
            scope,
            async move {
                executor.timer(delay).await;
                if fail {
                    Err(format!(
                        "The {scope:?} archive index could not be read. Check that its folder is available, then try again."
                    ))
                } else {
                    Ok(scope.books())
                }
            },
            |gallery: &mut Gallery| &mut gallery.states.shelf,
            cx,
        );
        self.log(format!("Requested {scope:?} ({:?})", self.states.latency));
    }

    pub(super) fn loading(
        &mut self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let m = self.modality.clone();
        let c = &theme.colors;
        let state = &self.states;
        let [
            fiction,
            reference,
            empty,
            fast,
            slow,
            stalled,
            fail,
            load,
            cancel,
            retry,
            rescan,
            owner,
        ] = self.focus.many(
            [
                "shelf-fiction",
                "shelf-reference",
                "shelf-empty",
                "latency-fast",
                "latency-slow",
                "latency-stalled",
                "shelf-fail",
                "shelf-load",
                "shelf-cancel",
                "shelf-retry",
                "shelf-rescan",
                "shelf-owner",
            ],
            cx,
        );
        let scope = ui::segmented(
            "shelf-scope",
            "Archive",
            vec![
                segment("shelf-fiction", Shelf::Fiction, "Fiction", &fiction),
                segment("shelf-reference", Shelf::Reference, "Reference", &reference),
                segment("shelf-empty", Shelf::Empty, "Empty archive", &empty),
            ],
            state.choice,
            ControlSize::Compact,
            theme,
            &m,
            window,
            on_value(cx, |gallery, value, _, cx| {
                gallery.states.choice = value;
                gallery.load_shelf(cx);
            }),
        );
        let latency = ui::segmented(
            "shelf-latency",
            "Response time",
            vec![
                segment("latency-fast", Latency::Fast, "100 ms", &fast),
                segment("latency-slow", Latency::Slow, "1.2 s", &slow),
                segment("latency-stalled", Latency::Stalled, "5 s", &stalled),
            ],
            state.latency,
            ControlSize::Compact,
            theme,
            &m,
            window,
            on_value(cx, |gallery, value, _, _| gallery.states.latency = value),
        );
        let fail_toggle = ui::checkbox(
            control(
                "shelf-fail",
                "Next request fails",
                &fail,
                Availability::Available,
            ),
            if state.fail_next {
                CheckState::Checked
            } else {
                CheckState::Unchecked
            },
            theme,
            &m,
            window,
            on(cx, |gallery, _, _| {
                gallery.states.fail_next = !gallery.states.fail_next
            }),
        );
        let readiness = state.shelf.readiness();
        let pending = matches!(readiness, Readiness::Pending);
        let requesting =
            pending || matches!(&readiness, Readiness::Ready(current) if current.refreshing);
        let load_button = ui::button(
            control(
                "shelf-load",
                if matches!(readiness, Readiness::Ready(_)) {
                    "Refresh"
                } else {
                    "Load"
                },
                &load,
                Availability::Available,
            ),
            ButtonVariant::Primary,
            theme,
            &m,
            window,
            on(cx, |gallery, _, cx| gallery.load_shelf(cx)),
        );
        let cancel_button = ui::button(
            control(
                "shelf-cancel",
                "Cancel request",
                &cancel,
                if requesting {
                    Availability::Available
                } else {
                    Availability::Unavailable("No request is pending.")
                },
            ),
            ButtonVariant::Secondary,
            theme,
            &m,
            window,
            on(cx, |gallery, _, _| {
                gallery.states.shelf.cancel();
                gallery.log("Cancelled the request");
            }),
        );
        let retry_button = |window: &Window| {
            ui::button(
                control("shelf-retry", "Try again", &retry, Availability::Available),
                ButtonVariant::Secondary,
                theme,
                &m,
                window,
                on(cx, |gallery, _, cx| gallery.load_shelf(cx)),
            )
            .into_any_element()
        };
        let described = match &readiness {
            Readiness::Idle => {
                "Idle: nothing requested; dependent values are withheld.".to_string()
            }
            Readiness::Pending => {
                "Pending: no accepted value for this scope; the indicator appears after 180 ms."
                    .to_string()
            }
            Readiness::Ready(current) => format!(
                "Ready: {:?}, {} books{}{}",
                current.scope,
                current.value.len(),
                if current.refreshing {
                    ", refresh pending (content stays)"
                } else {
                    ""
                },
                if current.refresh_failed.is_some() {
                    ", last refresh failed"
                } else {
                    ""
                },
            ),
            Readiness::Failed(_) => "Failed: no accepted value for this scope.".to_string(),
        };
        let retained = state.shelf.retained().map(|(scope, books)| {
            format!(
                "Retained from {scope:?}: {} books, shown only under its own name.",
                books.len()
            )
        });
        let content: AnyElement = match readiness {
            Readiness::Idle | Readiness::Pending => div().into_any_element(),
            Readiness::Ready(current) if current.value.is_empty() => ui::empty_state(
                "shelf-empty-state",
                "This archive has no books",
                Some("Add EPUB files to the archive folder, then rescan.".into()),
                Some(IconRole::Library),
                vec![
                    ui::button(
                        control(
                            "shelf-rescan",
                            "Rescan archive",
                            &rescan,
                            Availability::Available,
                        ),
                        ButtonVariant::Secondary,
                        theme,
                        &m,
                        window,
                        on(cx, |gallery, _, cx| gallery.load_shelf(cx)),
                    )
                    .into_any_element(),
                ],
                &state.shelf_scroll,
                theme,
                &m,
            )
            .into_any_element(),
            Readiness::Ready(current) => div()
                .flex()
                .flex_col()
                .gap_2()
                .p_3()
                .children(current.refresh_failed.map(|error| {
                    ui::notice(
                        "shelf-refresh-failed",
                        Tone::Error,
                        "Could not refresh the archive",
                        Some(error.clone().into()),
                        vec![retry_button(window)],
                        None,
                        theme,
                    )
                }))
                .children(current.value.iter().map(|book| {
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(ui::icon(IconRole::Book, theme))
                        .child(book.title)
                        .child(
                            div()
                                .typography(TypeRole::Meta.style(), theme)
                                .text_color(c.muted)
                                .child(book.author),
                        )
                }))
                .into_any_element(),
            Readiness::Failed(error) => ui::failure_state(
                "shelf-failure",
                "Could not open the archive",
                Some(error.clone().into()),
                vec![retry_button(window)],
                &state.shelf_scroll,
                theme,
                &m,
            )
            .into_any_element(),
        };
        let owner_region = ui::loading(
            div()
                .id("shelf")
                .role(Role::Group)
                .aria_label("Archive shelf")
                .w(px(560.))
                .h(px(340.))
                .rounded(ui::layout::radius::CONTROL)
                .border_1()
                .border_color(c.divider)
                .child(content),
            &owner,
            pending,
            "Archive shelf",
            theme,
            &m,
        );
        div()
            .flex()
            .flex_col()
            .gap(px(28.))
            .child(
                block(
                    "loading-scoped",
                    "Scoped readiness with the routine indicator",
                    "Choosing an archive requests it; only the latest request may publish. At 100 ms nothing flashes. At 1.2 s or 5 s the one indicator appears after 180 ms, centered in its owner, turning only while animations are on. Refreshing keeps the books shown; a failed refresh keeps them with an error beside them. Switch archives mid-request: the earlier result never lands. The Empty archive shows the empty state; a failure without content shows the failure state.",
                    theme,
                )
                .child(
                    row(theme)
                        .items_end()
                        .gap_4()
                        .child(labelled("Archive", scope, theme))
                        .child(labelled("Response time", latency, theme)),
                )
                .child(row(theme).child(load_button).child(cancel_button).child(fail_toggle))
                .child(caption(described, theme))
                .children(retained.map(|text| caption(text, theme)))
                .child(owner_region),
            )
            .into_any_element()
    }

    fn start_import(&mut self, cx: &mut Context<Self>) {
        let import = &mut self.states.import;
        import.started = true;
        import.done = 0;
        import.outcome = None;
        import.task = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(450)).await;
                let running = this.update(cx, |gallery, cx| {
                    let import = &mut gallery.states.import;
                    import.done += 1;
                    if import.fail && import.done == 7 {
                        import.outcome = Some((
                            Tone::Error,
                            "Could not read walden.epub, so the import stopped. 7 of 12 books were imported and stay in the archive.".into(),
                        ));
                    } else if import.done == TOTAL {
                        import.outcome = Some((Tone::Success, "Imported 12 books.".into()));
                    }
                    let running = import.outcome.is_none();
                    if !running {
                        gallery.log("Import settled");
                    }
                    cx.notify();
                    running
                });
                if !matches!(running, Ok(true)) {
                    break;
                }
            }
        }));
        self.log("Import started");
    }

    pub(super) fn feedback(
        &mut self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let m = self.modality.clone();
        let [
            retry,
            undo,
            review,
            show,
            show_error,
            dismiss,
            start,
            cancel,
            again,
            fail,
            check,
            clear,
            fix,
        ] = self.focus.many(
            [
                "notice-retry",
                "notice-undo",
                "notice-review",
                "transient-show",
                "transient-error",
                "transient-dismiss",
                "import-start",
                "import-cancel",
                "import-again",
                "import-fail",
                "check-toggle",
                "no-match-clear",
                "failure-fix",
            ],
            cx,
        );
        let notices = div()
            .w_full()
            .max_w(px(720.))
            .flex()
            .flex_col()
            .gap_3()
            .child(ui::notice(
                "notice-info",
                Tone::Info,
                "Theme changes apply to every window.",
                Some("Open windows update at once; nothing is restarted.".into()),
                Vec::new(),
                None,
                theme,
            ))
            .child(ui::notice(
                "notice-success",
                Tone::Success,
                "Imported 12 books.",
                None,
                vec![action(
                    "notice-undo",
                    "Undo",
                    &undo,
                    ButtonVariant::Secondary,
                    Availability::Available,
                    theme,
                    &m,
                    window,
                    logged(cx, "Notice: Undo"),
                )],
                None,
                theme,
            ))
            .child(ui::notice(
                "notice-warning",
                Tone::Warning,
                "Imported 9 of 12 books.",
                Some(
                    "3 files are not valid EPUB files. They were left in the folder unchanged."
                        .into(),
                ),
                vec![action(
                    "notice-review",
                    "Review files",
                    &review,
                    ButtonVariant::Secondary,
                    Availability::Available,
                    theme,
                    &m,
                    window,
                    logged(cx, "Notice: Review files"),
                )],
                None,
                theme,
            ))
            .child(ui::notice(
                "notice-error",
                Tone::Error,
                "Could not save reading progress.",
                Some(
                    "The archive folder is read-only. Check its permissions, then try again."
                        .into(),
                ),
                vec![action(
                    "notice-retry",
                    "Try again",
                    &retry,
                    ButtonVariant::Secondary,
                    Availability::Available,
                    theme,
                    &m,
                    window,
                    logged(cx, "Notice: Try again"),
                )],
                None,
                theme,
            ));

        let transient = self.states.transient.as_ref().map(|(tone, expiry)| {
            let (title, detail) = match tone {
                Tone::Error => (
                    "Could not copy the folder path.",
                    "Errors stay until dismissed, even with an expiry.",
                ),
                _ => (
                    "Copied the folder path.",
                    "Dismisses after 5 seconds; hover or focus pauses it.",
                ),
            };
            ui::notice(
                "transient-notice",
                *tone,
                title,
                Some(detail.into()),
                vec![action(
                    "transient-dismiss",
                    "Dismiss",
                    &dismiss,
                    ButtonVariant::Secondary,
                    Availability::Available,
                    theme,
                    &m,
                    window,
                    on(cx, |gallery, _, _| gallery.states.transient = None),
                )],
                Some(expiry),
                theme,
            )
        });
        let transient_controls = row(theme)
            .child(action(
                "transient-show",
                "Show a transient notice",
                &show,
                ButtonVariant::Secondary,
                Availability::Available,
                theme,
                &m,
                window,
                on(cx, |gallery, _, cx| {
                    let dismiss = on(cx, |gallery, _, _| {
                        gallery.states.transient = None;
                        gallery.log("Transient notice expired");
                    });
                    let expiry = Expiry::new(Duration::from_secs(5), dismiss, cx);
                    gallery.states.transient = Some((Tone::Success, expiry));
                }),
            ))
            .child(action(
                "transient-error",
                "Show a transient error",
                &show_error,
                ButtonVariant::Secondary,
                Availability::Available,
                theme,
                &m,
                window,
                on(cx, |gallery, _, cx| {
                    let dismiss = on(cx, |gallery, _, _| gallery.states.transient = None);
                    let expiry = Expiry::new(Duration::from_secs(5), dismiss, cx);
                    gallery.states.transient = Some((Tone::Error, expiry));
                }),
            ));

        let import = &self.states.import;
        let import_actions = if import.outcome.is_none() {
            vec![action(
                "import-cancel",
                "Cancel import",
                &cancel,
                ButtonVariant::Secondary,
                Availability::Available,
                theme,
                &m,
                window,
                on(cx, |gallery, _, _| {
                    let import = &mut gallery.states.import;
                    import.task = None;
                    import.outcome = Some((
                        Tone::Warning,
                        format!(
                            "Import cancelled. {} of {TOTAL} books were imported and stay in the archive.",
                            import.done
                        )
                        .into(),
                    ));
                    gallery.log("Import cancelled");
                }),
            )]
        } else {
            vec![action(
                "import-again",
                "Import again",
                &again,
                ButtonVariant::Secondary,
                Availability::Available,
                theme,
                &m,
                window,
                on(cx, |gallery, _, cx| gallery.start_import(cx)),
            )]
        };
        let operation = import.started.then(|| {
            let book = mock::BOOKS[(import.done as usize).min(mock::BOOKS.len() - 1)];
            ui::operation(
                Operation {
                    id: "import-operation",
                    name: "Importing archive".into(),
                    progress: Progress::Measured {
                        done: import.done,
                        total: TOTAL,
                        text: format!("{} of {TOTAL} books", import.done).into(),
                    },
                    stage: match &import.outcome {
                        None => Stage::Running(format!("Copying {}", book.title).into()),
                        Some((tone, text)) => Stage::Settled(*tone, text.clone()),
                    },
                },
                import_actions,
                theme,
            )
            .into_any_element()
        });
        let import_start = (!import.started).then(|| {
            row(theme).children(vec![ui::button(
                control(
                    "import-start",
                    "Start import",
                    &start,
                    Availability::Available,
                ),
                ButtonVariant::Primary,
                theme,
                &m,
                window,
                on(cx, |gallery, _, cx| gallery.start_import(cx)),
            )])
        });
        let fail_toggle = ui::checkbox(
            control(
                "import-fail",
                "Fail on the seventh book",
                &fail,
                Availability::Available,
            ),
            if import.fail {
                CheckState::Checked
            } else {
                CheckState::Unchecked
            },
            theme,
            &m,
            window,
            on(cx, |gallery, _, _| {
                gallery.states.import.fail = !gallery.states.import.fail
            }),
        );
        let checking = self.states.checking;
        let health = ui::operation(
            Operation {
                id: "health-operation",
                name: "Checking archive health".into(),
                progress: Progress::Unknown,
                stage: if checking {
                    Stage::Running("Reading 1,204 files".into())
                } else {
                    Stage::Settled(Tone::Success, "No problems found in 1,204 files.".into())
                },
            },
            vec![action(
                "check-toggle",
                if checking {
                    "Finish check"
                } else {
                    "Run check again"
                },
                &check,
                ButtonVariant::Secondary,
                Availability::Available,
                theme,
                &m,
                window,
                on(cx, |gallery, _, _| {
                    gallery.states.checking = !gallery.states.checking
                }),
            )],
            theme,
        );
        let no_match = ui::empty_state(
            "no-match",
            "No books match “leviathan”",
            Some("Check the spelling, or clear the search to see every book.".into()),
            None,
            vec![action(
                "no-match-clear",
                "Clear search",
                &clear,
                ButtonVariant::Secondary,
                Availability::Available,
                theme,
                &m,
                window,
                logged(cx, "Cleared search"),
            )],
            &self.states.no_match,
            theme,
            &m,
        );
        let failure = ui::failure_state(
            "failure-example",
            "Could not open Fiction",
            Some("The folder D:\\Books\\Fiction is not available. Reconnect the drive, then try again.".into()),
            vec![action("failure-fix", "Try again", &fix, ButtonVariant::Secondary, Availability::Available, theme, &m, window, logged(cx, "Failure: Try again"))],
            &self.states.failure,
            theme,
            &m,
        );
        let framed = |element: gpui::Stateful<gpui::Div>| {
            div()
                .w(px(520.))
                .h(px(300.))
                .rounded(ui::layout::radius::CONTROL)
                .border_1()
                .border_color(theme.colors.divider)
                .child(element)
        };
        div()
            .flex()
            .flex_col()
            .gap(px(28.))
            .child(
                block(
                    "feedback-notices",
                    "Inline notices",
                    "Each tone pairs its color with a glyph and wording. Errors are announced assertively, other tones politely. Narrow the window to see actions wrap.",
                    theme,
                )
                .child(notices),
            )
            .child(
                block(
                    "feedback-transient",
                    "Self-dismissing notices",
                    "A transient notice pauses while the pointer is over it or focus is inside it, and resumes with the time left. An error never expires.",
                    theme,
                )
                .child(transient_controls)
                .child(
                    div()
                        .w_full()
                        .max_w(px(720.))
                        .min_h(px(88.))
                        .children(transient),
                ),
            )
            .child(
                block(
                    "feedback-operation",
                    "Long-running operations",
                    "One region from first stage to outcome; its value line, stage line and action row are reserved, so its height never changes. Cancelling or failing keeps the progress that was made.",
                    theme,
                )
                .children(import_start)
                .child(div().w_full().max_w(px(560.)).children(operation))
                .child(fail_toggle)
                .child(div().w_full().max_w(px(560.)).pt_4().child(health))
                .child(caption(
                    "Unknown progress sweeps while running and animations are on, and stands still otherwise.",
                    theme,
                )),
            )
            .child(
                block(
                    "feedback-states",
                    "Empty and failure states",
                    "Shown in the region whose indicator they replace, centered, scrolling when the region is too small. A search without matches uses text only; a destination may add a glyph.",
                    theme,
                )
                .child(
                    row(theme)
                        .items_start()
                        .gap_6()
                        .child(framed(no_match))
                        .child(framed(failure)),
                ),
            )
            .into_any_element()
    }
}
