#![forbid(unsafe_code)]
//! Minimal zero-dependency RFC 8259 JSON string escaping utilities shared across OSmund Core crates.
//!
//! Uses a chunked byte-scanning fast path that bulk-copies clean UTF-8 spans with a single
//! `push_str` memcpy instead of decoding and re-encoding every character individually.

/// Appends `input` as a properly quoted RFC 8259 JSON string onto `out`.
#[inline]
pub fn push_json_string(out: &mut String, input: &str) {
    out.push('"');
    let bytes = input.as_bytes();
    let mut seg_start = 0usize;

    for (i, &b) in bytes.iter().enumerate() {
        if b >= 0x20 && b != b'"' && b != b'\\' {
            continue;
        }
        if i > seg_start {
            out.push_str(&input[seg_start..i]);
        }
        match b {
            b'"' => out.push_str("\\\""),
            b'\\' => out.push_str("\\\\"),
            0x08 => out.push_str("\\b"),
            0x0c => out.push_str("\\f"),
            b'\n' => out.push_str("\\n"),
            b'\r' => out.push_str("\\r"),
            b'\t' => out.push_str("\\t"),
            c => {
                const HEX: &[u8; 16] = b"0123456789abcdef";
                out.push_str("\\u00");
                out.push(HEX[((c >> 4) & 0x0f) as usize] as char);
                out.push(HEX[(c & 0x0f) as usize] as char);
            }
        }
        seg_start = i + 1;
    }

    if seg_start < bytes.len() {
        out.push_str(&input[seg_start..]);
    }
    out.push('"');
}

/// Returns `input` encoded as a quoted RFC 8259 JSON string literal.
#[inline]
pub fn encode_json_string(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 2);
    push_json_string(&mut out, input);
    out
}

/// A parsed JSON value. Objects keep their order and numbers their text, so a settings file can be changed in one
/// place and written back with everything another program put in it.
#[derive(Debug, Clone, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Num(String),
    Str(String),
    Arr(Vec<Json>),
    Obj(Vec<(String, Json)>),
}

/// Deeper than any settings file; stops a hostile one from using up the stack.
const MAX_DEPTH: u8 = 32;

impl Json {
    pub fn parse(raw: &str) -> Result<Self, String> {
        let mut r = Reader { raw, at: 0 };
        let value = r.value(0)?;
        r.space();
        if r.at == raw.len() {
            Ok(value)
        } else {
            Err(format!("unexpected text at byte {}", r.at))
        }
    }

    pub fn num(n: u32) -> Self {
        Self::Num(n.to_string())
    }

    pub fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Self::Obj(fields) => fields.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    /// Sets `key`, in its old place if it was there. Anything but an object becomes one.
    pub fn set(&mut self, key: &str, value: Json) {
        if !matches!(self, Self::Obj(_)) {
            *self = Self::Obj(Vec::new());
        }
        if let Self::Obj(fields) = self {
            match fields.iter_mut().find(|(k, _)| k == key) {
                Some(field) => field.1 = value,
                None => fields.push((key.to_string(), value)),
            }
        }
    }

    pub fn remove(&mut self, key: &str) {
        if let Self::Obj(fields) = self {
            fields.retain(|(k, _)| k != key);
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(b) => Some(*b),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::Str(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Num(n) => n.parse().ok().filter(|v: &f64| v.is_finite()),
            _ => None,
        }
    }

    pub fn as_u32(&self) -> Option<u32> {
        match self {
            Self::Num(n) => n.parse().ok(),
            _ => None,
        }
    }

    pub fn items(&self) -> &[Json] {
        match self {
            Self::Arr(items) => items,
            _ => &[],
        }
    }

    pub fn fields(&self) -> &[(String, Json)] {
        match self {
            Self::Obj(fields) => fields,
            _ => &[],
        }
    }

    pub fn write(&self, out: &mut String) {
        match self {
            Self::Null => out.push_str("null"),
            Self::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            Self::Num(n) => out.push_str(n),
            Self::Str(s) => push_json_string(out, s),
            Self::Arr(items) => {
                out.push('[');
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    item.write(out);
                }
                out.push(']');
            }
            Self::Obj(fields) => {
                out.push('{');
                for (i, (key, value)) in fields.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    push_json_string(out, key);
                    out.push(':');
                    value.write(out);
                }
                out.push('}');
            }
        }
    }
}

struct Reader<'a> {
    raw: &'a str,
    at: usize,
}

impl Reader<'_> {
    fn peek(&self) -> Option<u8> {
        self.raw.as_bytes().get(self.at).copied()
    }

    fn space(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.at += 1;
        }
    }

    fn eat(&mut self, byte: u8) -> Result<(), String> {
        self.space();
        if self.peek() == Some(byte) {
            self.at += 1;
            Ok(())
        } else {
            Err(format!("expected {:?} at byte {}", byte as char, self.at))
        }
    }

    fn word(&mut self, word: &str, value: Json) -> Result<Json, String> {
        if self.raw[self.at..].starts_with(word) {
            self.at += word.len();
            Ok(value)
        } else {
            Err(format!("unexpected text at byte {}", self.at))
        }
    }

    fn value(&mut self, depth: u8) -> Result<Json, String> {
        if depth > MAX_DEPTH {
            return Err("nested too deeply".into());
        }
        self.space();
        match self.peek() {
            Some(b'{') => {
                self.at += 1;
                let mut fields = Vec::new();
                self.space();
                if self.peek() == Some(b'}') {
                    self.at += 1;
                    return Ok(Json::Obj(fields));
                }
                loop {
                    self.space();
                    let key = self.string()?;
                    self.eat(b':')?;
                    fields.push((key, self.value(depth + 1)?));
                    self.space();
                    if self.peek() == Some(b',') {
                        self.at += 1;
                    } else {
                        self.eat(b'}')?;
                        return Ok(Json::Obj(fields));
                    }
                }
            }
            Some(b'[') => {
                self.at += 1;
                let mut items = Vec::new();
                self.space();
                if self.peek() == Some(b']') {
                    self.at += 1;
                    return Ok(Json::Arr(items));
                }
                loop {
                    items.push(self.value(depth + 1)?);
                    self.space();
                    if self.peek() == Some(b',') {
                        self.at += 1;
                    } else {
                        self.eat(b']')?;
                        return Ok(Json::Arr(items));
                    }
                }
            }
            Some(b'"') => self.string().map(Json::Str),
            Some(b't') => self.word("true", Json::Bool(true)),
            Some(b'f') => self.word("false", Json::Bool(false)),
            Some(b'n') => self.word("null", Json::Null),
            _ => {
                let from = self.at;
                while matches!(self.peek(), Some(b'0'..=b'9' | b'-' | b'+' | b'.' | b'e' | b'E')) {
                    self.at += 1;
                }
                let text = &self.raw[from..self.at];
                match text.parse::<f64>() {
                    Ok(n) if n.is_finite() => Ok(Json::Num(text.to_string())),
                    _ => Err(format!("unexpected text at byte {from}")),
                }
            }
        }
    }

    fn string(&mut self) -> Result<String, String> {
        if self.peek() != Some(b'"') {
            return Err(format!("expected a string at byte {}", self.at));
        }
        self.at += 1;
        let mut out = String::new();
        loop {
            let rest = &self.raw[self.at..];
            let Some(c) = rest.chars().next() else {
                return Err("unterminated string".into());
            };
            self.at += c.len_utf8();
            match c {
                '"' => return Ok(out),
                '\\' => {
                    let e = self.peek().ok_or("unterminated string")?;
                    self.at += 1;
                    out.push(match e {
                        b'"' => '"',
                        b'\\' => '\\',
                        b'/' => '/',
                        b'b' => '\u{8}',
                        b'f' => '\u{c}',
                        b'n' => '\n',
                        b'r' => '\r',
                        b't' => '\t',
                        b'u' => self.unicode()?,
                        _ => return Err(format!("bad escape at byte {}", self.at)),
                    });
                }
                c => out.push(c),
            }
        }
    }

    fn hex4(&mut self) -> Result<u32, String> {
        let text = self.raw.get(self.at..self.at + 4).ok_or("bad \\u escape")?;
        if !text.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("bad \\u escape".into());
        }
        self.at += 4;
        u32::from_str_radix(text, 16).map_err(|e| e.to_string())
    }

    fn unicode(&mut self) -> Result<char, String> {
        let first = self.hex4()?;
        if (0xD800..0xDC00).contains(&first) && self.raw[self.at..].starts_with("\\u") {
            self.at += 2;
            let second = self.hex4()?;
            if (0xDC00..0xE000).contains(&second) {
                let code = 0x1_0000 + ((first - 0xD800) << 10) + (second - 0xDC00);
                return Ok(char::from_u32(code).unwrap_or('\u{FFFD}'));
            }
            return Ok('\u{FFFD}');
        }
        Ok(char::from_u32(first).unwrap_or('\u{FFFD}'))
    }
}

#[cfg(test)]
mod value_tests {
    use super::Json;

    #[test]
    fn reads_and_writes_back_what_it_does_not_know() {
        let raw = r#"{"a":[1,-2.50,true,null],"b":{"c":"x\"\\\n"},"d":[],"e":{}}"#;
        let mut out = String::new();
        Json::parse(raw).unwrap().write(&mut out);
        assert_eq!(out, raw);
        assert_eq!(Json::parse(r#""\u00e9\ud83d\ude00""#).unwrap(), Json::Str("é😀".into()));
    }

    #[test]
    fn refuses_broken_text_without_panicking() {
        for raw in ["", "{", "{\"a\"}", "[1,]", "{\"a\":1}x", "\"\\u12", "\"\\ud800\\u", "nul", "1e999", "--1", "\"é"] {
            assert!(Json::parse(raw).is_err(), "{raw}");
        }
        assert!(Json::parse(&"[".repeat(5000)).is_err());
    }
}
