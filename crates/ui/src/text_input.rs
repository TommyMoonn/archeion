use std::{cell::RefCell, ops::Range, rc::Rc};

use gpui::{
    AccessibleAction, App, Bounds, ClipboardItem, Context, CursorStyle, Element, ElementId,
    ElementInputHandler, Entity, EntityInputHandler, FocusHandle, GlobalElementId,
    InspectorElementId, InteractiveElement, IntoElement, KeyBinding, LayoutId, MouseButton,
    MouseDownEvent, MouseMoveEvent, ParentElement, Pixels, Point, Render, Role, ShapedLine,
    SharedString, StatefulInteractiveElement, Style, Styled, TextRun, UTF16Selection,
    UnderlineStyle, Window, accesskit::ActionData, actions, div, fill, point, px, relative, size,
};
use unicode_segmentation::UnicodeSegmentation;

use crate::{
    ControlSize,
    layout::radius,
    text::{Line, Runs},
};

actions!(
    text_input,
    [
        Backspace,
        Delete,
        Left,
        Right,
        SelectLeft,
        SelectRight,
        SelectAll,
        Home,
        End,
        Paste,
        Cut,
        Copy
    ]
);

const CONTEXT: &str = "TextInput";

/// Whether keyboard focus is in a [`TextInput`], where typed keys, including
/// IME composition, belong to the text rather than to window commands.
pub fn text_entry_focused(window: &Window) -> bool {
    window
        .context_stack()
        .iter()
        .any(|context| context.contains(CONTEXT))
}

/// Binds the editing keys of every [`TextInput`]. Call once per application.
pub fn bind_text_input_keys(cx: &mut App) {
    let context = Some(CONTEXT);
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, context),
        KeyBinding::new("delete", Delete, context),
        KeyBinding::new("left", Left, context),
        KeyBinding::new("right", Right, context),
        KeyBinding::new("shift-left", SelectLeft, context),
        KeyBinding::new("shift-right", SelectRight, context),
        KeyBinding::new("ctrl-a", SelectAll, context),
        KeyBinding::new("home", Home, context),
        KeyBinding::new("end", End, context),
        KeyBinding::new("ctrl-v", Paste, context),
        KeyBinding::new("ctrl-x", Cut, context),
        KeyBinding::new("ctrl-c", Copy, context),
    ]);
}

/// A labelled single-line text field.
///
/// Text input, including IME composition, arrives through GPUI's platform
/// input handler. The same content, caret and selection are exposed to
/// assistive technology as an AccessKit text input with one text run, so UI
/// Automation's Value and Text patterns read and select what is painted.
/// Offsets are UTF-8 byte offsets on grapheme boundaries, except inside an
/// IME composition, which the input method controls.
pub struct TextInput {
    id: &'static str,
    label: SharedString,
    focus: FocusHandle,
    content: String,
    selection: Range<usize>,
    reversed: bool,
    marked: Option<Range<usize>>,
    selecting: bool,
    /// The most recently painted line, for pointer, IME and AT geometry.
    painted: Option<(ShapedLine, Bounds<Pixels>)>,
}

impl TextInput {
    pub fn new(id: &'static str, label: impl Into<SharedString>, cx: &mut Context<Self>) -> Self {
        Self {
            id,
            label: label.into(),
            focus: cx.focus_handle().tab_stop(true),
            content: String::new(),
            selection: 0..0,
            reversed: false,
            marked: None,
            selecting: false,
            painted: None,
        }
    }

    pub fn text(&self) -> &str {
        &self.content
    }

    pub fn focus_handle(&self) -> &FocusHandle {
        &self.focus
    }

    fn caret(&self) -> usize {
        if self.reversed {
            self.selection.start
        } else {
            self.selection.end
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
        let anchor = if self.reversed {
            self.selection.end
        } else {
            self.selection.start
        };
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

    fn select_left(&mut self, _: &SelectLeft, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.previous_boundary(self.caret()), window, cx);
    }

    fn select_right(&mut self, _: &SelectRight, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.next_boundary(self.caret()), window, cx);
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

    fn mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.selecting = true;
        let offset = self.index_for_point(event.position);
        if event.modifiers.shift {
            self.select_to(offset, window, cx);
        } else {
            self.move_to(offset, window, cx);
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

    /// Replaces `range`, the IME composition, or the selection, in that order.
    fn replace(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range
            .or_else(|| self.marked.clone())
            .unwrap_or_else(|| self.selection.clone());
        self.content.replace_range(range.clone(), text);
        let caret = range.start + text.len();
        self.selection = caret..caret;
        self.reversed = false;
        self.marked = None;
        window.notify_text_input_changed(&self.focus);
        cx.notify();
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
        self.marked = None;
        window.notify_text_input_changed(&self.focus);
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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
        window.notify_text_input_changed(&self.focus);
        cx.notify();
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
        let local = bounds.localize(&position)?;
        if line.text.as_ref() != self.content {
            return None;
        }
        Some(self.offset_to_utf16(line.closest_index_for_x(local.x)))
    }
}

impl Render for TextInput {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let frame = Rc::new(RefCell::new(Frame::default()));
        let focused = self.focus.is_focused(window);
        let entity = cx.entity().downgrade();
        let select_frame = Rc::clone(&frame);
        let line_frame = Rc::clone(&frame);
        let value_entity = entity.clone();
        let focus = self.focus.clone();
        let (anchor, caret) = if self.reversed {
            (self.selection.end, self.selection.start)
        } else {
            (self.selection.start, self.selection.end)
        };
        div()
            .flex()
            .flex_col()
            .gap_1()
            // The visible label names the field; it is not a second node.
            .child(gpui::Text::new_inaccessible(self.label.clone()))
            .child(
                div()
                    .id(self.id)
                    .key_context(CONTEXT)
                    .track_focus(&self.focus)
                    .role(Role::TextInput)
                    .aria_label(self.label.clone())
                    .cursor(CursorStyle::IBeam)
                    .on_action(cx.listener(Self::backspace))
                    .on_action(cx.listener(Self::delete))
                    .on_action(cx.listener(Self::left))
                    .on_action(cx.listener(Self::right))
                    .on_action(cx.listener(Self::select_left))
                    .on_action(cx.listener(Self::select_right))
                    .on_action(cx.listener(Self::select_all))
                    .on_action(cx.listener(Self::home))
                    .on_action(cx.listener(Self::end))
                    .on_action(cx.listener(Self::paste))
                    .on_action(cx.listener(Self::cut))
                    .on_action(cx.listener(Self::copy))
                    .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|input, _, _, _| {
                            input.selecting = false;
                        }),
                    )
                    .on_mouse_move(cx.listener(Self::mouse_move))
                    .on_a11y_action(AccessibleAction::Focus, move |_, window, cx| {
                        window.focus(&focus, cx);
                    })
                    .on_a11y_action(
                        AccessibleAction::SetTextSelection,
                        move |data, window, cx| {
                            let frame = select_frame.borrow();
                            entity
                                .update(cx, |input, cx| {
                                    input.accessible_selection(data, &frame.runs, window, cx)
                                })
                                .ok();
                        },
                    )
                    .on_a11y_action(AccessibleAction::SetValue, move |data, window, cx| {
                        if let Some(ActionData::Value(value)) = data {
                            let value = single_line(value);
                            value_entity
                                .update(cx, |input, cx| {
                                    let all = 0..input.content.len();
                                    input.replace(Some(all), &value, window, cx);
                                })
                                .ok();
                        }
                    })
                    .a11y_synthetic_children(move |tree| {
                        let mut frame = frame.borrow_mut();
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
                            parent.set_text_selection(gpui::accesskit::TextSelection {
                                anchor,
                                focus,
                            });
                        }
                    })
                    // Text longer than the field is clipped; scrolling the
                    // caret into view is F.2's.
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .min_h(ControlSize::Standard.height())
                    .px_2()
                    .border_2()
                    .rounded(radius::CONTROL)
                    // Like a text input's :focus-visible, the field shows
                    // focus however it received it.
                    .border_color(if focused {
                        gpui::black()
                    } else {
                        gpui::opaque_grey(0.5, 1.0)
                    })
                    .child(LineElement {
                        input: cx.entity(),
                        frame: line_frame,
                    }),
            )
    }
}

/// Shapes, paints and registers the field's single line of text.
struct LineElement {
    input: Entity<TextInput>,
    frame: Rc<RefCell<Frame>>,
}

impl Element for LineElement {
    type RequestLayoutState = ();
    type PrepaintState = Option<ShapedLine>;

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
    ) -> Option<ShapedLine> {
        let input = self.input.read(cx);
        let style = window.text_style();
        let run = TextRun {
            len: input.content.len(),
            font: style.font(),
            color: style.color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let runs: Vec<TextRun> = match &input.marked {
            // The IME composition is underlined until it is committed.
            Some(marked) => [
                (marked.start, None),
                (
                    marked.len(),
                    Some(UnderlineStyle {
                        color: Some(style.color),
                        thickness: px(1.),
                        wavy: false,
                    }),
                ),
                (input.content.len() - marked.end, None),
            ]
            .into_iter()
            .filter(|(len, _)| *len > 0)
            .map(|(len, underline)| TextRun {
                len,
                underline,
                ..run.clone()
            })
            .collect(),
            None => vec![run],
        };
        let font_size = style.font_size.to_pixels(window.rem_size());
        let line = window.text_system().shape_line(
            SharedString::from(input.content.clone()),
            font_size,
            &runs,
            None,
        );
        self.frame.borrow_mut().line = Some(PaintedLine {
            line: line.clone(),
            origin: bounds.origin,
            height: window.line_height(),
            scale: window.scale_factor(),
        });
        Some(line)
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        line: &mut Option<ShapedLine>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(line) = line.take() else {
            return;
        };
        let input = self.input.read(cx);
        let focus = input.focus.clone();
        let selection = input.selection.clone();
        let caret = input.caret();
        window.handle_input(
            &focus,
            ElementInputHandler::new(bounds, self.input.clone()),
            cx,
        );
        if !selection.is_empty() {
            window.paint_quad(fill(
                Bounds::from_corners(
                    point(
                        bounds.left() + line.x_for_index(selection.start),
                        bounds.top(),
                    ),
                    point(
                        bounds.left() + line.x_for_index(selection.end),
                        bounds.bottom(),
                    ),
                ),
                gpui::rgba(0x3366ff40),
            ));
        }
        // Painting only fails when glyph rasterization fails; the field
        // remains usable and the next frame retries.
        line.paint(
            bounds.origin,
            window.line_height(),
            gpui::TextAlign::Left,
            None,
            window,
            cx,
        )
        .ok();
        if focus.is_focused(window) && selection.is_empty() {
            window.paint_quad(fill(
                Bounds::new(
                    point(bounds.left() + line.x_for_index(caret), bounds.top()),
                    size(px(2.), bounds.size.height),
                ),
                gpui::black(),
            ));
        }
        self.input.update(cx, |input, _| {
            input.painted = Some((line, bounds));
        });
    }
}
