use anyhow::{Result, ensure};
use sha2::{Digest, Sha256};
use unicode_segmentation::UnicodeSegmentation;

use super::{Boundary, TextRevision};

pub(super) const MAX_TEXT_BYTES: usize = 32 * 1024 * 1024;
const MAX_TEXT_BLOCKS: usize = 250_000;
pub(super) const BLOCK_SEPARATOR: &str = "\n\n";

/// V1 text from the renderer's rendition-independent semantic blocks.
/// Each input block already has decoded XML text and authored line breaks,
/// with collapsible whitespace normalized. Layout wraps and media are absent.
#[derive(Debug)]
pub struct TextProjection {
    text: String,
    segments: Vec<Segment>,
    revision: TextRevision,
}

#[derive(Debug)]
struct Segment {
    start_byte: usize,
    end_byte: usize,
    start_scalar: u32,
    end_scalar: u32,
}

impl TextProjection {
    pub fn from_blocks<'a>(blocks: impl IntoIterator<Item = &'a str>) -> Result<Self> {
        let mut text = String::new();
        let mut segments = Vec::new();
        let mut scalar = 0;
        for (index, block) in blocks.into_iter().enumerate() {
            ensure!(index < MAX_TEXT_BLOCKS, "Too many EPUB text blocks");
            if block.is_empty() {
                continue;
            }
            let separator = if segments.is_empty() {
                ""
            } else {
                BLOCK_SEPARATOR
            };
            ensure!(
                text.len().saturating_add(block.len()) + separator.len() <= MAX_TEXT_BYTES,
                "EPUB text projection exceeds its byte limit"
            );
            text.push_str(separator);
            scalar += separator.len() as u32;
            let start_byte = text.len();
            text.push_str(block);
            let end_scalar = scalar + u32::try_from(block.chars().count())?;
            segments.push(Segment {
                start_byte,
                end_byte: text.len(),
                start_scalar: scalar,
                end_scalar,
            });
            scalar = end_scalar;
        }
        let revision = TextRevision(Sha256::digest(text.as_bytes()).into());
        Ok(Self {
            text,
            segments,
            revision,
        })
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn revision(&self) -> TextRevision {
        self.revision
    }

    /// Convert a transient UTF-8 offset to a logical boundary for capture.
    pub fn boundary_at_byte(&self, byte: usize) -> Option<Boundary> {
        if self.segments.is_empty() {
            return (byte == 0).then_some(Boundary::DocumentStart);
        }
        let segment = self
            .segments
            .get(self.segments.partition_point(|s| s.end_byte < byte))?;
        let start = segment.start_byte;
        let block = &self.text[start..segment.end_byte];
        let offset = byte.checked_sub(start)?;
        if !is_grapheme_boundary(block, offset) {
            return None;
        }
        let scalar = u32::try_from(block[..offset].chars().count()).ok()?;
        Some(Boundary::Text(segment.start_scalar + scalar))
    }

    /// Convert a valid logical boundary to a transient UTF-8 offset.
    pub fn byte_at(&self, boundary: Boundary) -> Option<usize> {
        let scalar = match boundary {
            Boundary::DocumentStart => return self.segments.is_empty().then_some(0),
            Boundary::Text(scalar) => scalar,
        };
        let segment = self
            .segments
            .get(self.segments.partition_point(|s| s.end_scalar < scalar))?;
        let offset = scalar.checked_sub(segment.start_scalar)?;
        let block = &self.text[segment.start_byte..segment.end_byte];
        let byte = block
            .char_indices()
            .map(|(byte, _)| byte)
            .chain([block.len()])
            .nth(offset as usize)?;
        is_grapheme_boundary(block, byte).then_some(segment.start_byte + byte)
    }
}

fn is_grapheme_boundary(block: &str, byte: usize) -> bool {
    byte == block.len() || block.grapheme_indices(true).any(|(start, _)| start == byte)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn v1_projection_keeps_distinct_scalar_grapheme_and_separator_boundaries() {
        let projection = TextProjection::from_blocks([
            "A e\u{301} \u{1f469}\u{200d}\u{1f52c}",
            "",
            "\u{7d42}\nline",
        ])
        .unwrap();
        assert_eq!(
            projection.text(),
            "A e\u{301} \u{1f469}\u{200d}\u{1f52c}\n\n\u{7d42}\nline"
        );
        assert_eq!(
            projection.revision().digest(),
            [
                0x28, 0x5a, 0xe1, 0xe7, 0x1d, 0xa9, 0x83, 0x30, 0xbc, 0x35, 0x49, 0x96, 0x5e, 0x07,
                0xe8, 0xf5, 0x5c, 0xb3, 0x19, 0x9c, 0xed, 0x28, 0xe0, 0xd4, 0x27, 0xeb, 0x3a, 0xf4,
                0x11, 0x32, 0x94, 0xc4,
            ]
        );
        for (scalar, byte) in [
            (0, 0),
            (4, 5),
            (5, 6),
            (8, 17),
            (10, 19),
            (12, 23),
            (16, 27),
        ] {
            assert_eq!(projection.byte_at(Boundary::Text(scalar)), Some(byte));
            assert_eq!(
                projection.boundary_at_byte(byte),
                Some(Boundary::Text(scalar))
            );
        }
        for scalar in [3, 6, 7, 9, 17, u32::MAX] {
            assert_eq!(projection.byte_at(Boundary::Text(scalar)), None);
        }
        for byte in [3, 4, 10, 13, 18, 20, 28] {
            assert_eq!(projection.boundary_at_byte(byte), None);
        }
        assert_eq!(projection.byte_at(Boundary::DocumentStart), None);
    }
}
