use std::collections::BTreeMap;
use std::sync::Arc;

use lopdf::{Dictionary, Document, Object, ObjectId};

use crate::error::{PdfDecompError, Result};
use crate::ir::{GlyphNode, ImageRegion, Matrix, NodeId, PdfRect, Point, VectorPath, VectorSegment};

use super::fonts::{deref, dict_name, obj_f32, ParsedFont};
use super::tokenizer::{tokenize_content, Operand, Operation};

#[derive(Debug, Clone)]
pub struct XObjectInfo {
    pub name: String,
    pub subtype: String,
    pub width_px: u32,
    pub height_px: u32,
    pub is_image: bool,
}

#[derive(Debug, Clone, Default)]
pub struct PageResources {
    pub xobjects: BTreeMap<String, XObjectInfo>,
    pub ext_gstates: BTreeMap<String, f32>,
}

#[derive(Debug, Clone)]
pub struct PageContent {
    pub operations: Vec<Operation>,
    pub glyphs: Vec<GlyphNode>,
    pub paths: Vec<VectorPath>,
    pub images: Vec<ImageRegion>,
    pub text_op_glyphs: BTreeMap<usize, Vec<usize>>,
    pub op_advances: BTreeMap<usize, f32>,
}

#[derive(Debug, Clone)]
struct GraphicsState {
    ctm: Matrix,
    fill_color: [u8; 4],
    stroke_color: [u8; 4],
    font_resource: Option<String>,
    font_size: f32,
    char_spacing: f32,
    word_spacing: f32,
    horizontal_scale: f32,
    leading: f32,
    rise: f32,
    render_mode: i32,
    line_width: f32,
    opacity: f32,
}

impl Default for GraphicsState {
    fn default() -> Self {
        Self {
            ctm: Matrix::IDENTITY,
            fill_color: [0, 0, 0, 255],
            stroke_color: [0, 0, 0, 255],
            font_resource: None,
            font_size: 12.0,
            char_spacing: 0.0,
            word_spacing: 0.0,
            horizontal_scale: 1.0,
            leading: 0.0,
            rise: 0.0,
            render_mode: 0,
            line_width: 1.0,
            opacity: 1.0,
        }
    }
}

pub fn parse_page_resources(doc: &Document, page_id: ObjectId) -> Result<PageResources> {
    let mut out = PageResources::default();
    let (direct, ids) = doc
        .get_page_resources(page_id)
        .map_err(|e| PdfDecompError::Pdf(format!("get_page_resources: {e}")))?;
    let mut dicts: Vec<&Dictionary> = Vec::new();
    if let Some(d) = direct {
        dicts.push(d);
    }
    for id in ids {
        if let Ok(d) = doc.get_dictionary(id) {
            dicts.push(d);
        }
    }
    for resources in dicts {
        if let Ok(xobj_obj) = resources.get(b"XObject") {
            if let Some(xobj_dict) = deref(doc, xobj_obj).and_then(|o| o.as_dict().ok()) {
                for (name_bytes, value) in xobj_dict.iter() {
                    let name = String::from_utf8_lossy(name_bytes).into_owned();
                    if out.xobjects.contains_key(&name) {
                        continue;
                    }
                    let Some(stream_obj) = deref(doc, value) else { continue };
                    let Ok(stream) = stream_obj.as_stream() else { continue };
                    let subtype = dict_name(&stream.dict, b"Subtype").unwrap_or_default();
                    let width = stream.dict.get(b"Width").and_then(obj_f32).unwrap_or(0.0) as u32;
                    let height = stream.dict.get(b"Height").and_then(obj_f32).unwrap_or(0.0) as u32;
                    let is_image = subtype == "Image";
                    out.xobjects.insert(
                        name.clone(),
                        XObjectInfo {
                            name,
                            subtype,
                            width_px: width,
                            height_px: height,
                            is_image,
                        },
                    );
                }
            }
        }
        if let Ok(gs_obj) = resources.get(b"ExtGState") {
            if let Some(gs_dict) = deref(doc, gs_obj).and_then(|o| o.as_dict().ok()) {
                for (name_bytes, value) in gs_dict.iter() {
                    let name = String::from_utf8_lossy(name_bytes).into_owned();
                    if out.ext_gstates.contains_key(&name) {
                        continue;
                    }
                    if let Some(d) = deref(doc, value).and_then(|o| o.as_dict().ok()) {
                        let ca = d.get(b"ca").and_then(obj_f32).unwrap_or(1.0);
                        out.ext_gstates.insert(name, ca.clamp(0.0, 1.0));
                    }
                }
            }
        }
    }
    Ok(out)
}

pub fn interpret_page_content(
    content: &[u8],
    fonts: &BTreeMap<String, Arc<ParsedFont>>,
    resources: &PageResources,
    page_media_box: &PdfRect,
    next_id: &mut NodeId,
    include_invisible: bool,
) -> Result<PageContent> {
    let operations = tokenize_content(content)?;
    let mut state = GraphicsState::default();
    let mut stack: Vec<GraphicsState> = Vec::new();
    let mut tm = Matrix::IDENTITY;
    let mut tlm = Matrix::IDENTITY;
    let mut glyphs: Vec<GlyphNode> = Vec::new();
    let mut paths: Vec<VectorPath> = Vec::new();
    let mut images: Vec<ImageRegion> = Vec::new();
    let mut text_op_glyphs: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    let mut op_advances: BTreeMap<usize, f32> = BTreeMap::new();

    let mut current_path: Vec<VectorSegment> = Vec::new();
    let mut current_point: Option<Point> = None;
    let mut subpath_start: Option<Point> = None;

    for (op_index, op) in operations.iter().enumerate() {
        match op.operator.as_str() {
            "q" => stack.push(state.clone()),
            "Q" => {
                if let Some(prev) = stack.pop() {
                    state = prev;
                }
            }
            "cm" => {
                if let Some(m) = matrix_from_operands(&op.operands) {
                    state.ctm = m.mul(&state.ctm);
                }
            }
            "BT" => {
                tm = Matrix::IDENTITY;
                tlm = Matrix::IDENTITY;
            }
            "ET" => {}
            "Tf" => {
                if let (Some(name), Some(size)) = (
                    op.operands.first().and_then(|o| o.as_name()),
                    op.operands.get(1).and_then(|o| o.as_f32()),
                ) {
                    state.font_resource = Some(name.to_string());
                    state.font_size = size;
                }
            }
            "Tm" => {
                if let Some(m) = matrix_from_operands(&op.operands) {
                    tm = m;
                    tlm = m;
                }
            }
            "Td" => {
                if let (Some(tx), Some(ty)) = (
                    op.operands.first().and_then(|o| o.as_f32()),
                    op.operands.get(1).and_then(|o| o.as_f32()),
                ) {
                    tlm = Matrix::translate(tx, ty).mul(&tlm);
                    tm = tlm;
                }
            }
            "TD" => {
                if let (Some(tx), Some(ty)) = (
                    op.operands.first().and_then(|o| o.as_f32()),
                    op.operands.get(1).and_then(|o| o.as_f32()),
                ) {
                    state.leading = -ty;
                    tlm = Matrix::translate(tx, ty).mul(&tlm);
                    tm = tlm;
                }
            }
            "T*" => {
                tlm = Matrix::translate(0.0, -state.leading).mul(&tlm);
                tm = tlm;
            }
            "TL" => {
                if let Some(v) = op.operands.first().and_then(|o| o.as_f32()) {
                    state.leading = v;
                }
            }
            "Tc" => {
                if let Some(v) = op.operands.first().and_then(|o| o.as_f32()) {
                    state.char_spacing = v;
                }
            }
            "Tw" => {
                if let Some(v) = op.operands.first().and_then(|o| o.as_f32()) {
                    state.word_spacing = v;
                }
            }
            "Tz" => {
                if let Some(v) = op.operands.first().and_then(|o| o.as_f32()) {
                    state.horizontal_scale = v / 100.0;
                }
            }
            "Ts" => {
                if let Some(v) = op.operands.first().and_then(|o| o.as_f32()) {
                    state.rise = v;
                }
            }
            "Tr" => {
                if let Some(v) = op.operands.first().and_then(|o| o.as_i64()) {
                    state.render_mode = v as i32;
                }
            }
            "Tj" => {
                if let Some(bytes) = op.operands.first().and_then(|o| o.as_bytes()) {
                    let adv = show_string(
                        bytes,
                        op_index,
                        &mut state,
                        &mut tm,
                        fonts,
                        &mut glyphs,
                        &mut text_op_glyphs,
                        include_invisible,
                    );
                    op_advances.insert(op_index, adv);
                }
            }
            "'" => {
                tlm = Matrix::translate(0.0, -state.leading).mul(&tlm);
                tm = tlm;
                if let Some(bytes) = op.operands.first().and_then(|o| o.as_bytes()) {
                    let adv = show_string(
                        bytes,
                        op_index,
                        &mut state,
                        &mut tm,
                        fonts,
                        &mut glyphs,
                        &mut text_op_glyphs,
                        include_invisible,
                    );
                    op_advances.insert(op_index, adv);
                }
            }
            "\"" => {
                if let Some(v) = op.operands.first().and_then(|o| o.as_f32()) {
                    state.word_spacing = v;
                }
                if let Some(v) = op.operands.get(1).and_then(|o| o.as_f32()) {
                    state.char_spacing = v;
                }
                tlm = Matrix::translate(0.0, -state.leading).mul(&tlm);
                tm = tlm;
                if let Some(bytes) = op.operands.get(2).and_then(|o| o.as_bytes()) {
                    let adv = show_string(
                        bytes,
                        op_index,
                        &mut state,
                        &mut tm,
                        fonts,
                        &mut glyphs,
                        &mut text_op_glyphs,
                        include_invisible,
                    );
                    op_advances.insert(op_index, adv);
                }
            }
            "TJ" => {
                if let Some(arr) = op.operands.first().and_then(|o| o.as_array()) {
                    let mut glyph_index = 0usize;
                    let mut total_advance = 0.0f32;
                    for item in arr {
                        match item {
                            Operand::String(bytes) | Operand::HexString(bytes) => {
                                total_advance += show_string_with_index(
                                    bytes,
                                    op_index,
                                    &mut glyph_index,
                                    &mut state,
                                    &mut tm,
                                    fonts,
                                    &mut glyphs,
                                    &mut text_op_glyphs,
                                    include_invisible,
                                );
                            }
                            Operand::Number(n) => {
                                let tx = -(*n) / 1000.0 * state.font_size * state.horizontal_scale;
                                tm = Matrix::translate(tx, 0.0).mul(&tm);
                                total_advance += tx;
                            }
                            Operand::Integer(i) => {
                                let tx = -(*i as f32) / 1000.0 * state.font_size * state.horizontal_scale;
                                tm = Matrix::translate(tx, 0.0).mul(&tm);
                                total_advance += tx;
                            }
                            _ => {}
                        }
                    }
                    op_advances.insert(op_index, total_advance);
                }
            }
            "rg" | "RG" => {
                if let Some(c) = rgb_from_operands(&op.operands) {
                    if op.operator == "rg" {
                        state.fill_color = c;
                    } else {
                        state.stroke_color = c;
                    }
                }
            }
            "g" | "G" => {
                if let Some(v) = op.operands.first().and_then(|o| o.as_f32()) {
                    let c = gray_to_rgba(v);
                    if op.operator == "g" {
                        state.fill_color = c;
                    } else {
                        state.stroke_color = c;
                    }
                }
            }
            "k" | "K" => {
                if let Some(c) = cmyk_from_operands(&op.operands) {
                    if op.operator == "k" {
                        state.fill_color = c;
                    } else {
                        state.stroke_color = c;
                    }
                }
            }
            "sc" | "scn" | "SC" | "SCN" => {
                if let Some(c) = color_from_scn(&op.operands) {
                    if op.operator == "sc" || op.operator == "scn" {
                        state.fill_color = c;
                    } else {
                        state.stroke_color = c;
                    }
                }
            }
            "w" => {
                if let Some(v) = op.operands.first().and_then(|o| o.as_f32()) {
                    state.line_width = v;
                }
            }
            "gs" => {
                if let Some(name) = op.operands.first().and_then(|o| o.as_name()) {
                    if let Some(alpha) = resources.ext_gstates.get(name) {
                        state.opacity = *alpha;
                    }
                }
            }
            "m" => {
                if let (Some(x), Some(y)) = (
                    op.operands.first().and_then(|o| o.as_f32()),
                    op.operands.get(1).and_then(|o| o.as_f32()),
                ) {
                    let p = state.ctm.apply(Point::new(x, y));
                    current_path.push(VectorSegment::MoveTo { x: p.x, y: p.y });
                    current_point = Some(p);
                    subpath_start = Some(p);
                }
            }
            "l" => {
                if let (Some(x), Some(y)) = (
                    op.operands.first().and_then(|o| o.as_f32()),
                    op.operands.get(1).and_then(|o| o.as_f32()),
                ) {
                    let p = state.ctm.apply(Point::new(x, y));
                    current_path.push(VectorSegment::LineTo { x: p.x, y: p.y });
                    current_point = Some(p);
                }
            }
            "c" => {
                if let (Some(x1), Some(y1), Some(x2), Some(y2), Some(x), Some(y)) = (
                    op.operands.first().and_then(|o| o.as_f32()),
                    op.operands.get(1).and_then(|o| o.as_f32()),
                    op.operands.get(2).and_then(|o| o.as_f32()),
                    op.operands.get(3).and_then(|o| o.as_f32()),
                    op.operands.get(4).and_then(|o| o.as_f32()),
                    op.operands.get(5).and_then(|o| o.as_f32()),
                ) {
                    let p1 = state.ctm.apply(Point::new(x1, y1));
                    let p2 = state.ctm.apply(Point::new(x2, y2));
                    let p = state.ctm.apply(Point::new(x, y));
                    current_path.push(VectorSegment::CurveTo {
                        x1: p1.x,
                        y1: p1.y,
                        x2: p2.x,
                        y2: p2.y,
                        x: p.x,
                        y: p.y,
                    });
                    current_point = Some(p);
                }
            }
            "v" | "y" => {
                if let (Some(x2), Some(y2), Some(x), Some(y)) = (
                    op.operands.first().and_then(|o| o.as_f32()),
                    op.operands.get(1).and_then(|o| o.as_f32()),
                    op.operands.get(2).and_then(|o| o.as_f32()),
                    op.operands.get(3).and_then(|o| o.as_f32()),
                ) {
                    let p2 = state.ctm.apply(Point::new(x2, y2));
                    let p = state.ctm.apply(Point::new(x, y));
                    let p1 = if op.operator == "v" {
                        current_point.unwrap_or(p)
                    } else {
                        p2
                    };
                    current_path.push(VectorSegment::CurveTo {
                        x1: p1.x,
                        y1: p1.y,
                        x2: p2.x,
                        y2: p2.y,
                        x: p.x,
                        y: p.y,
                    });
                    current_point = Some(p);
                }
            }
            "h" => {
                current_path.push(VectorSegment::Close);
                current_point = subpath_start;
            }
            "re" => {
                if let (Some(x), Some(y), Some(w), Some(h)) = (
                    op.operands.first().and_then(|o| o.as_f32()),
                    op.operands.get(1).and_then(|o| o.as_f32()),
                    op.operands.get(2).and_then(|o| o.as_f32()),
                    op.operands.get(3).and_then(|o| o.as_f32()),
                ) {
                    let corners = [
                        Point::new(x, y),
                        Point::new(x + w, y),
                        Point::new(x + w, y + h),
                        Point::new(x, y + h),
                    ];
                    let pts: Vec<Point> = corners.iter().map(|p| state.ctm.apply(*p)).collect();
                    current_path.push(VectorSegment::MoveTo { x: pts[0].x, y: pts[0].y });
                    for p in &pts[1..] {
                        current_path.push(VectorSegment::LineTo { x: p.x, y: p.y });
                    }
                    current_path.push(VectorSegment::Close);
                    current_point = Some(pts[0]);
                    subpath_start = Some(pts[0]);
                }
            }
            "S" | "s" | "f" | "F" | "f*" | "B" | "B*" | "b" | "b*" => {
                if op.operator == "s" || op.operator == "b" || op.operator == "b*" {
                    current_path.push(VectorSegment::Close);
                }
                if !current_path.is_empty() {
                    let is_stroke = matches!(op.operator.as_str(), "S" | "s" | "B" | "B*" | "b" | "b*");
                    let bbox = segments_bbox(&current_path);
                    let scale = state.ctm.scale_factor().max(0.01);
                    paths.push(VectorPath {
                        id: *next_id,
                        bbox,
                        segments: std::mem::take(&mut current_path),
                        stroke_width: state.line_width * scale,
                        color_rgba: if is_stroke { state.stroke_color } else { state.fill_color },
                        is_stroke,
                    });
                    *next_id += 1;
                } else {
                    current_path.clear();
                }
                current_point = None;
                subpath_start = None;
            }
            "n" => {
                current_path.clear();
                current_point = None;
                subpath_start = None;
            }
            "Do" => {
                if let Some(name) = op.operands.first().and_then(|o| o.as_name()) {
                    if let Some(info) = resources.xobjects.get(name) {
                        if info.is_image {
                            let bbox = state.ctm.transform_rect(&PdfRect::new(0.0, 0.0, 1.0, 1.0));
                            let is_full_page = bbox.area() >= page_media_box.area() * 0.7;
                            images.push(ImageRegion {
                                id: *next_id,
                                bbox,
                                resource_name: name.to_string(),
                                width_px: info.width_px,
                                height_px: info.height_px,
                                is_full_page,
                                transform: state.ctm,
                            });
                            *next_id += 1;
                        }
                    }
                }
            }
            _ => {}
        }
    }

    Ok(PageContent {
        operations,
        glyphs,
        paths,
        images,
        text_op_glyphs,
        op_advances,
    })
}

fn show_string(
    bytes: &[u8],
    op_index: usize,
    state: &mut GraphicsState,
    tm: &mut Matrix,
    fonts: &BTreeMap<String, Arc<ParsedFont>>,
    glyphs: &mut Vec<GlyphNode>,
    text_op_glyphs: &mut BTreeMap<usize, Vec<usize>>,
    include_invisible: bool,
) -> f32 {
    let mut glyph_index = 0usize;
    show_string_with_index(
        bytes,
        op_index,
        &mut glyph_index,
        state,
        tm,
        fonts,
        glyphs,
        text_op_glyphs,
        include_invisible,
    )
}

#[allow(clippy::too_many_arguments)]
fn show_string_with_index(
    bytes: &[u8],
    op_index: usize,
    glyph_index: &mut usize,
    state: &mut GraphicsState,
    tm: &mut Matrix,
    fonts: &BTreeMap<String, Arc<ParsedFont>>,
    glyphs: &mut Vec<GlyphNode>,
    text_op_glyphs: &mut BTreeMap<usize, Vec<usize>>,
    include_invisible: bool,
) -> f32 {
    let font_resource = state.font_resource.clone().unwrap_or_default();
    let font = fonts.get(&font_resource);
    let decoded = if let Some(font) = font {
        font.decode_string(bytes)
    } else {
        bytes
            .iter()
            .map(|&b| super::fonts::DecodedGlyph {
                code: vec![b],
                unicode: (b as char).to_string(),
                width_1000: 500.0,
                is_space: b == 32,
            })
            .collect()
    };

    let font_size = state.font_size;
    let h_scale = state.horizontal_scale;
    let ascent = font.map(|f| f.ascent_ratio).unwrap_or(0.88);
    let descent = font.map(|f| f.descent_ratio).unwrap_or(-0.22);
    let font_id = font.map(|f| f.meta.font_id.clone()).unwrap_or_else(|| "unknown".to_string());
    let base_trm = tm.mul(&state.ctm);
    let x_axis = base_trm.apply_vector(1.0, 0.0);
    let y_axis = base_trm.apply_vector(0.0, 1.0);
    let x_scale = (x_axis.x * x_axis.x + x_axis.y * x_axis.y).sqrt();
    let y_scale = (y_axis.x * y_axis.x + y_axis.y * y_axis.y).sqrt();
    let effective_font_size = font_size * (x_scale * y_scale).sqrt();
    let rotation = base_trm.rotation_deg();
    let mut total_advance = 0.0f32;

    for g in decoded {
        let visual_advance = g.width_1000 / 1000.0 * font_size * h_scale;
        let tx = visual_advance + state.char_spacing + if g.is_space { state.word_spacing } else { 0.0 };
        let trm = tm.mul(&state.ctm);
        let origin = trm.apply(Point::new(0.0, state.rise));
        let corners = [
            Point::new(0.0, descent * font_size + state.rise),
            Point::new(visual_advance, descent * font_size + state.rise),
            Point::new(visual_advance, ascent * font_size + state.rise),
            Point::new(0.0, ascent * font_size + state.rise),
        ];
        let pts: Vec<Point> = corners.iter().map(|p| trm.apply(*p)).collect();
        let bbox = PdfRect::from_points(&pts);
        let advance_vec = trm.apply_vector(tx, 0.0);
        let advance = (advance_vec.x * advance_vec.x + advance_vec.y * advance_vec.y).sqrt();

        // Invisible text (render mode 3/7) is typically an OCR layer; skip visual glyphs.
        if include_invisible || (state.render_mode != 3 && state.render_mode != 7) {
            let idx = glyphs.len();
            glyphs.push(GlyphNode {
                text: g.unicode,
                bbox,
                origin_x: origin.x,
                origin_y: origin.y,
                advance,
                font_id: font_id.clone(),
                font_resource: font_resource.clone(),
                font_size_pt: effective_font_size,
                color_rgba: state.fill_color,
                raw_code: g.code,
                op_index,
                glyph_index: *glyph_index,
                is_space: g.is_space,
                rotation_deg: rotation,
                opacity: state.opacity,
                horizontal_scale: h_scale,
            });
            text_op_glyphs.entry(op_index).or_default().push(idx);
        }
        *glyph_index += 1;
        total_advance += tx;
        *tm = Matrix::translate(tx, 0.0).mul(&*tm);
    }
    total_advance
}

fn matrix_from_operands(ops: &[Operand]) -> Option<Matrix> {
    if ops.len() < 6 {
        return None;
    }
    Some(Matrix::new(
        ops[0].as_f32()?,
        ops[1].as_f32()?,
        ops[2].as_f32()?,
        ops[3].as_f32()?,
        ops[4].as_f32()?,
        ops[5].as_f32()?,
    ))
}

fn rgb_from_operands(ops: &[Operand]) -> Option<[u8; 4]> {
    if ops.len() < 3 {
        return None;
    }
    let r = (ops[0].as_f32()?.clamp(0.0, 1.0) * 255.0).round() as u8;
    let g = (ops[1].as_f32()?.clamp(0.0, 1.0) * 255.0).round() as u8;
    let b = (ops[2].as_f32()?.clamp(0.0, 1.0) * 255.0).round() as u8;
    Some([r, g, b, 255])
}

fn gray_to_rgba(v: f32) -> [u8; 4] {
    let g = (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    [g, g, g, 255]
}

fn cmyk_from_operands(ops: &[Operand]) -> Option<[u8; 4]> {
    if ops.len() < 4 {
        return None;
    }
    let c = ops[0].as_f32()?.clamp(0.0, 1.0);
    let m = ops[1].as_f32()?.clamp(0.0, 1.0);
    let y = ops[2].as_f32()?.clamp(0.0, 1.0);
    let k = ops[3].as_f32()?.clamp(0.0, 1.0);
    Some([
        ((1.0 - c) * (1.0 - k) * 255.0).round() as u8,
        ((1.0 - m) * (1.0 - k) * 255.0).round() as u8,
        ((1.0 - y) * (1.0 - k) * 255.0).round() as u8,
        255,
    ])
}

fn color_from_scn(ops: &[Operand]) -> Option<[u8; 4]> {
    let nums: Vec<f32> = ops.iter().filter_map(|o| o.as_f32()).collect();
    match nums.len() {
        1 => Some(gray_to_rgba(nums[0])),
        3 => Some([
            (nums[0].clamp(0.0, 1.0) * 255.0).round() as u8,
            (nums[1].clamp(0.0, 1.0) * 255.0).round() as u8,
            (nums[2].clamp(0.0, 1.0) * 255.0).round() as u8,
            255,
        ]),
        4 => cmyk_from_operands(ops),
        _ => None,
    }
}

fn segments_bbox(segments: &[VectorSegment]) -> PdfRect {
    let mut pts = Vec::new();
    for seg in segments {
        match seg {
            VectorSegment::MoveTo { x, y } | VectorSegment::LineTo { x, y } => {
                pts.push(Point::new(*x, *y));
            }
            VectorSegment::CurveTo { x1, y1, x2, y2, x, y } => {
                pts.push(Point::new(*x1, *y1));
                pts.push(Point::new(*x2, *y2));
                pts.push(Point::new(*x, *y));
            }
            VectorSegment::Rect { x, y, w, h } => {
                pts.push(Point::new(*x, *y));
                pts.push(Point::new(x + w, y + h));
            }
            VectorSegment::Close => {}
        }
    }
    PdfRect::from_points(&pts)
}

/// Extract image XObject bytes for a page (used by the scanned-page pipeline).
pub fn extract_page_image(doc: &Document, page_id: ObjectId) -> Option<(Vec<u8>, u32, u32, String)> {
    let images = doc.get_page_images(page_id).ok()?;
    let mut best: Option<(Vec<u8>, u32, u32, String)> = None;
    for img in images {
        let bytes = img
            .origin_dict
            .get(b"Filter")
            .ok()
            .and_then(|f| match f {
                Object::Name(n) => Some(String::from_utf8_lossy(n).into_owned()),
                _ => None,
            })
            .unwrap_or_default();
        let candidate = (img.content.to_vec(), img.width as u32, img.height as u32, bytes);
        if best
            .as_ref()
            .map(|b| (candidate.1 as u64 * candidate.2 as u64) > (b.1 as u64 * b.2 as u64))
            .unwrap_or(true)
        {
            best = Some(candidate);
        }
    }
    best
}

/// Decode a PDF image XObject into RGB8 pixels. Supports DCTDecode (JPEG), FlateDecode raw RGB/Gray.
pub fn decode_page_image(
    doc: &Document,
    page_id: ObjectId,
) -> Result<Option<(Vec<u8>, u32, u32)>> {
    let images = doc
        .get_page_images(page_id)
        .map_err(|e| PdfDecompError::Pdf(format!("get_page_images: {e}")))?;
    let Some(img) = images
        .into_iter()
        .max_by_key(|i| (i.width as u64) * (i.height as u64))
    else {
        return Ok(None);
    };
    let width = img.width as u32;
    let height = img.height as u32;
    let filters = img.filters.clone().unwrap_or_default();
    let raw = img.content;
    if filters.iter().any(|f| f == "DCTDecode") {
        let decoded = image::load_from_memory_with_format(raw, image::ImageFormat::Jpeg)
            .map_err(|e| PdfDecompError::Scanner(format!("JPEG decode: {e}")))?
            .to_rgb8();
        return Ok(Some((decoded.into_raw(), width, height)));
    }
    if filters.iter().any(|f| f == "FlateDecode") {
        let mut decompressed = Vec::new();
        flate2::read::ZlibDecoder::new(raw)
            .read_to_end(&mut decompressed)
            .map_err(|e| PdfDecompError::Scanner(format!("Flate decode: {e}")))?;
        let color_space = img.color_space.as_deref().unwrap_or("DeviceRGB");
        let bpc = img.bits_per_component.unwrap_or(8);
        if bpc == 8 && color_space == "DeviceRGB" && decompressed.len() >= (width * height * 3) as usize {
            return Ok(Some((decompressed[..(width * height * 3) as usize].to_vec(), width, height)));
        }
        if bpc == 8 && color_space == "DeviceGray" && decompressed.len() >= (width * height) as usize {
            let mut rgb = Vec::with_capacity((width * height * 3) as usize);
            for &g in &decompressed[..(width * height) as usize] {
                rgb.extend_from_slice(&[g, g, g]);
            }
            return Ok(Some((rgb, width, height)));
        }
    }
    // Last resort: try decoding as an image file.
    if let Ok(decoded) = image::load_from_memory(raw) {
        let rgb = decoded.to_rgb8();
        return Ok(Some((rgb.into_raw(), width, height)));
    }
    Err(PdfDecompError::Scanner(format!(
        "unsupported image encoding: filters={filters:?}"
    )))
}

use std::io::Read;
