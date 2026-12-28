use std::collections::BTreeMap;

use crate::ir::{GlyphNode, SemanticBlock};
use crate::parser::cmap::hex_upper;
use crate::parser::tokenizer::Operation;
use crate::reflow::ReflowResult;

pub fn fmt_num(v: f32) -> String {
    if !v.is_finite() {
        return "0".to_string();
    }
    let s = format!("{:.4}", v);
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s.is_empty() || s == "-0" {
        "0".to_string()
    } else {
        s.to_string()
    }
}

fn rgb_components(rgba: [u8; 4]) -> (f32, f32, f32) {
    (rgba[0] as f32 / 255.0, rgba[1] as f32 / 255.0, rgba[2] as f32 / 255.0)
}

/// Emit a single original glyph at its exact origin, optionally shifted vertically.
/// Using one `Tm` per glyph preserves the original kerning/spacing and avoids
/// re-encoding the original font's text runs.
pub fn emit_original_glyph(g: &GlyphNode, dy: f32) -> String {
    let (r, gg, b) = rgb_components(g.color_rgba);
    let rad = g.rotation_deg.to_radians();
    let (sin, cos) = rad.sin_cos();
    let tz = (g.horizontal_scale * 100.0).clamp(1.0, 1000.0);
    format!(
        "q BT /{} {} Tf {} Tz {} {} {} rg {} {} {} {} {} {} Tm <{}> Tj ET Q\n",
        g.font_resource,
        fmt_num(g.font_size_pt),
        fmt_num(tz),
        fmt_num(r),
        fmt_num(gg),
        fmt_num(b),
        fmt_num(cos),
        fmt_num(sin),
        fmt_num(-sin),
        fmt_num(cos),
        fmt_num(g.origin_x),
        fmt_num(g.origin_y + dy),
        hex_upper(&g.raw_code),
    )
}

/// Emit an advance-only TJ operation that preserves the text matrix after a
/// text-showing operation has been removed.
pub fn emit_advance_op(op: &Operation, advance: f32, font_size: f32, h_scale: f32) -> String {
    let denom = font_size * h_scale;
    let num = if denom.abs() > 1e-6 {
        -advance * 1000.0 / denom
    } else {
        0.0
    };
    match op.operator.as_str() {
        "Tj" | "TJ" => {
            if advance.abs() < 1e-4 {
                String::new()
            } else {
                format!("[{}] TJ\n", fmt_num(num))
            }
        }
        "'" => format!("T* [{}] TJ\n", fmt_num(num)),
        "\"" => {
            let aw = op.operands.first().and_then(|o| o.as_f32()).unwrap_or(0.0);
            let ac = op.operands.get(1).and_then(|o| o.as_f32()).unwrap_or(0.0);
            format!(
                "{} {} T* [{}] TJ\n",
                fmt_num(aw),
                fmt_num(ac),
                fmt_num(num)
            )
        }
        _ => String::new(),
    }
}

#[derive(Debug, Clone)]
pub struct GlyphEncoder {
    pub resource_name: String,
    pub unicode_to_code: BTreeMap<char, Vec<u8>>,
    pub tz: f32,
}

impl GlyphEncoder {
    pub fn encode(&self, ch: char) -> Option<Vec<u8>> {
        self.unicode_to_code.get(&ch).cloned()
    }
}

#[derive(Debug, Clone)]
pub struct FallbackEncoder {
    pub resource_name: String,
    pub char_to_gid: BTreeMap<char, u16>,
    pub tz: f32,
}

impl FallbackEncoder {
    pub fn encode(&self, ch: char) -> Option<Vec<u8>> {
        self.char_to_gid.get(&ch).map(|gid| gid.to_be_bytes().to_vec())
    }
}

/// Emit new text for a reflowed block. Each glyph is placed at its exact reflow
/// coordinate with a per-glyph `Tm`; original font codes are reused where
/// available and the fallback subset is used for missing glyphs.
pub fn emit_reflowed_block(
    block: &SemanticBlock,
    reflow: &ReflowResult,
    original: Option<&GlyphEncoder>,
    fallback: Option<&FallbackEncoder>,
) -> Result<String, String> {
    let mut out = String::new();
    let (r, g, b) = rgb_components(block.style_profile.color_rgba);
    let block_top = block.bbox.y1;
    for line in &reflow.lines {
        for glyph in &line.glyphs {
            if glyph.ch.is_whitespace() {
                continue;
            }
            let (resource, code, tz) = if let Some(enc) = original {
                if let Some(code) = enc.encode(glyph.ch) {
                    (enc.resource_name.as_str(), code, enc.tz)
                } else if let Some(fb) = fallback {
                    let Some(code) = fb.encode(glyph.ch) else {
                        return Err(format!("fallback font has no glyph for U+{:04X}", glyph.ch as u32));
                    };
                    (fb.resource_name.as_str(), code, fb.tz)
                } else {
                    return Err(format!("no font can encode U+{:04X}", glyph.ch as u32));
                }
            } else if let Some(fb) = fallback {
                let Some(code) = fb.encode(glyph.ch) else {
                    return Err(format!("fallback font has no glyph for U+{:04X}", glyph.ch as u32));
                };
                (fb.resource_name.as_str(), code, fb.tz)
            } else {
                return Err(format!("no font can encode U+{:04X}", glyph.ch as u32));
            };
            let x = block.bbox.x0 + glyph.x;
            let y = block_top - line.baseline_y;
            out.push_str(&format!(
                "q BT /{} {} Tf {} Tz {} {} {} rg 1 0 0 1 {} {} Tm <{}> Tj ET Q\n",
                resource,
                fmt_num(block.style_profile.font_size_pt),
                fmt_num(tz),
                fmt_num(r),
                fmt_num(g),
                fmt_num(b),
                fmt_num(x),
                fmt_num(y),
                hex_upper(&code),
            ));
        }
    }
    Ok(out)
}
