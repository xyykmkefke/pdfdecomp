use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::{Arc, OnceLock};

use crate::ir::{
    BlockKind, BlockStyleProfile, GlyphNode, ImageRegion, LayoutRegion, NodeId, PdfRect,
    RegionKind, SemanticBlock, TextAlign, TextLine, VectorPath, VectorSegment,
};

use super::fonts::ParsedFont;
use super::tokenizer::Operation;

#[derive(Debug, Clone)]
pub struct PageLayoutResult {
    pub regions: Vec<LayoutRegion>,
    pub body_font_size_pt: f32,
    pub is_scanned_image: bool,
    pub text_glyph_count: u32,
}

#[derive(Debug, Clone)]
struct LineAccum {
    glyphs: Vec<GlyphNode>,
    rot_key: i32,
    baseline: f32,
    x0: f32,
    x1: f32,
    font_size: f32,
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
struct Line {
    glyphs: Vec<GlyphNode>,
    bbox: PdfRect,
    baseline: f32,
    text: String,
    font_size: f32,
    font_id: String,
    color: [u8; 4],
    rotation: f32,
}

#[derive(Debug, Clone)]
struct ColumnGroup {
    lines: Vec<Line>,
    bbox: PdfRect,
    full_width: bool,
}

#[derive(Debug, Clone)]
struct TableGrid {
    bbox: PdfRect,
    xs: Vec<f32>,
    ys: Vec<f32>,
}

#[allow(clippy::too_many_arguments)]
pub fn build_page_layout(
    _page_index: u32,
    media_box: &PdfRect,
    glyphs: &[GlyphNode],
    operations: &[Operation],
    paths: &[VectorPath],
    images: &[ImageRegion],
    fonts: &BTreeMap<String, Arc<ParsedFont>>,
    next_id: &mut NodeId,
) -> PageLayoutResult {
    let text_glyph_count = glyphs.len() as u32;
    let body_font_size = weighted_median_font_size(glyphs).unwrap_or(10.0);
    let is_scanned_image = images.iter().any(|i| i.is_full_page) && text_glyph_count < 30;

    let mut regions: Vec<LayoutRegion> = Vec::new();

    // 1. Detect tables from vector grids and claim glyphs inside them.
    let tables = detect_tables(paths, media_box);
    let mut table_glyph_indices: HashSet<usize> = HashSet::new();
    let mut table_regions: Vec<LayoutRegion> = Vec::new();
    for table in &tables {
        let mut cell_regions: Vec<LayoutRegion> = Vec::new();
        for yi in 0..table.ys.len().saturating_sub(1) {
            for xi in 0..table.xs.len().saturating_sub(1) {
                let cell_rect = PdfRect::new(
                    table.xs[xi],
                    table.ys[yi],
                    table.xs[xi + 1],
                    table.ys[yi + 1],
                );
                if cell_rect.width() < 4.0 || cell_rect.height() < 4.0 {
                    continue;
                }
                let cell_glyphs: Vec<GlyphNode> = glyphs
                    .iter()
                    .enumerate()
                    .filter(|(idx, g)| {
                        !table_glyph_indices.contains(idx)
                            && cell_rect.contains_point(g.bbox.center())
                            && !g.is_space
                    })
                    .map(|(_, g)| g.clone())
                    .collect();
                if cell_glyphs.is_empty() {
                    continue;
                }
                for (idx, g) in glyphs.iter().enumerate() {
                    if cell_rect.contains_point(g.bbox.center()) {
                        table_glyph_indices.insert(idx);
                    }
                }
                let lines = group_glyphs_into_lines(cell_glyphs.iter());
                if lines.is_empty() {
                    continue;
                }
                let block = build_block(
                    &lines,
                    BlockKind::TableCell,
                    &cell_rect,
                    &cell_rect,
                    operations,
                    fonts,
                    body_font_size,
                    false,
                    next_id,
                );
                let region_id = *next_id;
                *next_id += 1;
                cell_regions.push(LayoutRegion {
                    id: region_id,
                    kind: RegionKind::TableCell,
                    bbox: cell_rect,
                    hard_clip_bounds: cell_rect,
                    blocks: vec![block],
                    column_index: 0,
                    reading_order: 0,
                });
            }
        }
        if !cell_regions.is_empty() {
            let table_id = *next_id;
            *next_id += 1;
            table_regions.push(LayoutRegion {
                id: table_id,
                kind: RegionKind::Table,
                bbox: table.bbox,
                hard_clip_bounds: table.bbox,
                blocks: Vec::new(),
                column_index: 0,
                reading_order: 0,
            });
            table_regions.extend(cell_regions);
        }
    }

    // 2. Build lines from non-table glyphs, excluding watermarks.
    let lines = group_glyphs_into_lines(
        glyphs
            .iter()
            .enumerate()
            .filter(|(idx, g)| {
                !table_glyph_indices.contains(idx) && !is_watermark_glyph(g, body_font_size)
            })
            .map(|(_, g)| g),
    );

    // 3. XY-Cut column detection.
    let content_bounds = PdfRect::new(
        media_box.x0 + 18.0,
        media_box.y0 + 18.0,
        media_box.x1 - 18.0,
        media_box.y1 - 18.0,
    );
    let columns = detect_columns(lines, media_box, body_font_size);
    let mut column_regions: Vec<LayoutRegion> = Vec::new();
    for (col_idx, col) in columns.into_iter().enumerate() {
        if col.lines.is_empty() {
            continue;
        }
        let blocks = group_lines_into_blocks(
            col.lines,
            &col.bbox,
            operations,
            fonts,
            body_font_size,
            is_scanned_image,
            next_id,
        );
        if blocks.is_empty() {
            continue;
        }
        let region_id = *next_id;
        *next_id += 1;
        let hard_clip = if col.full_width {
            PdfRect::new(
                content_bounds.x0,
                content_bounds.y0,
                content_bounds.x1,
                content_bounds.y1,
            )
        } else {
            PdfRect::new(
                col.bbox.x0,
                content_bounds.y0,
                col.bbox.x1,
                content_bounds.y1,
            )
        };
        column_regions.push(LayoutRegion {
            id: region_id,
            kind: if col.full_width { RegionKind::Body } else { RegionKind::Column },
            bbox: col.bbox,
            hard_clip_bounds: hard_clip,
            blocks,
            column_index: col_idx as u32,
            reading_order: 0,
        });
    }

    // 4. Header / footer extraction from column regions.
    let mut header_blocks: Vec<SemanticBlock> = Vec::new();
    let mut footer_blocks: Vec<SemanticBlock> = Vec::new();
    let page_h = media_box.height();
    for region in &mut column_regions {
        let mut keep = Vec::new();
        for block in region.blocks.drain(..) {
            let in_header = block.bbox.y0 > media_box.y1 - page_h * 0.085
                && block.bbox.height() < page_h * 0.07
                && block.style_profile.font_size_pt <= body_font_size * 1.05;
            let in_footer = block.bbox.y1 < media_box.y0 + page_h * 0.085
                && block.bbox.height() < page_h * 0.07
                && block.style_profile.font_size_pt <= body_font_size * 1.05;
            if in_header {
                header_blocks.push(block);
            } else if in_footer {
                footer_blocks.push(block);
            } else {
                keep.push(block);
            }
        }
        region.blocks = keep;
    }
    column_regions.retain(|r| !r.blocks.is_empty());

    if !header_blocks.is_empty() {
        let bbox = header_blocks
            .iter()
            .fold(PdfRect::default(), |acc, b| if acc.is_empty() { b.bbox } else { acc.union(&b.bbox) });
        let id = *next_id;
        *next_id += 1;
        regions.push(LayoutRegion {
            id,
            kind: RegionKind::Header,
            bbox,
            hard_clip_bounds: PdfRect::new(content_bounds.x0, bbox.y0, content_bounds.x1, bbox.y1),
            blocks: header_blocks,
            column_index: 0,
            reading_order: 0,
        });
    }
    if !footer_blocks.is_empty() {
        let bbox = footer_blocks
            .iter()
            .fold(PdfRect::default(), |acc, b| if acc.is_empty() { b.bbox } else { acc.union(&b.bbox) });
        let id = *next_id;
        *next_id += 1;
        regions.push(LayoutRegion {
            id,
            kind: RegionKind::Footer,
            bbox,
            hard_clip_bounds: PdfRect::new(content_bounds.x0, bbox.y0, content_bounds.x1, bbox.y1),
            blocks: footer_blocks,
            column_index: 0,
            reading_order: 0,
        });
    }

    // 5. Figures from image XObjects.
    for img in images {
        if img.is_full_page {
            continue;
        }
        let id = *next_id;
        *next_id += 1;
        regions.push(LayoutRegion {
            id,
            kind: RegionKind::Figure,
            bbox: img.bbox,
            hard_clip_bounds: img.bbox,
            blocks: Vec::new(),
            column_index: 0,
            reading_order: 0,
        });
    }

    // 6. Tables.
    regions.extend(table_regions);

    // 7. Columns / body.
    regions.extend(column_regions);

    // 8. Assign reading order: header, top full-width, columns left-to-right, tables, figures, footer.
    assign_reading_order(&mut regions, media_box);

    PageLayoutResult {
        regions,
        body_font_size_pt: body_font_size,
        is_scanned_image,
        text_glyph_count,
    }
}

fn weighted_median_font_size(glyphs: &[GlyphNode]) -> Option<f32> {
    let mut sizes: Vec<(f32, f32)> = glyphs
        .iter()
        .filter(|g| !g.is_space && g.font_size_pt > 0.0)
        .map(|g| (g.font_size_pt, g.text.chars().count().max(1) as f32))
        .collect();
    if sizes.is_empty() {
        return None;
    }
    sizes.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    let total: f32 = sizes.iter().map(|(_, w)| *w).sum();
    let mut acc = 0.0;
    for (size, w) in sizes {
        acc += w;
        if acc >= total * 0.5 {
            return Some(size);
        }
    }
    None
}

fn is_watermark_glyph(g: &GlyphNode, body_font_size: f32) -> bool {
    if g.opacity < 0.5 {
        return true;
    }
    if g.font_size_pt > body_font_size * 2.2 {
        return true;
    }
    if g.rotation_deg.abs() > 15.0 && g.font_size_pt > body_font_size * 1.2 {
        return true;
    }
    false
}

fn group_glyphs_into_lines<'a>(glyphs: impl IntoIterator<Item = &'a GlyphNode>) -> Vec<Line> {
    let mut sorted: Vec<&GlyphNode> = glyphs.into_iter().filter(|g| !g.is_space || g.bbox.width() > 0.0).collect();
    if sorted.is_empty() {
        return Vec::new();
    }
    sorted.sort_by(|a, b| {
        b.origin_y
            .partial_cmp(&a.origin_y)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.origin_x.partial_cmp(&b.origin_x).unwrap_or(std::cmp::Ordering::Equal))
    });

    let mut accums: Vec<LineAccum> = Vec::new();
    for g in sorted {
        let rot_key = (g.rotation_deg / 8.0).round() as i32;
        let tol = (g.font_size_pt * 0.38).max(1.8);
        let mut best: Option<usize> = None;
        let mut best_dist = f32::MAX;
        for (i, line) in accums.iter().enumerate() {
            if line.rot_key != rot_key {
                continue;
            }
            let dy = (line.baseline - g.origin_y).abs();
            if dy > tol {
                continue;
            }
            let gap = g.bbox.x0 - line.x1;
            let max_gap = (g.font_size_pt.max(line.font_size) * 1.25).max(4.0);
            if gap > max_gap || gap < -max_gap {
                continue;
            }
            if dy < best_dist {
                best_dist = dy;
                best = Some(i);
            }
        }
        if let Some(i) = best {
            let line = &mut accums[i];
            line.glyphs.push(g.clone());
            line.x0 = line.x0.min(g.bbox.x0);
            line.x1 = line.x1.max(g.bbox.x1);
            line.baseline = (line.baseline * (line.glyphs.len() - 1) as f32 + g.origin_y) / line.glyphs.len() as f32;
            line.font_size = median_f32(line.glyphs.iter().map(|x| x.font_size_pt));
        } else {
            accums.push(LineAccum {
                glyphs: vec![g.clone()],
                rot_key,
                baseline: g.origin_y,
                x0: g.bbox.x0,
                x1: g.bbox.x1,
                font_size: g.font_size_pt,
            });
        }
    }

    let mut lines: Vec<Line> = accums
        .into_iter()
        .filter_map(|mut acc| {
            acc.glyphs.sort_by(|a, b| {
                a.origin_x
                    .partial_cmp(&b.origin_x)
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
            if acc.glyphs.is_empty() {
                return None;
            }
            let bbox = acc
                .glyphs
                .iter()
                .fold(PdfRect::default(), |r, g| if r.is_empty() { g.bbox } else { r.union(&g.bbox) });
            let text = reconstruct_line_text(&acc.glyphs);
            let font_size = median_f32(acc.glyphs.iter().map(|g| g.font_size_pt));
            let font_id = most_common(acc.glyphs.iter().map(|g| g.font_id.as_str())).unwrap_or_default().to_string();
            let color = most_common(acc.glyphs.iter().map(|g| g.color_rgba)).unwrap_or([0, 0, 0, 255]);
            let rotation = median_f32(acc.glyphs.iter().map(|g| g.rotation_deg));
            Some(Line {
                glyphs: acc.glyphs,
                bbox,
                baseline: acc.baseline,
                text,
                font_size,
                font_id,
                color,
                rotation,
            })
        })
        .collect();
    lines.sort_by(|a, b| {
        b.bbox
            .y1
            .partial_cmp(&a.bbox.y1)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.bbox.x0.partial_cmp(&b.bbox.x0).unwrap_or(std::cmp::Ordering::Equal))
    });
    lines
}

fn reconstruct_line_text(glyphs: &[GlyphNode]) -> String {
    let mut out = String::new();
    let mut prev_x1: Option<f32> = None;
    let mut prev_cjk = false;
    for g in glyphs {
        if let Some(px1) = prev_x1 {
            let gap = g.bbox.x0 - px1;
            let threshold = g.font_size_pt * 0.22;
            let cur_cjk = g.text.chars().next().map(is_cjk).unwrap_or(false);
            if gap > threshold && !out.ends_with(' ') && !g.text.starts_with(' ') && !(prev_cjk && cur_cjk) {
                out.push(' ');
            }
        }
        out.push_str(&g.text);
        prev_x1 = Some(g.bbox.x1);
        prev_cjk = g.text.chars().last().map(is_cjk).unwrap_or(false);
    }
    out
}

fn is_cjk(c: char) -> bool {
    matches!(c as u32, 0x2E80..=0x9FFF | 0xF900..=0xFAFF | 0x20000..=0x2FA1F | 0xFF00..=0xFFEF)
}

fn detect_columns(lines: Vec<Line>, media_box: &PdfRect, body_font_size: f32) -> Vec<ColumnGroup> {
    if lines.is_empty() {
        return Vec::new();
    }
    let content_width = media_box.width();
    let full_width_threshold = content_width * 0.62;
    let center_x = media_box.x0 + content_width * 0.5;
    let mut is_full: Vec<bool> = lines
        .iter()
        .map(|l| {
            l.bbox.width() > full_width_threshold
                || (l.bbox.x0 < center_x - 15.0 && l.bbox.x1 > center_x + 15.0)
        })
        .collect();
    // Attach short continuation lines (e.g. the last line of a full-width abstract)
    // to the full-width group when they share the same left edge, font size and
    // line spacing as a full-width line.
    for i in 0..lines.len() {
        if is_full[i] {
            continue;
        }
        let line = &lines[i];
        let attached = (0..lines.len()).any(|j| {
            if !is_full[j] {
                return false;
            }
            let fw = &lines[j];
            let dy = if line.bbox.y1 <= fw.bbox.y0 {
                fw.bbox.y0 - line.bbox.y1
            } else if line.bbox.y0 >= fw.bbox.y1 {
                line.bbox.y0 - fw.bbox.y1
            } else {
                0.0
            };
            let same_x = (line.bbox.x0 - fw.bbox.x0).abs() <= 2.5;
            let same_size = (line.font_size - fw.font_size).abs() <= fw.font_size * 0.06;
            dy <= fw.font_size * 1.8 && same_x && same_size
        });
        if attached {
            is_full[i] = true;
        }
    }
    let mut full_width: Vec<Line> = Vec::new();
    let mut narrow: Vec<Line> = Vec::new();
    for (line, full) in lines.into_iter().zip(is_full) {
        if full {
            full_width.push(line);
        } else {
            narrow.push(line);
        }
    }
    let mut groups: Vec<ColumnGroup> = Vec::new();
    if !full_width.is_empty() {
        let bbox = full_width
            .iter()
            .fold(PdfRect::default(), |r, l| if r.is_empty() { l.bbox } else { r.union(&l.bbox) });
        groups.push(ColumnGroup {
            lines: full_width,
            bbox,
            full_width: true,
        });
    }
    let mut cols = Vec::new();
    split_columns(narrow, 0, body_font_size, &mut cols);
    for mut col in cols {
        col.lines.sort_by(|a, b| {
            b.bbox
                .y1
                .partial_cmp(&a.bbox.y1)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.bbox.x0.partial_cmp(&b.bbox.x0).unwrap_or(std::cmp::Ordering::Equal))
        });
        groups.push(col);
    }
    groups.sort_by(|a, b| {
        if a.full_width != b.full_width {
            let a_top = a.bbox.y0 > media_box.y0 + media_box.height() * 0.5;
            let b_top = b.bbox.y0 > media_box.y0 + media_box.height() * 0.5;
            if a.full_width && a_top {
                return std::cmp::Ordering::Less;
            }
            if b.full_width && b_top {
                return std::cmp::Ordering::Greater;
            }
            if a.full_width && !a_top {
                return std::cmp::Ordering::Greater;
            }
            if b.full_width && !b_top {
                return std::cmp::Ordering::Less;
            }
        }
        a.bbox
            .x0
            .partial_cmp(&b.bbox.x0)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    groups
}

fn split_columns(lines: Vec<Line>, depth: usize, body_font_size: f32, out: &mut Vec<ColumnGroup>) {
    if lines.is_empty() {
        return;
    }
    if depth >= 4 || lines.len() < 2 {
        let bbox = lines
            .iter()
            .fold(PdfRect::default(), |r, l| if r.is_empty() { l.bbox } else { r.union(&l.bbox) });
        out.push(ColumnGroup {
            lines,
            bbox,
            full_width: false,
        });
        return;
    }
    let mut intervals: Vec<(f32, f32)> = lines.iter().map(|l| (l.bbox.x0, l.bbox.x1)).collect();
    intervals.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    let mut merged: Vec<(f32, f32)> = Vec::new();
    for (x0, x1) in intervals {
        if let Some(last) = merged.last_mut() {
            if x0 <= last.1 + 2.0 {
                last.1 = last.1.max(x1);
                continue;
            }
        }
        merged.push((x0, x1));
    }
    let threshold = (body_font_size * 1.4).max(12.0);
    let mut best_gap: Option<(f32, f32)> = None; // (width, center)
    for pair in merged.windows(2) {
        let gap = pair[1].0 - pair[0].1;
        if gap > threshold
            && best_gap.map(|(w, _)| gap > w).unwrap_or(true) {
                best_gap = Some((gap, (pair[0].1 + pair[1].0) * 0.5));
            }
    }
    let Some((_, split_x)) = best_gap else {
        let bbox = lines
            .iter()
            .fold(PdfRect::default(), |r, l| if r.is_empty() { l.bbox } else { r.union(&l.bbox) });
        out.push(ColumnGroup {
            lines,
            bbox,
            full_width: false,
        });
        return;
    };
    let mut left = Vec::new();
    let mut right = Vec::new();
    for line in lines {
        if line.bbox.center().x < split_x {
            left.push(line);
        } else {
            right.push(line);
        }
    }
    if left.is_empty() || right.is_empty() {
        let mut all = left;
        all.extend(right);
        let bbox = all
            .iter()
            .fold(PdfRect::default(), |r, l| if r.is_empty() { l.bbox } else { r.union(&l.bbox) });
        out.push(ColumnGroup {
            lines: all,
            bbox,
            full_width: false,
        });
        return;
    }
    split_columns(left, depth + 1, body_font_size, out);
    split_columns(right, depth + 1, body_font_size, out);
}

fn group_lines_into_blocks(
    lines: Vec<Line>,
    region_bbox: &PdfRect,
    operations: &[Operation],
    fonts: &BTreeMap<String, Arc<ParsedFont>>,
    body_font_size: f32,
    is_scanned: bool,
    next_id: &mut NodeId,
) -> Vec<SemanticBlock> {
    if lines.is_empty() {
        return Vec::new();
    }
    let mut sorted = lines;
    sorted.sort_by(|a, b| {
        b.bbox
            .y1
            .partial_cmp(&a.bbox.y1)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.bbox.x0.partial_cmp(&b.bbox.x0).unwrap_or(std::cmp::Ordering::Equal))
    });
    let median_height = median_f32(sorted.iter().map(|l| l.bbox.height().max(1.0)));
    let median_gap = median_f32(
        sorted
            .windows(2)
            .map(|w| (w[0].bbox.y0 - w[1].bbox.y1).max(0.0))
            .filter(|g| *g < median_height * 2.0),
    );
    let gap_threshold = (median_gap * 2.2).max(median_height * 0.55).max(5.0);
    let mut blocks: Vec<Vec<Line>> = Vec::new();
    let mut current: Vec<Line> = Vec::new();
    for line in sorted {
        let start_new = if current.is_empty() {
            true
        } else {
            let prev = current.last().unwrap();
            let gap = prev.bbox.y0 - line.bbox.y1;
            let size_changed = (prev.font_size - line.font_size).abs() > prev.font_size.max(line.font_size) * 0.12;
            let kind_prev = line_kind_hint(prev, region_bbox, body_font_size);
            let kind_cur = line_kind_hint(&line, region_bbox, body_font_size);
            let kind_changed = kind_cur != kind_prev
                && matches!(
                    kind_cur,
                    BlockKind::Heading | BlockKind::Caption | BlockKind::Footnote | BlockKind::Equation | BlockKind::ListItem
                );
            let indent = line.bbox.x0 > region_bbox.x0 + line.font_size * 0.7
                && prev.bbox.x1 > region_bbox.x1 - line.font_size * 1.8
                && prev.text.trim_end().ends_with(['.', '。', '!', '?', '：', ':']);
            let centered_prev = is_centered(prev, region_bbox);
            let centered_cur = is_centered(&line, region_bbox);
            let align_changed = centered_prev != centered_cur;
            gap > gap_threshold || size_changed || kind_changed || indent || align_changed
        };
        if start_new && !current.is_empty() {
            blocks.push(std::mem::take(&mut current));
        }
        current.push(line);
    }
    if !current.is_empty() {
        blocks.push(current);
    }

    blocks
        .into_iter()
        .map(|block_lines| {
            let kind = classify_block(&block_lines, region_bbox, body_font_size);
            let bbox = block_lines
                .iter()
                .fold(PdfRect::default(), |r, l| if r.is_empty() { l.bbox } else { r.union(&l.bbox) });
            build_block(
                &block_lines,
                kind,
                &bbox,
                region_bbox,
                operations,
                fonts,
                body_font_size,
                is_scanned,
                next_id,
            )
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn build_block(
    lines: &[Line],
    kind: BlockKind,
    bbox: &PdfRect,
    region_bbox: &PdfRect,
    operations: &[Operation],
    fonts: &BTreeMap<String, Arc<ParsedFont>>,
    _body_font_size: f32,
    is_scanned: bool,
    next_id: &mut NodeId,
) -> SemanticBlock {
    let mut text_lines: Vec<TextLine> = Vec::new();
    for line in lines {
        let id = *next_id;
        *next_id += 1;
        text_lines.push(TextLine::from_glyphs(id, line.glyphs.clone()));
    }
    let all_glyphs: Vec<&GlyphNode> = lines.iter().flat_map(|l| l.glyphs.iter()).collect();
    let font_size = median_f32(all_glyphs.iter().map(|g| g.font_size_pt));
    let primary_font_id = most_common(all_glyphs.iter().map(|g| g.font_id.as_str())).unwrap_or_default().to_string();
    let font_resource = all_glyphs
        .iter()
        .find(|g| g.font_id == primary_font_id)
        .map(|g| g.font_resource.clone())
        .unwrap_or_default();
    let font_name = fonts
        .get(&font_resource)
        .map(|f| f.base_font.clone())
        .unwrap_or_else(|| primary_font_id.clone());
    let color = most_common(all_glyphs.iter().map(|g| g.color_rgba)).unwrap_or([0, 0, 0, 255]);

    let line_height = if lines.len() >= 2 {
        let mut gaps: Vec<f32> = lines
            .windows(2)
            .map(|w| (w[0].baseline - w[1].baseline).abs())
            .filter(|g| *g > 0.5)
            .collect();
        gaps.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        gaps.get((gaps.len() - 1) / 2).copied().unwrap_or(font_size * 1.2)
    } else {
        font_size * 1.2
    };

    let mut letter_spacings = Vec::new();
    let mut word_spacings = Vec::new();
    for g in &all_glyphs {
        if let Some(font) = fonts.get(&g.font_resource) {
            let expected = font.glyph_width(&g.raw_code) / 1000.0 * g.font_size_pt;
            let extra = g.advance - expected;
            if g.is_space {
                word_spacings.push(extra);
            } else {
                letter_spacings.push(extra);
            }
        }
    }
    let letter_spacing = median_f32(letter_spacings.into_iter().filter(|v| v.abs() < g_limit(font_size)));
    let word_spacing = median_f32(word_spacings.into_iter().filter(|v| v.abs() < g_limit(font_size)));

    let text_align = detect_alignment(lines, region_bbox);
    let mut op_indices: BTreeSet<usize> = BTreeSet::new();
    for g in &all_glyphs {
        op_indices.insert(g.op_index);
    }
    let raw_op_ranges: Vec<(usize, usize)> = op_indices
        .into_iter()
        .filter_map(|idx| operations.get(idx).map(|op| op.range()))
        .collect();

    let original_text = text_lines
        .iter()
        .map(|l| l.text.as_str())
        .collect::<Vec<_>>()
        .join("\n");

    let editable_fonts = all_glyphs.iter().all(|g| {
        fonts
            .get(&g.font_resource)
            .map(|f| f.is_editable)
            .unwrap_or(false)
    });
    let is_editable = !is_scanned
        && editable_fonts
        && kind != BlockKind::Equation
        && !original_text.trim().is_empty()
        && all_glyphs.iter().all(|g| g.opacity >= 0.5);

    let ascent_ratio = fonts
        .get(&font_resource)
        .map(|f| f.ascent_ratio)
        .unwrap_or(0.88);
    let descent_ratio = fonts
        .get(&font_resource)
        .map(|f| f.descent_ratio)
        .unwrap_or(-0.22);
    let avg_glyph_width_ratio = fonts
        .get(&font_resource)
        .map(|f| f.avg_width_ratio)
        .unwrap_or(0.5);

    let id = *next_id;
    *next_id += 1;
    SemanticBlock {
        id,
        kind,
        bbox: *bbox,
        is_editable,
        lines: text_lines,
        style_profile: BlockStyleProfile {
            primary_font_id,
            font_resource,
            font_name,
            font_size_pt: font_size,
            line_height_pt: line_height,
            letter_spacing_pt: letter_spacing,
            word_spacing_pt: word_spacing,
            text_align,
            color_rgba: color,
            ascent_ratio,
            descent_ratio,
            avg_glyph_width_ratio,
            raw_op_ranges,
            original_text,
        },
    }
}

fn g_limit(font_size: f32) -> f32 {
    (font_size * 0.5).max(2.0)
}

fn line_kind_hint(line: &Line, region_bbox: &PdfRect, body_font_size: f32) -> BlockKind {
    let text = line.text.trim();
    let lower = text.to_lowercase();
    if line.font_size > body_font_size * 1.15 || is_heading_text(text) {
        BlockKind::Heading
    } else if is_caption_text(&lower) {
        BlockKind::Caption
    } else if is_footnote_text(text, line.font_size, body_font_size) {
        BlockKind::Footnote
    } else if is_equation_text(text) && is_centered(line, region_bbox) {
        BlockKind::Equation
    } else if is_list_text(text) {
        BlockKind::ListItem
    } else {
        BlockKind::Paragraph
    }
}

fn classify_block(lines: &[Line], region_bbox: &PdfRect, body_font_size: f32) -> BlockKind {
    let first = &lines[0];
    let text = lines
        .iter()
        .map(|l| l.text.trim())
        .collect::<Vec<_>>()
        .join(" ");
    let lower = text.to_lowercase();
    let avg_size = median_f32(lines.iter().map(|l| l.font_size));
    if avg_size > body_font_size * 1.15 || (is_heading_text(text.trim()) && text.chars().count() < 120) {
        return BlockKind::Heading;
    }
    if is_caption_text(&lower) {
        return BlockKind::Caption;
    }
    if is_footnote_text(text.trim(), avg_size, body_font_size) {
        return BlockKind::Footnote;
    }
    if is_equation_text(text.trim()) && is_centered(first, region_bbox) {
        return BlockKind::Equation;
    }
    if is_list_text(text.trim()) {
        return BlockKind::ListItem;
    }
    BlockKind::Paragraph
}

fn is_heading_text(text: &str) -> bool {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    let t = text.trim();
    if t.is_empty() || t.chars().count() > 100 {
        return false;
    }
    let re = RE.get_or_init(|| regex::Regex::new(r"^(\d+(\.\d+)*\.?|[IVX]+\.)\s+\S").unwrap());
    if re.is_match(t) {
        return true;
    }
    let letters: Vec<char> = t.chars().filter(|c| c.is_alphabetic()).collect();
    !letters.is_empty() && letters.len() >= 3 && letters.iter().all(|c| c.is_uppercase())
}

fn is_caption_text(lower: &str) -> bool {
    let t = lower.trim_start();
    t.starts_with("fig.") || t.starts_with("figure ") || t.starts_with("table ") || t.starts_with("chart ")
        || t.starts_with("图") || t.starts_with("表") || t.starts_with("exhibit ")
}

fn is_footnote_text(text: &str, font_size: f32, body_font_size: f32) -> bool {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    let t = text.trim_start();
    let marker = RE.get_or_init(|| regex::Regex::new(r"^(\[\d+\]|\[\*\]|[*†‡]|\d+\s*[.)])\s*\S").unwrap());
    (marker.is_match(t) && font_size < body_font_size * 0.95) || (font_size < body_font_size * 0.82 && t.len() > 10)
}

fn is_equation_text(text: &str) -> bool {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    let t = text.trim();
    if t.is_empty() {
        return false;
    }
    let math_chars = ['=', '∑', '∫', '√', '≤', '≥', '≠', '≈', '∞', 'α', 'β', 'γ', 'θ', 'λ', 'π', 'σ', '∂', '∇'];
    let count = t.chars().filter(|c| math_chars.contains(c)).count();
    let paren_eq = RE.get_or_init(|| regex::Regex::new(r"^\(\d+(\.\d+)?\)$").unwrap());
    count >= 2 || (paren_eq.is_match(t) && t.len() < 12)
}

fn is_list_text(text: &str) -> bool {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    let re = RE.get_or_init(|| regex::Regex::new(r"^([•●▪◦\-–—]\s+|\d+[.)]\s+|[a-zA-Z][.)]\s+)").unwrap());
    re.is_match(text.trim())
}

fn is_centered(line: &Line, region_bbox: &PdfRect) -> bool {
    let left_gap = line.bbox.x0 - region_bbox.x0;
    let right_gap = region_bbox.x1 - line.bbox.x1;
    left_gap > region_bbox.width() * 0.12
        && right_gap > region_bbox.width() * 0.12
        && (left_gap - right_gap).abs() < region_bbox.width() * 0.18
}

fn detect_alignment(lines: &[Line], bbox: &PdfRect) -> TextAlign {
    if lines.is_empty() {
        return TextAlign::Left;
    }
    let centered = lines.iter().filter(|l| is_centered(l, bbox)).count();
    if centered * 2 >= lines.len() && lines.len() > 1 {
        return TextAlign::Center;
    }
    let left_aligned = lines
        .iter()
        .filter(|l| (l.bbox.x0 - bbox.x0).abs() < l.font_size * 0.8)
        .count();
    let right_aligned = lines
        .iter()
        .filter(|l| (l.bbox.x1 - bbox.x1).abs() < l.font_size * 0.8)
        .count();
    if lines.len() > 1 && left_aligned * 2 >= lines.len() && right_aligned * 2 >= lines.len() {
        TextAlign::Justify
    } else if lines.len() > 1 && right_aligned * 2 >= lines.len() && left_aligned * 2 < lines.len() {
        TextAlign::Right
    } else {
        TextAlign::Left
    }
}

#[derive(Clone, Copy)]
enum Seg {
    H { y: f32, x0: f32, x1: f32 },
    V { x: f32, y0: f32, y1: f32 },
}

fn detect_tables(paths: &[VectorPath], media_box: &PdfRect) -> Vec<TableGrid> {
    let mut segs: Vec<Seg> = Vec::new();
    for path in paths {
        let mut cur: Option<(f32, f32)> = None;
        for seg in &path.segments {
            match seg {
                VectorSegment::MoveTo { x, y } => cur = Some((*x, *y)),
                VectorSegment::LineTo { x, y } => {
                    if let Some((px, py)) = cur {
                        if (py - y).abs() < 0.8 && (px - x).abs() > 4.0 {
                            segs.push(Seg::H {
                                y: (py + y) * 0.5,
                                x0: px.min(*x),
                                x1: px.max(*x),
                            });
                        } else if (px - x).abs() < 0.8 && (py - y).abs() > 4.0 {
                            segs.push(Seg::V {
                                x: (px + x) * 0.5,
                                y0: py.min(*y),
                                y1: py.max(*y),
                            });
                        }
                    }
                    cur = Some((*x, *y));
                }
                VectorSegment::Rect { x, y, w, h } => {
                    segs.push(Seg::H { y: *y, x0: *x, x1: x + w });
                    segs.push(Seg::H { y: y + h, x0: *x, x1: x + w });
                    segs.push(Seg::V { x: *x, y0: *y, y1: y + h });
                    segs.push(Seg::V { x: x + w, y0: *y, y1: y + h });
                }
                _ => {}
            }
        }
    }
    if segs.len() < 4 {
        return Vec::new();
    }
    // Union-find over segments that touch/intersect.
    let n = segs.len();
    let mut parent: Vec<usize> = (0..n).collect();
    fn find(parent: &mut [usize], x: usize) -> usize {
        if parent[x] != x {
            parent[x] = find(parent, parent[x]);
        }
        parent[x]
    }
    fn union(parent: &mut [usize], a: usize, b: usize) {
        let ra = find(parent, a);
        let rb = find(parent, b);
        if ra != rb {
            parent[rb] = ra;
        }
    }
    for i in 0..n {
        for j in (i + 1)..n {
            if segs_touch(segs[i], segs[j]) {
                union(&mut parent, i, j);
            }
        }
    }
    let mut groups: HashMap<usize, Vec<Seg>> = HashMap::new();
    for (i, seg) in segs.iter().enumerate() {
        let root = find(&mut parent, i);
        groups.entry(root).or_default().push(*seg);
    }
    let mut tables = Vec::new();
    for (_, group) in groups {
        let mut ys: Vec<f32> = Vec::new();
        let mut xs: Vec<f32> = Vec::new();
        let mut h_count = 0;
        let mut v_count = 0;
        for s in &group {
            match s {
                Seg::H { y, .. } => {
                    h_count += 1;
                    ys.push(*y);
                }
                Seg::V { x, .. } => {
                    v_count += 1;
                    xs.push(*x);
                }
            }
        }
        if h_count < 2 || v_count < 2 {
            continue;
        }
        let xs = cluster_coords(xs, 2.5);
        let ys = cluster_coords(ys, 2.5);
        if xs.len() < 2 || ys.len() < 2 {
            continue;
        }
        let bbox = PdfRect::new(
            xs[0],
            ys[0],
            *xs.last().unwrap(),
            *ys.last().unwrap(),
        );
        let area_ratio = bbox.area() / media_box.area().max(1.0);
        if area_ratio < 0.01 || area_ratio > 0.85 {
            continue;
        }
        tables.push(TableGrid { bbox, xs, ys });
    }
    tables.sort_by(|a, b| {
        b.bbox
            .area()
            .partial_cmp(&a.bbox.area())
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    tables
}

fn segs_touch(a: Seg, b: Seg) -> bool {
    const TOL: f32 = 2.5;
    match (a, b) {
        (Seg::H { y: y1, x0: a0, x1: a1 }, Seg::H { y: y2, x0: b0, x1: b1 }) => {
            (y1 - y2).abs() <= TOL && a0 <= b1 + TOL && b0 <= a1 + TOL
        }
        (Seg::V { x: x1, y0: a0, y1: a1 }, Seg::V { x: x2, y0: b0, y1: b1 }) => {
            (x1 - x2).abs() <= TOL && a0 <= b1 + TOL && b0 <= a1 + TOL
        }
        (Seg::H { y, x0, x1 }, Seg::V { x, y0, y1 })
        | (Seg::V { x, y0, y1 }, Seg::H { y, x0, x1 }) => {
            x >= x0 - TOL && x <= x1 + TOL && y >= y0 - TOL && y <= y1 + TOL
        }
    }
}

fn cluster_coords(mut vals: Vec<f32>, tol: f32) -> Vec<f32> {
    if vals.is_empty() {
        return vals;
    }
    vals.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let mut out = vec![vals[0]];
    for v in vals.into_iter().skip(1) {
        let last = out.last_mut().unwrap();
        if (v - *last).abs() <= tol {
            *last = (*last + v) * 0.5;
        } else {
            out.push(v);
        }
    }
    out
}

fn assign_reading_order(regions: &mut [LayoutRegion], media_box: &PdfRect) {
    let page_h = media_box.height();
    regions.sort_by(|a, b| {
        let rank = |r: &LayoutRegion| -> i32 {
            match r.kind {
                RegionKind::Header => 0,
                RegionKind::Body => {
                    if r.bbox.y0 > media_box.y0 + page_h * 0.5 {
                        1
                    } else {
                        4
                    }
                }
                RegionKind::Column => 2,
                RegionKind::Table | RegionKind::TableCell => 3,
                RegionKind::Figure => 5,
                RegionKind::Footer => 6,
                _ => 3,
            }
        };
        rank(a)
            .cmp(&rank(b))
            .then_with(|| {
                if matches!(a.kind, RegionKind::Column) {
                    a.bbox.x0.partial_cmp(&b.bbox.x0).unwrap_or(std::cmp::Ordering::Equal)
                } else {
                    b.bbox.y1.partial_cmp(&a.bbox.y1).unwrap_or(std::cmp::Ordering::Equal)
                }
            })
    });
    for (i, r) in regions.iter_mut().enumerate() {
        r.reading_order = i as u32;
    }
}

fn median_f32(values: impl IntoIterator<Item = f32>) -> f32 {
    let mut v: Vec<f32> = values.into_iter().filter(|x| x.is_finite()).collect();
    if v.is_empty() {
        return 0.0;
    }
    v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    v[v.len() / 2]
}

fn most_common<T: Eq + std::hash::Hash + Clone>(values: impl IntoIterator<Item = T>) -> Option<T> {
    let mut counts: HashMap<T, usize> = HashMap::new();
    for v in values {
        *counts.entry(v).or_insert(0) += 1;
    }
    counts.into_iter().max_by_key(|(_, c)| *c).map(|(v, _)| v)
}

#[cfg(test)]
mod table_tests {
    use super::*;
    use crate::ir::{VectorPath, VectorSegment};

    fn path(segments: Vec<VectorSegment>) -> VectorPath {
        VectorPath {
            id: 0,
            bbox: PdfRect::new(0.0, 0.0, 400.0, 500.0),
            segments,
            stroke_width: 1.0,
            color_rgba: [0, 0, 0, 255],
            is_stroke: true,
        }
    }

    fn grid_paths(missing_vertical: bool) -> Vec<VectorPath> {
        let mut segs = vec![
            VectorSegment::MoveTo { x: 100.0, y: 100.0 },
            VectorSegment::LineTo { x: 300.0, y: 100.0 },
            VectorSegment::LineTo { x: 300.0, y: 400.0 },
            VectorSegment::LineTo { x: 100.0, y: 400.0 },
            VectorSegment::LineTo { x: 100.0, y: 100.0 },
            VectorSegment::MoveTo { x: 100.0, y: 200.0 },
            VectorSegment::LineTo { x: 300.0, y: 200.0 },
            VectorSegment::MoveTo { x: 100.0, y: 300.0 },
            VectorSegment::LineTo { x: 300.0, y: 300.0 },
            VectorSegment::MoveTo { x: 200.0, y: 200.0 },
            VectorSegment::LineTo { x: 200.0, y: 400.0 },
        ];
        if !missing_vertical {
            segs.push(VectorSegment::MoveTo { x: 200.0, y: 100.0 });
            segs.push(VectorSegment::LineTo { x: 200.0, y: 200.0 });
        }
        vec![path(segs)]
    }

    #[test]
    fn detects_grid_with_merged_cell() {
        let media = PdfRect::new(0.0, 0.0, 612.0, 792.0);
        let tables = detect_tables(&grid_paths(true), &media);
        assert_eq!(tables.len(), 1);
        assert_eq!(tables[0].xs.len(), 3);
        assert_eq!(tables[0].ys.len(), 4);
        assert!(tables[0].bbox.width() > 190.0 && tables[0].bbox.height() > 290.0);
    }

    #[test]
    fn ignores_borderless_and_tiny_tables() {
        let media = PdfRect::new(0.0, 0.0, 612.0, 792.0);
        assert!(detect_tables(&[], &media).is_empty());
        let single_line = vec![path(vec![
            VectorSegment::MoveTo { x: 10.0, y: 10.0 },
            VectorSegment::LineTo { x: 200.0, y: 10.0 },
        ])];
        assert!(detect_tables(&single_line, &media).is_empty());
        let tiny = vec![path(vec![
            VectorSegment::Rect { x: 10.0, y: 10.0, w: 20.0, h: 20.0 },
        ])];
        assert!(detect_tables(&tiny, &media).is_empty());
    }
}
