use std::collections::HashMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::{PdfDecompError, Result};
use crate::ir::{
    BlockKind, DocumentIR, DocumentSummary, NodeId, PageRenderData, PdfRect, RegionKind,
    RenderGlyph, RenderImage, RenderPath, SemanticLink,
};
use crate::parser::parse_document;
use crate::patcher::{fluid_replace_text, PatchOptions, PatchOutcome};

/// Decode the largest image XObject on a page and encode it as PNG for the
/// scanned-page viewer path. Returns `None` when the page has no image.
pub fn page_image_png(ir: &DocumentIR, page_index: u32) -> Result<Option<Vec<u8>>> {
    let page = ir
        .page(page_index)
        .ok_or(PdfDecompError::PageNotFound(page_index))?;
    let doc = lopdf::Document::load_mem(&ir.source_bytes)
        .map_err(|e| PdfDecompError::Pdf(format!("reload source PDF: {e}")))?;
    let Some((rgb, w, h)) = crate::parser::content::decode_page_image(&doc, page.page_object_id)? else {
        return Ok(None);
    };
    let img = image::RgbImage::from_raw(w, h, rgb)
        .ok_or_else(|| PdfDecompError::Scanner("failed to wrap page image".into()))?;
    let mut cursor = std::io::Cursor::new(Vec::new());
    img.write_to(&mut cursor, image::ImageFormat::Png)
        .map_err(|e| PdfDecompError::Scanner(format!("PNG encode: {e}")))?;
    Ok(Some(cursor.into_inner()))
}

pub fn open_document(bytes: &[u8]) -> Result<DocumentIR> {
    parse_document(bytes)
}

pub fn open_document_from_path(path: impl AsRef<Path>) -> Result<DocumentIR> {
    let bytes = std::fs::read(path)?;
    parse_document(&bytes)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BlockSummary {
    pub block_id: NodeId,
    pub page_index: u32,
    pub region_kind: RegionKind,
    pub kind: BlockKind,
    pub bbox: PdfRect,
    pub text: String,
    pub is_editable: bool,
    pub font_name: String,
    pub font_size_pt: f32,
    pub line_count: usize,
    pub raw_op_ranges: Vec<(usize, usize)>,
}

#[derive(Debug, Clone)]
pub struct DocumentSession {
    pub ir: DocumentIR,
}

impl DocumentSession {
    pub fn open(bytes: &[u8]) -> Result<Self> {
        Ok(Self {
            ir: open_document(bytes)?,
        })
    }

    pub fn open_path(path: impl AsRef<Path>) -> Result<Self> {
        let bytes = std::fs::read(path)?;
        Self::open(&bytes)
    }

    pub fn summary(&self) -> DocumentSummary {
        self.ir.summary()
    }

    pub fn inspect_blocks(&self) -> Vec<BlockSummary> {
        let mut out = Vec::new();
        for page in &self.ir.pages {
            for region in &page.layout_regions {
                for block in &region.blocks {
                    out.push(BlockSummary {
                        block_id: block.id,
                        page_index: page.page_index,
                        region_kind: region.kind,
                        kind: block.kind,
                        bbox: block.bbox,
                        text: block.text(),
                        is_editable: block.is_editable,
                        font_name: block.style_profile.font_name.clone(),
                        font_size_pt: block.style_profile.font_size_pt,
                        line_count: block.lines.len(),
                        raw_op_ranges: block.style_profile.raw_op_ranges.clone(),
                    });
                }
            }
        }
        out
    }

    pub fn replace_text(
        &mut self,
        block_id: NodeId,
        new_text: &str,
        options: &PatchOptions,
    ) -> Result<PatchOutcome> {
        fluid_replace_text(&mut self.ir, block_id, new_text, options)
    }

    pub fn links(&self) -> &[SemanticLink] {
        &self.ir.semantic_links
    }

    pub fn page_render_data(&self, page_index: u32) -> Option<PageRenderData> {
        let page = self.ir.page(page_index)?;
        let mut glyph_block: HashMap<(usize, usize), NodeId> = HashMap::new();
        for region in &page.layout_regions {
            for block in &region.blocks {
                for line in &block.lines {
                    for g in &line.glyphs {
                        glyph_block.insert((g.op_index, g.glyph_index), block.id);
                    }
                }
            }
        }
        let glyphs = page
            .all_glyphs
            .iter()
            .map(|g| RenderGlyph {
                text: g.text.clone(),
                bbox: g.bbox,
                origin_x: g.origin_x,
                origin_y: g.origin_y,
                font_size_pt: g.font_size_pt,
                font_id: g.font_id.clone(),
                color_rgba: g.color_rgba,
                rotation_deg: g.rotation_deg,
                opacity: g.opacity,
                block_id: glyph_block.get(&(g.op_index, g.glyph_index)).copied(),
            })
            .collect();
        let paths = page
            .vector_paths
            .iter()
            .map(|p| RenderPath {
                bbox: p.bbox,
                segments: p.segments.clone(),
                stroke_width: p.stroke_width,
                color_rgba: p.color_rgba,
                is_stroke: p.is_stroke,
            })
            .collect();
        let images = page
            .images
            .iter()
            .map(|i| RenderImage {
                bbox: i.bbox,
                resource_name: i.resource_name.clone(),
                width_px: i.width_px,
                height_px: i.height_px,
            })
            .collect();
        Some(PageRenderData {
            page_index,
            media_box: page.media_box,
            rotation: page.rotation,
            is_scanned_image: page.is_scanned_image,
            glyphs,
            paths,
            images,
        })
    }

    pub fn render_data(&self) -> Vec<PageRenderData> {
        self.ir
            .pages
            .iter()
            .filter_map(|p| self.page_render_data(p.page_index))
            .collect()
    }

    /// Replace the largest image XObject on a scanned page and update the
    /// session's incremental output bytes.
    pub fn replace_page_image(
        &mut self,
        page_index: u32,
        rgb: &[u8],
        width: u32,
        height: u32,
    ) -> Result<()> {
        let out = crate::patcher::incremental::replace_page_image(&self.ir, page_index, rgb, width, height)?;
        self.ir.source_bytes_len = out.len();
        self.ir.source_bytes = out;
        Ok(())
    }

    pub fn output_bytes(&self) -> &[u8] {
        &self.ir.source_bytes
    }

    pub fn save(&self, path: impl AsRef<Path>) -> Result<()> {
        std::fs::write(path, &self.ir.source_bytes)?;
        Ok(())
    }

    pub fn save_patch(&self, path: impl AsRef<Path>, outcome: &PatchOutcome) -> Result<()> {
        std::fs::write(path, &outcome.output_bytes)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_document_rejects_invalid_bytes() {
        assert!(open_document(b"").is_err());
        assert!(open_document(b"not a pdf at all").is_err());
        assert!(DocumentSession::open(b"%PDF-1.4
").is_err());
    }
}
