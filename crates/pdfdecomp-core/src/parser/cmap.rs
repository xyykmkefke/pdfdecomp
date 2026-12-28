use std::collections::BTreeMap;

use crate::error::Result;

#[derive(Debug, Clone, Default)]
pub struct ToUnicodeMap {
    pub map: BTreeMap<Vec<u8>, String>,
    pub code_lengths: Vec<usize>,
}

impl ToUnicodeMap {
    pub fn parse(data: &[u8]) -> Result<Self> {
        let tokens = scan_tokens(data)?;
        let mut map = BTreeMap::new();
        let mut code_lengths = Vec::new();
        let mut i = 0usize;
        while i < tokens.len() {
            match &tokens[i] {
                CMapToken::Word(w) if w == "begincodespacerange" => {
                    i += 1;
                    while i < tokens.len() {
                        match &tokens[i] {
                            CMapToken::Word(w) if w == "endcodespacerange" => {
                                i += 1;
                                break;
                            }
                            CMapToken::Hex(lo) => {
                                if let Some(CMapToken::Hex(_hi)) = tokens.get(i + 1) {
                                    code_lengths.push(lo.len());
                                    i += 2;
                                } else {
                                    i += 1;
                                }
                            }
                            _ => i += 1,
                        }
                    }
                }
                CMapToken::Word(w) if w == "beginbfchar" => {
                    i += 1;
                    while i < tokens.len() {
                        match &tokens[i] {
                            CMapToken::Word(w) if w == "endbfchar" => {
                                i += 1;
                                break;
                            }
                            CMapToken::Hex(src) => {
                                if let Some(CMapToken::Hex(dst)) = tokens.get(i + 1) {
                                    let s = decode_utf16be(dst);
                                    if !s.is_empty() {
                                        map.insert(src.clone(), s);
                                    }
                                    i += 2;
                                } else {
                                    i += 1;
                                }
                            }
                            _ => i += 1,
                        }
                    }
                }
                CMapToken::Word(w) if w == "beginbfrange" => {
                    i += 1;
                    while i < tokens.len() {
                        match &tokens[i] {
                            CMapToken::Word(w) if w == "endbfrange" => {
                                i += 1;
                                break;
                            }
                            CMapToken::Hex(start) => {
                                if let Some(CMapToken::Hex(end)) = tokens.get(i + 1) {
                                    let start_num = bytes_to_u32(start);
                                    let end_num = bytes_to_u32(end);
                                    let width = start.len().max(1);
                                    match tokens.get(i + 2) {
                                        Some(CMapToken::Hex(dst)) => {
                                            let base = decode_utf16be(dst);
                                            let mut chars: Vec<char> = base.chars().collect();
                                            if let Some(last) = chars.last_mut() {
                                                let base_last = *last as u32;
                                                let count = end_num.saturating_sub(start_num).min(65535);
                                                for offset in 0..=count {
                                                    let mut s: String = chars[..chars.len() - 1].iter().collect();
                                                    if let Some(c) = char::from_u32(base_last + offset) {
                                                        s.push(c);
                                                    }
                                                    let code = u32_to_bytes(start_num + offset, width);
                                                    map.insert(code, s);
                                                }
                                            }
                                            i += 3;
                                        }
                                        Some(CMapToken::LBracket) => {
                                            let mut j = i + 3;
                                            let mut offset = 0u32;
                                            while j < tokens.len() {
                                                match &tokens[j] {
                                                    CMapToken::RBracket => {
                                                        j += 1;
                                                        break;
                                                    }
                                                    CMapToken::Hex(dst) => {
                                                        let s = decode_utf16be(dst);
                                                        if !s.is_empty() {
                                                            let code = u32_to_bytes(start_num + offset, width);
                                                            map.insert(code, s);
                                                        }
                                                        offset += 1;
                                                        j += 1;
                                                    }
                                                    _ => j += 1,
                                                }
                                            }
                                            i = j;
                                        }
                                        _ => i += 2,
                                    }
                                } else {
                                    i += 1;
                                }
                            }
                            _ => i += 1,
                        }
                    }
                }
                _ => i += 1,
            }
        }
        if code_lengths.is_empty() {
            let mut lens: Vec<usize> = map.keys().map(|k| k.len()).collect();
            lens.sort_unstable();
            lens.dedup();
            code_lengths = lens;
        }
        code_lengths.sort_unstable();
        code_lengths.dedup();
        Ok(Self { map, code_lengths })
    }

    pub fn decode_code(&self, code: &[u8]) -> Option<&str> {
        self.map.get(code).map(|s| s.as_str())
    }

    pub fn decode_string(&self, bytes: &[u8], default_lengths: &[usize]) -> Vec<(Vec<u8>, String)> {
        let lengths = if self.code_lengths.is_empty() {
            default_lengths
        } else {
            &self.code_lengths
        };
        let mut out = Vec::new();
        let mut i = 0usize;
        while i < bytes.len() {
            let mut matched = false;
            // Prefer the longest code length that fits and maps.
            let mut candidates: Vec<usize> = lengths.iter().copied().filter(|&l| l > 0 && i + l <= bytes.len()).collect();
            candidates.sort_unstable_by(|a, b| b.cmp(a));
            for len in candidates {
                let code = &bytes[i..i + len];
                if let Some(s) = self.map.get(code) {
                    out.push((code.to_vec(), s.clone()));
                    i += len;
                    matched = true;
                    break;
                }
            }
            if !matched {
                let len = lengths.first().copied().unwrap_or(1).max(1).min(bytes.len() - i);
                let code = bytes[i..i + len].to_vec();
                let s = String::from_utf8_lossy(&code).into_owned();
                out.push((code, s));
                i += len;
            }
        }
        out
    }

    pub fn unicode_to_code(&self) -> BTreeMap<char, Vec<u8>> {
        let mut out = BTreeMap::new();
        for (code, s) in &self.map {
            let mut chars = s.chars();
            if let (Some(ch), None) = (chars.next(), chars.next()) {
                out.entry(ch).or_insert_with(|| code.clone());
            }
        }
        out
    }

    pub fn code_to_unicode(&self) -> BTreeMap<Vec<u8>, String> {
        self.map.clone()
    }
}

#[derive(Debug, Clone)]
enum CMapToken {
    Hex(Vec<u8>),
    Word(String),
    LBracket,
    RBracket,
}

fn scan_tokens(data: &[u8]) -> Result<Vec<CMapToken>> {
    let mut tokens = Vec::new();
    let mut i = 0usize;
    while i < data.len() {
        let b = data[i];
        if b.is_ascii_whitespace() || b == b'%' {
            if b == b'%' {
                while i < data.len() && data[i] != b'\n' && data[i] != b'\r' {
                    i += 1;
                }
            } else {
                i += 1;
            }
            continue;
        }
        match b {
            b'<' => {
                if data.get(i + 1) == Some(&b'<') {
                    i += 2;
                    continue;
                }
                i += 1;
                let mut nibbles = Vec::new();
                while i < data.len() && data[i] != b'>' {
                    if let Some(v) = hex_val(data[i]) {
                        nibbles.push(v);
                    }
                    i += 1;
                }
                if i < data.len() {
                    i += 1;
                }
                if nibbles.len() % 2 == 1 {
                    nibbles.push(0);
                }
                let bytes = nibbles
                    .chunks_exact(2)
                    .map(|p| (p[0] << 4) | p[1])
                    .collect();
                tokens.push(CMapToken::Hex(bytes));
            }
            b'[' => {
                tokens.push(CMapToken::LBracket);
                i += 1;
            }
            b']' => {
                tokens.push(CMapToken::RBracket);
                i += 1;
            }
            b'/' => {
                i += 1;
                let start = i;
                while i < data.len() && !data[i].is_ascii_whitespace() && !b"[]<>()/%".contains(&data[i]) {
                    i += 1;
                }
                tokens.push(CMapToken::Word(format!("/{}", String::from_utf8_lossy(&data[start..i]))));
            }
            b'(' => {
                // Skip literal string in CMap (rare).
                let mut depth = 1usize;
                i += 1;
                while i < data.len() && depth > 0 {
                    match data[i] {
                        b'\\' => i += 2,
                        b'(' => {
                            depth += 1;
                            i += 1;
                        }
                        b')' => {
                            depth -= 1;
                            i += 1;
                        }
                        _ => i += 1,
                    }
                }
            }
            _ => {
                let start = i;
                while i < data.len() && !data[i].is_ascii_whitespace() && !b"[]<>()/%".contains(&data[i]) {
                    i += 1;
                }
                if i == start {
                    i += 1;
                } else {
                    tokens.push(CMapToken::Word(String::from_utf8_lossy(&data[start..i]).into_owned()));
                }
            }
        }
    }
    Ok(tokens)
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn bytes_to_u32(bytes: &[u8]) -> u32 {
    bytes.iter().fold(0u32, |acc, &b| (acc << 8) | b as u32)
}

fn u32_to_bytes(v: u32, width: usize) -> Vec<u8> {
    let mut out = vec![0u8; width.max(1)];
    let mut x = v;
    for slot in out.iter_mut().rev() {
        *slot = (x & 0xFF) as u8;
        x >>= 8;
    }
    out
}

pub fn decode_utf16be(bytes: &[u8]) -> String {
    if bytes.len() == 1 {
        return (bytes[0] as char).to_string();
    }
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|c| ((c[0] as u16) << 8) | c[1] as u16)
        .collect();
    char::decode_utf16(units)
        .map(|r| r.unwrap_or('\u{FFFD}'))
        .collect()
}

pub fn encode_utf16be(s: &str) -> Vec<u8> {
    let mut out = Vec::new();
    for u in s.encode_utf16() {
        out.push((u >> 8) as u8);
        out.push((u & 0xFF) as u8);
    }
    out
}

/// Build a minimal ToUnicode CMap for a CID-keyed font whose codes are 2-byte glyph ids.
pub fn build_tounicode_cmap(entries: &[(u16, char)]) -> String {
    let mut out = String::new();
    out.push_str("/CIDInit /ProcSet findresource begin\n");
    out.push_str("12 dict begin\nbegincmap\n");
    out.push_str("/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n");
    out.push_str("/CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n");
    out.push_str("1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n");
    let mut chunks = entries.chunks(100);
    while let Some(chunk) = chunks.next() {
        out.push_str(&format!("{} beginbfchar\n", chunk.len()));
        for (cid, ch) in chunk {
            let dst = encode_utf16be(&ch.to_string());
            out.push_str(&format!("<{:04X}> <{}>\n", cid, hex_upper(&dst)));
        }
        out.push_str("endbfchar\n");
    }
    out.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n");
    out
}

pub fn hex_upper(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push_str(&format!("{:02X}", b));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_bfchar_and_bfrange() {
        let cmap = b"/CIDInit /ProcSet findresource begin\n\
            1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n\
            2 beginbfchar\n<0001> <0041>\n<0002> <4E2D>\nendbfchar\n\
            1 beginbfrange\n<0010> <0012> <0061>\nendbfrange\n\
            endcmap";
        let m = ToUnicodeMap::parse(cmap).unwrap();
        assert_eq!(m.decode_code(&[0, 1]), Some("A"));
        assert_eq!(m.decode_code(&[0, 2]), Some("中"));
        assert_eq!(m.decode_code(&[0, 0x11]), Some("b"));
        assert_eq!(m.decode_string(&[0, 1, 0, 2], &[2]).len(), 2);
    }

    #[test]
    fn builds_tounicode() {
        let s = build_tounicode_cmap(&[(1, 'A'), (2, '中')]);
        let m = ToUnicodeMap::parse(s.as_bytes()).unwrap();
        assert_eq!(m.decode_code(&[0, 2]), Some("中"));
    }
}
