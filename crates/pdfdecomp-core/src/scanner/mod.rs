pub mod inpaint;
pub mod ocr;

use image::{Rgb, RgbImage};

use crate::error::{PdfDecompError, Result};

pub use inpaint::{inpaint_rgb, rect_mask};
use ocr::{recognize_ascii_line_with_cache, OcrTemplateCache};
pub use ocr::{blend_rgba, rasterize_text, recognize_ascii_line, OcrBox};

#[derive(Debug, Clone)]
pub struct ScannedEditResult {
    pub image_rgb: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub inpainted_pixels: usize,
    pub text_bbox_px: (u32, u32, u32, u32),
}

/// Erase a scanned text box with patch-based paper-texture inpainting and
/// reprint the replacement text with matched ink color and font metrics.
#[allow(clippy::too_many_arguments)]
pub fn edit_scanned_region(
    image_rgb: &[u8],
    width: u32,
    height: u32,
    target_bbox_px: (u32, u32, u32, u32),
    new_text: &str,
    font_bytes: &[u8],
    font_size: f32,
    ink_rgb: [u8; 3],
) -> Result<ScannedEditResult> {
    if image_rgb.len() != (width * height * 3) as usize {
        return Err(PdfDecompError::Scanner(
            "RGB buffer length does not match dimensions".into(),
        ));
    }
    let mut image = RgbImage::from_raw(width, height, image_rgb.to_vec())
        .ok_or_else(|| PdfDecompError::Scanner("failed to wrap RGB buffer".into()))?;
    let (x0, y0, x1, y1) = target_bbox_px;
    let mut mask = rect_mask(
        width as usize,
        height as usize,
        x0 as usize,
        y0 as usize,
        x1 as usize,
        y1 as usize,
        2,
    );
    let inpainted = inpaint_rgb(&mut image, &mut mask, 3, 18)?;
    let (rgba, tw, th) = rasterize_text(new_text, font_bytes, font_size, ink_rgb)?;
    blend_rgba(&mut image, &rgba, tw, th, x0 as i32, y0 as i32);
    Ok(ScannedEditResult {
        image_rgb: image.into_raw(),
        width,
        height,
        inpainted_pixels: inpainted,
        text_bbox_px: target_bbox_px,
    })
}

/// Segment a scanned page into text lines by horizontal projection and run the
/// lightweight ASCII OCR on each line.
pub fn recognize_page_ascii(
    image_rgb: &[u8],
    width: u32,
    height: u32,
    font_bytes: &[u8],
    font_size: f32,
) -> Result<Vec<OcrBox>> {
    if image_rgb.len() != (width * height * 3) as usize {
        return Err(PdfDecompError::Scanner(
            "RGB buffer length does not match dimensions".into(),
        ));
    }
    let image = RgbImage::from_raw(width, height, image_rgb.to_vec())
        .ok_or_else(|| PdfDecompError::Scanner("failed to wrap RGB buffer".into()))?;
    let w = width as usize;
    let h = height as usize;
    let mut row_ink = vec![0usize; h];
    let mut gray = vec![0u8; w * h];
    let mut sum = 0u64;
    for y in 0..h {
        for x in 0..w {
            let p = image.get_pixel(x as u32, y as u32);
            let l = (0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32) as u8;
            gray[y * w + x] = l;
            sum += l as u64;
        }
    }
    let mean = (sum / (w * h).max(1) as u64) as i32;
    let threshold = (mean - 35).clamp(0, 255) as u8;
    for y in 0..h {
        for x in 0..w {
            if gray[y * w + x] < threshold {
                row_ink[y] += 1;
            }
        }
    }
    let mut lines: Vec<(usize, usize)> = Vec::new();
    let mut start: Option<usize> = None;
    for (y, &ink) in row_ink.iter().enumerate().take(h) {
        if ink > 2 {
            if start.is_none() {
                start = Some(y);
            }
        } else if let Some(s) = start.take() {
            if y - s >= 4 {
                lines.push((s, y));
            }
        }
    }
    if let Some(s) = start {
        if h - s >= 4 {
            lines.push((s, h));
        }
    }
    let mut out = Vec::new();
    let mut template_cache = OcrTemplateCache::default();
    for (y0, y1) in lines {
        let mut x0 = w;
        let mut x1 = 0usize;
        for y in y0..y1 {
            for x in 0..w {
                if gray[y * w + x] < threshold {
                    x0 = x0.min(x);
                    x1 = x1.max(x + 1);
                }
            }
        }
        if x1 <= x0 {
            continue;
        }
        let boxes = recognize_ascii_line_with_cache(
            &image,
            (x0 as u32, y0 as u32, x1 as u32, y1 as u32),
            font_bytes,
            font_size,
            &mut template_cache,
        )?;
        let mut heights: Vec<u32> = boxes.iter().map(|b| b.height()).filter(|&h| h > 0).collect();
        heights.sort_unstable();
        let median_h = heights.get(heights.len() / 2).copied().unwrap_or(0);
        let single_box_line = boxes.len() == 1;
        out.extend(boxes.into_iter().filter(|b| {
            let bw = b.x1.saturating_sub(b.x0);
            let bh = b.y1.saturating_sub(b.y0);
            let outlier = median_h > 0
                && (bh > median_h.saturating_mul(4) || bw > median_h.saturating_mul(6));
            let huge = bw > width / 2 || bh > height / 12;
            !(outlier || (huge && (b.text == "?" || single_box_line)))
        }));
    }
    Ok(out)
}

/// Replace a scanned page's image buffer with a re-encoded PNG for PDF embedding.
pub fn encode_png(image_rgb: &[u8], width: u32, height: u32) -> Result<Vec<u8>> {
    let image = RgbImage::from_raw(width, height, image_rgb.to_vec())
        .ok_or_else(|| PdfDecompError::Scanner("failed to wrap RGB buffer".into()))?;
    let mut out = std::io::Cursor::new(Vec::new());
    image
        .write_to(&mut out, image::ImageFormat::Png)
        .map_err(|e| PdfDecompError::Scanner(format!("PNG encode: {e}")))?;
    Ok(out.into_inner())
}

/// Build a simple synthetic paper texture for tests and demos.
pub fn synthetic_paper(width: u32, height: u32, seed: u32) -> Vec<u8> {
    let img = RgbImage::from_fn(width, height, |x, y| {
        let n = (x.wrapping_mul(1103515245).wrapping_add(y.wrapping_mul(12345)).wrapping_add(seed)) >> 16;
        let v = 238u8.saturating_sub((n % 14) as u8);
        Rgb([v, v.saturating_sub(2), v.saturating_sub(5)])
    });
    img.into_raw()
}
