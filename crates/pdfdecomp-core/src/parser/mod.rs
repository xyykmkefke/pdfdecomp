pub mod cmap;
pub mod content;
pub mod encoding;
pub mod fonts;
pub mod layout;
pub mod tokenizer;

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use lopdf::{Dictionary, Document, Object, ObjectId};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::{PdfDecompError, Result};
use crate::ir::{
    DocumentIR, EmbeddedFontMeta, PageNode, PdfRect, SpatialEntry, SpatialIndex,
};

use self::content::{interpret_page_content, parse_page_resources};
use self::fonts::{deref, obj_f32, parse_page_fonts_cached, ParsedFont};
use self::layout::build_page_layout;

pub fn parse_document(bytes: &[u8]) -> Result<DocumentIR> {
    let mut doc = Document::load_mem(bytes)
        .map_err(|e| PdfDecompError::Pdf(format!("failed to load PDF: {e}")))?;
    let auto_decrypted = doc.was_encrypted();
    let needs_password = doc.is_encrypted();
    let direct_encrypt = doc.trailer.has(b"Encrypt") && !needs_password && !auto_decrypted;
    if direct_encrypt {
        return Err(PdfDecompError::Encrypted);
    }
    let was_encrypted = auto_decrypted || needs_password;
    let doc_id = {
        let mut hasher = Sha256::new();
        hasher.update(bytes);
        let digest = hasher.finalize();
        digest.iter().take(8).map(|b| format!("{b:02x}")).collect::<String>()
    };
    let mut source_bytes = bytes.to_vec();
    if needs_password {
        doc.decrypt("").map_err(|_| PdfDecompError::Encrypted)?;
    }
    if was_encrypted {
        let mut decrypted = Vec::new();
        doc.save_to(&mut decrypted)
            .map_err(|e| PdfDecompError::Pdf(format!("failed to save decrypted PDF: {e}")))?;
        source_bytes = decrypted;
    }
    let mut ir = DocumentIR::new(doc_id, source_bytes);
    ir.encrypted = false;
    ir.was_encrypted = was_encrypted;

    if let Ok(info_obj) = doc.trailer.get(b"Info") {
        if let Some(info) = deref(&doc, info_obj).and_then(|o| o.as_dict().ok()) {
            ir.title = pdf_string(&doc, info, b"Title");
            ir.producer = pdf_string(&doc, info, b"Producer");
        }
    }

    let pages = doc.get_pages();
    ir.page_count = pages.len() as u32;
    let mut next_id = 1u64;
    let mut font_registry: Vec<EmbeddedFontMeta> = Vec::new();
    let mut seen_fonts: BTreeMap<String, usize> = BTreeMap::new();
    let mut font_cache: HashMap<ObjectId, Arc<ParsedFont>> = HashMap::new();
    let mut page_nodes: Vec<PageNode> = Vec::new();

    for (page_number, page_id) in pages {
        let page_index = page_number.saturating_sub(1);
        let _page_dict = doc
            .get_dictionary(page_id)
            .map_err(|e| PdfDecompError::Pdf(format!("page {page_number}: {e}")))?;
        let media_box = inherited_rect(&doc, page_id, b"MediaBox")
            .unwrap_or_else(|| PdfRect::new(0.0, 0.0, 612.0, 792.0));
        let crop_box = inherited_rect(&doc, page_id, b"CropBox").unwrap_or(media_box);
        let rotation = inherited_i64(&doc, page_id, b"Rotate").unwrap_or(0) as i32;

        let content_bytes = doc.get_page_content(page_id);
        let font_map = parse_page_fonts_cached(&doc, page_id, &mut font_cache)?;
        for font in font_map.values() {
            let font_id = font.meta.font_id.clone();
            if !seen_fonts.contains_key(&font_id) {
                seen_fonts.insert(font_id.clone(), font_registry.len());
                font_registry.push(font.meta.clone());
            }
        }
        let resources = parse_page_resources(&doc, page_id)?;
        let content = interpret_page_content(
            &content_bytes,
            &font_map,
            &resources,
            &media_box,
            &mut next_id,
            false,
        )?;
        let layout = build_page_layout(
            page_index,
            &media_box,
            &content.glyphs,
            &content.operations,
            &content.paths,
            &content.images,
            &font_map,
            &mut next_id,
        );

        page_nodes.push(PageNode {
            page_index,
            media_box,
            crop_box,
            rotation,
            is_scanned_image: layout.is_scanned_image,
            layout_regions: layout.regions,
            images: content.images,
            vector_paths: content.paths,
            text_glyph_count: layout.text_glyph_count,
            body_font_size_pt: layout.body_font_size_pt,
            content_bytes,
            page_object_id: page_id,
            all_glyphs: content.glyphs,
            op_advances: content.op_advances,
        });
    }

    ir.pages = page_nodes;
    ir.font_registry = font_registry;
    ir.next_node_id = next_id;
    ir.semantic_links = crate::anchor::extract_semantic_links(&ir);
    ir.spatial_index = build_spatial_index(&ir);
    Ok(ir)
}


#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PageTextSpan {
    pub text: String,
    /// Start offset in UTF-16 code units within the owning line text.
    pub start: usize,
    /// End offset in UTF-16 code units within the owning line text.
    pub end: usize,
    pub bbox: PdfRect,
    pub origin_x: f32,
    pub origin_y: f32,
    pub advance: f32,
    pub font_size_pt: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PageTextLine {
    pub text: String,
    pub bbox: PdfRect,
    pub spans: Vec<PageTextSpan>,
}

/// Extract reading-order text lines with glyph boxes for a page, including
/// invisible (`3 Tr`) OCR layers so saved searchable scans can be searched,
/// highlighted and copied in-app.
pub fn extract_page_text_lines(bytes: &[u8], page_index: u32) -> Result<Vec<PageTextLine>> {
    let doc = Document::load_mem(bytes)
        .map_err(|e| PdfDecompError::Pdf(format!("failed to load PDF: {e}")))?;
    let pages = doc.get_pages();
    let page_id = pages
        .get(&(page_index + 1))
        .copied()
        .ok_or(PdfDecompError::PageNotFound(page_index))?;
    let media_box = inherited_rect(&doc, page_id, b"MediaBox")
        .unwrap_or_else(|| PdfRect::new(0.0, 0.0, 612.0, 792.0));
    let content_bytes = doc.get_page_content(page_id);
    let mut font_cache = HashMap::new();
    let font_map = parse_page_fonts_cached(&doc, page_id, &mut font_cache)?;
    let resources = parse_page_resources(&doc, page_id)?;
    let mut next_id = 0u64;
    let content = interpret_page_content(
        &content_bytes,
        &font_map,
        &resources,
        &media_box,
        &mut next_id,
        true,
    )?;
    let mut glyphs: Vec<&crate::ir::GlyphNode> =
        content.glyphs.iter().filter(|g| !g.text.is_empty()).collect();
    glyphs.sort_by(|a, b| {
        b.origin_y
            .partial_cmp(&a.origin_y)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| {
                a.origin_x
                    .partial_cmp(&b.origin_x)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
    });
    let angle_delta = |a: f32, b: f32| {
        let mut d = (a - b) % 360.0;
        if d > 180.0 {
            d -= 360.0;
        }
        if d < -180.0 {
            d += 360.0;
        }
        d.abs()
    };
    let mut lines: Vec<(f32, Vec<&crate::ir::GlyphNode>)> = Vec::new();
    for g in glyphs {
        let rad = g.rotation_deg.to_radians();
        let (cos, sin) = (rad.cos(), rad.sin());
        let v = -g.origin_x * sin + g.origin_y * cos;
        let mut found = None;
        for (i, (rot, line)) in lines.iter().enumerate() {
            if angle_delta(g.rotation_deg, *rot) > 5.0 {
                continue;
            }
            let lrad = rot.to_radians();
            let (lcos, lsin) = (lrad.cos(), lrad.sin());
            let lv = line
                .iter()
                .map(|x| -x.origin_x * lsin + x.origin_y * lcos)
                .sum::<f32>()
                / line.len() as f32;
            let lh = line
                .iter()
                .map(|x| x.font_size_pt)
                .fold(0.0f32, f32::max);
            if (v - lv).abs() <= g.font_size_pt.max(lh).max(1.0) * 0.45 {
                found = Some(i);
                break;
            }
        }
        match found {
            Some(i) => lines[i].1.push(g),
            None => lines.push((g.rotation_deg, vec![g])),
        }
    }
    lines.sort_by(|a, b| {
        let ay = a.1.iter().map(|x| x.origin_y).sum::<f32>() / a.1.len() as f32;
        let by = b.1.iter().map(|x| x.origin_y).sum::<f32>() / b.1.len() as f32;
        by.partial_cmp(&ay).unwrap_or(std::cmp::Ordering::Equal)
    });
    let mut out = Vec::new();
    for (rot, mut line) in lines {
        let rad = rot.to_radians();
        let (cos, sin) = (rad.cos(), rad.sin());
        line.sort_by(|a, b| {
            let au = a.origin_x * cos + a.origin_y * sin;
            let bu = b.origin_x * cos + b.origin_y * sin;
            au.partial_cmp(&bu).unwrap_or(std::cmp::Ordering::Equal)
        });
        let max_fs = line
            .iter()
            .map(|x| x.font_size_pt)
            .fold(0.0f32, f32::max)
            .max(1.0);
        let mut text = String::new();
        let mut spans: Vec<PageTextSpan> = Vec::new();
        let mut utf16 = 0usize;
        let mut prev_end: Option<f32> = None;
        for g in &line {
            let u = g.origin_x * cos + g.origin_y * sin;
            if g.is_space || g.text.chars().all(|c| c.is_whitespace()) {
                if !text.ends_with(' ') {
                    let start = utf16;
                    text.push(' ');
                    utf16 += 1;
                    spans.push(PageTextSpan {
                        text: " ".to_string(),
                        start,
                        end: utf16,
                        bbox: g.bbox,
                        origin_x: g.origin_x,
                        origin_y: g.origin_y,
                        advance: g.advance,
                        font_size_pt: g.font_size_pt,
                    });
                }
            } else {
                if let Some(end) = prev_end {
                    if u - end > max_fs * 0.25 && !text.ends_with(' ') {
                        text.push(' ');
                        utf16 += 1;
                    }
                }
                let start = utf16;
                text.push_str(&g.text);
                utf16 += g.text.encode_utf16().count();
                spans.push(PageTextSpan {
                    text: g.text.clone(),
                    start,
                    end: utf16,
                    bbox: g.bbox,
                    origin_x: g.origin_x,
                    origin_y: g.origin_y,
                    advance: g.advance,
                    font_size_pt: g.font_size_pt,
                });
            }
            prev_end = Some(u + g.advance);
        }
        let trimmed = text.trim_end().to_string();
        if trimmed.is_empty() {
            continue;
        }
        let limit = trimmed.encode_utf16().count();
        spans.retain_mut(|span| {
            if span.start >= limit {
                return false;
            }
            span.end = span.end.min(limit);
            span.end > span.start
        });
        if spans.is_empty() {
            continue;
        }
        let mut bbox = spans[0].bbox;
        for span in &spans[1..] {
            bbox = bbox.union(&span.bbox);
        }
        out.push(PageTextLine { text: trimmed, bbox, spans });
    }
    Ok(out)
}

/// Extract reading-order text for a page, including invisible (`3 Tr`) OCR
/// layers so saved searchable scans can be searched/copied in-app.
pub fn extract_page_text(bytes: &[u8], page_index: u32) -> Result<String> {
    let lines = extract_page_text_lines(bytes, page_index)?;
    Ok(lines
        .into_iter()
        .map(|line| line.text)
        .collect::<Vec<_>>()
        .join("\n"))
}

pub fn build_spatial_index(ir: &DocumentIR) -> SpatialIndex {
    let mut entries = Vec::new();
    for page in &ir.pages {
        for region in &page.layout_regions {
            for block in &region.blocks {
                entries.push(SpatialEntry {
                    id: block.id,
                    page_index: page.page_index,
                    bbox: block.bbox,
                    kind: format!("{:?}", block.kind).to_lowercase(),
                });
            }
            if matches!(region.kind, crate::ir::RegionKind::Figure | crate::ir::RegionKind::Table) {
                entries.push(SpatialEntry {
                    id: region.id,
                    page_index: page.page_index,
                    bbox: region.bbox,
                    kind: format!("{:?}", region.kind).to_lowercase(),
                });
            }
        }
    }
    for link in &ir.semantic_links {
        entries.push(SpatialEntry {
            id: link.link_id,
            page_index: link.target_page_index,
            bbox: link.target_bbox,
            kind: "link_target".to_string(),
        });
    }
    SpatialIndex::build(entries)
}

fn inherited_object<'a>(doc: &'a Document, page_id: ObjectId, key: &[u8]) -> Option<&'a Object> {
    let mut id = page_id;
    for _ in 0..32 {
        let dict = doc.get_dictionary(id).ok()?;
        if let Ok(obj) = dict.get(key) {
            return Some(obj);
        }
        let parent = dict.get(b"Parent").ok()?.as_reference().ok()?;
        id = parent;
    }
    None
}

fn inherited_rect(doc: &Document, page_id: ObjectId, key: &[u8]) -> Option<PdfRect> {
    let obj = inherited_object(doc, page_id, key)?;
    let obj = deref(doc, obj)?;
    let arr = obj.as_array().ok()?;
    if arr.len() < 4 {
        return None;
    }
    let x0 = obj_f32(&arr[0]).ok()?;
    let y0 = obj_f32(&arr[1]).ok()?;
    let x1 = obj_f32(&arr[2]).ok()?;
    let y1 = obj_f32(&arr[3]).ok()?;
    Some(PdfRect::new(x0.min(x1), y0.min(y1), x0.max(x1), y0.max(y1)))
}

fn inherited_i64(doc: &Document, page_id: ObjectId, key: &[u8]) -> Option<i64> {
    let obj = inherited_object(doc, page_id, key)?;
    let obj = deref(doc, obj)?;
    match obj {
        Object::Integer(i) => Some(*i),
        Object::Real(r) => Some(*r as i64),
        _ => None,
    }
}

fn pdf_string(doc: &Document, dict: &Dictionary, key: &[u8]) -> Option<String> {
    let obj = dict.get(key).ok()?;
    let obj = deref(doc, obj)?;
    match obj {
        Object::String(bytes, _) => {
            if bytes.len() >= 2 && bytes[0] == 0xFE && bytes[1] == 0xFF {
                Some(cmap::decode_utf16be(&bytes[2..]))
            } else {
                Some(String::from_utf8_lossy(bytes).into_owned())
            }
        }
        _ => None,
    }
}
