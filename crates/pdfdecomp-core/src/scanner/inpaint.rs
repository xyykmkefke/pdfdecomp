use image::RgbImage;

use crate::error::{PdfDecompError, Result};

/// Patch-based exemplar inpainting (Criminisi-style) for scanned paper texture.
/// The mask marks pixels to remove; the algorithm samples known paper texture
/// from a local search window and never uses generative models.
pub fn inpaint_rgb(
    image: &mut RgbImage,
    mask: &mut [bool],
    patch_radius: usize,
    search_radius: usize,
) -> Result<usize> {
    let (w, h) = (image.width() as usize, image.height() as usize);
    if mask.len() != w * h {
        return Err(PdfDecompError::Scanner(
            "inpaint mask dimensions do not match image".into(),
        ));
    }
    let mut remaining: usize = mask.iter().filter(|&&m| m).count();
    if remaining == 0 {
        return Ok(0);
    }
    let mut confidence: Vec<f32> = mask.iter().map(|&m| if m { 0.0 } else { 1.0 }).collect();
    let mut filled = 0usize;
    let max_iters = remaining * 2 + 64;
    let mut iter = 0usize;

    while remaining > 0 && iter < max_iters {
        iter += 1;
        // Find the fill-front pixel with the highest priority.
        let mut best: Option<(usize, usize, f32)> = None;
        for y in 0..h {
            for x in 0..w {
                let idx = y * w + x;
                if !mask[idx] {
                    continue;
                }
                let on_front = (x > 0 && !mask[idx - 1])
                    || (x + 1 < w && !mask[idx + 1])
                    || (y > 0 && !mask[idx - w])
                    || (y + 1 < h && !mask[idx + w]);
                if !on_front {
                    continue;
                }
                let conf = patch_confidence(&confidence, w, h, x, y, patch_radius);
                let data = gradient_magnitude(image, &mask, w, h, x, y);
                let priority = conf * (0.15 + data.min(1.0));
                if best.map(|(_, _, p)| priority > p).unwrap_or(true) {
                    best = Some((x, y, priority));
                }
            }
        }
        let Some((tx, ty, _)) = best else {
            break;
        };
        let (sx, sy) = find_best_source_patch(image, &mask, w, h, tx, ty, patch_radius, search_radius)
            .unwrap_or((tx, ty));
        let conf = patch_confidence(&confidence, w, h, tx, ty, patch_radius);
        let mut changed = 0usize;
        for dy in -(patch_radius as isize)..=(patch_radius as isize) {
            for dx in -(patch_radius as isize)..=(patch_radius as isize) {
                let px = tx as isize + dx;
                let py = ty as isize + dy;
                if px < 0 || py < 0 || px >= w as isize || py >= h as isize {
                    continue;
                }
                let px = px as usize;
                let py = py as usize;
                let idx = py * w + px;
                if !mask[idx] {
                    continue;
                }
                let qx = (sx as isize + dx).clamp(0, w as isize - 1) as u32;
                let qy = (sy as isize + dy).clamp(0, h as isize - 1) as u32;
                let pixel = *image.get_pixel(qx, qy);
                image.put_pixel(px as u32, py as u32, pixel);
                mask[idx] = false;
                confidence[idx] = conf;
                remaining -= 1;
                changed += 1;
                filled += 1;
            }
        }
        if changed == 0 {
            break;
        }
    }
    Ok(filled)
}

fn patch_confidence(conf: &[f32], w: usize, h: usize, x: usize, y: usize, r: usize) -> f32 {
    let mut sum = 0.0;
    let mut count = 0;
    for dy in -(r as isize)..=(r as isize) {
        for dx in -(r as isize)..=(r as isize) {
            let px = x as isize + dx;
            let py = y as isize + dy;
            if px < 0 || py < 0 || px >= w as isize || py >= h as isize {
                continue;
            }
            sum += conf[py as usize * w + px as usize];
            count += 1;
        }
    }
    if count == 0 {
        0.0
    } else {
        sum / count as f32
    }
}

fn gradient_magnitude(image: &RgbImage, mask: &[bool], w: usize, h: usize, x: usize, y: usize) -> f32 {
    let lum = |px: usize, py: usize| -> f32 {
        let p = image.get_pixel(px as u32, py as u32);
        0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32
    };
    let mut gx = 0.0;
    let mut gy = 0.0;
    if x > 0 && x + 1 < w {
        let l = if mask[y * w + x - 1] { lum(x, y) } else { lum(x - 1, y) };
        let r = if mask[y * w + x + 1] { lum(x, y) } else { lum(x + 1, y) };
        gx = (r - l) / 255.0;
    }
    if y > 0 && y + 1 < h {
        let t = if mask[(y - 1) * w + x] { lum(x, y) } else { lum(x, y - 1) };
        let b = if mask[(y + 1) * w + x] { lum(x, y) } else { lum(x, y + 1) };
        gy = (b - t) / 255.0;
    }
    (gx * gx + gy * gy).sqrt()
}

#[allow(clippy::too_many_arguments)]
fn find_best_source_patch(
    image: &RgbImage,
    mask: &[bool],
    w: usize,
    h: usize,
    tx: usize,
    ty: usize,
    r: usize,
    search_radius: usize,
) -> Option<(usize, usize)> {
    let mut best: Option<(usize, usize, f32)> = None;
    let x0 = tx.saturating_sub(search_radius).max(r);
    let y0 = ty.saturating_sub(search_radius).max(r);
    let x1 = (tx + search_radius).min(w.saturating_sub(r + 1));
    let y1 = (ty + search_radius).min(h.saturating_sub(r + 1));
    for sy in y0..=y1 {
        for sx in x0..=x1 {
            if (sx as isize - tx as isize).abs() <= r as isize
                && (sy as isize - ty as isize).abs() <= r as isize
            {
                continue;
            }
            let mut valid = true;
            'valid: for dy in -(r as isize)..=(r as isize) {
                for dx in -(r as isize)..=(r as isize) {
                    let px = sx as isize + dx;
                    let py = sy as isize + dy;
                    if px < 0 || py < 0 || px >= w as isize || py >= h as isize {
                        valid = false;
                        break 'valid;
                    }
                    if mask[py as usize * w + px as usize] {
                        valid = false;
                        break 'valid;
                    }
                }
            }
            if !valid {
                continue;
            }
            let mut ssd = 0.0f32;
            let mut count = 0usize;
            for dy in -(r as isize)..=(r as isize) {
                for dx in -(r as isize)..=(r as isize) {
                    let px = tx as isize + dx;
                    let py = ty as isize + dy;
                    if px < 0 || py < 0 || px >= w as isize || py >= h as isize {
                        continue;
                    }
                    let pidx = py as usize * w + px as usize;
                    if mask[pidx] {
                        continue;
                    }
                    let qx = (sx as isize + dx) as u32;
                    let qy = (sy as isize + dy) as u32;
                    let a = image.get_pixel(px as u32, py as u32);
                    let b = image.get_pixel(qx, qy);
                    let dr = a[0] as f32 - b[0] as f32;
                    let dg = a[1] as f32 - b[1] as f32;
                    let db = a[2] as f32 - b[2] as f32;
                    ssd += dr * dr + dg * dg + db * db;
                    count += 1;
                }
            }
            if count == 0 {
                continue;
            }
            let score = ssd / count as f32;
            if best.map(|(_, _, s)| score < s).unwrap_or(true) {
                best = Some((sx, sy, score));
            }
        }
    }
    best.map(|(x, y, _)| (x, y))
}

/// Build a rectangular mask for a pixel-space bounding box, expanded by `pad`.
pub fn rect_mask(w: usize, h: usize, x0: usize, y0: usize, x1: usize, y1: usize, pad: usize) -> Vec<bool> {
    let mut mask = vec![false; w * h];
    let x0 = x0.saturating_sub(pad);
    let y0 = y0.saturating_sub(pad);
    let x1 = (x1 + pad).min(w);
    let y1 = (y1 + pad).min(h);
    for y in y0..y1 {
        for x in x0..x1 {
            mask[y * w + x] = true;
        }
    }
    mask
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inpaints_small_rectangle_from_surrounding_texture() {
        let mut img = RgbImage::from_fn(64, 64, |x, y| {
            let v = ((x * 7 + y * 13) % 37) as u8 + 100;
            image::Rgb([v, v.saturating_sub(10), v.saturating_add(5)])
        });
        let original = img.clone();
        let mut mask = rect_mask(64, 64, 24, 24, 40, 40, 0);
        let filled = inpaint_rgb(&mut img, &mut mask, 3, 16).unwrap();
        assert!(filled > 0);
        // Pixels far from the mask must be untouched.
        for y in 0..10 {
            for x in 0..10 {
                assert_eq!(img.get_pixel(x, y), original.get_pixel(x, y));
            }
        }
        // Filled pixels should be plausible paper texture, not black/white.
        let p = img.get_pixel(32, 32);
        assert!(p[0] > 50 && p[0] < 250);
    }
}
