//! AccessKit text runs for painted text.
//!
//! `renderer` keeps an identical builder for publication text because
//! neither package may depend on the other (STR-004).

use std::ops::Range;

use gpui::{
    A11ySubtreeBuilder, Pixels, Point,
    accesskit::{Node, NodeId, Rect, Role, TextDirection, TextPosition},
};
use unicode_segmentation::UnicodeSegmentation;

/// AccessKit indexes characters within a run by `u8` (word starts).
const RUN_CHARACTERS: usize = u8::MAX as usize;

/// A run's characters: grapheme clusters, split only where one exceeds
/// AccessKit's 255-byte character length. Ranges are text byte offsets.
fn characters(text: &str, line: Range<usize>) -> Vec<Range<usize>> {
    let mut characters = Vec::new();
    for (start, grapheme) in text[line.clone()].grapheme_indices(true) {
        let start = line.start + start;
        if grapheme.len() <= usize::from(u8::MAX) {
            characters.push(start..start + grapheme.len());
        } else {
            characters.extend(
                grapheme
                    .char_indices()
                    .map(|(index, c)| start + index..start + index + c.len_utf8()),
            );
        }
    }
    characters
}

/// One painted line of text, as assistive technology reads it.
pub(crate) struct Line<'a, X> {
    pub text: &'a str,
    pub bytes: Range<usize>,
    /// Horizontal position of a text byte offset, relative to `origin`.
    pub x: X,
    pub origin: Point<Pixels>,
    pub height: Pixels,
    pub scale: f32,
}

struct Run {
    id: NodeId,
    bytes: Range<usize>,
    /// Start offsets of the run's characters.
    starts: Vec<usize>,
}

/// The text runs of one text node and the mapping between their positions
/// and text byte offsets.
#[derive(Default)]
pub(crate) struct Runs(Vec<Run>);

impl Runs {
    /// Adds `line` as children of the current node, split into runs that
    /// AccessKit can index.
    pub(crate) fn push<X: Fn(usize) -> Pixels>(
        &mut self,
        tree: &mut A11ySubtreeBuilder,
        line: Line<'_, X>,
    ) {
        let physical = |pixels: Pixels| f32::from(pixels) * line.scale;
        let characters = characters(line.text, line.bytes.clone());
        let chunks: Vec<&[Range<usize>]> = if characters.is_empty() {
            vec![&[]]
        } else {
            characters.chunks(RUN_CHARACTERS).collect()
        };
        let first = self.0.len();
        let ids: Vec<NodeId> = (first..first + chunks.len())
            .map(|index| tree.synthetic_node_id(("run", index)))
            .collect();
        for (index, chunk) in chunks.into_iter().enumerate() {
            let bytes = chunk.first().map_or(line.bytes.start, |c| c.start)
                ..chunk.last().map_or(line.bytes.start, |c| c.end);
            let start = (line.x)(bytes.start);
            let mut node = Node::new(Role::TextRun);
            node.set_value(&line.text[bytes.clone()]);
            // Positions run left to right; AccessKit reports no character
            // bounds without a direction. Bidirectional text is not laid out.
            node.set_text_direction(TextDirection::LeftToRight);
            node.set_bounds(Rect {
                x0: f64::from(physical(line.origin.x + start)),
                y0: f64::from(physical(line.origin.y)),
                x1: f64::from(physical(line.origin.x + (line.x)(bytes.end))),
                y1: f64::from(physical(line.origin.y + line.height)),
            });
            // `characters` keeps every length within u8.
            node.set_character_lengths(chunk.iter().map(|c| c.len() as u8).collect::<Vec<_>>());
            node.set_character_positions(
                chunk
                    .iter()
                    .map(|c| physical((line.x)(c.start) - start))
                    .collect::<Vec<_>>(),
            );
            node.set_character_widths(
                chunk
                    .iter()
                    .map(|c| physical((line.x)(c.end) - (line.x)(c.start)))
                    .collect::<Vec<_>>(),
            );
            let starts: Vec<usize> = chunk.iter().map(|c| c.start).collect();
            // A word keeps its trailing whitespace (AccessKit's convention).
            node.set_word_starts(
                line.text[bytes.clone()]
                    .split_word_bound_indices()
                    .filter(|(offset, word)| *offset == 0 || !word.trim().is_empty())
                    // A chunk holds at most 255 characters.
                    .map(|(offset, _)| starts.partition_point(|s| *s < bytes.start + offset) as u8)
                    .collect::<Vec<_>>(),
            );
            // Runs that split one painted line form a single line.
            if index > 0 {
                node.set_previous_on_line(ids[index - 1]);
            }
            if let Some(next) = ids.get(index + 1) {
                node.set_next_on_line(*next);
            }
            let id = ids[index];
            tree.push_child(id, node);
            self.0.push(Run { id, bytes, starts });
        }
    }

    /// The position of a text byte offset; inside a character it rounds up.
    pub(crate) fn position(&self, offset: usize) -> Option<TextPosition> {
        let run = self
            .0
            .iter()
            .find(|run| offset < run.bytes.end)
            .or(self.0.last())?;
        Some(TextPosition {
            node: run.id,
            character_index: run.starts.partition_point(|start| *start < offset),
        })
    }

    /// The text byte offset of a position in one of these runs.
    pub(crate) fn offset(&self, position: TextPosition) -> Option<usize> {
        let run = self.0.iter().find(|run| run.id == position.node)?;
        match run.starts.get(position.character_index) {
            Some(start) => Some(*start),
            None => (position.character_index == run.starts.len()).then_some(run.bytes.end),
        }
    }
}
