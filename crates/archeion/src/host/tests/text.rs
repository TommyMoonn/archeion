//! Text input and publication text through the native platform text input
//! (IME) and UI Automation text providers.
//!
//! The probe window composes the production `ui` text field and `renderer`
//! publication text in this test process. It stands in for the feature views
//! that adopt them later: as their navigation owner, it keeps the selection
//! the renderer reports and passes it back for display.

use gpui::{
    AppContext, Context, Entity, FocusHandle, InteractiveElement, IntoElement, ParentElement,
    Render, SharedString, Styled, Subscription, Window, WindowBounds, WindowOptions, div, px, size,
};
use renderer::{BlockKind, TextBlock, TextRange};
use ui::{Availability, FocusModality, TextInput, TextInputEvent};
use windows::{
    Win32::{
        Foundation::POINT as AutomationPoint,
        System::Ole::{
            SafeArrayAccessData, SafeArrayDestroy, SafeArrayGetUBound, SafeArrayUnaccessData,
        },
        UI::Accessibility::{
            IUIAutomationElement, IUIAutomationTextPattern, IUIAutomationTextRange,
            IUIAutomationValuePattern, TextPatternRangeEndpoint_End,
            TextPatternRangeEndpoint_Start, TextUnit, TextUnit_Character, TextUnit_Line,
            TextUnit_Paragraph, TextUnit_Word, UIA_DocumentControlTypeId, UIA_EditControlTypeId,
            UIA_FullDescriptionPropertyId, UIA_TextControlTypeId, UIA_TextPatternId,
            UIA_ValuePatternId,
        },
    },
    core::BSTR,
};
use windows_sys::Win32::UI::{
    Input::{
        Ime::ImmGetDefaultIMEWnd,
        KeyboardAndMouse::{
            GetKeyboardLayout, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP,
            KEYEVENTF_UNICODE, SendInput, VK_BACK, VK_CONTROL, VK_DELETE, VK_END, VK_ESCAPE,
            VK_HOME, VK_IME_ON, VK_LEFT, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_SPACE, VK_TAB,
        },
    },
    WindowsAndMessaging::{SendMessageW, WM_CHAR},
};

use super::{
    accessibility::{click, focused, in_foreground},
    appearance::capture,
    selection::{SYSTEM, bounds, count, rgb},
    *,
};

const PROBE: &str = "Archeion text probe";
const CONTRAST: &str = "ARCHEION_TEXT_PROBE_CONTRAST";
const FIELD: &str = "Archive name";
const INVALID_NAME: &str = "Use a name without \\ / : * ? \" < > |.";
const EMPTY_NAME: &str = "Enter a name for the archive.";
const SEARCH: &str = "Search library";
const CLEAR: &str = "Clear search";
/// Unavailable: out of the Tab order and closed to every input.
const LOCATION: &str = "Archive location";
/// Blocked: reachable and readable, but read-only, with its reason.
const FILE: &str = "Book file name";
const FILE_REASON: &str = "Close the book to rename its file.";
const DOCUMENT: &str = "Representative publication";
const HEADING: &str = "Chương một: Tiếng Việt";
const PARAGRAPH: &str = "Người đọc có thể chọn từng từ, kể cả cafe\u{301}, 日本語のテキスト và 👍🏽 trên nhiều dòng của cùng một đoạn văn.";
const BROKEN: &str = "Dòng đầu tiên\nDòng sau ngắt dòng.";
/// Not production colors: only the keyboard focus indicator and a focused
/// field's border use them.
const FOCUS: u32 = 0xFF00FF;
const ACCENT: u32 = 0x00C000;

fn blocks() -> Vec<TextBlock> {
    vec![
        TextBlock {
            kind: BlockKind::Heading(1),
            text: HEADING.into(),
        },
        TextBlock {
            kind: BlockKind::Paragraph,
            text: PARAGRAPH.into(),
        },
        TextBlock {
            kind: BlockKind::Paragraph,
            text: BROKEN.into(),
        },
    ]
}

/// A representative archive-name rule; the real rules belong to the archive
/// owner that adopts the field.
fn archive_name(name: &str) -> Result<(), SharedString> {
    if name.trim().is_empty() {
        Err(EMPTY_NAME.into())
    } else if name.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|']) {
        Err(INVALID_NAME.into())
    } else {
        Ok(())
    }
}

/// Stands in for the archive and Library owners: it reports what each field
/// tells it, so the tests observe the field's events rather than its state.
struct Probe {
    navigation: FocusHandle,
    modality: FocusModality,
    field: Entity<TextInput>,
    search: Entity<TextInput>,
    location: Entity<TextInput>,
    file: Entity<TextInput>,
    document: FocusHandle,
    blocks: Vec<TextBlock>,
    selection: Option<TextRange>,
    /// The field's last submission or cancellation, with their counts.
    event: Option<SharedString>,
    submitted: usize,
    cancelled: usize,
    /// The field's committed text, as its owner last heard it.
    committed: SharedString,
    query: SharedString,
    _subscriptions: [Subscription; 2],
}

impl Probe {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        // A second tab stop, so Tab can enter the field from before it.
        let navigation = cx.focus_handle().tab_stop(true);
        window.focus(&navigation, cx);
        let modality = FocusModality::default();
        let field = cx.new(|cx| {
            TextInput::new("archive-name", FIELD, &modality, cx)
                .required()
                .placeholder("Light novels")
                .validate(archive_name)
        });
        let search = cx.new(|cx| {
            TextInput::search("library-search", SEARCH, CLEAR, &modality, cx)
                .placeholder("Search books")
        });
        let location = cx.new(|cx| {
            let mut input = TextInput::new("archive-location", LOCATION, &modality, cx);
            input.set_text("D:\\Books", window, cx);
            input.set_availability(Availability::Unavailable("Choosing a folder."), window, cx);
            input
        });
        let file = cx.new(|cx| {
            let mut input = TextInput::new("book-file", FILE, &modality, cx);
            input.set_text("Chương một.epub", window, cx);
            input.set_availability(Availability::Blocked(FILE_REASON), window, cx);
            input
        });
        let subscriptions = [
            cx.subscribe(&field, |probe, field, event, cx| {
                let text = field.read(cx).text().to_owned();
                match event {
                    TextInputEvent::Changed => {
                        probe.committed = format!("Committed “{text}”").into()
                    }
                    TextInputEvent::Submitted => {
                        probe.submitted += 1;
                        probe.event =
                            Some(format!("Submitted “{text}” ({})", probe.submitted).into());
                    }
                    TextInputEvent::Cancelled => {
                        probe.cancelled += 1;
                        probe.event = Some(format!("Cancelled ({})", probe.cancelled).into());
                    }
                }
                cx.notify();
            }),
            cx.subscribe(&search, |probe, search, event, cx| {
                if *event == TextInputEvent::Changed {
                    probe.query = format!("Query “{}”", search.read(cx).text()).into();
                    cx.notify();
                }
            }),
        ];
        Self {
            navigation,
            modality,
            field,
            search,
            location,
            file,
            document: cx.focus_handle(),
            blocks: blocks(),
            selection: None,
            event: None,
            submitted: 0,
            cancelled: 0,
            committed: "Committed “”".into(),
            query: "Query “”".into(),
            _subscriptions: subscriptions,
        }
    }
}

impl Render for Probe {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.global::<ui::Theme>().clone();
        let probe = cx.entity().downgrade();
        let status = self.selection.map(|range| {
            format!(
                "Selected from block {} byte {} to block {} byte {}",
                range.anchor.block, range.anchor.offset, range.focus.block, range.focus.offset
            )
            .into()
        });
        self.modality
            .track(div().id("probe"), &self.navigation)
            .size_full()
            .flex()
            .flex_col()
            .gap_3()
            .p_6()
            .bg(theme.colors.canvas)
            .text_color(theme.colors.text)
            .text_base()
            .on_key_down(|event, window, cx| {
                if event.keystroke.key == "tab" {
                    if event.keystroke.modifiers.shift {
                        window.focus_prev(cx);
                    } else {
                        window.focus_next(cx);
                    }
                    cx.stop_propagation();
                }
            })
            .child(div().w(px(320.)).child(self.field.clone()))
            .child(
                renderer::publication_text(
                    "publication",
                    DOCUMENT,
                    &self.blocks,
                    renderer::PublicationStyle {
                        text: gpui::black(),
                        selection: gpui::rgba(0x3366ff40).into(),
                        font: ui::LITERATA.into(),
                    },
                    self.selection,
                    &self.document,
                    window,
                    move |range, _, cx| {
                        probe
                            .update(cx, |probe, cx| {
                                probe.selection = Some(range);
                                cx.notify();
                            })
                            .ok();
                    },
                )
                .w(px(360.))
                .flex()
                .flex_col()
                .gap_2(),
            )
            .child(div().w(px(320.)).child(self.search.clone()))
            .child(div().w(px(320.)).child(self.location.clone()))
            .child(div().w(px(320.)).child(self.file.clone()))
            .child(ui::status("selection", status, &theme))
            .child(ui::status("event", self.event.clone(), &theme))
            .child(ui::status(
                "committed",
                Some(self.committed.clone()),
                &theme,
            ))
            .child(ui::status("query", Some(self.query.clone()), &theme))
    }
}

#[test]
#[ignore = "child process entry point"]
fn probe() {
    configure_dpi().unwrap();
    gpui_platform::application().run(|cx| {
        ui::register_fonts(cx).unwrap();
        ui::bind_text_input_keys(cx);
        let mut theme = super::controls::probe_theme(ui::Density::Comfortable);
        if std::env::var_os(CONTRAST).is_some() {
            theme.dark = true;
            theme.colors = archeion::appearance::palette(
                &domain::theme::ResolvedTheme::system_contrast(SYSTEM),
            );
        } else {
            theme.colors.focus = gpui::rgb(FOCUS).into();
            theme.colors.accent = gpui::rgb(ACCENT).into();
        }
        cx.set_global(theme);
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(gpui::Bounds::centered(
                None,
                size(px(560.), px(900.)),
                cx,
            ))),
            ..Default::default()
        };
        cx.open_window(options, |window, cx| {
            window.set_window_title(PROBE);
            cx.new(|cx| Probe::new(window, cx))
        })
        .unwrap();
        cx.activate(true);
    });
}

/// Opens the probe without needing the foreground: posted keys, characters
/// and clicks reach it wherever it is, and UI Automation reads it.
fn open_background_probe() -> (Process, HWND) {
    open_background(false)
}

fn open_background(contrast: bool) -> (Process, HWND) {
    // SAFETY: UI Automation bounds and captures are both physical on this thread.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let mut command = Command::new(std::env::current_exe().expect("current test executable"));
    command
        .args([
            "--ignored",
            "--exact",
            "--nocapture",
            "--",
            "host::tests::text::probe",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    if contrast {
        command.env(CONTRAST, "1");
    }
    let process = Process(command.spawn().expect("launch text probe process"));
    let window = wait_for(PROBE, || process.windows(PROBE).first().copied());
    // The last field to lay out.
    bounds(window, FILE);
    (process, window)
}

fn open_probe() -> (Process, HWND) {
    let process = Process(
        Command::new(std::env::current_exe().expect("current test executable"))
            .args([
                "--ignored",
                "--exact",
                "--nocapture",
                "--",
                "host::tests::text::probe",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .expect("launch text probe process"),
    );
    let window = wait_for(PROBE, || process.windows(PROBE).first().copied());
    in_foreground(window);
    (process, window)
}

#[test]
fn text_field_edits_unicode_by_grapheme_and_exposes_value_caret_and_selection() {
    let (mut process, window) = open_probe();
    with_named_element(window, FIELD, |field| unsafe {
        assert_eq!(field.CurrentControlType().ok()?, UIA_EditControlTypeId);
        Some(())
    });
    keys(window, &[VK_TAB]);
    wait_for("keyboard focus in the field", || {
        focused(window, FIELD).then_some(())
    });

    // Vietnamese precomposed letters, a combining accent and an emoji with a
    // skin-tone modifier, typed as real keyboard input.
    type_text(window, "Việt e\u{301}👍🏽");
    field_state(window, "Việt e\u{301}👍🏽", "Việt e\u{301}👍🏽", "");

    // The caret moves and deletes whole grapheme clusters.
    keys(window, &[VK_LEFT]);
    field_state(window, "Việt e\u{301}👍🏽", "Việt e\u{301}", "");
    keys(window, &[VK_BACK]);
    field_state(window, "Việt 👍🏽", "Việt ", "");
    shift_right(window);
    field_state(window, "Việt 👍🏽", "Việt 👍🏽", "👍🏽");

    // A selection made through UI Automation becomes the field's selection,
    // which typing then replaces.
    with_named_element(window, FIELD, |field| unsafe {
        let text = text_pattern(&field)?;
        let range = text.DocumentRange().ok()?;
        range
            .MoveEndpointByRange(
                TextPatternRangeEndpoint_End,
                &range,
                TextPatternRangeEndpoint_Start,
            )
            .ok()?;
        range
            .MoveEndpointByUnit(TextPatternRangeEndpoint_End, TextUnit_Character, 3)
            .ok()?;
        range
            .MoveEndpointByUnit(TextPatternRangeEndpoint_Start, TextUnit_Character, 1)
            .ok()?;
        assert_eq!(range.GetText(-1).ok()?.to_string(), "iệ");
        range.Select().ok()
    });
    field_state(window, "Việt 👍🏽", "Việ", "iệ");
    type_text(window, "X");
    field_state(window, "VXt 👍🏽", "VX", "");

    // Value pattern writes replace the content and leave the caret at its end.
    with_named_element(window, FIELD, |field| unsafe {
        let value: IUIAutomationValuePattern =
            field.GetCurrentPatternAs(UIA_ValuePatternId).ok()?;
        value.SetValue(&BSTR::from("Đà Nẵng")).ok()
    });
    field_state(window, "Đà Nẵng", "Đà Nẵng", "");
    close(window);
    assert!(process.exit().success());
}

#[test]
fn a_field_submits_only_valid_text_and_shows_the_correction_beside_it() {
    let (mut process, window) = open_background_probe();
    // SAFETY: Reads properties of an element of the probe's window.
    with_named_element(window, FIELD, |field| unsafe {
        assert_eq!(field.CurrentControlType().ok()?, UIA_EditControlTypeId);
        assert!(field.CurrentIsRequiredForForm().ok()?.as_bool());
        assert_eq!(field.CurrentHelpText().ok()?.to_string(), "Light novels");
        Some(())
    });
    assert_eq!(description(window, FIELD), "");
    let document = bounds(window, DOCUMENT);

    // Enter on an empty required field submits nothing and states the fix
    // beside the field, in its description and in an assertive live region.
    press(window, usize::from(VK_TAB));
    press(window, usize::from(VK_RETURN));
    with_named_element(window, EMPTY_NAME, |_| Some(()));
    assert_eq!(description(window, FIELD), EMPTY_NAME);
    // An edit that changes nothing is not an edit: the message stays. The
    // Escape that follows is a barrier for the Backspace.
    press(window, usize::from(VK_BACK));
    press(window, usize::from(VK_ESCAPE));
    with_named_element(window, "Cancelled (1)", |_| Some(()));
    assert_eq!(description(window, FIELD), EMPTY_NAME);
    with_named_element(window, "Committed “”", |_| Some(()));
    // The message's line was reserved: nothing below the field moved.
    assert_eq!(coordinates(bounds(window, DOCUMENT)), coordinates(document));

    // Editing clears the message; invalid text is kept exactly as typed and
    // still not submitted.
    post_text(window, "Tiểu thuyết/1");
    with_named_element(window, "Committed “Tiểu thuyết/1”", |_| Some(()));
    wait_for("the message to clear", || {
        description(window, FIELD).is_empty().then_some(())
    });
    press(window, usize::from(VK_RETURN));
    with_named_element(window, INVALID_NAME, |_| Some(()));
    assert_eq!(field_value(window), "Tiểu thuyết/1");

    // Corrected text submits once, and the message clears.
    press(window, usize::from(VK_BACK));
    press(window, usize::from(VK_BACK));
    press(window, usize::from(VK_RETURN));
    // The count shows that no earlier Enter submitted.
    with_named_element(window, "Submitted “Tiểu thuyết” (1)", |_| Some(()));
    assert_eq!(description(window, FIELD), "");
    press(window, usize::from(VK_ESCAPE));
    with_named_element(window, "Cancelled (2)", |_| Some(()));
    assert_eq!(field_value(window), "Tiểu thuyết");

    // Assistive technology cannot store a line break or control character.
    with_named_element(window, FIELD, |field| unsafe {
        let value: IUIAutomationValuePattern =
            field.GetCurrentPatternAs(UIA_ValuePatternId).ok()?;
        value.SetValue(&BSTR::from("Light\r\nnovels\u{7}")).ok()
    });
    with_named_element(window, "Committed “Light  novels”", |_| Some(()));
    close(window);
    assert!(process.exit().success());
}

#[test]
fn a_long_value_scrolls_to_keep_the_caret_in_view() {
    let (mut process, window) = open_background_probe();
    press(window, usize::from(VK_TAB));
    let long = "Một tên kho lưu trữ rất dài để kiểm tra việc cuộn ngang 👍🏽 cuối";
    post_text(window, long);
    with_named_element(window, &format!("Committed “{long}”"), |_| Some(()));
    let field = bounds(window, FIELD);
    let characters = character_count(window);
    // The caret is at the end, so the last character is in view.
    wait_for("the last character in view", || {
        character_within(window, characters - 1, field).then_some(())
    });
    assert!(
        !character_within(window, 0, field),
        "the start scrolled out"
    );
    press(window, usize::from(VK_HOME));
    wait_for("the first character in view", || {
        character_within(window, 0, field).then_some(())
    });
    press(window, usize::from(VK_END));
    wait_for("the last character in view again", || {
        character_within(window, characters - 1, field).then_some(())
    });
    close(window);
    assert!(process.exit().success());
}

#[test]
fn search_clears_in_place_and_keeps_focus_in_the_query() {
    let (mut process, window) = open_background_probe();
    // SAFETY: Reads properties of an element of the probe's window.
    with_named_element(window, SEARCH, |search| unsafe {
        assert_eq!(search.CurrentControlType().ok()?, UIA_EditControlTypeId);
        assert_eq!(search.CurrentAriaRole().ok()?.to_string(), "searchbox");
        Some(())
    });
    let query = bounds(window, SEARCH);
    // Pointer focus shows no keyboard focus indicator.
    click_into(window, SEARCH);
    post_text(window, "Việt");
    with_named_element(window, "Query “Việt”", |_| Some(()));
    let clear = bounds(window, CLEAR);
    assert_eq!(
        coordinates(bounds(window, SEARCH)),
        coordinates(query),
        "the query did not move"
    );
    let around = |rect: RECT| RECT {
        left: rect.left - 8,
        top: rect.top - 8,
        right: rect.right + 8,
        bottom: rect.bottom + 8,
    };
    let snapshot = || wait_for("a capture", || capture(window));
    assert_eq!(count(&snapshot(), around(query), FOCUS), 0);

    // Tab reaches the clear action with a visible indicator; it empties the
    // query, disappears and leaves typing in the field.
    press(window, usize::from(VK_TAB));
    wait_for("the focus indicator on the clear action", || {
        (count(&snapshot(), around(clear), FOCUS) > 20).then_some(())
    });
    press(window, usize::from(VK_RETURN));
    with_named_element(window, "Query “”", |_| Some(()));
    assert_eq!(
        coordinates(bounds(window, SEARCH)),
        coordinates(query),
        "the query did not move"
    );
    post_text(window, "X");
    with_named_element(window, "Query “X”", |_| Some(()));
    close(window);
    assert!(process.exit().success());
}

#[test]
fn unavailable_and_blocked_fields_refuse_edits_and_a_blocked_one_stays_reachable() {
    let (mut process, window) = open_background_probe();
    // SAFETY: Reads properties of elements of the probe's window.
    with_named_element(window, LOCATION, |location| unsafe {
        assert!(!location.CurrentIsEnabled().ok()?.as_bool());
        assert!(!location.CurrentIsKeyboardFocusable().ok()?.as_bool());
        Some(())
    });
    with_named_element(window, FILE, |file| unsafe {
        assert!(file.CurrentIsEnabled().ok()?.as_bool());
        assert!(file.CurrentIsKeyboardFocusable().ok()?.as_bool());
        let value: IUIAutomationValuePattern = file.GetCurrentPatternAs(UIA_ValuePatternId).ok()?;
        assert!(value.CurrentIsReadOnly().ok()?.as_bool());
        // Neither accepts a value from assistive technology.
        assert!(value.SetValue(&BSTR::from("Renamed.epub")).is_err());
        Some(())
    });
    assert_eq!(description(window, FILE), FILE_REASON);
    with_named_element(window, LOCATION, |location| unsafe {
        let value: IUIAutomationValuePattern =
            location.GetCurrentPatternAs(UIA_ValuePatternId).ok()?;
        assert!(value.SetValue(&BSTR::from("C:\\")).is_err());
        Some(())
    });

    // From the empty search field, Tab skips the unavailable field and
    // reaches the blocked one, which keeps its text whatever is typed.
    click_into(window, SEARCH);
    press(window, usize::from(VK_TAB));
    let file = bounds(window, FILE);
    let location = bounds(window, LOCATION);
    wait_for("the focus indicator on the blocked field", || {
        let shot = wait_for("a capture", || capture(window));
        (count(&shot, outline(file), FOCUS) > 40 && count(&shot, outline(location), FOCUS) == 0)
            .then_some(())
    });
    // Each of these would change an editable field's text.
    press(window, usize::from(VK_BACK));
    press(window, usize::from(VK_HOME));
    press(window, usize::from(VK_DELETE));
    post_text(window, "x");
    // A barrier: the search field, focused again, receives later typing.
    click_into(window, SEARCH);
    post_text(window, "y");
    with_named_element(window, "Query “y”", |_| Some(()));
    assert_eq!(value_of(window, FILE), "Chương một.epub");
    assert_eq!(value_of(window, LOCATION), "D:\\Books");
    close(window);
    assert!(process.exit().success());
}

#[test]
fn a_contrast_theme_draws_fields_and_their_selection_in_system_colors() {
    let (mut process, window) = open_background(true);
    let [window_text, highlight, gray_text] =
        [SYSTEM.window_text, SYSTEM.highlight, SYSTEM.gray_text].map(rgb);
    let snapshot = || wait_for("a capture", || capture(window));
    // Every field shows its boundary in the text color; the unavailable one
    // uses the system's disabled color instead of opacity.
    let search = outline(bounds(window, SEARCH));
    let location = outline(bounds(window, LOCATION));
    wait_for("the contrast fields", || {
        let shot = snapshot();
        (count(&shot, search, window_text) > 100 && count(&shot, location, gray_text) > 100)
            .then_some(())
    });
    assert_eq!(count(&snapshot(), location, window_text), 0);

    // Selected text is HighlightText on Highlight.
    press(window, usize::from(VK_TAB));
    with_named_element(window, FIELD, |field| unsafe {
        let value: IUIAutomationValuePattern =
            field.GetCurrentPatternAs(UIA_ValuePatternId).ok()?;
        value.SetValue(&BSTR::from("Đà Nẵng")).ok()
    });
    // Selected once the tree exposes the new text.
    wait_for("the new value", || {
        (value_of(window, FIELD) == "Đà Nẵng").then_some(())
    });
    with_named_element(window, FIELD, |field| unsafe {
        text_pattern(&field)?.DocumentRange().ok()?.Select().ok()
    });
    field_state(window, "Đà Nẵng", "Đà Nẵng", "Đà Nẵng");
    let field = bounds(window, FIELD);
    wait_for("the selection in system colors", || {
        let shot = snapshot();
        // Antialiased glyphs: dark pixels within the Highlight fill, which
        // only HighlightText text makes there, rather than exact matches.
        let painted = || {
            (field.top..field.bottom)
                .flat_map(|y| (field.left..field.right).map(move |x| (x, y)))
                .filter(|&(x, y)| shot.pixel(x, y) == highlight)
        };
        let (Some(left), Some(right), Some(top), Some(bottom)) = (
            painted().map(|(x, _)| x).min(),
            painted().map(|(x, _)| x).max(),
            painted().map(|(_, y)| y).min(),
            painted().map(|(_, y)| y).max(),
        ) else {
            return None;
        };
        let dark = (top..=bottom)
            .flat_map(|y| (left..=right).map(move |x| (x, y)))
            .filter(|&(x, y)| {
                let pixel = shot.pixel(x, y);
                [pixel >> 16, pixel >> 8, pixel]
                    .iter()
                    .all(|channel| channel & 0xFF < 0x60)
            })
            .count();
        (count(&shot, field, highlight) > 100 && dark > 20).then_some(())
    });
    close(window);
    assert!(process.exit().success());
}

/// Clicks into a field and waits until it paints as focused, the frame in
/// which it starts receiving characters.
fn click_into(window: HWND, label: &str) {
    click(window, label);
    let field = outline(bounds(window, label));
    wait_for("the focused border", || {
        let shot = wait_for("a capture", || capture(window));
        (count(&shot, field, ACCENT) > 40).then_some(())
    });
}

/// The band around a field's text area where its outline and ring lie.
fn outline(rect: RECT) -> RECT {
    RECT {
        left: rect.left - 24,
        top: rect.top - 8,
        right: rect.right + 48,
        bottom: rect.bottom + 8,
    }
}

fn description(window: HWND, label: &str) -> String {
    // SAFETY: Reads a property of an element of the probe's window.
    with_named_element(window, label, |element| unsafe {
        let value = element
            .GetCurrentPropertyValue(UIA_FullDescriptionPropertyId)
            .ok()?;
        Some(BSTR::try_from(&value).map_or(String::new(), |text| text.to_string()))
    })
}

fn value_of(window: HWND, label: &str) -> String {
    with_named_element(window, label, |field| unsafe {
        let value: IUIAutomationValuePattern =
            field.GetCurrentPatternAs(UIA_ValuePatternId).ok()?;
        Some(value.CurrentValue().ok()?.to_string())
    })
}

/// The field's characters, which are grapheme clusters.
fn character_count(window: HWND) -> usize {
    with_named_element(window, FIELD, |element| unsafe {
        let range = text_pattern(&element)?.DocumentRange().ok()?;
        collapse(&range);
        usize::try_from(range.Move(TextUnit_Character, i32::MAX).ok()?).ok()
    })
}

/// Whether the field's `index`th character is painted inside `field`.
fn character_within(window: HWND, index: usize, field: RECT) -> bool {
    let mut origin = windows_sys::Win32::Foundation::POINT { x: 0, y: 0 };
    // SAFETY: Converts the client origin of this test's own live window.
    assert_ne!(
        unsafe { windows_sys::Win32::Graphics::Gdi::ClientToScreen(window, &mut origin) },
        0
    );
    with_named_element(window, FIELD, |element| {
        let text = text_pattern(&element)?;
        let character = characters_at(&text, index, 1)?;
        let Some([left, _, width, _]) = first_rectangle(&character) else {
            // A character outside the visible area has no rectangle.
            return Some(false);
        };
        let left = left - f64::from(origin.x);
        Some(left >= f64::from(field.left) - 1.0 && left + width <= f64::from(field.right) + 1.0)
    })
}

/// Posts `text` as character messages, one UTF-16 unit each, as a keyboard
/// layout delivers it; no foreground is needed.
fn post_text(window: HWND, text: &str) {
    for unit in text.encode_utf16() {
        // SAFETY: Posts an ordinary character message to the probe's window.
        assert_ne!(
            unsafe { PostMessageW(window, WM_CHAR, usize::from(unit), 1) },
            0
        );
    }
}

#[test]
fn keyboard_editing_moves_by_word_undoes_and_round_trips_the_clipboard() {
    let (mut process, window) = open_probe();
    keys(window, &[VK_TAB]);
    wait_for("keyboard focus in the field", || {
        focused(window, FIELD).then_some(())
    });
    type_text(window, "Tiếng Việt hay");
    field_state(window, "Tiếng Việt hay", "Tiếng Việt hay", "");

    // Ctrl+Left and Ctrl+Shift+Right move and select by word.
    chord(window, VK_CONTROL, VK_LEFT);
    field_state(window, "Tiếng Việt hay", "Tiếng Việt ", "");
    chord(window, VK_CONTROL, VK_LEFT);
    field_state(window, "Tiếng Việt hay", "Tiếng ", "");
    send(
        window,
        vec![
            keyboard(VK_CONTROL, 0, 0),
            keyboard(VK_SHIFT, 0, 0),
            keyboard(VK_RIGHT, 0, 0),
            keyboard(VK_RIGHT, 0, KEYEVENTF_KEYUP),
            keyboard(VK_SHIFT, 0, KEYEVENTF_KEYUP),
            keyboard(VK_CONTROL, 0, KEYEVENTF_KEYUP),
        ],
    );
    field_state(window, "Tiếng Việt hay", "Tiếng Việt ", "Việt ");

    // Copy, then paste at the end.
    chord(window, VK_CONTROL, b'C'.into());
    keys(window, &[VK_END]);
    chord(window, VK_CONTROL, b'V'.into());
    field_state(window, "Tiếng Việt hayViệt ", "Tiếng Việt hayViệt ", "");

    // Undo reverses the paste, then the typing as one step; redo replays.
    chord(window, VK_CONTROL, b'Z'.into());
    field_state(window, "Tiếng Việt hay", "Tiếng Việt hay", "");
    chord(window, VK_CONTROL, b'Z'.into());
    field_state(window, "", "", "");
    chord(window, VK_CONTROL, b'Y'.into());
    field_state(window, "Tiếng Việt hay", "Tiếng Việt hay", "");
    chord(window, VK_CONTROL, b'Y'.into());
    field_state(window, "Tiếng Việt hayViệt ", "Tiếng Việt hayViệt ", "");

    // Ctrl+Backspace and Ctrl+Delete remove a word on either side.
    chord(window, VK_CONTROL, VK_BACK);
    field_state(window, "Tiếng Việt ", "Tiếng Việt ", "");
    keys(window, &[VK_HOME]);
    chord(window, VK_CONTROL, VK_DELETE);
    field_state(window, "Việt ", "", "");

    // Cut empties the selection to the clipboard; paste restores it.
    send(
        window,
        vec![
            keyboard(VK_SHIFT, 0, 0),
            keyboard(VK_END, 0, 0),
            keyboard(VK_END, 0, KEYEVENTF_KEYUP),
            keyboard(VK_SHIFT, 0, KEYEVENTF_KEYUP),
        ],
    );
    field_state(window, "Việt ", "Việt ", "Việt ");
    chord(window, VK_CONTROL, b'X'.into());
    field_state(window, "", "", "");
    chord(window, VK_CONTROL, b'V'.into());
    field_state(window, "Việt ", "Việt ", "");
    with_named_element(window, "Committed “Việt ”", |_| Some(()));
    close(window);
    assert!(process.exit().success());
}

/// Run in an isolated session where the Japanese input language is installed:
/// `cargo test --locked --release -p archeion --bin archeion --features native-tests -- --ignored --exact --test-threads 1 host::tests::text::ime_composition_commits_and_cancels_in_the_text_field`
#[test]
#[ignore = "requires the Microsoft Japanese IME (Japanese input language installed)"]
fn ime_composition_commits_and_cancels_in_the_text_field() {
    let (mut process, window) = open_probe();
    keys(window, &[VK_TAB]);
    wait_for("keyboard focus in the field", || {
        focused(window, FIELD).then_some(())
    });
    let japanese = JapaneseIme::activate(window);

    // Romaji composes Hiragana in the field and Enter commits its conversion.
    keys(window, &b"NIHONGO".map(u16::from));
    field_state(window, "にほんご", "にほんご", "");
    // A composition is not committed text, so the owner hears nothing yet.
    with_named_element(window, "Committed “”", |_| Some(()));
    // Space converts; the candidate order follows the IME's learning, so
    // further Spaces move through the candidates until 日本語.
    let mut polls = 0;
    wait_for("conversion to 日本語", || {
        if field_value(window) == "日本語" {
            return Some(());
        }
        if polls % 20 == 0 {
            keys(window, &[VK_SPACE]);
        }
        polls += 1;
        None
    });
    keys(window, &[VK_RETURN]);
    field_state(window, "日本語", "日本語", "");
    with_named_element(window, "Committed “日本語”", |_| Some(()));

    // Escape cancels a new composition and keeps the committed text.
    keys(window, &b"KA".map(u16::from));
    field_state(window, "日本語か", "日本語か", "");
    keys(window, &[VK_ESCAPE]);
    field_state(window, "日本語", "日本語", "");
    // A composition that focus leaves is committed in its field, not left
    // marked there. Windows' IME itself keeps the composition while the next
    // focused element also accepts text (a GPUI limitation recorded in
    // `.agent-work/gpui-f3.md`), so the search field is not checked here.
    keys(window, &b"KA".map(u16::from));
    field_state(window, "日本語か", "日本語か", "");
    click_into(window, SEARCH);
    with_named_element(window, "Committed “日本語か”", |_| Some(()));
    // Restored while the window can still receive the request.
    drop(japanese);
    // Neither the Enter that committed nor the Escape that cancelled reached
    // the field's owner: the next ones are the first.
    click_into(window, FIELD);
    keys(window, &[VK_RETURN]);
    with_named_element(window, "Submitted “日本語か” (1)", |_| Some(()));
    keys(window, &[VK_ESCAPE]);
    with_named_element(window, "Cancelled (1)", |_| Some(()));
    // Each committed composition is one undo step.
    chord(window, VK_CONTROL, b'Z'.into());
    field_state(window, "日本語", "日本語", "");
    chord(window, VK_CONTROL, b'Z'.into());
    field_state(window, "", "", "");
    close(window);
    assert!(process.exit().success());
}

#[test]
fn publication_text_exposes_structure_ranges_and_reports_selection_to_its_owner() {
    let (mut process, window) = open_probe();
    let all = format!("{HEADING}\n{PARAGRAPH}\n{BROKEN}\n");
    with_named_element(window, DOCUMENT, |document| unsafe {
        assert_eq!(
            document.CurrentControlType().ok()?,
            UIA_DocumentControlTypeId
        );
        let text = text_pattern(&document)?;
        let range = text.DocumentRange().ok()?;
        (range.GetText(-1).ok()? == all.as_str()).then_some(())
    });
    with_named_element(window, HEADING, |heading| unsafe {
        assert_eq!(heading.CurrentControlType().ok()?, UIA_TextControlTypeId);
        assert_eq!(
            heading.CurrentLocalizedControlType().ok()?.to_string(),
            "heading"
        );
        Some(())
    });

    with_named_element(window, DOCUMENT, |document| unsafe {
        let text = text_pattern(&document)?;
        let start = text.DocumentRange().ok()?;
        collapse(&start);
        // Paragraph, line and word navigation follow the painted blocks and
        // lines, including a hard line break inside a block.
        let paragraph = unit(&start, TextUnit_Paragraph, 1)?;
        assert_eq!(paragraph, format!("{PARAGRAPH}\n"));
        let line = unit(&start, TextUnit_Line, 1)?;
        assert!(
            PARAGRAPH.starts_with(&line) && line.len() < PARAGRAPH.len(),
            "first painted line of the wrapped paragraph: {line:?}"
        );
        // Punctuation is a word of its own, keeping trailing whitespace.
        assert_eq!(unit(&start, TextUnit_Word, 1)?, "một");
        assert_eq!(unit(&start, TextUnit_Word, 2)?, ": ");
        assert_eq!(unit(&start, TextUnit_Paragraph, 2)?, "Dòng đầu tiên\n");
        assert_eq!(
            unit(&start, TextUnit_Paragraph, 3)?,
            "Dòng sau ngắt dòng.\n"
        );
        Some(())
    });

    // Every painted line, wrapped or not, starts at the document's left edge
    // and lies within the document's bounds.
    with_named_element(window, DOCUMENT, |document| unsafe {
        let bounds = document.CurrentBoundingRectangle().ok()?;
        let text = text_pattern(&document)?;
        let range = text.DocumentRange().ok()?;
        collapse(&range);
        let mut lefts = Vec::new();
        loop {
            let line = range.Clone().ok()?;
            line.ExpandToEnclosingUnit(TextUnit_Line).ok()?;
            let [left, top, width, height] = first_rectangle(&line)?;
            let tolerance = 1.0;
            assert!(
                left >= f64::from(bounds.left) - tolerance
                    && top >= f64::from(bounds.top) - tolerance
                    && left + width <= f64::from(bounds.right) + tolerance
                    && top + height <= f64::from(bounds.bottom) + tolerance,
                "line {:?} at {:?} outside {bounds:?}",
                line.GetText(-1).ok()?.to_string(),
                [left, top, width, height]
            );
            lefts.push(left);
            if range.Move(TextUnit_Line, 1).ok()? != 1 {
                break;
            }
        }
        // The heading, the wrapped paragraph and the two broken lines.
        assert!(lefts.len() >= 5, "painted lines: {lefts:?}");
        assert!(
            lefts.iter().all(|left| (left - lefts[0]).abs() <= 1.0),
            "line starts: {lefts:?}"
        );
        Some(())
    });

    // Every character assistive technology moves by is a whole grapheme
    // cluster, so a combining sequence and an emoji modifier sequence are
    // each one character, and each character's painted bounds hit-test back
    // to it. AccessKit does not implement FindText, so ranges are located by
    // character index.
    let characters = with_named_element(window, DOCUMENT, |document| unsafe {
        let text = text_pattern(&document)?;
        let range = text.DocumentRange().ok()?;
        collapse(&range);
        let mut characters = Vec::new();
        loop {
            let character = range.Clone().ok()?;
            character.ExpandToEnclosingUnit(TextUnit_Character).ok()?;
            characters.push(character.GetText(-1).ok()?.to_string());
            if range.Move(TextUnit_Character, 1).ok()? != 1 {
                return Some(characters);
            }
        }
    });
    assert_eq!(characters.concat(), all);
    for expected in ["e\u{301}", "👍🏽", "日"] {
        let index = characters.iter().position(|c| c == expected).unwrap();
        with_named_element(window, DOCUMENT, |document| unsafe {
            let text = text_pattern(&document)?;
            let character = characters_at(&text, index, 1)?;
            let hit = text
                .RangeFromPoint(first_rectangle_center(&character)?)
                .ok()?;
            hit.ExpandToEnclosingUnit(TextUnit_Character).ok()?;
            assert_eq!(hit.GetText(-1).ok()?.to_string(), expected, "hit test");
            Some(())
        });
    }

    // Assistive technology selects a range; the owner receives its logical
    // location and the document then exposes the owner's selection.
    let word = "cafe\u{301}";
    let start = PARAGRAPH.find(word).unwrap();
    let index = (0..characters.len() - 4)
        .find(|i| characters[*i..*i + 4].concat() == word)
        .unwrap();
    with_named_element(window, DOCUMENT, |document| unsafe {
        characters_at(&text_pattern(&document)?, index, 4)?
            .Select()
            .ok()
    });
    let status = format!(
        "Selected from block 1 byte {start} to block 1 byte {}",
        start + word.len()
    );
    with_named_element(window, &status, |_| Some(()));
    with_named_element(window, DOCUMENT, |document| unsafe {
        let selection = text_pattern(&document)?
            .GetSelection()
            .ok()?
            .GetElement(0)
            .ok()?;
        (selection.GetText(-1).ok()? == word).then_some(())
    });

    // The document takes keyboard focus after the field.
    keys(window, &[VK_TAB, VK_TAB]);
    wait_for("keyboard focus in the document", || {
        focused(window, DOCUMENT).then_some(())
    });
    close(window);
    assert!(process.exit().success());
}

fn text_pattern(element: &IUIAutomationElement) -> Option<IUIAutomationTextPattern> {
    // SAFETY: Called on the UI Automation worker that owns `element`.
    unsafe { element.GetCurrentPatternAs(UIA_TextPatternId).ok() }
}

/// The `count` characters from character `index` of the document.
fn characters_at(
    text: &IUIAutomationTextPattern,
    index: usize,
    count: i32,
) -> Option<IUIAutomationTextRange> {
    // SAFETY: Called on the UI Automation worker that owns `text`.
    unsafe {
        let range = text.DocumentRange().ok()?;
        collapse(&range);
        let index = i32::try_from(index).ok()?;
        (index == 0 || range.Move(TextUnit_Character, index).ok()? == index).then_some(())?;
        range
            .MoveEndpointByUnit(TextPatternRangeEndpoint_End, TextUnit_Character, count)
            .ok()?;
        Some(range)
    }
}

fn collapse(range: &IUIAutomationTextRange) {
    // SAFETY: Called on the UI Automation worker that owns `range`.
    unsafe {
        range
            .MoveEndpointByRange(
                TextPatternRangeEndpoint_End,
                range,
                TextPatternRangeEndpoint_Start,
            )
            .unwrap();
    }
}

/// The text of the `count`th unit after the collapsed `start`.
fn unit(start: &IUIAutomationTextRange, unit: TextUnit, count: i32) -> Option<String> {
    // SAFETY: Called on the UI Automation worker that owns `start`.
    unsafe {
        let range = start.Clone().ok()?;
        assert_eq!(range.Move(unit, count).ok()?, count);
        range.ExpandToEnclosingUnit(unit).ok()?;
        Some(range.GetText(-1).ok()?.to_string())
    }
}

/// The left, top, width and height of the first rectangle of `range`.
fn first_rectangle(range: &IUIAutomationTextRange) -> Option<[f64; 4]> {
    // SAFETY: The array holds left, top, width and height doubles per
    // rectangle and is destroyed after it is read.
    unsafe {
        let array = range.GetBoundingRectangles().ok()?;
        let upper = SafeArrayGetUBound(array, 1).ok()?;
        let mut data = null_mut();
        SafeArrayAccessData(array, &mut data).ok()?;
        let values = std::slice::from_raw_parts(data.cast::<f64>(), (upper + 1) as usize);
        let first = values.first_chunk::<4>().copied();
        SafeArrayUnaccessData(array).ok()?;
        SafeArrayDestroy(array).ok()?;
        first
    }
}

fn first_rectangle_center(range: &IUIAutomationTextRange) -> Option<AutomationPoint> {
    let [left, top, width, height] = first_rectangle(range)?;
    Some(AutomationPoint {
        x: (left + width / 2.0) as i32,
        y: (top + height / 2.0) as i32,
    })
}

fn field_value(window: HWND) -> String {
    with_named_element(window, FIELD, |field| unsafe {
        let value: IUIAutomationValuePattern =
            field.GetCurrentPatternAs(UIA_ValuePatternId).ok()?;
        Some(value.CurrentValue().ok()?.to_string())
    })
}

/// Waits until the field holds `value`, the text before its caret is
/// `before_caret` and the selected text is `selected`.
fn field_state(window: HWND, value: &str, before_caret: &str, selected: &str) {
    let expected = (
        value.to_owned(),
        before_caret.to_owned(),
        selected.to_owned(),
    );
    let mut last = None;
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        with_named_element(window, FIELD, |field| unsafe {
            let text = text_pattern(&field)?;
            let selection = text.GetSelection().ok()?.GetElement(0).ok()?;
            let before = selection.Clone().ok()?;
            before
                .MoveEndpointByRange(
                    TextPatternRangeEndpoint_Start,
                    &text.DocumentRange().ok()?,
                    TextPatternRangeEndpoint_Start,
                )
                .ok()?;
            let value: IUIAutomationValuePattern =
                field.GetCurrentPatternAs(UIA_ValuePatternId).ok()?;
            let state = (
                value.CurrentValue().ok()?.to_string(),
                caret_text(&before, &selection)?,
                selection.GetText(-1).ok()?.to_string(),
            );
            let matched = state == expected;
            last = Some(state);
            matched.then_some(())
        })
    }));
    if result.is_err() {
        panic!("field state: expected {expected:?}, last {last:?}");
    }
}

/// The text from the field's start to its caret, the selection's end.
fn caret_text(
    before: &IUIAutomationTextRange,
    selection: &IUIAutomationTextRange,
) -> Option<String> {
    // SAFETY: Called on the UI Automation worker that owns both ranges.
    unsafe {
        before
            .MoveEndpointByRange(
                TextPatternRangeEndpoint_End,
                selection,
                TextPatternRangeEndpoint_End,
            )
            .ok()?;
        Some(before.GetText(-1).ok()?.to_string())
    }
}

/// Sends real key presses to the foreground probe window.
pub(super) fn keys(window: HWND, keys: &[u16]) {
    send(
        window,
        keys.iter()
            .flat_map(|key| [keyboard(*key, 0, 0), keyboard(*key, 0, KEYEVENTF_KEYUP)])
            .collect(),
    );
}

/// Presses `key` while `modifier` is held.
fn chord(window: HWND, modifier: u16, key: u16) {
    send(
        window,
        vec![
            keyboard(modifier, 0, 0),
            keyboard(key, 0, 0),
            keyboard(key, 0, KEYEVENTF_KEYUP),
            keyboard(modifier, 0, KEYEVENTF_KEYUP),
        ],
    );
}

fn shift_right(window: HWND) {
    send(
        window,
        vec![
            keyboard(VK_SHIFT, 0, 0),
            keyboard(VK_RIGHT, 0, 0),
            keyboard(VK_RIGHT, 0, KEYEVENTF_KEYUP),
            keyboard(VK_SHIFT, 0, KEYEVENTF_KEYUP),
        ],
    );
}

/// Types `text` as Unicode keyboard input, one UTF-16 unit per key.
fn type_text(window: HWND, text: &str) {
    send(
        window,
        text.encode_utf16()
            .flat_map(|unit| {
                [
                    keyboard(0, unit, KEYEVENTF_UNICODE),
                    keyboard(0, unit, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP),
                ]
            })
            .collect(),
    );
}

pub(super) fn keyboard(key: u16, scan: u16, flags: u32) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: key,
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

pub(super) fn send(window: HWND, inputs: Vec<INPUT>) {
    // Input goes to whichever window is in the foreground.
    in_foreground(window);
    // SAFETY: `inputs` is a valid array of keyboard inputs.
    let sent = unsafe {
        SendInput(
            inputs.len() as u32,
            inputs.as_ptr(),
            std::mem::size_of::<INPUT>() as i32,
        )
    };
    assert_eq!(sent as usize, inputs.len(), "input blocked");
}

const WM_INPUTLANGCHANGEREQUEST: u32 = 0x0050;
const WM_IME_CONTROL: u32 = 0x0283;
const IMC_SETCONVERSIONMODE: usize = 0x0002;
const IMC_GETOPENSTATUS: usize = 0x0005;
const IMC_SETOPENSTATUS: usize = 0x0006;
/// Hiragana with romaji input: native, full-width and roman modes.
const HIRAGANA_ROMAJI: isize = 0x0001 | 0x0008 | 0x0010;
const JAPANESE: isize = 0x0411_0411;

/// The installed Microsoft Japanese IME, opened in the probe window. The
/// probe's previous input language is restored when this is dropped.
struct JapaneseIme {
    window: HWND,
    previous: isize,
}

impl JapaneseIme {
    fn activate(window: HWND) -> Self {
        // SAFETY: Reads the layout of the probe's UI thread and posts a
        // language change request to the probe's own window.
        let thread = unsafe { GetWindowThreadProcessId(window, null_mut()) };
        let previous = unsafe { GetKeyboardLayout(thread) } as isize;
        assert_ne!(
            unsafe { PostMessageW(window, WM_INPUTLANGCHANGEREQUEST, 0, JAPANESE) },
            0
        );
        let ime = Self { window, previous };
        wait_for(
            "the Microsoft Japanese IME (Japanese input language must be installed)",
            // SAFETY: Reads the keyboard layout of the probe's UI thread.
            || (unsafe { GetKeyboardLayout(thread) } as isize & 0xffff == 0x0411).then_some(()),
        );
        // The Microsoft IME turns on in response to this key, not to an
        // open-status request, once the language change has reached it. The
        // key only turns the IME on, so repeating it is harmless.
        let mut attempts = 0;
        wait_for("the IME turned on", || {
            if ime.control(IMC_GETOPENSTATUS, 0) != 0 {
                return Some(());
            }
            if attempts % 20 == 0 {
                keys(window, &[VK_IME_ON]);
            }
            attempts += 1;
            None
        });
        ime.control(IMC_SETCONVERSIONMODE, HIRAGANA_ROMAJI);
        ime
    }

    fn control(&self, command: usize, value: isize) -> isize {
        // SAFETY: Sends an IME control request to the probe window's default
        // IME window, which belongs to the probe process.
        unsafe {
            let ime = ImmGetDefaultIMEWnd(self.window);
            assert!(!ime.is_null(), "no IME window");
            SendMessageW(ime, WM_IME_CONTROL, command, value)
        }
    }
}

impl Drop for JapaneseIme {
    fn drop(&mut self) {
        // SAFETY: Closes the IME and restores the input language of the
        // probe window, if it is still open; failures leave nothing to undo.
        unsafe {
            let ime = ImmGetDefaultIMEWnd(self.window);
            if !ime.is_null() {
                SendMessageW(ime, WM_IME_CONTROL, IMC_SETOPENSTATUS, 0);
            }
            PostMessageW(self.window, WM_INPUTLANGCHANGEREQUEST, 0, self.previous);
        }
    }
}
