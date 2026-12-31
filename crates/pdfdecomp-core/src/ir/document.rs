use serde::{Deserialize, Serialize};

use super::geometry::{Matrix, PdfRect};

/// Globally unique node identifier.
pub type NodeId = u64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RegionKind {
    Column,
    Table,
    TableCell,
    Figure,
    Formula,
    Header,
    Footer,
    Body,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BlockKind {
    Paragraph,
    Heading,
    Caption,
    Footnote,
    Equation,
    TableCell,
    ListItem,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextAlign {
    Left,
    Justify,
    Center,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkType {
    FigureRef,
    TableRef,
    EquationRef,
    Citation,
    Footnote,
}

/// One positioned glyph recovered from a PDF content stream.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GlyphNode {
    pub text: String,
    pub bbox: PdfRect,
    /// Baseline origin in PDF user space.
    pub origin_x: f32,
    pub origin_y: f32,
    /// Horizontal advance in PDF user space (pt).
    pub advance: f32,
    pub font_id: String,
    pub font_resource: String,
    pub font_size_pt: f32,
    pub color_rgba: [u8; 4],
    /// Raw character code bytes as they appear in the PDF string operand.
    pub raw_code: Vec<u8>,
    /// Index of the content-stream operation that painted this glyph.
    pub op_index: usize,
    /// Index of the glyph within that operation.
    pub glyph_index: usize,
    /// True when the glyph is a word-space character.
    pub is_space: bool,
    /// Rotation of the text baseline in degrees (PDF user space).
    pub rotation_deg: f32,
    /// Opacity inherited from ExtGState (0..=1).
    pub opacity: f32,
    /// Horizontal scaling factor (Tz / 100).
    pub horizontal_scale: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TextLine {
    pub id: NodeId,
    pub bbox: PdfRect,
    pub baseline_y: f32,
    pub text: String,
    pub glyphs: Vec<GlyphNode>,
    pub font_size_pt: f32,
    pub font_id: String,
    pub color_rgba: [u8; 4],
    pub rotation_deg: f32,
}

impl TextLine {
    pub fn from_glyphs(id: NodeId, glyphs: Vec<GlyphNode>) -> Self {
        let bbox = glyphs
            .iter()
            .fold(PdfRect::default(), |acc, g| if acc.is_empty() { g.bbox } else { acc.union(&g.bbox) });
        let text = glyphs.iter().map(|g| g.text.as_str()).collect::<String>();
        let first = glyphs.first();
        Self {
            id,
            bbox,
            baseline_y: first.map(|g| g.origin_y).unwrap_or(0.0),
            text,
            font_size_pt: first.map(|g| g.font_size_pt).unwrap_or(0.0),
            font_id: first.map(|g| g.font_id.clone()).unwrap_or_default(),
            color_rgba: first.map(|g| g.color_rgba).unwrap_or([0, 0, 0, 255]),
            rotation_deg: first.map(|g| g.rotation_deg).unwrap_or(0.0),
            glyphs,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BlockStyleProfile {
    pub primary_font_id: String,
    pub font_resource: String,
    pub font_name: String,
    pub font_size_pt: f32,
    pub line_height_pt: f32,
    pub letter_spacing_pt: f32,
    pub word_spacing_pt: f32,
    pub text_align: TextAlign,
    pub color_rgba: [u8; 4],
    pub ascent_ratio: f32,
    pub descent_ratio: f32,
    pub avg_glyph_width_ratio: f32,
    /// Byte ranges in the decoded page content stream for text-showing operators
    /// that belong exclusively to this block.
    pub raw_op_ranges: Vec<(usize, usize)>,
    /// Original text before any edit.
    pub original_text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SemanticBlock {
    pub id: NodeId,
    pub kind: BlockKind,
    pub bbox: PdfRect,
    pub is_editable: bool,
    pub lines: Vec<TextLine>,
    pub style_profile: BlockStyleProfile,
}

impl SemanticBlock {
    pub fn text(&self) -> String {
        self.lines
            .iter()
            .map(|l| l.text.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LayoutRegion {
    pub id: NodeId,
    pub kind: RegionKind,
    pub bbox: PdfRect,
    /// Hard collision boundary: local fluid reflow must never cross this box.
    pub hard_clip_bounds: PdfRect,
    pub blocks: Vec<SemanticBlock>,
    pub column_index: u32,
    pub reading_order: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImageRegion {
    pub id: NodeId,
    pub bbox: PdfRect,
    pub resource_name: String,
    pub width_px: u32,
    pub height_px: u32,
    pub is_full_page: bool,
    /// Image-space unit square to PDF user-space transform at the `Do` operator.
    pub transform: Matrix,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VectorPath {
    pub id: NodeId,
    pub bbox: PdfRect,
    pub segments: Vec<VectorSegment>,
    pub stroke_width: f32,
    pub color_rgba: [u8; 4],
    pub is_stroke: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum VectorSegment {
    MoveTo { x: f32, y: f32 },
    LineTo { x: f32, y: f32 },
    CurveTo { x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32 },
    Close,
    Rect { x: f32, y: f32, w: f32, h: f32 },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PageNode {
    pub page_index: u32,
    pub media_box: PdfRect,
    pub crop_box: PdfRect,
    pub rotation: i32,
    pub is_scanned_image: bool,
    pub layout_regions: Vec<LayoutRegion>,
    pub images: Vec<ImageRegion>,
    pub vector_paths: Vec<VectorPath>,
    pub text_glyph_count: u32,
    pub body_font_size_pt: f32,
    /// Decoded content stream bytes, retained for redaction and incremental write-back.
    #[serde(skip)]
    pub content_bytes: Vec<u8>,
    /// Page object id in the source PDF (lopdf object number, generation).
    #[serde(skip)]
    pub page_object_id: (u32, u16),
    /// All visual glyphs on the page, including watermarks and table cells.
    #[serde(skip)]
    pub all_glyphs: Vec<GlyphNode>,
    /// Total text-space advance for each text-showing operation, used to preserve
    /// the text matrix when an operation is surgically removed.
    #[serde(skip)]
    pub op_advances: std::collections::BTreeMap<usize, f32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SemanticLink {
    pub link_id: NodeId,
    pub source_block_id: NodeId,
    pub source_char_range: (usize, usize),
    pub source_bbox: PdfRect,
    pub target_page_index: u32,
    pub target_block_id: NodeId,
    pub target_bbox: PdfRect,
    pub link_type: LinkType,
    pub label: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FontMetrics {
    pub ascent: f32,
    pub descent: f32,
    pub cap_height: f32,
    pub stem_v: f32,
    pub italic_angle: f32,
    pub avg_width: f32,
    pub missing_width: f32,
    pub units_per_em: u16,
}

impl Default for FontMetrics {
    fn default() -> Self {
        Self {
            ascent: 0.88,
            descent: -0.22,
            cap_height: 0.7,
            stem_v: 80.0,
            italic_angle: 0.0,
            avg_width: 0.5,
            missing_width: 0.5,
            units_per_em: 1000,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EmbeddedFontMeta {
    pub font_id: String,
    pub resource_name: String,
    pub base_font: String,
    pub subtype: String,
    pub embedded: bool,
    pub font_file_kind: Option<String>,
    pub metrics: FontMetrics,
    pub glyph_count: u32,
    pub unicode_count: u32,
    pub is_subset: bool,
    pub bytes_len: usize,
    /// Font bytes are retained in memory for subsetting/reuse, never serialized.
    #[serde(skip)]
    pub font_bytes: Vec<u8>,
    #[serde(skip)]
    pub unicode_to_code: std::collections::BTreeMap<char, Vec<u8>>,
    #[serde(skip)]
    pub code_to_unicode: std::collections::BTreeMap<Vec<u8>, String>,
    #[serde(skip)]
    pub widths: std::collections::BTreeMap<u32, f32>,
    #[serde(skip)]
    pub default_width: f32,
    #[serde(skip)]
    pub is_cid: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IncrementalPatchRecord {
    pub patch_id: NodeId,
    pub page_index: u32,
    pub block_id: NodeId,
    pub old_text: String,
    pub new_text: String,
    pub timestamp_ms: u64,
    pub byte_offset: usize,
    pub byte_len: usize,
    pub fallback_font_used: bool,
    pub tz_scale: f32,
    pub line_count_before: u32,
    pub line_count_after: u32,
    pub gap_adjustments: Vec<f32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DocumentIR {
    pub doc_id: String,
    pub page_count: u32,
    pub pages: Vec<PageNode>,
    pub semantic_links: Vec<SemanticLink>,
    pub font_registry: Vec<EmbeddedFontMeta>,
    pub patch_history: Vec<IncrementalPatchRecord>,
    pub source_bytes_len: usize,
    pub title: Option<String>,
    pub producer: Option<String>,
    pub encrypted: bool,
    pub was_encrypted: bool,
    #[serde(skip)]
    pub next_node_id: NodeId,
    #[serde(skip)]
    pub source_bytes: Vec<u8>,
    #[serde(skip)]
    pub spatial_index: super::spatial::SpatialIndex,
}

impl DocumentIR {
    pub fn new(doc_id: String, source_bytes: Vec<u8>) -> Self {
        Self {
            doc_id,
            page_count: 0,
            pages: Vec::new(),
            semantic_links: Vec::new(),
            font_registry: Vec::new(),
            patch_history: Vec::new(),
            source_bytes_len: source_bytes.len(),
            title: None,
            producer: None,
            encrypted: false,
            was_encrypted: false,
            next_node_id: 1,
            source_bytes,
            spatial_index: super::spatial::SpatialIndex::default(),
        }
    }

    pub fn alloc_id(&mut self) -> NodeId {
        let id = self.next_node_id;
        self.next_node_id += 1;
        id
    }

    pub fn page(&self, page_index: u32) -> Option<&PageNode> {
        self.pages.iter().find(|p| p.page_index == page_index)
    }

    pub fn page_mut(&mut self, page_index: u32) -> Option<&mut PageNode> {
        self.pages.iter_mut().find(|p| p.page_index == page_index)
    }

    pub fn find_block(&self, block_id: NodeId) -> Option<(u32, &SemanticBlock)> {
        for page in &self.pages {
            for region in &page.layout_regions {
                for block in &region.blocks {
                    if block.id == block_id {
                        return Some((page.page_index, block));
                    }
                }
            }
        }
        None
    }

    pub fn find_block_mut(&mut self, block_id: NodeId) -> Option<(u32, &mut SemanticBlock)> {
        for page in &mut self.pages {
            for region in &mut page.layout_regions {
                for block in &mut region.blocks {
                    if block.id == block_id {
                        return Some((page.page_index, block));
                    }
                }
            }
        }
        None
    }

    pub fn find_font(&self, font_id: &str) -> Option<&EmbeddedFontMeta> {
        self.font_registry.iter().find(|f| f.font_id == font_id)
    }

    pub fn editable_block_count(&self) -> usize {
        self.pages
            .iter()
            .flat_map(|p| p.layout_regions.iter())
            .flat_map(|r| r.blocks.iter())
            .filter(|b| b.is_editable)
            .count()
    }

    pub fn summary(&self) -> DocumentSummary {
        DocumentSummary {
            doc_id: self.doc_id.clone(),
            page_count: self.page_count,
            editable_block_count: self.editable_block_count(),
            semantic_link_count: self.semantic_links.len(),
            font_count: self.font_registry.len(),
            scanned_page_count: self.pages.iter().filter(|p| p.is_scanned_image).count(),
            patch_count: self.patch_history.len(),
            source_bytes_len: self.source_bytes_len,
            was_encrypted: self.was_encrypted,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DocumentSummary {
    pub doc_id: String,
    pub page_count: u32,
    pub editable_block_count: usize,
    pub semantic_link_count: usize,
    pub font_count: usize,
    pub scanned_page_count: usize,
    pub patch_count: usize,
    pub source_bytes_len: usize,
    pub was_encrypted: bool,
}

/// Render-facing page payload for the WebGPU compositor.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PageRenderData {
    pub page_index: u32,
    pub media_box: PdfRect,
    pub rotation: i32,
    pub is_scanned_image: bool,
    pub glyphs: Vec<RenderGlyph>,
    pub paths: Vec<RenderPath>,
    pub images: Vec<RenderImage>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RenderGlyph {
    pub text: String,
    pub bbox: PdfRect,
    pub origin_x: f32,
    pub origin_y: f32,
    pub font_size_pt: f32,
    pub font_id: String,
    pub color_rgba: [u8; 4],
    pub rotation_deg: f32,
    pub opacity: f32,
    pub block_id: Option<NodeId>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RenderPath {
    pub bbox: PdfRect,
    pub segments: Vec<VectorSegment>,
    pub stroke_width: f32,
    pub color_rgba: [u8; 4],
    pub is_stroke: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RenderImage {
    pub bbox: PdfRect,
    pub resource_name: String,
    pub width_px: u32,
    pub height_px: u32,
}

/// Screen-space viewport transform used by the spatial canvas.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct ViewportTransform {
    pub pan_x: f32,
    pub pan_y: f32,
    pub zoom: f32,
    pub dpr: f32,
}

impl ViewportTransform {
    pub fn pdf_to_screen(&self, p: super::geometry::Point, page_origin_x: f32, page_height: f32) -> super::geometry::Point {
        let x = page_origin_x + p.x;
        let y = page_height - p.y;
        super::geometry::Point::new((x + self.pan_x) * self.zoom * self.dpr, (y + self.pan_y) * self.zoom * self.dpr)
    }

    pub fn screen_to_pdf(&self, p: super::geometry::Point, page_origin_x: f32, page_height: f32) -> super::geometry::Point {
        let x = p.x / (self.zoom * self.dpr) - self.pan_x - page_origin_x;
        let y = p.y / (self.zoom * self.dpr) - self.pan_y;
        super::geometry::Point::new(x, page_height - y)
    }
}

/// Page placement in the infinite spatial workspace.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct PagePlacement {
    pub page_index: u32,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub scale: f32,
}

impl PagePlacement {
    pub fn pdf_rect_to_screen(&self, r: &PdfRect, page_height: f32) -> PdfRect {
        PdfRect::new(
            self.x + r.x0 * self.scale,
            self.y + (page_height - r.y1) * self.scale,
            self.x + r.x1 * self.scale,
            self.y + (page_height - r.y0) * self.scale,
        )
    }
}

/// Portal viewport state for non-Euclidean transclusion.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PortalState {
    pub link_id: NodeId,
    pub source_page_index: u32,
    pub target_page_index: u32,
    pub target_bbox: PdfRect,
    pub screen_rect: PdfRect,
    pub zoom: f32,
    pub open: bool,
}

/// Cubic Bezier leader between a source anchor and a portal viewport.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct BezierLeader {
    pub p0: Point2,
    pub p1: Point2,
    pub p2: Point2,
    pub p3: Point2,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct Point2 {
    pub x: f32,
    pub y: f32,
}

impl BezierLeader {
    pub fn sample(&self, t: f32) -> Point2 {
        let u = 1.0 - t;
        let x = u * u * u * self.p0.x + 3.0 * u * u * t * self.p1.x + 3.0 * u * t * t * self.p2.x + t * t * t * self.p3.x;
        let y = u * u * u * self.p0.y + 3.0 * u * u * t * self.p1.y + 3.0 * u * t * t * self.p2.y + t * t * t * self.p3.y;
        Point2 { x, y }
    }
}

/// Transform a PDF-space rect into a page's displayed (rotated) coordinate space.
pub fn rotate_rect_to_display(r: &PdfRect, media: &PdfRect, rotation: i32) -> PdfRect {
    let w = media.width();
    let h = media.height();
    let pts = [
        (r.x0 - media.x0, r.y0 - media.y0),
        (r.x1 - media.x0, r.y0 - media.y0),
        (r.x1 - media.x0, r.y1 - media.y0),
        (r.x0 - media.x0, r.y1 - media.y0),
    ];
    let mapped: Vec<super::geometry::Point> = pts
        .iter()
        .map(|&(x, y)| match rotation.rem_euclid(360) {
            90 => super::geometry::Point::new(h - y, x),
            180 => super::geometry::Point::new(w - x, h - y),
            270 => super::geometry::Point::new(y, w - x),
            _ => super::geometry::Point::new(x, y),
        })
        .collect();
    PdfRect::from_points(&mapped)
}

/// Convert a PDF-space point into display space after page rotation.
pub fn rotate_point_to_display(p: super::geometry::Point, media: &PdfRect, rotation: i32) -> super::geometry::Point {
    let x = p.x - media.x0;
    let y = p.y - media.y0;
    let w = media.width();
    let h = media.height();
    match rotation.rem_euclid(360) {
        90 => super::geometry::Point::new(h - y, x),
        180 => super::geometry::Point::new(w - x, h - y),
        270 => super::geometry::Point::new(y, w - x),
        _ => super::geometry::Point::new(x, y),
    }
}

/// Build a display-space transform matrix for a page rotation.
pub fn page_display_matrix(media: &PdfRect, rotation: i32) -> Matrix {
    let w = media.width();
    let h = media.height();
    match rotation.rem_euclid(360) {
        90 => Matrix::new(0.0, 1.0, -1.0, 0.0, h, 0.0),
        180 => Matrix::new(-1.0, 0.0, 0.0, -1.0, w, h),
        270 => Matrix::new(0.0, -1.0, 1.0, 0.0, 0.0, w),
        _ => Matrix::IDENTITY,
    }
}
