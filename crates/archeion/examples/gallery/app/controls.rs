//! Buttons, toggles, selection, text fields, segments, sliders, menus and
//! pickers.

use gpui::{
    AnyElement, AppContext, Context, Entity, InteractiveElement, IntoElement, ParentElement, Role,
    SharedString, StatefulInteractiveElement, Styled, Subscription, Task, Window, div, px,
};
use ui::{
    Availability, ButtonVariant, CheckState, Choice, ControlSize, FocusModality, IconRole, Menu,
    MenuItem, SearchCopy, Segment, SliderRange, TextInput, TextInputEvent, Theme, TypeRole,
    Typography,
};

use super::{
    BLOCKED, BUSY, Gallery, block, caption, control, labelled, logged, mock, on, on_value, row,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Sort {
    Title,
    Author,
    Added,
    Series,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum View {
    Grid,
    List,
    Covers,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Gate {
    Available,
    Blocked,
    Unavailable,
}

impl Gate {
    fn availability(self) -> Availability {
        match self {
            Self::Available => Availability::Available,
            Self::Blocked => Availability::Blocked("Open a book to edit its notes."),
            Self::Unavailable => Availability::Unavailable(BUSY),
        }
    }
}

pub(super) struct State {
    switches: [bool; 2],
    picked: [bool; 3],
    acknowledged: bool,
    favorite: bool,
    sidebar: bool,
    pinned: bool,
    selected: usize,
    favorites: [bool; 5],
    nav: usize,
    scan: bool,
    name: Entity<TextInput>,
    author: Entity<TextInput>,
    search: Entity<TextInput>,
    notes: Entity<TextInput>,
    gate: Gate,
    _subscriptions: Vec<Subscription>,
    sort: Sort,
    view: View,
    font_size: f64,
    line_height: f64,
    startup: usize,
    language: usize,
    font: SharedString,
    fonts: Option<Vec<SharedString>>,
    fonts_pending: bool,
    _fonts: Task<()>,
    archive: usize,
}

fn validate_name(name: &str) -> Result<(), SharedString> {
    if name.chars().any(|c| r#"\/:*?"<>|"#.contains(c)) {
        Err("Use a name without \\ / : * ? \" < > or |.".into())
    } else if name.chars().count() > 40 {
        Err("Use 40 characters or fewer.".into())
    } else {
        Ok(())
    }
}

impl State {
    pub(super) fn new(
        modality: &FocusModality,
        window: &mut Window,
        cx: &mut Context<Gallery>,
    ) -> Self {
        let name = cx.new(|cx| {
            TextInput::new("archive-name", "Archive name", modality, cx)
                .placeholder("For example, Classics")
                .required()
                .validate(validate_name)
        });
        let author = cx.new(|cx| TextInput::new("author", "Author", modality, cx));
        author.update(cx, |input, cx| input.set_text("Mary Shelley", window, cx));
        let search = cx.new(|cx| {
            TextInput::search(
                "library-search",
                "Search library",
                "Clear search",
                modality,
                cx,
            )
            .placeholder("Title, author or series")
        });
        let notes = cx.new(|cx| {
            TextInput::new("notes", "Book notes", modality, cx).placeholder("A short note")
        });
        let subscriptions = [
            (&name, "Archive name"),
            (&author, "Author"),
            (&search, "Search library"),
            (&notes, "Book notes"),
        ]
        .map(|(input, label)| {
            cx.subscribe(input, move |gallery, input, event: &TextInputEvent, cx| {
                let text = input.read(cx).text().to_string();
                match event {
                    // Committed text shows beside the field; logging every
                    // keystroke would bury other activity.
                    TextInputEvent::Changed => {}
                    TextInputEvent::Submitted => {
                        gallery.log(format!("{label}: submitted \"{text}\""))
                    }
                    TextInputEvent::Cancelled => gallery.log(format!("{label}: Escape")),
                }
                cx.notify();
            })
        })
        .into();
        // Installed families come from DirectWrite on a worker, as the
        // Settings font picker will load them.
        let fonts = cx.spawn(async move |this, cx| {
            let families = cx
                .background_executor()
                .spawn(async { archeion::fonts::families() })
                .await;
            let families = match families {
                Ok(families) => families.into_iter().map(SharedString::from).collect(),
                Err(error) => {
                    eprintln!("Could not list installed fonts: {error}");
                    mock::FALLBACK_FONTS.map(SharedString::from).to_vec()
                }
            };
            this.update(cx, |gallery, cx| {
                gallery.controls.fonts = Some(families);
                cx.notify();
            })
            .ok();
        });
        Self {
            switches: [true, false],
            picked: [true, false, false],
            acknowledged: false,
            favorite: true,
            sidebar: false,
            pinned: false,
            selected: 1,
            favorites: [false, true, false, false, true],
            nav: 0,
            scan: true,
            name,
            author,
            search,
            notes,
            gate: Gate::Available,
            _subscriptions: subscriptions,
            sort: Sort::Title,
            view: View::Grid,
            font_size: 18.,
            line_height: 1.5,
            startup: 0,
            language: 8,
            font: "Segoe UI".into(),
            fonts: None,
            fonts_pending: false,
            _fonts: fonts,
            archive: 0,
        }
    }
}

const VARIANTS: [(ButtonVariant, &str, &str); 4] = [
    (ButtonVariant::Primary, "Primary", "Save"),
    (ButtonVariant::Secondary, "Secondary", "Choose folder"),
    (ButtonVariant::Ghost, "Ghost", "Show details"),
    (ButtonVariant::Destructive, "Destructive", "Delete archive"),
];

const BUTTON_IDS: [[&str; 3]; 4] = [
    [
        "primary-available",
        "primary-blocked",
        "primary-unavailable",
    ],
    [
        "secondary-available",
        "secondary-blocked",
        "secondary-unavailable",
    ],
    ["ghost-available", "ghost-blocked", "ghost-unavailable"],
    [
        "destructive-available",
        "destructive-blocked",
        "destructive-unavailable",
    ],
];

const AVAILABILITY: [(Availability, &str); 3] = [
    (Availability::Available, "Available"),
    (
        Availability::Blocked(BLOCKED),
        "Blocked: focusable, explains why",
    ),
    (
        Availability::Unavailable(BUSY),
        "Unavailable: skipped by Tab",
    ),
];

const FAVORITE_IDS: [&str; 5] = [
    "favorite-0",
    "favorite-1",
    "favorite-2",
    "favorite-3",
    "favorite-4",
];
const ROW_IDS: [&str; 5] = [
    "book-row-0",
    "book-row-1",
    "book-row-2",
    "book-row-3",
    "book-row-4",
];

impl Gallery {
    pub(super) fn buttons(
        &mut self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let m = self.modality.clone();
        let state = &self.controls;
        let c = &theme.colors;

        // Every variant in every availability.
        let mut grid = div().flex().flex_col().gap_3().child(
            div().flex().gap_3().child(div().w(px(110.))).children(
                AVAILABILITY.map(|(_, name)| div().w(px(230.)).child(caption(name, theme))),
            ),
        );
        for (row_index, (variant, name, label)) in VARIANTS.into_iter().enumerate() {
            let mut line = div()
                .flex()
                .items_center()
                .gap_3()
                .child(div().w(px(110.)).child(caption(name, theme)));
            for (column, (availability, _)) in AVAILABILITY.into_iter().enumerate() {
                let id = BUTTON_IDS[row_index][column];
                let focus = self.focus.get(id, cx);
                line = line.child(div().w(px(230.)).child(ui::button(
                    control(id, label, &focus, availability),
                    variant,
                    theme,
                    &m,
                    window,
                    logged(cx, format!("Button: {label} ({name})")),
                )));
            }
            grid = grid.child(line);
        }

        let long = self.focus.get("long-label", cx);
        let long_label = div().w(px(200.)).child(ui::button(
            control(
                "long-label",
                "Move the selected books to another archive",
                &long,
                Availability::Available,
            ),
            ButtonVariant::Secondary,
            theme,
            &m,
            window,
            logged(cx, "Button: long label"),
        ));

        let icon_actions: [(&'static str, IconRole, &'static str, Availability); 7] = [
            (
                "icon-refresh",
                IconRole::Refresh,
                "Refresh library",
                Availability::Available,
            ),
            (
                "icon-settings",
                IconRole::Settings,
                "Open settings",
                Availability::Available,
            ),
            (
                "icon-search",
                IconRole::Search,
                "Search",
                Availability::Available,
            ),
            (
                "icon-delete",
                IconRole::Delete,
                "Delete book",
                Availability::Available,
            ),
            (
                "icon-more",
                IconRole::More,
                "More actions",
                Availability::Available,
            ),
            (
                "icon-download",
                IconRole::Download,
                "Download dictionary",
                Availability::Blocked("Connect to the internet to download dictionaries."),
            ),
            (
                "icon-upload",
                IconRole::Upload,
                "Export archive",
                Availability::Unavailable(BUSY),
            ),
        ];
        let icon_buttons = icon_actions.map(|(id, role, label, availability)| {
            let focus = self.focus.get(id, cx);
            ui::icon_button(
                control(id, label, &focus, availability),
                role,
                theme,
                &m,
                window,
                logged(cx, format!("Icon button: {label}")),
            )
        });

        let [favorite, sidebar, pin, locked_on, locked_off] = self.focus.many(
            [
                "toggle-favorite",
                "toggle-sidebar",
                "toggle-pin",
                "toggle-locked-on",
                "toggle-locked-off",
            ],
            cx,
        );
        let toggles = row(theme)
            .child(labelled(
                if state.favorite {
                    "Favorite: on"
                } else {
                    "Favorite: off"
                },
                ui::icon_toggle(
                    control(
                        "toggle-favorite",
                        "Favorite",
                        &favorite,
                        Availability::Available,
                    ),
                    IconRole::Favorite,
                    state.favorite,
                    theme,
                    &m,
                    window,
                    on(cx, |gallery, _, _| {
                        gallery.controls.favorite = !gallery.controls.favorite;
                        gallery.log(format!("Favorite: {}", gallery.controls.favorite));
                    }),
                ),
                theme,
            ))
            .child(labelled(
                if state.sidebar {
                    "Sidebar: on"
                } else {
                    "Sidebar: off"
                },
                ui::icon_toggle(
                    control(
                        "toggle-sidebar",
                        "Show sidebar",
                        &sidebar,
                        Availability::Available,
                    ),
                    IconRole::Sidebar,
                    state.sidebar,
                    theme,
                    &m,
                    window,
                    on(cx, |gallery, _, _| {
                        gallery.controls.sidebar = !gallery.controls.sidebar;
                        gallery.log(format!("Show sidebar: {}", gallery.controls.sidebar));
                    }),
                ),
                theme,
            ))
            .child(labelled(
                if state.pinned { "Pin: on" } else { "Pin: off" },
                ui::icon_toggle(
                    control("toggle-pin", "Pin details", &pin, Availability::Available),
                    if state.pinned {
                        IconRole::Unpin
                    } else {
                        IconRole::Pin
                    },
                    state.pinned,
                    theme,
                    &m,
                    window,
                    on(cx, |gallery, _, _| {
                        gallery.controls.pinned = !gallery.controls.pinned;
                        gallery.log(format!("Pin details: {}", gallery.controls.pinned));
                    }),
                ),
                theme,
            ))
            .child(labelled(
                "Unavailable, on",
                ui::icon_toggle(
                    control(
                        "toggle-locked-on",
                        "Bookmark",
                        &locked_on,
                        Availability::Unavailable(BUSY),
                    ),
                    IconRole::Bookmark,
                    true,
                    theme,
                    &m,
                    window,
                    |_, _| {},
                ),
                theme,
            ))
            .child(labelled(
                "Unavailable, off",
                ui::icon_toggle(
                    control(
                        "toggle-locked-off",
                        "Bookmark",
                        &locked_off,
                        Availability::Unavailable(BUSY),
                    ),
                    IconRole::Bookmark,
                    false,
                    theme,
                    &m,
                    window,
                    |_, _| {},
                ),
                theme,
            ));

        let [scan, remember, synced, blocked_switch] = self.focus.many(
            [
                "switch-scan",
                "switch-remember",
                "switch-sync",
                "switch-blocked",
            ],
            cx,
        );
        let switches = div()
            .w(px(420.))
            .flex()
            .flex_col()
            .gap_2()
            .child(ui::switch(
                ui::Control {
                    description: Some(
                        "Looks for added or removed EPUB files when the archive opens.",
                    ),
                    ..control(
                        "switch-scan",
                        "Scan archive on startup",
                        &scan,
                        Availability::Available,
                    )
                },
                state.switches[0],
                theme,
                &m,
                window,
                on(cx, |gallery, _, _| {
                    gallery.controls.switches[0] = !gallery.controls.switches[0];
                    gallery.log(format!("Scan on startup: {}", gallery.controls.switches[0]));
                }),
            ))
            .child(ui::switch(
                control(
                    "switch-remember",
                    "Remember window size and position",
                    &remember,
                    Availability::Available,
                ),
                state.switches[1],
                theme,
                &m,
                window,
                on(cx, |gallery, _, _| {
                    gallery.controls.switches[1] = !gallery.controls.switches[1];
                    gallery.log(format!(
                        "Remember placement: {}",
                        gallery.controls.switches[1]
                    ));
                }),
            ))
            .child(ui::switch(
                control(
                    "switch-sync",
                    "Check for updates",
                    &synced,
                    Availability::Unavailable(BUSY),
                ),
                true,
                theme,
                &m,
                window,
                |_, _| {},
            ))
            .child(ui::switch(
                control(
                    "switch-blocked",
                    "Show page numbers",
                    &blocked_switch,
                    Availability::Blocked("Open a book to change its page numbers."),
                ),
                false,
                theme,
                &m,
                window,
                |_, _| {},
            ));

        let picked = state.picked;
        let all = match picked.iter().filter(|&&on| on).count() {
            0 => CheckState::Unchecked,
            3 => CheckState::Checked,
            _ => CheckState::Mixed,
        };
        let [select_all, ack, locked_check, locked_mixed] = self.focus.many(
            [
                "check-all",
                "check-ack",
                "check-locked",
                "check-locked-mixed",
            ],
            cx,
        );
        let child_ids = ["check-book-0", "check-book-1", "check-book-2"];
        let children = child_ids.into_iter().enumerate().map(|(index, id)| {
            let focus = self.focus.get(id, cx);
            div().pl_6().child(ui::checkbox(
                control(
                    id,
                    mock::BOOKS[index].title,
                    &focus,
                    Availability::Available,
                ),
                if picked[index] {
                    CheckState::Checked
                } else {
                    CheckState::Unchecked
                },
                theme,
                &m,
                window,
                on(cx, move |gallery, _, _| {
                    gallery.controls.picked[index] = !gallery.controls.picked[index];
                }),
            ))
        });
        let checkboxes = div()
            .flex()
            .flex_col()
            .items_start()
            .gap_1()
            .child(ui::checkbox(
                control(
                    "check-all",
                    "Select all books",
                    &select_all,
                    Availability::Available,
                ),
                all,
                theme,
                &m,
                window,
                on(cx, move |gallery, _, _| {
                    let next = all != CheckState::Checked;
                    gallery.controls.picked = [next; 3];
                    gallery.log(format!("Select all: {next}"));
                }),
            ))
            .children(children)
            .child(div().h_3())
            .child(ui::checkbox(
                control(
                    "check-ack",
                    "I understand that deleted books move to the Recycle Bin",
                    &ack,
                    Availability::Available,
                ),
                if state.acknowledged {
                    CheckState::Checked
                } else {
                    CheckState::Unchecked
                },
                theme,
                &m,
                window,
                on(cx, |gallery, _, _| {
                    gallery.controls.acknowledged = !gallery.controls.acknowledged
                }),
            ))
            .child(ui::checkbox(
                control(
                    "check-locked",
                    "Unavailable, checked",
                    &locked_check,
                    Availability::Unavailable(BUSY),
                ),
                CheckState::Checked,
                theme,
                &m,
                window,
                |_, _| {},
            ))
            .child(ui::checkbox(
                control(
                    "check-locked-mixed",
                    "Blocked, mixed",
                    &locked_mixed,
                    Availability::Blocked(BLOCKED),
                ),
                CheckState::Mixed,
                theme,
                &m,
                window,
                |_, _| {},
            ));

        let rows = ROW_IDS.into_iter().enumerate().map(|(index, id)| {
            let book = mock::BOOKS[index];
            let [focus, favorite] = [
                self.focus.get(id, cx),
                self.focus.get(FAVORITE_IDS[index], cx),
            ];
            let selected = state.selected == index;
            ui::list_row(
                control(id, book.title, &focus, Availability::Available),
                selected,
                Vec::new(),
                theme,
                &m,
                window,
                on(cx, move |gallery, _, _| {
                    gallery.controls.selected = index;
                    gallery.log(format!("Row selected: {}", book.title));
                }),
            )
            .child(ui::icon(IconRole::Book, theme))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .py_1()
                    .flex()
                    .flex_col()
                    .child(book.title)
                    .child(
                        div()
                            .typography(TypeRole::Meta.style(), theme)
                            .text_color(if selected { c.raised_text } else { c.muted })
                            .child(book.author),
                    ),
            )
            .child(ui::icon_toggle(
                control(
                    FAVORITE_IDS[index],
                    "Favorite",
                    &favorite,
                    Availability::Available,
                ),
                IconRole::Favorite,
                state.favorites[index],
                theme,
                &m,
                window,
                on(cx, move |gallery, _, _| {
                    let favorite = !gallery.controls.favorites[index];
                    gallery.controls.favorites[index] = favorite;
                    gallery.log(format!("Favorite {}: {favorite}", book.title));
                }),
            ))
        });
        let list = div()
            .id("book-list")
            .role(Role::ListBox)
            .aria_label("Books")
            .w(px(460.))
            .flex()
            .flex_col()
            .gap_0p5()
            .p_1()
            .rounded(ui::layout::radius::CONTROL)
            .border_1()
            .border_color(c.divider)
            .children(rows);

        let destinations: [(&'static str, &'static str, IconRole, Availability); 4] = [
            (
                "nav-demo-general",
                "General",
                IconRole::Settings,
                Availability::Available,
            ),
            (
                "nav-demo-reading",
                "Reading",
                IconRole::Read,
                Availability::Available,
            ),
            (
                "nav-demo-appearance",
                "Appearance",
                IconRole::Theme,
                Availability::Available,
            ),
            (
                "nav-demo-dictionaries",
                "Dictionaries",
                IconRole::Language,
                Availability::Blocked("Dictionaries need an open archive."),
            ),
        ];
        let current = state.nav;
        let nav = div().w(px(240.)).flex().flex_col().gap_0p5().children(
            destinations
                .into_iter()
                .enumerate()
                .map(|(index, (id, label, icon, availability))| {
                    let focus = self.focus.get(id, cx);
                    ui::nav_item(
                        control(id, label, &focus, availability),
                        icon,
                        current == index,
                        true,
                        theme,
                        &m,
                        window,
                        on(cx, move |gallery, _, _| {
                            gallery.controls.nav = index;
                            gallery.log(format!("Navigation: {label}"));
                        }),
                    )
                }),
        );

        let [pref_scan, pref_size, pref_startup] = self
            .focus
            .many(["pref-scan", "pref-size", "pref-startup"], cx);
        let choose_startup = on_value(cx, |gallery, value: usize, _, _| {
            gallery.controls.startup = value;
            gallery.log(format!("On startup: {}", STARTUP[value].0));
        });
        let startup = ui::select(
            control(
                "pref-startup",
                "On startup",
                &pref_startup,
                Availability::Available,
            ),
            startup_choices(),
            &state.startup,
            theme,
            &m,
            window,
            cx,
            choose_startup,
        );
        let state = &self.controls;
        let preferences = ui::group("pref-group", "Library", theme)
            .w_full()
            .max_w(px(760.))
            .child(ui::preference_row(
                "pref-row-scan",
                "Scan on startup",
                Some("Looks for added or removed EPUB files when the archive opens."),
                theme,
                div().flex().child(ui::preference_switch(
                    control(
                        "pref-scan",
                        "Scan on startup",
                        &pref_scan,
                        Availability::Available,
                    ),
                    state.scan,
                    theme,
                    &m,
                    window,
                    on(cx, |gallery, _, _| {
                        gallery.controls.scan = !gallery.controls.scan
                    }),
                )),
            ))
            .child(ui::preference_row(
                "pref-row-size",
                "Text size",
                Some("The size of book text in the Reader."),
                theme,
                div().w(px(240.)).flex().child(ui::slider(
                    control(
                        "pref-size",
                        "Text size",
                        &pref_size,
                        Availability::Available,
                    ),
                    state.font_size,
                    SliderRange::new(12., 32., 1.),
                    format!("{} px", state.font_size).into(),
                    theme,
                    &m,
                    window,
                    on_value(cx, |gallery, value, _, _| {
                        gallery.controls.font_size = value
                    }),
                )),
            ))
            .child(ui::preference_row(
                "pref-row-startup",
                "On startup",
                None,
                theme,
                div().w(px(240.)).child(startup),
            ));

        let status = ui::status("buttons-status", self.log.first().cloned(), theme);

        div()
            .flex()
            .flex_col()
            .gap(px(28.))
            .child(
                block(
                    "buttons-variants",
                    "Buttons",
                    "One primary action per task area. Hover, press, Tab, Enter and Space. Blocked buttons stay in the Tab order and take pointer focus so their reason can be read; unavailable ones are skipped. Hover either to see the reason tooltip.",
                    theme,
                )
                .child(grid)
                .child(labelled("A long label wraps instead of clipping", long_label, theme)),
            )
            .child(
                block(
                    "buttons-icons",
                    "Icon buttons",
                    "The label is the accessible name and the tooltip. The square hit area stays the same in every icon family.",
                    theme,
                )
                .child(row(theme).children(icon_buttons)),
            )
            .child(
                block(
                    "buttons-toggles",
                    "Icon toggles",
                    "The name and slot stay the same in both states; the on state uses the raised fill.",
                    theme,
                )
                .child(toggles),
            )
            .child(
                block(
                    "buttons-switches",
                    "Switches",
                    "Label and track form one hit area. The thumb travels when animations are on and jumps when they are off.",
                    theme,
                )
                .child(switches),
            )
            .child(
                block(
                    "buttons-checkboxes",
                    "Checkboxes",
                    "Select all shows the mixed state while only some books are selected.",
                    theme,
                )
                .child(checkboxes),
            )
            .child(
                block(
                    "buttons-rows",
                    "Selectable rows",
                    "Selection fills the whole row, distinct from hover and focus. The star is a nested control: activating it never selects the row.",
                    theme,
                )
                .child(list),
            )
            .child(
                block(
                    "buttons-nav",
                    "Navigation items",
                    "The current item keeps a raised fill; label and icon never move. The gallery's own sidebar uses the same control.",
                    theme,
                )
                .child(nav),
            )
            .child(
                block(
                    "buttons-preferences",
                    "Preference rows",
                    "Label, description and control align the same way in every row. Narrow the window to see the control move below its label.",
                    theme,
                )
                .child(preferences),
            )
            .child(
                block(
                    "buttons-status",
                    "Status",
                    "A polite live region that reserves one line, so a message never moves its neighbors. It repeats the latest activity.",
                    theme,
                )
                .child(status),
            )
            .into_any_element()
    }

    pub(super) fn fields(
        &mut self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let m = self.modality.clone();
        let state = &self.controls;
        let [gate_available, gate_blocked, gate_unavailable] = self
            .focus
            .many(["gate-available", "gate-blocked", "gate-unavailable"], cx);
        let gate = ui::segmented(
            "notes-availability",
            "Field availability",
            vec![
                Segment {
                    id: "gate-available",
                    value: Gate::Available,
                    label: "Available".into(),
                    focus: &gate_available,
                    unavailable: None,
                },
                Segment {
                    id: "gate-blocked",
                    value: Gate::Blocked,
                    label: "Blocked".into(),
                    focus: &gate_blocked,
                    unavailable: None,
                },
                Segment {
                    id: "gate-unavailable",
                    value: Gate::Unavailable,
                    label: "Unavailable".into(),
                    focus: &gate_unavailable,
                    unavailable: None,
                },
            ],
            state.gate,
            ControlSize::Compact,
            theme,
            &m,
            window,
            on_value(cx, |gallery, value: Gate, window, cx| {
                gallery.controls.gate = value;
                gallery.controls.notes.update(cx, |notes, cx| {
                    notes.set_availability(value.availability(), window, cx)
                });
            }),
        );
        let committed = |input: &Entity<TextInput>| {
            caption(
                format!("Committed text: \"{}\"", input.read(cx).text()),
                theme,
            )
        };
        let field = |input: &Entity<TextInput>| div().w(px(380.)).child(input.clone());
        div()
            .flex()
            .flex_col()
            .gap(px(28.))
            .child(
                block(
                    "fields-validated",
                    "Labelled field with validation",
                    "Required, with a placeholder that never replaces the label. Enter checks the text: try an empty name, a slash or more than 40 characters. The message line is reserved, so it never moves what follows. Ctrl+Z and Ctrl+Y undo and redo; Ctrl+Backspace deletes a word.",
                    theme,
                )
                .child(field(&state.name))
                .child(committed(&state.name)),
            )
            .child(
                block(
                    "fields-prefilled",
                    "Prefilled field",
                    "The owner set the text, which starts a new undo history. Try IME input, such as Windows+. for emoji or a Japanese or Vietnamese keyboard, and pasted text containing line breaks.",
                    theme,
                )
                .child(field(&state.author))
                .child(committed(&state.author)),
            )
            .child(
                block(
                    "fields-search",
                    "Search field",
                    "A search glyph states the purpose. The clear button appears while there is a query and returns focus to the field. Escape is reported to the owner.",
                    theme,
                )
                .child(field(&state.search))
                .child(committed(&state.search)),
            )
            .child(
                block(
                    "fields-availability",
                    "Availability",
                    "Blocked fields stay reachable and readable but cannot be edited; unavailable fields leave the Tab order. Switching while composing ends the composition.",
                    theme,
                )
                .child(gate)
                .child(field(&state.notes)),
            )
            .into_any_element()
    }

    pub(super) fn choices(
        &mut self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let m = self.modality.clone();
        let state = &self.controls;
        let sizes: [(ControlSize, &'static str, [&'static str; 4]); 3] = [
            (
                ControlSize::Compact,
                "sort-compact",
                [
                    "sort-compact-title",
                    "sort-compact-author",
                    "sort-compact-added",
                    "sort-compact-series",
                ],
            ),
            (
                ControlSize::Standard,
                "sort-standard",
                [
                    "sort-standard-title",
                    "sort-standard-author",
                    "sort-standard-added",
                    "sort-standard-series",
                ],
            ),
            (
                ControlSize::Prominent,
                "sort-prominent",
                [
                    "sort-prominent-title",
                    "sort-prominent-author",
                    "sort-prominent-added",
                    "sort-prominent-series",
                ],
            ),
        ];
        let segmented = sizes.map(|(size, id, ids)| {
            let focus = self.focus.many(ids, cx);
            let values = [
                (Sort::Title, "Title", None),
                (Sort::Author, "Author", None),
                (Sort::Added, "Recently added", None),
                (Sort::Series, "Series", Some("This archive has no series.")),
            ];
            let segments = values
                .into_iter()
                .zip(ids)
                .zip(&focus)
                .map(|(((value, label, unavailable), id), focus)| Segment {
                    id,
                    value,
                    label: label.into(),
                    focus,
                    unavailable,
                })
                .collect();
            labelled(
                format!("{size:?}"),
                ui::segmented(
                    id,
                    "Sort by",
                    segments,
                    state.sort,
                    size,
                    theme,
                    &m,
                    window,
                    on_value(cx, |gallery, value: Sort, _, _| {
                        gallery.controls.sort = value;
                        gallery.log(format!("Sort by: {value:?}"));
                    }),
                ),
                theme,
            )
        });
        let [grid, list, covers] = self
            .focus
            .many(["view-grid", "view-list", "view-covers"], cx);
        let view = ui::icon_segmented(
            "view-mode",
            "View",
            vec![
                (
                    IconRole::GridView,
                    Segment {
                        id: "view-grid",
                        value: View::Grid,
                        label: "Grid".into(),
                        focus: &grid,
                        unavailable: None,
                    },
                ),
                (
                    IconRole::ListView,
                    Segment {
                        id: "view-list",
                        value: View::List,
                        label: "List".into(),
                        focus: &list,
                        unavailable: None,
                    },
                ),
                (
                    IconRole::Image,
                    Segment {
                        id: "view-covers",
                        value: View::Covers,
                        label: "Covers".into(),
                        focus: &covers,
                        unavailable: Some("Covers need a completed scan."),
                    },
                ),
            ],
            state.view,
            theme,
            &m,
            window,
            on_value(cx, |gallery, value: View, _, _| {
                gallery.controls.view = value;
                gallery.log(format!("View: {value:?}"));
            }),
        );
        let [size, line, margins, brightness] = self.focus.many(
            [
                "slider-size",
                "slider-line",
                "slider-margins",
                "slider-brightness",
            ],
            cx,
        );
        let slider = |label: &'static str, element| {
            labelled(label, div().w(px(360.)).flex().child(element), theme)
        };
        let sliders = div()
            .flex()
            .flex_col()
            .gap_4()
            .child(slider(
                "Whole steps",
                ui::slider(
                    control("slider-size", "Text size", &size, Availability::Available),
                    state.font_size,
                    SliderRange::new(12., 32., 1.),
                    format!("{} px", state.font_size).into(),
                    theme,
                    &m,
                    window,
                    on_value(cx, |gallery, value, _, _| {
                        gallery.controls.font_size = value
                    }),
                ),
            ))
            .child(slider(
                "Fractional steps",
                ui::slider(
                    control("slider-line", "Line height", &line, Availability::Available),
                    state.line_height,
                    SliderRange::new(1., 2., 0.05),
                    format!("{:.2}", state.line_height).into(),
                    theme,
                    &m,
                    window,
                    on_value(cx, |gallery, value, _, _| {
                        gallery.controls.line_height = value
                    }),
                ),
            ))
            .child(slider(
                "Blocked",
                ui::slider(
                    control(
                        "slider-margins",
                        "Page margins",
                        &margins,
                        Availability::Blocked("Open a book to adjust its margins."),
                    ),
                    24.,
                    SliderRange::new(0., 96., 8.),
                    "24 px".into(),
                    theme,
                    &m,
                    window,
                    |_, _, _| {},
                ),
            ))
            .child(slider(
                "Unavailable",
                ui::slider(
                    control(
                        "slider-brightness",
                        "Brightness",
                        &brightness,
                        Availability::Unavailable(BUSY),
                    ),
                    60.,
                    SliderRange::new(0., 100., 5.),
                    "60%".into(),
                    theme,
                    &m,
                    window,
                    |_, _, _| {},
                ),
            ));
        div()
            .flex()
            .flex_col()
            .gap(px(28.))
            .child(
                block(
                    "choices-segmented",
                    "Segmented choices",
                    "Tab enters at the current choice and leaves in one step. Arrow keys move and choose, wrapping and skipping the unavailable Series; Home and End reach the ends. All three sizes share one value.",
                    theme,
                )
                .child(div().flex().flex_col().gap_4().children(segmented)),
            )
            .child(
                block(
                    "choices-icons",
                    "Icon segments",
                    "Each glyph keeps its label as its name and tooltip. Covers is unavailable.",
                    theme,
                )
                .child(view),
            )
            .child(
                block(
                    "choices-sliders",
                    "Sliders",
                    "Arrow keys move one step, Page Up and Page Down about a tenth, Home and End to the ends. Press or drag anywhere on the track. The value text beside it is also the accessible value.",
                    theme,
                )
                .child(sliders),
            )
            .into_any_element()
    }

    pub(super) fn menus(
        &mut self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let m = self.modality.clone();
        let c = &theme.colors;
        let [
            more,
            more_locked,
            startup,
            startup_blocked,
            language,
            font,
            pending,
        ] = self.focus.many(
            [
                "menu-more",
                "menu-more-locked",
                "select-startup",
                "select-startup-blocked",
                "select-language",
                "picker-font",
                "picker-pending",
            ],
            cx,
        );
        let actions_menu = book_menu("More actions", cx);
        let more_button = ui::menu_button(
            control("menu-more", "More actions", &more, Availability::Available),
            IconRole::More,
            actions_menu,
            theme,
            &m,
            window,
            cx,
        );
        let locked_menu = book_menu("Locked", cx);
        let locked_button = ui::menu_button(
            control(
                "menu-more-locked",
                "Archive actions",
                &more_locked,
                Availability::Unavailable(BUSY),
            ),
            IconRole::More,
            locked_menu,
            theme,
            &m,
            window,
            cx,
        );

        let archives: [(&'static str, &'static str, &'static str); 3] = [
            ("archive-fiction", "Fiction", "124 books"),
            ("archive-reference", "Reference", "37 books"),
            ("archive-poetry", "Poetry", "12 books"),
        ];
        let mut rows = Vec::new();
        for (index, (id, name, count)) in archives.into_iter().enumerate() {
            let focus = self.focus.get(id, cx);
            let selected = self.controls.archive == index;
            let target = ui::list_row(
                control(id, name, &focus, Availability::Available),
                selected,
                Vec::new(),
                theme,
                &m,
                window,
                on(cx, move |gallery, _, _| {
                    gallery.controls.archive = index;
                    gallery.log(format!("Archive selected: {name}"));
                }),
            )
            .child(ui::icon(IconRole::Archive, theme))
            .child(div().flex_1().child(name))
            .child(
                div()
                    .typography(TypeRole::Meta.style(), theme)
                    .text_color(if selected { c.raised_text } else { c.muted })
                    .child(count),
            );
            let archive_menu = book_menu(name, cx);
            rows.push(ui::context_menu(
                target,
                &focus,
                archive_menu,
                theme,
                &m,
                window,
                cx,
            ));
        }

        let choose_startup = on_value(cx, |gallery, value: usize, _, _| {
            gallery.controls.startup = value;
            gallery.log(format!("On startup: {}", STARTUP[value].0));
        });
        let startup_select = ui::select(
            control(
                "select-startup",
                "On startup",
                &startup,
                Availability::Available,
            ),
            startup_choices(),
            &self.controls.startup,
            theme,
            &m,
            window,
            cx,
            choose_startup,
        );
        let blocked_select = ui::select(
            control(
                "select-startup-blocked",
                "Reader layout",
                &startup_blocked,
                Availability::Blocked("Open a book to change its layout."),
            ),
            startup_choices(),
            &0,
            theme,
            &m,
            window,
            cx,
            |_, _, _| {},
        );
        let choose_language = on_value(cx, |gallery, value: usize, _, _| {
            gallery.controls.language = value;
            gallery.log(format!("Language: {}", mock::LANGUAGES[value]));
        });
        let language_select = ui::select(
            control(
                "select-language",
                "Dictionary language",
                &language,
                Availability::Available,
            ),
            mock::LANGUAGES
                .iter()
                .enumerate()
                .map(|(index, &label)| Choice {
                    value: index,
                    label: label.into(),
                    unavailable: (index == 3)
                        .then_some("No dictionary is installed for this language."),
                })
                .collect(),
            &self.controls.language,
            theme,
            &m,
            window,
            cx,
            choose_language,
        );

        let catalog_pending = self.controls.fonts_pending || self.controls.fonts.is_none();
        let fonts: Vec<Choice<SharedString>> = match &self.controls.fonts {
            Some(fonts) if !self.controls.fonts_pending => fonts
                .iter()
                .map(|family| Choice {
                    value: family.clone(),
                    label: family.clone(),
                    unavailable: None,
                })
                .collect(),
            _ => Vec::new(),
        };
        let font_count = fonts.len();
        let choose_font = on_value(cx, |gallery, value: SharedString, _, _| {
            gallery.log(format!("Interface font: {value}"));
            gallery.controls.font = value;
        });
        let copy = SearchCopy {
            field: "Search fonts",
            placeholder: "Font name",
            clear: "Clear search",
            no_match: "No installed font matches.",
            pending: catalog_pending.then_some("The installed font list is not ready yet."),
        };
        let font_picker = ui::search_picker(
            control(
                "picker-font",
                "Interface font",
                &font,
                Availability::Available,
            ),
            fonts,
            &self.controls.font,
            copy,
            theme,
            &m,
            window,
            cx,
            choose_font,
        );
        let pending_toggle = ui::checkbox(
            control(
                "picker-pending",
                "Treat the font list as not ready",
                &pending,
                Availability::Available,
            ),
            if self.controls.fonts_pending {
                CheckState::Checked
            } else {
                CheckState::Unchecked
            },
            theme,
            &m,
            window,
            on(cx, |gallery, _, _| {
                gallery.controls.fonts_pending = !gallery.controls.fonts_pending
            }),
        );

        div()
            .flex()
            .flex_col()
            .gap(px(28.))
            .child(
                block(
                    "menus-button",
                    "Menu button",
                    "A click opens the menu with focus on the menu; Enter, Space or Down opens it on the first action and Up on the last. Arrows, Home and End move; Escape closes and Tab leaves, returning focus to the button. Move to… is blocked: reachable, but it does nothing. Export is skipped. Delete is destructive.",
                    theme,
                )
                .child(
                    row(theme)
                        .child(labelled("Available", more_button, theme))
                        .child(labelled("Unavailable", locked_button, theme)),
                ),
            )
            .child(
                block(
                    "menus-context",
                    "Context menus",
                    "Right-click a row to open its menu at the pointer, or focus a row and press Shift+F10 or the Menu key to open it below the row. Each row keeps its own menu.",
                    theme,
                )
                .child(
                    div()
                        .id("archive-list")
                        .role(Role::ListBox)
                        .aria_label("Archives")
                        .w(px(420.))
                        .flex()
                        .flex_col()
                        .gap_0p5()
                        .p_1()
                        .rounded(ui::layout::radius::CONTROL)
                        .border_1()
                        .border_color(c.divider)
                        .children(rows),
                ),
            )
            .child(
                block(
                    "menus-select",
                    "Selects",
                    "Moving through the list never commits; Enter, Space or a click does. Down and Up on the closed trigger open on the next or previous choice. The long list scrolls and stays inside the window; one language is unavailable.",
                    theme,
                )
                .child(
                    row(theme)
                        .items_start()
                        .gap_6()
                        .child(labelled("Available", div().w(px(240.)).child(startup_select), theme))
                        .child(labelled("Blocked", div().w(px(240.)).child(blocked_select), theme))
                        .child(labelled("Long list", div().w(px(240.)).child(language_select), theme)),
                ),
            )
            .child(
                block(
                    "menus-picker",
                    "Searchable picker",
                    "Opens with focus in its search field. Typing filters by name; Enter commits the first match; Down moves into the list and Up from the first choice returns to the field. The catalog comes from the fonts installed on this PC.",
                    theme,
                )
                .child(div().w(px(300.)).child(font_picker))
                .child(caption(
                    if catalog_pending {
                        "Catalog: not ready".to_string()
                    } else {
                        format!("Catalog: {font_count} installed families")
                    },
                    theme,
                ))
                .child(pending_toggle),
            )
            .into_any_element()
    }
}

fn book_menu(name: &str, cx: &Context<Gallery>) -> Menu {
    Menu {
        label: "Book actions".into(),
        groups: vec![
            vec![
                MenuItem::new("menu-open", "Open", logged(cx, format!("{name}: Open")))
                    .icon(IconRole::Read),
                MenuItem::new(
                    "menu-reveal",
                    "Show in Explorer",
                    logged(cx, format!("{name}: Show in Explorer")),
                )
                .icon(IconRole::FolderOpen),
                MenuItem::new(
                    "menu-copy",
                    "Copy file path",
                    logged(cx, format!("{name}: Copy file path")),
                )
                .icon(IconRole::Copy),
            ],
            vec![
                MenuItem::new(
                    "menu-rename",
                    "Edit details…",
                    logged(cx, format!("{name}: Edit details")),
                )
                .icon(IconRole::Edit),
                MenuItem::new(
                    "menu-move",
                    "Move to…",
                    logged(cx, format!("{name}: Move to")),
                )
                .icon(IconRole::MoveTo)
                .availability(Availability::Blocked("Add another archive to move books.")),
                MenuItem::new(
                    "menu-export",
                    "Export annotations",
                    logged(cx, format!("{name}: Export")),
                )
                .icon(IconRole::Upload)
                .availability(Availability::Unavailable(BUSY)),
            ],
            vec![
                MenuItem::new(
                    "menu-delete",
                    "Delete…",
                    logged(cx, format!("{name}: Delete")),
                )
                .icon(IconRole::Delete)
                .destructive(),
            ],
        ],
    }
}

const STARTUP: [(&str, Option<&str>); 4] = [
    ("Open the last archive", None),
    ("Show Archive Manager", None),
    ("Open the Library", None),
    (
        "Restore every window",
        Some("Turn on Remember window size and position first."),
    ),
];

fn startup_choices() -> Vec<Choice<usize>> {
    STARTUP
        .iter()
        .enumerate()
        .map(|(value, &(label, unavailable))| Choice {
            value,
            label: label.into(),
            unavailable,
        })
        .collect()
}
