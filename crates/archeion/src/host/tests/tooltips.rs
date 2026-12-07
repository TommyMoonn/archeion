//! Tooltips of icon actions and explained unavailable controls through
//! native input and UI Automation (CMP-023, CMP-024, COPY-008, INT-013,
//! INT-014).
//!
//! A probe process composes the production `ui` controls as a toolbar would:
//! icon actions, an icon toggle, an explained blocked icon action, an
//! unavailable text action, a labelled action without a hint, an actions
//! menu, icon view segments and an icon action in the window's corner with a
//! long reason. The owner records each activation and each Escape that
//! reaches the window, so the test observes what ran. A distinctive focus
//! color lets captures find the keyboard focus indicator without the
//! foreground.
//!
//! Timing is checked against the reference delays only as lower bounds
//! measured from the input; the exact timing rules run under a controlled
//! clock in `ui::tooltip::tests`. Where a tooltip must not appear, the test
//! watches for it for twice the delay that would open it. Closing on window
//! deactivation needs a window Windows has activated, so that probe is
//! ignored and runs only on an idle desktop. The other probes post their
//! pointer input, so they need the real pointer to stay outside the probe
//! window: a real pointer moving over it sends genuine moves that compete
//! with the posted ones.

use gpui::{
    AppContext, Context, FocusHandle, InteractiveElement, IntoElement, ParentElement, Render,
    Styled, Window, WindowBounds, WindowOptions, div, px, size,
};
use ui::{Availability, ButtonVariant, Control, Density, FocusModality, IconRole, Menu, MenuItem};
use windows::Win32::UI::Accessibility::{
    UIA_ButtonControlTypeId, UIA_CONTROLTYPE_ID, UIA_ListItemControlTypeId, UIA_MenuControlTypeId,
    UIA_RadioButtonControlTypeId, UIA_ToolTipControlTypeId,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{GetClientRect, WM_ACTIVATE, WM_MOUSEMOVE};

use super::{
    accessibility::in_foreground,
    appearance::{Capture, capture},
    choices::{bounds, focusable},
    controls::probe_theme,
    menus::{center, description, inside, left_click, outset, present, wait_for_count, wheel},
    selection::count,
    *,
};

const PROBE: &str = "Archeion tooltip probe";
const WIDTH: &str = "ARCHEION_TOOLTIP_PROBE_WIDTH";
const HEIGHT: &str = "ARCHEION_TOOLTIP_PROBE_HEIGHT";

const REFRESH: &str = "Refresh library";
const FAVORITE: &str = "Add to favorites";
const DELETE: &str = "Delete book";
const DELETE_REASON: &str = "Choose a book first.";
const IMPORT: &str = "Import books";
const IMPORT_REASON: &str = "Import is running.";
const MORE: &str = "More actions";
const MORE_MENU: &str = "Library actions";
const PLAIN: &str = "Plain action";
const TOGGLE: &str = "Toggle refresh";
const VIEW: &str = "View";
const VIEWS: [&str; 2] = ["Grid view", "List view"];
const EDGE: &str = "Scan archive";
const EDGE_REASON: &str = "Available after the archive finishes its first scan, which reads every book in the folder once.";
const ESCAPE_SEEN: &str = "Escape";
/// A row below the toolbar that its tooltips cover.
const BEHIND: &str = "Row behind tooltips";
/// Not a production color: only the focus indicator uses it.
const FOCUS: u32 = 0xFF00FF;

/// The reference opening delays and travel bound of `ui::tooltip`.
const POINTER_DELAY: Duration = Duration::from_millis(500);
const KEYBOARD_DELAY: Duration = Duration::from_millis(250);
const TRAVEL: Duration = Duration::from_millis(300);

const TAB: usize = 0x09;
const ENTER: usize = 0x0d;
const ESCAPE: usize = 0x1b;
const SPACE: usize = 0x20;
const RIGHT: usize = 0x27;

struct Probe {
    root: FocusHandle,
    focus: [FocusHandle; 11],
    modality: FocusModality,
    refresh: bool,
    favorite: bool,
    view: usize,
}

impl Render for Probe {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.global::<ui::Theme>().clone();
        let modality = self.modality.clone();
        let entity = cx.entity();
        let control = |label: &'static str, focus, availability| Control {
            id: label,
            label: label.into(),
            description: None,
            focus,
            availability,
        };
        let refresh = self.refresh.then(|| {
            ui::icon_button(
                control(REFRESH, &self.focus[0], Availability::Available),
                IconRole::Download,
                &theme,
                &modality,
                window,
                |_, _| record_activation(REFRESH),
            )
        });
        let favorite = {
            let entity = entity.clone();
            ui::icon_toggle(
                control(FAVORITE, &self.focus[1], Availability::Available),
                IconRole::Favorite,
                self.favorite,
                &theme,
                &modality,
                window,
                move |_, cx| {
                    record_activation(FAVORITE);
                    entity.update(cx, |probe, cx| {
                        probe.favorite = !probe.favorite;
                        cx.notify();
                    });
                },
            )
        };
        let delete = ui::icon_button(
            control(DELETE, &self.focus[2], Availability::Blocked(DELETE_REASON)),
            IconRole::Remove,
            &theme,
            &modality,
            window,
            |_, _| record_activation(DELETE),
        );
        let import = ui::button(
            control(
                IMPORT,
                &self.focus[3],
                Availability::Unavailable(IMPORT_REASON),
            ),
            ButtonVariant::Secondary,
            &theme,
            &modality,
            window,
            |_, _| record_activation(IMPORT),
        );
        let more = ui::menu_button(
            control(MORE, &self.focus[4], Availability::Available),
            IconRole::More,
            Menu {
                label: MORE_MENU.into(),
                groups: vec![vec![MenuItem::new("rescan", "Rescan", |_, _| {
                    record_activation("Rescan")
                })]],
            },
            &theme,
            &modality,
            window,
            cx,
        );
        let plain = ui::button(
            control(PLAIN, &self.focus[5], Availability::Available),
            ButtonVariant::Secondary,
            &theme,
            &modality,
            window,
            |_, _| record_activation(PLAIN),
        );
        let toggle = {
            let entity = entity.clone();
            ui::button(
                control(TOGGLE, &self.focus[6], Availability::Available),
                ButtonVariant::Ghost,
                &theme,
                &modality,
                window,
                move |_, cx| {
                    entity.update(cx, |probe, cx| {
                        probe.refresh = !probe.refresh;
                        cx.notify();
                    });
                },
            )
        };
        let views = {
            let entity = entity.clone();
            let icons = [IconRole::GridView, IconRole::ListView];
            ui::icon_segmented(
                "view",
                VIEW,
                (0..2)
                    .map(|index| {
                        (
                            icons[index],
                            ui::Segment {
                                id: VIEWS[index],
                                value: index,
                                label: VIEWS[index].into(),
                                focus: &self.focus[7 + index],
                                unavailable: None,
                            },
                        )
                    })
                    .collect(),
                self.view,
                &theme,
                &modality,
                window,
                move |value, _, cx| {
                    entity.update(cx, |probe, cx| {
                        probe.view = value;
                        cx.notify();
                    });
                },
            )
        };
        let edge = ui::icon_button(
            control(EDGE, &self.focus[9], Availability::Blocked(EDGE_REASON)),
            IconRole::Maintenance,
            &theme,
            &modality,
            window,
            |_, _| record_activation(EDGE),
        );
        let behind = ui::list_row(
            control(BEHIND, &self.focus[10], Availability::Available),
            false,
            &theme,
            &modality,
            window,
            |_, _| record_activation(BEHIND),
        )
        .child(BEHIND);
        self.modality
            .track(div().id("probe"))
            .track_focus(&self.root)
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .gap(theme.density.control_gap())
            .p(theme.density.content_inset())
            .bg(theme.colors.canvas)
            .text_color(theme.colors.text)
            .on_key_down(|event, window, cx| {
                if event.keystroke.key == "escape" {
                    record_activation(ESCAPE_SEEN);
                }
                if event.keystroke.key == "tab" {
                    if event.keystroke.modifiers.shift {
                        window.focus_prev(cx);
                    } else {
                        window.focus_next(cx);
                    }
                    cx.stop_propagation();
                }
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(theme.density.control_gap())
                    .children(refresh)
                    .child(favorite)
                    .child(delete)
                    .child(import)
                    .child(more)
                    .child(plain)
                    .child(toggle),
            )
            .child(behind)
            .child(div().flex().child(views))
            .child(div().absolute().right(px(4.)).bottom(px(4.)).child(edge))
    }
}

#[test]
#[ignore = "child process entry point"]
fn probe() {
    let width: f32 = std::env::var(WIDTH).unwrap().parse().unwrap();
    let height: f32 = std::env::var(HEIGHT).unwrap().parse().unwrap();
    configure_dpi().unwrap();
    gpui_platform::application()
        .with_assets(ui::Assets)
        .run(move |cx| {
            ui::register_fonts(cx).unwrap();
            let mut theme = probe_theme(Density::Comfortable);
            theme.colors.focus = gpui::rgb(FOCUS).into();
            cx.set_global(theme);
            cx.on_window_closed(|cx, _| cx.quit()).detach();
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(gpui::Bounds::centered(
                    None,
                    size(px(width), px(height)),
                    cx,
                ))),
                ..Default::default()
            };
            cx.open_window(options, |window, cx| {
                window.set_window_title(PROBE);
                let root = cx.focus_handle().tab_stop(true);
                window.focus(&root, cx);
                cx.new(|cx| Probe {
                    root,
                    focus: std::array::from_fn(|_| cx.focus_handle()),
                    modality: FocusModality::default(),
                    refresh: true,
                    favorite: false,
                    view: 0,
                })
            })
            .unwrap();
        });
}

struct Shown {
    process: Process,
    window: HWND,
    root: tempfile::TempDir,
}

fn show(width: f32, height: f32) -> Shown {
    // SAFETY: UI Automation bounds and captures are both physical on this thread.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let root = tempfile::tempdir().unwrap();
    let process = Process(
        Command::new(std::env::current_exe().expect("current test executable"))
            .args([
                "--ignored",
                "--exact",
                "--nocapture",
                "--",
                "host::tests::tooltips::probe",
            ])
            .env(TEST_ROOT, root.path())
            .env(WIDTH, width.to_string())
            .env(HEIGHT, height.to_string())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .expect("launch tooltip probe process"),
    );
    let window = wait_for(PROBE, || process.windows(PROBE).first().copied());
    find_button(window, EDGE);
    Shown {
        process,
        window,
        root,
    }
}

impl Shown {
    fn activations(&self, label: &str) -> usize {
        fs::read(self.root.path().join(format!("{label}-activations"))).map_or(0, |log| log.len())
    }

    fn expect(&self, description: &str, counts: &[(&str, usize)]) {
        wait_for(description, || {
            counts
                .iter()
                .all(|&(label, count)| self.activations(label) == count)
                .then_some(())
        });
    }

    fn key(&self, key: usize) {
        press(self.window, key);
    }

    /// Posts a pointer move to a point in client coordinates.
    fn hover(&self, (x, y): (i32, i32)) {
        let position = ((y as u32 & 0xffff) << 16 | (x as u32 & 0xffff)) as isize;
        // SAFETY: Posts ordinary pointer input to this test's own window.
        assert_ne!(
            unsafe { PostMessageW(self.window, WM_MOUSEMOVE, 0, position) },
            0
        );
    }

    /// Posts the message Windows sends when another window takes the
    /// foreground.
    fn deactivate(&self) {
        // SAFETY: Posts an ordinary activation message to this test's own window.
        assert_ne!(unsafe { PostMessageW(self.window, WM_ACTIVATE, 0, 0) }, 0);
    }

    /// Moves the pointer to blank canvas, away from every control.
    fn away(&self) {
        let client = self.client();
        self.hover((client.right / 2, client.bottom * 2 / 3));
    }

    /// Waits for `text`'s tooltip and returns its bounds and how long after
    /// `since` it appeared.
    fn tooltip(&self, text: &str, since: Instant) -> (RECT, Duration) {
        wait_for_count(
            self.window,
            &format!("the tooltip {text:?}"),
            Some(text),
            UIA_ToolTipControlTypeId,
            1,
        );
        let elapsed = since.elapsed();
        (bounds(self.window, text, UIA_ToolTipControlTypeId), elapsed)
    }

    fn no_tooltip(&self, description: &str) {
        wait_for_count(
            self.window,
            &format!("no tooltip {description}"),
            None,
            UIA_ToolTipControlTypeId,
            0,
        );
    }

    /// Watches for `watch` and fails if any tooltip appears meanwhile.
    fn no_tooltip_for(&self, description: &str, watch: Duration) {
        let until = Instant::now() + watch;
        while Instant::now() < until {
            assert_eq!(
                present(self.window, None, UIA_ToolTipControlTypeId),
                0,
                "no tooltip {description}"
            );
            thread::sleep(Duration::from_millis(15));
        }
    }

    /// Watches for `watch` and fails if `text`'s tooltip closes meanwhile.
    fn keeps_tooltip(&self, text: &str, watch: Duration) {
        let until = Instant::now() + watch;
        while Instant::now() < until {
            assert_eq!(
                present(self.window, Some(text), UIA_ToolTipControlTypeId),
                1,
                "the tooltip {text:?} kept"
            );
            thread::sleep(Duration::from_millis(15));
        }
    }

    fn capture(&self) -> Capture {
        wait_for("a capture of the probe", || capture(self.window))
    }

    fn ring(&self, label: &str, control_type: UIA_CONTROLTYPE_ID) {
        let rect = bounds(self.window, label, control_type);
        wait_for(&format!("the focus indicator on {label}"), || {
            (count(&self.capture(), outset(rect, 5), FOCUS) > 30).then_some(())
        });
    }

    fn no_ring(&self) {
        wait_for("no focus indicator", || {
            (!self.capture().pixels.contains(&FOCUS)).then_some(())
        });
    }

    fn client(&self) -> RECT {
        let mut client = RECT::default();
        // SAFETY: Reads the client size of this test's own live window.
        assert_ne!(unsafe { GetClientRect(self.window, &mut client) }, 0);
        client
    }

    /// Physical pixels per logical pixel.
    fn scale(&self) -> f32 {
        // SAFETY: Reads the DPI of this test's own live window.
        unsafe { GetDpiForWindow(self.window) as f32 / 96. }
    }

    fn close(mut self) {
        close(self.window);
        assert!(self.process.exit().success());
    }
}

fn find_button(window: HWND, label: &str) -> RECT {
    bounds(window, label, UIA_ButtonControlTypeId)
}

fn segment(window: HWND, label: &str) -> RECT {
    bounds(window, label, UIA_RadioButtonControlTypeId)
}

/// Whether `tooltip` sits below `trigger`, clear of it and under its
/// middle: centered unless the window's edge moved it along.
fn below(trigger: RECT, tooltip: RECT) -> bool {
    let middle = (trigger.left + trigger.right) / 2;
    tooltip.top > trigger.bottom && (tooltip.left..=tooltip.right).contains(&middle)
}

#[test]
fn pointer_tooltips_open_after_resting_keep_out_of_the_way_and_close_on_input() {
    let shown = show(820., 420.);
    let window = shown.window;
    let refresh = find_button(window, REFRESH);

    // The pointer rests on an icon action: its name appears below it after
    // the pointer delay, without moving focus.
    let start = Instant::now();
    shown.hover(center(refresh));
    let (tip, elapsed) = shown.tooltip(REFRESH, start);
    assert!(elapsed >= POINTER_DELAY, "opened after {elapsed:?}");
    assert!(
        below(refresh, tip),
        "{:?} then {:?}",
        coordinates(refresh),
        coordinates(tip)
    );
    assert!(inside(shown.client(), tip));
    assert!(!focusable(window, REFRESH, UIA_ToolTipControlTypeId));
    shown.no_ring();

    // The pointer may cross the gap to the tooltip and rest there.
    let gap = (center(refresh).0, (refresh.bottom + tip.top) / 2);
    shown.hover(gap);
    shown.hover(center(tip));
    shown.keeps_tooltip(REFRESH, TRAVEL * 2);
    // Leaving both closes it at once.
    shown.away();
    shown.no_tooltip("after the pointer left");

    // Stopping in the gap closes an abandoned tooltip within the bound.
    shown.hover(center(refresh));
    shown.tooltip(REFRESH, Instant::now());
    let start = Instant::now();
    shown.hover(gap);
    shown.no_tooltip("after the pointer stopped in the gap");
    assert!(
        start.elapsed() >= TRAVEL,
        "closed after {:?}",
        start.elapsed()
    );

    // A press activates the action beneath once and closes the tooltip,
    // which stays closed while the pointer rests there.
    shown.hover(center(refresh));
    shown.tooltip(REFRESH, Instant::now());
    left_click(window, center(refresh));
    shown.expect("Refresh activated once", &[(REFRESH, 1)]);
    shown.no_tooltip("after the press");
    shown.no_tooltip_for(
        "while the pointer stays on the pressed action",
        POINTER_DELAY * 2,
    );

    // A press on the tooltip reaches the control beneath it.
    shown.away();
    let favorite = find_button(window, FAVORITE);
    shown.hover(center(favorite));
    let (tip, _) = shown.tooltip(FAVORITE, Instant::now());
    assert!(inside(
        bounds(window, BEHIND, UIA_ListItemControlTypeId),
        RECT {
            left: center(tip).0,
            top: center(tip).1,
            right: center(tip).0 + 1,
            bottom: center(tip).1 + 1,
        }
    ));
    shown.hover(center(tip));
    shown.keeps_tooltip(FAVORITE, TRAVEL);
    left_click(window, center(tip));
    shown.no_tooltip("after a press on the tooltip");
    shown.expect(
        "the press reached the row beneath",
        &[(REFRESH, 1), (FAVORITE, 0), (BEHIND, 1)],
    );
    let plain = find_button(window, PLAIN);

    // A labelled action has no tooltip; an unavailable one explains itself,
    // and the explanation is in its description too.
    shown.hover(center(plain));
    shown.no_tooltip_for("over a labelled action", POINTER_DELAY * 2);
    let import = find_button(window, IMPORT);
    shown.hover(center(import));
    shown.tooltip(IMPORT_REASON, Instant::now());
    assert!(description(window, IMPORT, UIA_ButtonControlTypeId).contains(IMPORT_REASON));
    // An explained blocked icon action shows its name and reason.
    let delete = find_button(window, DELETE);
    shown.hover(center(delete));
    let both = format!("{DELETE} {DELETE_REASON}");
    shown.tooltip(&both, Instant::now());
    assert!(description(window, DELETE, UIA_ButtonControlTypeId).contains(DELETE_REASON));

    // Pointer focus never opens a keyboard tooltip: a press focuses the
    // blocked action, which runs nothing and shows no indicator.
    left_click(window, center(delete));
    shown.no_tooltip("after pressing the blocked action");
    shown.no_tooltip_for("on pointer focus", POINTER_DELAY * 2);
    shown.no_ring();

    // No hint covers the menu its button opened, even when the pointer
    // returns to the button.
    shown.away();
    let more = find_button(window, MORE);
    shown.hover(center(more));
    shown.tooltip(MORE, Instant::now());
    left_click(window, center(more));
    wait_for_count(
        window,
        "the menu open",
        Some(MORE_MENU),
        UIA_MenuControlTypeId,
        1,
    );
    shown.no_tooltip("after opening the menu");
    shown.away();
    shown.hover(center(more));
    shown.no_tooltip_for("over the button of the open menu", POINTER_DELAY * 2);
    shown.key(ESCAPE);
    wait_for_count(
        window,
        "the menu closed",
        Some(MORE_MENU),
        UIA_MenuControlTypeId,
        0,
    );

    // A wheel turn closes the tooltip.
    shown.away();
    shown.hover(center(refresh));
    shown.tooltip(REFRESH, Instant::now());
    wheel(window, center(refresh));
    shown.no_tooltip("after a wheel turn");

    // A trigger that is no longer drawn takes its tooltip with it, though
    // no input follows. The pointer rests where it was: the action that
    // moves under it gets its own hint, and when the first action returns
    // there, its hint waits for a fresh delay instead of reappearing.
    shown.away();
    shown.hover(center(refresh));
    shown.tooltip(REFRESH, Instant::now());
    invoke_ready_button(window, TOGGLE);
    wait_for_count(
        window,
        "Refresh removed",
        Some(REFRESH),
        UIA_ButtonControlTypeId,
        0,
    );
    shown.no_tooltip("after its action was removed");
    assert!(inside(find_button(window, FAVORITE), outset(refresh, -4)));
    shown.tooltip(FAVORITE, Instant::now());
    let returned = Instant::now();
    invoke_ready_button(window, TOGGLE);
    let (_, elapsed) = shown.tooltip(REFRESH, returned);
    assert!(elapsed >= POINTER_DELAY, "reopened after {elapsed:?}");
    assert_eq!(present(window, None, UIA_ToolTipControlTypeId), 1);

    shown.expect(
        "only the pressed action ran",
        &[
            (REFRESH, 1),
            (FAVORITE, 0),
            (DELETE, 0),
            (IMPORT, 0),
            (PLAIN, 0),
            (BEHIND, 1),
        ],
    );
    shown.close();
}

#[test]
fn keyboard_tooltips_follow_navigation_focus_and_let_escape_through() {
    let shown = show(820., 420.);
    let window = shown.window;

    // Tab focuses the first action: its name appears after the keyboard
    // delay while focus stays on the action.
    let start = Instant::now();
    shown.key(TAB);
    let (tip, elapsed) = shown.tooltip(REFRESH, start);
    assert!(elapsed >= KEYBOARD_DELAY, "opened after {elapsed:?}");
    assert!(below(find_button(window, REFRESH), tip));
    shown.ring(REFRESH, UIA_ButtonControlTypeId);

    // Escape closes the tooltip and still reaches the window; it does not
    // return while focus stays.
    shown.key(ESCAPE);
    shown.no_tooltip("after Escape");
    shown.expect("Escape reached the window", &[(ESCAPE_SEEN, 1)]);
    shown.no_tooltip_for("while focus stays after Escape", KEYBOARD_DELAY * 2);
    shown.ring(REFRESH, UIA_ButtonControlTypeId);

    // Moving focus shows the next action's tooltip, never two at once.
    shown.key(TAB);
    shown.tooltip(FAVORITE, Instant::now());
    assert_eq!(present(window, None, UIA_ToolTipControlTypeId), 1);
    // Activating closes it; the toggle ran once.
    shown.key(SPACE);
    shown.no_tooltip("after Space");
    shown.expect("Favorite toggled once", &[(FAVORITE, 1)]);

    // The blocked action is reachable and explains itself; the unavailable
    // text action is skipped.
    shown.key(TAB);
    shown.tooltip(&format!("{DELETE} {DELETE_REASON}"), Instant::now());
    shown.key(TAB);
    shown.tooltip(MORE, Instant::now());
    shown.ring(MORE, UIA_ButtonControlTypeId);

    // No hint over the menu the button opened; Escape closes the menu and
    // returning focus is a fresh focus.
    shown.key(ENTER);
    wait_for_count(
        window,
        "the menu open",
        Some(MORE_MENU),
        UIA_MenuControlTypeId,
        1,
    );
    shown.no_tooltip_for("while the menu is open", KEYBOARD_DELAY * 2);
    shown.key(ESCAPE);
    wait_for_count(
        window,
        "the menu closed",
        Some(MORE_MENU),
        UIA_MenuControlTypeId,
        0,
    );
    shown.tooltip(MORE, Instant::now());

    // Arrow keys within icon segments move the tooltip with the choice.
    // Plain action, Toggle refresh and the row come first.
    for _ in 0..4 {
        shown.key(TAB);
    }
    shown.tooltip(VIEWS[0], Instant::now());
    shown.ring(VIEWS[0], UIA_RadioButtonControlTypeId);
    shown.key(RIGHT);
    shown.tooltip(VIEWS[1], Instant::now());
    assert_eq!(present(window, None, UIA_ToolTipControlTypeId), 1);
    shown.ring(VIEWS[1], UIA_RadioButtonControlTypeId);

    // Resizing the window closes the tooltip while focus stays. A keyboard
    // tooltip ignores the pointer move Windows may send after a resize.
    let mut moved = outer_bounds(window);
    moved.right += 40;
    move_for_test(window, moved);
    shown.no_tooltip("after a resize");
    shown.no_tooltip_for("while focus stays after the resize", KEYBOARD_DELAY * 2);

    // A press elsewhere closes a keyboard tooltip.
    shown.key(TAB);
    shown.tooltip(&format!("{EDGE} {EDGE_REASON}"), Instant::now());
    let segment = segment(window, VIEWS[1]);
    left_click(window, (segment.right + 200, segment.bottom + 40));
    shown.no_tooltip("after a press elsewhere");

    shown.expect(
        "nothing else ran",
        &[
            (REFRESH, 0),
            (FAVORITE, 1),
            (DELETE, 0),
            ("Rescan", 0),
            (ESCAPE_SEEN, 1),
        ],
    );
    shown.close();
}

#[test]
fn tooltips_stay_inside_a_small_window_and_wrap_long_text() {
    let shown = show(360., 300.);
    let window = shown.window;
    let scale = shown.scale();
    let edge = find_button(window, EDGE);
    shown.hover(center(edge));
    let text = format!("{EDGE} {EDGE_REASON}");
    let (tip, _) = shown.tooltip(&text, Instant::now());
    let client = shown.client();
    let margin = (8. * scale).floor() as i32 - 1;
    assert!(
        inside(
            RECT {
                left: client.left + margin,
                top: client.top + margin,
                right: client.right - margin,
                bottom: client.bottom - margin,
            },
            tip
        ),
        "{:?} inside {:?}",
        coordinates(tip),
        coordinates(client)
    );
    // No room below the corner action: it opens above.
    assert!(
        tip.bottom < edge.top,
        "{:?} then {:?}",
        coordinates(edge),
        coordinates(tip)
    );
    // The text wraps at the reference width instead of growing past it.
    let width = (tip.right - tip.left) as f32 / scale;
    let height = (tip.bottom - tip.top) as f32 / scale;
    assert!(width <= 281., "{width} wide");
    assert!(height > 40., "{height} high: one line");
    shown.close();
}

#[test]
#[ignore = "needs an idle or dedicated interactive desktop"]
fn a_tooltip_closes_when_its_window_is_deactivated() {
    let shown = show(820., 420.);
    let window = shown.window;
    // Opened from the test, the probe takes the foreground on an idle
    // desktop; a window shown while inactive is not deactivated later.
    in_foreground(window);
    shown.hover(center(find_button(window, REFRESH)));
    shown.tooltip(REFRESH, Instant::now());
    shown.deactivate();
    shown.no_tooltip("after the window was deactivated");
    shown.close();
}
