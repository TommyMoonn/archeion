//! The approved Archeion logo (DSN-007, AST-005). The artwork is embedded so
//! it never loads from disk or the network at runtime; `assets/brand/README.md`
//! records its provenance. It is outside the icon-family preference.

use std::{cell::RefCell, collections::HashMap, sync::Arc};

use gpui::{ImageSource, Img, ObjectFit, Rems, RenderImage, Styled, StyledImage, Window, img};
use image::{Frame, ImageFormat, RgbaImage, imageops::FilterType};

use crate::Theme;

const DARK: &str = "brand/archeion-logo-dark.png";
const LIGHT: &str = "brand/archeion-logo-light.png";

/// Every embedded brand file by its asset path.
pub(crate) const FILES: [(&str, &[u8]); 2] = [
    (
        DARK,
        include_bytes!("../assets/brand/archeion-logo-dark.png"),
    ),
    (
        LIGHT,
        include_bytes!("../assets/brand/archeion-logo-light.png"),
    ),
];

thread_local! {
    /// Each variant resampled once per device-pixel size in use.
    static RESAMPLED: RefCell<HashMap<(bool, u32), Arc<RenderImage>>> =
        RefCell::new(HashMap::new());
}

/// The logo for the shown palette's base, `size` square. It is decorative:
/// it sits beside the visible product name, which is text in the Display
/// role, so it adds nothing to the accessibility tree.
pub fn logo(size: Rems, theme: &Theme, window: &Window) -> Img {
    let pixels = f32::from(size.to_pixels(window.rem_size())) * window.scale_factor();
    // A logo is a few hundred device pixels at most.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let pixels = pixels.round().clamp(1., 4096.) as u32;
    img(source(theme.dark, pixels))
        .size(size)
        .flex_none()
        // The artwork is square; contain keeps its proportions in any box.
        .object_fit(ObjectFit::Contain)
}

/// The artwork at exactly `pixels` device pixels. The 500-pixel source drawn
/// small takes a single filtered sample per pixel on the GPU, which aliases
/// its fine strokes into grain; a Lanczos resample once per size keeps them
/// smooth. Should the embedded file ever fail to decode, GPUI draws it as is.
fn source(dark: bool, pixels: u32) -> ImageSource {
    RESAMPLED.with_borrow_mut(|cache| {
        if let Some(image) = cache.get(&(dark, pixels)) {
            return ImageSource::from(Arc::clone(image));
        }
        let bytes = FILES[usize::from(!dark)].1;
        let Ok(decoded) = image::load_from_memory_with_format(bytes, ImageFormat::Png) else {
            return ImageSource::from(variant(dark));
        };
        let image = Arc::new(resample(decoded.into_rgba8(), pixels));
        cache.insert((dark, pixels), Arc::clone(&image));
        ImageSource::from(image)
    })
}

/// Resamples in premultiplied alpha, so transparent pixels lend no color to
/// the edges, and returns the BGRA frame GPUI draws.
fn resample(mut rgba: RgbaImage, pixels: u32) -> RenderImage {
    let scale = |pixel: &mut image::Rgba<u8>, by: f32| {
        for channel in &mut pixel.0[..3] {
            // In range by construction: a channel times alpha over 255.
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let value = (f32::from(*channel) * by).round().min(255.) as u8;
            *channel = value;
        }
    };
    for pixel in rgba.pixels_mut() {
        let alpha = f32::from(pixel.0[3]) / 255.;
        scale(pixel, alpha);
    }
    let mut small = image::imageops::resize(&rgba, pixels, pixels, FilterType::Lanczos3);
    for pixel in small.pixels_mut() {
        let alpha = pixel.0[3];
        if alpha > 0 {
            scale(pixel, 255. / f32::from(alpha));
        }
        pixel.0.swap(0, 2);
    }
    RenderImage::new(vec![Frame::new(small)])
}

/// The light logo on a light base, otherwise the dark logo.
fn variant(dark: bool) -> &'static str {
    if dark { DARK } else { LIGHT }
}

#[cfg(test)]
mod tests;
