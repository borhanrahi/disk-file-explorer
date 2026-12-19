//! Picture conversions through the `image` crate.

use std::path::Path;

use image::{DynamicImage, ImageFormat, Rgb, RgbImage};

pub fn convert(source: &Path, target: &Path) -> Result<(), String> {
    let reader = image::ImageReader::open(source)
        .map_err(|error| format!("Could not open the picture: {error}"))?
        .with_guessed_format()
        .map_err(|error| format!("Could not read the picture: {error}"))?;
    let image = reader
        .decode()
        .map_err(|error| format!("Could not decode the picture: {error}"))?;
    let format =
        ImageFormat::from_path(target).map_err(|_| "Unknown picture format".to_string())?;
    match format {
        ImageFormat::Jpeg => flatten_on_white(image)
            .save_with_format(target, format)
            .map_err(|error| error.to_string()),
        ImageFormat::Ico => {
            // ICO holds small icons; shrink anything bigger than 256 px.
            let width = image.width();
            let height = image.height();
            let fitted = if width > 256 || height > 256 {
                image.resize(256, 256, image::imageops::FilterType::Lanczos3)
            } else {
                image
            };
            fitted
                .save_with_format(target, format)
                .map_err(|error| error.to_string())
        }
        _ => image
            .save_with_format(target, format)
            .map_err(|error| error.to_string()),
    }
}

/// JPEG has no alpha: put transparent pixels on white instead of black.
fn flatten_on_white(image: DynamicImage) -> DynamicImage {
    let rgba = image.to_rgba8();
    let mut rgb = RgbImage::new(rgba.width(), rgba.height());
    for (x, y, pixel) in rgba.enumerate_pixels() {
        let alpha = u16::from(pixel[3]);
        let blend = |channel: u8| -> u8 {
            let value = u16::from(channel) * alpha + 255 * (255 - alpha);
            (value / 255) as u8
        };
        rgb.put_pixel(
            x,
            y,
            Rgb([blend(pixel[0]), blend(pixel[1]), blend(pixel[2])]),
        );
    }
    DynamicImage::ImageRgb8(rgb)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn png_to_bmp_and_back() {
        let dir = std::env::temp_dir().join(format!("dfe-picture-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let source = dir.join("a.png");
        let mut rgba = image::RgbaImage::new(8, 6);
        for (x, y, pixel) in rgba.enumerate_pixels_mut() {
            *pixel = image::Rgba([(x * 20) as u8, (y * 30) as u8, 128, 255]);
        }
        rgba.save(&source).unwrap();
        let bmp = dir.join("a.bmp");
        convert(&source, &bmp).unwrap();
        let png = dir.join("back.png");
        convert(&bmp, &png).unwrap();
        let decoded = image::open(&png).unwrap();
        assert_eq!(decoded.width(), 8);
        assert_eq!(decoded.height(), 6);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
