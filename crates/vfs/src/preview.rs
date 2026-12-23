//! Rich file previews for Space-bar quick look: PDF pages through Windows' own
//! PDF engine (`Windows.Data.Pdf`) and cover art / first frames through the
//! shell thumbnail provider (`IShellItemImageFactory`).
//!
//! Both APIs block and need an apartment, so each call runs on a short-lived
//! worker thread and hands back plain RGBA pixels.

use std::path::Path;

/// Straight-alpha RGBA pixels, top-down rows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreviewImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// One rendered PDF page plus the document's page count.
#[derive(Clone, Debug)]
pub struct PdfPage {
    pub pages: u32,
    pub page: u32,
    pub image: PreviewImage,
}

/// Widest page we render for the preview panel.
const MAX_PAGE_WIDTH: u32 = 4096;
/// Box the shell thumbnail is asked to fit in.
const THUMBNAIL_BOX: u32 = 2048;

/// Decode any image format the `image` crate knows. Very large pictures are
/// downscaled to `max_side` with a quality filter so zooming stays sharp without
/// keeping a huge bitmap in memory.
pub fn decode_image_file(path: &Path, max_side: u32) -> Result<PreviewImage, String> {
    let mut reader = image::ImageReader::open(path)
        .map_err(|error| format!("Could not open the image: {error}"))?
        .with_guessed_format()
        .map_err(|error| format!("Could not read the image: {error}"))?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(1536 * 1024 * 1024);
    reader.limits(limits);
    let decoded = reader
        .decode()
        .map_err(|error| format!("Could not decode the image: {error}"))?;
    let max_side = max_side.max(1);
    let image = if decoded.width() > max_side || decoded.height() > max_side {
        decoded.resize(max_side, max_side, image::imageops::FilterType::Lanczos3)
    } else {
        decoded
    };
    let rgba = image.into_rgba8();
    let (width, height) = rgba.dimensions();
    Ok(PreviewImage {
        width,
        height,
        rgba: rgba.into_raw(),
    })
}

#[cfg(windows)]
mod imp {
    use super::*;

    use windows::Data::Pdf::{PdfDocument, PdfPageRenderOptions};
    use windows::Storage::StorageFile;
    use windows::Storage::Streams::{DataReader, InMemoryRandomAccessStream};
    use windows::Win32::Foundation::SIZE;
    use windows::Win32::Graphics::Gdi::{
        BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DIBSECTION, DeleteObject,
        GetDC, GetDIBits, GetObjectW, HBITMAP, HGDIOBJ, ReleaseDC,
    };
    use windows::Win32::System::Com::{
        COINIT_APARTMENTTHREADED, COINIT_MULTITHREADED, CoInitializeEx,
    };
    use windows::Win32::UI::Shell::{
        IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF, SIIGBF_BIGGERSIZEOK,
        SIIGBF_RESIZETOFIT, SIIGBF_THUMBNAILONLY,
    };
    use windows::core::{HSTRING, PCWSTR};

    fn wide(path: &Path) -> Vec<u16> {
        path.as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    use std::os::windows::ffi::OsStrExt;

    pub fn render_pdf_page(path: &Path, page: u32, width: u32) -> Result<PdfPage, String> {
        let path = path.to_path_buf();
        std::thread::Builder::new()
            .name("quick-look-pdf".into())
            .spawn(move || render_pdf(&path, page, width))
            .map_err(|error| format!("Could not start the PDF reader: {error}"))?
            .join()
            .map_err(|_| "The PDF reader stopped unexpectedly".to_string())?
    }

    fn render_pdf(path: &Path, page: u32, width: u32) -> Result<PdfPage, String> {
        // WinRT PDF rendering wants a multithreaded apartment.
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let wide_path = wide(path);
        let name = HSTRING::from_wide(&wide_path[..wide_path.len().saturating_sub(1)]);
        let file = StorageFile::GetFileFromPathAsync(&name)
            .and_then(|op| op.join())
            .map_err(|_| "Could not open the file".to_string())?;
        let doc = match PdfDocument::LoadFromFileAsync(&file).and_then(|op| op.join()) {
            Ok(doc) => doc,
            // 0x8007052B ERROR_WRONG_PASSWORD
            Err(error) if error.code().0 as u32 == 0x8007_052B => {
                return Err("This PDF is password protected".to_string());
            }
            Err(_) => return Err("This file could not be read as a PDF".to_string()),
        };
        let pages = doc
            .PageCount()
            .map_err(|_| "Could not read the PDF".to_string())?;
        if pages == 0 {
            return Err("This PDF has no pages".to_string());
        }
        let page = page.min(pages - 1);
        let pdf_page = doc
            .GetPage(page)
            .map_err(|_| "Could not read this page".to_string())?;
        let stream = InMemoryRandomAccessStream::new()
            .map_err(|_| "Could not start the PDF renderer".to_string())?;
        let options = PdfPageRenderOptions::new()
            .map_err(|_| "Could not start the PDF renderer".to_string())?;
        options
            .SetDestinationWidth(width.clamp(16, MAX_PAGE_WIDTH))
            .map_err(|_| "Could not start the PDF renderer".to_string())?;
        pdf_page
            .RenderWithOptionsToStreamAsync(&stream, &options)
            .and_then(|action| action.join())
            .map_err(|_| "Could not render this page".to_string())?;
        let size = stream
            .Size()
            .map_err(|_| "Could not read the rendered page".to_string())?;
        if size == 0 || size > 64 * 1024 * 1024 {
            return Err("Could not read the rendered page".to_string());
        }
        let input = stream
            .GetInputStreamAt(0)
            .map_err(|_| "Could not read the rendered page".to_string())?;
        let reader = DataReader::CreateDataReader(&input)
            .map_err(|_| "Could not read the rendered page".to_string())?;
        reader
            .LoadAsync(size as u32)
            .and_then(|op| op.join())
            .map_err(|_| "Could not read the rendered page".to_string())?;
        let mut png = vec![0u8; size as usize];
        reader
            .ReadBytes(&mut png)
            .map_err(|_| "Could not read the rendered page".to_string())?;
        let decoded = image::load_from_memory_with_format(&png, image::ImageFormat::Png)
            .map_err(|_| "Could not decode the rendered page".to_string())?
            .into_rgba8();
        let (w, h) = decoded.dimensions();
        Ok(PdfPage {
            pages,
            page,
            image: PreviewImage {
                width: w,
                height: h,
                rgba: decoded.into_raw(),
            },
        })
    }

    /// Shell thumbnail (cover art for audio, first frame for video), or an
    /// error when the file has no picture of its own.
    pub fn shell_thumbnail(path: &Path) -> Result<PreviewImage, String> {
        let path = path.to_path_buf();
        std::thread::Builder::new()
            .name("quick-look-thumb".into())
            .spawn(move || shell_image(&path))
            .map_err(|error| format!("Could not start the thumbnail reader: {error}"))?
            .join()
            .map_err(|_| "The thumbnail reader stopped unexpectedly".to_string())?
    }

    fn shell_image(path: &Path) -> Result<PreviewImage, String> {
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let wide_path = wide(path);
        let factory: IShellItemImageFactory =
            match unsafe { SHCreateItemFromParsingName(PCWSTR(wide_path.as_ptr()), None) } {
                Ok(factory) => factory,
                Err(_) => return Err("No preview available".to_string()),
            };
        let size = SIZE {
            cx: THUMBNAIL_BOX as i32,
            cy: THUMBNAIL_BOX as i32,
        };
        let flags = SIIGBF(SIIGBF_THUMBNAILONLY.0 | SIIGBF_RESIZETOFIT.0 | SIIGBF_BIGGERSIZEOK.0);
        let bitmap = match unsafe { factory.GetImage(size, flags) } {
            Ok(bitmap) => bitmap,
            Err(_) => return Err("No preview available".to_string()),
        };
        let result = hbitmap_to_rgba(bitmap);
        unsafe {
            let _ = DeleteObject(HGDIOBJ(bitmap.0));
        }
        result.ok_or_else(|| "No preview available".to_string())
    }

    fn hbitmap_to_rgba(bitmap: HBITMAP) -> Option<PreviewImage> {
        unsafe {
            let mut section = DIBSECTION::default();
            let copied = GetObjectW(
                HGDIOBJ(bitmap.0),
                std::mem::size_of::<DIBSECTION>() as i32,
                Some(&mut section as *mut _ as *mut _),
            );
            if (copied as usize) < std::mem::size_of::<BITMAP>() {
                return None;
            }
            let bm = section.dsBm;
            if bm.bmBits.is_null() || bm.bmBitsPixel != 32 {
                return None;
            }
            let width = bm.bmWidth as u32;
            let height = bm.bmHeight.unsigned_abs();
            if width == 0 || height == 0 || width > 8192 || height > 8192 {
                return None;
            }
            let mut bgra = vec![0u8; (width * height * 4) as usize];
            let mut info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width as i32,
                    biHeight: -(height as i32),
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let dc = GetDC(None);
            let lines = GetDIBits(
                dc,
                bitmap,
                0,
                height,
                Some(bgra.as_mut_ptr() as *mut _),
                &mut info,
                DIB_RGB_COLORS,
            );
            ReleaseDC(None, dc);
            if lines as u32 != height {
                return None;
            }
            Some(PreviewImage {
                width,
                height,
                rgba: bgra_to_rgba(&bgra),
            })
        }
    }

    /// Shell bitmaps are BGRA with premultiplied alpha (or alpha zeroed for
    /// opaque pictures). Convert to straight-alpha RGBA.
    fn bgra_to_rgba(bgra: &[u8]) -> Vec<u8> {
        let opaque = bgra.chunks_exact(4).all(|pixel| pixel[3] == 0);
        let mut rgba = vec![0u8; bgra.len()];
        for (source, target) in bgra.chunks_exact(4).zip(rgba.chunks_exact_mut(4)) {
            let alpha = if opaque { 255 } else { source[3] };
            if alpha == 0 {
                continue;
            }
            let unscale = |channel: u8| {
                if alpha == 255 {
                    channel
                } else {
                    ((channel as u32 * 255 + alpha as u32 / 2) / alpha as u32).min(255) as u8
                }
            };
            target[0] = unscale(source[2]);
            target[1] = unscale(source[1]);
            target[2] = unscale(source[0]);
            target[3] = alpha;
        }
        rgba
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn bgra_to_rgba_swaps_channels_and_straightens_alpha() {
            // premultiplied half-transparent red
            let bgra = [0, 0, 128, 128, 10, 20, 30, 255];
            let rgba = bgra_to_rgba(&bgra);
            assert_eq!(&rgba[0..4], &[255, 0, 0, 128]);
            assert_eq!(&rgba[4..8], &[30, 20, 10, 255]);
        }

        #[test]
        fn bgra_to_rgba_treats_all_zero_alpha_as_opaque() {
            let bgra = [10, 20, 30, 0];
            assert_eq!(bgra_to_rgba(&bgra), vec![30, 20, 10, 255]);
        }

        #[test]
        fn decodes_an_image_file() {
            let path = std::env::temp_dir().join(format!("dfe-preview-{}.png", std::process::id()));
            let mut source = image::RgbaImage::new(4, 2);
            source.put_pixel(0, 0, image::Rgba([10, 20, 30, 255]));
            source.save(&path).unwrap();
            let preview = decode_image_file(&path, 64).unwrap();
            let _ = std::fs::remove_file(&path);
            assert_eq!((preview.width, preview.height), (4, 2));
            assert_eq!(&preview.rgba[0..4], &[10, 20, 30, 255]);
        }

        #[test]
        fn decodes_a_large_image_downscaled_with_aspect_ratio() {
            let path =
                std::env::temp_dir().join(format!("dfe-preview-big-{}.png", std::process::id()));
            let source = image::RgbaImage::from_pixel(200, 100, image::Rgba([0, 0, 255, 255]));
            source.save(&path).unwrap();
            let preview = decode_image_file(&path, 50).unwrap();
            let _ = std::fs::remove_file(&path);
            assert_eq!((preview.width, preview.height), (50, 25));
        }

        #[test]
        fn renders_a_synthetic_pdf_page() {
            let path = std::env::temp_dir().join(format!("dfe-preview-{}.pdf", std::process::id()));
            let content = b"0 0 1 rg 20 20 160 60 re f";
            let objects = [
                "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
                "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 100] /Contents 4 0 R >>"
                    .to_string(),
                format!(
                    "<< /Length {} >>\nstream\n{}\nendstream",
                    content.len(),
                    std::str::from_utf8(content).unwrap()
                ),
            ];
            let mut pdf = b"%PDF-1.4\n".to_vec();
            let mut offsets = Vec::new();
            for (index, object) in objects.iter().enumerate() {
                offsets.push(pdf.len());
                pdf.extend_from_slice(
                    format!("{} 0 obj\n{}\nendobj\n", index + 1, object).as_bytes(),
                );
            }
            let xref = pdf.len();
            pdf.extend_from_slice(
                format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes(),
            );
            for offset in offsets {
                pdf.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
            }
            pdf.extend_from_slice(
                format!(
                    "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
                    objects.len() + 1
                )
                .as_bytes(),
            );
            std::fs::write(&path, pdf).unwrap();
            let page = render_pdf_page(&path, 0, 400).unwrap();
            let _ = std::fs::remove_file(&path);
            assert_eq!(page.pages, 1);
            assert_eq!(page.page, 0);
            assert_eq!(page.image.width, 400);
            assert!(page.image.height > 0);
            assert_eq!(
                page.image.rgba.len(),
                (page.image.width * page.image.height * 4) as usize
            );
        }
    }
}

#[cfg(windows)]
pub use imp::{render_pdf_page, shell_thumbnail};

#[cfg(not(windows))]
pub fn render_pdf_page(_path: &Path, _page: u32, _width: u32) -> Result<PdfPage, String> {
    Err("PDF preview is only available on Windows".to_string())
}

#[cfg(not(windows))]
pub fn shell_thumbnail(_path: &Path) -> Result<PreviewImage, String> {
    Err("Thumbnail preview is only available on Windows".to_string())
}
