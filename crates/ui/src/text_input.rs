use std::{cell::RefCell, ops::Range, rc::Rc};

use gpui::{
    AccessibleAction, App, Bounds, BoxShadow, ClipboardItem, Context, CursorStyle, Element,
    ElementId, ElementInputHandler, Entity, EntityInputHandler, EventEmitter, FocusHandle,
    GlobalElementId, Hsla, InspectorElementId, InteractiveElement, IntoElement, KeyBinding,
    LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, ParentElement, Pixels, Point, Render,
    Role, ShapedLine, SharedString, StatefulInteractiveElement, Style, Styled, Subscription,
    TextRun, UTF16Selection, UnderlineStyle, Window, accesskit::ActionData, accesskit::Live,
    actions, div, fill, point, prelude::FluentBuilder, px, relative, size,
};
use unicode_segmentation::UnicodeSegmentation;

use crate::{
    Availability, Control, ControlSize, FocusModality, IconRole, Menu, MenuItem, Theme, TypeRole,
    Typography,
    controls::{faded, transparent},
    icon, icon_button,
    layout::{BORDER, radius},
    scroll,
    text::{Line, Runs},
};

actions!(
    text_input,
    [
        Backspace,
        Delete,
        DeleteWordLeft,
        DeleteWordRight,
        Left,
        Right,
        WordLeft,
        WordRight,
        SelectLeft,
        SelectRight,
        SelectWordLeft,
        SelectWordRight,
        SelectAll,
        Home,
        End,
        SelectHome,
        SelectEnd,
        Paste,
        Cut,
        Copy,
        Undo,
        Redo,
        Submit,
        Cancel
    ]
);

const CONTEXT: &str = "TextInput";

/// Undo steps kept per field; older steps are dropped.
const HISTORY: usize = 100;
/// The width of the painted caret.
const CARET_WIDTH: Pixels = px(2.);

/// Whether keyboard focus is in a [`TextInput`], where typed keys, including
/// IME composition, belong to the text rather than to window commands.
pub fn text_entry_focused(window: &Window) -> bool {
    window
        .context_stack()
        .iter()
        .any(|context| context.contains(CONTEXT))
}

/// Binds the editing keys of every [`TextInput`]: the standard Windows edit
/// control keys (A11Y-006). Call once per application.
pub fn bind_text_input_keys(cx: &mut App) {
    let context = Some(CONTEXT);
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, context),
        KeyBinding::new("delete", Delete, context),
        KeyBinding::new("ctrl-backspace", DeleteWordLeft, context),
        KeyBinding::new("ctrl-delete", DeleteWordRight, context),
        KeyBinding::new("left", Left, context),
        KeyBinding::new("right", Right, context),
        KeyBinding::new("ctrl-left", WordLeft, context),
        KeyBinding::new("ctrl-right", WordRight, context),
        KeyBinding::new("shift-left", SelectLeft, context),
        KeyBinding::new("shift-right", SelectRight, context),
        KeyBinding::new("ctrl-shift-left", SelectWordLeft, context),
        KeyBinding::new("ctrl-shift-right", SelectWordRight, context),
        KeyBinding::new("ctrl-a", SelectAll, context),
        KeyBinding::new("home", Home, context),
        KeyBinding::new("end", End, context),
        KeyBinding::new("ctrl-home", Home, context),
        KeyBinding::new("ctrl-end", End, context),
        KeyBinding::new("shift-home", SelectHome, context),
        KeyBinding::new("shift-end", SelectEnd, context),
        KeyBinding::new("ctrl-shift-home", SelectHome, context),
        KeyBinding::new("ctrl-shift-end", SelectEnd, context),
        KeyBinding::new("ctrl-v", Paste, context),
        KeyBinding::new("shift-insert", Paste, context),
        KeyBinding::new("ctrl-x", Cut, context),
        KeyBinding::new("shift-delete", Cut, context),
        KeyBinding::new("ctrl-c", Copy, context),
        KeyBinding::new("ctrl-insert", Copy, context),
        KeyBinding::new("ctrl-z", Undo, context),
        KeyBinding::new("ctrl-y", Redo, context),
        KeyBinding::new("ctrl-shift-z", Redo, context),
        KeyBinding::new("enter", Submit, context),
        KeyBinding::new("escape", Cancel, context),
    ]);
}

/// What a [`TextInput`] reports to its owner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextInputEvent {
    /// The committed text changed. An IME composition in progress is not
    /// committed text, so it reports nothing until it ends.
    Changed,
    /// Enter on valid text. Invalid text shows its message instead.
    Submitted,
    /// Escape outside an IME composition. It also reaches the field's
    /// containers, so a dialog or popup can dismiss.
    Cancelled,
}

/// Checks text before it is submitted, returning the expected format or the
/// corrective action when it is not acceptable (COPY-007).
type Validate = Box<dyn Fn(&str) -> Result<(), SharedString>>;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// A labelled field: its label stays visible above it (CMP-012).
    Text,
    /// A search field: a search glyph states its purpose, and a clear action
    /// appears while it holds a query (CMP-013).
    Search,
}

/// The content, selection and caret direction before an edit.
#[derive(Clone)]
struct Snapshot {
    content: String,
    selection: Range<usize>,
    reversed: bool,
}

#[derive(Default)]
struct History {
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    /// Whether the last edit was typing, which later typing joins as one step.
    typing: bool,
}

/// A single-line text field.
///
/// Text input, including IME composition, arrives through GPUI's platform
/// input handler. The same content, caret and selection are exposed to
/// assistive technology as an AccessKit text input with one text run, so UI
/// Automation's Value and Text patterns read and select what is painted.
/// Offsets are UTF-8 byte offsets on grapheme boundaries, except inside an
/// IME composition, which the input method controls.
///
/// Text longer than the field scrolls horizontally to keep the caret in view.
/// Pasted, typed or assistive-technology text is kept on one line, so no
/// input can store a line break or control character.
pub struct TextInput {
    id: &'static str,
    kind: Kind,
    /// Whether the field heads the surface it sits in, without a boundary.
    header: bool,
    /// The row the field sits in shows its label.
    labelled: bool,
    label: SharedString,
    placeholder: Option<SharedString>,
    required: bool,
    validate: Option<Validate>,
    /// The message of the last rejected submission, until the next edit.
    error: Option<SharedString>,
    availability: Availability,
    modality: FocusModality,
    focus: FocusHandle,
    /// The search field's clear action.
    clear: Option<FocusHandle>,
    clear_label: SharedString,
    content: String,
    selection: Range<usize>,
    reversed: bool,
    marked: Option<Range<usize>>,
    selecting: bool,
    history: History,
    /// The text last reported to the owner, by `Changed` or `set_text`.
    committed: String,
    /// Ends a composition when focus leaves the field.
    blur: Option<Subscription>,
    /// How far the line is scrolled left to keep the caret in view.
    scroll: Pixels,
    /// The most recently painted line and its unscrolled bounds, for
    /// pointer, IME and AT geometry.
    painted: Option<(ShapedLine, Bounds<Pixels>)>,
}

impl EventEmitter<TextInputEvent> for TextInput {}

impl TextInput {
    /// A field named by its visible `label`.
    pub fn new(
        id: &'static str,
        label: impl Into<SharedString>,
        modality: &FocusModality,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            id,
            kind: Kind::Text,
            header: false,
            labelled: false,
            label: label.into(),
            placeholder: None,
            required: false,
            validate: None,
            error: None,
            availability: Availability::Available,
            modality: modality.clone(),
            focus: cx.focus_handle().tab_stop(true),
            clear: None,
            clear_label: SharedString::default(),
            content: String::new(),
            selection: 0..0,
            reversed: false,
            marked: None,
            selecting: false,
            history: History::default(),
            committed: String::new(),
            blur: None,
            scroll: px(0.),
            painted: None,
        }
    }

    /// A search field. `label` is its accessible name and `clear_label` names
    /// the action that empties it.
    pub fn search(
        id: &'static str,
        label: impl Into<SharedString>,
        clear_label: impl Into<SharedString>,
        modality: &FocusModality,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            kind: Kind::Search,
            clear: Some(cx.focus_handle().tab_stop(true)),
            clear_label: clear_label.into(),
            ..Self::new(id, label, modality, cx)
        }
    }

    /// Shows the field as the header of the surface it sits in, such as a
    /// picker's list: no boundary, fill or focus ring, so the surface is the
    /// field. Its glyph and placeholder state its purpose, and the caret,
    /// which is always painted while it has focus, shows where typing goes.
    pub fn header(mut self) -> Self {
        self.header = true;
        self
    }

    /// Leaves the visible label to the row the field sits in, such as a form
    /// row with the label and its description beside the field. The label
    /// stays the field's accessible name.
    pub fn labelled_by_row(mut self) -> Self {
        self.labelled = true;
        self
    }

    /// Example or format text shown while the field is empty. It never
    /// replaces the label (COPY-007).
    pub fn placeholder(mut self, placeholder: impl Into<SharedString>) -> Self {
        self.placeholder = Some(placeholder.into());
        self
    }

    /// Updates a search field's prompt when its owning destination changes.
    /// The entered text and undo history stay intact.
    pub fn set_search_prompt(&mut self, prompt: &'static str, cx: &mut Context<Self>) {
        if self.label.as_ref() != prompt {
            self.label = prompt.into();
            self.placeholder = Some(prompt.into());
            cx.notify();
        }
    }

    pub fn required(mut self) -> Self {
        self.required = true;
        self
    }

    /// Checks the text on Enter. The field reserves a line below it for the
    /// message, so showing one never moves the actions around it (CMP-012).
    pub fn validate(
        mut self,
        validate: impl Fn(&str) -> Result<(), SharedString> + 'static,
    ) -> Self {
        self.validate = Some(Box::new(validate));
        self
    }

    pub fn text(&self) -> &str {
        &self.content
    }

    pub fn focus_handle(&self) -> &FocusHandle {
        &self.focus
    }

    /// Replaces the text on the owner's behalf, such as when a rename starts
    /// from the current name. It starts a new undo history and reports no
    /// change, since the owner made it.
    pub fn set_text(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.content = single_line(text);
        let end = self.content.len();
        self.selection = end..end;
        self.reversed = false;
        self.marked = None;
        self.error = None;
        self.history = History::default();
        self.committed = self.content.clone();
        window.notify_text_input_changed(&self.focus);
        cx.notify();
    }

    /// Marks the text invalid on the owner's behalf, with the message its
    /// owner shows beside the field, such as a name a filesystem check
    /// rejected. The field reads as invalid and carries the message in its
    /// description until the owner clears it; an edit clears it too, so the
    /// owner sets it again from the new text.
    pub fn set_error(&mut self, error: Option<SharedString>, cx: &mut Context<Self>) {
        if self.error != error {
            self.error = error;
            cx.notify();
        }
    }

    /// Whether the field can be edited now. An unavailable field leaves the
    /// Tab order and ignores every input method; a blocked field stays
    /// reachable and readable, but read-only, so every user can reach its
    /// reason (CMP-020).
    pub fn set_availability(
        &mut self,
        availability: Availability,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.availability != availability {
            self.availability = availability;
            // Without an input handler the input method's completion reaches
            // nothing, so a composition in progress ends here.
            if !self.editable() {
                self.end_composition(window, cx);
            }
            cx.notify();
        }
    }

    /// The field's context menu: the standard edit commands, each available
    /// only when it would do something (A11Y-006).
    fn edit_menu(&self, cx: &mut Context<Self>) -> Menu {
        let entity = cx.entity().downgrade();
        let item =
            |id, label, availability, run: fn(&mut Self, &mut Window, &mut Context<Self>)| {
                let entity = entity.clone();
                MenuItem::new(id, label, move |window, cx| {
                    entity.update(cx, |input, cx| run(input, window, cx)).ok();
                })
                .availability(availability)
            };
        let when = |condition: bool, reason| {
            if condition {
                Availability::Available
            } else {
                Availability::Unavailable(reason)
            }
        };
        let editable = when(self.editable(), "This field can't be changed now.");
        let selected = when(
            !self.selection.is_empty() && self.marked.is_none(),
            "Select text first.",
        );
        let cut = if editable == Availability::Available {
            selected
        } else {
            editable
        };
        Menu {
            label: "Edit".into(),
            groups: vec![
                vec![
                    item("cut", "Cut", cut, |input, window, cx| {
                        input.cut(&Cut, window, cx)
                    }),
                    item("copy", "Copy", selected, |input, window, cx| {
                        input.copy(&Copy, window, cx)
                    }),
                    item("paste", "Paste", editable, |input, window, cx| {
                        input.paste(&Paste, window, cx)
                    }),
                ],
                vec![item(
                    "select-all",
                    "Select all",
                    when(!self.content.is_empty(), "The field is empty."),
                    |input, window, cx| input.select_all(&SelectAll, window, cx),
                )],
            ],
        }
    }

    fn editable(&self) -> bool {
        self.availability == Availability::Available
    }

    fn caret(&self) -> usize {
        if self.reversed {
            self.selection.start
        } else {
            self.selection.end
        }
    }

    fn anchor(&self) -> usize {
        if self.reversed {
            self.selection.end
        } else {
            self.selection.start
        }
    }

    fn previous_boundary(&self, offset: usize) -> usize {
        self.content
            .grapheme_indices(true)
            .rev()
            .find_map(|(index, _)| (index < offset).then_some(index))
            .unwrap_or(0)
    }

    fn next_boundary(&self, offset: usize) -> usize {
        self.content
            .grapheme_indices(true)
            .find_map(|(index, _)| (index > offset).then_some(index))
            .unwrap_or(self.content.len())
    }

    fn move_to(&mut self, offset: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.select(offset..offset, false, window, cx);
    }

    fn select_to(&mut self, offset: usize, window: &mut Window, cx: &mut Context<Self>) {
        let anchor = self.anchor();
        self.select(
            anchor.min(offset)..anchor.max(offset),
            offset < anchor,
            window,
            cx,
        );
    }

    fn select(
        &mut self,
        range: Range<usize>,
        reversed: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selection = range;
        self.reversed = reversed;
        // Typing after the caret moves starts a new undo step.
        self.history.typing = false;
        window.notify_text_selection_changed(&self.focus);
        cx.notify();
    }

    fn left(&mut self, _: &Left, window: &mut Window, cx: &mut Context<Self>) {
        let target = if self.selection.is_empty() {
            self.previous_boundary(self.caret())
        } else {
            self.selection.start
        };
        self.move_to(target, window, cx);
    }

    fn right(&mut self, _: &Right, window: &mut Window, cx: &mut Context<Self>) {
        let target = if self.selection.is_empty() {
            self.next_boundary(self.caret())
        } else {
            self.selection.end
        };
        self.move_to(target, window, cx);
    }

    fn word_left(&mut self, _: &WordLeft, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(previous_word(&self.content, self.caret()), window, cx);
    }

    fn word_right(&mut self, _: &WordRight, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(next_word(&self.content, self.caret()), window, cx);
    }

    fn select_left(&mut self, _: &SelectLeft, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.previous_boundary(self.caret()), window, cx);
    }

    fn select_right(&mut self, _: &SelectRight, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.next_boundary(self.caret()), window, cx);
    }

    fn select_word_left(
        &mut self,
        _: &SelectWordLeft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select_to(previous_word(&self.content, self.caret()), window, cx);
    }

    fn select_word_right(
        &mut self,
        _: &SelectWordRight,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select_to(next_word(&self.content, self.caret()), window, cx);
    }

    fn select_all(&mut self, _: &SelectAll, window: &mut Window, cx: &mut Context<Self>) {
        self.select(0..self.content.len(), false, window, cx);
    }

    fn home(&mut self, _: &Home, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(0, window, cx);
    }

    fn end(&mut self, _: &End, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.content.len(), window, cx);
    }

    fn select_home(&mut self, _: &SelectHome, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(0, window, cx);
    }

    fn select_end(&mut self, _: &SelectEnd, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.content.len(), window, cx);
    }

    fn backspace(&mut self, _: &Backspace, window: &mut Window, cx: &mut Context<Self>) {
        if self.selection.is_empty() {
            self.select_to(self.previous_boundary(self.caret()), window, cx);
        }
        self.replace(None, "", window, cx);
    }

    fn delete(&mut self, _: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        if self.selection.is_empty() {
            self.select_to(self.next_boundary(self.caret()), window, cx);
        }
        self.replace(None, "", window, cx);
    }

    fn delete_word_left(
        &mut self,
        _: &DeleteWordLeft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.selection.is_empty() {
            self.select_to(previous_word(&self.content, self.caret()), window, cx);
        }
        self.replace(None, "", window, cx);
    }

    fn delete_word_right(
        &mut self,
        _: &DeleteWordRight,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.selection.is_empty() {
            self.select_to(next_word(&self.content, self.caret()), window, cx);
        }
        self.replace(None, "", window, cx);
    }

    fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            self.replace(None, &single_line(&text), window, cx);
        }
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if !self.selection.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.content[self.selection.clone()].to_owned(),
            ));
        }
    }

    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        if !self.selection.is_empty() {
            self.copy(&Copy, window, cx);
            self.replace(None, "", window, cx);
        }
    }

    fn undo(&mut self, _: &Undo, window: &mut Window, cx: &mut Context<Self>) {
        // The input method owns a composition until it ends.
        if self.marked.is_none()
            && let Some(previous) = self.history.undo.pop()
        {
            let current = self.snapshot();
            let mut redo = std::mem::take(&mut self.history.redo);
            redo.push(current);
            self.restore(previous, window, cx);
            self.history.redo = redo;
        }
    }

    fn redo(&mut self, _: &Redo, window: &mut Window, cx: &mut Context<Self>) {
        if self.marked.is_none()
            && let Some(next) = self.history.redo.pop()
        {
            let current = self.snapshot();
            self.history.undo.push(current);
            let redo = std::mem::take(&mut self.history.redo);
            self.restore(next, window, cx);
            self.history.redo = redo;
        }
    }

    fn submit(&mut self, _: &Submit, _: &mut Window, cx: &mut Context<Self>) {
        // Enter during a composition belongs to the input method; Windows
        // does not deliver it here, and nothing is submitted if it does.
        if self.marked.is_some() || !self.editable() {
            return;
        }
        let verdict = self
            .validate
            .as_ref()
            .map_or(Ok(()), |validate| validate(&self.content));
        match verdict {
            Ok(()) => {
                self.error = None;
                cx.emit(TextInputEvent::Submitted);
            }
            Err(message) => self.error = Some(message),
        }
        cx.notify();
    }

    fn cancel(&mut self, _: &Cancel, _: &mut Window, cx: &mut Context<Self>) {
        if self.marked.is_none() {
            cx.emit(TextInputEvent::Cancelled);
        }
        cx.propagate();
    }

    /// Empties the field and keeps focus in it, so typing continues the
    /// next query. It reports `Changed` when there was text, and undo
    /// restores it.
    pub fn clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.replace(Some(0..self.content.len()), "", window, cx);
        window.focus(&self.focus, cx);
    }

    fn mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.selecting = true;
        let offset = self.index_for_point(event.position);
        match event.click_count {
            2 => {
                let word = word_at(&self.content, offset);
                self.select(word, false, window, cx);
            }
            count if count >= 3 => self.select(0..self.content.len(), false, window, cx),
            _ if event.modifiers.shift => self.select_to(offset, window, cx),
            _ => self.move_to(offset, window, cx),
        }
    }

    fn mouse_move(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.selecting && event.dragging() {
            self.select_to(self.index_for_point(event.position), window, cx);
        }
    }

    fn index_for_point(&self, position: Point<Pixels>) -> usize {
        let Some((line, bounds)) = &self.painted else {
            return self.content.len();
        };
        let index = line.closest_index_for_x(position.x - bounds.left());
        // Shaping may report an offset inside a grapheme cluster.
        if index >= self.content.len() {
            self.content.len()
        } else {
            self.previous_boundary(index + 1)
        }
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot {
            content: self.content.clone(),
            selection: self.selection.clone(),
            reversed: self.reversed,
        }
    }

    fn restore(&mut self, snapshot: Snapshot, window: &mut Window, cx: &mut Context<Self>) {
        self.content = snapshot.content;
        self.selection = snapshot.selection;
        self.reversed = snapshot.reversed;
        self.history.typing = false;
        self.edited(window, cx);
    }

    /// Records the state before an edit as an undo step, unless the edit
    /// continues the typing of the previous one.
    fn record(&mut self, typing: bool) {
        if !(typing && self.history.typing) {
            let snapshot = self.snapshot();
            self.history.undo.push(snapshot);
        }
        self.history.typing = typing;
    }

    /// Finishes an edit. Only a change to the committed text counts: it
    /// clears the message and the redo steps and is reported to the owner.
    /// An edit that changed nothing, such as Backspace at the start or a
    /// cancelled composition, leaves no undo step and no other trace.
    fn edited(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.marked.is_none() {
            if self.content == self.committed {
                if self
                    .history
                    .undo
                    .last()
                    .is_some_and(|step| step.content == self.content)
                {
                    self.history.undo.pop();
                }
            } else {
                self.committed = self.content.clone();
                self.error = None;
                // Undo and redo put their remaining steps back after this.
                self.history.redo.clear();
                // Trimmed only after a real change, so an edit that changed
                // nothing never costs the oldest step.
                if self.history.undo.len() > HISTORY {
                    self.history.undo.remove(0);
                }
                cx.emit(TextInputEvent::Changed);
            }
        }
        window.notify_text_input_changed(&self.focus);
        cx.notify();
    }

    /// Commits a composition that focus left behind: the input method no
    /// longer owns it, and keeping it marked would block Enter, Escape and
    /// undo and make the next typing replace it.
    fn end_composition(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.marked.take().is_some() {
            self.history.typing = false;
            self.edited(window, cx);
        }
    }

    /// Replaces `range`, the IME composition, or the selection, in that order.
    fn replace(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let composing = self.marked.is_some();
        // A committed composition already recorded its step when it began.
        if !composing {
            let typing = range.is_none() && self.selection.is_empty() && !text.is_empty();
            self.record(typing);
        }
        let range = range
            .or_else(|| self.marked.clone())
            .unwrap_or_else(|| self.selection.clone());
        self.content.replace_range(range.clone(), text);
        let caret = range.start + text.len();
        self.selection = caret..caret;
        self.reversed = false;
        self.marked = None;
        if composing {
            self.history.typing = false;
        }
        self.edited(window, cx);
    }

    fn offset_to_utf16(&self, offset: usize) -> usize {
        self.content[..offset].encode_utf16().count()
    }

    fn offset_from_utf16(&self, offset: usize) -> usize {
        let mut units = 0;
        for (index, character) in self.content.char_indices() {
            if units >= offset {
                return index;
            }
            units += character.len_utf16();
        }
        self.content.len()
    }

    fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(range.start)..self.offset_to_utf16(range.end)
    }

    fn range_from_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_from_utf16(range.start)..self.offset_from_utf16(range.end)
    }

    /// Applies a selection requested by assistive technology.
    fn accessible_selection(
        &mut self,
        data: Option<&ActionData>,
        runs: &Runs,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ActionData::SetTextSelection(selection)) = data else {
            return;
        };
        let (Some(anchor), Some(focus)) =
            (runs.offset(selection.anchor), runs.offset(selection.focus))
        else {
            return;
        };
        // An IME composition stays marked: only the input method ends it.
        self.select(
            anchor.min(focus)..anchor.max(focus),
            focus < anchor,
            window,
            cx,
        );
    }

    /// The field's border, text and fill for its state (CLR-011, CLR-020).
    fn paint_colors(&self, focused: bool, theme: &Theme) -> (Hsla, Hsla, Hsla) {
        let c = &theme.colors;
        let line = if self.error.is_some() {
            c.error
        } else if focused {
            c.focus
        } else if c.contrast {
            c.box_line
        } else {
            theme.control_line()
        };
        match self.availability {
            Availability::Unavailable(_) | Availability::Pending(_) if c.contrast => {
                (c.disabled, c.disabled, c.surface)
            }
            Availability::Unavailable(_) | Availability::Pending(_) => {
                (faded(line), faded(c.text), faded(c.surface))
            }
            _ => (line, c.text, c.surface),
        }
    }
}

fn is_space(word: &str) -> bool {
    word.chars().all(char::is_whitespace)
}

/// The start of the word before `offset`, as Ctrl+Left moves in a Windows
/// edit control. Word boundaries never split a grapheme cluster.
fn previous_word(text: &str, offset: usize) -> usize {
    text.split_word_bound_indices()
        .rev()
        .find(|(index, word)| *index < offset && !is_space(word))
        .map_or(0, |(index, _)| index)
}

/// The start of the next word after `offset`, as Ctrl+Right moves.
fn next_word(text: &str, offset: usize) -> usize {
    text.split_word_bound_indices()
        .find(|(index, word)| *index > offset && !is_space(word))
        .map_or(text.len(), |(index, _)| index)
}

/// The word, space or punctuation run containing `offset`; at the end of the
/// text, the last one.
fn word_at(text: &str, offset: usize) -> Range<usize> {
    text.split_word_bound_indices()
        .map(|(index, word)| index..index + word.len())
        .find(|range| range.contains(&offset) || (range.end == text.len() && offset == text.len()))
        .unwrap_or(offset..offset)
}

/// Line breaks and tabs become spaces; other control characters are dropped,
/// as GPUI does for typed characters.
fn single_line(text: &str) -> String {
    text.chars()
        .filter_map(|c| match c {
            '\r' | '\n' | '\t' => Some(' '),
            c if c.is_control() => None,
            c => Some(c),
        })
        .collect()
}

/// The line painted in one frame and the text runs exposing it.
#[derive(Default)]
struct Frame {
    line: Option<PaintedLine>,
    runs: Runs,
}

struct PaintedLine {
    line: ShapedLine,
    origin: Point<Pixels>,
    height: Pixels,
    scale: f32,
}

impl TextInput {
    /// Listens for the field's key-bound action `A` while no blocking
    /// surface excludes the field. Bindings run before any key listener, so
    /// focus moved behind a dialog would otherwise still edit the field
    /// (INT-012).
    fn guarded<A: gpui::Action>(
        &self,
        handler: fn(&mut Self, &A, &mut Window, &mut Context<Self>),
        cx: &mut Context<Self>,
    ) -> impl Fn(&A, &mut Window, &mut App) + 'static {
        let modality = self.modality.clone();
        let focus = self.focus.clone();
        cx.listener(move |input, action, window, cx| {
            if !modality.blocks(&focus, window) {
                handler(input, action, window, cx);
            }
        })
    }
}

impl EntityInputHandler for TextInput {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range_from_utf16(&range);
        adjusted.replace(self.range_to_utf16(&range));
        Some(self.content[range].to_owned())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.range_to_utf16(&self.selection),
            reversed: self.reversed,
        })
    }

    fn set_selected_text_range(
        &mut self,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = self.range_from_utf16(&range);
        self.select(range, false, window, cx);
    }

    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.offset_to_utf16(self.content.len()))
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.as_ref().map(|range| self.range_to_utf16(range))
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.end_composition(window, cx);
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.modality.blocks(&self.focus, window) {
            return;
        }
        let range = range.map(|range| self.range_from_utf16(&range));
        self.replace(range, &single_line(text), window, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.modality.blocks(&self.focus, window) {
            return;
        }
        // The whole composition is one undo step, recorded as it begins.
        if self.marked.is_none() {
            self.record(false);
        }
        let range = range
            .map(|range| self.range_from_utf16(&range))
            .or_else(|| self.marked.clone())
            .unwrap_or_else(|| self.selection.clone());
        let text = single_line(text);
        self.content.replace_range(range.clone(), &text);
        let start = range.start;
        self.marked = (!text.is_empty()).then(|| start..start + text.len());
        // The IME's caret is relative to the composition, in UTF-16 units.
        let start16 = self.offset_to_utf16(start);
        let length16 = text.encode_utf16().count();
        self.selection = match selected {
            Some(selected) => self.range_from_utf16(
                &(start16 + selected.start.min(length16)..start16 + selected.end.min(length16)),
            ),
            None => start + text.len()..start + text.len(),
        };
        self.reversed = false;
        self.edited(window, cx);
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let (line, bounds) = self.painted.as_ref()?;
        if line.text.as_ref() != self.content {
            return None;
        }
        let range = self.range_from_utf16(&range);
        Some(Bounds::from_corners(
            point(bounds.left() + line.x_for_index(range.start), bounds.top()),
            point(bounds.left() + line.x_for_index(range.end), bounds.bottom()),
        ))
    }

    fn character_index_for_point(
        &mut self,
        position: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let (line, bounds) = self.painted.as_ref()?;
        if line.text.as_ref() != self.content {
            return None;
        }
        let local = position - bounds.origin;
        if local.y < px(0.) || local.y > bounds.size.height {
            return None;
        }
        Some(self.offset_to_utf16(line.closest_index_for_x(local.x)))
    }
}

impl Render for TextInput {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.blur.is_none() {
            let focus = self.focus.clone();
            self.blur = Some(cx.on_blur(&focus, window, Self::end_composition));
        }
        let theme = cx.global::<Theme>().clone();
        let c = &theme.colors;
        let frame = Rc::new(RefCell::new(Frame::default()));
        let focused = self.focus.is_focused(window);
        let editable = self.editable();
        let unavailable = self.availability.excludes_focus();
        // An unavailable field takes no focus from any input method; focus it
        // already holds stays (A11Y-002), as for other controls.
        let tracked = !unavailable || focused;
        let (line, text, fill) = self.paint_colors(focused, &theme);
        let entity = cx.entity().downgrade();
        let select_frame = Rc::clone(&frame);
        let line_frame = Rc::clone(&frame);
        let value_entity = entity.clone();
        let focus = self.focus.clone();
        let focus_modality = self.modality.clone();
        let guard = self.modality.clone();
        let own = self.focus.clone();
        let value_guard = self.modality.clone();
        let value_own = self.focus.clone();
        let (anchor, caret) = (self.anchor(), self.caret());
        let reason = match self.availability {
            Availability::Available => None,
            Availability::Unavailable(reason)
            | Availability::Pending(reason)
            | Availability::Blocked(reason) => Some(reason),
        };
        // The message stays in the field's description while it is shown, so
        // returning to the field repeats it (COPY-007).
        let description = [self.error.as_deref(), reason]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" ");
        let placeholder = self.placeholder.clone();
        let invalid = self.error.is_some();
        let required = self.required;
        let blocked = matches!(self.availability, Availability::Blocked(_));
        // Keyboard focus doubles the field's own edge inward to two pixels,
        // in the error color while the text is invalid, so focus shows
        // clearly without a second frame around the field (A11Y-003).
        let indicator = (!self.header && self.modality.indicates(&self.focus, window)).then(|| {
            div()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .bottom_0()
                .rounded(radius::CONTROL)
                .border(BORDER)
                .border_color(line)
        });
        let body = TypeRole::Body.style();
        let input = div()
            .id(self.id)
            .key_context(CONTEXT)
            .when(tracked, |input| {
                input.track_focus(&self.focus.clone().tab_stop(!unavailable))
            })
            .role(match self.kind {
                Kind::Text => Role::TextInput,
                Kind::Search => Role::SearchInput,
            })
            .aria_label(self.label.clone())
            .when(!description.is_empty(), |input| {
                input.aria_description(description)
            })
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .items_center()
            .overflow_hidden()
            .text_color(text)
            .when(!unavailable, |input| {
                input
                    .cursor(CursorStyle::IBeam)
                    .on_action(self.guarded(Self::left, cx))
                    .on_action(self.guarded(Self::right, cx))
                    .on_action(self.guarded(Self::word_left, cx))
                    .on_action(self.guarded(Self::word_right, cx))
                    .on_action(self.guarded(Self::select_left, cx))
                    .on_action(self.guarded(Self::select_right, cx))
                    .on_action(self.guarded(Self::select_word_left, cx))
                    .on_action(self.guarded(Self::select_word_right, cx))
                    .on_action(self.guarded(Self::select_all, cx))
                    .on_action(self.guarded(Self::home, cx))
                    .on_action(self.guarded(Self::end, cx))
                    .on_action(self.guarded(Self::select_home, cx))
                    .on_action(self.guarded(Self::select_end, cx))
                    .on_action(self.guarded(Self::copy, cx))
                    .on_action(self.guarded(Self::cancel, cx))
                    .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|input, _, _, _| {
                            input.selecting = false;
                        }),
                    )
                    .on_mouse_move(cx.listener(Self::mouse_move))
                    .on_a11y_action(
                        AccessibleAction::Focus,
                        guard.guard(&own, move |_, window, cx| {
                            focus_modality.set(true, window);
                            window.focus(&focus, cx);
                        }),
                    )
                    .on_a11y_action(
                        AccessibleAction::SetTextSelection,
                        guard.guard(&own, move |data, window, cx| {
                            let frame = select_frame.borrow();
                            entity
                                .update(cx, |input, cx| {
                                    input.accessible_selection(data, &frame.runs, window, cx)
                                })
                                .ok();
                        }),
                    )
            })
            .when(unavailable, |input| {
                // Preventing the default press keeps focus off the field.
                input.on_any_mouse_down(|_, window, _| window.prevent_default())
            })
            .when(editable, |input| {
                input
                    .on_action(self.guarded(Self::backspace, cx))
                    .on_action(self.guarded(Self::delete, cx))
                    .on_action(self.guarded(Self::delete_word_left, cx))
                    .on_action(self.guarded(Self::delete_word_right, cx))
                    .on_action(self.guarded(Self::paste, cx))
                    .on_action(self.guarded(Self::cut, cx))
                    .on_action(self.guarded(Self::undo, cx))
                    .on_action(self.guarded(Self::redo, cx))
                    .on_action(self.guarded(Self::submit, cx))
                    .on_a11y_action(
                        AccessibleAction::SetValue,
                        value_guard.guard(&value_own, move |data, window, cx| {
                            if let Some(ActionData::Value(value)) = data {
                                let value = single_line(value);
                                value_entity
                                    .update(cx, |input, cx| {
                                        let all = 0..input.content.len();
                                        input.replace(Some(all), &value, window, cx);
                                    })
                                    .ok();
                            }
                        }),
                    )
            })
            .a11y_synthetic_children(move |tree| {
                let mut frame = frame.borrow_mut();
                let parent = tree.parent_node();
                if let Some(placeholder) = &placeholder {
                    parent.set_placeholder(placeholder.to_string());
                }
                if required {
                    parent.set_required();
                }
                if invalid {
                    parent.set_invalid(gpui::accesskit::Invalid::True);
                }
                if unavailable {
                    parent.set_disabled();
                } else if blocked {
                    parent.set_read_only();
                }
                // Prepainting the line, which precedes this, set it.
                let Some(painted) = frame.line.take() else {
                    return;
                };
                let text = painted.line.text.clone();
                frame.runs.push(
                    tree,
                    Line {
                        text: &text,
                        bytes: 0..text.len(),
                        x: |index| painted.line.x_for_index(index),
                        origin: painted.origin,
                        height: painted.height,
                        scale: painted.scale,
                    },
                );
                let parent = tree.parent_node();
                parent.set_value(text.to_string());
                if let (Some(anchor), Some(focus)) =
                    (frame.runs.position(anchor), frame.runs.position(caret))
                {
                    parent.set_text_selection(gpui::accesskit::TextSelection { anchor, focus });
                }
            })
            .child(LineElement {
                input: cx.entity(),
                frame: line_frame,
            });
        let input = scroll::revealable(input, &self.focus, &self.modality);
        let search = self.kind == Kind::Search;
        let clear = self
            .clear
            .as_ref()
            .filter(|_| !self.content.is_empty() && editable)
            .map(|focus| {
                let entity = cx.entity().downgrade();
                icon_button(
                    Control {
                        id: "clear",
                        label: self.clear_label.clone(),
                        description: None,
                        focus,
                        availability: Availability::Available,
                    },
                    IconRole::Clear,
                    &theme,
                    &self.modality,
                    window,
                    move |window, cx| {
                        entity.update(cx, |input, cx| input.clear(window, cx)).ok();
                    },
                )
                .size(ControlSize::Compact.height())
            });
        let field = div()
            .id("field")
            .relative()
            .flex()
            .items_center()
            .gap_1()
            .min_h(ControlSize::Standard.height())
            .pl_2()
            .when(!search, |field| field.pr_2())
            .rounded(radius::CONTROL)
            // Every state keeps the same border width (INT-007).
            .border(BORDER)
            .border_color(if self.header { transparent() } else { line })
            .when(!self.header, |field| field.bg(fill))
            .when(
                focused && editable && !self.header && !c.contrast,
                |field| {
                    field.shadow(vec![BoxShadow {
                        color: line.opacity(0.28),
                        offset: point(px(0.), px(0.)),
                        blur_radius: px(2.),
                        spread_radius: px(2.),
                        inset: false,
                    }])
                },
            )
            .typography(body, &theme)
            .when(search, |field| {
                field.child(icon(IconRole::Search, &theme).text_color(if unavailable {
                    text
                } else {
                    c.muted
                }))
            })
            .child(input)
            .when(search, |field| {
                // The clear action's slot is reserved, so the query never
                // moves when it appears (CMP-013).
                field.child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .size(ControlSize::Compact.height())
                        .children(clear),
                )
            })
            .children(indicator);
        // The menu wraps the whole field, outside the text's key context,
        // so its own keys reach it rather than the field's editing keys.
        let field = if unavailable {
            field
        } else {
            let menu = self.edit_menu(cx);
            crate::context_menu(field, &self.focus, menu, &theme, &self.modality, window, cx)
        };
        let caption = TypeRole::Caption.style();
        div()
            .flex()
            .flex_col()
            .gap_1()
            .when(self.kind == Kind::Text && !self.labelled, |column| {
                // The visible label names the field; it is not a second node.
                column.child(
                    div()
                        .flex()
                        .gap_1()
                        .typography(caption, &theme)
                        .text_color(c.muted)
                        .child(gpui::Text::new_inaccessible(self.label.clone()))
                        .when(required, |label| {
                            label.child(
                                div()
                                    .text_color(c.error)
                                    .child(gpui::Text::new_inaccessible("Required".into())),
                            )
                        }),
                )
            })
            .child(field)
            .when(self.validate.is_some(), |column| {
                // One reserved line, shown or not, so a message never moves
                // the actions below the field (CMP-012).
                let supporting = TypeRole::SupportingBody.style();
                column.child(
                    div()
                        .id("feedback")
                        .min_h(gpui::rems(supporting.size.0 * supporting.line_height))
                        .typography(supporting, &theme)
                        .text_color(c.error)
                        .role(Role::Status)
                        .a11y_synthetic_children(|tree| {
                            tree.parent_node().set_live(Live::Assertive)
                        })
                        .when_some(self.error.clone(), |feedback, error| {
                            feedback.aria_label(error.clone()).child(error)
                        }),
                )
            })
    }
}

/// Shapes, paints and registers the field's single line of text.
struct LineElement {
    input: Entity<TextInput>,
    frame: Rc<RefCell<Frame>>,
}

struct Prepainted {
    line: ShapedLine,
    /// The placeholder, while the field is empty.
    placeholder: Option<ShapedLine>,
    /// The line's origin after scrolling.
    origin: Point<Pixels>,
}

impl Element for LineElement {
    type RequestLayoutState = ();
    type PrepaintState = Prepainted;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = window.line_height().into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Prepainted {
        let colors = cx.global::<Theme>().colors.clone();
        let input = self.input.read(cx);
        let focused = input.focus.is_focused(window);
        let style = window.text_style();
        let run = TextRun {
            len: 0,
            font: style.font(),
            color: style.color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        // Runs change at the selection, which takes the selected text color
        // (HighlightText under a contrast theme), and at the IME composition,
        // which is underlined until it is committed.
        let selection = focused.then(|| input.selection.clone());
        let mut cuts = vec![0, input.content.len()];
        cuts.extend(selection.iter().flat_map(|range| [range.start, range.end]));
        cuts.extend(
            input
                .marked
                .iter()
                .flat_map(|range| [range.start, range.end]),
        );
        cuts.sort_unstable();
        cuts.dedup();
        let within = |range: &Option<Range<usize>>, at: usize| {
            range.as_ref().is_some_and(|range| range.contains(&at))
        };
        let runs: Vec<TextRun> = cuts
            .windows(2)
            .map(|cut| TextRun {
                len: cut[1] - cut[0],
                color: if within(&selection, cut[0]) {
                    colors.selected_text
                } else {
                    style.color
                },
                underline: within(&input.marked, cut[0]).then_some(UnderlineStyle {
                    color: Some(style.color),
                    thickness: px(1.),
                    wavy: false,
                }),
                ..run.clone()
            })
            .collect();
        let font_size = style.font_size.to_pixels(window.rem_size());
        let line = window.text_system().shape_line(
            SharedString::from(input.content.clone()),
            font_size,
            &runs,
            None,
        );
        let placeholder = match (&input.placeholder, input.content.is_empty()) {
            (Some(placeholder), true) => Some(window.text_system().shape_line(
                placeholder.clone(),
                font_size,
                &[TextRun {
                    len: placeholder.len(),
                    color: colors.muted,
                    ..run.clone()
                }],
                None,
            )),
            _ => None,
        };
        // Scroll just enough to keep the caret, and the caret's width, in
        // view; text that fits again scrolls back.
        let caret_width = CARET_WIDTH;
        let caret = line.x_for_index(input.caret());
        let room = bounds.size.width - caret_width;
        let mut scroll = input.scroll.min((line.width - room).max(px(0.)));
        if caret < scroll {
            scroll = caret;
        } else if caret > scroll + room {
            scroll = caret - room;
        }
        let origin = point(bounds.left() - scroll, bounds.top());
        self.input.update(cx, |input, _| input.scroll = scroll);
        self.frame.borrow_mut().line = Some(PaintedLine {
            line: line.clone(),
            origin,
            height: window.line_height(),
            scale: window.scale_factor(),
        });
        Prepainted {
            line,
            placeholder,
            origin,
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        prepainted: &mut Prepainted,
        window: &mut Window,
        cx: &mut App,
    ) {
        let colors = cx.global::<Theme>().colors.clone();
        let input = self.input.read(cx);
        let focus = input.focus.clone();
        let focused = focus.is_focused(window);
        let selection = input.selection.clone();
        let caret = input.caret();
        let editable = input.editable();
        let Prepainted {
            line,
            placeholder,
            origin,
        } = prepainted;
        let origin = *origin;
        let line_bounds = Bounds::new(
            origin,
            size(line.width.max(bounds.size.width), bounds.size.height),
        );
        // Only an editable field receives typed text and IME composition.
        if editable {
            window.handle_input(
                &focus,
                ElementInputHandler::new(line_bounds, self.input.clone()),
                cx,
            );
        }
        if focused && !selection.is_empty() {
            window.paint_quad(fill(
                Bounds::from_corners(
                    point(origin.x + line.x_for_index(selection.start), bounds.top()),
                    point(origin.x + line.x_for_index(selection.end), bounds.bottom()),
                ),
                colors.selected,
            ));
        }
        // Painting only fails when glyph rasterization fails; the field
        // remains usable and the next frame retries.
        if let Some(placeholder) = placeholder {
            // The placeholder starts past the caret's width, so the caret of
            // a focused empty field never covers its first letter.
            placeholder
                .paint(
                    point(origin.x + CARET_WIDTH + px(1.), origin.y),
                    window.line_height(),
                    gpui::TextAlign::Left,
                    None,
                    window,
                    cx,
                )
                .ok();
        }
        line.paint(
            origin,
            window.line_height(),
            gpui::TextAlign::Left,
            None,
            window,
            cx,
        )
        .ok();
        if focused && selection.is_empty() {
            window.paint_quad(fill(
                Bounds::new(
                    point(origin.x + line.x_for_index(caret), bounds.top()),
                    size(CARET_WIDTH, bounds.size.height),
                ),
                window.text_style().color,
            ));
        }
        let line = line.clone();
        self.input.update(cx, |input, _| {
            input.painted = Some((line, line_bounds));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn word_movement_stops_at_word_starts_like_a_windows_edit_control() {
        let text = "Tiếng Việt, cafe\u{301} 👍🏽 end";
        let starts: Vec<usize> = ["Tiếng", "Việt", ",", "cafe", "👍", "end"]
            .iter()
            .map(|word| text.find(word).unwrap())
            .collect();
        let mut forward = vec![];
        let mut offset = 0;
        while offset < text.len() {
            offset = next_word(text, offset);
            forward.push(offset);
        }
        assert_eq!(forward, [&starts[1..], &[text.len()]].concat());
        let mut backward = vec![];
        let mut offset = text.len();
        while offset > 0 {
            offset = previous_word(text, offset);
            backward.push(offset);
        }
        assert_eq!(backward, starts.iter().rev().copied().collect::<Vec<_>>());
        // From inside a word, Ctrl+Left goes to its start.
        let inside = text.find("ệt").unwrap();
        assert_eq!(previous_word(text, inside), starts[1]);
    }

    #[test]
    fn a_double_click_selects_the_whole_word_including_combining_marks() {
        let text = "cafe\u{301} au lait";
        assert_eq!(&text[word_at(text, 2)], "cafe\u{301}");
        assert_eq!(&text[word_at(text, text.len())], "lait");
        assert_eq!(&text[word_at(text, text.find(' ').unwrap())], " ");
        assert_eq!(word_at("", 0), 0..0);
    }

    #[test]
    fn pasted_text_stays_on_one_line_without_control_characters() {
        assert_eq!(single_line("a\r\nb\tc\u{7}d\u{1b}"), "a  b cd");
        assert_eq!(single_line("Việt 👍🏽"), "Việt 👍🏽");
    }
}
