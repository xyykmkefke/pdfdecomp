use std::io::Write;

use flate2::write::ZlibEncoder;
use flate2::Compression;
use lopdf::{Dictionary, Document, IncrementalDocument, Object, Stream};

use serde::{Deserialize, Serialize};

use crate::error::{PdfDecompError, Result};
use crate::font::{fallback_font, subset_font, ttf_advance_1000, ttf_metrics_1000};
use crate::ir::{DocumentIR, Matrix, Point};
use crate::parser::tokenizer::tokenize_content;
use crate::scanner::OcrBox;

use super::content_writer::fmt_num;
use super::incremental::{add_fallback_font, NewFontSpec};
use super::unique_font_resource;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OcrTextLine {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
    pub text: String,
}

fn name(s: &str) -> Object {
    Object::Name(s.as_bytes().to_vec())
}

fn arr(items: Vec<Object>) -> Object {
    Object::Array(items)
}

fn compress_zlib(data: &[u8]) -> Result<Vec<u8>> {
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    encoder
        .write_all(data)
        .map_err(|e| PdfDecompError::Patch(format!("zlib write: {e}")))?;
    encoder
        .finish()
        .map_err(|e| PdfDecompError::Patch(format!("zlib finish: {e}")))
}

/// Group OCR glyph boxes into text lines, inserting spaces for wide gaps.
pub fn group_ocr_boxes(boxes: &[OcrBox]) -> Vec<OcrTextLine> {
    let mut sorted: Vec<&OcrBox> = boxes.iter().collect();
    sorted.sort_by(|a, b| {
        let ca = (a.y0 + a.y1) as f32 * 0.5;
        let cb = (b.y0 + b.y1) as f32 * 0.5;
        ca.partial_cmp(&cb)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.x0.cmp(&b.x0))
    });
    let mut grouped: Vec<Vec<&OcrBox>> = Vec::new();
    for b in boxes {
        let cy = (b.y0 + b.y1) as f32 * 0.5;
        let h = (b.y1.saturating_sub(b.y0)) as f32;
        let mut found = None;
        for (i, line) in grouped.iter().enumerate() {
            let lcy = line
                .iter()
                .map(|x| (x.y0 + x.y1) as f32 * 0.5)
                .sum::<f32>()
                / line.len() as f32;
            let lh = line
                .iter()
                .map(|x| x.y1.saturating_sub(x.y0) as f32)
                .fold(0.0f32, f32::max);
            if (cy - lcy).abs() < h.max(lh) * 0.55 {
                found = Some(i);
                break;
            }
        }
        match found {
            Some(i) => grouped[i].push(b),
            None => grouped.push(vec![b]),
        }
    }
    let mut out = Vec::new();
    for mut line in grouped {
        line.sort_by_key(|b| b.x0);
        let max_h = line
            .iter()
            .map(|b| b.y1.saturating_sub(b.y0) as f32)
            .filter(|h| *h >= 6.0)
            .fold(0.0f32, f32::max)
            .max(16.0);
        let threshold = max_h * 0.29;
        let mut text = String::new();
        let mut prev: Option<&OcrBox> = None;
        for b in &line {
            if let Some(p) = prev {
                if b.x0 as f32 - p.x1 as f32 > threshold {
                    text.push(' ');
                }
            }
            text.push_str(&b.text);
            prev = Some(b);
        }
        let x0 = line.iter().map(|b| b.x0).min().unwrap_or(0) as f32;
        let y0 = line.iter().map(|b| b.y0).min().unwrap_or(0) as f32;
        let x1 = line.iter().map(|b| b.x1).max().unwrap_or(0) as f32;
        let y1 = line.iter().map(|b| b.y1).max().unwrap_or(0) as f32;
        out.push(OcrTextLine { x0, y0, x1, y1, text });
    }
    out
}


/// Remove text-showing operators that execute under render mode 3 (an existing
/// invisible OCR layer), preserving the rest of the content stream and keeping
/// line-break semantics for `'` / `"`.
pub fn strip_invisible_text_ops(content: &[u8]) -> (Vec<u8>, bool) {
    let Ok(ops) = tokenize_content(content) else {
        return (content.to_vec(), false);
    };
    let mut mode = 0i64;
    let mut stack: Vec<i64> = Vec::new();
    let mut cuts: Vec<(usize, usize, Vec<u8>)> = Vec::new();
    for op in &ops {
        match op.operator.as_str() {
            "q" => stack.push(mode),
            "Q" => mode = stack.pop().unwrap_or(0),
            "Tr" => {
                if let Some(v) = op.operands.first().and_then(|o| o.as_i64()) {
                    mode = v;
                }
            }
            "Tj" | "TJ" | "'" | "\"" if mode == 3 => {
                let replacement = match op.operator.as_str() {
                    "'" => b"T*".to_vec(),
                    "\"" => {
                        let aw = op.operands.first().and_then(|o| o.as_f32()).unwrap_or(0.0);
                        let ac = op.operands.get(1).and_then(|o| o.as_f32()).unwrap_or(0.0);
                        format!("{} Tw {} Tc T*", fmt_num(aw), fmt_num(ac)).into_bytes()
                    }
                    _ => Vec::new(),
                };
                cuts.push((op.start, op.end, replacement));
            }
            _ => {}
        }
    }
    if cuts.is_empty() {
        return (content.to_vec(), false);
    }
    let mut out = Vec::with_capacity(content.len());
    let mut pos = 0usize;
    for (start, end, replacement) in cuts {
        if start < pos || end > content.len() {
            continue;
        }
        out.extend_from_slice(&content[pos..start]);
        out.extend_from_slice(&replacement);
        pos = end;
    }
    out.extend_from_slice(&content[pos..]);
    (out, true)
}

fn stream_bytes(inc: &IncrementalDocument, obj: &Object) -> Option<Vec<u8>> {
    let Object::Reference(id) = obj else {
        return None;
    };
    let stream = inc
        .new_document
        .get_object(*id)
        .ok()
        .or_else(|| inc.get_prev_documents().get_object(*id).ok())
        .and_then(|o| o.as_stream().ok())?;
    stream.decompressed_content().ok()
}

fn is_old_ocr_stream(inc: &IncrementalDocument, obj: &Object) -> bool {
    let Object::Reference(id) = obj else {
        return false;
    };
    let check = |o: Option<&Object>| {
        matches!(o, Some(Object::Stream(s)) if s.dict.get(b"PdfDecompOcr").is_ok())
    };
    check(inc.new_document.get_object(*id).ok())
        || check(inc.get_prev_documents().get_object(*id).ok())
}

/// Append an invisible (render mode 3) searchable OCR text layer to a page and
/// return the complete incrementally-updated PDF. Existing PdfDecomp OCR layer
/// streams are replaced, so repeated OCR/repair calls do not duplicate text.
pub fn add_ocr_text_layer(
    ir: &DocumentIR,
    page_index: u32,
    lines: &[OcrTextLine],
    image_width: u32,
    image_height: u32,
) -> Result<Vec<u8>> {
    if ir.encrypted {
        return Err(PdfDecompError::Encrypted);
    }
    if image_width == 0 || image_height == 0 {
        return Err(PdfDecompError::Scanner("invalid OCR image dimensions".into()));
    }
    let page = ir
        .page(page_index)
        .ok_or(PdfDecompError::PageNotFound(page_index))?;
    let media = page.media_box;
    if media.width() <= 0.0 || media.height() <= 0.0 {
        return Err(PdfDecompError::Patch("page has an empty media box".into()));
    }
    let usable: Vec<&OcrTextLine> = lines
        .iter()
        .filter(|l| !l.text.trim().is_empty() && l.x1 > l.x0 && l.y1 > l.y0)
        .collect();
    if usable.is_empty() {
        return Err(PdfDecompError::Scanner("no OCR text lines to write".into()));
    }
    let all_text: String = usable.iter().map(|l| l.text.as_str()).collect();
    let fallback = fallback_font(false);
    let subset = subset_font(&fallback.bytes, &all_text)?;
    if subset.char_to_gid.is_empty() {
        return Err(PdfDecompError::Font(
            "OCR text has no glyphs supported by the fallback font".into(),
        ));
    }
    let resource_name = unique_font_resource(ir, "PDFDOCR1");
    let base_font = "PDFDecompOCRLayerSans".to_string();
    let max_gid = subset.char_to_gid.values().copied().max().unwrap_or(0);
    let mut widths = vec![1000.0f32; max_gid as usize + 1];
    for (ch, gid) in &subset.char_to_gid {
        widths[*gid as usize] = ttf_advance_1000(&fallback.bytes, *ch).unwrap_or(500.0);
    }
    let (ascent, descent, cap_height, bbox) = ttf_metrics_1000(&fallback.bytes)
        .unwrap_or((880.0, -220.0, 700.0, [-1000.0, -300.0, 3000.0, 1100.0]));
    let spec = NewFontSpec {
        resource_name: resource_name.clone(),
        base_font,
        subset_bytes: subset.bytes,
        char_to_gid: subset.char_to_gid.clone(),
        widths_1000: widths,
        ascent,
        descent,
        cap_height,
        bbox,
    };

    let matching_image = page
        .images
        .iter()
        .filter(|img| img.width_px == image_width && img.height_px == image_height)
        .max_by(|a, b| {
            a.bbox
                .area()
                .partial_cmp(&b.bbox.area())
                .unwrap_or(std::cmp::Ordering::Equal)
        })
        .or_else(|| {
            page.images.iter().max_by(|a, b| {
                a.bbox
                    .area()
                    .partial_cmp(&b.bbox.area())
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
        });
    let transform = matching_image
        .map(|img| img.transform)
        .unwrap_or_else(|| Matrix::new(media.width(), 0.0, 0.0, media.height(), media.x0, media.y0));
    let image_w = image_width as f32;
    let image_h = image_height as f32;
    let mut content = String::from("%PDFDecomp OCR layer\nq\nBT\n3 Tr\n");
    for line in usable {
        let u0 = line.x0 / image_w;
        let u1 = line.x1 / image_w;
        let v_top = 1.0 - line.y0 / image_h;
        let v_bottom = 1.0 - line.y1 / image_h;
        let p_tl = transform.apply(Point::new(u0, v_top));
        let p_tr = transform.apply(Point::new(u1, v_top));
        let p_bl = transform.apply(Point::new(u0, v_bottom));
        let bx = p_tr.x - p_tl.x;
        let by = p_tr.y - p_tl.y;
        let box_width = (bx * bx + by * by).sqrt();
        let ux = p_tl.x - p_bl.x;
        let uy = p_tl.y - p_bl.y;
        let height = (ux * ux + uy * uy).sqrt();
        if box_width < 0.01 || height < 0.01 {
            continue;
        }
        let cos = bx / box_width;
        let sin = by / box_width;
        let font_size = height.max(1.0);
        let origin_x = p_bl.x + (ux / height) * font_size * 0.05;
        let origin_y = p_bl.y + (uy / height) * font_size * 0.05;
        let mut hex = String::new();
        let mut natural_width = 0.0f32;
        for ch in line.text.chars() {
            if let Some(gid) = subset.char_to_gid.get(&ch) {
                hex.push_str(&format!("{gid:04X}"));
                natural_width +=
                    ttf_advance_1000(&fallback.bytes, ch).unwrap_or(500.0) / 1000.0 * font_size;
            }
        }
        if hex.is_empty() {
            continue;
        }
        let tz = if natural_width > 0.0 {
            (box_width / natural_width * 100.0).clamp(10.0, 1000.0)
        } else {
            100.0
        };
        content.push_str(&format!(
            "/{} {} Tf {} Tz {} {} {} {} {} {} Tm <{}> Tj\n",
            resource_name,
            fmt_num(font_size),
            fmt_num(tz),
            fmt_num(cos),
            fmt_num(sin),
            fmt_num(-sin),
            fmt_num(cos),
            fmt_num(origin_x),
            fmt_num(origin_y),
            hex
        ));
    }
    content.push_str("ET\nQ\n");
    if !content.contains("<") {
        return Err(PdfDecompError::Scanner("no encodable OCR text".into()));
    }

    let doc = Document::load_mem(&ir.source_bytes)
        .map_err(|e| PdfDecompError::Pdf(format!("reload source PDF: {e}")))?;
    let mut inc = IncrementalDocument::create_from(ir.source_bytes.clone(), doc);
    add_fallback_font(&mut inc, page.page_object_id, &spec)?;
    inc.opt_clone_object_to_new_document(page.page_object_id)?;
    let existing = inc
        .new_document
        .get_dictionary(page.page_object_id)
        .ok()
        .and_then(|d| d.get(b"Contents").ok().cloned());
    let entries: Vec<Object> = match existing {
        Some(Object::Array(items)) => items,
        Some(Object::Reference(id)) => {
            let target = inc
                .new_document
                .get_object(id)
                .ok()
                .or_else(|| inc.get_prev_documents().get_object(id).ok());
            match target {
                Some(Object::Array(items)) => items.clone(),
                _ => vec![Object::Reference(id)],
            }
        }
        _ => Vec::new(),
    };
    let mut filtered: Vec<Object> = entries
        .into_iter()
        .filter(|obj| !is_old_ocr_stream(&inc, obj))
        .collect();
    if !filtered.is_empty() {
        let decoded: Option<Vec<Vec<u8>>> = filtered
            .iter()
            .map(|obj| stream_bytes(&inc, obj))
            .collect();
        if let Some(parts) = decoded {
            let mut joined = Vec::new();
            for (i, part) in parts.iter().enumerate() {
                if i > 0 {
                    joined.push(b'\n');
                }
                joined.extend_from_slice(part);
            }
            let (cleaned, changed) = strip_invisible_text_ops(&joined);
            if changed {
                let compressed_clean = compress_zlib(&cleaned)?;
                let mut clean_dict = Dictionary::new();
                clean_dict.set("Filter", name("FlateDecode"));
                let clean_stream =
                    Stream::new(clean_dict, compressed_clean).with_compression(false);
                let clean_id = inc.new_document.add_object(clean_stream);
                filtered = vec![Object::Reference(clean_id)];
            }
        }
    }
    let compressed = compress_zlib(content.as_bytes())?;
    let mut stream_dict = Dictionary::new();
    stream_dict.set("Filter", name("FlateDecode"));
    stream_dict.set("PdfDecompOcr", Object::Boolean(true));
    let stream = Stream::new(stream_dict, compressed).with_compression(false);
    let content_id = inc.new_document.add_object(stream);
    filtered.push(Object::Reference(content_id));
    let page_dict = inc
        .new_document
        .get_dictionary_mut(page.page_object_id)
        .map_err(|e| PdfDecompError::Patch(format!("page dict: {e}")))?;
    page_dict.set("Contents", arr(filtered));
    let mut out = Vec::new();
    inc.save_to(&mut out)
        .map_err(|e| PdfDecompError::Patch(format!("incremental save: {e}")))?;
    Ok(out)
}
