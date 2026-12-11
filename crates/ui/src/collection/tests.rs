use image::{ImageFormat, Rgba, RgbaImage};

use super::{png_image, rgba_image};

#[test]
fn png_artwork_decodes_to_the_bgra_frame_gpui_draws() {
    let mut png = Vec::new();
    RgbaImage::from_pixel(2, 3, Rgba([10, 20, 30, 255]))
        .write_to(&mut std::io::Cursor::new(&mut png), ImageFormat::Png)
        .unwrap();
    let image = png_image(&png).unwrap();
    assert_eq!(image.size(0).width.0, 2);
    assert_eq!(image.size(0).height.0, 3);
    assert_eq!(&image.as_bytes(0).unwrap()[..4], &[30, 20, 10, 255]);
    assert!(png_image(b"not a png").is_none());
}

#[test]
fn decoded_artwork_preserves_dimensions_and_alpha_when_uploaded() {
    let image = rgba_image(RgbaImage::from_pixel(2, 3, Rgba([10, 20, 30, 127])));
    assert_eq!(image.size(0).width.0, 2);
    assert_eq!(image.size(0).height.0, 3);
    assert_eq!(&image.as_bytes(0).unwrap()[..4], &[30, 20, 10, 127]);
}

/// Isolated thumbnail CPU measurement, without filesystem or GPU costs.
/// Run in release mode for production-representative codec timings.
#[test]
#[ignore = "development-only performance measurement"]
fn measures_thumbnail_decode_path() {
    use image::{ImageReader, Limits};
    use std::{hint::black_box, io::Cursor, time::Instant};

    let mut png = Vec::new();
    RgbaImage::from_fn(320, 480, |x, y| {
        Rgba([(x % 251) as u8, (y % 253) as u8, ((x * y) % 255) as u8, 255])
    })
    .write_to(&mut Cursor::new(&mut png), ImageFormat::Png)
    .unwrap();
    let decode = || {
        let mut reader = ImageReader::with_format(Cursor::new(&png), ImageFormat::Png);
        let mut limits = Limits::default();
        limits.max_image_width = Some(320);
        limits.max_image_height = Some(480);
        reader.limits(limits);
        reader.decode().unwrap()
    };
    let measure = |duplicate: bool| {
        let start = Instant::now();
        for _ in 0..12 {
            let decoded = decode();
            let render = if duplicate {
                black_box(decoded);
                png_image(&png).unwrap()
            } else {
                rgba_image(decoded.into_rgba8())
            };
            black_box(render);
        }
        start.elapsed().as_secs_f64() * 1000. / 12.
    };
    let mut old = Vec::new();
    let mut new = Vec::new();
    for _ in 0..5 {
        old.push(measure(true));
        new.push(measure(false));
    }
    old.sort_by(f64::total_cmp);
    new.sort_by(f64::total_cmp);
    println!(
        "thumbnail CPU median ms/cover: double decode {:.3}, single decode {:.3}, ratio {:.2}x",
        old[2],
        new[2],
        old[2] / new[2]
    );
}
