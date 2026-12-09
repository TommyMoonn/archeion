//! The window's one routine loading indicator with held native operations
//! (STATE-005–STATE-007, STATE-010, STATE-013–STATE-019, STATE-045,
//! STATE-046, STATE-053, ST-012).
//!
//! A probe process composes the owners a window has: the Library, whose
//! required result is two dependencies, a panel inside it, and a dialog
//! whose body waits for its own data. Every request stops at a barrier until
//! the test releases it, so the test holds episodes, completes them in
//! parts and inspects every visible indicator through UI Automation and the
//! rendered pixels.

use std::rc::Rc;

use gpui::{
    AppContext, BorrowAppContext, Context, FocusHandle, InteractiveElement, IntoElement,
    ParentElement, Render, Role, StatefulInteractiveElement, Styled, Window, WindowBounds,
    WindowOptions, div, px, size,
};
use ui::{
    Availability, ButtonVariant, Control, Density, Dialog, Dismiss, FocusModality, Readiness,
    Scoped, Typography,
};
use windows::Win32::UI::Accessibility::{
    UIA_ButtonControlTypeId, UIA_GroupControlTypeId, UIA_ProgressBarControlTypeId,
    UIA_TextControlTypeId,
};
use windows_sys::Win32::Foundation::RECT;

use super::{
    accessibility::click,
    appearance::{Capture, capture},
    choices::bounds,
    controls::probe_theme,
    menus::{present, wait_for_count},
    *,
};

const PROBE: &str = "Archeion loading probe";
const LIBRARY: &str = "Library";
const PANEL: &str = "Panel";
const DIALOG: &str = "Book details";
const DIALOG_BODY: &str = "Book details body";
const OPEN_PANEL: &str = "Open panel";
const OPEN_DIALOG: &str = "Open details";
const CANCEL: &str = "Cancel";
const READY: &str = "Library ready";
/// Answers F12 with an incremented count, so the test knows the probe has
/// handled everything queued before it.
const ECHO: &str = "Echo";
const F11: usize = 0x7a;
const F12: usize = 0x7b;
/// Longer than the shared delay: an indicator that has not appeared by then
/// will not appear for its wait.
const PAST_DELAY: Duration = Duration::from_millis(400);

type Data = Scoped<(), (), ()>;

#[derive(Clone, Copy)]
enum Dependency {
    Catalog,
    Shelf,
    Panel,
    Details,
}

impl Dependency {
    fn name(self) -> &'static str {
        match self {
            Self::Catalog => "catalog",
            Self::Shelf => "shelf",
            Self::Panel => "panel",
            Self::Details => "details",
        }
    }
}

struct Probe {
    root: FocusHandle,
    library: FocusHandle,
    panel: FocusHandle,
    details: FocusHandle,
    body: FocusHandle,
    buttons: [FocusHandle; 3],
    modality: FocusModality,
    requests: usize,
    catalog: Data,
    shelf: Data,
    panel_data: Data,
    details_data: Data,
    panel_open: bool,
    details_open: bool,
    echoes: usize,
}

impl Probe {
    /// Requests `dependency`; a held request waits at `hold-<name>-<n>`.
    fn load(&mut self, dependency: Dependency, cx: &mut Context<Self>) {
        self.requests += 1;
        let request = format!("{}-{}", dependency.name(), self.requests);
        let work = cx.background_spawn(async move {
            if wait_for_job(&request).unwrap_or(false) {
                marker(&format!("{request}-returned"));
            }
            Ok(())
        });
        let owner: fn(&mut Self) -> &mut Data = match dependency {
            Dependency::Catalog => |probe| &mut probe.catalog,
            Dependency::Shelf => |probe| &mut probe.shelf,
            Dependency::Panel => |probe| &mut probe.panel_data,
            Dependency::Details => |probe| &mut probe.details_data,
        };
        owner(self).load((), work, owner, cx);
    }
}

fn marker(name: &str) {
    let root = PathBuf::from(std::env::var_os(TEST_ROOT).unwrap());
    fs::write(root.join(name), []).unwrap();
}

fn pending(data: &Data) -> bool {
    matches!(data.readiness(), Readiness::Pending)
}

impl Render for Probe {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.global::<ui::Theme>().clone();
        let modality = self.modality.clone();
        let entity = cx.entity();
        let button = |label: &'static str, focus, activate: Box<dyn Fn(&mut gpui::App)>| {
            ui::button(
                Control {
                    id: label,
                    label: label.into(),
                    description: None,
                    focus,
                    availability: Availability::Available,
                },
                ButtonVariant::Secondary,
                &theme,
                &modality,
                window,
                move |_, cx| activate(cx),
            )
        };
        let open_panel = {
            let entity = entity.clone();
            button(
                OPEN_PANEL,
                &self.buttons[0],
                Box::new(move |cx| {
                    entity.update(cx, |probe, cx| {
                        probe.panel_open = true;
                        probe.load(Dependency::Panel, cx);
                    })
                }),
            )
        };
        let open_details = {
            let entity = entity.clone();
            button(
                OPEN_DIALOG,
                &self.buttons[1],
                Box::new(move |cx| {
                    entity.update(cx, |probe, cx| {
                        probe.details_open = true;
                        probe.load(Dependency::Details, cx);
                    })
                }),
            )
        };
        // The Library owns one wait for both of its dependencies.
        let library_pending = pending(&self.catalog) || pending(&self.shelf);
        let library_ready = matches!(self.catalog.readiness(), Readiness::Ready(_))
            && matches!(self.shelf.readiness(), Readiness::Ready(_));
        let panel = self.panel_open.then(|| {
            ui::loading(
                div()
                    .id("panel")
                    .role(Role::Group)
                    .aria_label(PANEL)
                    .w(px(220.))
                    .h_full()
                    .flex_none(),
                &self.panel,
                pending(&self.panel_data),
                PANEL,
                &theme,
                &modality,
            )
        });
        let library = ui::loading(
            ui::region(div().id("library"), LIBRARY, &self.library, &modality)
                .flex_1()
                .min_h_0()
                .flex()
                .child(
                    div()
                        .flex_1()
                        .children(library_ready.then(|| gpui::text!(id = "ready", READY))),
                )
                .children(panel),
            &self.library,
            library_pending,
            LIBRARY,
            &theme,
            &modality,
        );
        let details = self.details_open.then(|| {
            let close = {
                let entity = entity.clone();
                Rc::new(move |_: &mut Window, cx: &mut gpui::App| {
                    entity.update(cx, |probe, cx| {
                        probe.details_open = false;
                        probe.details_data.cancel();
                        cx.notify();
                    })
                })
            };
            let cancel = {
                let close = Rc::clone(&close);
                ui::button(
                    Control {
                        id: "cancel",
                        label: CANCEL.into(),
                        description: None,
                        focus: &self.buttons[2],
                        availability: Availability::Available,
                    },
                    ButtonVariant::Secondary,
                    &theme,
                    &modality,
                    window,
                    move |window, cx| close(window, cx),
                )
            };
            let body = ui::loading(
                div()
                    .id("details-body")
                    .role(Role::Group)
                    .aria_label(DIALOG_BODY)
                    .h(px(140.)),
                &self.body,
                pending(&self.details_data),
                DIALOG,
                &theme,
                &modality,
            );
            ui::dialog(
                Dialog {
                    id: "details",
                    title: DIALOG.into(),
                    description: None,
                    focus: &self.details,
                    initial: &self.buttons[2],
                    fallback: &self.library,
                    dismiss: Dismiss::Cancel(close),
                },
                body,
                vec![cancel.into_any_element()],
                &theme,
                &modality,
                window,
                cx,
            )
        });
        self.modality
            .track(div().id("probe"), &self.root)
            .size_full()
            .flex()
            .flex_col()
            .gap(theme.density.control_gap())
            .p(theme.density.content_inset())
            .bg(theme.colors.canvas)
            .text_color(theme.colors.text)
            .typography(ui::TypeRole::Body.style(), &theme)
            .on_key_down(
                cx.listener(|probe, event: &gpui::KeyDownEvent, window, cx| {
                    match event.keystroke.key.as_str() {
                        "f11" => {
                            cx.update_global::<ui::Theme, _>(|theme, _| {
                                theme.animate = !theme.animate
                            });
                            window.refresh();
                        }
                        "f12" => probe.echoes += 1,
                        _ => return,
                    }
                    cx.notify();
                }),
            )
            .child(div().flex().gap_2().child(open_panel).child(open_details))
            .child(library)
            .child(gpui::text!(id = "echo", format!("{ECHO} {}", self.echoes)))
            .children(details)
    }
}

#[test]
#[ignore = "child process entry point"]
fn probe() {
    configure_dpi().unwrap();
    gpui_platform::application()
        .with_assets(ui::Assets)
        .run(move |cx| {
            ui::register_fonts(cx).unwrap();
            cx.set_global(probe_theme(Density::Comfortable));
            cx.on_window_closed(|cx, _| cx.quit()).detach();
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(gpui::Bounds::centered(
                    None,
                    size(px(800.), px(480.)),
                    cx,
                ))),
                ..Default::default()
            };
            cx.open_window(options, |window, cx| {
                window.set_window_title(PROBE);
                let root = cx.focus_handle().tab_stop(true);
                window.focus(&root, cx);
                cx.new(|cx| {
                    let mut probe = Probe {
                        root,
                        library: cx.focus_handle(),
                        panel: cx.focus_handle(),
                        details: cx.focus_handle(),
                        body: cx.focus_handle(),
                        buttons: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
                        modality: FocusModality::default(),
                        requests: 0,
                        catalog: Data::default(),
                        shelf: Data::default(),
                        panel_data: Data::default(),
                        details_data: Data::default(),
                        panel_open: false,
                        details_open: false,
                        echoes: 0,
                    };
                    // Cold launch: the window's Library waits for both.
                    probe.load(Dependency::Catalog, cx);
                    probe.load(Dependency::Shelf, cx);
                    probe
                })
            })
            .unwrap();
        });
}

struct Shown {
    process: Process,
    window: HWND,
    root: PathBuf,
    echoes: usize,
}

impl Shown {
    fn hold_next(&self, request: &str) {
        fs::write(self.root.join(format!("hold-{request}")), []).unwrap();
    }

    fn started(&self, request: &str) -> Instant {
        let marker = self.root.join(format!("{request}-started"));
        wait_for(&format!("{request} to start"), || {
            marker.exists().then_some(())
        });
        Instant::now()
    }

    fn release(&self, request: &str) {
        fs::write(self.root.join(format!("resume-{request}")), []).unwrap();
    }

    /// Waits until a released request's background work has returned.
    fn returned(&self, request: &str) {
        let marker = self.root.join(format!("{request}-returned"));
        wait_for(&format!("{request} to return"), || {
            marker.exists().then_some(())
        });
    }

    /// Waits until the probe has handled everything queued before now.
    /// Keys never pass a blocking dialog, so this is only for when none is
    /// open.
    fn settle(&mut self) {
        self.echoes += 1;
        press(self.window, F12);
        wait_for_count(
            self.window,
            "the probe's echo",
            Some(&format!("{ECHO} {}", self.echoes)),
            UIA_TextControlTypeId,
            1,
        );
    }

    /// Lets the shared delay pass since `since`, the only way to see that an
    /// indicator does not appear.
    fn outlast_delay(&self, since: Instant) {
        thread::sleep((since + PAST_DELAY).saturating_duration_since(Instant::now()));
    }

    /// Watches the window until the shared delay has passed since `since`
    /// and finds no indicator at any point.
    fn never_indicates(&self, since: Instant) {
        while Instant::now() < since + PAST_DELAY {
            assert_eq!(self.indicators(), 0, "an indicator flashed");
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(self.indicators(), 0, "an indicator appeared late");
    }

    fn indicators(&self) -> usize {
        present(self.window, None, UIA_ProgressBarControlTypeId)
    }

    /// Waits until the window's only indicator is `name`'s and returns its
    /// bounds.
    fn indicator(&self, name: &str) -> RECT {
        wait_for_count(
            self.window,
            &format!("the indicator of {name}"),
            Some(name),
            UIA_ProgressBarControlTypeId,
            1,
        );
        assert_eq!(self.indicators(), 1, "indicators while {name} waits");
        bounds(self.window, name, UIA_ProgressBarControlTypeId)
    }

    fn owner(&self, name: &str) -> RECT {
        bounds(self.window, name, UIA_GroupControlTypeId)
    }

    fn capture(&self) -> Capture {
        wait_for("a capture of the probe", || capture(self.window))
    }
}

fn center(rect: RECT) -> (i32, i32) {
    ((rect.left + rect.right) / 2, (rect.top + rect.bottom) / 2)
}

/// The indicator is centered in its owner's bounds, to within the rounding
/// of physical pixels.
fn assert_centered(indicator: RECT, owner: RECT) {
    let (ix, iy) = center(indicator);
    let (ox, oy) = center(owner);
    assert!(
        (ix - ox).abs() <= 1 && (iy - oy).abs() <= 1,
        "indicator {:?} not centered in {:?}",
        (
            indicator.left,
            indicator.top,
            indicator.right,
            indicator.bottom
        ),
        (owner.left, owner.top, owner.right, owner.bottom)
    );
}

fn same(a: RECT, b: RECT) -> bool {
    (a.left, a.top, a.right, a.bottom) == (b.left, b.top, b.right, b.bottom)
}

/// The pixels of `area` in a capture.
pub(super) fn pixels(capture: &Capture, area: RECT) -> Vec<u32> {
    (area.top.max(0)..area.bottom.min(capture.height))
        .flat_map(|y| (area.left.max(0)..area.right.min(capture.width)).map(move |x| (x, y)))
        .map(|(x, y)| capture.pixel(x, y))
        .collect()
}

/// How many pixels of `area` stand out from the surface just left of it:
/// the glyph's ink, or nothing where no indicator is painted. A dialog's
/// shadow shades the surface gently; the glyph contrasts with it.
fn ink(capture: &Capture, area: RECT) -> usize {
    let surface = capture.pixel(area.left - 6, (area.top + area.bottom) / 2);
    let channel = |pixel: u32, shift: u32| ((pixel >> shift) & 0xff) as i32;
    pixels(capture, area)
        .into_iter()
        .filter(|&pixel| {
            [0, 8, 16]
                .into_iter()
                .any(|shift| (channel(pixel, shift) - channel(surface, shift)).abs() > 40)
        })
        .count()
}

fn show(root: &Path, held: &[&str]) -> Shown {
    for request in held {
        fs::write(root.join(format!("hold-{request}")), []).unwrap();
    }
    // SAFETY: UI Automation bounds are physical on this thread.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let mut command = Command::new(std::env::current_exe().expect("current test executable"));
    command
        .args([
            "--ignored",
            "--exact",
            "--nocapture",
            "--",
            "host::tests::loading::probe",
        ])
        .env(TEST_ROOT, root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    let process = Process(command.spawn().expect("launch loading probe process"));
    let window = wait_for(PROBE, || process.windows(PROBE).first().copied());
    wait_for_count(window, "the echo", Some("Echo 0"), UIA_TextControlTypeId, 1);
    Shown {
        process,
        window,
        root: root.to_owned(),
        echoes: 0,
    }
}

#[test]
fn one_routine_indicator_keeps_its_owner_and_anchor_through_each_episode() {
    let root = tempfile::tempdir().unwrap();
    let mut probe = show(
        root.path(),
        &["catalog-1", "shelf-2", "panel-3", "details-4"],
    );
    probe.started("catalog-1");
    probe.started("shelf-2");

    // Cold launch: one indicator, centered in the Library's bounds, with no
    // visible text; the Library withholds its content.
    let library = probe.indicator(LIBRARY);
    assert_centered(library, probe.owner(LIBRARY));
    assert_eq!(present(probe.window, Some(READY), UIA_TextControlTypeId), 0);

    // With motion off, the static glyph stands still where it shows.
    let first = probe.capture();
    assert!(ink(&first, library) > 0, "the static indicator is drawn");
    thread::sleep(Duration::from_millis(250));
    assert_eq!(pixels(&probe.capture(), library), pixels(&first, library));
    // With motion on, the same glyph turns at the same anchor.
    press(probe.window, F11);
    probe.settle();
    let turning = probe.capture();
    wait_for("the indicator to turn", || {
        (pixels(&probe.capture(), library) != pixels(&turning, library)).then_some(())
    });
    assert!(same(probe.indicator(LIBRARY), library));
    press(probe.window, F11);
    probe.settle();

    // A panel inside the Library starts waiting: it shows no indicator of
    // its own while the Library owns the wait.
    click(probe.window, OPEN_PANEL);
    let panel_started = probe.started("panel-3");
    probe.outlast_delay(panel_started);
    probe.settle();
    assert!(same(probe.indicator(LIBRARY), library));
    assert_eq!(
        present(probe.window, Some(PANEL), UIA_ProgressBarControlTypeId),
        0
    );

    // One of the Library's dependencies completes: the same indicator stays
    // in place, without restarting.
    probe.release("catalog-1");
    probe.settle();
    assert!(same(probe.indicator(LIBRARY), library));
    assert!(ink(&probe.capture(), library) > 0);

    // The Library is ready: its indicator ends with the episode and its
    // content appears. The panel, still waiting, starts its own episode in
    // its own region after the delay.
    probe.release("shelf-2");
    wait_for_count(probe.window, READY, Some(READY), UIA_TextControlTypeId, 1);
    let panel = probe.indicator(PANEL);
    assert_centered(panel, probe.owner(PANEL));
    assert_eq!(
        ink(&probe.capture(), library),
        0,
        "the Library indicator ended"
    );

    // A blocking dialog suppresses the panel's indicator at once; only the
    // dialog's own wait may show one, centered in its body.
    click(probe.window, OPEN_DIALOG);
    probe.started("details-4");
    wait_for_count(
        probe.window,
        "the panel indicator to hide",
        Some(PANEL),
        UIA_ProgressBarControlTypeId,
        0,
    );
    let details = probe.indicator(DIALOG);
    assert_centered(details, probe.owner(DIALOG_BODY));
    assert_eq!(
        ink(&probe.capture(), panel),
        0,
        "the panel indicator is hidden"
    );

    // Closing the dialog ends its episode and restores the panel's indicator
    // at its original anchor.
    click(probe.window, CANCEL);
    let restored = probe.indicator(PANEL);
    assert!(same(restored, panel));
    assert_eq!(
        present(probe.window, Some(DIALOG), UIA_ProgressBarControlTypeId),
        0
    );
    // The cancelled request never publishes or revives its indicator.
    probe.release("details-4");
    probe.returned("details-4");
    probe.settle();
    assert!(same(probe.indicator(PANEL), panel));

    // Fast work in a dialog over the waiting panel: details that resolve
    // well within the delay never show an indicator, and the dialog hides
    // the panel's for as long as it is open.
    probe.hold_next("details-5");
    click(probe.window, OPEN_DIALOG);
    // Released as soon as it starts, it ends well within the delay.
    let opened = probe.started("details-5");
    probe.release("details-5");
    wait_for_count(
        probe.window,
        "the panel indicator to hide",
        Some(PANEL),
        UIA_ProgressBarControlTypeId,
        0,
    );
    probe.never_indicates(opened);
    click(probe.window, CANCEL);
    // Keys reach the window again once the closed dialog is gone.
    wait_for_count(
        probe.window,
        "the details dialog to close",
        Some(CANCEL),
        UIA_ButtonControlTypeId,
        0,
    );
    assert!(same(probe.indicator(PANEL), panel));

    // The panel's data arrives: no indicator remains, and no timer revives
    // one later.
    probe.release("panel-3");
    wait_for_count(
        probe.window,
        "no indicator",
        None,
        UIA_ProgressBarControlTypeId,
        0,
    );
    probe.never_indicates(Instant::now());
    probe.settle();
    assert_eq!(probe.indicators(), 0);
    assert_eq!(ink(&probe.capture(), panel), 0);

    close(probe.window);
    assert!(probe.process.exit().success());
}
