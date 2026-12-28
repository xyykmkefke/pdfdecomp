use std::collections::BTreeMap;

use regex::Regex;

use crate::ir::{
    BlockKind, DocumentIR, LinkType, NodeId, PdfRect, RegionKind, SemanticBlock, SemanticLink,
};

#[derive(Debug, Clone)]
struct Target {
    page_index: u32,
    block_id: NodeId,
    bbox: PdfRect,
    kind: LinkType,
    number: String,
}

pub fn extract_semantic_links(ir: &DocumentIR) -> Vec<SemanticLink> {
    let targets = collect_targets(ir);
    let mut links = Vec::new();
    let mut next_id = ir.next_node_id;

    let fig_re = Regex::new(r"(?i)(?:Fig\.?|Figure|图)\s*(\d+(?:\.\d+)?)").unwrap();
    let table_re = Regex::new(r"(?i)(?:Table|Tab\.?|表)\s*(\d+(?:\.\d+)?)").unwrap();
    let eq_re = Regex::new(r"(?i)(?:Eq\.?|Equation|式)\s*\(?(\d+(?:\.\d+)?)\)?").unwrap();
    let cite_re = Regex::new(r"\[(\d+)\]").unwrap();

    for page in &ir.pages {
        for region in &page.layout_regions {
            for block in &region.blocks {
                if !block.is_editable {
                    continue;
                }
                let text = block.text();
                let mut seen: BTreeMap<(usize, usize, LinkType, String), bool> = BTreeMap::new();

                for (re, link_type) in [
                    (&fig_re, LinkType::FigureRef),
                    (&table_re, LinkType::TableRef),
                    (&eq_re, LinkType::EquationRef),
                ] {
                    for m in re.find_iter(&text) {
                        let Some(caps) = re.captures(m.as_str()) else { continue };
                        let Some(num) = caps.get(1) else { continue };
                        let number = num.as_str().to_string();
                        let key = (m.start(), m.end(), link_type, number.clone());
                        if seen.contains_key(&key) {
                            continue;
                        }
                        seen.insert(key, true);
                        if let Some(target) = find_target(&targets, link_type, &number, page.page_index) {
                            if target.block_id == block.id {
                                continue;
                            }
                            let source_bbox = bbox_for_range(block, m.start(), m.end());
                            links.push(SemanticLink {
                                link_id: next_id,
                                source_block_id: block.id,
                                source_char_range: (m.start(), m.end()),
                                source_bbox,
                                target_page_index: target.page_index,
                                target_block_id: target.block_id,
                                target_bbox: target.bbox,
                                link_type,
                                label: m.as_str().to_string(),
                            });
                            next_id += 1;
                        }
                    }
                }

                // Citations: skip footnote blocks whose leading marker is the footnote itself.
                let is_footnote_block = block.kind == BlockKind::Footnote;
                for m in cite_re.find_iter(&text) {
                    if is_footnote_block && m.start() == 0 {
                        continue;
                    }
                    let Some(caps) = cite_re.captures(m.as_str()) else { continue };
                    let Some(num) = caps.get(1) else { continue };
                    let number = num.as_str().to_string();
                    let key = (m.start(), m.end(), LinkType::Citation, number.clone());
                    if seen.contains_key(&key) {
                        continue;
                    }
                    seen.insert(key, true);
                    if let Some(target) = find_target(&targets, LinkType::Citation, &number, page.page_index) {
                        if target.block_id == block.id {
                            continue;
                        }
                        let source_bbox = bbox_for_range(block, m.start(), m.end());
                        links.push(SemanticLink {
                            link_id: next_id,
                            source_block_id: block.id,
                            source_char_range: (m.start(), m.end()),
                            source_bbox,
                            target_page_index: target.page_index,
                            target_block_id: target.block_id,
                            target_bbox: target.bbox,
                            link_type: LinkType::Citation,
                            label: m.as_str().to_string(),
                        });
                        next_id += 1;
                    }
                }
            }
        }
    }

    links
}

fn collect_targets(ir: &DocumentIR) -> Vec<Target> {
    let mut targets = Vec::new();
    let fig_cap_re = Regex::new(r"(?i)^\s*(?:Fig\.?|Figure|图)\s*(\d+(?:\.\d+)?)").unwrap();
    let table_cap_re = Regex::new(r"(?i)^\s*(?:Table|Tab\.?|表)\s*(\d+(?:\.\d+)?)").unwrap();
    let eq_re = Regex::new(r"\((\d+(?:\.\d+)?)\)").unwrap();
    let foot_re = Regex::new(r"^\s*\[(\d+)\]").unwrap();

    for page in &ir.pages {
        for region in &page.layout_regions {
            for block in &region.blocks {
                let text = block.text();
                match block.kind {
                    BlockKind::Caption => {
                        if let Some(caps) = fig_cap_re.captures(&text) {
                            let number = caps[1].to_string();
                            let bbox = nearby_region_bbox(page, &block.bbox, RegionKind::Figure)
                                .unwrap_or(block.bbox);
                            targets.push(Target {
                                page_index: page.page_index,
                                block_id: block.id,
                                bbox,
                                kind: LinkType::FigureRef,
                                number,
                            });
                        } else if let Some(caps) = table_cap_re.captures(&text) {
                            let number = caps[1].to_string();
                            let bbox = nearby_region_bbox(page, &block.bbox, RegionKind::Table)
                                .unwrap_or(block.bbox);
                            targets.push(Target {
                                page_index: page.page_index,
                                block_id: block.id,
                                bbox,
                                kind: LinkType::TableRef,
                                number,
                            });
                        }
                    }
                    BlockKind::Equation => {
                        if let Some(caps) = eq_re.captures(&text) {
                            targets.push(Target {
                                page_index: page.page_index,
                                block_id: block.id,
                                bbox: block.bbox,
                                kind: LinkType::EquationRef,
                                number: caps[1].to_string(),
                            });
                        }
                    }
                    BlockKind::Footnote | BlockKind::ListItem | BlockKind::Paragraph => {
                        if let Some(caps) = foot_re.captures(&text) {
                            targets.push(Target {
                                page_index: page.page_index,
                                block_id: block.id,
                                bbox: block.bbox,
                                kind: LinkType::Citation,
                                number: caps[1].to_string(),
                            });
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    targets
}

fn nearby_region_bbox(
    page: &crate::ir::PageNode,
    caption_bbox: &PdfRect,
    kind: RegionKind,
) -> Option<PdfRect> {
    let mut best: Option<(f32, PdfRect)> = None;
    for region in &page.layout_regions {
        if region.kind != kind {
            continue;
        }
        let dx = if region.bbox.x1 < caption_bbox.x0 {
            caption_bbox.x0 - region.bbox.x1
        } else if region.bbox.x0 > caption_bbox.x1 {
            region.bbox.x0 - caption_bbox.x1
        } else {
            0.0
        };
        let dy = if region.bbox.y1 < caption_bbox.y0 {
            caption_bbox.y0 - region.bbox.y1
        } else if region.bbox.y0 > caption_bbox.y1 {
            region.bbox.y0 - caption_bbox.y1
        } else {
            0.0
        };
        let dist = (dx * dx + dy * dy).sqrt();
        if dist < 120.0 && best.as_ref().map(|(d, _)| dist < *d).unwrap_or(true) {
            best = Some((dist, region.bbox));
        }
    }
    best.map(|(_, b)| b)
}

fn find_target(targets: &[Target], kind: LinkType, number: &str, source_page: u32) -> Option<Target> {
    let mut candidates: Vec<&Target> = targets
        .iter()
        .filter(|t| t.kind == kind && t.number == number)
        .collect();
    if candidates.is_empty() {
        return None;
    }
    candidates.sort_by_key(|t| {
        let page_dist = if t.page_index == source_page {
            0
        } else if t.page_index > source_page {
            (t.page_index - source_page) as i64
        } else {
            ((source_page - t.page_index) as i64) * 2
        };
        page_dist
    });
    candidates.first().map(|t| (*t).clone())
}

fn bbox_for_range(block: &SemanticBlock, start: usize, end: usize) -> PdfRect {
    let mut offset = 0usize;
    let mut bbox = PdfRect::default();
    for line in &block.lines {
        let line_start = offset;
        let line_end = offset + line.text.len();
        offset = line_end + 1; // newline separator in block.text()
        if end <= line_start || start >= line_end {
            continue;
        }
        let local_start = start.saturating_sub(line_start);
        let local_end = end.min(line_end).saturating_sub(line_start);
        let mut glyph_offset = 0usize;
        let mut found = false;
        for g in &line.glyphs {
            let g_start = glyph_offset;
            let g_end = glyph_offset + g.text.len();
            glyph_offset = g_end;
            if g_end > local_start && g_start < local_end {
                bbox = if bbox.is_empty() { g.bbox } else { bbox.union(&g.bbox) };
                found = true;
            }
        }
        if !found {
            bbox = if bbox.is_empty() { line.bbox } else { bbox.union(&line.bbox) };
        }
    }
    if bbox.is_empty() {
        block.bbox
    } else {
        bbox
    }
}
