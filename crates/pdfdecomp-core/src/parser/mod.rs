pub mod cmap;
pub mod content;
pub mod encoding;
pub mod fonts;
pub mod layout;
pub mod tokenizer;

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use lopdf::{Dictionary, Document, Object, ObjectId};
use sha2::{Digest, Sha256};

use crate::error::{PdfDecompError, Result};
use crate::ir::{
    DocumentIR, EmbeddedFontMeta, PageNode, PdfRect, SpatialEntry, SpatialIndex,
};

use self::content::{interpret_page_content, parse_page_resources};
use self::fonts::{deref, obj_f32, parse_page_fonts_cached, ParsedFont};
use self::layout::build_page_layout;

pub fn parse_document(bytes: &[u8]) -> Result<DocumentIR> {
    let doc = Document::load_mem(bytes)
        .map_err(|e| PdfDecompError::Pdf(format!("failed to load PDF: {e}")))?;
    let encrypted = doc.is_encrypted();
    let doc_id = {
        let mut hasher = Sha256::new();
        hasher.update(bytes);
        let digest = hasher.finalize();
        digest.iter().take(8).map(|b| format!("{b:02x}")).collect::<String>()
    };
    let mut ir = DocumentIR::new(doc_id, bytes.to_vec());
    ir.encrypted = encrypted;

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
