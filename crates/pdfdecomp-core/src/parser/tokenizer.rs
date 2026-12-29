use crate::error::{PdfDecompError, Result};

#[derive(Debug, Clone, PartialEq)]
pub enum Operand {
    Number(f32),
    Integer(i64),
    Name(String),
    String(Vec<u8>),
    HexString(Vec<u8>),
    Array(Vec<Operand>),
    Dict(Vec<(String, Operand)>),
    Bool(bool),
    Null,
}

impl Operand {
    pub fn as_f32(&self) -> Option<f32> {
        match self {
            Operand::Number(n) => Some(*n),
            Operand::Integer(i) => Some(*i as f32),
            _ => None,
        }
    }

    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Operand::Integer(i) => Some(*i),
            Operand::Number(n) => Some(*n as i64),
            _ => None,
        }
    }

    pub fn as_name(&self) -> Option<&str> {
        match self {
            Operand::Name(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_bytes(&self) -> Option<&[u8]> {
        match self {
            Operand::String(b) | Operand::HexString(b) => Some(b),
            _ => None,
        }
    }

    pub fn as_array(&self) -> Option<&[Operand]> {
        match self {
            Operand::Array(a) => Some(a),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Operation {
    pub operator: String,
    pub operands: Vec<Operand>,
    /// Start of the first operand (or operator when there are no operands).
    pub start: usize,
    /// End of the operator token.
    pub end: usize,
    pub op_start: usize,
    pub op_end: usize,
}

impl Operation {
    pub fn range(&self) -> (usize, usize) {
        (self.start, self.end)
    }
}

pub fn tokenize_content(data: &[u8]) -> Result<Vec<Operation>> {
    let mut lexer = Lexer::new(data);
    let mut operations = Vec::new();
    let mut operands: Vec<Operand> = Vec::new();
    let mut first_operand_start: Option<usize> = None;

    loop {
        lexer.skip_ws_and_comments();
        if lexer.pos >= data.len() {
            break;
        }
        let token_start = lexer.pos;
        let b = data[lexer.pos];
        match b {
            b'/' => {
                let name = lexer.read_name()?;
                if first_operand_start.is_none() {
                    first_operand_start = Some(token_start);
                }
                operands.push(Operand::Name(name));
            }
            b'(' => {
                let s = lexer.read_literal_string()?;
                if first_operand_start.is_none() {
                    first_operand_start = Some(token_start);
                }
                operands.push(Operand::String(s));
            }
            b'<' => {
                if lexer.peek(1) == Some(b'<') {
                    let dict = lexer.read_dict()?;
                    if first_operand_start.is_none() {
                        first_operand_start = Some(token_start);
                    }
                    operands.push(Operand::Dict(dict));
                } else {
                    let s = lexer.read_hex_string()?;
                    if first_operand_start.is_none() {
                        first_operand_start = Some(token_start);
                    }
                    operands.push(Operand::HexString(s));
                }
            }
            b'[' => {
                let arr = lexer.read_array()?;
                if first_operand_start.is_none() {
                    first_operand_start = Some(token_start);
                }
                operands.push(Operand::Array(arr));
            }
            b']' | b'>' | b')' | b'{' | b'}' => {
                return Err(PdfDecompError::Content(format!(
                    "unexpected delimiter '{}' at byte {}",
                    b as char, lexer.pos
                )));
            }
            b'+' | b'-' | b'.' | b'0'..=b'9' => {
                let operand = lexer.read_number()?;
                if first_operand_start.is_none() {
                    first_operand_start = Some(token_start);
                }
                operands.push(operand);
            }
            _ => {
                let word = lexer.read_regular_token();
                if word.is_empty() {
                    lexer.pos += 1;
                    continue;
                }
                match word.as_str() {
                    "true" => {
                        if first_operand_start.is_none() {
                            first_operand_start = Some(token_start);
                        }
                        operands.push(Operand::Bool(true));
                    }
                    "false" => {
                        if first_operand_start.is_none() {
                            first_operand_start = Some(token_start);
                        }
                        operands.push(Operand::Bool(false));
                    }
                    "null" => {
                        if first_operand_start.is_none() {
                            first_operand_start = Some(token_start);
                        }
                        operands.push(Operand::Null);
                    }
                    "BI" => {
                        // Inline image: skip the dictionary and binary payload up to EI.
                        let start = first_operand_start.take().unwrap_or(token_start);
                        let op_end = lexer.pos;
                        lexer.skip_inline_image()?;
                        operations.push(Operation {
                            operator: "BI".to_string(),
                            operands: std::mem::take(&mut operands),
                            start,
                            end: lexer.pos,
                            op_start: token_start,
                            op_end,
                        });
                    }
                    _ => {
                        let op_start = token_start;
                        let op_end = lexer.pos;
                        let start = first_operand_start.take().unwrap_or(op_start);
                        operations.push(Operation {
                            operator: word,
                            operands: std::mem::take(&mut operands),
                            start,
                            end: op_end,
                            op_start,
                            op_end,
                        });
                    }
                }
            }
        }
    }

    Ok(operations)
}

struct Lexer<'a> {
    data: &'a [u8],
    pos: usize,
    depth: usize,
}

impl<'a> Lexer<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0, depth: 0 }
    }

    fn peek(&self, offset: usize) -> Option<u8> {
        self.data.get(self.pos + offset).copied()
    }

    fn skip_ws_and_comments(&mut self) {
        loop {
            while let Some(b) = self.peek(0) {
                if is_whitespace(b) {
                    self.pos += 1;
                } else {
                    break;
                }
            }
            if self.peek(0) == Some(b'%') {
                while let Some(b) = self.peek(0) {
                    self.pos += 1;
                    if b == b'\n' || b == b'\r' {
                        break;
                    }
                }
            } else {
                break;
            }
        }
    }

    fn read_name(&mut self) -> Result<String> {
        self.pos += 1; // '/'
        let mut out = Vec::new();
        while let Some(b) = self.peek(0) {
            if is_delimiter(b) || is_whitespace(b) {
                break;
            }
            if b == b'#' {
                if let (Some(h), Some(l)) = (self.peek(1), self.peek(2)) {
                    if let (Some(hv), Some(lv)) = (hex_val(h), hex_val(l)) {
                        out.push((hv << 4) | lv);
                        self.pos += 3;
                        continue;
                    }
                }
            }
            out.push(b);
            self.pos += 1;
        }
        Ok(String::from_utf8_lossy(&out).into_owned())
    }

    fn read_literal_string(&mut self) -> Result<Vec<u8>> {
        self.pos += 1; // '('
        let mut out = Vec::new();
        let mut depth = 1usize;
        while let Some(b) = self.peek(0) {
            self.pos += 1;
            match b {
                b'(' => {
                    depth += 1;
                    out.push(b);
                }
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        return Ok(out);
                    }
                    out.push(b);
                }
                b'\\' => {
                    let Some(esc) = self.peek(0) else { break };
                    self.pos += 1;
                    match esc {
                        b'n' => out.push(b'\n'),
                        b'r' => out.push(b'\r'),
                        b't' => out.push(b'\t'),
                        b'b' => out.push(0x08),
                        b'f' => out.push(0x0C),
                        b'(' => out.push(b'('),
                        b')' => out.push(b')'),
                        b'\\' => out.push(b'\\'),
                        b'\r' => {
                            if self.peek(0) == Some(b'\n') {
                                self.pos += 1;
                            }
                        }
                        b'\n' => {}
                        b'0'..=b'7' => {
                            let mut val = (esc - b'0') as u32;
                            for _ in 0..2 {
                                if let Some(d @ b'0'..=b'7') = self.peek(0) {
                                    val = val * 8 + (d - b'0') as u32;
                                    self.pos += 1;
                                } else {
                                    break;
                                }
                            }
                            out.push((val & 0xFF) as u8);
                        }
                        other => out.push(other),
                    }
                }
                b'\r' => {
                    if self.peek(0) == Some(b'\n') {
                        self.pos += 1;
                    }
                    out.push(b'\n');
                }
                other => out.push(other),
            }
        }
        Err(PdfDecompError::Content("unterminated literal string".into()))
    }

    fn read_hex_string(&mut self) -> Result<Vec<u8>> {
        self.pos += 1; // '<'
        let mut nibbles = Vec::new();
        while let Some(b) = self.peek(0) {
            self.pos += 1;
            if b == b'>' {
                break;
            }
            if is_whitespace(b) {
                continue;
            }
            let Some(v) = hex_val(b) else {
                return Err(PdfDecompError::Content(format!(
                    "invalid hex digit '{}' at byte {}",
                    b as char,
                    self.pos - 1
                )));
            };
            nibbles.push(v);
        }
        if nibbles.len() % 2 == 1 {
            nibbles.push(0);
        }
        let mut out = Vec::with_capacity(nibbles.len() / 2);
        for pair in nibbles.as_chunks::<2>().0 {
            out.push((pair[0] << 4) | pair[1]);
        }
        Ok(out)
    }

    fn read_array(&mut self) -> Result<Vec<Operand>> {
        if self.depth >= 256 {
            return Err(PdfDecompError::Content("array/dictionary nesting too deep".into()));
        }
        self.depth += 1;
        let result = self.read_array_inner();
        self.depth -= 1;
        result
    }

    fn read_array_inner(&mut self) -> Result<Vec<Operand>> {
        self.pos += 1; // '['
        let mut items = Vec::new();
        loop {
            self.skip_ws_and_comments();
            match self.peek(0) {
                None => return Err(PdfDecompError::Content("unterminated array".into())),
                Some(b']') => {
                    self.pos += 1;
                    return Ok(items);
                }
                Some(b'/') => items.push(Operand::Name(self.read_name()?)),
                Some(b'(') => items.push(Operand::String(self.read_literal_string()?)),
                Some(b'<') => {
                    if self.peek(1) == Some(b'<') {
                        items.push(Operand::Dict(self.read_dict()?));
                    } else {
                        items.push(Operand::HexString(self.read_hex_string()?));
                    }
                }
                Some(b'[') => items.push(Operand::Array(self.read_array()?)),
                Some(b'+' | b'-' | b'.' | b'0'..=b'9') => items.push(self.read_number()?),
                Some(_) => {
                    let word = self.read_regular_token();
                    if word.is_empty() {
                        return Err(PdfDecompError::Content(format!(
                            "unexpected delimiter '{}' in array at byte {}",
                            self.data[self.pos] as char, self.pos
                        )));
                    }
                    match word.as_str() {
                        "true" => items.push(Operand::Bool(true)),
                        "false" => items.push(Operand::Bool(false)),
                        "null" => items.push(Operand::Null),
                        _ => {
                            // Unknown bare token inside array; keep as name-like string.
                            items.push(Operand::Name(word));
                        }
                    }
                }
            }
        }
    }

    fn read_dict(&mut self) -> Result<Vec<(String, Operand)>> {
        if self.depth >= 256 {
            return Err(PdfDecompError::Content("array/dictionary nesting too deep".into()));
        }
        self.depth += 1;
        let result = self.read_dict_inner();
        self.depth -= 1;
        result
    }

    fn read_dict_inner(&mut self) -> Result<Vec<(String, Operand)>> {
        self.pos += 2; // '<<'
        let mut pairs = Vec::new();
        loop {
            self.skip_ws_and_comments();
            match self.peek(0) {
                None => return Err(PdfDecompError::Content("unterminated dictionary".into())),
                Some(b'>') if self.peek(1) == Some(b'>') => {
                    self.pos += 2;
                    return Ok(pairs);
                }
                Some(b'/') => {
                    let key = self.read_name()?;
                    self.skip_ws_and_comments();
                    let value = match self.peek(0) {
                        Some(b'/') => Operand::Name(self.read_name()?),
                        Some(b'(') => Operand::String(self.read_literal_string()?),
                        Some(b'<') => {
                            if self.peek(1) == Some(b'<') {
                                Operand::Dict(self.read_dict()?)
                            } else {
                                Operand::HexString(self.read_hex_string()?)
                            }
                        }
                        Some(b'[') => Operand::Array(self.read_array()?),
                        Some(b'+' | b'-' | b'.' | b'0'..=b'9') => self.read_number()?,
                        Some(_) => {
                            let word = self.read_regular_token();
                            match word.as_str() {
                                "true" => Operand::Bool(true),
                                "false" => Operand::Bool(false),
                                "null" => Operand::Null,
                                _ => Operand::Name(word),
                            }
                        }
                        None => return Err(PdfDecompError::Content("unterminated dictionary".into())),
                    };
                    pairs.push((key, value));
                }
                Some(_) => {
                    // Skip stray token; always make progress on delimiters.
                    let start = self.pos;
                    let _ = self.read_regular_token();
                    if self.pos == start {
                        self.pos += 1;
                    }
                }
            }
        }
    }

    fn read_number(&mut self) -> Result<Operand> {
        let start = self.pos;
        if matches!(self.peek(0), Some(b'+' | b'-')) {
            self.pos += 1;
        }
        let mut saw_dot = false;
        let mut saw_digit = false;
        while let Some(b) = self.peek(0) {
            match b {
                b'0'..=b'9' => {
                    saw_digit = true;
                    self.pos += 1;
                }
                b'.' if !saw_dot => {
                    saw_dot = true;
                    self.pos += 1;
                }
                _ => break,
            }
        }
        if !saw_digit {
            return Err(PdfDecompError::Content(format!(
                "invalid number at byte {start}"
            )));
        }
        let s = std::str::from_utf8(&self.data[start..self.pos])
            .map_err(|_| PdfDecompError::Content("non-utf8 number".into()))?;
        if saw_dot {
            let n: f32 = s
                .parse()
                .map_err(|_| PdfDecompError::Content(format!("invalid number '{s}'")))?;
            Ok(Operand::Number(n))
        } else {
            let i: i64 = s
                .parse()
                .map_err(|_| PdfDecompError::Content(format!("invalid integer '{s}'")))?;
            Ok(Operand::Integer(i))
        }
    }

    fn read_regular_token(&mut self) -> String {
        let start = self.pos;
        while let Some(b) = self.peek(0) {
            if is_whitespace(b) || is_delimiter(b) {
                break;
            }
            self.pos += 1;
        }
        String::from_utf8_lossy(&self.data[start..self.pos]).into_owned()
    }

    fn skip_inline_image(&mut self) -> Result<()> {
        // Skip the inline image dictionary up to ID, then binary data up to EI.
        loop {
            self.skip_ws_and_comments();
            if self.pos >= self.data.len() {
                return Err(PdfDecompError::Content("unterminated inline image".into()));
            }
            let word = self.read_regular_token();
            if word == "ID" {
                break;
            }
            if word.is_empty() {
                self.pos += 1;
            }
        }
        if self.pos < self.data.len() && is_whitespace(self.data[self.pos]) {
            self.pos += 1;
        }
        // Scan for whitespace + EI + (whitespace or delimiter or EOF).
        while self.pos + 2 < self.data.len() {
            if is_whitespace(self.data[self.pos])
                && self.data[self.pos + 1] == b'E'
                && self.data[self.pos + 2] == b'I'
            {
                let after = self.data.get(self.pos + 3).copied();
                if after.is_none() || is_whitespace(after.unwrap()) || is_delimiter(after.unwrap()) {
                    self.pos += 3;
                    return Ok(());
                }
            }
            self.pos += 1;
        }
        self.pos = self.data.len();
        Ok(())
    }
}

fn is_whitespace(b: u8) -> bool {
    matches!(b, 0 | 9 | 10 | 12 | 13 | 32)
}

fn is_delimiter(b: u8) -> bool {
    matches!(b, b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%')
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokenizes_text_ops_with_ranges() {
        let data = b"BT /F1 12 Tf 1 0 0 1 72 720 Tm (Hello) Tj [(W) -20 (orld)] TJ ET";
        let ops = tokenize_content(data).unwrap();
        let names: Vec<&str> = ops.iter().map(|o| o.operator.as_str()).collect();
        assert_eq!(names, vec!["BT", "Tf", "Tm", "Tj", "TJ", "ET"]);
        let tj = &ops[3];
        assert_eq!(tj.operands[0].as_bytes().unwrap(), b"Hello");
        assert_eq!(&data[tj.start..tj.end], b"(Hello) Tj");
        let tj2 = &ops[4];
        assert_eq!(tj2.operands[0].as_array().unwrap().len(), 3);
    }

    #[test]
    fn handles_escaped_strings_and_hex() {
        let data = b"BT (a\\(b\\)c\\n) Tj <48656c6c6f> Tj ET";
        let ops = tokenize_content(data).unwrap();
        assert_eq!(ops[1].operands[0].as_bytes().unwrap(), b"a(b)c\n");
        assert_eq!(ops[2].operands[0].as_bytes().unwrap(), b"Hello");
    }

    #[test]
    fn random_bytes_do_not_panic() {
        let mut state = 0x1234_5678u32;
        for i in 0..1000 {
            let len = 16 + (i % 113);
            let mut data = Vec::with_capacity(len);
            for _ in 0..len {
                state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                data.push((state >> 24) as u8);
            }
            let _ = tokenize_content(&data);
        }
        let _ = tokenize_content(b"BT (unterminated");
        let _ = tokenize_content(b"<zz> Tj");
        let _ = tokenize_content(b"[[[ (nested) ]]] TJ");
    }

    #[test]
    fn deep_nesting_is_rejected_without_stack_overflow() {
        let deep_array = format!("{}1{}", "[".repeat(300), "]".repeat(300));
        assert!(tokenize_content(deep_array.as_bytes()).is_err());
        let deep_dict = format!("{}1{}", "<<".repeat(300), ">>".repeat(300));
        assert!(tokenize_content(deep_dict.as_bytes()).is_err());
    }

    #[test]
    fn skips_inline_images() {
        let data = b"q BI /W 1 /H 1 /BPC 8 /CS /G ID \x00\xff EI Q";
        let ops = tokenize_content(data).unwrap();
        let names: Vec<&str> = ops.iter().map(|o| o.operator.as_str()).collect();
        assert_eq!(names, vec!["q", "BI", "Q"]);
    }
}
