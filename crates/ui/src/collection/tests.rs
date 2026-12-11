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
fn decoded_artwork_preserves_pixel_order_and_alpha_for_rendering() {
    let rgba = RgbaImage::from_raw(2, 1, vec![10, 20, 30, 127, 40, 50, 60, 0]).unwrap();
    let image = rgba_image(rgba);
    assert_eq!(image.size(0).width.0, 2);
    assert_eq!(image.size(0).height.0, 1);
    assert_eq!(
        image.as_bytes(0).unwrap(),
        &[30, 20, 10, 127, 60, 50, 40, 0]
    );
}
