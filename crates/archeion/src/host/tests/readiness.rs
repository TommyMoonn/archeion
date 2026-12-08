//! Scoped readiness of a representative destination with held completions
//! (ST-006 to ST-011, STATE-001 to STATE-005, STATE-011, STATE-020 to
//! STATE-029, STATE-050, STATE-053).
//!
//! A probe process composes Book Details the way its owner will (STATE §9,
//! "Book details and dialogs"): the selected book is the scope, and its
//! required data is the archive's actual reading record, read through
//! `domain::ReadingRecords` from a disposable archive. Every read stops at a
//! barrier after reading until the test releases it, so the test holds and
//! reorders completions and inspects each intermediate state through UI
//! Automation. The probe records the book each Open book activation targets.

use std::io;

use domain::reading_records::{ReadingRecord, ReadingRecords, ReadingStatus};
use gpui::{
    AppContext, Context, FocusHandle, InteractiveElement, IntoElement, ParentElement, Render, Role,
    StatefulInteractiveElement, Styled, Window, WindowBounds, WindowOptions, div, px, size,
};
use ui::{
    Availability, ButtonVariant, Control, Density, FocusModality, Readiness, Scoped, Typography,
};
use windows::Win32::UI::Accessibility::{UIA_ButtonControlTypeId, UIA_TextControlTypeId};

use super::{
    accessibility::click,
    choices::{bounds, enabled},
    controls::probe_theme,
    menus::{present, wait_for_count},
    *,
};

const PROBE: &str = "Archeion readiness probe";
const BOOKS: [&str; 3] = ["Novel", "Essay", "Damaged"];
const SHOW: [&str; 3] = ["Show Novel", "Show Essay", "Show Damaged"];
const REFRESH: &str = "Refresh";
const OPEN: &str = "Open book";
const NOT_STARTED: &str = "Not started";
const FINISHED: &str = "Finished";
const FAILED: &str = "Could not read this book's reading data.";
const REFRESH_FAILED: &str = "Could not refresh this book's reading data.";
/// Answers F12 with an incremented count, so the test knows the probe has
/// handled everything queued before it.
const ECHO: &str = "Echo";
const F12: usize = 0x7b;

type Details = Scoped<&'static str, Option<ReadingRecord>, io::ErrorKind>;

struct Probe {
    root: FocusHandle,
    focus: [FocusHandle; 5],
    modality: FocusModality,
    archive: PathBuf,
    requests: usize,
    details: Details,
    echoes: usize,
}

impl Probe {
    /// Book Details' required data: the book's reading record. No record is
    /// a valid result: the book has not been started.
    fn show(&mut self, book: &'static str, cx: &mut Context<Self>) {
        self.requests += 1;
        let request = format!("read-{}", self.requests);
        let archive = self.archive.clone();
        let ended = Ended(format!("{request}-ended"));
        let read = cx.background_spawn(async move {
            let record = ReadingRecords::open(&archive).and_then(|records| records.read(book));
            let _ = wait_for_job(&request);
            marker(&format!("{request}-returned"));
            record.map_err(|error| error.kind())
        });
        let read = async move {
            let _ended = ended;
            read.await
        };
        self.details
            .load(book, read, |probe: &mut Self| &mut probe.details, cx);
    }
}

fn marker(name: &str) {
    let root = PathBuf::from(std::env::var_os(TEST_ROOT).unwrap());
    fs::write(root.join(name), []).unwrap();
}

/// Marks the end of a request's work on the main thread: when it is
/// superseded and dropped, or when its result is about to publish, in the
/// same turn as the publication.
struct Ended(String);

impl Drop for Ended {
    fn drop(&mut self) {
        marker(&self.0);
    }
}

fn status(record: &Option<ReadingRecord>) -> &'static str {
    match record.as_ref().map(|record| record.status(None)) {
        None | Some(ReadingStatus::Unread | ReadingStatus::InProgress(_)) => NOT_STARTED,
        Some(ReadingStatus::Completed) => FINISHED,
    }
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
        let readiness = self.details.readiness();
        // Open book needs the current book's accepted data and targets the
        // book that data belongs to.
        let (target, shown, feedback) = match &readiness {
            Readiness::Ready(current) => (
                Some(*current.scope),
                Some(status(current.value)),
                current.refresh_failed.map(|_| REFRESH_FAILED),
            ),
            Readiness::Failed(_) => (None, None, Some(FAILED)),
            Readiness::Idle | Readiness::Pending => (None, None, None),
        };
        let open = ui::button(
            control(
                OPEN,
                &self.focus[4],
                match target {
                    Some(_) => Availability::Available,
                    None => Availability::Unavailable("This book's reading data is not available."),
                },
            ),
            ButtonVariant::Primary,
            &theme,
            &modality,
            window,
            {
                let entity = entity.clone();
                // Input can reach the last drawn frame after the scope has
                // changed: revalidate at execution (ST-010).
                move |_, cx| {
                    if let Readiness::Ready(current) = entity.read(cx).details.readiness() {
                        record_activation(&format!("open-{}", current.scope));
                    }
                }
            },
        );
        let selectors = BOOKS.into_iter().enumerate().map(|(index, book)| {
            let entity = entity.clone();
            ui::button(
                control(SHOW[index], &self.focus[index], Availability::Available),
                ButtonVariant::Secondary,
                &theme,
                &modality,
                window,
                move |_, cx| entity.update(cx, |probe, cx| probe.show(book, cx)),
            )
        });
        let refresh = {
            let entity = entity.clone();
            ui::button(
                control(REFRESH, &self.focus[3], Availability::Available),
                ButtonVariant::Secondary,
                &theme,
                &modality,
                window,
                move |_, cx| {
                    entity.update(cx, |probe, cx| {
                        if let Some(book) = probe.details.scope().copied() {
                            probe.show(book, cx);
                        }
                    })
                },
            )
        };
        let body = ui::TypeRole::Body.style();
        let line = gpui::rems(body.size.0 * body.line_height);
        // The heading names the requested book: that identity is known
        // before its data. Its status and actions wait for the data.
        let title = self.details.scope().copied().unwrap_or_default();
        self.modality
            .track(div().id("probe"), &self.root)
            .size_full()
            .flex()
            .flex_col()
            .gap(theme.density.control_gap())
            .p(theme.density.content_inset())
            .bg(theme.colors.canvas)
            .text_color(theme.colors.text)
            .typography(body, &theme)
            .on_key_down(cx.listener(|probe, event: &gpui::KeyDownEvent, _, cx| {
                if event.keystroke.key == "f12" {
                    probe.echoes += 1;
                    cx.notify();
                }
            }))
            .child(div().flex().gap_2().children(selectors).child(refresh))
            .child(
                div()
                    .id("book-title")
                    .role(Role::Heading)
                    .aria_level(2)
                    .aria_label(title)
                    .min_h(line)
                    .child(title),
            )
            .child(
                div()
                    .min_h(line)
                    .children(shown.map(|shown| gpui::text!(id = "reading-status", shown))),
            )
            .child(div().flex().child(open))
            .child(ui::status(
                "details-feedback",
                feedback.map(Into::into),
                &theme,
            ))
            .child(gpui::text!(id = "echo", format!("{ECHO} {}", self.echoes)))
    }
}

#[test]
#[ignore = "child process entry point"]
fn probe() {
    let archive = PathBuf::from(std::env::var_os(TEST_ROOT).unwrap()).join("archive");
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
                    size(px(640.), px(360.)),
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
                        focus: std::array::from_fn(|_| cx.focus_handle()),
                        modality: FocusModality::default(),
                        archive,
                        requests: 0,
                        details: Details::default(),
                        echoes: 0,
                    };
                    probe.show(BOOKS[0], cx);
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
    fn hold(&self, request: usize) {
        fs::write(self.root.join(format!("hold-read-{request}")), []).unwrap();
    }

    fn started(&self, request: usize) {
        let marker = self.root.join(format!("read-{request}-started"));
        wait_for(&format!("read {request} to start"), || {
            marker.exists().then_some(())
        });
    }

    /// Lets a held read finish and waits until its background work has
    /// returned and its work on the main thread has ended, so any
    /// publication it could make has happened.
    fn release(&self, request: usize) {
        fs::write(self.root.join(format!("resume-read-{request}")), []).unwrap();
        for stage in ["returned", "ended"] {
            let marker = self.root.join(format!("read-{request}-{stage}"));
            wait_for(&format!("read {request} {stage}"), || {
                marker.exists().then_some(())
            });
        }
    }

    /// Waits until the probe has handled everything queued before now,
    /// including any result that has returned.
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

    fn texts(&self, label: &str) -> usize {
        present(self.window, Some(label), UIA_TextControlTypeId)
    }

    fn status_text(&self, label: &str) -> usize {
        present(
            self.window,
            Some(label),
            windows::Win32::UI::Accessibility::UIA_StatusBarControlTypeId,
        )
    }

    /// The details show `title` and exactly the given status and failure,
    /// and Open book is available exactly when `status` is shown.
    fn expect(&self, title: &str, status: Option<&str>, failure: Option<&str>) {
        for book in BOOKS {
            let shown = usize::from(book == title);
            assert_eq!(self.texts(book), shown, "heading {book}");
        }
        for text in [NOT_STARTED, FINISHED] {
            let shown = usize::from(status == Some(text));
            assert_eq!(self.texts(text), shown, "status {text} for {title}");
        }
        for text in [FAILED, REFRESH_FAILED] {
            let shown = usize::from(failure == Some(text));
            assert_eq!(self.status_text(text), shown, "failure {text} for {title}");
        }
        assert_eq!(
            enabled(self.window, OPEN, UIA_ButtonControlTypeId),
            status.is_some(),
            "Open book for {title}"
        );
    }

    fn wait_for_status(&self, status: &str) {
        wait_for_count(self.window, status, Some(status), UIA_TextControlTypeId, 1);
    }

    fn opened(&self, book: &str) -> usize {
        fs::read(self.root.join(format!("open-{book}-activations"))).map_or(0, |log| log.len())
    }
}

fn show(root: &Path) -> Shown {
    // SAFETY: UI Automation bounds are physical on this thread.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let mut command = Command::new(std::env::current_exe().expect("current test executable"));
    command
        .args([
            "--ignored",
            "--exact",
            "--nocapture",
            "--",
            "host::tests::readiness::probe",
        ])
        .env(TEST_ROOT, root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    let process = Process(command.spawn().expect("launch readiness probe process"));
    let window = wait_for(PROBE, || process.windows(PROBE).first().copied());
    // The last element to lay out.
    wait_for_count(window, "the echo", Some("Echo 0"), UIA_TextControlTypeId, 1);
    Shown {
        process,
        window,
        root: root.to_owned(),
        echoes: 0,
    }
}

fn rect(rect: RECT) -> (i32, i32, i32, i32) {
    (rect.left, rect.top, rect.right, rect.bottom)
}

/// The one reading record file in the archive.
fn record_file(archive: &Path) -> PathBuf {
    let mut found = Vec::new();
    let mut pending = vec![archive.to_owned()];
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(directory).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                pending.push(path);
            } else if path
                .file_name()
                .and_then(OsStr::to_str)
                .is_some_and(|name| name.starts_with("reading-") && name.ends_with(".json"))
            {
                found.push(path);
            }
        }
    }
    assert_eq!(found.len(), 1, "{found:?}");
    found.remove(0)
}

#[test]
fn book_details_publish_only_the_current_books_resolved_reading_data() {
    let root = tempfile::tempdir().unwrap();
    let archive = root.path().join("archive");
    fs::create_dir(&archive).unwrap();
    let records = ReadingRecords::open(&archive).unwrap();
    // A damaged record: reading it fails.
    records.set_favorite("Damaged", true).unwrap();
    let damaged = record_file(&archive);
    fs::write(&damaged, b"{ damaged").unwrap();
    records.set_manual_completion("Essay", true).unwrap();

    // Cold open: the first book's data is held.
    let mut probe = show_held(root.path(), &[1, 2, 3]);
    probe.started(1);
    probe.expect("Novel", None, None);
    let open = rect(bounds(probe.window, OPEN, UIA_ButtonControlTypeId));

    // Read 1 found Novel unstarted. Novel is finished before the next read.
    records.set_manual_completion("Novel", true).unwrap();
    click(probe.window, SHOW[1]);
    probe.started(2);
    probe.expect("Essay", None, None);
    click(probe.window, SHOW[0]);
    probe.started(3);
    probe.expect("Novel", None, None);

    // Superseded results arrive first and out of order: neither the other
    // book's nor the same book's older result may publish.
    probe.release(2);
    probe.release(1);
    probe.settle();
    probe.expect("Novel", None, None);
    probe.release(3);
    probe.wait_for_status(FINISHED);
    probe.expect("Novel", Some(FINISHED), None);
    // The status arrives in reserved space: the action does not move.
    assert_eq!(
        rect(bounds(probe.window, OPEN, UIA_ButtonControlTypeId)),
        open
    );
    click(probe.window, OPEN);
    wait_for("Open book for Novel", || {
        (probe.opened("Novel") == 1).then_some(())
    });

    // A same-book refresh keeps the accepted data and its scoped action
    // until the replacement publishes.
    records.clear_progress("Novel").unwrap();
    probe.hold(4);
    click(probe.window, REFRESH);
    probe.started(4);
    probe.expect("Novel", Some(FINISHED), None);
    click(probe.window, OPEN);
    wait_for("Open book for Novel while refreshing", || {
        (probe.opened("Novel") == 2).then_some(())
    });
    probe.release(4);
    probe.wait_for_status(NOT_STARTED);
    probe.expect("Novel", Some(NOT_STARTED), None);

    // A failed required read is a failure, never an empty result, and
    // another book's data never stands in for it.
    probe.hold(5);
    click(probe.window, SHOW[2]);
    probe.started(5);
    probe.expect("Damaged", None, None);
    probe.release(5);
    wait_for_count(
        probe.window,
        FAILED,
        Some(FAILED),
        windows::Win32::UI::Accessibility::UIA_StatusBarControlTypeId,
        1,
    );
    probe.expect("Damaged", None, Some(FAILED));

    // A retry after repair resolves to the valid empty result: no record.
    fs::remove_file(&damaged).unwrap();
    probe.hold(6);
    click(probe.window, REFRESH);
    probe.started(6);
    probe.expect("Damaged", None, None);
    probe.release(6);
    probe.wait_for_status(NOT_STARTED);
    probe.expect("Damaged", Some(NOT_STARTED), None);

    // A failed refresh keeps the accepted data beside its failure.
    fs::write(&damaged, b"{ damaged").unwrap();
    probe.hold(7);
    click(probe.window, REFRESH);
    probe.started(7);
    probe.release(7);
    wait_for_count(
        probe.window,
        REFRESH_FAILED,
        Some(REFRESH_FAILED),
        windows::Win32::UI::Accessibility::UIA_StatusBarControlTypeId,
        1,
    );
    probe.expect("Damaged", Some(NOT_STARTED), Some(REFRESH_FAILED));
    click(probe.window, OPEN);
    wait_for("Open book for Damaged", || {
        (probe.opened("Damaged") == 1).then_some(())
    });
    assert_eq!(probe.opened("Novel"), 2);
    assert_eq!(probe.opened("Essay"), 0);

    // Closing with a read held ends the window without waiting for it.
    probe.hold(8);
    click(probe.window, SHOW[1]);
    probe.started(8);
    close(probe.window);
    assert!(probe.process.exit().success());
}

fn show_held(root: &Path, held: &[usize]) -> Shown {
    for request in held {
        fs::write(root.join(format!("hold-read-{request}")), []).unwrap();
    }
    show(root)
}
