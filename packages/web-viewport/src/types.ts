export interface PdfRect {
  x0: number;
  y0: number;
  x1: number;
  y1: number;
}

export interface DocumentSummary {
  doc_id: string;
  page_count: number;
  editable_block_count: number;
  semantic_link_count: number;
  font_count: number;
  scanned_page_count: number;
  patch_count: number;
  source_bytes_len: number;
  was_encrypted: boolean;
}

export interface BlockSummary {
  block_id: number;
  page_index: number;
  region_kind: string;
  kind: string;
  bbox: PdfRect;
  text: string;
  is_editable: boolean;
  font_name: string;
  font_size_pt: number;
  line_count: number;
  raw_op_ranges: [number, number][];
}

export interface SemanticLink {
  link_id: number;
  source_block_id: number;
  source_char_range: [number, number];
  source_bbox: PdfRect;
  target_page_index: number;
  target_block_id: number;
  target_bbox: PdfRect;
  link_type: string;
  label: string;
}

export interface RenderGlyph {
  text: string;
  bbox: PdfRect;
  origin_x: number;
  origin_y: number;
  font_size_pt: number;
  font_id: string;
  color_rgba: [number, number, number, number];
  rotation_deg: number;
  opacity: number;
  block_id: number | null;
}

export interface VectorSegment {
  type: string;
  x?: number;
  y?: number;
  x1?: number;
  y1?: number;
  x2?: number;
  y2?: number;
  w?: number;
  h?: number;
}

export interface RenderPath {
  bbox: PdfRect;
  segments: VectorSegment[];
  stroke_width: number;
  color_rgba: [number, number, number, number];
  is_stroke: boolean;
}

export interface RenderImage {
  bbox: PdfRect;
  resource_name: string;
  width_px: number;
  height_px: number;
}

export interface PageRenderData {
  page_index: number;
  media_box: PdfRect;
  rotation: number;
  is_scanned_image: boolean;
  glyphs: RenderGlyph[];
  paths: RenderPath[];
  images: RenderImage[];
}

export interface ReflowGlyph {
  ch: string;
  byte_index: number;
  x: number;
  advance: number;
  width: number;
}

export interface ReflowLine {
  text: string;
  byte_range: [number, number];
  x: number;
  baseline_y: number;
  width: number;
  glyphs: ReflowGlyph[];
}

export interface ReflowResult {
  lines: ReflowLine[];
  width: number;
  height: number;
  overflow: boolean;
  line_count: number;
  engine: string;
}

export interface PatchOutcome {
  record: {
    patch_id: number;
    page_index: number;
    block_id: number;
    old_text: string;
    new_text: string;
    timestamp_ms: number;
    byte_offset: number;
    byte_len: number;
    fallback_font_used: boolean;
    tz_scale: number;
    line_count_before: number;
    line_count_after: number;
    gap_adjustments: number[];
  };
  fallback_font_used: boolean;
  tz_scale: number;
  shifted_blocks: number[];
  gap_adjustments: number[];
  font_scale: number;
  overflow_tier: number;
  overflow_pt: number;
  reflow: {
    engine: string;
    line_count: number;
    width: number;
    height: number;
    overflow: boolean;
  };
  output_bytes_len: number;
  summary: DocumentSummary;
}

export interface PagePlacement {
  pageIndex: number;
  x: number;
  y: number;
  width: number;
  height: number;
  pdfWidth: number;
  pdfHeight: number;
  rotation: number;
  media: PdfRect;
}

export interface PortalState {
  link: SemanticLink;
  rect: { x: number; y: number; w: number; h: number };
  zoom: number;
  panX?: number;
  panY?: number;
  open: boolean;
  targetPage: number;
}

export interface Camera {
  panX: number;
  panY: number;
  zoom: number;
}

export interface PageTextSpan {
  text: string;
  start: number;
  end: number;
  bbox: PdfRect;
  origin_x: number;
  origin_y: number;
  advance: number;
  font_size_pt: number;
}

export interface PageTextLine {
  text: string;
  bbox: PdfRect;
  spans: PageTextSpan[];
}

export interface SearchMatch {
  pageIndex: number;
  lineIndex: number;
  start: number;
  end: number;
  text: string;
  rect: PdfRect;
}
