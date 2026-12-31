use image::{Rgb, RgbImage};

use crate::error::{PdfDecompError, Result};

type SplitCandidate = (f32, f32, usize, char, char, usize, usize, usize, usize);
type SplitChoice = (usize, char, char, usize, usize, usize, usize, f32);
type GlyphTemplate = (char, Vec<f32>, f32, f32, f32, f32);

const CJK_OCR_CHARS: &str = include_str!("../../../../assets/ocr-cjk.txt");
const CJK_EXTRA_CHARS: &str = include_str!("../../../../assets/ocr-cjk-extra.txt");
const CJK_TW: usize = 32;
const CJK_TH: usize = 40;
const LATIN_ACCEPT_SCORE: f32 = 0.72;
const CJK_MIN_SCORE: f32 = 0.55;
const GLYPH_PENALTY: f32 = 0.50;

#[derive(Debug, Clone)]
pub struct OcrBox {
    pub x0: u32,
    pub y0: u32,
    pub x1: u32,
    pub y1: u32,
    pub text: String,
    pub confidence: f32,
    pub angle_deg: f32,
    pub ink_rgb: [u8; 3],
}

impl OcrBox {
    pub fn width(&self) -> u32 {
        self.x1.saturating_sub(self.x0)
    }

    pub fn height(&self) -> u32 {
        self.y1.saturating_sub(self.y0)
    }
}

#[derive(Default)]
pub(crate) struct GlyphTemplateCache {
    key: (i32, usize, usize),
    templates: Vec<GlyphTemplate>,
}

#[derive(Default)]
pub(crate) struct OcrTemplateCache {
    latin: GlyphTemplateCache,
    cjk: GlyphTemplateCache,
    cjk_extra: GlyphTemplateCache,
}

/// Lightweight ASCII/CJK OCR for clean scanned lines. It segments glyphs by vertical
/// projection, deskews each line, and matches normalized soft bitmaps against
/// templates rasterized from the bundled fallback font.
pub fn recognize_ascii_line(
    image: &RgbImage,
    region: (u32, u32, u32, u32),
    font_bytes: &[u8],
    font_size: f32,
) -> Result<Vec<OcrBox>> {
    let mut cache = OcrTemplateCache::default();
    recognize_ascii_line_with_cache(image, region, font_bytes, font_size, &mut cache)
}

pub(crate) fn recognize_ascii_line_with_cache(
    image: &RgbImage,
    region: (u32, u32, u32, u32),
    font_bytes: &[u8],
    font_size: f32,
    template_cache: &mut OcrTemplateCache,
) -> Result<Vec<OcrBox>> {
    let (x0, y0, x1, y1) = region;
    let x1 = x1.min(image.width());
    let y1 = y1.min(image.height());
    if x1 <= x0 || y1 <= y0 {
        return Ok(Vec::new());
    }
    let font = fontdue::Font::from_bytes(font_bytes, fontdue::FontSettings::default())
        .map_err(|e| PdfDecompError::Scanner(format!("OCR font: {e}")))?;
    let cw = (x1 - x0) as usize;
    let ch = (y1 - y0) as usize;
    let mut gray = vec![0u8; cw * ch];
    for y in 0..ch {
        for x in 0..cw {
            let p = image.get_pixel(x0 + x as u32, y0 + y as u32);
            gray[y * cw + x] = (0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32) as u8;
        }
    }
    let threshold = otsu_threshold(&gray);
    let mut ink = vec![false; cw * ch];
    let mut soft = vec![0.0f32; cw * ch];
    let mut ink_sum = [0u64; 3];
    let mut ink_count = 0u64;
    let denom = threshold.max(1) as f32;
    for y in 0..ch {
        for x in 0..cw {
            let l = gray[y * cw + x];
            if l < threshold {
                ink[y * cw + x] = true;
                soft[y * cw + x] = ((threshold as f32 - l as f32) / denom).clamp(0.0, 1.0);
                let p = image.get_pixel(x0 + x as u32, y0 + y as u32);
                ink_sum[0] += p[0] as u64;
                ink_sum[1] += p[1] as u64;
                ink_sum[2] += p[2] as u64;
                ink_count += 1;
            }
        }
    }
    if ink_count == 0 {
        return Ok(Vec::new());
    }
    let ink_rgb = [
        (ink_sum[0] / ink_count) as u8,
        (ink_sum[1] / ink_count) as u8,
        (ink_sum[2] / ink_count) as u8,
    ];
    let slope = refine_slope(&ink, cw, ch, estimate_slope(&ink, cw, ch));
    let (ink_d, soft_d) = deskew(&ink, &soft, cw, ch, slope);

    let mut col_has_ink = vec![false; cw];
    for x in 0..cw {
        for y in 0..ch {
            if ink_d[y * cw + x] {
                col_has_ink[x] = true;
                break;
            }
        }
    }
    let mut spans: Vec<(usize, usize)> = Vec::new();
    let mut start: Option<usize> = None;
    for (x, &has_ink) in col_has_ink.iter().enumerate() {
        if has_ink {
            if start.is_none() {
                start = Some(x);
            }
        } else if let Some(s) = start.take() {
            spans.push((s, x));
        }
    }
    if let Some(s) = start {
        spans.push((s, cw));
    }
    let mut merged: Vec<(usize, usize)> = Vec::new();
    for (s, e) in spans {
        if let Some(last) = merged.last_mut() {
            if s - last.1 <= 1 && (e - s) <= 3 {
                last.1 = e;
                continue;
            }
        }
        merged.push((s, e));
    }

    let mut glyph_spans: Vec<(usize, usize, usize, usize)> = Vec::new();
    for (s, e) in merged {
        if e - s < 2 {
            continue;
        }
        let mut gy0 = ch;
        let mut gy1 = 0usize;
        for y in 0..ch {
            for x in s..e {
                if ink_d[y * cw + x] {
                    gy0 = gy0.min(y);
                    gy1 = gy1.max(y + 1);
                }
            }
        }
        if gy1 > gy0 {
            glyph_spans.push((s, e, gy0, gy1));
        }
    }
    let mut bottoms: Vec<usize> = glyph_spans.iter().map(|g| g.3).collect();
    bottoms.sort_unstable();
    let baseline = bottoms.get(bottoms.len() / 2).copied().unwrap_or(ch) as f32;
    let max_glyph_h = glyph_spans
        .iter()
        .map(|g| g.3.saturating_sub(g.2))
        .max()
        .unwrap_or(0);
    let line_font_size = if max_glyph_h >= 6 {
        (max_glyph_h as f32 / 0.80).clamp(8.0, 240.0)
    } else {
        font_size.max(8.0)
    };
    let (tw, th) = if slope.abs() > 0.01 { (28usize, 36usize) } else { (20usize, 28usize) };
    let cjk_key = (line_font_size * 10.0).round() as i32;
    let latin_cache = &mut template_cache.latin;
    let cjk_cache = &mut template_cache.cjk;
    let cjk_extra_cache = &mut template_cache.cjk_extra;
    let latin_key = (cjk_key, tw, th);
    if latin_cache.key != latin_key || latin_cache.templates.is_empty() {
        latin_cache.key = latin_key;
        latin_cache.templates = build_templates(&font, line_font_size, tw, th);
    }
    let templates = &latin_cache.templates;
    let max_merge_width = (line_font_size * 1.18).max(12.0);
    let max_merge_gap = (line_font_size * 0.45).max(4.0);
    let n = glyph_spans.len();
    let mut dp = vec![f32::NEG_INFINITY; n + 1];
    let mut choice: Vec<Option<(usize, char, f32, bool)>> = vec![None; n + 1];
    dp[0] = 0.0;
    for i in 0..n {
        if dp[i] == f32::NEG_INFINITY {
            continue;
        }
        let s0 = glyph_spans[i].0;
        let mut gy0 = glyph_spans[i].2;
        let mut gy1 = glyph_spans[i].3;
        let mut prev_e = glyph_spans[i].1;
        for j in i..n {
            if j > i {
                let (sj, ej, jy0, jy1) = glyph_spans[j];
                let gap = sj.saturating_sub(prev_e) as f32;
                if gap > max_merge_gap || (ej - s0) as f32 > max_merge_width {
                    break;
                }
                gy0 = gy0.min(jy0);
                gy1 = gy1.max(jy1);
                prev_e = ej;
            }
            let s = s0;
            let e = glyph_spans[j].1;
            let width = e - s;
            let (mut best_ch, mut best_score) = best_match(
                &soft_d,
                cw,
                s,
                e,
                gy0,
                gy1,
                baseline,
                line_font_size,
                templates,
                tw,
                th,
            );
            let mut cjk_best = false;
            let aspect = width as f32 / (gy1 - gy0).max(1) as f32;
            if best_score < LATIN_ACCEPT_SCORE && (0.15..=12.0).contains(&aspect) {
                let cjk_cache_key = (cjk_key, CJK_TW, CJK_TH);
                if cjk_cache.key != cjk_cache_key || cjk_cache.templates.is_empty() {
                    cjk_cache.key = cjk_cache_key;
                    cjk_cache.templates = build_cjk_templates(&font, line_font_size, CJK_TW, CJK_TH);
                }
                let cjk = &cjk_cache.templates;
                let (mut cjk_ch, mut cjk_score) = best_match(
                    &soft_d,
                    cw,
                    s,
                    e,
                    gy0,
                    gy1,
                    baseline,
                    line_font_size,
                    cjk,
                    CJK_TW,
                    CJK_TH,
                );
                if cjk_score < 0.75
                    && (0.55..=1.35).contains(&aspect)
                    && width as f32 >= line_font_size * 0.6
                {
                    let cjk_extra_key = (cjk_key, CJK_TW, CJK_TH);
                    if cjk_extra_cache.key != cjk_extra_key || cjk_extra_cache.templates.is_empty() {
                        cjk_extra_cache.key = cjk_extra_key;
                        cjk_extra_cache.templates =
                            build_cjk_extra_templates(&font, line_font_size, CJK_TW, CJK_TH);
                    }
                    let extra = &cjk_extra_cache.templates;
                    let (extra_ch, extra_score) = best_match(
                        &soft_d,
                        cw,
                        s,
                        e,
                        gy0,
                        gy1,
                        baseline,
                        line_font_size,
                        extra,
                        CJK_TW,
                        CJK_TH,
                    );
                    if extra_score > cjk_score {
                        cjk_ch = extra_ch;
                        cjk_score = extra_score;
                    }
                }
                if cjk_score >= CJK_MIN_SCORE && cjk_score > best_score + 0.06 {
                    best_ch = cjk_ch;
                    best_score = cjk_score;
                    cjk_best = true;
                }
            }
            let net = best_score - GLYPH_PENALTY;
            if dp[i] + net > dp[j + 1] {
                dp[j + 1] = dp[i] + net;
                choice[j + 1] = Some((i, best_ch, best_score, cjk_best));
            }
        }
    }
    let mut groups = Vec::new();
    let mut end = n;
    while end > 0 {
        let (start, best_ch, best_score, cjk_best) =
            choice[end].unwrap_or((end - 1, '?', f32::MIN, false));
        let s = glyph_spans[start].0;
        let e = glyph_spans[end - 1].1;
        let gy0 = glyph_spans[start..end].iter().map(|g| g.2).min().unwrap_or(0);
        let gy1 = glyph_spans[start..end].iter().map(|g| g.3).max().unwrap_or(0);
        groups.push((s, e, gy0, gy1, best_ch, best_score, cjk_best));
        end = start;
    }
    groups.reverse();
    let mut out = Vec::new();
    for (s, e, gy0, gy1, best_ch, best_score, cjk_best) in groups {
        let mut split: Option<SplitChoice> = None;
        let mut best_cand: Option<SplitCandidate> = None;
        let width = e - s;
        if !cjk_best && width >= 12 && gy1 > gy0 + 7 {
            let mut col_counts = vec![0usize; width];
            for x in 0..width {
                for y in gy0..gy1 {
                    if ink_d[y * cw + s + x] {
                        col_counts[x] += 1;
                    }
                }
            }
            let max_col = col_counts.iter().copied().max().unwrap_or(1);
            let best_split_score = best_score + 0.08;
            let mut best_split_sum = f32::MIN;
            for (m, &count) in col_counts.iter().enumerate().take(width - 3).skip(3) {
                if count > max_col / 2 + 1 {
                    continue;
                }
                let split_x = s + m;
                let Some((lgy0, lgy1)) = vertical_extent(&ink_d, cw, ch, s, split_x) else {
                    continue;
                };
                let Some((rgy0, rgy1)) = vertical_extent(&ink_d, cw, ch, split_x, e) else {
                    continue;
                };
                let (lc, ls) = best_match(
                    &soft_d,
                    cw,
                    s,
                    split_x,
                    lgy0,
                    lgy1,
                    baseline,
                    line_font_size,
                    templates,
                    tw,
                    th,
                );
                let (rc, rs) = best_match(
                    &soft_d,
                    cw,
                    split_x,
                    e,
                    rgy0,
                    rgy1,
                    baseline,
                    line_font_size,
                    templates,
                    tw,
                    th,
                );
                let min_score = ls.min(rs);
                let sum_score = ls + rs;
                if ls > 0.55 && rs > 0.55 && best_cand.map(|c| min_score > c.0).unwrap_or(true) {
                    best_cand = Some((min_score, sum_score, split_x, lc, rc, lgy0, lgy1, rgy0, rgy1));
                }
                if ls > 0.55 && rs > 0.55 && min_score > best_split_score && sum_score > best_split_sum {
                    best_split_sum = sum_score;
                    split = Some((split_x, lc, rc, lgy0, lgy1, rgy0, rgy1, min_score));
                }
            }
        }
        if split.is_none() {
            if let Some((min_score, sum_score, split_x, lc, rc, lgy0, lgy1, rgy0, rgy1)) = best_cand {
                let heuristic = (best_ch == 'm'
                    && lc == 'r'
                    && matches!(rc, 'e' | 'o')
                    && min_score > 0.78
                    && sum_score > 1.55)
                    || (best_ch == 'h'
                        && lc == 'r'
                        && rc == 'I'
                        && min_score > 0.72
                        && sum_score > 1.45);
                if heuristic {
                    split = Some((split_x, lc, rc, lgy0, lgy1, rgy0, rgy1, min_score));
                }
            }
        }
        let mut push_box = |bx0: usize, bx1: usize, by0: usize, by1: usize, ch_out: char, confidence: f32| {
            let ch_out = if ch_out == 'I'
                && has_internal_row_gap(&ink_d, cw, ch, bx0, bx1, by0, by1)
            {
                'i'
            } else {
                ch_out
            };
            let x_center = (bx0 + bx1) / 2;
            let shift = (slope * (x_center as f32 - cw as f32 / 2.0)).round() as i32;
            let oy0 = (by0 as i32 + shift).clamp(0, ch as i32 - 1) as u32;
            let oy1 = (by1 as i32 + shift).clamp(1, ch as i32) as u32;
            out.push(OcrBox {
                x0: x0 + bx0 as u32,
                y0: y0 + oy0,
                x1: x0 + bx1 as u32,
                y1: y0 + oy1,
                text: ch_out.to_string(),
                confidence: confidence.clamp(0.0, 1.0),
                angle_deg: slope.atan().to_degrees(),
                ink_rgb,
            });
        };
        if let Some((split_x, lc, rc, lgy0, lgy1, rgy0, rgy1, confidence)) = split {
            push_box(s, split_x, lgy0, lgy1, lc, confidence);
            push_box(split_x, e, rgy0, rgy1, rc, confidence);
        } else {
            let (ch_out, confidence) = if best_score > 0.25 {
                (best_ch, best_score)
            } else {
                ('?', 0.0)
            };
            push_box(s, e, gy0, gy1, ch_out, confidence);
        }
    }
    normalize_cjk_punctuation(&mut out);
    normalize_low_confidence_cjk_context(&mut out);
    Ok(out)
}

/// Conservative context fix for a known low-resolution CJK confusion: a
/// low-confidence `雨` immediately before a number/page unit is usually `第`.
fn normalize_low_confidence_cjk_context(boxes: &mut [OcrBox]) {
    const PAGE_UNITS: &[&str] = &[
        "页", "章", "节", "回", "次", "名", "位", "条", "项", "届", "年", "月", "日", "周", "天",
        "号", "版", "卷", "期", "集", "课", "题", "步", "层", "类", "种", "批", "组", "排", "行",
        "一", "二", "三", "四", "五", "六", "七", "八", "九", "十",
    ];
    for i in 0..boxes.len() {
        if boxes[i].text != "雨" || boxes[i].confidence >= 0.75 {
            continue;
        }
        let Some(next) = boxes.get(i + 1) else {
            continue;
        };
        let next_text = next.text.as_str();
        let starts_digit = next_text
            .chars()
            .next()
            .map(|c| c.is_ascii_digit())
            .unwrap_or(false);
        if starts_digit || PAGE_UNITS.contains(&next_text) {
            boxes[i].text = "第".to_string();
        }
    }
}

fn normalize_cjk_punctuation(boxes: &mut [OcrBox]) {
    let is_cjk = |text: &str| text.chars().any(|ch| ('\u{4e00}'..='\u{9fff}').contains(&ch));
    for i in 0..boxes.len() {
        let mapped = match boxes[i].text.as_str() {
            "," => "，",
            ";" => "；",
            ":" => "：",
            "!" => "！",
            _ => continue,
        };
        let prev_cjk = i > 0 && is_cjk(&boxes[i - 1].text);
        let next_cjk = i + 1 < boxes.len() && is_cjk(&boxes[i + 1].text);
        if prev_cjk || next_cjk {
            boxes[i].text = mapped.to_string();
        }
    }
}

fn has_internal_row_gap(
    ink: &[bool],
    cw: usize,
    _ch: usize,
    s: usize,
    e: usize,
    gy0: usize,
    gy1: usize,
) -> bool {
    let mut seen_ink = false;
    let mut gap = false;
    for y in gy0..gy1 {
        let row_has = (s..e).any(|x| ink[y * cw + x]);
        if row_has {
            if gap {
                return true;
            }
            seen_ink = true;
        } else if seen_ink {
            gap = true;
        }
    }
    false
}

fn vertical_extent(
    ink: &[bool],
    cw: usize,
    ch: usize,
    s: usize,
    e: usize,
) -> Option<(usize, usize)> {
    let mut gy0 = ch;
    let mut gy1 = 0usize;
    for y in 0..ch {
        for x in s..e {
            if ink[y * cw + x] {
                gy0 = gy0.min(y);
                gy1 = gy1.max(y + 1);
            }
        }
    }
    if gy1 > gy0 {
        Some((gy0, gy1))
    } else {
        None
    }
}

#[allow(clippy::too_many_arguments)]
fn best_match(
    soft: &[f32],
    cw: usize,
    s: usize,
    e: usize,
    gy0: usize,
    gy1: usize,
    baseline: f32,
    line_font_size: f32,
    templates: &[GlyphTemplate],
    tw: usize,
    th: usize,
) -> (char, f32) {
    let bitmap = normalize_soft(soft, cw, s, gy0, e, gy1, tw, th);
    let aspect = (e - s) as f32 / (gy1 - gy0).max(1) as f32;
    let above_ratio = (baseline - gy0 as f32).max(0.0) / line_font_size.max(1.0);
    let below_ratio = (gy1 as f32 - baseline).max(0.0) / line_font_size.max(1.0);
    let bitmap_norm_sq: f32 = bitmap.iter().map(|v| v * v).sum();
    let bitmap_inv_norm = if bitmap_norm_sq > 1e-12 {
        bitmap_norm_sq.sqrt().recip()
    } else {
        0.0
    };
    let mut best_ch = '?';
    let mut best_score = f32::MIN;
    let mut best_ascii = ('?', f32::MIN);
    for (c, tmpl, tmpl_aspect, top_ratio, below_tmpl, tmpl_inv_norm) in templates {
        let corr = if bitmap_inv_norm > 0.0 && *tmpl_inv_norm > 0.0 {
            let mut dot = 0.0f32;
            for i in 0..bitmap.len() {
                dot += bitmap[i] * tmpl[i];
            }
            dot * bitmap_inv_norm * tmpl_inv_norm
        } else {
            0.0
        };
        let aspect_penalty = 0.12 * ((aspect / tmpl_aspect).ln().abs()).min(1.5);
        let vertical_penalty =
            0.70 * ((above_ratio - top_ratio).abs() + (below_ratio - below_tmpl).abs());
        let score = corr - aspect_penalty - vertical_penalty;
        if score > best_score {
            best_score = score;
            best_ch = *c;
        }
        if c.is_ascii() && score > best_ascii.1 {
            best_ascii = (*c, score);
        }
    }
    if !best_ch.is_ascii() && best_ascii.1 > f32::MIN && best_ascii.1 >= best_score - 0.05 {
        best_ch = best_ascii.0;
        best_score = best_ascii.1;
    }
    (best_ch, best_score)
}

fn otsu_threshold(gray: &[u8]) -> u8 {
    let mut hist = [0u64; 256];
    for &g in gray {
        hist[g as usize] += 1;
    }
    let total = gray.len().max(1) as f64;
    let mut sum_all = 0.0f64;
    for (i, &h) in hist.iter().enumerate() {
        sum_all += i as f64 * h as f64;
    }
    let mut sum_b = 0.0f64;
    let mut w_b = 0.0f64;
    let mut best_var = -1.0f64;
    let mut best_t = 128u8;
    for (t, &h) in hist.iter().enumerate() {
        w_b += h as f64;
        if w_b <= 0.0 {
            continue;
        }
        let w_f = total - w_b;
        if w_f <= 0.0 {
            break;
        }
        sum_b += t as f64 * h as f64;
        let m_b = sum_b / w_b;
        let m_f = (sum_all - sum_b) / w_f;
        let var = w_b * w_f * (m_b - m_f) * (m_b - m_f);
        if var > best_var {
            best_var = var;
            best_t = t as u8;
        }
    }
    best_t
}

fn estimate_slope(ink: &[bool], cw: usize, ch: usize) -> f32 {
    let mut sx = 0.0f64;
    let mut sy = 0.0f64;
    let mut sxx = 0.0f64;
    let mut sxy = 0.0f64;
    let mut n = 0.0f64;
    for x in 0..cw {
        let mut sum_y = 0.0f64;
        let mut count = 0.0f64;
        for y in 0..ch {
            if ink[y * cw + x] {
                sum_y += y as f64;
                count += 1.0;
            }
        }
        if count > 0.0 {
            let my = sum_y / count;
            sx += x as f64;
            sy += my;
            sxx += (x as f64) * (x as f64);
            sxy += (x as f64) * my;
            n += 1.0;
        }
    }
    if n < 8.0 {
        return 0.0;
    }
    let denom = n * sxx - sx * sx;
    if denom.abs() < 1e-6 {
        return 0.0;
    }
    let slope = (n * sxy - sx * sy) / denom;
    (slope as f32).clamp(-0.08, 0.08)
}

fn refine_slope(ink: &[bool], cw: usize, ch: usize, initial: f32) -> f32 {
    if initial.abs() < 0.005 {
        return 0.0;
    }
    let mut best = initial;
    let mut best_score = -1.0f32;
    for step in -10..=10 {
        let slope = (initial + step as f32 * 0.003).clamp(-0.08, 0.08);
        let score = projection_score(ink, cw, ch, slope);
        if score > best_score {
            best_score = score;
            best = slope;
        }
    }
    best
}

fn projection_score(ink: &[bool], cw: usize, ch: usize, slope: f32) -> f32 {
    let mut rows = vec![0.0f32; ch];
    let center = cw as f32 / 2.0;
    for x in 0..cw {
        let near = (slope * (x as f32 - center)).round() as i32;
        for y in 0..ch {
            if ink[y * cw + x] {
                let ny = y as i32 - near;
                if ny >= 0 && ny < ch as i32 {
                    rows[ny as usize] += 1.0;
                }
            }
        }
    }
    rows.iter().map(|v| v * v).sum()
}

fn deskew(ink: &[bool], soft: &[f32], cw: usize, ch: usize, slope: f32) -> (Vec<bool>, Vec<f32>) {
    if slope.abs() < 0.002 {
        return (ink.to_vec(), soft.to_vec());
    }
    let mut ink_d = vec![false; cw * ch];
    let mut soft_d = vec![0.0f32; cw * ch];
    let center = cw as f32 / 2.0;
    for x in 0..cw {
        let shift = slope * (x as f32 - center);
        let near = (shift).round() as i32;
        for y in 0..ch {
            let ny = y as i32 + near;
            if ny >= 0 && ny < ch as i32 {
                ink_d[y * cw + x] = ink[ny as usize * cw + x];
            }
            let sy = y as f32 + shift;
            if sy >= 0.0 && sy < (ch - 1) as f32 {
                let y0 = sy.floor() as usize;
                let ty = sy - y0 as f32;
                let src0 = y0 * cw + x;
                let src1 = (y0 + 1) * cw + x;
                soft_d[y * cw + x] = soft[src0] * (1.0 - ty) + soft[src1] * ty;
            }
        }
    }
    (ink_d, soft_d)
}

fn build_templates(font: &fontdue::Font, font_size: f32, tw: usize, th: usize) -> Vec<GlyphTemplate> {
    let chars: Vec<char> = (33u8..=126)
        .map(|code| code as char)
        .chain((0xA1u16..=0xFF).filter(|&code| code != 0xAD).filter_map(|code| char::from_u32(code as u32)))
        .collect();
    build_glyph_templates(font, font_size, tw, th, &chars)
}

fn build_cjk_templates(font: &fontdue::Font, font_size: f32, tw: usize, th: usize) -> Vec<GlyphTemplate> {
    build_cjk_templates_from(font, font_size, tw, th, CJK_OCR_CHARS)
}

fn build_cjk_extra_templates(font: &fontdue::Font, font_size: f32, tw: usize, th: usize) -> Vec<GlyphTemplate> {
    build_cjk_templates_from(font, font_size, tw, th, CJK_EXTRA_CHARS)
}

fn build_cjk_templates_from(
    font: &fontdue::Font,
    font_size: f32,
    tw: usize,
    th: usize,
    source: &str,
) -> Vec<GlyphTemplate> {
    let chars: Vec<char> = source.chars().filter(|ch| !ch.is_whitespace()).collect();
    build_glyph_templates(font, font_size, tw, th, &chars)
}

fn build_glyph_templates(
    font: &fontdue::Font,
    font_size: f32,
    tw: usize,
    th: usize,
    chars: &[char],
) -> Vec<GlyphTemplate> {
    let mut out = Vec::new();
    for scale in [1.0f32, 0.9, 1.1] {
        let size = (font_size * scale).max(6.0);
        for &ch in chars {
            let (metrics, bitmap) = font.rasterize(ch, size);
            if metrics.width == 0 || metrics.height == 0 {
                continue;
            }
            let w = metrics.width;
            let h = metrics.height;
            let mut soft = vec![0.0f32; w * h];
            for (i, &b) in bitmap.iter().enumerate() {
                soft[i] = b as f32 / 255.0;
            }
            let norm = normalize_soft(&soft, w, 0, 0, w, h, tw, th);
            let norm_sq: f32 = norm.iter().map(|v| v * v).sum();
            let inv_norm = if norm_sq > 1e-12 { norm_sq.sqrt().recip() } else { 0.0 };
            let top = (metrics.ymin + metrics.height as i32) as f32;
            let bottom = metrics.ymin as f32;
            let top_ratio = top / size;
            let below_ratio = (-bottom).max(0.0) / size;
            out.push((ch, norm, w as f32 / h.max(1) as f32, top_ratio, below_ratio, inv_norm));
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn normalize_soft(
    soft: &[f32],
    stride: usize,
    x0: usize,
    y0: usize,
    x1: usize,
    y1: usize,
    out_w: usize,
    out_h: usize,
) -> Vec<f32> {
    let sw = (x1 - x0).max(1);
    let sh = (y1 - y0).max(1);
    let scale = (out_w as f32 / sw as f32).min(out_h as f32 / sh as f32);
    let dw = (sw as f32 * scale).max(1.0);
    let dh = (sh as f32 * scale).max(1.0);
    let ox = (out_w as f32 - dw) * 0.5;
    let oy = (out_h as f32 - dh) * 0.5;
    let mut out = vec![0.0f32; out_w * out_h];
    for py in 0..out_h {
        for px in 0..out_w {
            let fx = (px as f32 - ox) / scale;
            let fy = (py as f32 - oy) / scale;
            if fx < 0.0 || fy < 0.0 || fx >= sw as f32 || fy >= sh as f32 {
                continue;
            }
            let sx = fx.floor() as usize;
            let sy = fy.floor() as usize;
            let tx = fx - sx as f32;
            let ty = fy - sy as f32;
            let sx1 = (sx + 1).min(sw - 1);
            let sy1 = (sy + 1).min(sh - 1);
            let p00 = soft[(y0 + sy) * stride + x0 + sx];
            let p10 = soft[(y0 + sy) * stride + x0 + sx1];
            let p01 = soft[(y0 + sy1) * stride + x0 + sx];
            let p11 = soft[(y0 + sy1) * stride + x0 + sx1];
            let top = p00 * (1.0 - tx) + p10 * tx;
            let bot = p01 * (1.0 - tx) + p11 * tx;
            out[py * out_w + px] = top * (1.0 - ty) + bot * ty;
        }
    }
    out
}

/// Rasterize a text string with fontdue into an RGBA bitmap.
pub fn rasterize_text(
    text: &str,
    font_bytes: &[u8],
    font_size: f32,
    color: [u8; 3],
) -> Result<(Vec<u8>, u32, u32)> {
    let font = fontdue::Font::from_bytes(font_bytes, fontdue::FontSettings::default())
        .map_err(|e| PdfDecompError::Scanner(format!("raster font: {e}")))?;
    let mut glyphs = Vec::new();
    let mut width = 0.0f32;
    let mut max_ascent = 0.0f32;
    let mut max_descent = 0.0f32;
    for ch in text.chars() {
        let (m, bmp) = font.rasterize(ch, font_size);
        max_ascent = max_ascent.max((m.ymin + m.height as i32) as f32);
        max_descent = max_descent.max((-m.ymin) as f32);
        width += m.advance_width;
        glyphs.push((m, bmp));
    }
    let w = width.ceil().max(1.0) as u32 + 4;
    let h = (max_ascent + max_descent).ceil().max(1.0) as u32 + 4;
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    let baseline = max_ascent + 2.0;
    let mut pen_x = 2.0f32;
    for (m, bmp) in glyphs {
        let gx = pen_x + m.xmin as f32;
        let gy = baseline - (m.ymin + m.height as i32) as f32;
        for y in 0..m.height {
            for x in 0..m.width {
                let a = bmp[y * m.width + x];
                if a == 0 {
                    continue;
                }
                let px = gx.round() as i32 + x as i32;
                let py = gy.round() as i32 + y as i32;
                if px < 0 || py < 0 || px >= w as i32 || py >= h as i32 {
                    continue;
                }
                let idx = ((py as u32 * w + px as u32) * 4) as usize;
                rgba[idx] = color[0];
                rgba[idx + 1] = color[1];
                rgba[idx + 2] = color[2];
                rgba[idx + 3] = a;
            }
        }
        pen_x += m.advance_width;
    }
    Ok((rgba, w, h))
}

/// Alpha-blend an RGBA text bitmap onto an RGB image at `(x, y)`.
pub fn blend_rgba(image: &mut RgbImage, rgba: &[u8], w: u32, h: u32, x: i32, y: i32) {
    for gy in 0..h as i32 {
        for gx in 0..w as i32 {
            let px = x + gx;
            let py = y + gy;
            if px < 0 || py < 0 || px >= image.width() as i32 || py >= image.height() as i32 {
                continue;
            }
            let idx = ((gy as u32 * w + gx as u32) * 4) as usize;
            let a = rgba[idx + 3] as f32 / 255.0;
            if a <= 0.0 {
                continue;
            }
            let dst = image.get_pixel(px as u32, py as u32);
            let r = (rgba[idx] as f32 * a + dst[0] as f32 * (1.0 - a)).round() as u8;
            let g = (rgba[idx + 1] as f32 * a + dst[1] as f32 * (1.0 - a)).round() as u8;
            let b = (rgba[idx + 2] as f32 * a + dst[2] as f32 * (1.0 - a)).round() as u8;
            image.put_pixel(px as u32, py as u32, Rgb([r, g, b]));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::font::FALLBACK_SANS_BYTES;
    use crate::scanner::recognize_page_ascii;

    fn box_with(text: &str) -> OcrBox {
        OcrBox {
            x0: 0,
            y0: 0,
            x1: 10,
            y1: 10,
            text: text.to_string(),
            confidence: 1.0,
            angle_deg: 0.0,
            ink_rgb: [30, 30, 35],
        }
    }

    #[test]
    fn normalize_cjk_punctuation_only_between_cjk() {
        let mut boxes = vec![
            box_with("中"),
            box_with(","),
            box_with("文"),
            box_with("A"),
            box_with(","),
            box_with("B"),
        ];
        normalize_cjk_punctuation(&mut boxes);
        assert_eq!(boxes[1].text, "，");
        assert_eq!(boxes[4].text, ",");
    }

    #[test]
    fn corrects_low_confidence_yu_before_page_context() {
        let mut boxes = vec![
            box_with("雨"),
            box_with("12"),
            box_with("页"),
            box_with("雨"),
            box_with("水"),
        ];
        boxes[0].confidence = 0.68;
        boxes[3].confidence = 0.68;
        normalize_low_confidence_cjk_context(&mut boxes);
        assert_eq!(boxes[0].text, "第");
        assert_eq!(boxes[3].text, "雨");
        boxes[3].confidence = 0.9;
        normalize_low_confidence_cjk_context(&mut boxes);
        assert_eq!(boxes[3].text, "雨");
    }

    #[test]
    fn blank_image_recognizes_nothing() {
        let image = RgbImage::from_pixel(160, 80, Rgb([248, 246, 240]));
        let boxes = recognize_page_ascii(
            image.as_raw(),
            image.width(),
            image.height(),
            FALLBACK_SANS_BYTES,
            48.0,
        )
        .unwrap();
        assert!(boxes.is_empty());
    }

    #[test]
    fn recognizes_rendered_cjk_text() {
        let (rgba, w, h) =
            rasterize_text("中文识别", FALLBACK_SANS_BYTES, 48.0, [30, 30, 35]).unwrap();
        let mut image = RgbImage::from_pixel(520, 120, Rgb([248, 246, 240]));
        blend_rgba(&mut image, &rgba, w, h, 24, 20);
        let boxes = recognize_page_ascii(
            image.as_raw(),
            image.width(),
            image.height(),
            FALLBACK_SANS_BYTES,
            48.0,
        )
        .unwrap();
        let text: String = boxes.iter().map(|b| b.text.as_str()).collect();
        assert_eq!(text, "中文识别");
        assert_eq!(boxes.len(), 4);
        assert!(boxes.iter().all(|b| b.confidence > 0.6 && b.confidence <= 1.0));
    }
}
