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
    use image::Rgba;

    fn thumbnail() -> DynamicImage {
        DynamicImage::ImageRgba8(RgbaImage::from_fn(320, 480, |x, y| {
            Rgba([
                (x % 251) as u8,
                (y % 253) as u8,
                ((x * y) % 255) as u8,
                (x % 256) as u8,
            ])
        }))
    }

    #[test]
    fn lossless_cache_preserves_pixels_and_detects_damage() {
        for image in [
            thumbnail(),
            DynamicImage::ImageRgb8(thumbnail().into_rgb8()),
        ] {
            let encoded = encode_cached(&image).unwrap();
            let (decoded, legacy) = decode_cached(&encoded).unwrap();
            assert!(!legacy);
            assert_eq!(decoded, image);
            let mut corrupt = encoded.clone();
            let middle = corrupt.len() / 2;
            corrupt[middle] ^= 1;
            assert!(decode_cached(&corrupt).is_none());
            assert!(decode_cached(&encoded[..encoded.len() / 2]).is_none());
        }
    }

    #[test]
    fn legacy_png_is_read_without_regeneration_and_dimensions_are_bounded() {
        let image = thumbnail();
        let (decoded, legacy) = decode_cached(&png_bytes(&image).unwrap()).unwrap();
        assert!(legacy);
        assert_eq!(decoded, image);
        let too_wide = DynamicImage::ImageRgba8(RgbaImage::new(COVER_WIDTH + 1, 1));
        assert!(decode_cached(&encode_cached(&too_wide).unwrap()).is_none());
        assert!(decode_cached(&png_bytes(&too_wide).unwrap()).is_none());
    }

    #[test]
    #[ignore = "development-only codec comparison"]
    fn measures_cover_cache_codecs() {
        use std::{hint::black_box, time::Instant};
        let image = thumbnail();
        let png = png_bytes(&image).unwrap();
        let qoi = encode_cached(&image).unwrap();
        let measure = |bytes: &[u8]| {
            let start = Instant::now();
            for _ in 0..32 {
                black_box(decode_cached(black_box(bytes)).unwrap());
            }
            start.elapsed().as_secs_f64() * 1000. / 32.
        };
        let mut old: Vec<_> = (0..5).map(|_| measure(&png)).collect();
        let mut new: Vec<_> = (0..5).map(|_| measure(&qoi)).collect();
        old.sort_by(f64::total_cmp);
        new.sort_by(f64::total_cmp);
        println!(
            "decode ms: PNG {:.3}, QOI {:.3}, {:.2}x; encoded bytes {} vs {}",
            old[2],
            new[2],
            old[2] / new[2],
            png.len(),
            qoi.len()
        );
    }
}
