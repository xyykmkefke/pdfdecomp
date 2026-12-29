pub mod cassowary;

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use parley::style::{FontFamily, LineHeight, StyleProperty};
use parley::{FontContext, LayoutContext};
use serde::{Deserialize, Serialize};
use unicode_linebreak::{linebreaks, BreakOpportunity};

use crate::error::{PdfDecompError, Result};
use crate::ir::TextAlign;

pub use cassowary::{solve_gaps, GapSolution};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReflowInput {
    pub text: String,
    pub max_width: f32,
    pub max_height: Option<f32>,
    pub font_size_pt: f32,
    pub line_height_pt: f32,
    pub letter_spacing_pt: f32,
    pub word_spacing_pt: f32,
    pub align: TextAlign,
    pub font_family: String,
    #[serde(skip)]
    pub font_bytes: Vec<u8>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReflowGlyph {
    pub ch: char,
    pub byte_index: usize,
    pub x: f32,
    pub advance: f32,
    pub width: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReflowLine {
    pub text: String,
    pub byte_range: (usize, usize),
    pub x: f32,
    pub baseline_y: f32,
    pub width: f32,
    pub glyphs: Vec<ReflowGlyph>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReflowResult {
    pub lines: Vec<ReflowLine>,
    pub width: f32,
    pub height: f32,
    pub overflow: bool,
    pub line_count: usize,
    pub engine: String,
}

/// Run Parley line-breaking and return positioned lines in block-local coordinates
/// (origin top-left, y down, unit pt).
pub fn reflow_text(input: &ReflowInput) -> Result<ReflowResult> {
    if input.max_width <= 0.0 {
        return Err(PdfDecompError::Reflow("max_width must be positive".into()));
    }
    let face = ttf_parser::Face::parse(&input.font_bytes, 0)
        .map_err(|e| PdfDecompError::Reflow(format!("font parse failed: {e}")))?;
    let upem = face.units_per_em() as f32;
    if upem <= 0.0 {
        return Err(PdfDecompError::Reflow("font has zero units_per_em".into()));
    }
    let ascent_ratio = face.ascender() as f32 / upem;
    let descent_ratio = face.descender() as f32 / upem;
    let advance_of = |ch: char| -> f32 {
        face.glyph_index(ch)
            .and_then(|g| face.glyph_hor_advance(g))
            .map(|a| a as f32 / upem * input.font_size_pt)
            .unwrap_or(input.font_size_pt * 0.5)
    };

    let (ranges, baselines, height, engine) = match parley_line_ranges(input) {
        Ok((ranges, baselines, height)) => (ranges, baselines, height, "parley".to_string()),
        Err(_) => {
            let ranges = fallback_line_ranges(input, &face);
            let baselines: Vec<f32> = (0..ranges.len())
                .map(|i| i as f32 * input.line_height_pt + ascent_ratio * input.font_size_pt)
                .collect();
            let height = ranges.len() as f32 * input.line_height_pt;
            (ranges, baselines, height, "fallback".to_string())
        }
    };
    let _ = descent_ratio;

    let mut lines: Vec<ReflowLine> = Vec::new();
    for (line_idx, ((start, end), baseline_y)) in ranges.iter().zip(baselines.iter()).enumerate() {
        let raw = &input.text[*start..*end];
        let trimmed = raw.trim_end_matches([' ', '\t', '\r', '\n']);
        let trimmed_end = *start + trimmed.len();
        if trimmed.is_empty() {
            lines.push(ReflowLine {
                text: String::new(),
                byte_range: (*start, trimmed_end),
                x: 0.0,
                baseline_y: *baseline_y,
                width: 0.0,
                glyphs: Vec::new(),
            });
            continue;
        }
        let mut glyphs = Vec::new();
        let mut x = 0.0f32;
        for (byte_offset, ch) in trimmed.char_indices() {
            let width = advance_of(ch);
            let advance = width + input.letter_spacing_pt
                + if ch == ' ' { input.word_spacing_pt } else { 0.0 };
            glyphs.push(ReflowGlyph {
                ch,
                byte_index: *start + byte_offset,
                x,
                advance,
                width,
            });
            x += advance;
        }
        let natural_width = x;
        let is_last = line_idx + 1 == ranges.len();
        let (offset_x, extra_per_gap) = match input.align {
            TextAlign::Left => (0.0, 0.0),
            TextAlign::Center => ((input.max_width - natural_width).max(0.0) * 0.5, 0.0),
            TextAlign::Right => ((input.max_width - natural_width).max(0.0), 0.0),
            TextAlign::Justify => {
                if is_last || natural_width >= input.max_width - 0.5 {
                    (0.0, 0.0)
                } else {
                    let gaps = glyphs.len().saturating_sub(1).max(1) as f32;
                    (0.0, (input.max_width - natural_width) / gaps)
                }
            }
        };
        if extra_per_gap > 0.0 {
            for (i, g) in glyphs.iter_mut().enumerate() {
                g.x += offset_x + extra_per_gap * i as f32;
            }
        } else {
            for g in glyphs.iter_mut() {
                g.x += offset_x;
            }
        }
        let width = if extra_per_gap > 0.0 {
            input.max_width
        } else {
            natural_width
        };
        lines.push(ReflowLine {
            text: trimmed.to_string(),
            byte_range: (*start, trimmed_end),
            x: offset_x,
            baseline_y: *baseline_y,
            width,
            glyphs,
        });
    }

    let computed_height = if height > 0.0 {
        height
    } else {
        lines.len() as f32 * input.line_height_pt
    };
    let overflow = input
        .max_height
        .map(|mh| computed_height > mh + 0.25)
        .unwrap_or(false);
    Ok(ReflowResult {
        line_count: lines.len(),
        lines,
        width: input.max_width,
        height: computed_height,
        overflow,
        engine,
    })
}

thread_local! {
    /// One FontContext per unique font program, so two subsets sharing a family
    /// name can never shadow each other. The layout scratch space is reused.
    static FONT_CONTEXTS: RefCell<HashMap<u64, FontContext>> = RefCell::new(HashMap::new());
    static LAYOUT_CX: RefCell<LayoutContext<[u8; 4]>> = RefCell::new(LayoutContext::new());
}

#[allow(clippy::type_complexity)]
fn parley_line_ranges(input: &ReflowInput) -> Result<(Vec<(usize, usize)>, Vec<f32>, f32)> {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    input.font_bytes.hash(&mut hasher);
    let font_key = hasher.finish();
    let family = if input.font_family.trim().is_empty() {
        "sans-serif".to_string()
    } else {
        input.font_family.clone()
    };
    FONT_CONTEXTS.with(|contexts| {
        let mut map = contexts.borrow_mut();
        let font_cx = map.entry(font_key).or_insert_with(|| {
            let mut collection = parley::fontique::Collection::new(parley::fontique::CollectionOptions {
                shared: false,
                system_fonts: false,
            });
            let blob = peniko::Blob::new(Arc::new(input.font_bytes.clone()));
            collection.register_fonts(blob, None);
            FontContext {
                collection,
                source_cache: parley::fontique::SourceCache::default(),
            }
        });
        LAYOUT_CX.with(|layout_cell| {
            let mut layout_cx = layout_cell.borrow_mut();
            let mut builder = layout_cx.ranged_builder(font_cx, &input.text, 1.0, false);
            builder.push_default(StyleProperty::FontFamily(FontFamily::named(family.as_str())));
            builder.push_default(StyleProperty::FontSize(input.font_size_pt));
            builder.push_default(StyleProperty::LineHeight(LineHeight::Absolute(input.line_height_pt)));
            builder.push_default(StyleProperty::LetterSpacing(input.letter_spacing_pt));
            builder.push_default(StyleProperty::WordSpacing(input.word_spacing_pt));
            let mut layout = builder.build(&input.text);
            layout.break_all_lines(Some(input.max_width));
            let mut ranges = Vec::new();
            let mut baselines = Vec::new();
            for line in layout.lines() {
                let r = line.text_range();
                ranges.push((r.start, r.end));
                baselines.push(line.metrics().baseline);
            }
            if ranges.is_empty() {
                return Err(PdfDecompError::Reflow("parley produced no lines".into()));
            }
            Ok((ranges, baselines, layout.height()))
        })
    })
}

fn fallback_line_ranges(input: &ReflowInput, face: &ttf_parser::Face<'_>) -> Vec<(usize, usize)> {
    let text = &input.text;
    if text.is_empty() {
        return vec![(0, 0)];
    }
    let upem = face.units_per_em() as f32;
    let mut breaks: Vec<usize> = linebreaks(text)
        .filter(|(_, op)| *op == BreakOpportunity::Allowed)
        .map(|(idx, _)| idx)
        .collect();
    if breaks.last().copied() != Some(text.len()) {
        breaks.push(text.len());
    }
    let measure = |s: &str| -> f32 {
        s.chars()
            .map(|ch| {
                let w = face
                    .glyph_index(ch)
                    .and_then(|g| face.glyph_hor_advance(g))
                    .map(|a| a as f32 / upem * input.font_size_pt)
                    .unwrap_or(input.font_size_pt * 0.5);
                w + input.letter_spacing_pt
                    + if ch == ' ' { input.word_spacing_pt } else { 0.0 }
            })
            .sum()
    };
    let mut ranges = Vec::new();
    let mut start = 0usize;
    let mut last_fit = 0usize;
    for &b in &breaks {
        if b <= start {
            continue;
        }
        let w = measure(&text[start..b]);
        if w <= input.max_width || last_fit == start {
            last_fit = b;
        } else {
            ranges.push((start, last_fit));
            start = last_fit;
            last_fit = b;
        }
    }
    if start < text.len() {
        ranges.push((start, text.len()));
    }
    if ranges.is_empty() {
        ranges.push((0, text.len()));
    }
    ranges
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fallback_wraps_long_text() {
        let font_bytes = std::fs::read("../../assets/fallback-font.ttf").unwrap_or_default();
        if font_bytes.is_empty() {
            return;
        }
        let input = ReflowInput {
            text: "The quick brown fox jumps over the lazy dog. ".repeat(8),
            max_width: 200.0,
            max_height: None,
            font_size_pt: 12.0,
            line_height_pt: 16.0,
            letter_spacing_pt: 0.0,
            word_spacing_pt: 0.0,
            align: TextAlign::Left,
            font_family: "Noto Sans SC".into(),
            font_bytes,
        };
        let res = reflow_text(&input).unwrap();
        assert!(res.lines.len() > 2);
        assert!(res.height > 0.0);
    }
}
