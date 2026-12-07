//! Text input and publication text through the native platform text input
//! (IME) and UI Automation text providers.
//!
//! The probe window composes the production `ui` text field and `renderer`
//! publication text in this test process. It stands in for the feature views
//! that adopt them later: as their navigation owner, it keeps the selection
//! the renderer reports and passes it back for display.

use gpui::{
    AppContext, Context, Entity, FocusHandle, InteractiveElement, IntoElement, ParentElement,
    Render, Styled, Window, WindowBounds, WindowOptions, div, px, size,
};
use renderer::{BlockKind, TextBlock, TextRange};
use ui::TextInput;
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
            UIA_TextControlTypeId, UIA_TextPatternId, UIA_ValuePatternId,
        },
    },
    core::BSTR,
};
use windows_sys::Win32::UI::{
    Input::{
        Ime::ImmGetDefaultIMEWnd,
        KeyboardAndMouse::{
            GetKeyboardLayout, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP,
            KEYEVENTF_UNICODE, SendInput, VK_BACK, VK_ESCAPE, VK_IME_ON, VK_LEFT, VK_RETURN,
            VK_RIGHT, VK_SHIFT, VK_SPACE, VK_TAB,
        },
    },
    WindowsAndMessaging::SendMessageW,
};

use super::{
    accessibility::{focused, in_foreground},
    *,
};

const PROBE: &str = "Archeion text probe";
const FIELD: &str = "Archive name";
const DOCUMENT: &str = "Representative publication";
const HEADING: &str = "Chương một: Tiếng Việt";
const PARAGRAPH: &str = "Người đọc có thể chọn từng từ, kể cả cafe\u{301}, 日本語のテキスト và 👍🏽 trên nhiều dòng của cùng một đoạn văn.";
const BROKEN: &str = "Dòng đầu tiên\nDòng sau ngắt dòng.";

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

struct Probe {
    navigation: FocusHandle,
    field: Entity<TextInput>,
    document: FocusHandle,
    blocks: Vec<TextBlock>,
    selection: Option<TextRange>,
}

impl Render for Probe {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let probe = cx.entity().downgrade();
        let status = self.selection.map(|range| {
            format!(
                "Selected from block {} byte {} to block {} byte {}",
                range.anchor.block, range.anchor.offset, range.focus.block, range.focus.offset
            )
            .into()
        });
        div()
            .id("probe")
            .track_focus(&self.navigation)
            .size_full()
            .flex()
            .flex_col()
            .gap_4()
            .p_6()
            .text_base()
            .on_key_down(|event, window, cx| {
                if event.keystroke.key == "tab" {
                    window.focus_next(cx);
                    cx.stop_propagation();
                }
            })
            .child(self.field.clone())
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
            .child(ui::status("selection", status, cx.global::<ui::Theme>()))
    }
}

#[test]
#[ignore = "child process entry point"]
fn probe() {
    configure_dpi().unwrap();
    gpui_platform::application().run(|cx| {
        ui::register_fonts(cx).unwrap();
        ui::bind_text_input_keys(cx);
        cx.set_global(super::controls::probe_theme(ui::Density::Comfortable));
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(gpui::Bounds::centered(
                None,
                size(px(560.), px(560.)),
                cx,
            ))),
            ..Default::default()
        };
        cx.open_window(options, |window, cx| {
            window.set_window_title(PROBE);
            let navigation = cx.focus_handle();
            window.focus(&navigation, cx);
            cx.new(|cx| Probe {
                navigation,
                field: cx.new(|cx| TextInput::new("archive-name", FIELD, cx)),
                document: cx.focus_handle(),
                blocks: blocks(),
                selection: None,
            })
        })
        .unwrap();
        cx.activate(true);
    });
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

/// Run where the Japanese input language is installed:
/// `cargo test -p archeion -- --ignored --exact host::tests::text::ime_composition_commits_and_cancels_in_the_text_field`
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

    // Escape cancels a new composition and keeps the committed text.
    keys(window, &b"KA".map(u16::from));
    field_state(window, "日本語か", "日本語か", "");
    keys(window, &[VK_ESCAPE]);
    field_state(window, "日本語", "日本語", "");
    // Restored while the window can still receive the request.
    drop(japanese);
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
