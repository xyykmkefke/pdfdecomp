pub mod content_writer;
pub mod incremental;
pub mod ocr_layer;

use std::collections::{BTreeMap, HashMap, HashSet};
#[cfg(target_arch = "wasm32")]
fn now_ms() -> f64 {
    js_sys::Date::now()
}

#[cfg(not(target_arch = "wasm32"))]
fn now_ms() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64() * 1000.0)
        .unwrap_or(0.0)
}

use crate::error::{PdfDecompError, Result};
use crate::font::{
    average_advance_1000, compute_tz_scale, fallback_font, family_name_from_bytes,
    is_serif_font_name, subset_font, ttf_advance_1000, ttf_has_char, ttf_metrics_1000,
};
use crate::ir::{
    BlockKind, DocumentIR, GlyphNode, IncrementalPatchRecord, LayoutRegion, Matrix, NodeId,
    SemanticBlock,
};
use crate::parser::tokenizer::{tokenize_content, Operation};
use crate::reflow::{reflow_text, solve_gaps, ReflowInput, ReflowResult};

use self::content_writer::{
    emit_advance_op, emit_original_glyph, emit_reflowed_block, FallbackEncoder, GlyphEncoder,
};
use self::incremental::{apply_incremental, NewFontSpec};

const MIN_GAP_PT: f32 = 2.0;

#[derive(Debug, Clone)]
pub struct PatchOptions {
    pub preserve_layout: bool,
    pub allow_fallback: bool,
    pub refresh_ir: bool,
    pub allow_overflow_shift: bool,
}

impl Default for PatchOptions {
    fn default() -> Self {
        Self {
            preserve_layout: true,
            allow_fallback: true,
            refresh_ir: true,
            allow_overflow_shift: false,
        }
    }
}

#[derive(Debug, Clone)]
pub struct PatchOutcome {
    pub output_bytes: Vec<u8>,
    pub record: IncrementalPatchRecord,
    pub reflow: ReflowResult,
    pub fallback_font_used: bool,
    pub tz_scale: f32,
    pub shifted_blocks: Vec<NodeId>,
    pub gap_adjustments: Vec<f32>,
    pub font_scale: f32,
    pub overflow_tier: u8,
    pub overflow_pt: f32,
}

/// Surgically replace a semantic block's text, reflow it inside its hard clip
/// bounds, compress sibling gaps with Cassowary, redact old text operators and
/// append an incremental PDF update.
pub fn fluid_replace_text(
    ir: &mut DocumentIR,
    block_id: NodeId,
    new_text: &str,
    options: &PatchOptions,
) -> Result<PatchOutcome> {
    if ir.encrypted {
        return Err(PdfDecompError::Encrypted);
    }
    let (page_index, block) = ir
        .find_block(block_id)
        .ok_or(PdfDecompError::BlockNotFound(block_id))?;
    if !block.is_editable {
        return Err(PdfDecompError::NotEditable(
            block_id,
            "block is not editable (scanned, equation, watermark, or unsupported encoding)".into(),
        ));
    }
    let page = ir
        .page(page_index)
        .ok_or(PdfDecompError::PageNotFound(page_index))?;
    let region = page
        .layout_regions
        .iter()
        .find(|r| r.blocks.iter().any(|b| b.id == block_id))
        .ok_or_else(|| PdfDecompError::Patch(format!("region for block {block_id} not found")))?;

    // 1. Choose the layout/encoding font.
    let orig_meta = ir.find_font(&block.style_profile.primary_font_id);
    let orig_covers = orig_meta
        .map(|m| {
            !m.font_bytes.is_empty()
                && new_text
                    .chars()
                    .filter(|c| !c.is_whitespace())
                    .all(|ch| m.unicode_to_code.contains_key(&ch) && ttf_has_char(&m.font_bytes, ch))
        })
        .unwrap_or(false);

    let serif = is_serif_font_name(&block.style_profile.font_name);
    let fallback = fallback_font(serif);
    let (layout_bytes, layout_family, fallback_font_used, tz_scale) = if orig_covers {
        let meta = orig_meta.unwrap();
        let family = family_name_from_bytes(&meta.font_bytes)
            .unwrap_or_else(|| block.style_profile.font_name.clone());
        (meta.font_bytes.clone(), family, false, 100.0)
    } else {
        if !options.allow_fallback {
            return Err(PdfDecompError::Font(
                "original font lacks required glyphs and fallback is disabled".into(),
            ));
        }
        let orig_avg = block.style_profile.avg_glyph_width_ratio * 1000.0;
        let fb_avg = average_advance_1000(&fallback.bytes, new_text);
        let tz = compute_tz_scale(orig_avg, fb_avg);
        (fallback.bytes.clone(), fallback.family.clone(), true, tz)
    };

    // 2. Reflow inside the region's hard clip width, anchored at the block's left edge.
    // Tier 2: if the block grows too much for sibling gap compression, retry with
    // font/line-height scales from 100% down to 92%. Tier 3 (allow_overflow_shift)
    // keeps the 92% layout and pushes siblings below the region floor.
    let max_width = (region.hard_clip_bounds.x1 - block.bbox.x0).max(1.0);
    let timing = std::env::var("PDFDECOMP_TIMING").is_ok();
    let old_height = block.bbox.height();
    let mut chosen: Option<(ReflowResult, f32, VerticalSolution)> = None;
    let mut last_overflow = 0.0f32;
    let scales: &[f32] = if options.preserve_layout {
        &[1.0, 0.98, 0.96, 0.94, 0.92]
    } else {
        &[1.0]
    };
    for &scale in scales {
        let reflow_input = ReflowInput {
            text: new_text.to_string(),
            max_width,
            max_height: None,
            font_size_pt: block.style_profile.font_size_pt * scale,
            line_height_pt: block.style_profile.line_height_pt * scale,
            letter_spacing_pt: block.style_profile.letter_spacing_pt,
            word_spacing_pt: block.style_profile.word_spacing_pt,
            align: block.style_profile.text_align,
            font_family: layout_family.clone(),
            font_bytes: layout_bytes.clone(),
        };
        let t_reflow = now_ms();
        let reflow = reflow_text(&reflow_input)?;
        if timing {
            eprintln!("[timing] reflow scale {:.2}: {:.2}ms", scale, now_ms() - t_reflow);
        }
        if reflow.width > max_width + 0.5 {
            return Err(PdfDecompError::Reflow(format!(
                "reflow width {:.2} exceeds hard clip width {:.2}",
                reflow.width, max_width
            )));
        }
        if !options.preserve_layout {
            let new_bottom = block.bbox.y1 - reflow.height;
            if new_bottom < region.hard_clip_bounds.y0 - 0.5 {
                return Err(PdfDecompError::Reflow(
                    "reflowed block crosses the region's hard clip bottom".into(),
                ));
            }
            chosen = Some((reflow, scale, VerticalSolution::default()));
            break;
        }
        let delta_h = reflow.height - old_height;
        let sol = solve_vertical_layout(block, region, block_id, delta_h, options)?;
        last_overflow = sol.overflow;
        if sol.overflow <= 0.5 {
            chosen = Some((reflow, scale, sol));
            break;
        }
        if options.allow_overflow_shift && (scale - 0.92).abs() < 1e-6 {
            chosen = Some((reflow, scale, sol));
            break;
        }
    }
    let (reflow, font_scale, vertical) = match chosen {
        Some(v) => v,
        None => {
            return Err(PdfDecompError::Reflow(format!(
                "insufficient vertical space: overflow {:.1}pt after Tier 2 scaling; allow overflow shift to push siblings down",
                last_overflow
            )));
        }
    };
    let gap_adjustments = vertical.gap_adjustments;
    let shifted_blocks = vertical.shifted_blocks;
    let sibling_shifts = vertical.sibling_shifts;
    let overflow_tier = if vertical.overflow > 0.5 {
        3
    } else if font_scale < 0.999 {
        2
    } else {
        1
    };
    let overflow_pt = vertical.overflow;

    // 4. Redact old text operators and re-emit shifted/partial glyphs.
    let operations = tokenize_content(&page.content_bytes)?;
    let glyph_map: HashMap<(usize, usize), usize> = page
        .all_glyphs
        .iter()
        .enumerate()
        .map(|(idx, g)| ((g.op_index, g.glyph_index), idx))
        .collect();
    let mut remove_glyph_indices: HashSet<usize> = HashSet::new();
    for line in &block.lines {
        for g in &line.glyphs {
            if let Some(&idx) = glyph_map.get(&(g.op_index, g.glyph_index)) {
                remove_glyph_indices.insert(idx);
            }
        }
    }
    let mut reemit: Vec<(GlyphNode, f32)> = Vec::new();
    for (sib_id, shift) in &sibling_shifts {
        if let Some((_, sib)) = ir.find_block(*sib_id) {
            for line in &sib.lines {
                for g in &line.glyphs {
                    if let Some(&idx) = glyph_map.get(&(g.op_index, g.glyph_index)) {
                        remove_glyph_indices.insert(idx);
                    }
                    if !g.is_space {
                        reemit.push((g.clone(), *shift));
                    }
                }
            }
        }
    }
    let first_target_op = block
        .lines
        .iter()
        .flat_map(|l| l.glyphs.iter())
        .map(|g| g.op_index)
        .min();
    let t_redact = now_ms();
    let (redacted, insert_offset, insert_ctm, final_ctm) = redact_content(
        &page.content_bytes,
        &operations,
        &page.all_glyphs,
        &page.op_advances,
        &remove_glyph_indices,
        &mut reemit,
        first_target_op,
    )?;
    if timing {
        eprintln!("[timing] redact: {:.2}ms", now_ms() - t_redact);
    }

    // 5. Build encoders for new text.
    let original_tz = median_f32(
        block
            .lines
            .iter()
            .flat_map(|l| l.glyphs.iter())
            .map(|g| g.horizontal_scale * 100.0),
    )
    .unwrap_or(100.0);
    let original_encoder = orig_meta.map(|m| {
        let unicode_to_code = if m.font_bytes.is_empty() {
            m.unicode_to_code.clone()
        } else {
            let face = ttf_parser::Face::parse(&m.font_bytes, 0).ok();
            m.unicode_to_code
                .iter()
                .filter(|(ch, _)| {
                    face.as_ref()
                        .and_then(|f| f.glyph_index(**ch))
                        .is_some()
                })
                .map(|(ch, code)| (*ch, code.clone()))
                .collect()
        };
        GlyphEncoder {
            resource_name: block.style_profile.font_resource.clone(),
            unicode_to_code,
            tz: original_tz,
        }
    });
    let missing_chars: String = new_text
        .chars()
        .filter(|ch| !ch.is_whitespace())
        .filter(|ch| {
            original_encoder
                .as_ref()
                .map(|e| !e.unicode_to_code.contains_key(ch))
                .unwrap_or(true)
        })
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    let (fallback_encoder, new_font_spec) = if missing_chars.is_empty() {
        (None, None)
    } else {
        let t_subset = now_ms();
        let subset = subset_font(&fallback.bytes, &missing_chars)?;
        if timing {
            eprintln!("[timing] subset_font: {:.2}ms", now_ms() - t_subset);
        }
        if !subset.missing.is_empty() {
            let missing: String = subset.missing.iter().collect();
            return Err(PdfDecompError::Font(format!(
                "fallback font lacks glyphs: {missing}"
            )));
        }
        let resource_name = unique_font_resource(ir, "PDFDF1");
        let base_font = if serif {
            "PDFDecompFallbackSerif".to_string()
        } else {
            "PDFDecompFallbackSans".to_string()
        };
        let max_gid = subset.char_to_gid.values().copied().max().unwrap_or(0);
        let mut widths = vec![1000.0f32; max_gid as usize + 1];
        for (ch, gid) in &subset.char_to_gid {
            widths[*gid as usize] = ttf_advance_1000(&fallback.bytes, *ch).unwrap_or(500.0);
        }
        let (ascent, descent, cap_height, bbox) =
            ttf_metrics_1000(&fallback.bytes).unwrap_or((880.0, -220.0, 700.0, [-1000.0, -300.0, 3000.0, 1100.0]));
        let spec = NewFontSpec {
            resource_name: resource_name.clone(),
            base_font,
            subset_bytes: subset.bytes.clone(),
            char_to_gid: subset.char_to_gid.clone(),
            widths_1000: widths,
            ascent,
            descent,
            cap_height,
            bbox,
        };
        (
            Some(FallbackEncoder {
                resource_name,
                char_to_gid: subset.char_to_gid,
                tz: tz_scale,
            }),
            Some(spec),
        )
    };

    let mut emit_block = block.clone();
    emit_block.style_profile.font_size_pt *= font_scale;
    emit_block.style_profile.line_height_pt *= font_scale;
    let new_text_ops = emit_reflowed_block(
        &emit_block,
        &reflow,
        original_encoder.as_ref(),
        fallback_encoder.as_ref(),
    )
    .map_err(PdfDecompError::Font)?;

    // 6. Assemble the new content stream. New text is inserted at the first
    // removed operator so text-extraction order stays logical.
    let mut new_content = redacted;
    let wrapped_new_text = wrap_with_inverse_ctm(&new_text_ops, &insert_ctm.unwrap_or(Matrix::IDENTITY));
    if let Some(offset) = insert_offset {
        let offset = offset.min(new_content.len());
        let mut insertion = String::new();
        if offset > 0 && !new_content[..offset].ends_with('\n') {
            insertion.push('\n');
        }
        insertion.push_str(&wrapped_new_text);
        new_content.insert_str(offset, &insertion);
    } else {
        if !new_content.ends_with('\n') {
            new_content.push('\n');
        }
        new_content.push_str(&wrapped_new_text);
    }
    if !new_content.ends_with('\n') {
        new_content.push('\n');
    }
    if !reemit.is_empty() {
        let mut reemit_ops = String::new();
        for (g, dy) in &reemit {
            reemit_ops.push_str(&emit_original_glyph(g, *dy));
        }
        new_content.push_str(&wrap_with_inverse_ctm(&reemit_ops, &final_ctm));
    }

    // 7. Incremental write-back.
    let old_len = ir.source_bytes.len();
    let t_inc = now_ms();
    let output_bytes = apply_incremental(ir, page_index, new_content.as_bytes(), new_font_spec.as_ref())?;
    if timing {
        eprintln!("[timing] incremental: {:.2}ms", now_ms() - t_inc);
    }
    let timestamp_ms = now_ms() as u64;
    let record = IncrementalPatchRecord {
        patch_id: ir.next_node_id,
        page_index,
        block_id,
        old_text: block.text(),
        new_text: new_text.to_string(),
        timestamp_ms,
        byte_offset: old_len,
        byte_len: output_bytes.len().saturating_sub(old_len),
        fallback_font_used,
        tz_scale,
        line_count_before: block.lines.len() as u32,
        line_count_after: reflow.line_count as u32,
        gap_adjustments: gap_adjustments.clone(),
    };

    if options.refresh_ir {
        let old_history = ir.patch_history.clone();
        let old_next = ir.next_node_id;
        let mut fresh = crate::parser::parse_document(&output_bytes)?;
        fresh.patch_history = old_history;
        fresh.patch_history.push(record.clone());
        fresh.next_node_id = fresh.next_node_id.max(old_next + 1);
        *ir = fresh;
    } else {
        ir.patch_history.push(record.clone());
        ir.source_bytes = output_bytes.clone();
        ir.source_bytes_len = output_bytes.len();
    }

    Ok(PatchOutcome {
        output_bytes,
        record,
        reflow,
        fallback_font_used,
        tz_scale,
        shifted_blocks,
        gap_adjustments,
        font_scale,
        overflow_tier,
        overflow_pt,
    })
}

#[derive(Debug, Clone, Default)]
struct VerticalSolution {
    gap_adjustments: Vec<f32>,
    sibling_shifts: Vec<(NodeId, f32)>,
    shifted_blocks: Vec<NodeId>,
    overflow: f32,
}

fn solve_vertical_layout(
    block: &SemanticBlock,
    region: &LayoutRegion,
    block_id: NodeId,
    delta_h: f32,
    options: &PatchOptions,
) -> Result<VerticalSolution> {
    if !options.preserve_layout || delta_h <= 0.0 {
        return Ok(VerticalSolution::default());
    }
    let mut sorted_blocks: Vec<&SemanticBlock> = region.blocks.iter().collect();
    sorted_blocks.sort_by(|a, b| {
        b.bbox
            .y1
            .partial_cmp(&a.bbox.y1)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let target_pos = sorted_blocks
        .iter()
        .position(|b| b.id == block_id)
        .ok_or_else(|| PdfDecompError::Patch("target block missing from region".into()))?;
    let mut siblings: Vec<&SemanticBlock> = Vec::new();
    let mut bottom_boundary = region.hard_clip_bounds.y0;
    for sib in &sorted_blocks[target_pos + 1..] {
        if sib.kind == BlockKind::Footnote {
            bottom_boundary = sib.bbox.y1;
            break;
        }
        siblings.push(sib);
    }
    let mut gaps: Vec<f32> = Vec::new();
    if siblings.is_empty() {
        gaps.push((block.bbox.y0 - bottom_boundary).max(0.0));
    } else {
        gaps.push((block.bbox.y0 - siblings[0].bbox.y1).max(0.0));
        for pair in siblings.windows(2) {
            gaps.push((pair[0].bbox.y0 - pair[1].bbox.y1).max(0.0));
        }
        gaps.push((siblings.last().unwrap().bbox.y0 - bottom_boundary).max(0.0));
    }
    if gaps[0] >= delta_h + MIN_GAP_PT {
        return Ok(VerticalSolution {
            gap_adjustments: vec![gaps[0] - delta_h],
            ..Default::default()
        });
    }
    let sol = solve_gaps(&gaps, MIN_GAP_PT, delta_h)?;
    if sol.overflow > 0.5 && !options.allow_overflow_shift {
        return Ok(VerticalSolution {
            overflow: sol.overflow,
            ..Default::default()
        });
    }
    let mut cumulative = 0.0f32;
    let mut sibling_shifts = Vec::new();
    let mut shifted_blocks = Vec::new();
    for (i, sib) in siblings.iter().enumerate() {
        let compression = gaps[i] - sol.gaps[i];
        cumulative += compression;
        let shift = -delta_h + cumulative;
        sibling_shifts.push((sib.id, shift));
        shifted_blocks.push(sib.id);
    }
    Ok(VerticalSolution {
        gap_adjustments: sol.gaps,
        sibling_shifts,
        shifted_blocks,
        overflow: sol.overflow,
    })
}

/// Reflow a block without writing a PDF. Used by the live DOM editing overlay
/// to preview line breaks and height changes on every keystroke.
pub fn preview_reflow(ir: &DocumentIR, block_id: NodeId, new_text: &str) -> Result<ReflowResult> {
    let (page_index, block) = ir
        .find_block(block_id)
        .map(|(p, b)| (p, b.clone()))
        .ok_or(PdfDecompError::BlockNotFound(block_id))?;
    let page = ir
        .page(page_index)
        .ok_or(PdfDecompError::PageNotFound(page_index))?;
    let region = page
        .layout_regions
        .iter()
        .find(|r| r.blocks.iter().any(|b| b.id == block_id))
        .ok_or_else(|| PdfDecompError::Patch(format!("region for block {block_id} not found")))?;
    let orig_meta = ir.find_font(&block.style_profile.primary_font_id);
    let orig_covers = orig_meta
        .map(|m| {
            !m.font_bytes.is_empty()
                && new_text
                    .chars()
                    .filter(|c| !c.is_whitespace())
                    .all(|ch| m.unicode_to_code.contains_key(&ch) && ttf_has_char(&m.font_bytes, ch))
        })
        .unwrap_or(false);
    let (font_bytes, font_family) = if orig_covers {
        let m = orig_meta.unwrap();
        let family = family_name_from_bytes(&m.font_bytes)
            .unwrap_or_else(|| block.style_profile.font_name.clone());
        (m.font_bytes.clone(), family)
    } else {
        let fb = fallback_font(is_serif_font_name(&block.style_profile.font_name));
        (fb.bytes.clone(), fb.family.clone())
    };
    let input = ReflowInput {
        text: new_text.to_string(),
        max_width: (region.hard_clip_bounds.x1 - block.bbox.x0).max(1.0),
        max_height: None,
        font_size_pt: block.style_profile.font_size_pt,
        line_height_pt: block.style_profile.line_height_pt,
        letter_spacing_pt: block.style_profile.letter_spacing_pt,
        word_spacing_pt: block.style_profile.word_spacing_pt,
        align: block.style_profile.text_align,
        font_family,
        font_bytes,
    };
    reflow_text(&input)
}

pub(crate) fn unique_font_resource(ir: &DocumentIR, base: &str) -> String {
    if !ir.font_registry.iter().any(|f| f.resource_name == base) {
        return base.to_string();
    }
    for i in 2..1000 {
        let candidate = format!("{base}_{i}");
        if !ir.font_registry.iter().any(|f| f.resource_name == candidate) {
            return candidate;
        }
    }
    format!("{base}_x")
}

fn median_f32(values: impl IntoIterator<Item = f32>) -> Option<f32> {
    let mut v: Vec<f32> = values.into_iter().filter(|x| x.is_finite()).collect();
    if v.is_empty() {
        return None;
    }
    v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    Some(v[v.len() / 2])
}

/// Remove text-showing operators whose glyphs belong to the edited block(s),
/// preserving the text matrix with advance-only TJ operations and re-emitting
/// partially removed operators' surviving glyphs at their original positions.
fn redact_content(
    content: &[u8],
    operations: &[Operation],
    all_glyphs: &[GlyphNode],
    op_advances: &BTreeMap<usize, f32>,
    remove_glyph_indices: &HashSet<usize>,
    reemit: &mut Vec<(GlyphNode, f32)>,
    insert_at_op: Option<usize>,
) -> Result<(String, Option<usize>, Option<Matrix>, Matrix)> {
    let mut op_glyphs: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (idx, g) in all_glyphs.iter().enumerate() {
        op_glyphs.entry(g.op_index).or_default().push(idx);
    }
    let mut out = String::new();
    let mut cursor = 0usize;
    let mut insert_offset = None;
    let mut insert_ctm = None;
    let mut pending_insert = false;
    let mut ctm = Matrix::IDENTITY;
    let mut ctm_stack: Vec<Matrix> = Vec::new();
    for (op_index, op) in operations.iter().enumerate() {
        if op.start > cursor {
            out.push_str(&String::from_utf8_lossy(&content[cursor..op.start]));
        }
        match op.operator.as_str() {
            "q" => ctm_stack.push(ctm),
            "Q" => ctm = ctm_stack.pop().unwrap_or(Matrix::IDENTITY),
            "cm" => {
                if let Some(m) = matrix_from_ops(&op.operands) {
                    ctm = m.mul(&ctm);
                }
            }
            _ => {}
        }
        let glyphs = op_glyphs.get(&op_index);
        let removed_count = glyphs
            .map(|list| list.iter().filter(|idx| remove_glyph_indices.contains(idx)).count())
            .unwrap_or(0);
        let total = glyphs.map(|l| l.len()).unwrap_or(0);
        let is_text_show = matches!(op.operator.as_str(), "Tj" | "TJ" | "'" | "\"");
        if removed_count == 0 || total == 0 || !is_text_show {
            out.push_str(&String::from_utf8_lossy(&content[op.start..op.end]));
            if pending_insert && op.operator == "ET" {
                insert_offset = Some(out.len());
                insert_ctm = Some(ctm);
                pending_insert = false;
            }
        } else {
            if insert_at_op == Some(op_index) && insert_offset.is_none() && !pending_insert {
                pending_insert = true;
            }
            let first_glyph = glyphs.and_then(|l| l.first()).and_then(|&i| all_glyphs.get(i));
            let font_size = first_glyph.map(|g| g.font_size_pt).unwrap_or(12.0);
            let h_scale = first_glyph.map(|g| g.horizontal_scale).unwrap_or(1.0);
            let advance = op_advances.get(&op_index).copied().unwrap_or(0.0);
            let replacement = emit_advance_op(op, advance, font_size, h_scale);
            if !replacement.is_empty() {
                out.push_str(&replacement);
            }
            if removed_count < total {
                if let Some(list) = glyphs {
                    for &idx in list {
                        if !remove_glyph_indices.contains(&idx) {
                            let g = &all_glyphs[idx];
                            if !g.is_space {
                                reemit.push((g.clone(), 0.0));
                            }
                        }
                    }
                }
            }
        }
        cursor = op.end;
    }
    if cursor < content.len() {
        out.push_str(&String::from_utf8_lossy(&content[cursor..]));
    }
    Ok((out, insert_offset, insert_ctm, ctm))
}

fn matrix_from_ops(ops: &[crate::parser::tokenizer::Operand]) -> Option<Matrix> {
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

fn invert_matrix(m: &Matrix) -> Option<Matrix> {
    let det = m.a * m.d - m.b * m.c;
    if det.abs() < 1e-9 {
        return None;
    }
    Some(Matrix::new(
        m.d / det,
        -m.b / det,
        -m.c / det,
        m.a / det,
        (m.c * m.f - m.d * m.e) / det,
        (m.b * m.e - m.a * m.f) / det,
    ))
}

fn wrap_with_inverse_ctm(ops: &str, ctm: &Matrix) -> String {
    if (ctm.a - 1.0).abs() < 1e-6
        && ctm.b.abs() < 1e-6
        && ctm.c.abs() < 1e-6
        && (ctm.d - 1.0).abs() < 1e-6
        && ctm.e.abs() < 1e-6
        && ctm.f.abs() < 1e-6
    {
        return ops.to_string();
    }
    let Some(inv) = invert_matrix(ctm) else {
        return ops.to_string();
    };
    format!(
        "q {} {} {} {} {} {} cm
{}Q
",
        content_writer::fmt_num(inv.a),
        content_writer::fmt_num(inv.b),
        content_writer::fmt_num(inv.c),
        content_writer::fmt_num(inv.d),
        content_writer::fmt_num(inv.e),
        content_writer::fmt_num(inv.f),
        ops
    )
}
