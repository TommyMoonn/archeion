//! Blocking dialogs, nested surfaces, focus restoration and region navigation
//! through native input and UI Automation (A11Y-014–A11Y-017, CMD-006,
//! CMP-022, CMP-025–CMP-027, CMP-029, FE-017, INT-011, INT-012, INT-016,
//! INT-017, LAY-018, LAY-020).
//!
//! A probe process composes the production `ui` controls the way the first
//! feature windows will: a toolbar and a book list marked as regions, an
//! "Edit archive" dialog with a select, a nested "Discard changes?"
//! confirmation and an operation that keeps it open, and a "Delete book?"
//! confirmation whose action removes the control that opened it. The owner
//! records every activation, every Escape and every stand-in window command
//! (K) that reaches the window root, so the test observes what ran. A
//! distinctive focus color lets captures find the keyboard focus indicator,
//! which shows where focus is without the foreground.
//!
//! The background probes post their input, so the real pointer must stay
//! outside the probe window. GPUI reports focus leaving an element only in
//! an active window, so closing a popup when focus leaves it or the window
//! is deactivated, and real keyboard focus through UI Automation, are checked
//! by an ignored probe that needs an idle desktop.

use std::rc::Rc;

use gpui::{
    AppContext, Context, FocusHandle, InteractiveElement, IntoElement, ParentElement, Render,
    Styled, Window, WindowBounds, WindowOptions, div, px, size,
};
use ui::{
    Availability, ButtonVariant, Choice, Control, Density, Dialog, Dismiss, FocusModality, IconRole,
};
use windows::Win32::UI::Accessibility::{
    IUIAutomationInvokePattern, UIA_ButtonControlTypeId, UIA_CONTROLTYPE_ID,
    UIA_ComboBoxControlTypeId, UIA_InvokePatternId, UIA_ListControlTypeId,
    UIA_ToolTipControlTypeId, UIA_WindowControlTypeId,
};
use windows::{
    Win32::{
        Foundation::HWND as AutomationWindow,
        System::{
            Com::{
                CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
                CoUninitialize,
            },
            Variant::VARIANT,
        },
        UI::Accessibility::{
            CUIAutomation, IUIAutomation, IUIAutomationElement, TreeScope_Descendants,
            UIA_ControlTypePropertyId, UIA_NamePropertyId,
        },
    },
    core::BSTR,
};
use windows_sys::Win32::{
    Foundation::POINT,
    Graphics::Gdi::ClientToScreen,
    UI::WindowsAndMessaging::{
        GetClientRect, WM_ACTIVATE, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
    },
};

use super::{
    accessibility::in_foreground,
    appearance::{Capture, capture},
    choices::{bounds, find},
    controls::probe_theme,
    menus::{center, inside, left_click, outset, present, wait_for_count, wheel},
    selection::count,
    text::{keyboard, send},
    *,
};

const PROBE: &str = "Archeion overlay probe";
const WIDTH: &str = "ARCHEION_OVERLAY_PROBE_WIDTH";
const HEIGHT: &str = "ARCHEION_OVERLAY_PROBE_HEIGHT";
/// Created by the test to finish the edit dialog's save operation.
const FINISH_SAVE: &str = "finish-save";
/// Created by the test while the save runs: work outside the dialog then
/// moves focus behind it, as a stale owner might, and a key arrives before
/// the window draws again.
const STRAY_FOCUS: &str = "stray-focus";
/// Recorded once that work has moved focus.
const STRAYED: &str = "focus moved behind the dialog";

const TOOLBAR: &str = "Toolbar";
const BOOKS: &str = "Books";
const OPEN: &str = "Edit archive…";
const DELETE: &str = "Delete book";
const SORT: &str = "Sort";
const SORTS: [&str; 3] = ["Title", "Author", "Recently added"];
const REFRESH: &str = "Refresh library";
const ROW: &str = "Open book";
const NEXT: &str = "Mark as read";

const EDIT: &str = "Edit archive";
const EDIT_DESCRIPTION: &str = "Changes apply to this archive only.";
const ARCHIVE_SORT: &str = "Archive sort";
const ARCHIVE_SORTS: [&str; 2] = ["Name", "Size"];
const DISCARD: &str = "Discard changes…";
const CANCEL: &str = "Cancel";
const SAVE: &str = "Save";
const SAVING: &str = "Unavailable while saving.";
const CLOSE: &str = "Close";

const CONFIRM: &str = "Discard changes?";
const KEEP: &str = "Keep editing";
const DISCARD_CONFIRM: &str = "Discard";

const REMOVE: &str = "Delete book?";
const REMOVE_CONFIRM: &str = "Move to Recycle Bin";

const ESCAPE_SEEN: &str = "Escape";
const NOTE: &str = "Note";
const NOTE_TEXT: &str = "draft";
/// Recorded when the note behind the dialog changed.
const NOTE_EDITED: &str = "note edited behind the dialog";
/// The stand-in window command, K at the window root. Posted keys carry no
/// modifiers, so the background probes use a plain key; the foreground
/// probe checks the real Ctrl+K chord.
const COMMAND: &str = "window command";
/// Not a production color: only the focus indicator uses it.
const FOCUS: u32 = 0xFF00FF;

const TAB: usize = 0x09;
const ENTER: usize = 0x0d;
const ESCAPE: usize = 0x1b;
const DOWN: usize = 0x28;
const KEY_K: usize = 0x4b;
const F6: usize = 0x75;

type Run = dyn Fn(&mut Window, &mut gpui::App);

#[derive(Clone, Copy, PartialEq)]
enum Open {
    Edit,
    Remove,
}

struct Focus {
    root: FocusHandle,
    toolbar: FocusHandle,
    books: FocusHandle,
    open: FocusHandle,
    delete: FocusHandle,
    sort: FocusHandle,
    refresh: FocusHandle,
    row: FocusHandle,
    next: FocusHandle,
    edit: FocusHandle,
    archive_sort: FocusHandle,
    discard: FocusHandle,
    cancel: FocusHandle,
    save: FocusHandle,
    confirm: FocusHandle,
    keep: FocusHandle,
    discard_confirm: FocusHandle,
    remove: FocusHandle,
    remove_cancel: FocusHandle,
    remove_confirm: FocusHandle,
}

struct Probe {
    focus: Focus,
    note: gpui::Entity<ui::TextInput>,
    modality: FocusModality,
    open: Option<Open>,
    confirming: bool,
    saving: bool,
    deleted: bool,
    sort: usize,
    archive_sort: usize,
}

impl Probe {
    fn set(entity: &gpui::Entity<Self>, cx: &mut gpui::App, change: impl FnOnce(&mut Self)) {
        entity.update(cx, |probe, cx| {
            change(probe);
            cx.notify();
        });
    }
}

impl Render for Probe {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.global::<ui::Theme>().clone();
        let modality = self.modality.clone();
        let entity = cx.entity();
        let f = &self.focus;
        let button = |label: &'static str,
                      focus: &FocusHandle,
                      variant: ButtonVariant,
                      availability: Availability,
                      window: &Window,
                      run: Box<Run>| {
            ui::button(
                control(label, focus, availability),
                variant,
                &theme,
                &modality,
                window,
                move |window, cx| {
                    record_activation(label);
                    run(window, cx)
                },
            )
        };
        let open = {
            let entity = entity.clone();
            button(
                OPEN,
                &f.open,
                ButtonVariant::Secondary,
                Availability::Available,
                window,
                Box::new(move |_, cx| {
                    Probe::set(&entity, cx, |probe| probe.open = Some(Open::Edit))
                }),
            )
        };
        let delete = (!self.deleted).then(|| {
            let entity = entity.clone();
            button(
                DELETE,
                &f.delete,
                ButtonVariant::Secondary,
                Availability::Available,
                window,
                Box::new(move |_, cx| {
                    Probe::set(&entity, cx, |probe| probe.open = Some(Open::Remove))
                }),
            )
        });
        let sort = {
            let entity = entity.clone();
            ui::select(
                control(SORT, &f.sort, Availability::Available),
                choices(&SORTS),
                &self.sort,
                &theme,
                &modality,
                window,
                cx,
                move |value, _, cx| {
                    record_activation(SORT);
                    Probe::set(&entity, cx, |probe| probe.sort = value);
                },
            )
        };
        let refresh = ui::icon_button(
            control(REFRESH, &f.refresh, Availability::Available),
            IconRole::Download,
            &theme,
            &modality,
            window,
            |_, _| record_activation(REFRESH),
        );
        let toolbar = ui::region(
            div()
                .id("toolbar")
                .flex()
                .items_center()
                .gap(theme.density.control_gap())
                .child(open)
                .children(delete)
                .child(sort)
                .child(refresh),
            TOOLBAR,
            &f.toolbar,
            &modality,
        );
        let books = ui::region(
            div()
                .id("books")
                .flex()
                .items_center()
                .gap(theme.density.control_gap())
                .child(button(
                    ROW,
                    &f.row,
                    ButtonVariant::Secondary,
                    Availability::Available,
                    window,
                    Box::new(|_, _| {}),
                ))
                .child(button(
                    NEXT,
                    &f.next,
                    ButtonVariant::Secondary,
                    Availability::Available,
                    window,
                    Box::new(|_, _| {}),
                ))
                .child(div().w(px(160.)).child(self.note.clone())),
            BOOKS,
            &f.books,
            &modality,
        );
        let dialog = match self.open {
            None => None,
            Some(Open::Edit) => {
                let close = {
                    let entity = entity.clone();
                    move |_: &mut Window, cx: &mut gpui::App| {
                        Probe::set(&entity, cx, |probe| probe.open = None)
                    }
                };
                let archive_sort = {
                    let entity = entity.clone();
                    ui::select(
                        control(ARCHIVE_SORT, &f.archive_sort, Availability::Available),
                        choices(&ARCHIVE_SORTS),
                        &self.archive_sort,
                        &theme,
                        &modality,
                        window,
                        cx,
                        move |value, _, cx| {
                            record_activation(ARCHIVE_SORT);
                            Probe::set(&entity, cx, |probe| probe.archive_sort = value);
                        },
                    )
                };
                let busy = if self.saving {
                    Availability::Unavailable(SAVING)
                } else {
                    Availability::Available
                };
                let discard = {
                    let entity = entity.clone();
                    button(
                        DISCARD,
                        &f.discard,
                        ButtonVariant::Secondary,
                        busy,
                        window,
                        Box::new(move |_, cx| {
                            Probe::set(&entity, cx, |probe| probe.confirming = true)
                        }),
                    )
                };
                let confirm = if !self.confirming {
                    None
                } else {
                    let keep = {
                        let entity = entity.clone();
                        move |_: &mut Window, cx: &mut gpui::App| {
                            Probe::set(&entity, cx, |probe| probe.confirming = false)
                        }
                    };
                    let actions = vec![
                        button(
                            KEEP,
                            &f.keep,
                            ButtonVariant::Secondary,
                            Availability::Available,
                            window,
                            Box::new(keep.clone()),
                        )
                        .into_any_element(),
                        {
                            let entity = entity.clone();
                            button(
                                DISCARD_CONFIRM,
                                &f.discard_confirm,
                                ButtonVariant::Destructive,
                                Availability::Available,
                                window,
                                Box::new(move |_, cx| {
                                    Probe::set(&entity, cx, |probe| {
                                        probe.confirming = false;
                                        probe.open = None;
                                    })
                                }),
                            )
                            .into_any_element()
                        },
                    ];
                    let dialog = ui::dialog(
                        Dialog {
                            id: "discard-dialog",
                            title: CONFIRM.into(),
                            description: Some("Your edits to this archive will be lost.".into()),
                            focus: &f.confirm,
                            initial: &f.keep,
                            fallback: &f.discard,
                            dismiss: Dismiss::Cancel(Rc::new(keep)),
                        },
                        div(),
                        actions,
                        &theme,
                        &modality,
                        window,
                        cx,
                    );
                    Some(dialog)
                };
                let save = {
                    let entity = entity.clone();
                    button(
                        SAVE,
                        &f.save,
                        ButtonVariant::Primary,
                        busy,
                        window,
                        Box::new(move |window, cx| {
                            Probe::set(&entity, cx, |probe| probe.saving = true);
                            finish_save_later(&entity, window, cx);
                        }),
                    )
                };
                let actions = vec![
                    button(
                        CANCEL,
                        &f.cancel,
                        ButtonVariant::Secondary,
                        busy,
                        window,
                        Box::new(close.clone()),
                    )
                    .into_any_element(),
                    save.into_any_element(),
                ];
                let body = div()
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap(theme.density.control_gap())
                    .child(archive_sort)
                    .child(discard)
                    .children(confirm);
                Some(
                    ui::dialog(
                        Dialog {
                            id: "edit-dialog",
                            title: EDIT.into(),
                            description: Some(EDIT_DESCRIPTION.into()),
                            focus: &f.edit,
                            initial: &f.archive_sort,
                            fallback: &f.open,
                            dismiss: if self.saving {
                                Dismiss::Unavailable(SAVING)
                            } else {
                                Dismiss::Cancel(Rc::new(close))
                            },
                        },
                        body,
                        actions,
                        &theme,
                        &modality,
                        window,
                        cx,
                    )
                    .into_any_element(),
                )
            }
            Some(Open::Remove) => {
                let close = {
                    let entity = entity.clone();
                    move |_: &mut Window, cx: &mut gpui::App| {
                        Probe::set(&entity, cx, |probe| probe.open = None)
                    }
                };
                let actions = vec![
                    button(
                        CANCEL,
                        &f.remove_cancel,
                        ButtonVariant::Secondary,
                        Availability::Available,
                        window,
                        Box::new(close.clone()),
                    )
                    .into_any_element(),
                    {
                        let entity = entity.clone();
                        button(
                            REMOVE_CONFIRM,
                            &f.remove_confirm,
                            ButtonVariant::Destructive,
                            Availability::Available,
                            window,
                            Box::new(move |_, cx| {
                                Probe::set(&entity, cx, |probe| {
                                    probe.deleted = true;
                                    probe.open = None;
                                })
                            }),
                        )
                        .into_any_element()
                    },
                ];
                Some(
                    ui::dialog(
                        Dialog {
                            id: "remove-dialog",
                            title: REMOVE.into(),
                            description: Some(
                                "Moves \u{201c}Example.epub\u{201d} to the Recycle Bin. Its reading progress and annotations are removed from this archive."
                                    .into(),
                            ),
                            focus: &f.remove,
                            // Never the irreversible action (A11Y-014).
                            initial: &f.remove_cancel,
                            fallback: &f.open,
                            dismiss: Dismiss::Cancel(Rc::new(close)),
                        },
                        div(),
                        actions,
                        &theme,
                        &modality,
                        window,
                        cx,
                    )
                    .into_any_element(),
                )
            }
        };
        modality
            .track(div().id("probe"), &f.root)
            .size_full()
            .flex()
            .flex_col()
            .gap(theme.density.control_gap())
            .p(theme.density.content_inset())
            .bg(theme.colors.canvas)
            .text_color(theme.colors.text)
            .on_key_down(|event, window, cx| {
                match event.keystroke.key.as_str() {
                    "escape" => record_activation(ESCAPE_SEEN),
                    "k" => record_activation(COMMAND),
                    _ => {}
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
            .child(toolbar)
            .child(books)
            .children(dialog)
    }
}

fn control<'a>(
    label: &'static str,
    focus: &'a FocusHandle,
    availability: Availability,
) -> Control<'a> {
    Control {
        id: label,
        label: label.into(),
        description: None,
        focus,
        availability,
    }
}

fn choices(labels: &[&'static str]) -> Vec<Choice<usize>> {
    labels
        .iter()
        .enumerate()
        .map(|(value, &label)| Choice {
            value,
            label: label.into(),
            unavailable: None,
        })
        .collect()
}

/// Finishes the save when the test asks, then closes the dialog and moves
/// focus to the saved book, a destination other than the dialog's origin.
/// Before that, when the test asks, it moves focus behind the open dialog.
fn finish_save_later(entity: &gpui::Entity<Probe>, window: &mut Window, cx: &mut gpui::App) {
    let root = PathBuf::from(std::env::var_os(TEST_ROOT).unwrap());
    let signal = root.join(FINISH_SAVE);
    let stray = root.join(STRAY_FOCUS);
    entity.update(cx, |_, cx| {
        cx.spawn_in(window, async move |probe, cx| {
            let mut strayed = false;
            while !signal.exists() {
                if !strayed && stray.exists() {
                    strayed = true;
                    let Ok((row, note)) = probe
                        .read_with(cx, |probe, _| (probe.focus.row.clone(), probe.note.clone()))
                    else {
                        return;
                    };
                    // One update, so no frame is drawn between the moves and
                    // the input: a window command, a key binding of the field
                    // and text from the platform's input handler.
                    cx.update(|window, cx| {
                        let key = |key: &'static str| gpui::Keystroke::parse(key).unwrap();
                        window.focus(&row, cx);
                        window.dispatch_keystroke(key("k"), cx);
                        let field = note.read(cx).focus_handle().clone();
                        window.focus(&field, cx);
                        window.dispatch_keystroke(key("backspace"), cx);
                        window.dispatch_keystroke(key("delete"), cx);
                        note.update(cx, |note, cx| {
                            gpui::EntityInputHandler::replace_text_in_range(
                                note, None, "x", window, cx,
                            );
                            if note.text() != NOTE_TEXT {
                                record_activation(NOTE_EDITED);
                            }
                        });
                        record_activation(STRAYED);
                    })
                    .ok();
                }
                cx.background_executor()
                    .timer(Duration::from_millis(15))
                    .await;
            }
            probe
                .update_in(cx, |probe, window, cx| {
                    probe.saving = false;
                    probe.open = None;
                    window.focus(&probe.focus.row, cx);
                    cx.notify();
                })
                .ok();
        })
        .detach();
    });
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
            ui::bind_text_input_keys(cx);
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
                let handle = |cx: &mut gpui::App| cx.focus_handle();
                let focus = Focus {
                    root: cx.focus_handle().tab_stop(true),
                    toolbar: handle(cx),
                    books: handle(cx),
                    open: handle(cx),
                    delete: handle(cx),
                    sort: handle(cx),
                    refresh: handle(cx),
                    row: handle(cx),
                    next: handle(cx),
                    edit: handle(cx),
                    archive_sort: handle(cx),
                    discard: handle(cx),
                    cancel: handle(cx),
                    save: handle(cx),
                    confirm: handle(cx),
                    keep: handle(cx),
                    discard_confirm: handle(cx),
                    remove: handle(cx),
                    remove_cancel: handle(cx),
                    remove_confirm: handle(cx),
                };
                window.focus(&focus.root, cx);
                let modality = FocusModality::default();
                let note = cx.new(|cx| ui::TextInput::new("note", NOTE, &modality, cx));
                note.update(cx, |note, cx| note.set_text(NOTE_TEXT, window, cx));
                cx.new(|_| Probe {
                    focus,
                    note,
                    modality,
                    open: None,
                    confirming: false,
                    saving: false,
                    deleted: false,
                    sort: 0,
                    archive_sort: 0,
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
                "host::tests::overlays::probe",
            ])
            .env(TEST_ROOT, root.path())
            .env(WIDTH, width.to_string())
            .env(HEIGHT, height.to_string())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .expect("launch overlay probe process"),
    );
    let window = wait_for(PROBE, || process.windows(PROBE).first().copied());
    find(window, NEXT, UIA_ButtonControlTypeId, |_| Some(()));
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

    fn keys(&self, keys: &[usize]) {
        for &key in keys {
            press(self.window, key);
        }
    }

    fn capture(&self) -> Capture {
        wait_for("a capture of the probe", || capture(self.window))
    }

    fn ring(&self, label: &str, control_type: UIA_CONTROLTYPE_ID) {
        wait_for(&format!("the focus indicator on {label}"), || {
            let rect = bounds(self.window, label, control_type);
            (count(&self.capture(), outset(rect, 5), FOCUS) > 30).then_some(())
        });
    }

    fn button_ring(&self, label: &str) {
        self.ring(label, UIA_ButtonControlTypeId);
    }

    fn dialog_open(&self, title: &str) {
        wait_for_count(
            self.window,
            &format!("the dialog {title:?}"),
            Some(title),
            UIA_WindowControlTypeId,
            1,
        );
    }

    /// Watches that the dialog `title` stays open, as when input that
    /// must not dismiss it was just posted.
    fn keeps_dialog(&self, title: &str, watch: Duration) {
        let until = Instant::now() + watch;
        while Instant::now() < until {
            assert_eq!(
                present(self.window, Some(title), UIA_WindowControlTypeId),
                1,
                "the dialog {title:?} kept"
            );
            std::thread::sleep(Duration::from_millis(15));
        }
    }

    fn dialog_closed(&self, title: &str) {
        wait_for_count(
            self.window,
            &format!("no dialog {title:?}"),
            Some(title),
            UIA_WindowControlTypeId,
            0,
        );
    }

    /// Invokes a button through UI Automation, as an assistive technology
    /// would.
    fn invoke(&self, label: &str) {
        find(self.window, label, UIA_ButtonControlTypeId, |button| {
            // SAFETY: Uses a pattern of an element of the probe's window.
            unsafe {
                let invoke: IUIAutomationInvokePattern =
                    button.GetCurrentPatternAs(UIA_InvokePatternId).ok()?;
                invoke.Invoke().ok()
            }
        });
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

    /// Posts a left-button drag between two points in client coordinates.
    fn drag(&self, from: (i32, i32), to: (i32, i32)) {
        let at = |(x, y): (i32, i32)| ((y as u32 & 0xffff) << 16 | (x as u32 & 0xffff)) as isize;
        // SAFETY: Posts ordinary pointer input to this test's own window.
        unsafe {
            assert_ne!(PostMessageW(self.window, WM_LBUTTONDOWN, 1, at(from)), 0);
            assert_ne!(PostMessageW(self.window, WM_MOUSEMOVE, 1, at(to)), 0);
            assert_ne!(PostMessageW(self.window, WM_LBUTTONUP, 0, at(to)), 0);
        }
    }

    fn client(&self) -> RECT {
        let mut client = RECT::default();
        // SAFETY: Reads the client size of this test's own live window.
        assert_ne!(unsafe { GetClientRect(self.window, &mut client) }, 0);
        client
    }

    /// The color of the window's blank corner, where only the canvas and
    /// any backdrop over it show.
    fn corner(&self) -> u32 {
        let capture = self.capture();
        let (x, y) = (capture.width - 6, capture.height - 6);
        capture.pixels[y as usize * capture.width as usize + x as usize]
    }

    /// The bounds of the open dialog's close button. The window's caption
    /// has a Close button of its own.
    fn close_button(&self) -> RECT {
        let client = self.client();
        let mut origin = POINT { x: 0, y: 0 };
        // SAFETY: Converts the client origin of this test's own live window.
        assert_ne!(unsafe { ClientToScreen(self.window, &mut origin) }, 0);
        wait_for("the dialog's close button", || {
            buttons_named(self.window, CLOSE)
                .into_iter()
                .map(|rect| RECT {
                    left: rect.left - origin.x,
                    top: rect.top - origin.y,
                    right: rect.right - origin.x,
                    bottom: rect.bottom - origin.y,
                })
                .find(|rect| inside(client, *rect) && rect.right > rect.left)
        })
    }

    fn close_ring(&self) {
        wait_for("the focus indicator on the dialog's close button", || {
            let rect = self.close_button();
            (count(&self.capture(), outset(rect, 5), FOCUS) > 30).then_some(())
        });
    }

    /// Whether the dialog's close button is enabled.
    fn close_enabled(&self) -> bool {
        let rect = self.close_button();
        let mut origin = POINT { x: 0, y: 0 };
        // SAFETY: As above.
        assert_ne!(unsafe { ClientToScreen(self.window, &mut origin) }, 0);
        wait_for("the state of the dialog's close button", || {
            find_all(self.window, CLOSE, |element| {
                // SAFETY: Reads properties of an element of the probe's window.
                let (bounds, enabled) = unsafe {
                    (
                        element.CurrentBoundingRectangle().ok()?,
                        element.CurrentIsEnabled().ok()?.as_bool(),
                    )
                };
                (bounds.left - origin.x == rect.left && bounds.top - origin.y == rect.top)
                    .then_some(enabled)
            })
        })
    }

    fn close(mut self) {
        close(self.window);
        assert!(self.process.exit().success());
    }
}

/// The screen bounds of every button named `label`.
fn buttons_named(window: HWND, label: &str) -> Vec<RECT> {
    let mut found = Vec::new();
    find_all(window, label, |element| {
        // SAFETY: Reads a property of an element of the probe's window.
        let rect = unsafe { element.CurrentBoundingRectangle() }.ok()?;
        found.push(RECT {
            left: rect.left,
            top: rect.top,
            right: rect.right,
            bottom: rect.bottom,
        });
        None::<()>
    });
    found
}

/// Applies `inspect` to each button named `label` until it returns a value;
/// returns `None` when none does.
fn find_all<T>(
    window: HWND,
    label: &str,
    mut inspect: impl FnMut(IUIAutomationElement) -> Option<T>,
) -> Option<T> {
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            // SAFETY: This test-owned thread initialized one COM apartment.
            unsafe { CoUninitialize() };
        }
    }
    // SAFETY: The test initializes COM on its own thread and keeps the
    // apartment until the UI Automation interfaces are released.
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok().unwrap() };
    let _apartment = Apartment;
    // SAFETY: These interfaces are created and used on this test thread, on
    // the probe's own window.
    unsafe {
        let automation: IUIAutomation =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).unwrap();
        let condition = automation
            .CreateAndCondition(
                &automation
                    .CreatePropertyCondition(UIA_NamePropertyId, &VARIANT::from(BSTR::from(label)))
                    .unwrap(),
                &automation
                    .CreatePropertyCondition(
                        UIA_ControlTypePropertyId,
                        &VARIANT::from(UIA_ButtonControlTypeId.0),
                    )
                    .unwrap(),
            )
            .unwrap();
        let all = automation
            .ElementFromHandle(AutomationWindow(window))
            .ok()?
            .FindAll(TreeScope_Descendants, &condition)
            .ok()?;
        (0..all.Length().ok()?).find_map(|index| inspect(all.GetElement(index).ok()?))
    }
}

#[test]
fn dialogs_take_and_return_focus_block_the_window_and_close_topmost_first() {
    let shown = show(720., 520.);
    let window = shown.window;
    let canvas = shown.corner();

    // Opening by keyboard focuses the dialog's first useful control.
    shown.keys(&[TAB]);
    shown.button_ring(OPEN);
    shown.keys(&[ENTER]);
    shown.dialog_open(EDIT);
    shown.ring(ARCHIVE_SORT, UIA_ComboBoxControlTypeId);
    assert!(shown.close_enabled(), "a dismissible dialog's close button");
    // One restrained backdrop dims the window behind it.
    let dimmed = shown.corner();
    assert_ne!(dimmed, canvas, "the backdrop over the window");
    // The dialog sits inside the window, centered.
    let dialog = bounds(window, EDIT, UIA_WindowControlTypeId);
    let client = shown.client();
    assert!(inside(client, dialog));
    let (left, right) = (dialog.left - client.left, client.right - dialog.right);
    assert!((left - right).abs() <= 2, "centered: {left} and {right}");

    // Nothing behind the dialog acts: keys stop at the dialog, and an
    // assistive technology's Invoke of a control behind it does nothing.
    shown.keys(&[KEY_K]);
    shown.invoke(ROW);
    shown.invoke(OPEN);
    // Tab stays inside the dialog: from the select through its controls and
    // back, never to the window behind it.
    shown.keys(&[TAB]);
    shown.button_ring(DISCARD);
    shown.keys(&[TAB, TAB]);
    shown.button_ring(SAVE);
    shown.keys(&[TAB]);
    shown.close_ring();
    shown.keys(&[TAB]);
    shown.ring(ARCHIVE_SORT, UIA_ComboBoxControlTypeId);
    shown.expect(
        "nothing behind the dialog",
        &[(COMMAND, 0), (ROW, 0), (OPEN, 1)],
    );

    // A popup inside the dialog closes first on Escape and adds no backdrop.
    shown.keys(&[DOWN]);
    wait_for_count(
        window,
        "the dialog's list",
        Some(ARCHIVE_SORT),
        UIA_ListControlTypeId,
        1,
    );
    assert_eq!(
        shown.corner(),
        dimmed,
        "one backdrop under the dialog's list"
    );
    shown.keys(&[ESCAPE]);
    wait_for_count(
        window,
        "the list closed",
        Some(ARCHIVE_SORT),
        UIA_ListControlTypeId,
        0,
    );
    shown.dialog_open(EDIT);
    shown.ring(ARCHIVE_SORT, UIA_ComboBoxControlTypeId);
    // A press on the backdrop while the list is open closes only the list.
    shown.keys(&[DOWN]);
    wait_for_count(
        window,
        "the dialog's list",
        Some(ARCHIVE_SORT),
        UIA_ListControlTypeId,
        1,
    );
    left_click(window, center(bounds(window, ROW, UIA_ButtonControlTypeId)));
    wait_for_count(
        window,
        "the list closed by the press",
        Some(ARCHIVE_SORT),
        UIA_ListControlTypeId,
        0,
    );
    shown.ring(ARCHIVE_SORT, UIA_ComboBoxControlTypeId);
    shown.dialog_open(EDIT);

    // A nested confirmation takes focus, keeps the one backdrop, closes
    // first on Escape and returns focus to the control that opened it.
    shown.keys(&[TAB, ENTER]);
    shown.dialog_open(CONFIRM);
    shown.button_ring(KEEP);
    assert_eq!(shown.corner(), dimmed, "one backdrop for the stack");
    shown.invoke(SAVE);
    shown.keys(&[ESCAPE]);
    shown.dialog_closed(CONFIRM);
    shown.dialog_open(EDIT);
    shown.button_ring(DISCARD);
    // Discarding closes both; focus returns to where the stack was opened.
    shown.keys(&[ENTER]);
    shown.dialog_open(CONFIRM);
    shown.keys(&[TAB, ENTER]);
    shown.dialog_closed(CONFIRM);
    shown.dialog_closed(EDIT);
    shown.button_ring(OPEN);
    assert_eq!(shown.corner(), canvas, "no backdrop once the stack closed");
    shown.expect(
        "no Escape and no command reached the window",
        &[(ESCAPE_SEEN, 0), (COMMAND, 0), (SAVE, 0), (ROW, 0)],
    );
    // Outside the dialog the same keys reach the window.
    shown.keys(&[KEY_K, ESCAPE]);
    shown.expect("the window's own keys", &[(COMMAND, 1), (ESCAPE_SEEN, 1)]);

    // A drag between the dialog and the backdrop, either way, is not a press
    // on the backdrop: the dialog stays open.
    shown.keys(&[ENTER]);
    shown.dialog_open(EDIT);
    let row = bounds(window, ROW, UIA_ButtonControlTypeId);
    let frame = bounds(window, EDIT, UIA_WindowControlTypeId);
    let padding = (frame.left + 12, frame.top + 12);
    shown.drag(padding, center(row));
    shown.drag(center(row), padding);
    shown.keeps_dialog(EDIT, Duration::from_millis(300));

    // A press on the backdrop cancels the dialog without reaching the
    // control beneath it, and focus returns to the dialog's origin.
    left_click(window, center(row));
    shown.dialog_closed(EDIT);
    shown.expect("the press stopped at the backdrop", &[(ROW, 0), (OPEN, 2)]);
    shown.keys(&[ENTER]);
    shown.dialog_open(EDIT);
    shown.expect("Enter on the restored origin", &[(OPEN, 3)]);

    // While its operation runs, the dialog cannot be dismissed: Escape is
    // handled inside it, its close button is unavailable, and nothing
    // behind it acts. When the operation finishes, focus moves to the
    // destination it chose rather than back to the origin.
    shown.keys(&[TAB, TAB, TAB]);
    shown.button_ring(SAVE);
    shown.keys(&[ENTER]);
    wait_for("the close button unavailable while saving", || {
        (!shown.close_enabled()).then_some(())
    });
    shown.keys(&[ESCAPE, KEY_K]);
    // Focus moved behind the dialog by other work returns inside it, and
    // nothing behind the dialog takes a key meanwhile, even one that
    // arrives before the next frame. The busy action cannot take focus
    // back, so it goes to the dialog's initial control.
    fs::write(shown.root.path().join(STRAY_FOCUS), []).unwrap();
    shown.expect("focus moved behind the dialog", &[(STRAYED, 1)]);
    shown.keys(&[ENTER, ESCAPE]);
    shown.ring(ARCHIVE_SORT, UIA_ComboBoxControlTypeId);
    shown.invoke(ROW);
    left_click(window, center(row));
    shown.dialog_open(EDIT);
    shown.expect(
        "the busy dialog kept every input",
        &[
            (ESCAPE_SEEN, 1),
            (COMMAND, 1),
            (ROW, 0),
            (SAVE, 1),
            (NOTE_EDITED, 0),
        ],
    );
    fs::write(shown.root.path().join(FINISH_SAVE), []).unwrap();
    shown.dialog_closed(EDIT);
    shown.button_ring(ROW);
    shown.close();
}

#[test]
fn a_confirmation_restores_its_origin_or_its_region_when_the_origin_is_gone() {
    let shown = show(720., 520.);
    let window = shown.window;
    shown.keys(&[TAB, TAB]);
    shown.button_ring(DELETE);
    // A destructive confirmation opens on its safe action.
    shown.keys(&[ENTER]);
    shown.dialog_open(REMOVE);
    shown.button_ring(CANCEL);
    shown.keys(&[ESCAPE]);
    shown.dialog_closed(REMOVE);
    shown.button_ring(DELETE);
    // Confirming removes the control that opened the dialog: focus goes to
    // the surviving control the owner named.
    shown.keys(&[ENTER]);
    shown.dialog_open(REMOVE);
    shown.keys(&[TAB, ENTER]);
    shown.dialog_closed(REMOVE);
    wait_for_count(
        window,
        "the deleted action gone",
        Some(DELETE),
        UIA_ButtonControlTypeId,
        0,
    );
    shown.button_ring(OPEN);
    shown.expect(
        "the confirmation ran once",
        &[(REMOVE_CONFIRM, 1), (ESCAPE_SEEN, 0)],
    );
    shown.close();
}

#[test]
fn f6_moves_between_regions_except_while_a_dialog_blocks_them() {
    let shown = show(720., 520.);
    shown.keys(&[TAB]);
    shown.button_ring(OPEN);
    shown.keys(&[F6]);
    shown.button_ring(ROW);
    // From the last region it wraps to the first.
    shown.keys(&[F6]);
    shown.button_ring(OPEN);
    shown.keys(&[ENTER]);
    shown.dialog_open(EDIT);
    shown.ring(ARCHIVE_SORT, UIA_ComboBoxControlTypeId);
    shown.keys(&[F6, F6]);
    shown.ring(ARCHIVE_SORT, UIA_ComboBoxControlTypeId);
    shown.dialog_open(EDIT);
    shown.close();
}

#[test]
fn a_dialog_stays_inside_a_resized_window_and_owns_its_tooltips() {
    let shown = show(720., 520.);
    let window = shown.window;
    // A pointer at rest beneath the backdrop shows no tooltip; the dialog's
    // own icon action shows its tooltip in front of the dialog.
    let refresh = bounds(window, REFRESH, UIA_ButtonControlTypeId);
    shown.keys(&[TAB, ENTER]);
    shown.dialog_open(EDIT);
    shown.hover(center(refresh));
    let until = Instant::now() + Duration::from_millis(1000);
    while Instant::now() < until {
        assert_eq!(
            present(window, None, UIA_ToolTipControlTypeId),
            0,
            "no tooltip beneath the backdrop"
        );
        thread::sleep(Duration::from_millis(15));
    }
    shown.hover(center(shown.close_button()));
    wait_for_count(
        window,
        "the close button's tooltip",
        Some(CLOSE),
        UIA_ToolTipControlTypeId,
        1,
    );
    let tip = bounds(window, CLOSE, UIA_ToolTipControlTypeId);
    assert!(inside(shown.client(), tip));
    shown.hover((2, 2));

    // A smaller window keeps the dialog, its actions and close button inside.
    let mut outer = RECT::default();
    // SAFETY: Reads and resizes this test's own window without activating it.
    unsafe {
        assert_ne!(GetWindowRect(window, &mut outer), 0);
        assert_ne!(
            SetWindowPos(
                window,
                null_mut(),
                outer.left,
                outer.top,
                460,
                360,
                SWP_NOZORDER | SWP_NOACTIVATE,
            ),
            0
        );
    }
    wait_for("the dialog inside the smaller window", || {
        let client = shown.client();
        let dialog = bounds(window, EDIT, UIA_WindowControlTypeId);
        let save = bounds(window, SAVE, UIA_ButtonControlTypeId);
        let close = shown.close_button();
        (inside(client, dialog) && inside(dialog, save) && inside(dialog, close)).then_some(())
    });
    shown.keys(&[ESCAPE]);
    shown.dialog_closed(EDIT);
    shown.close();
}

#[test]
fn a_popup_closes_when_the_wheel_turns_outside_it() {
    let shown = show(720., 520.);
    let window = shown.window;
    shown.keys(&[TAB, TAB, TAB]);
    shown.ring(SORT, UIA_ComboBoxControlTypeId);
    shown.keys(&[DOWN]);
    wait_for_count(
        window,
        "the sort list",
        Some(SORT),
        UIA_ListControlTypeId,
        1,
    );
    // A wheel turn inside the list keeps it.
    let list = bounds(window, SORT, UIA_ListControlTypeId);
    wheel(window, center(list));
    let until = Instant::now() + Duration::from_millis(300);
    while Instant::now() < until {
        assert_eq!(
            present(window, Some(SORT), UIA_ListControlTypeId),
            1,
            "the list kept after a wheel turn inside it"
        );
        thread::sleep(Duration::from_millis(15));
    }
    let row = bounds(window, ROW, UIA_ButtonControlTypeId);
    wheel(window, center(row));
    wait_for_count(
        window,
        "the sort list closed",
        Some(SORT),
        UIA_ListControlTypeId,
        0,
    );
    shown.ring(SORT, UIA_ComboBoxControlTypeId);
    shown.expect("nothing chosen", &[(SORT, 0)]);
    shown.close();
}

#[test]
#[ignore = "needs an idle interactive desktop"]
fn overlays_move_real_keyboard_focus_and_popups_close_on_focus_loss_and_deactivation() {
    use windows::Win32::UI::Accessibility::UIA_ListItemControlTypeId;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        KEYEVENTF_KEYUP, VK_CONTROL, VK_DOWN, VK_ESCAPE, VK_K, VK_RETURN, VK_TAB,
    };
    let shown = show(720., 520.);
    let window = shown.window;
    in_foreground(window);
    let tap = |key: u16| vec![keyboard(key, 0, 0), keyboard(key, 0, KEYEVENTF_KEYUP)];
    let command = || {
        vec![
            keyboard(VK_CONTROL, 0, 0),
            keyboard(VK_K, 0, 0),
            keyboard(VK_K, 0, KEYEVENTF_KEYUP),
            keyboard(VK_CONTROL, 0, KEYEVENTF_KEYUP),
        ]
    };
    let is_focused = |label: &str, control_type| {
        wait_for(&format!("keyboard focus on {label}"), || {
            // SAFETY: Reads a property of an element of the probe's window.
            find(window, label, control_type, |element| unsafe {
                element.CurrentHasKeyboardFocus().ok()
            })
            .as_bool()
            .then_some(())
        })
    };
    send(window, tap(VK_TAB));
    is_focused(OPEN, UIA_ButtonControlTypeId);
    send(window, tap(VK_RETURN));
    is_focused(ARCHIVE_SORT, UIA_ComboBoxControlTypeId);
    // A real chord stops at the dialog.
    send(window, command());
    send(window, tap(VK_ESCAPE));
    is_focused(OPEN, UIA_ButtonControlTypeId);
    shown.expect(
        "no window command behind the dialog",
        &[(COMMAND, 0), (ESCAPE_SEEN, 0)],
    );
    send(window, command());
    shown.expect("the window command outside the dialog", &[(COMMAND, 1)]);

    // Focus moved elsewhere by an assistive technology closes a popup
    // without pulling focus back.
    send(window, tap(VK_TAB));
    send(window, tap(VK_TAB));
    is_focused(SORT, UIA_ComboBoxControlTypeId);
    send(window, tap(VK_DOWN));
    is_focused(SORTS[1], UIA_ListItemControlTypeId);
    find(window, NEXT, UIA_ButtonControlTypeId, |button| {
        // SAFETY: Uses an element of the probe's window.
        unsafe { button.SetFocus() }.ok()
    });
    wait_for_count(
        window,
        "the sort list closed",
        Some(SORT),
        UIA_ListControlTypeId,
        0,
    );
    is_focused(NEXT, UIA_ButtonControlTypeId);

    // Deactivating the window closes an open popup, with focus back on its
    // trigger; a dialog stays open.
    find(window, SORT, UIA_ComboBoxControlTypeId, |trigger| {
        // SAFETY: Uses an element of the probe's window.
        unsafe { trigger.SetFocus() }.ok()
    });
    send(window, tap(VK_DOWN));
    wait_for_count(
        window,
        "the sort list",
        Some(SORT),
        UIA_ListControlTypeId,
        1,
    );
    // SAFETY: Posts the message Windows sends when another window takes the
    // foreground to this test's own window.
    assert_ne!(unsafe { PostMessageW(window, WM_ACTIVATE, 0, 0) }, 0);
    wait_for_count(
        window,
        "the sort list closed",
        Some(SORT),
        UIA_ListControlTypeId,
        0,
    );
    shown.expect("nothing chosen", &[(SORT, 0)]);
    shown.close();
}
