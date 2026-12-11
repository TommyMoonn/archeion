//! Lossless, bounded cover-cache encoding. QOI avoids PNG's DEFLATE and
//! adaptive filters; a checksum rejects damaged payloads before decoding.
use std::io::{self, Cursor};

use image::{DynamicImage, ImageFormat, ImageReader, Limits, RgbImage, RgbaImage};

pub const COVER_WIDTH: u32 = 320;
pub const COVER_HEIGHT: u32 = 480;
const MAGIC: &[u8] = b"QOI1";

pub(crate) fn encode_cached(image: &DynamicImage) -> io::Result<Vec<u8>> {
    let bytes = qoi::encode_to_vec(image.as_bytes(), image.width(), image.height())
        .map_err(io::Error::other)?;
    let mut payload = Vec::with_capacity(MAGIC.len() + 4 + bytes.len());
    payload.extend_from_slice(MAGIC);
    payload.extend_from_slice(&crc32fast::hash(&bytes).to_le_bytes());
    payload.extend_from_slice(&bytes);
    Ok(payload)
}

/// Returns the thumbnail and whether it is a legacy PNG needing migration.
pub(crate) fn decode_cached(payload: &[u8]) -> Option<(DynamicImage, bool)> {
    if let Some(payload) = payload.strip_prefix(MAGIC) {
        let (checksum, bytes) = payload.split_at_checked(4)?;
        let header = qoi::decode_header(bytes).ok()?;
        if header.width > COVER_WIDTH
            || header.height > COVER_HEIGHT
            || crc32fast::hash(bytes).to_le_bytes() != checksum
        {
            return None;
        }
        let (_, pixels) = qoi::decode_to_vec(bytes).ok()?;
        let image = match header.channels {
            qoi::Channels::Rgb => {
                DynamicImage::ImageRgb8(RgbImage::from_raw(header.width, header.height, pixels)?)
            }
            qoi::Channels::Rgba => {
                DynamicImage::ImageRgba8(RgbaImage::from_raw(header.width, header.height, pixels)?)
            }
        };
        return Some((image, false));
    }
    if !payload.starts_with(b"\x89PNG\r\n\x1a\n") {
        return None;
    }
    let mut reader = ImageReader::with_format(Cursor::new(payload), ImageFormat::Png);
    let mut limits = Limits::default();
    limits.max_image_width = Some(COVER_WIDTH);
    limits.max_image_height = Some(COVER_HEIGHT);
    reader.limits(limits);
    let image = reader.decode().ok()?;
    // Old PNGs were RGB/RGBA; normalize other valid PNG color types before
    // migration so the new encoder always receives 8-bit channels.
    let image = if image.color().has_alpha() {
        DynamicImage::ImageRgba8(image.into_rgba8())
    } else {
        DynamicImage::ImageRgb8(image.into_rgb8())
    };
    Some((image, true))
}

/// Preserve the existing PNG-returning catalog API without encoding PNGs on
/// the native path, which only needs decoded pixels.
#[cfg(windows)]
pub(crate) fn png_bytes(image: &DynamicImage) -> io::Result<Vec<u8>> {
    let mut bytes = Cursor::new(Vec::new());
    image
        .write_to(&mut bytes, ImageFormat::Png)
        .map_err(io::Error::other)?;
    Ok(bytes.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn thumbnail() -> DynamicImage {
        DynamicImage::ImageRgba8(
            RgbaImage::from_raw(
                2,
                2,
                vec![10, 20, 30, 255, 90, 8, 7, 0, 0, 60, 10, 127, 1, 2, 3, 255],
            )
            .unwrap(),
        )
    }

    #[test]
    fn lossless_cache_preserves_pixels_and_rejects_corrupted_payloads() {
        for image in [
            thumbnail(),
            DynamicImage::ImageRgb8(thumbnail().into_rgb8()),
        ] {
            let encoded = encode_cached(&image).unwrap();
            let (decoded, _) = decode_cached(&encoded).unwrap();
            assert_eq!(decoded, image);
            let mut corrupt = encoded.clone();
            let middle = corrupt.len() / 2;
            corrupt[middle] ^= 1;
            assert!(decode_cached(&corrupt).is_none());
            assert!(decode_cached(&encoded[..encoded.len() / 2]).is_none());
        }
    }

    #[test]
    fn cache_rejects_images_outside_the_thumbnail_bounds() {
        for (width, height) in [(COVER_WIDTH + 1, 1), (1, COVER_HEIGHT + 1)] {
            let oversized = DynamicImage::ImageRgba8(RgbaImage::new(width, height));
            assert!(decode_cached(&encode_cached(&oversized).unwrap()).is_none());
            let mut png = Cursor::new(Vec::new());
            oversized.write_to(&mut png, ImageFormat::Png).unwrap();
            assert!(decode_cached(png.get_ref()).is_none());
        }
    }
}
