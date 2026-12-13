//! Library action targets are identities in the accepted result, never virtual row offsets.
use super::*;
use ui::{Menu, MenuItem};

const MULTIPLE: &str = "Single-book actions are unavailable while multiple books are selected.";

#[derive(Clone, Copy)]
pub(super) enum ReadingAction {
    Favorite(bool),
    Complete(bool),
    Reset,
}

impl ReadingAction {
    fn allowed(self, book: &IndexedBook) -> bool {
        book.facts.reading_ready
            && match self {
                Self::Favorite(value) => book.facts.favorite != value,
                Self::Complete(value) => {
                    book.presence == Presence::Available
                        && book.facts.manually_marked_read != value
                        && (!value
                            || book.facts.status
                                != domain::reading_records::ReadingStatus::Completed)
                }
                Self::Reset => book.facts.can_clear_progress,
            }
    }

    fn save(
        self,
        records: &ReadingRecords,
        id: &BookId,
    ) -> io::Result<Option<domain::durable_commit::Commit>> {
        match self {
            Self::Favorite(value) => records.set_favorite_if_changed(id.as_str(), value),
            Self::Complete(value) => records.set_manual_completion(id.as_str(), value).map(Some),
            Self::Reset => records.clear_progress(id.as_str()).map(Some),
        }
    }
}

impl LibraryView {
    pub(super) fn request_rescan(&mut self, cx: &mut Context<Self>) {
        if !self.confirming_rescan
            && self.freshness != Freshness::Refreshing
            && matches!(
                self.presented.as_ref().map(|p| &p.library),
                Some(Library::Ready(_))
            )
        {
            self.confirming_rescan = true;
            cx.notify();
        }
    }

    pub(super) fn workspace_menu(
        &self,
        target: gpui::Stateful<gpui::Div>,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        if self.ready_selection_books().is_none() || self.selected.busy() {
            return target;
        }
        let view = cx.weak_entity();
        let select = view.clone();
        let menu = Menu {
            label: "Library actions".into(),
            groups: vec![vec![
                MenuItem::new("selection-all", "Select all", move |window, cx| {
                    let _ = select.update(cx, |view, cx| view.select_current(false, window, cx));
                })
                .icon(IconRole::Selected),
                MenuItem::new("rescan-library", "Rescan archive", move |_, cx| {
                    let _ = view.update(cx, |view, cx| view.request_rescan(cx));
                })
                .icon(IconRole::Refresh)
                .availability(if self.freshness == Freshness::Refreshing {
                    Availability::Unavailable(SCAN_BUSY)
                } else {
                    Availability::Available
                }),
            ]],
        };
        ui::context_menu(
            target.track_focus(&self.focus.workspace_menu),
            &self.focus.workspace_menu,
            menu,
            theme,
            &self.modality,
            window,
            cx,
        )
    }

    pub(super) fn book_menu(
        &self,
        target: gpui::Stateful<gpui::Div>,
        book: &IndexedBook,
        grid: bool,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let item = &self.items[&book.id];
        let shown = self.shown_books();
        let Some(books) = shown
            .as_ref()
            .filter(|books| books.positions.contains_key(&book.id))
        else {
            return target;
        };
        let ready = self
            .ready_selection_books()
            .is_some_and(|current| Arc::ptr_eq(current, books));
        let availability = if !ready || self.selected.busy() {
            Availability::Unavailable("Saving selection changes.")
        } else if self.selected.len() > 1 {
            Availability::Blocked(MULTIPLE)
        } else {
            Availability::Available
        };
        let menu = |cx: &mut Context<Self>| {
            let origin = item.focus.clone();
            let mut actions = Vec::new();
            if !self.selected.mode {
                actions.push(
                    MenuItem::new(
                        "book-details",
                        "Book details",
                        Self::details_action(book.id.clone(), cx),
                    )
                    .icon(IconRole::Info),
                );
            }
            if !self.selected.mode {
                let state = book.facts;
                let availability = self.reading_availability(book);
                actions.push(
                    MenuItem::new(
                        "favorite-book",
                        if state.favorite {
                            "Remove favorite"
                        } else {
                            "Add favorite"
                        },
                        self.reading_action(
                            book.id.clone(),
                            ReadingAction::Favorite(!state.favorite),
                            cx,
                        ),
                    )
                    .icon(IconRole::Favorite)
                    .availability(availability),
                );
                if let Some(action) = Self::completion_action(book) {
                    actions.push(
                        MenuItem::new(
                            "manual-completion",
                            if state.manually_marked_read {
                                "Undo mark as read"
                            } else {
                                "Mark as read"
                            },
                            self.reading_action(book.id.clone(), action, cx),
                        )
                        .icon(IconRole::Check)
                        .availability(availability),
                    );
                }
                if state.can_clear_progress {
                    actions.push(
                        MenuItem::new(
                            "clear-progress",
                            "Clear reading progress",
                            self.reading_action(book.id.clone(), ReadingAction::Reset, cx),
                        )
                        .icon(IconRole::Reset)
                        .availability(availability),
                    );
                }
            }
            let toggle = Self::book_action(book.id.clone(), cx);
            let scope = Arc::downgrade(books);
            let view = cx.weak_entity();
            let selected = self.selected.contains(&book.id);
            actions.push(
                MenuItem::new(
                    "toggle-selection",
                    if selected {
                        "Deselect book"
                    } else {
                        "Select book"
                    },
                    move |window, cx| {
                        if view.upgrade().is_some_and(|view| {
                            view.read(cx)
                                .ready_selection_books()
                                .is_some_and(|current| {
                                    std::ptr::eq(Arc::as_ptr(current), scope.as_ptr())
                                })
                        }) {
                            window.focus(&origin, cx);
                            toggle(
                                gpui::Modifiers {
                                    control: true,
                                    ..Default::default()
                                },
                                window,
                                cx,
                            );
                        }
                    },
                )
                .icon(IconRole::Selected),
            );
            Menu {
                label: format!("Actions for {}", book.title).into(),
                groups: vec![actions],
            }
        };
        let target = if availability == Availability::Available {
            ui::context_menu(
                target,
                &item.focus,
                menu(cx),
                theme,
                &self.modality,
                window,
                cx,
            )
        } else if availability == Availability::Blocked(MULTIPLE) {
            let warn = cx.listener(|view, _: &gpui::MouseDownEvent, _, cx| {
                cx.stop_propagation();
                view.explain_selection(cx);
            });
            let focus = item.focus.clone();
            target
                .on_mouse_down(gpui::MouseButton::Right, warn)
                .on_key_down(
                    cx.listener(move |view, event: &gpui::KeyDownEvent, window, cx| {
                        if focus.is_focused(window) && ui::invokes_context_menu(&event.keystroke) {
                            cx.stop_propagation();
                            view.explain_selection(cx);
                        }
                    }),
                )
        } else {
            target
        };
        // Rows share the trailing action slot with the selection mark.
        // On covers, the two controls occupy opposite corners.
        if !grid && self.selected.mode {
            return target;
        }
        let trigger = ui::menu_button(
            Control {
                id: "book-actions",
                label: format!("Actions for {}", book.title).into(),
                description: None,
                focus: &item.menu,
                availability,
            },
            ui::MenuTrigger::Overlay,
            menu(cx),
            theme,
            &self.modality,
            window,
            cx,
        );
        let target = target.group("book-card");
        let target = if self.selected.mode {
            target
        } else {
            target.child(
                div()
                    .absolute()
                    .when(grid, |d| d.top_2().left_2())
                    .when(!grid, |d| {
                        d.right(rems(46. / 16.))
                            .top_0()
                            .bottom_0()
                            .flex()
                            .items_center()
                    })
                    .when(
                        grid && !book.facts.favorite
                            && !self.modality.indicates(&item.favorite, window),
                        |d| {
                            d.opacity(0.)
                                .hover(|style| style.opacity(1.))
                                .group_hover("book-card", |style| style.opacity(1.))
                        },
                    )
                    .child(self.favorite_button(
                        if grid {
                            ui::FavoritePlacement::Cover
                        } else {
                            ui::FavoritePlacement::Row
                        },
                        book,
                        &item.favorite,
                        theme,
                        window,
                        cx,
                    )),
            )
        };
        target.child(
            div()
                .when(grid && !item.menu.contains_focused(window, cx), |d| {
                    d.opacity(0.)
                        .group_hover("book-card", |style| style.opacity(1.))
                })
                .absolute()
                .when(grid, |d| d.top_2().right_2())
                .when(!grid, |d| {
                    d.right(rems(10. / 16.))
                        .top_0()
                        .bottom_0()
                        .flex()
                        .items_center()
                })
                .child(trigger),
        )
    }

    fn explain_selection(&mut self, cx: &mut Context<Self>) {
        if !self.selected.busy() && self.selected.failed.is_empty() {
            self.selected.feedback = Some(MULTIPLE.into());
            cx.notify();
        }
    }

    fn favorites_availability(&self, value: bool) -> Availability {
        if self.favorite_write {
            Availability::Unavailable("Saving reading changes.")
        } else if self.selected.len() == 0 {
            Availability::Unavailable("Select books first.")
        } else if self.ready_selection_books().is_none() && !self.folder_overview()
            || self.freshness == Freshness::Refreshing
            || self.confirming_rescan
            || !matches!(
                self.presented.as_ref().map(|p| &p.library),
                Some(Library::Ready(_))
            )
        {
            Availability::Unavailable("Wait for the current library.")
        } else if self
            .presented
            .as_ref()
            .and_then(|presented| presented.index.books.get())
            .is_some_and(|index| self.selected.favorite_eligible(index, value))
        {
            Availability::Available
        } else {
            Availability::Unavailable("No selected books eligible for this action.")
        }
    }

    pub(super) fn bulk_controls(
        &self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let add_availability = self.favorites_availability(true);
        let remove_availability = self.favorites_availability(false);
        let action = |intent| {
            let view = cx.weak_entity();
            move |window: &mut Window, cx: &mut App| {
                let _ = view.update(cx, |view, cx| view.save_favorites(intent, window, cx));
            }
        };
        let side = ui::ControlSize::Compact.height();
        let add = ui::icon_button(
            Control {
                id: "add-favorites",
                label: "Add selected books to favorites".into(),
                description: None,
                focus: &self.focus.selection_add,
                availability: add_availability,
            },
            IconRole::Favorite,
            theme,
            &self.modality,
            window,
            action(ReadingAction::Favorite(true)),
        )
        .size(side)
        .min_h(side)
        .debug_selector(|| "add-favorites".into());
        let more = ui::menu_button(
            Control {
                id: "selection-more",
                label: "More bulk actions".into(),
                description: None,
                focus: &self.focus.selection_more,
                availability: if add_availability == Availability::Available {
                    add_availability
                } else {
                    remove_availability
                },
            },
            IconRole::More,
            Menu {
                label: "Selection actions".into(),
                groups: vec![vec![
                    MenuItem::new(
                        "remove-favorites",
                        "Remove favorites",
                        action(ReadingAction::Favorite(false)),
                    )
                    .icon(IconRole::Favorite)
                    .availability(remove_availability),
                ]],
            },
            theme,
            &self.modality,
            window,
            cx,
        )
        .size(side)
        .min_h(side)
        .debug_selector(|| "selection-more".into());
        div()
            .flex()
            .items_center()
            .gap(rems(2. / 16.))
            .child(add)
            .child(more)
    }

    pub(super) fn completion_action(book: &IndexedBook) -> Option<ReadingAction> {
        let action = ReadingAction::Complete(!book.facts.manually_marked_read);
        action.allowed(book).then_some(action)
    }

    pub(super) fn reading_availability(&self, book: &IndexedBook) -> Availability {
        self.reading_control_availability(book, false)
    }

    pub(super) fn details_reading_availability(&self, book: &IndexedBook) -> Availability {
        self.reading_control_availability(book, true)
    }

    fn reading_control_availability(&self, book: &IndexedBook, details: bool) -> Availability {
        // Keep the details actions visually stable across a serialized record
        // write and the subsequent query publication. Neither wait admits input.
        let pending = |reason| {
            if details {
                Availability::Pending(reason)
            } else {
                Availability::Unavailable(reason)
            }
        };
        let single_details = details
            && self.presentation.details_pinned
            && self.selected.len() == 1
            && self.selected.contains(&book.id);
        if (self.selected.mode && !single_details)
            || self.confirming_rescan
            || self.freshness == Freshness::Refreshing
        {
            Availability::Unavailable("Wait for the current library.")
        } else if !book.facts.reading_ready {
            Availability::Unavailable("Reading information could not be loaded.")
        } else if self.reset_target.is_some() {
            Availability::Unavailable("Saving reading changes.")
        } else if self.favorite_write {
            pending("Saving reading changes.")
        } else if !self.folder_overview()
            && self.destination != Collection::Series
            && self.ready_selection_books().is_none()
        {
            if matches!(self.current_result().readiness(), Readiness::Pending) {
                pending("Wait for the current library.")
            } else {
                Availability::Unavailable("Wait for the current library.")
            }
        } else {
            Availability::Available
        }
    }

    pub(super) fn favorite_button(
        &self,
        placement: ui::FavoritePlacement,
        book: &IndexedBook,
        focus: &FocusHandle,
        theme: &Theme,
        window: &Window,
        cx: &Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let id = if placement == ui::FavoritePlacement::Details {
            "details-favorite"
        } else {
            "favorite-book"
        };
        ui::favorite_toggle(
            Control {
                id,
                label: format!("Favorite {}", book.title).into(),
                description: None,
                focus,
                availability: self.reading_control_availability(
                    book,
                    placement == ui::FavoritePlacement::Details,
                ),
            },
            book.facts.favorite,
            placement,
            theme,
            &self.modality,
            window,
            self.reading_action_for(
                book.id.clone(),
                ReadingAction::Favorite(!book.facts.favorite),
                placement == ui::FavoritePlacement::Details,
                cx,
            ),
        )
        .debug_selector(move || id.into())
    }

    pub(super) fn reading_action(
        &self,
        id: BookId,
        action: ReadingAction,
        cx: &Context<Self>,
    ) -> impl Fn(&mut Window, &mut App) + 'static + use<> {
        self.reading_action_for(id, action, false, cx)
    }

    pub(super) fn reading_action_for(
        &self,
        id: BookId,
        action: ReadingAction,
        details: bool,
        cx: &Context<Self>,
    ) -> impl Fn(&mut Window, &mut App) + 'static + use<> {
        let view = cx.weak_entity();
        // A menu or delayed input may outlive its archive or reading projection.
        let index = self.presented.as_ref().map(|p| Arc::downgrade(&p.index));
        move |window: &mut Window, cx: &mut App| {
            let _ = view.update(cx, |view, cx| {
                if !view.presented.as_ref().is_some_and(|p| {
                    index
                        .as_ref()
                        .is_some_and(|old| std::ptr::eq(Arc::as_ptr(&p.index), old.as_ptr()))
                }) {
                    return;
                }
                let Some(book) = view
                    .presented
                    .as_ref()
                    .and_then(|p| p.index.books.get())
                    .and_then(|books| books.books().iter().find(|book| book.id == id))
                else {
                    return;
                };
                if view.reading_control_availability(book, details) != Availability::Available
                    || !action.allowed(book)
                {
                    return;
                }
                if matches!(action, ReadingAction::Reset) {
                    view.reset_target = Some(id.clone());
                    cx.notify();
                } else {
                    view.save_reading(action, HashSet::from([id.clone()]), false, window, cx);
                }
            });
        }
    }

    pub(super) fn reset_dialog(
        &self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let title = self
            .reset_target
            .as_ref()
            .and_then(|id| {
                self.presented
                    .as_ref()?
                    .index
                    .books
                    .get()?
                    .books()
                    .iter()
                    .find(|book| &book.id == id)
            })
            .map(|book| book.title.as_str())
            .unwrap_or("this book");
        let respond = |confirm: bool| {
            let view = cx.weak_entity();
            move |window: &mut Window, cx: &mut App| {
                let _ = view.update(cx, |view, cx| {
                    let Some(id) = view.reset_target.take() else {
                        return;
                    };
                    if confirm
                        && view
                            .presented
                            .as_ref()
                            .and_then(|p| p.index.books.get())
                            .and_then(|books| books.books().iter().find(|book| book.id == id))
                            .is_some_and(|book| {
                                view.details_reading_availability(book) == Availability::Available
                                    && ReadingAction::Reset.allowed(book)
                            })
                    {
                        view.save_reading(
                            ReadingAction::Reset,
                            HashSet::from([id]),
                            false,
                            window,
                            cx,
                        );
                    }
                    cx.notify();
                });
            }
        };
        let button = |id: &'static str, label: &'static str, focus, variant, confirm| {
            ui::button(
                Control {
                    id,
                    label: label.into(),
                    description: None,
                    focus,
                    availability: Availability::Available,
                },
                variant,
                theme,
                &self.modality,
                window,
                respond(confirm),
            )
            .debug_selector(move || id.into())
            .into_any_element()
        };
        ui::dialog(ui::Dialog {
            id: "clear-progress-dialog", title: "Clear reading progress?".into(),
            description: Some(format!("This clears the saved reading position and manual read mark for “{title}”. The EPUB, annotations, favorites and last-opened date are kept.").into()),
            focus: &self.focus.dialog, initial: &self.focus.cancel, fallback: &self.focus.owner,
            dismiss: ui::Dismiss::Cancel(Rc::new(respond(false))),
        }, div(), vec![button("cancel-clear-progress", "Cancel", &self.focus.cancel, ButtonVariant::Secondary, false), button("confirm-clear-progress", "Clear progress", &self.focus.confirm, ButtonVariant::Primary, true)], theme, &self.modality, window, cx)
    }

    fn save_favorites(
        &mut self,
        intent: ReadingAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let ReadingAction::Favorite(value) = intent
            && self.favorites_availability(value) == Availability::Available
        {
            self.save_reading(intent, self.selected.ids.clone(), true, window, cx);
        }
    }

    fn save_reading(
        &mut self,
        intent: ReadingAction,
        ids: HashSet<BookId>,
        bulk: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.favorite_write {
            return;
        }
        let Some(presented) = &self.presented else {
            return;
        };
        let index = presented.index.clone();
        let archive = presented.archive.clone();
        let root = archive.root.clone();
        self.favorite_write = true;
        self.reading_failure = None;
        if bulk {
            self.selected.saving = true;
            self.selected.feedback = Some("Updating favorites…".into());
        }
        cx.notify();
        let requested = ids.clone();
        let previous = index.clone();
        cx.spawn_in(window, async move |view, cx| {
            let (saved, failed, satisfied, skipped, updated, series) = cx
                .background_spawn(async move {
                    let records = ReadingRecords::open(&root);
                    let mut saved = HashSet::new();
                    let mut failed = HashSet::new();
                    let mut satisfied = HashSet::new();
                    let mut skipped = 0;
                    // Stable catalog identity is independent of the filtered query.
                    let valid: HashSet<_> = index
                        .books
                        .get()
                        .into_iter()
                        .flat_map(|books| books.books().iter().map(|book| &book.id))
                        .filter(|id| ids.contains(*id))
                        .cloned()
                        .collect();
                    for id in ids {
                        if index.retired.load(Ordering::Acquire) || !valid.contains(&id) {
                            skipped += 1;
                            continue;
                        }
                        match records.as_ref().map(|records| intent.save(records, &id)) {
                            Ok(Ok(Some(_))) => {
                                saved.insert(id);
                            }
                            Ok(Ok(None)) => {
                                satisfied.insert(id);
                            }
                            _ => {
                                failed.insert(id);
                            }
                        }
                    }
                    let settled: HashSet<_> = saved.union(&satisfied).cloned().collect();
                    let updated = if settled.is_empty() {
                        None
                    } else {
                        records.as_ref().ok().and_then(|records| {
                            index
                                .books
                                .get()
                                .map(|books| Arc::new(books.refresh_reading(records, &settled)))
                        })
                    };
                    let series = updated.as_ref().and_then(|books| {
                        index
                            .series
                            .get()
                            .and_then(|previous| previous.as_ref().ok())
                            .map(|series| Arc::new(series.refresh_reading(books, &settled)))
                    });
                    (saved, failed, satisfied, skipped, updated, series)
                })
                .await;
            let _ = cx.update(|window, cx| {
                let _ =
                    view.update(cx, |view, cx| {
                        view.favorite_write = false;
                        cx.notify();
                        let Some(current) = view.presented.as_mut().filter(|p| {
                            p.archive.id == archive.id && p.archive.root == archive.root
                        }) else {
                            return;
                        };
                        if !saved.is_empty() || !satisfied.is_empty() {
                            // A new accepted scan may have arrived during the write; never publish an old catalog over it.
                            let next = SnapshotIndex::default();
                            if Arc::ptr_eq(&current.index, &previous) {
                                if let Some(books) = updated {
                                    let _ = next.books.set(books);
                                }
                                if let Some(series) = series {
                                    let _ = next.series.set(Ok(series));
                                }
                                if let Some(folders) = current.index.folders.get() {
                                    let _ = next.folders.set(folders.clone());
                                }
                            }
                            current.index.retired.store(true, Ordering::Release);
                            current.index = Arc::new(next);
                            if matches!(intent, ReadingAction::Favorite(_)) {
                                if let Some(Ok(membership)) = current.favorites.get() {
                                    let mut membership = membership.clone();
                                    for id in saved.union(&satisfied) {
                                        if matches!(intent, ReadingAction::Favorite(true)) {
                                            membership.insert(id.clone());
                                        } else {
                                            membership.remove(id);
                                        }
                                    }
                                    current.favorites = Arc::new(OnceLock::from(Ok(membership)));
                                } else {
                                    current.favorites = Arc::default();
                                }
                            }
                            view.reading_revision = view.reading_revision.wrapping_add(1);
                            view.request_books(cx);
                        }
                        if !bulk {
                            if !failed.is_empty() || skipped != 0 {
                                view.reading_failure = requested.into_iter().next();
                            }
                            cx.notify();
                            return;
                        }
                        if !std::mem::take(&mut view.selected.saving) {
                            return;
                        }
                        view.selected
                            .ids
                            .retain(|id| !saved.contains(id) && !satisfied.contains(id));
                        view.selected.invalidate_count();
                        let skipped = skipped + satisfied.len();
                        if view.selected.len() == 0 && failed.is_empty() && skipped == 0 {
                            view.finish_selection(window, cx);
                        } else {
                            view.selected.feedback = Some(
                                format!(
                                    "{} saved · {} failed · {skipped} skipped",
                                    saved.len(),
                                    failed.len()
                                )
                                .into(),
                            );
                            view.selected.favorite_retry = match intent {
                                ReadingAction::Favorite(value) if !failed.is_empty() => Some(value),
                                _ => None,
                            };
                            view.selected.failed = failed;
                            window.focus(&view.focus.selection_done, cx);
                            cx.notify();
                        }
                    });
            });
        })
        .detach();
    }
}
