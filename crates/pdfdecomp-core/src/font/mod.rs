use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::hash::{Hash, Hasher};
use std::sync::OnceLock;

use allsorts::binary::read::ReadScope;
use allsorts::font::{Font as AllsortsFont, MatchingPresentation};
use allsorts::font_data::FontData;
use allsorts::subset::{subset, CmapTarget, SubsetProfile};

use crate::error::{PdfDecompError, Result};

pub const FALLBACK_SANS_BYTES: &[u8] = include_bytes!("../../../../assets/fallback-sans.ttf");
pub const FALLBACK_SERIF_BYTES: &[u8] = include_bytes!("../../../../assets/fallback-serif.ttf");

pub struct FallbackFont {
    pub bytes: Vec<u8>,
    pub family: String,
    pub fontdue: OnceLock<fontdue::Font>,
    pub is_serif: bool,
}

static SANS: OnceLock<FallbackFont> = OnceLock::new();
static SERIF: OnceLock<FallbackFont> = OnceLock::new();

pub fn fallback_font(serif: bool) -> &'static FallbackFont {
    if serif {
        SERIF.get_or_init(|| FallbackFont::from_bytes(FALLBACK_SERIF_BYTES.to_vec(), true))
    } else {
        SANS.get_or_init(|| FallbackFont::from_bytes(FALLBACK_SANS_BYTES.to_vec(), false))
    }
}

impl FallbackFont {
    pub fn from_bytes(bytes: Vec<u8>, is_serif: bool) -> Self {
        let family = family_name_from_bytes(&bytes).unwrap_or_else(|| {
            if is_serif {
                "Noto Serif SC".to_string()
            } else {
                "Noto Sans SC".to_string()
            }
        });
        Self {
            bytes,
            family,
            fontdue: OnceLock::new(),
            is_serif,
        }
    }

    /// Lazily parse the fontdue rasterizer; metrics and subsetting do not need it.
    pub fn fontdue(&self) -> &fontdue::Font {
        self.fontdue.get_or_init(|| {
            fontdue::Font::from_bytes(self.bytes.as_slice(), fontdue::FontSettings::default())
                .expect("bundled fallback font must parse")
        })
    }

    pub fn advance(&self, ch: char, font_size: f32) -> f32 {
        ttf_advance_1000(&self.bytes, ch)
            .map(|w| w / 1000.0 * font_size)
            .unwrap_or(font_size * 0.5)
    }

    pub fn has_char(&self, ch: char) -> bool {
        ttf_has_char(&self.bytes, ch)
    }
}

pub fn ttf_has_char(bytes: &[u8], ch: char) -> bool {
    ttf_parser::Face::parse(bytes, 0)
        .ok()
        .and_then(|face| face.glyph_index(ch))
        .is_some()
}

pub fn ttf_advance_1000(bytes: &[u8], ch: char) -> Option<f32> {
    let face = ttf_parser::Face::parse(bytes, 0).ok()?;
    let gid = face.glyph_index(ch)?;
    let adv = face.glyph_hor_advance(gid)? as f32;
    let upem = face.units_per_em() as f32;
    if upem <= 0.0 {
        None
    } else {
        Some(adv / upem * 1000.0)
    }
}

/// Extract ascent/descent/cap-height/bbox in 1000-unit glyph space using ttf-parser.
pub fn ttf_metrics_1000(bytes: &[u8]) -> Option<(f32, f32, f32, [f32; 4])> {
    let face = ttf_parser::Face::parse(bytes, 0).ok()?;
    let upem = face.units_per_em() as f32;
    if upem <= 0.0 {
        return None;
    }
    let scale = 1000.0 / upem;
    let ascent = face.ascender() as f32 * scale;
    let descent = face.descender() as f32 * scale;
    let cap_height = face.capital_height().map(|v| v as f32 * scale).unwrap_or(700.0);
    let b = face.global_bounding_box();
    let bbox = [
        b.x_min as f32 * scale,
        b.y_min as f32 * scale,
        b.x_max as f32 * scale,
        b.y_max as f32 * scale,
    ];
    Some((ascent, descent, cap_height, bbox))
}

pub fn family_name_from_bytes(bytes: &[u8]) -> Option<String> {
    let face = ttf_parser::Face::parse(bytes, 0).ok()?;
    for name in face.names() {
        if name.name_id == ttf_parser::name_id::FAMILY {
            if let Some(s) = name.to_string() {
                if !s.trim().is_empty() {
                    return Some(s);
                }
            }
        }
    }
    None
}

pub fn fontdue_from_bytes(bytes: &[u8]) -> Option<fontdue::Font> {
    fontdue::Font::from_bytes(bytes, fontdue::FontSettings::default()).ok()
}

pub fn is_serif_font_name(name: &str) -> bool {
    let lower = name.to_lowercase();
    lower.contains("serif")
        || lower.contains("times")
        || lower.contains("song")
        || lower.contains("simsun")
        || lower.contains("ming")
        || lower.contains("宋")
        || lower.contains("roman")
}

#[derive(Debug, Clone)]
pub struct SubsetFont {
    pub bytes: Vec<u8>,
    pub char_to_gid: BTreeMap<char, u16>,
    pub glyph_order: Vec<u16>,
    pub missing: Vec<char>,
}

thread_local! {
    static SUBSET_CACHE: RefCell<HashMap<(u64, String), SubsetFont>> = RefCell::new(HashMap::new());
}

fn font_fingerprint(bytes: &[u8]) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    bytes.len().hash(&mut hasher);
    let head = &bytes[..bytes.len().min(256)];
    head.hash(&mut hasher);
    let tail_start = bytes.len().saturating_sub(256);
    bytes[tail_start..].hash(&mut hasher);
    let mid_start = bytes.len() / 2;
    let mid_end = (mid_start + 256).min(bytes.len());
    bytes[mid_start..mid_end].hash(&mut hasher);
    hasher.finish()
}

/// Subset a TrueType/OpenType font to the glyphs needed for `text`, using allsorts.
/// Results are memoized by font fingerprint + character set for interactive edits.
pub fn subset_font(font_bytes: &[u8], text: &str) -> Result<SubsetFont> {
    let key = (font_fingerprint(font_bytes), text.to_string());
    if let Some(cached) = SUBSET_CACHE.with(|c| c.borrow().get(&key).cloned()) {
        return Ok(cached);
    }
    let result = subset_font_uncached(font_bytes, text)?;
    SUBSET_CACHE.with(|c| {
        c.borrow_mut().insert(key, result.clone());
    });
    Ok(result)
}

fn subset_font_uncached(font_bytes: &[u8], text: &str) -> Result<SubsetFont> {
    let font_data = ReadScope::new(font_bytes)
        .read::<FontData<'_>>()
        .map_err(|e| PdfDecompError::Font(format!("allsorts parse: {e}")))?;
    let mut last_err = None;
    for index in 0..8usize {
        let provider = match font_data.table_provider(index) {
            Ok(p) => p,
            Err(e) => {
                last_err = Some(format!("table_provider({index}): {e}"));
                continue;
            }
        };
        let mut font = match AllsortsFont::new(provider) {
            Ok(f) => f,
            Err(e) => {
                last_err = Some(format!("Font::new({index}): {e}"));
                continue;
            }
        };
        let mut glyph_order: Vec<u16> = vec![0];
        let mut char_to_gid: BTreeMap<char, u16> = BTreeMap::new();
        let mut missing = Vec::new();
        for ch in text.chars() {
            if char_to_gid.contains_key(&ch) {
                continue;
            }
            let (gid, _) = font.lookup_glyph_index(ch, MatchingPresentation::NotRequired, None);
            if gid == 0 {
                missing.push(ch);
                continue;
            }
            if let Some(pos) = glyph_order.iter().position(|&g| g == gid) {
                char_to_gid.insert(ch, pos as u16);
            } else {
                let new_gid = glyph_order.len() as u16;
                glyph_order.push(gid);
                char_to_gid.insert(ch, new_gid);
            }
        }
        let provider = font_data
            .table_provider(index)
            .map_err(|e| PdfDecompError::Font(format!("table_provider({index}) second pass: {e}")))?;
        let subset_bytes = subset(
            &provider,
            &glyph_order,
            &SubsetProfile::Pdf,
            CmapTarget::Unicode,
        )
        .map_err(|e| PdfDecompError::Font(format!("allsorts subset: {e}")))?;
        return Ok(SubsetFont {
            bytes: subset_bytes,
            char_to_gid,
            glyph_order,
            missing,
        });
    }
    Err(PdfDecompError::Font(format!(
        "unable to parse font for subsetting: {}",
        last_err.unwrap_or_else(|| "unknown error".into())
    )))
}

/// Compute the horizontal scale factor `Tz` (in percent, clamped to 96..=104)
/// that aligns a fallback font's average width with the original font.
pub fn compute_tz_scale(original_avg_width: f32, fallback_avg_width: f32) -> f32 {
    if original_avg_width <= 0.0 || fallback_avg_width <= 0.0 {
        return 100.0;
    }
    let ratio = original_avg_width / fallback_avg_width * 100.0;
    ratio.clamp(96.0, 104.0)
}

/// Average advance width (in 1/1000 em) of the characters in `text`.
pub fn average_advance_1000(font_bytes: &[u8], text: &str) -> f32 {
    let chars: Vec<char> = text.chars().filter(|c| !c.is_whitespace()).collect();
    if chars.is_empty() {
        return 500.0;
    }
    let Ok(face) = ttf_parser::Face::parse(font_bytes, 0) else {
        return 500.0;
    };
    let upem = face.units_per_em() as f32;
    if upem <= 0.0 {
        return 500.0;
    }
    let sum: f32 = chars
        .iter()
        .map(|c| {
            face.glyph_index(*c)
                .and_then(|g| face.glyph_hor_advance(g))
                .map(|a| a as f32 / upem * 1000.0)
                .unwrap_or(500.0)
        })
        .sum();
    sum / chars.len() as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fallback_fonts_cover_ocr_charsets() {
        let primary = include_str!("../../../../assets/ocr-cjk.txt");
        let extra = include_str!("../../../../assets/ocr-cjk-extra.txt");
        for serif in [false, true] {
            let f = fallback_font(serif);
            let missing: String = primary
                .chars()
                .chain(extra.chars())
                .filter(|c| !c.is_whitespace() && !f.has_char(*c))
                .collect();
            assert!(missing.is_empty(), "missing OCR chars (serif={serif}): {missing}");
        }
    }

    #[test]
    fn fallback_font_has_rare_glyphs() {
        let f = fallback_font(false);
        for ch in "龘靐齉爩䶮中文ABC".chars() {
            assert!(f.has_char(ch), "missing {ch}");
        }
    }

    #[test]
    fn fallback_font_covers_latin_greek_cyrillic() {
        for serif in [false, true] {
            let f = fallback_font(serif);
            for ch in "éüßñĀđĒĚĨŃŌŒŨŪαβγΩПривет".chars() {
                assert!(f.has_char(ch), "missing {ch} (serif={serif})");
            }
        }
    }

    #[test]
    fn subsets_fallback_font() {
        let f = fallback_font(false);
        let sub = subset_font(&f.bytes, "Hello 世界 龘").unwrap();
        assert!(sub.missing.is_empty());
        assert!(sub.bytes.len() < f.bytes.len());
        assert_eq!(sub.char_to_gid.len(), 8);
        let parsed = fontdue_from_bytes(&sub.bytes);
        assert!(parsed.is_some());
    }

    #[test]
    fn fallback_font_reports_missing_and_rejects_invalid_bytes() {
        let f = fallback_font(false);
        let sub = subset_font(&f.bytes, "A😀").unwrap();
        assert!(sub.missing.contains(&'😀'));
        assert!(!sub.char_to_gid.contains_key(&'😀'));
        assert!(sub.char_to_gid.contains_key(&'A'));
        assert!(subset_font(b"not a font", "abc").is_err());
    }

    #[test]
    fn fallback_font_covers_common_cjk_and_punctuation() {
        let f = fallback_font(false);
        for ch in "的一是在不了有和人这中大为上个国我以要他时来用们生到作地于出就分对成会可主发年动同工也能下过子说产种面而方后多定行学法所民得经十三之进着等部度家电力里如水化高自二理起小物现实加量都两体制机当使点从业本去把性好应开它合还因由其些然前外天政四日那社义事平形相全表间样与关各重新线内数正心反你明看原又么利比或但质气第向道命此变条只没结解问意建月公无系军很情者最立代想已通并提直题党程展五果料象员革位入常文总次品式活设及管特件长求老头基资边流路级少图山统接知较将组见计别她手角期根论运农指几九区强放决西被干做必战先回则任取据处队南给色光门即保治北造百规热领七海口东导器压志世金增争济阶油思术极交受联什认六共权收证改清己美再采转更单风切打白教速花带安场身车例真务具万每目至达走积示议声报斗完类八离华名确才科张信马节话米整空元况今集温传土许步群广石记需段研界拉林律叫且究观越织装影算低持音众书布复容儿须际商非验连断深难近矿千周委素技备半办青省列习响约支般史感劳便团往酸历市克何除消构府称太准精值号率族维划选标写存候毛亲快效斯院查江型眼王按格养易置派层片始却专状育厂京识适属圆包火住调满县局照参红细引听该铁价严龙飞，。！？；：、“”‘’（）《》【】".chars() {
            assert!(f.has_char(ch), "missing {ch}");
        }
    }

    #[test]
    fn tz_is_clamped() {
        assert_eq!(compute_tz_scale(500.0, 500.0), 100.0);
        assert_eq!(compute_tz_scale(900.0, 500.0), 104.0);
        assert_eq!(compute_tz_scale(100.0, 500.0), 96.0);
    }
}
