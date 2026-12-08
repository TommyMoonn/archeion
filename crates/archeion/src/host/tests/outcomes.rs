//! Terminal, empty, refresh-failure and operation outcomes with held native
//! operations (CMP-030–CMP-034, COPY-012–COPY-016, FE-020, STATE-032–
//! STATE-044, STATE-047, STATE-048, STATE-053).
//!
//! A probe process composes a Library whose required result is its book
//! count, a long-running import with measured progress, a conflicting
//! Refresh action and an unrelated action. Every request stops at a barrier
//! until the test releases it with the result it chooses, so the test holds
//! each state and inspects it through UI Automation and the rendered pixels.
//!
//! Like the tooltip probes, the transient notice's hover step uses posted
//! pointer input, so the real pointer must stay outside the probe window.

use std::time::Duration as Span;

use gpui::{
    AppContext, BorrowAppContext, Context, FocusHandle, InteractiveElement, IntoElement,
    ParentElement, Render, Styled, Task, Window, WindowBounds, WindowOptions, div, px, size,
};
use ui::{
    Availability, ButtonVariant, Control, Density, Expiry, FocusModality, IconRole, Operation,
    Progress, Readiness, Scoped, Scroll, Stage, Tone, Typography,
};
use windows::Win32::UI::Accessibility::{
    Assertive, IUIAutomationRangeValuePattern, Polite, TreeScope_Descendants,
    UIA_ButtonControlTypeId, UIA_GroupControlTypeId, UIA_LiveSettingPropertyId, UIA_NamePropertyId,
    UIA_ProgressBarControlTypeId, UIA_RangeValuePatternId, UIA_StatusBarControlTypeId,
    UIA_TextControlTypeId,
};
use windows::{Win32::System::Variant::VARIANT, core::BSTR};
use windows_sys::Win32::{
    Foundation::RECT, Graphics::Gdi::ClientToScreen, UI::WindowsAndMessaging::SWP_NOMOVE,
};

use super::{
    accessibility::click,
    appearance::{Capture, capture},
    choices::{bounds, enabled, find, pointer},
    controls::probe_theme,
    loading::pixels,
    menus::{inside, present, wait_for_count, with_automation},
    *,
};

const PROBE: &str = "Archeion outcomes probe";
const LIBRARY: &str = "Library";
const REFRESH: &str = "Refresh";
const IMPORT: &str = "Import books";
const OTHER: &str = "Unrelated";
const RETRY: &str = "Retry";
const RETRY_REFRESH: &str = "Retry refresh";
const CANCEL: &str = "Cancel";
const DONE: &str = "Done";
const FAILED: &str = "Couldn't open the Library";
const FAILED_GUIDANCE: &str = "The archive folder could not be read. Check that the drive is \
    connected and that Archeion can read the folder, then try again. Your books and reading \
    records have not been changed.";
const EMPTY: &str = "No books yet";
const REFRESH_FAILED: &str = "Couldn't refresh the Library";
const REFRESHED: &str = "Library refreshed";
const IMPORTING: &str = "Importing books";
/// How long the refreshed notice stays without a pause.
const TRANSIENT: Span = Span::from_millis(2000);
/// Answers F12 with an incremented count, so the test knows the probe has
/// handled everything queued before it.
const ECHO: &str = "Echo";
const FOCUS_OTHER: &str = "Focus on Unrelated";
const SHOW_BOOKS: &str = "Show books";
const FOCUS_ACTION: &str = "Focus on Show books";
const TAB: usize = 0x09;
const F11: usize = 0x7a;
const F12: usize = 0x7b;
const TOTAL: u64 = 5;

type Books = Scoped<(), u64, ()>;
type Activate = dyn Fn(&mut Probe, &mut Context<Probe>);

struct Import {
    done: u64,
    total: Option<u64>,
    /// The user asked to stop; the import has not confirmed it yet.
    stopping: bool,
    outcome: Option<(Tone, String)>,
    _task: Task<()>,
}

struct Probe {
    root: FocusHandle,
    library: FocusHandle,
    /// Refresh, Import, Unrelated, Retry, Retry refresh, Cancel, Done, Show
    /// books.
    buttons: [FocusHandle; 8],
    modality: FocusModality,
    scroll: Scroll,
    requests: usize,
    books: Books,
    /// A refresh retried after a failure; its success is confirmed once.
    confirm: bool,
    refreshed: Option<Expiry>,
    /// Offered to the refresh failure, which must not expire.
    persistent: Expiry,
    /// The refresh failure was dismissed by its expiry.
    expired: bool,
    import: Option<Import>,
    others: usize,
    echoes: usize,
}

fn root() -> PathBuf {
    PathBuf::from(std::env::var_os(TEST_ROOT).unwrap())
}

/// Waits at `hold-<name>` and returns what the test wrote to
/// `result-<name>`: a count, or `fail`.
fn held(name: &str) -> Result<u64, ()> {
    if let Err(error) = wait_for_job(name) {
        panic!("{name}: {error}");
    }
    let result = fs::read_to_string(root().join(format!("result-{name}"))).unwrap_or_default();
    result.trim().parse().map_err(|_| ())
}

impl Probe {
    fn load(&mut self, cx: &mut Context<Self>) {
        self.requests += 1;
        let request = format!("library-{}", self.requests);
        let work = cx.background_spawn(async move { held(&request) });
        self.books.load((), work, |probe| &mut probe.books, cx);
    }

    fn import(&mut self, cx: &mut Context<Self>) {
        let task = cx.spawn(async move |probe, cx| {
            let executor = cx.background_executor().clone();
            let step = move |name: String| executor.spawn(async move { held(&name) });
            let total = step("import-scan".into()).await.unwrap_or(TOTAL);
            let update = |cx: &mut gpui::AsyncApp, change: &dyn Fn(&mut Import)| {
                probe
                    .update(cx, |probe, cx| {
                        if let Some(import) = &mut probe.import {
                            change(import);
                        }
                        cx.notify();
                    })
                    .ok();
            };
            update(cx, &|import| import.total = Some(total));
            for book in 1..=total {
                // The book in progress finishes before a stop takes effect.
                step(format!("import-{book}")).await.ok();
                let stopping = probe
                    .update(cx, |probe, _| {
                        probe.import.as_ref().is_some_and(|import| import.stopping)
                    })
                    .unwrap_or(true);
                update(cx, &|import| import.done = book);
                if stopping && book < total {
                    update(cx, &|import| {
                        import.outcome = Some((
                            Tone::Warning,
                            format!(
                                "Import stopped. {book} of {total} books imported; {} not imported.",
                                total - book
                            ),
                        ))
                    });
                    return;
                }
            }
            update(cx, &|import| {
                import.outcome = Some((Tone::Success, format!("Imported {total} books.")))
            });
        });
        self.import = Some(Import {
            done: 0,
            total: None,
            stopping: false,
            outcome: None,
            _task: task,
        });
        cx.notify();
    }
}

impl Render for Probe {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.global::<ui::Theme>().clone();
        let modality = self.modality.clone();
        let entity = cx.entity();
        let readiness = self.books.readiness();
        let refreshing = matches!(&readiness, Readiness::Ready(current) if current.refreshing);
        let importing = self
            .import
            .as_ref()
            .is_some_and(|import| import.outcome.is_none());
        // A retried refresh that succeeded is confirmed once, briefly.
        if self.confirm
            && let Readiness::Ready(current) = &readiness
            && !current.refreshing
        {
            self.confirm = false;
            if current.refresh_failed.is_none() {
                let probe = entity.downgrade();
                self.refreshed = Some(Expiry::new(
                    TRANSIENT,
                    move |_, cx| {
                        probe
                            .update(cx, |probe, cx| {
                                probe.refreshed = None;
                                cx.notify();
                            })
                            .ok();
                    },
                    cx,
                ));
            }
        }
        let button = |label: &'static str,
                      focus: &FocusHandle,
                      availability: Availability,
                      activate: Box<Activate>| {
            let entity = entity.clone();
            ui::button(
                Control {
                    id: label,
                    label: label.into(),
                    description: None,
                    focus,
                    availability,
                },
                ButtonVariant::Secondary,
                &theme,
                &modality,
                window,
                move |_, cx| entity.update(cx, |probe, cx| activate(probe, cx)),
            )
            .into_any_element()
        };
        let refresh = button(
            REFRESH,
            &self.buttons[0],
            if importing {
                // Refreshing would race the import's own writes.
                Availability::Unavailable("Unavailable while books are imported")
            } else if !matches!(&readiness, Readiness::Ready(current) if !current.refreshing) {
                Availability::Unavailable("The Library is not open")
            } else {
                Availability::Available
            },
            Box::new(|probe, cx| probe.load(cx)),
        );
        let import = button(
            IMPORT,
            &self.buttons[1],
            if self.import.is_some() {
                Availability::Unavailable("An import is in progress")
            } else {
                Availability::Available
            },
            Box::new(|probe, cx| probe.import(cx)),
        );
        let other = button(
            OTHER,
            &self.buttons[2],
            Availability::Available,
            Box::new(|probe, cx| {
                probe.others += 1;
                cx.notify();
            }),
        );

        let content = match &readiness {
            Readiness::Idle | Readiness::Pending => div().into_any_element(),
            Readiness::Failed(()) => ui::failure_state(
                "failure",
                FAILED,
                Some(FAILED_GUIDANCE.into()),
                vec![button(
                    RETRY,
                    &self.buttons[3],
                    Availability::Available,
                    Box::new(|probe, cx| probe.load(cx)),
                )],
                &self.scroll,
                &theme,
                &modality,
            )
            .into_any_element(),
            Readiness::Ready(current) if *current.value == 0 => ui::empty_state(
                "empty",
                EMPTY,
                Some("Add EPUB files to this archive to see them here.".into()),
                Some(IconRole::Library),
                Vec::new(),
                &self.scroll,
                &theme,
                &modality,
            )
            .into_any_element(),
            Readiness::Ready(current) => {
                gpui::text!(id = "books", format!("{} books", current.value)).into_any_element()
            }
        };
        let refresh_failed = match &readiness {
            Readiness::Ready(current) if current.refresh_failed.is_some() && !self.expired => {
                Some(ui::notice(
                    "refresh-failed",
                    Tone::Error,
                    REFRESH_FAILED,
                    Some("Showing the books from the last successful scan.".into()),
                    vec![button(
                        RETRY_REFRESH,
                        &self.buttons[4],
                        if refreshing {
                            Availability::Unavailable("Refreshing")
                        } else {
                            Availability::Available
                        },
                        Box::new(|probe, cx| {
                            probe.confirm = true;
                            probe.load(cx);
                        }),
                    )],
                    Some(&self.persistent),
                    &theme,
                ))
            }
            _ => None,
        };
        let refreshed = self.refreshed.as_ref().map(|expiry| {
            ui::notice(
                "refreshed",
                Tone::Success,
                REFRESHED,
                None,
                vec![button(
                    SHOW_BOOKS,
                    &self.buttons[7],
                    Availability::Available,
                    Box::new(|_, _| {}),
                )],
                Some(expiry),
                &theme,
            )
        });
        let pending = matches!(readiness, Readiness::Pending);
        let library = ui::loading(
            ui::region(div().id("library"), LIBRARY, &self.library, &modality)
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .gap_2()
                .children(refresh_failed)
                .children(refreshed)
                .child(div().flex_1().min_h_0().child(content)),
            &self.library,
            pending,
            LIBRARY,
            &theme,
            &modality,
        );

        let operation = self.import.as_ref().map(|import| {
            let stage = match &import.outcome {
                Some((tone, outcome)) => Stage::Settled(*tone, outcome.clone().into()),
                None if import.total.is_none() => Stage::Running("Finding books".into()),
                None => Stage::Running("Copying books".into()),
            };
            let action = if import.outcome.is_some() {
                button(
                    DONE,
                    &self.buttons[6],
                    Availability::Available,
                    Box::new(|probe, cx| {
                        probe.import = None;
                        cx.notify();
                    }),
                )
            } else {
                // The label stays; a stop is not confirmed until the book in
                // progress finishes.
                button(
                    CANCEL,
                    &self.buttons[5],
                    if import.stopping {
                        Availability::Unavailable("Stopping after the current book")
                    } else {
                        Availability::Available
                    },
                    Box::new(|probe, cx| {
                        if let Some(import) = &mut probe.import {
                            import.stopping = true;
                        }
                        cx.notify();
                    }),
                )
            };
            ui::operation(
                Operation {
                    id: "import",
                    name: IMPORTING.into(),
                    progress: match import.total {
                        Some(total) => Progress::Measured {
                            done: import.done,
                            total,
                            text: format!("{} of {total} books", import.done).into(),
                        },
                        None => Progress::Unknown,
                    },
                    stage,
                },
                vec![action],
                &theme,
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
                        // The host's keymap moves focus; the probe has none.
                        "tab" => {
                            window.focus_next(cx);
                            cx.stop_propagation();
                            return;
                        }
                        _ => return,
                    }
                    cx.notify();
                }),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(refresh)
                    .child(import)
                    .child(other),
            )
            .child(library)
            .children(operation)
            // Reports focus without needing the window in the foreground.
            .child(gpui::text!(
                id = "focus",
                if self.buttons[2].is_focused(window) {
                    FOCUS_OTHER
                } else if self.buttons[7].is_focused(window) {
                    FOCUS_ACTION
                } else {
                    "Focus elsewhere"
                }
            ))
            .child(gpui::text!(
                id = "echo",
                format!("{ECHO} {} {}", self.echoes, self.others)
            ))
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
                    size(px(800.), px(600.)),
                    cx,
                ))),
                ..Default::default()
            };
            cx.open_window(options, |window, cx| {
                window.set_window_title(PROBE);
                let root = cx.focus_handle().tab_stop(true);
                window.focus(&root, cx);
                cx.new(|cx| {
                    let weak: gpui::WeakEntity<Probe> = cx.entity().downgrade();
                    let persistent = Expiry::new(
                        TRANSIENT,
                        move |_, cx| {
                            weak.update(cx, |probe, cx| {
                                probe.expired = true;
                                cx.notify();
                            })
                            .ok();
                        },
                        cx,
                    );
                    let mut probe = Probe {
                        root,
                        library: cx.focus_handle(),
                        buttons: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
                        modality: FocusModality::default(),
                        scroll: Scroll::default(),
                        requests: 0,
                        books: Books::default(),
                        confirm: false,
                        refreshed: None,
                        persistent,
                        expired: false,
                        import: None,
                        others: 0,
                        echoes: 0,
                    };
                    probe.load(cx);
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
    others: usize,
}

impl Shown {
    fn hold(&self, request: &str) {
        fs::write(self.root.join(format!("hold-{request}")), []).unwrap();
    }

    fn started(&self, request: &str) {
        let marker = self.root.join(format!("{request}-started"));
        wait_for(&format!("{request} to start"), || {
            marker.exists().then_some(())
        });
    }

    /// Releases a held request with `result`: a count, or `fail`.
    fn release(&self, request: &str, result: &str) {
        fs::write(self.root.join(format!("result-{request}")), result).unwrap();
        fs::write(self.root.join(format!("resume-{request}")), []).unwrap();
    }

    /// Waits until the probe has handled everything queued before now.
    fn settle(&mut self) {
        self.echoes += 1;
        press(self.window, F12);
        self.wait_echo();
    }

    fn wait_echo(&self) {
        wait_for_count(
            self.window,
            "the probe's echo",
            Some(&format!("{ECHO} {} {}", self.echoes, self.others)),
            UIA_TextControlTypeId,
            1,
        );
    }

    fn count(
        &self,
        name: &str,
        control_type: windows::Win32::UI::Accessibility::UIA_CONTROLTYPE_ID,
    ) -> usize {
        present(self.window, Some(name), control_type)
    }

    fn texts(&self, name: &str) -> usize {
        self.count(name, UIA_TextControlTypeId)
    }

    fn indicators(&self) -> usize {
        present(self.window, None, UIA_ProgressBarControlTypeId)
    }

    fn region(&self) -> RECT {
        bounds(self.window, LIBRARY, UIA_GroupControlTypeId)
    }

    fn button(&self, label: &str) -> RECT {
        bounds(self.window, label, UIA_ButtonControlTypeId)
    }

    fn enabled(&self, label: &str) -> bool {
        enabled(self.window, label, UIA_ButtonControlTypeId)
    }

    fn capture(&self) -> Capture {
        wait_for("a capture of the probe", || capture(self.window))
    }

    /// The live setting of the first element named `name`.
    fn live(
        &self,
        name: &str,
        control_type: windows::Win32::UI::Accessibility::UIA_CONTROLTYPE_ID,
    ) -> i32 {
        // SAFETY: Reads a property of an element of the probe's window.
        find(self.window, name, control_type, |element| unsafe {
            let live = element
                .GetCurrentPropertyValue(UIA_LiveSettingPropertyId)
                .ok()?;
            i32::try_from(&live).ok()
        })
    }

    /// The bounds of the shortest element named `name`: a heading inside
    /// the state that carries the same name.
    fn heading(&self, name: &str) -> RECT {
        let mut origin = windows_sys::Win32::Foundation::POINT { x: 0, y: 0 };
        // SAFETY: Converts the client origin of this test's own live window.
        assert_ne!(unsafe { ClientToScreen(self.window, &mut origin) }, 0);
        let rect = with_automation(self.window, |automation, root| {
            // SAFETY: Queries the probe's own window on this thread.
            unsafe {
                let all = root
                    .FindAll(
                        TreeScope_Descendants,
                        &automation
                            .CreatePropertyCondition(
                                UIA_NamePropertyId,
                                &VARIANT::from(BSTR::from(name)),
                            )
                            .unwrap(),
                    )
                    .unwrap();
                (0..all.Length().unwrap())
                    .filter_map(|index| all.GetElement(index).ok()?.CurrentBoundingRectangle().ok())
                    .min_by_key(|rect| rect.bottom - rect.top)
                    .unwrap()
            }
        });
        RECT {
            left: rect.left - origin.x,
            top: rect.top - origin.y,
            right: rect.right - origin.x,
            bottom: rect.bottom - origin.y,
        }
    }

    fn range(&self) -> (f64, f64) {
        // SAFETY: Reads the range of the probe's progress indicator.
        find(
            self.window,
            IMPORTING,
            UIA_ProgressBarControlTypeId,
            |element| unsafe {
                let range: IUIAutomationRangeValuePattern =
                    element.GetCurrentPatternAs(UIA_RangeValuePatternId).ok()?;
                Some((range.CurrentValue().ok()?, range.CurrentMaximum().ok()?))
            },
        )
    }

    /// Resizes the window's frame to `width` by `height` physical pixels.
    fn resize(&self, width: i32, height: i32) {
        // SAFETY: Resizes this test's own window.
        unsafe {
            assert_ne!(
                SetWindowPos(
                    self.window,
                    null_mut(),
                    0,
                    0,
                    width,
                    height,
                    SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
                ),
                0
            );
        }
    }

    fn hover(&self, (x, y): (i32, i32)) {
        let position = ((y as u32 & 0xffff) << 16 | (x as u32 & 0xffff)) as isize;
        // SAFETY: Posts ordinary pointer input to this test's own window.
        assert_ne!(
            unsafe {
                PostMessageW(
                    self.window,
                    windows_sys::Win32::UI::WindowsAndMessaging::WM_MOUSEMOVE,
                    0,
                    position,
                )
            },
            0
        );
    }
}

fn middle(rect: RECT) -> (i32, i32) {
    ((rect.left + rect.right) / 2, (rect.top + rect.bottom) / 2)
}

fn show(root: &Path) -> Shown {
    fs::write(root.join("hold-library-1"), []).unwrap();
    // SAFETY: UI Automation bounds are physical on this thread.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let mut command = Command::new(std::env::current_exe().expect("current test executable"));
    command
        .args([
            "--ignored",
            "--exact",
            "--nocapture",
            "--",
            "host::tests::outcomes::probe",
        ])
        .env(TEST_ROOT, root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    let process = Process(command.spawn().expect("launch outcomes probe process"));
    let window = wait_for(PROBE, || process.windows(PROBE).first().copied());
    wait_for_count(
        window,
        "the echo",
        Some("Echo 0 0"),
        UIA_TextControlTypeId,
        1,
    );
    Shown {
        process,
        window,
        root: root.to_owned(),
        echoes: 0,
        others: 0,
    }
}

#[test]
fn outcomes_are_truthful_owned_once_and_keep_their_region() {
    let root = tempfile::tempdir().unwrap();
    let mut probe = show(root.path());
    probe.started("library-1");

    // Held response: the routine indicator, and neither an empty state, a
    // count nor a failure.
    wait_for_count(
        probe.window,
        "the Library indicator",
        Some(LIBRARY),
        UIA_ProgressBarControlTypeId,
        1,
    );
    assert_eq!(probe.texts(EMPTY), 0);
    assert_eq!(probe.texts(FAILED), 0);
    assert!(!probe.enabled(REFRESH));

    // The required result fails: the failure replaces the indicator in the
    // same region, centered there, never as empty, and is announced
    // assertively once.
    probe.release("library-1", "fail");
    probe.button(RETRY);
    assert_eq!(probe.indicators(), 0, "the failure ended the episode");
    assert_eq!(probe.texts(EMPTY), 0, "a failure is not empty");
    assert_eq!(probe.live(FAILED, UIA_TextControlTypeId), Assertive.0);
    // The alert and its heading carry the name; nothing else repeats it.
    assert_eq!(probe.texts(FAILED), 2);
    let region = probe.region();
    // The alert fills the region; its heading is the other element named
    // for the failure.
    let heading = probe.heading(FAILED);
    let alert = bounds(probe.window, FAILED, UIA_TextControlTypeId);
    assert_eq!(
        (alert.left, alert.top, alert.right, alert.bottom),
        (region.left, region.top, region.right, region.bottom),
        "the failure fills the Library"
    );
    let retry = probe.button(RETRY);
    let (region_x, region_y) = middle(region);
    assert!(
        (middle(heading).0 - region_x).abs() <= 2 && (middle(retry).0 - region_x).abs() <= 2,
        "failure centered horizontally: heading {:?} retry {:?} region {:?}",
        (heading.left, heading.right),
        (retry.left, retry.right),
        (region.left, region.right)
    );
    // The glyph above the heading shifts the heading-to-Retry midpoint by
    // half its height and gap (24 px), plus rounding.
    let block = (heading.top + retry.bottom) / 2;
    // SAFETY: Reads the DPI of this test's own live window.
    let tolerance = unsafe { GetDpiForWindow(probe.window) } as i32 * 26 / 96;
    assert!(
        (block - region_y).abs() <= tolerance,
        "failure centered vertically: {block} in {region:?}",
        region = (region.top, region.bottom)
    );
    assert!(inside(region, retry), "Retry inside the Library");

    // A narrow window wraps the guidance; Retry stays inside the region's
    // width and keyboard focus scrolls it into view (STATE-048).
    let frame = outer_bounds(probe.window);
    let (width, height) = (frame.right - frame.left, frame.bottom - frame.top);
    // SAFETY: Reads the DPI of this test's own live window.
    let dpi = unsafe { GetDpiForWindow(probe.window) } as i32;
    probe.resize(380 * dpi / 96, 420 * dpi / 96);
    wait_for("the narrow layout", || {
        (probe.region().right - probe.region().left < region.right - region.left).then_some(())
    });
    probe.settle();
    let narrow = probe.region();
    let retry = probe.button(RETRY);
    assert!(
        retry.left >= narrow.left && retry.right <= narrow.right,
        "Retry within the narrow width"
    );
    assert!(
        retry.bottom > narrow.bottom,
        "the wrapped failure overflows the short region"
    );
    for _ in 0..6 {
        if inside(narrow, probe.button(RETRY)) {
            break;
        }
        press(probe.window, TAB);
        probe.settle();
    }
    assert!(inside(narrow, probe.button(RETRY)), "Retry reachable");
    probe.resize(width, height);
    wait_for("the wide layout", || {
        (probe.region().right - probe.region().left == region.right - region.left).then_some(())
    });

    // Retry clears the failure and waits again, with no provisional empty
    // state (STATE-040).
    probe.hold("library-2");
    click(probe.window, RETRY);
    probe.started("library-2");
    wait_for_count(
        probe.window,
        "the retry indicator",
        Some(LIBRARY),
        UIA_ProgressBarControlTypeId,
        1,
    );
    assert_eq!(probe.texts(FAILED), 0);
    assert_eq!(probe.texts(EMPTY), 0);

    // A legitimate zero is an empty state, not a failure.
    probe.release("library-2", "0");
    wait_for_count(probe.window, EMPTY, Some(EMPTY), UIA_TextControlTypeId, 1);
    assert_eq!(probe.indicators(), 0);
    assert_eq!(probe.texts(FAILED), 0);

    // A refresh keeps the accepted result and shows no routine indicator.
    probe.hold("library-3");
    click(probe.window, REFRESH);
    probe.started("library-3");
    probe.settle();
    assert_eq!(probe.texts(EMPTY), 1);
    assert_eq!(probe.indicators(), 0);
    assert!(!probe.enabled(REFRESH), "no repeated refresh");
    probe.release("library-3", "3");
    wait_for_count(
        probe.window,
        "3 books",
        Some("3 books"),
        UIA_TextControlTypeId,
        1,
    );

    // A failed refresh keeps the books beside one error notice with its
    // own retry (STATE-037, STATE-039).
    probe.hold("library-4");
    click(probe.window, REFRESH);
    probe.started("library-4");
    probe.release("library-4", "fail");
    wait_for_count(
        probe.window,
        REFRESH_FAILED,
        Some(REFRESH_FAILED),
        UIA_TextControlTypeId,
        1,
    );
    assert_eq!(probe.texts("3 books"), 1, "the accepted books stay");
    assert_eq!(probe.texts(FAILED), 0, "not an initial failure");
    assert_eq!(
        probe.live(REFRESH_FAILED, UIA_TextControlTypeId),
        Assertive.0
    );
    assert_eq!(probe.indicators(), 0);
    // An error never dismisses itself, even when offered an expiry.
    thread::sleep(TRANSIENT + Span::from_millis(500));
    assert_eq!(probe.texts(REFRESH_FAILED), 1, "the error stays");

    // Retrying it keeps the notice until the result is known, then the
    // success reconciles the failure with a brief confirmation.
    probe.hold("library-5");
    click(probe.window, RETRY_REFRESH);
    probe.started("library-5");
    probe.settle();
    assert!(!probe.enabled(RETRY_REFRESH), "no repeated retry");
    probe.release("library-5", "4");
    // The confirmation stays while the pointer is over it (CMP-034).
    wait_for_count(
        probe.window,
        REFRESHED,
        Some(REFRESHED),
        UIA_StatusBarControlTypeId,
        1,
    );
    let appeared = Instant::now();
    // A press on the notice leaves focus where it was.
    click(probe.window, OTHER);
    probe.others += 1;
    probe.wait_echo();
    assert_eq!(probe.texts(FOCUS_OTHER), 1);
    let notice = middle(bounds(probe.window, REFRESHED, UIA_StatusBarControlTypeId));
    probe.hover(notice);
    pointer(probe.window, &[notice]);
    probe.settle();
    assert_eq!(probe.texts(FOCUS_OTHER), 1, "the notice took focus");
    // Keyboard input (the echo) suspends hover until the pointer moves.
    probe.hover((notice.0 + 2, notice.1));
    assert_eq!(probe.texts("4 books"), 1);
    assert_eq!(probe.texts(REFRESH_FAILED), 0, "the failure is cleared");
    assert_eq!(
        probe.live(REFRESHED, UIA_StatusBarControlTypeId),
        Polite.0,
        "success is polite"
    );
    thread::sleep(
        (appeared + TRANSIENT + Span::from_millis(500)).saturating_duration_since(Instant::now()),
    );
    assert_eq!(
        probe.count(REFRESHED, UIA_StatusBarControlTypeId),
        1,
        "paused"
    );
    // Focus on its action keeps it after the pointer leaves; once focus
    // leaves too, it goes on its own.
    press(probe.window, TAB);
    probe.settle();
    assert_eq!(probe.texts(FOCUS_ACTION), 1, "focus on the notice's action");
    probe.hover((2, 2));
    thread::sleep(TRANSIENT + Span::from_millis(500));
    assert_eq!(
        probe.count(REFRESHED, UIA_StatusBarControlTypeId),
        1,
        "paused by focus"
    );
    press(probe.window, TAB);
    probe.settle();
    assert_eq!(probe.texts(FOCUS_ACTION), 0, "focus left the notice");
    let left = Instant::now();
    wait_for_count(
        probe.window,
        "the confirmation to leave",
        Some(REFRESHED),
        UIA_StatusBarControlTypeId,
        0,
    );
    assert!(left.elapsed() <= TRANSIENT + Span::from_millis(800));

    // An import: one operation region with indeterminate progress until a
    // total is measured. Refresh conflicts with it; unrelated work does
    // not. No routine indicator competes with it.
    probe.hold("import-scan");
    for book in 1..=TOTAL {
        probe.hold(&format!("import-{book}"));
    }
    click(probe.window, IMPORT);
    probe.started("import-scan");
    wait_for_count(
        probe.window,
        IMPORTING,
        Some(IMPORTING),
        UIA_ProgressBarControlTypeId,
        1,
    );
    assert_eq!(probe.indicators(), 1);
    assert_eq!(probe.count("Finding books", UIA_StatusBarControlTypeId), 1);
    assert!(!probe.enabled(REFRESH), "conflicting action unavailable");
    assert!(probe.enabled(OTHER), "unrelated action usable");
    click(probe.window, OTHER);
    probe.others += 1;
    probe.settle();
    let operation = bounds(probe.window, IMPORTING, UIA_GroupControlTypeId);
    let track = bounds(probe.window, IMPORTING, UIA_ProgressBarControlTypeId);
    // Indeterminate progress stands still without motion and sweeps with it.
    let still = probe.capture();
    thread::sleep(Span::from_millis(250));
    assert_eq!(pixels(&probe.capture(), track), pixels(&still, track));
    press(probe.window, F11);
    probe.settle();
    let sweeping = probe.capture();
    wait_for("the indeterminate segment to move", || {
        (pixels(&probe.capture(), track) != pixels(&sweeping, track)).then_some(())
    });
    press(probe.window, F11);
    probe.settle();

    // Measured progress: the value and its text follow the books done.
    probe.release("import-scan", &TOTAL.to_string());
    wait_for_count(
        probe.window,
        "Copying books",
        Some("Copying books"),
        UIA_StatusBarControlTypeId,
        1,
    );
    probe.release("import-1", "1");
    probe.release("import-2", "1");
    wait_for("two books imported", || {
        (probe.range() == (2., TOTAL as f64)).then_some(())
    });
    probe.started("import-3");

    // Cancelling while a book is in progress: the request is not reported
    // as cancelled until the import confirms it.
    click(probe.window, CANCEL);
    wait_for("Cancel to become unavailable", || {
        (!probe.enabled(CANCEL)).then_some(())
    });
    assert_eq!(probe.count("Copying books", UIA_StatusBarControlTypeId), 1);
    assert_eq!(probe.range(), (2., TOTAL as f64));
    probe.release("import-3", "1");
    let partial = "Import stopped. 3 of 5 books imported; 2 not imported.";
    wait_for_count(
        probe.window,
        partial,
        Some(partial),
        UIA_StatusBarControlTypeId,
        1,
    );
    // The partial outcome keeps the measured progress and the region keeps
    // its place and size.
    assert_eq!(probe.range(), (3., TOTAL as f64));
    assert_eq!(probe.live(partial, UIA_StatusBarControlTypeId), Polite.0);
    let settled = bounds(probe.window, IMPORTING, UIA_GroupControlTypeId);
    assert_eq!(
        (settled.left, settled.top, settled.right, settled.bottom),
        (
            operation.left,
            operation.top,
            operation.right,
            operation.bottom
        ),
        "the operation region keeps its geometry"
    );
    assert!(probe.enabled(REFRESH), "the conflict ended");
    assert_eq!(probe.indicators(), 1, "only the settled track remains");
    click(probe.window, DONE);
    wait_for_count(
        probe.window,
        "the operation to close",
        Some(IMPORTING),
        UIA_GroupControlTypeId,
        0,
    );

    close(probe.window);
    assert!(probe.process.exit().success());
}
