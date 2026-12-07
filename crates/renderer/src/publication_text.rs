//! Publication text exposed to assistive technology from rendered geometry.
//!
//! The renderer lays out and paints each block and derives its AccessKit text
//! runs from that same layout, so UI Automation's Text pattern reads, measures
//! and selects what is painted. A selection is expressed as [`TextLocation`]s.
//! The renderer never moves the reading position itself: it reports a
//! selection requested by assistive technology to its caller, which owns
//! navigation and passes back the selection to show.

use std::{cell::RefCell, ops::Range, rc::Rc};

use gpui::{
    A11ySubtreeBuilder, AccessibleAction, App, Div, FocusHandle, HighlightStyle, Hsla,
    InteractiveElement, ParentElement, Role, SharedString, Stateful, StatefulInteractiveElement,
    Styled, StyledText, TextLayout, Window,
    accesskit::{ActionData, TextSelection},
    div, point,
};

use crate::text::{Line, Runs};

/// A block of publication text in reading order.
pub struct TextBlock {
    pub kind: BlockKind,
    /// The block's text; `\n` marks a hard line break within it.
    pub text: SharedString,
}

#[derive(Clone, Copy)]
pub enum BlockKind {
    /// A heading of level 1 to 6.
    Heading(u8),
    Paragraph,
}

/// A logical position in publication text: a block and a UTF-8 byte offset
/// on a character boundary within it. The offset equal to the block's length
/// is the block's end.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct TextLocation {
    pub block: usize,
    pub offset: usize,
}

/// A selection or reading position; `focus` is where it extends to.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TextRange {
    pub anchor: TextLocation,
    pub focus: TextLocation,
}

impl TextRange {
    pub fn caret(location: TextLocation) -> Self {
        Self {
            anchor: location,
            focus: location,
        }
    }
}

/// The resolved publication colors and font family. The caller supplies
/// them explicitly; the renderer does not read application appearance or
/// fonts (RF-007, ARDR-014).
#[derive(Clone, Debug, PartialEq)]
pub struct PublicationStyle {
    pub text: Hsla,
    pub selection: Hsla,
    /// An available family. Characters it lacks use the Windows font
    /// fallback.
    pub font: SharedString,
}

/// Lays out `blocks` as one native text document named `label`.
///
/// `selection` is the caller's current selection; `on_select` receives a
/// selection requested by assistive technology.
#[expect(
    clippy::too_many_arguments,
    reason = "each input is independent and supplied by the Reader per frame"
)]
pub fn publication_text(
    id: &'static str,
    label: impl Into<SharedString>,
    blocks: &[TextBlock],
    style: PublicationStyle,
    selection: Option<TextRange>,
    focus: &FocusHandle,
    window: &Window,
    on_select: impl Fn(TextRange, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let scale = window.scale_factor();
    let lengths: Vec<usize> = blocks.iter().map(|block| block.text.len()).collect();
    let runs: Rc<RefCell<Vec<Option<Runs>>>> =
        Rc::new(RefCell::new(blocks.iter().map(|_| None).collect()));
    let request_runs = Rc::clone(&runs);
    let focus_action = focus.clone();
    // Like a text input, the document shows focus however it received it.
    let border = if focus.is_focused(window) {
        gpui::black()
    } else {
        gpui::transparent_black()
    };
    div()
        .id(id)
        .track_focus(&focus.clone().tab_stop(true))
        .border_2()
        .border_color(border)
        .text_color(style.text)
        .font_family(style.font.clone())
        .role(Role::Document)
        .aria_label(label)
        .on_a11y_action(AccessibleAction::Focus, move |_, window, cx| {
            window.focus(&focus_action, cx);
        })
        .on_a11y_action(
            AccessibleAction::SetTextSelection,
            move |data, window, cx| {
                let Some(ActionData::SetTextSelection(requested)) = data else {
                    return;
                };
                let runs = request_runs.borrow();
                let location = |position| {
                    runs.iter().enumerate().find_map(|(block, runs)| {
                        // The closing line break and the position after it are
                        // both the block's end.
                        let offset = runs.as_ref()?.offset(position)?.min(lengths[block]);
                        Some(TextLocation { block, offset })
                    })
                };
                if let (Some(anchor), Some(focus)) =
                    (location(requested.anchor), location(requested.focus))
                {
                    on_select(TextRange { anchor, focus }, window, cx);
                }
            },
        )
        .children(blocks.iter().enumerate().map(|(index, block)| {
            let highlight = selection.and_then(|selection| highlight(selection, index, block));
            let text =
                StyledText::new(block.text.clone()).with_highlights(highlight.map(|range| {
                    (
                        range,
                        HighlightStyle {
                            background_color: Some(style.selection),
                            ..HighlightStyle::default()
                        },
                    )
                }));
            let layout = text.layout().clone();
            let content = block.text.clone();
            let runs = Rc::clone(&runs);
            let element = div().id(("block", index));
            let element = match block.kind {
                BlockKind::Heading(level) => element
                    .role(Role::Heading)
                    .aria_level(usize::from(level))
                    .aria_label(block.text.clone()),
                BlockKind::Paragraph => element.role(Role::Paragraph),
            };
            element
                .a11y_synthetic_children(move |tree| {
                    let block_runs = block_runs(tree, &content, &layout, scale);
                    runs.borrow_mut()[index] = Some(block_runs);
                })
                .child(text)
        }))
        .a11y_synthetic_children(move |tree| {
            // The blocks, which are prepainted before this, recorded their runs.
            let runs = runs.borrow();
            let position = |location: TextLocation| {
                runs.get(location.block)?
                    .as_ref()?
                    .position(location.offset)
            };
            if let Some(selection) = selection
                && let (Some(anchor), Some(focus)) =
                    (position(selection.anchor), position(selection.focus))
            {
                tree.parent_node()
                    .set_text_selection(TextSelection { anchor, focus });
            }
        })
}

/// The part of `block` that `selection` covers.
fn highlight(selection: TextRange, index: usize, block: &TextBlock) -> Option<Range<usize>> {
    let start = selection.anchor.min(selection.focus);
    let end = selection.anchor.max(selection.focus);
    let from = match start.block.cmp(&index) {
        std::cmp::Ordering::Less => 0,
        std::cmp::Ordering::Equal => start.offset,
        std::cmp::Ordering::Greater => return None,
    };
    let to = match end.block.cmp(&index) {
        std::cmp::Ordering::Greater => block.text.len(),
        std::cmp::Ordering::Equal => end.offset,
        std::cmp::Ordering::Less => return None,
    };
    let text = &block.text;
    let (from, to) = (from.min(text.len()), to.min(text.len()));
    (from < to && text.is_char_boundary(from) && text.is_char_boundary(to)).then_some(from..to)
}

/// Text runs for every painted line of a laid-out block.
fn block_runs(tree: &mut A11ySubtreeBuilder, text: &str, layout: &TextLayout, scale: f32) -> Runs {
    let mut runs = Runs::default();
    // GPUI prepaints a block's text before running this, so its layout
    // has been measured and positioned.
    let origin = layout.bounds().origin;
    let height = layout.line_height();
    // The block ends with a line break (AccessKit's convention), which
    // assistive technology reads as the end of a paragraph.
    let accessible = format!(
        "{text}
"
    );
    let mut y = origin.y;
    let mut start = 0;
    for line in layout.line_layouts() {
        let end = start + line.len();
        let unwrapped = &line.unwrapped_layout;
        let breaks = line.wrap_boundaries.iter().map(|boundary| {
            start + unwrapped.runs[boundary.run_ix].glyphs[boundary.glyph_ix].index
        });
        let mut segment = start;
        // Each painted line, the last one with its line break.
        for segment_end in breaks.chain([end + 1]) {
            let left = unwrapped.x_for_index(segment - start);
            runs.push(
                tree,
                Line {
                    text: &accessible,
                    bytes: segment..segment_end,
                    x: |offset: usize| unwrapped.x_for_index(offset.min(end) - start) - left,
                    // GPUI paints every wrapped row from the block's left edge.
                    origin: point(origin.x, y),
                    height,
                    scale,
                },
            );
            y += height;
            segment = segment_end;
        }
        start = end + 1;
    }
    runs
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(text: &'static str) -> TextBlock {
        TextBlock {
            kind: BlockKind::Paragraph,
            text: text.into(),
        }
    }

    fn range(anchor: (usize, usize), focus: (usize, usize)) -> TextRange {
        let location = |(block, offset)| TextLocation { block, offset };
        TextRange {
            anchor: location(anchor),
            focus: location(focus),
        }
    }

    #[test]
    fn a_selection_highlights_the_part_of_each_block_it_covers() {
        let text = block("Việt Nam");
        // Reversed and spanning three blocks.
        let selection = range((2, 2), (0, 6));
        assert_eq!(highlight(selection, 0, &text), Some(6..text.text.len()));
        assert_eq!(highlight(selection, 1, &text), Some(0..text.text.len()));
        assert_eq!(highlight(selection, 2, &text), Some(0..2));
        assert_eq!(highlight(selection, 3, &text), None);
        // A caret highlights nothing.
        assert_eq!(highlight(range((0, 2), (0, 2)), 0, &text), None);
    }

    #[test]
    fn an_invalid_selection_highlights_nothing() {
        let text = block("Việt");
        // Inside the three-byte "ệ".
        assert_eq!(highlight(range((0, 0), (0, 3)), 0, &text), None);
        // Past the end of the block is its end.
        assert_eq!(highlight(range((0, 1), (0, 99)), 0, &text), Some(1..6));
        assert_eq!(highlight(range((0, 50), (0, 99)), 0, &text), None);
    }
}
