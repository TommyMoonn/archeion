use image::{ImageFormat, Rgba, RgbaImage};

use super::png_image;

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
