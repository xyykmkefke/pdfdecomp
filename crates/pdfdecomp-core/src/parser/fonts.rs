use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, OnceLock};

use lopdf::{Dictionary, Document, Object, ObjectId};

use crate::error::{PdfDecompError, Result};
use crate::ir::{EmbeddedFontMeta, FontMetrics};

use super::cmap::ToUnicodeMap;
use super::encoding::{glyph_name_to_char, mac_roman_char, standard_char, win_ansi_char};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FontEncodingKind {
    Simple,
    IdentityH,
    Unknown,
}

#[derive(Debug, Clone)]
pub enum SimpleEncoding {
    WinAnsi,
    MacRoman,
    Standard,
    Custom(BTreeMap<u8, char>),
}

impl SimpleEncoding {
    pub fn decode(&self, code: u8) -> Option<char> {
        match self {
            SimpleEncoding::WinAnsi => win_ansi_char(code),
            SimpleEncoding::MacRoman => mac_roman_char(code),
            SimpleEncoding::Standard => standard_char(code),
            SimpleEncoding::Custom(map) => map.get(&code).copied(),
        }
    }

    pub fn encode(&self, ch: char) -> Option<u8> {
        match self {
            SimpleEncoding::WinAnsi => (0u8..=255).find(|&c| win_ansi_char(c) == Some(ch)),
            SimpleEncoding::MacRoman => (0u8..=255).find(|&c| mac_roman_char(c) == Some(ch)),
            SimpleEncoding::Standard => (0u8..=255).find(|&c| standard_char(c) == Some(ch)),
            SimpleEncoding::Custom(map) => map.iter().find(|(_, &v)| v == ch).map(|(&k, _)| k),
        }
    }
}

#[derive(Debug, Clone)]
pub struct DecodedGlyph {
    pub code: Vec<u8>,
    pub unicode: String,
    pub width_1000: f32,
    pub is_space: bool,
}

pub struct ParsedFont {
    pub meta: EmbeddedFontMeta,
    pub resource_name: String,
    pub encoding_kind: FontEncodingKind,
    pub simple_encoding: SimpleEncoding,
    pub to_unicode: Option<ToUnicodeMap>,
    pub widths: BTreeMap<u32, f32>,
    pub default_width: f32,
    pub is_cid: bool,
    pub font_bytes: Vec<u8>,
    pub fontdue: OnceLock<Option<fontdue::Font>>,
    pub is_editable: bool,
    pub unicode_to_code: BTreeMap<char, Vec<u8>>,
    pub code_to_unicode: BTreeMap<Vec<u8>, String>,
    pub metrics: FontMetrics,
    pub ascent_ratio: f32,
    pub descent_ratio: f32,
    pub avg_width_ratio: f32,
    pub base_font: String,
    pub cid_to_gid: Option<Vec<u16>>,
    pub gid_to_cid: BTreeMap<u16, u16>,
    pub reverse_cmap: OnceLock<BTreeMap<u16, char>>,
}

impl ParsedFont {
    pub fn reverse_cmap(&self) -> &BTreeMap<u16, char> {
        self.reverse_cmap.get_or_init(|| {
            if self.font_bytes.is_empty() {
                BTreeMap::new()
            } else {
                reverse_cmap_from_font(&self.font_bytes)
            }
        })
    }

    pub fn fontdue(&self) -> Option<&fontdue::Font> {
        if self.font_bytes.is_empty() {
            return None;
        }
        self.fontdue
            .get_or_init(|| fontdue::Font::from_bytes(self.font_bytes.as_slice(), fontdue::FontSettings::default()).ok())
            .as_ref()
    }

    pub fn decode_string(&self, bytes: &[u8]) -> Vec<DecodedGlyph> {
        let mut out = Vec::new();
        if self.is_cid {
            let mut i = 0usize;
            while i < bytes.len() {
                let len = if i + 2 <= bytes.len() { 2 } else { 1 };
                let code = bytes[i..i + len].to_vec();
                i += len;
                let unicode = self.decode_code(&code).unwrap_or_else(|| "\u{FFFD}".to_string());
                let width = self.glyph_width(&code);
                let is_space = unicode == " " || unicode == "\u{00A0}";
                out.push(DecodedGlyph {
                    code,
                    unicode,
                    width_1000: width,
                    is_space,
                });
            }
        } else {
            for &b in bytes {
                let code = vec![b];
                let unicode = self.decode_code(&code).unwrap_or_else(|| "\u{FFFD}".to_string());
                let width = self.glyph_width(&code);
                let is_space = unicode == " " || b == 32;
                out.push(DecodedGlyph {
                    code,
                    unicode,
                    width_1000: width,
                    is_space,
                });
            }
        }
        out
    }

    pub fn decode_code(&self, code: &[u8]) -> Option<String> {
        if let Some(tu) = &self.to_unicode {
            if let Some(s) = tu.decode_code(code) {
                return Some(s.to_string());
            }
        }
        if self.is_cid {
            let cid = if code.len() == 2 {
                ((code[0] as u16) << 8) | code[1] as u16
            } else {
                return None;
            };
            let gid = match &self.cid_to_gid {
                Some(map) => *map.get(cid as usize).unwrap_or(&0),
                None => cid,
            };
            return self.reverse_cmap().get(&gid).map(|c| c.to_string());
        }
        let b = *code.first()?;
        self.simple_encoding.decode(b).map(|c| c.to_string())
    }

    pub fn encode_char(&self, ch: char) -> Option<Vec<u8>> {
        if let Some(code) = self.unicode_to_code.get(&ch) {
            return Some(code.clone());
        }
        if self.is_cid {
            let gid = self.reverse_cmap().iter().find(|(_, &c)| c == ch).map(|(&g, _)| g)?;
            if let Some(cid) = self.gid_to_cid.get(&gid) {
                return Some(cid.to_be_bytes().to_vec());
            }
            if self.cid_to_gid.is_none() {
                return Some(gid.to_be_bytes().to_vec());
            }
            return None;
        }
        self.simple_encoding.encode(ch).map(|b| vec![b])
    }

    pub fn glyph_width(&self, code: &[u8]) -> f32 {
        let key = if self.is_cid {
            if code.len() == 2 {
                ((code[0] as u32) << 8) | code[1] as u32
            } else {
                0
            }
        } else {
            code.first().copied().unwrap_or(0) as u32
        };
        if let Some(w) = self.widths.get(&key) {
            return *w;
        }
        if let Some(font) = self.fontdue() {
            if let Some(ch) = self.decode_code(code).and_then(|s| s.chars().next()) {
                let m = font.metrics(ch, 1000.0);
                if m.advance_width > 0.0 {
                    return m.advance_width;
                }
            }
        }
        self.default_width
    }

    pub fn advance_pt(&self, code: &[u8], font_size: f32, tz: f32) -> f32 {
        self.glyph_width(code) / 1000.0 * font_size * tz
    }

    pub fn has_glyph(&self, ch: char) -> bool {
        self.encode_char(ch).is_some()
    }
}

/// Parse page fonts with a document-wide cache keyed by font object id.
/// This avoids re-parsing embedded font programs and reverse cmaps for every page.
pub fn parse_page_fonts_cached(
    doc: &Document,
    page_id: ObjectId,
    cache: &mut HashMap<ObjectId, Arc<ParsedFont>>,
) -> Result<BTreeMap<String, Arc<ParsedFont>>> {
    let (direct, ids) = doc
        .get_page_resources(page_id)
        .map_err(|e| PdfDecompError::Pdf(format!("get_page_resources: {e}")))?;
    let mut resource_dicts: Vec<&Dictionary> = Vec::new();
    if let Some(d) = direct {
        resource_dicts.push(d);
    }
    for id in ids {
        if let Ok(d) = doc.get_dictionary(id) {
            resource_dicts.push(d);
        }
    }
    let mut out: BTreeMap<String, Arc<ParsedFont>> = BTreeMap::new();
    for resources in resource_dicts {
        let Ok(font_obj) = resources.get(b"Font") else {
            continue;
        };
        let Some(font_dict) = deref(doc, font_obj).and_then(|o| o.as_dict().ok()) else {
            continue;
        };
        for (name_bytes, value) in font_dict.iter() {
            let name = String::from_utf8_lossy(name_bytes).into_owned();
            if out.contains_key(&name) {
                continue;
            }
            match value {
                Object::Reference(id) => {
                    if let Some(cached) = cache.get(id) {
                        out.insert(name, Arc::clone(cached));
                    } else if let Ok(dict) = doc.get_dictionary(*id) {
                        if let Ok(font) = parse_font(doc, &name, dict) {
                            let arc = Arc::new(font);
                            cache.insert(*id, Arc::clone(&arc));
                            out.insert(name, arc);
                        }
                    }
                }
                Object::Dictionary(dict) => {
                    if let Ok(font) = parse_font(doc, &name, dict) {
                        out.insert(name, Arc::new(font));
                    }
                }
                _ => {}
            }
        }
    }
    Ok(out)
}

pub fn parse_page_fonts(doc: &Document, page_id: ObjectId) -> Result<Vec<ParsedFont>> {
    let fonts = doc
        .get_page_fonts(page_id)
        .map_err(|e| PdfDecompError::Pdf(format!("get_page_fonts: {e}")))?;
    let mut out = Vec::new();
    for (name_bytes, dict) in fonts {
        let name = String::from_utf8_lossy(&name_bytes).into_owned();
        match parse_font(doc, &name, dict) {
            Ok(font) => out.push(font),
            Err(err) => {
                // Keep a non-editable placeholder so decoding can still report unknown glyphs.
                let base = dict_name(dict, b"BaseFont").unwrap_or_else(|| "Unknown".to_string());
                let meta = EmbeddedFontMeta {
                    font_id: format!("{name}::{base}"),
                    resource_name: name.clone(),
                    base_font: base.clone(),
                    subtype: dict_name(dict, b"Subtype").unwrap_or_else(|| "Unknown".to_string()),
                    embedded: false,
                    font_file_kind: None,
                    metrics: FontMetrics::default(),
                    glyph_count: 0,
                    unicode_count: 0,
                    is_subset: false,
                    bytes_len: 0,
                    font_bytes: Vec::new(),
                    unicode_to_code: BTreeMap::new(),
                    code_to_unicode: BTreeMap::new(),
                    widths: BTreeMap::new(),
                    default_width: 500.0,
                    is_cid: false,
                };
                let _ = err;
                out.push(ParsedFont {
                    meta,
                    resource_name: name,
                    encoding_kind: FontEncodingKind::Unknown,
                    simple_encoding: SimpleEncoding::WinAnsi,
                    to_unicode: None,
                    widths: BTreeMap::new(),
                    default_width: 500.0,
                    is_cid: false,
                    font_bytes: Vec::new(),
                    fontdue: OnceLock::new(),
                    is_editable: false,
                    unicode_to_code: BTreeMap::new(),
                    code_to_unicode: BTreeMap::new(),
                    metrics: FontMetrics::default(),
                    ascent_ratio: 0.88,
                    descent_ratio: -0.22,
                    avg_width_ratio: 0.5,
                    base_font: base,
                    cid_to_gid: None,
                    gid_to_cid: BTreeMap::new(),
                    reverse_cmap: OnceLock::new(),
                });
            }
        }
    }
    Ok(out)
}

fn parse_font(doc: &Document, resource_name: &str, dict: &Dictionary) -> Result<ParsedFont> {
    let subtype = dict_name(dict, b"Subtype").unwrap_or_else(|| "Unknown".to_string());
    let base_font = dict_name(dict, b"BaseFont").unwrap_or_else(|| "Unknown".to_string());
    let is_cid = subtype == "Type0";
    let is_type3 = subtype == "Type3";

    let descendant = if is_cid {
        dict.get(b"DescendantFonts")
            .ok()
            .and_then(|o| deref(doc, o))
            .and_then(|o| o.as_array().ok())
            .and_then(|arr| arr.first())
            .and_then(|o| deref(doc, o))
            .and_then(|o| o.as_dict().ok())
    } else {
        None
    };
    let cid_dict = descendant.unwrap_or(dict);

    let descriptor = cid_dict
        .get(b"FontDescriptor")
        .ok()
        .and_then(|o| deref(doc, o))
        .and_then(|o| o.as_dict().ok())
        .or_else(|| {
            dict.get(b"FontDescriptor")
                .ok()
                .and_then(|o| deref(doc, o))
                .and_then(|o| o.as_dict().ok())
        });

    let mut font_bytes = Vec::new();
    let mut font_file_kind = None;
    if let Some(desc) = descriptor {
        for (key, kind) in [
            (b"FontFile2".as_slice(), "FontFile2"),
            (b"FontFile3".as_slice(), "FontFile3"),
            (b"FontFile".as_slice(), "FontFile"),
        ] {
            if let Ok(obj) = desc.get(key) {
                if let Some(bytes) = stream_bytes(doc, obj) {
                    if !bytes.is_empty() {
                        font_bytes = bytes;
                        font_file_kind = Some(kind.to_string());
                        break;
                    }
                }
            }
        }
    }

    let fontdue: OnceLock<Option<fontdue::Font>> = OnceLock::new();

    let reverse_cmap: OnceLock<BTreeMap<u16, char>> = OnceLock::new();

    let to_unicode = dict
        .get(b"ToUnicode")
        .ok()
        .and_then(|o| stream_bytes(doc, o))
        .and_then(|bytes| ToUnicodeMap::parse(&bytes).ok());

    let (encoding_kind, simple_encoding) = if is_cid {
        let enc_name = dict
            .get(b"Encoding")
            .ok()
            .and_then(|o| deref(doc, o))
            .and_then(|o| o.as_name().ok())
            .map(|n| String::from_utf8_lossy(n).into_owned());
        let kind = match enc_name.as_deref() {
            Some("Identity-H") | Some("Identity-V") => FontEncodingKind::IdentityH,
            _ => {
                if to_unicode.is_some() {
                    FontEncodingKind::IdentityH
                } else {
                    FontEncodingKind::Unknown
                }
            }
        };
        (kind, SimpleEncoding::WinAnsi)
    } else {
        parse_simple_encoding(doc, dict)
    };

    let mut widths = BTreeMap::new();
    let mut default_width = if is_cid { 1000.0 } else { 500.0 };
    if is_cid {
        if let Ok(dw) = cid_dict.get(b"DW").and_then(obj_f32) {
            default_width = dw;
        }
        if let Ok(w_obj) = cid_dict.get(b"W") {
            if let Some(arr) = deref(doc, w_obj).and_then(|o| o.as_array().ok()) {
                parse_cid_widths(arr, &mut widths);
            }
        }
    } else {
        if let Some(desc) = descriptor {
            if let Ok(mw) = desc.get(b"MissingWidth").and_then(obj_f32) {
                default_width = mw;
            }
        }
        let first_char = dict.get(b"FirstChar").ok().and_then(obj_i64).unwrap_or(0) as u32;
        if let Ok(w_obj) = dict.get(b"Widths") {
            if let Some(arr) = deref(doc, w_obj).and_then(|o| o.as_array().ok()) {
                for (i, obj) in arr.iter().enumerate() {
                    if let Ok(w) = obj_f32(obj) {
                        widths.insert(first_char + i as u32, w);
                    }
                }
            }
        }
    }

    let cid_to_gid = if is_cid {
        match cid_dict.get(b"CIDToGIDMap") {
            Ok(Object::Name(n)) if n.as_slice() == b"Identity" => None,
            Ok(obj) => stream_bytes(doc, obj).map(|bytes| {
                bytes
                    .as_chunks::<2>().0.iter()
                    .map(|c| ((c[0] as u16) << 8) | c[1] as u16)
                    .collect::<Vec<u16>>()
            }),
            Err(_) => None,
        }
    } else {
        None
    };
    let mut gid_to_cid = BTreeMap::new();
    if let Some(map) = &cid_to_gid {
        for (cid, &gid) in map.iter().enumerate() {
            gid_to_cid.entry(gid).or_insert(cid as u16);
        }
    }

    let mut metrics = FontMetrics::default();
    if let Some(desc) = descriptor {
        let norm = |v: f32| if v.abs() > 2.0 { v / 1000.0 } else { v };
        if let Ok(v) = desc.get(b"Ascent").and_then(obj_f32) {
            metrics.ascent = norm(v);
        }
        if let Ok(v) = desc.get(b"Descent").and_then(obj_f32) {
            metrics.descent = norm(v);
        }
        if let Ok(v) = desc.get(b"CapHeight").and_then(obj_f32) {
            metrics.cap_height = norm(v);
        }
        if let Ok(v) = desc.get(b"StemV").and_then(obj_f32) {
            metrics.stem_v = v;
        }
        if let Ok(v) = desc.get(b"ItalicAngle").and_then(obj_f32) {
            metrics.italic_angle = v;
        }
        if let Ok(v) = desc.get(b"AvgWidth").and_then(obj_f32) {
            metrics.avg_width = norm(v);
        }
        if let Ok(v) = desc.get(b"MissingWidth").and_then(obj_f32) {
            metrics.missing_width = norm(v);
        }
    }
    if !font_bytes.is_empty()
        && (metrics.ascent == FontMetrics::default().ascent
            || metrics.descent == FontMetrics::default().descent)
    {
        if let Some(font) = fontdue
            .get_or_init(|| fontdue::Font::from_bytes(font_bytes.as_slice(), fontdue::FontSettings::default()).ok())
            .as_ref()
        {
            if let Some(hlm) = font.horizontal_line_metrics(1000.0) {
                if metrics.ascent == FontMetrics::default().ascent {
                    metrics.ascent = hlm.ascent / 1000.0;
                }
                if metrics.descent == FontMetrics::default().descent {
                    metrics.descent = hlm.descent / 1000.0;
                }
            }
            metrics.units_per_em = 1000;
        }
    }

    let mut unicode_to_code = BTreeMap::new();
    let mut code_to_unicode = BTreeMap::new();
    if let Some(tu) = &to_unicode {
        unicode_to_code.extend(tu.unicode_to_code());
        code_to_unicode.extend(tu.code_to_unicode());
    }
    if !is_cid {
        for code in 0u8..=255 {
            if let Some(ch) = simple_encoding.decode(code) {
                unicode_to_code.entry(ch).or_insert_with(|| vec![code]);
                code_to_unicode.entry(vec![code]).or_insert_with(|| ch.to_string());
            }
        }
    } else if to_unicode.is_none() {
        let reverse_cmap = reverse_cmap.get_or_init(|| {
            if font_bytes.is_empty() {
                BTreeMap::new()
            } else {
                reverse_cmap_from_font(&font_bytes)
            }
        });
        for (&gid, &ch) in reverse_cmap {
            let cid = if cid_to_gid.is_some() {
                gid_to_cid.get(&gid).copied()
            } else {
                Some(gid)
            };
            if let Some(cid) = cid {
                let code = cid.to_be_bytes().to_vec();
                unicode_to_code.entry(ch).or_insert_with(|| code.clone());
                code_to_unicode.entry(code).or_insert_with(|| ch.to_string());
            }
        }
    }

    let avg_width_ratio = if metrics.avg_width > 0.0 && metrics.avg_width != 0.5 {
        metrics.avg_width
    } else if !widths.is_empty() {
        let sum: f32 = widths.values().sum();
        (sum / widths.len() as f32 / 1000.0).clamp(0.1, 2.0)
    } else {
        0.5
    };

    let glyph_count = if !font_bytes.is_empty() {
        ttf_parser::Face::parse(&font_bytes, 0)
            .map(|f| f.number_of_glyphs() as u32)
            .unwrap_or(0)
    } else {
        0
    };

    let is_editable = !is_type3
        && match encoding_kind {
            FontEncodingKind::Simple => true,
            FontEncodingKind::IdentityH => to_unicode.is_some() || reverse_cmap.get().map(|m| !m.is_empty()).unwrap_or(false),
            FontEncodingKind::Unknown => false,
        };

    let font_id = format!("{resource_name}::{base_font}");
    let meta = EmbeddedFontMeta {
        font_id: font_id.clone(),
        resource_name: resource_name.to_string(),
        base_font: base_font.clone(),
        subtype,
        embedded: !font_bytes.is_empty(),
        font_file_kind,
        metrics: metrics.clone(),
        glyph_count,
        unicode_count: unicode_to_code.len() as u32,
        is_subset: base_font.contains('+'),
        bytes_len: font_bytes.len(),
        font_bytes: font_bytes.clone(),
        unicode_to_code: unicode_to_code.clone(),
        code_to_unicode: code_to_unicode.clone(),
        widths: widths.clone(),
        default_width,
        is_cid,
    };

    let ascent_ratio = metrics.ascent;
    let descent_ratio = metrics.descent;
    Ok(ParsedFont {
        meta,
        resource_name: resource_name.to_string(),
        encoding_kind,
        simple_encoding,
        to_unicode,
        widths,
        default_width,
        is_cid,
        font_bytes,
        fontdue,
        is_editable,
        unicode_to_code,
        code_to_unicode,
        metrics,
        ascent_ratio,
        descent_ratio,
        avg_width_ratio,
        base_font,
        cid_to_gid,
        gid_to_cid,
        reverse_cmap,
    })
}

fn parse_simple_encoding(doc: &Document, dict: &Dictionary) -> (FontEncodingKind, SimpleEncoding) {
    let enc_obj = dict.get(b"Encoding").ok().and_then(|o| deref(doc, o));
    match enc_obj {
        Some(Object::Name(name)) => {
            let s = String::from_utf8_lossy(name);
            let enc = match s.as_ref() {
                "MacRomanEncoding" => SimpleEncoding::MacRoman,
                "StandardEncoding" => SimpleEncoding::Standard,
                _ => SimpleEncoding::WinAnsi,
            };
            (FontEncodingKind::Simple, enc)
        }
        Some(Object::Dictionary(enc_dict)) => {
            let base = enc_dict
                .get(b"BaseEncoding")
                .ok()
                .and_then(|o| o.as_name().ok())
                .map(|n| String::from_utf8_lossy(n).into_owned());
            let mut map = BTreeMap::new();
            for code in 0u8..=255 {
                let ch = match base.as_deref() {
                    Some("MacRomanEncoding") => mac_roman_char(code),
                    Some("StandardEncoding") => standard_char(code),
                    _ => win_ansi_char(code),
                };
                if let Some(ch) = ch {
                    map.insert(code, ch);
                }
            }
            if let Ok(diff_obj) = enc_dict.get(b"Differences") {
                if let Some(arr) = deref(doc, diff_obj).and_then(|o| o.as_array().ok()) {
                    let mut code = 0u32;
                    for item in arr {
                        match item {
                            Object::Integer(i) => code = (*i).max(0) as u32,
                            Object::Real(r) => code = (*r).max(0.0) as u32,
                            Object::Name(n) => {
                                let name = String::from_utf8_lossy(n);
                                if let Some(ch) = glyph_name_to_char(&name) {
                                    if code <= 255 {
                                        map.insert(code as u8, ch);
                                    }
                                }
                                code += 1;
                            }
                            _ => {}
                        }
                    }
                }
            }
            (FontEncodingKind::Simple, SimpleEncoding::Custom(map))
        }
        _ => (FontEncodingKind::Simple, SimpleEncoding::WinAnsi),
    }
}

fn parse_cid_widths(arr: &[Object], widths: &mut BTreeMap<u32, f32>) {
    let mut i = 0usize;
    while i < arr.len() {
        let Some(first) = obj_i64(&arr[i]) else {
            i += 1;
            continue;
        };
        i += 1;
        if i >= arr.len() {
            break;
        }
        match &arr[i] {
            Object::Array(list) => {
                for (offset, obj) in list.iter().enumerate() {
                    if let Ok(w) = obj_f32(obj) {
                        widths.insert(first as u32 + offset as u32, w);
                    }
                }
                i += 1;
            }
            _ => {
                let Some(last) = obj_i64(&arr[i]) else {
                    i += 1;
                    continue;
                };
                i += 1;
                let w = arr.get(i).and_then(|o| obj_f32(o).ok()).unwrap_or(1000.0);
                i += 1;
                let start = first.max(0) as u32;
                let end = last.max(first).min(65535) as u32;
                for cid in start..=end {
                    widths.insert(cid, w);
                }
            }
        }
    }
}

pub fn deref<'a>(doc: &'a Document, obj: &'a Object) -> Option<&'a Object> {
    match obj {
        Object::Reference(id) => doc.get_object(*id).ok(),
        other => Some(other),
    }
}

pub fn stream_bytes(doc: &Document, obj: &Object) -> Option<Vec<u8>> {
    let obj = deref(doc, obj)?;
    let stream = obj.as_stream().ok()?;
    stream
        .decompressed_content()
        .ok()
        .or_else(|| Some(stream.content.clone()))
}

pub fn dict_name(dict: &Dictionary, key: &[u8]) -> Option<String> {
    dict.get(key)
        .ok()
        .and_then(|o| o.as_name().ok())
        .map(|n| String::from_utf8_lossy(n).into_owned())
}

pub fn obj_f32(obj: &Object) -> std::result::Result<f32, lopdf::Error> {
    match obj {
        Object::Integer(i) => Ok(*i as f32),
        Object::Real(r) => Ok(*r as f32),
        _ => obj.as_f32(),
    }
}

pub fn obj_i64(obj: &Object) -> Option<i64> {
    match obj {
        Object::Integer(i) => Some(*i),
        Object::Real(r) => Some(*r as i64),
        _ => None,
    }
}

pub fn reverse_cmap_from_font(bytes: &[u8]) -> BTreeMap<u16, char> {
    let mut out = BTreeMap::new();
    let Ok(face) = ttf_parser::Face::parse(bytes, 0) else {
        return out;
    };
    let Some(cmap) = face.tables().cmap else {
        return out;
    };
    for subtable in cmap.subtables {
        if !subtable.is_unicode() {
            continue;
        }
        subtable.codepoints(|cp| {
            if let Some(ch) = char::from_u32(cp) {
                if let Some(gid) = subtable.glyph_index(cp) {
                    out.entry(gid.0).or_insert(ch);
                }
            }
        });
    }
    out
}

/// Extract the embedded font bytes for a page font resource, if any.
pub fn extract_font_bytes(doc: &Document, font_dict: &Dictionary) -> Option<Vec<u8>> {
    let is_cid = dict_name(font_dict, b"Subtype").as_deref() == Some("Type0");
    let cid_dict = if is_cid {
        font_dict
            .get(b"DescendantFonts")
            .ok()
            .and_then(|o| deref(doc, o))
            .and_then(|o| o.as_array().ok())
            .and_then(|a| a.first())
            .and_then(|o| deref(doc, o))
            .and_then(|o| o.as_dict().ok())
            .unwrap_or(font_dict)
    } else {
        font_dict
    };
    let desc = cid_dict
        .get(b"FontDescriptor")
        .ok()
        .and_then(|o| deref(doc, o))
        .and_then(|o| o.as_dict().ok())?;
    for key in [b"FontFile2".as_slice(), b"FontFile3".as_slice(), b"FontFile".as_slice()] {
        if let Ok(obj) = desc.get(key) {
            if let Some(bytes) = stream_bytes(doc, obj) {
                if !bytes.is_empty() {
                    return Some(bytes);
                }
            }
        }
    }
    None
}
