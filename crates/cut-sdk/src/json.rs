//! Minimal JSON data-model, parser and writer for the PC service.
//!
//! Hand-rolled by dependency discipline (no `serde_json`): the CUT line needs
//! a strict parser that rejects duplicate object keys, non-finite numbers,
//! lone surrogates and over-deep documents (IVP-AI-PM-PC-CUT-001 0.1.1 §5.6
//! parse-level constraints), and a canonical writer used by [`crate::jcs`].
//!
//! This module is deliberately *not* the canonicalizer: it preserves object
//! key insertion order so the JCS layer can perform the RFC 8785 sorting.

use std::fmt;

/// Maximum nesting depth accepted by [`parse`]. Protocol payloads are small;
/// the bound only guards against stack exhaustion on hostile input.
pub const MAX_DEPTH: usize = 128;

/// A parsed JSON value. Object members keep insertion order; the canonical
/// writer (JCS) sorts them per RFC 8785 instead.
#[derive(Debug, Clone, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    /// Numbers are held as IEEE 754 doubles per RFC 8785 §3.2.2.3 (ES6
    /// semantics): every JSON number is parsed through its double value.
    Number(f64),
    String(String),
    Array(Vec<Json>),
    Object(Vec<(String, Json)>),
}

impl Json {
    pub fn as_object(&self) -> Option<&[(String, Json)]> {
        match self {
            Json::Object(members) => Some(members),
            _ => None,
        }
    }

    pub fn array_items(&self) -> &[Json] {
        match self {
            Json::Array(items) => items,
            _ => &[],
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Json::String(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Json::Bool(b) => Some(*b),
            _ => None,
        }
    }

    pub fn get(&self, key: &str) -> Option<&Json> {
        self.as_object()?
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v)
    }
}

/// A parse or structural failure with a caller-readable message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JsonError(pub String);

impl fmt::Display for JsonError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for JsonError {}

/// Parse `input` (UTF-8 JSON text) into a [`Json`] value under the §5.6
/// parse-level constraints: duplicate object keys are rejected, numbers must
/// be finite as IEEE 754 doubles, strings must contain no lone surrogates,
/// nesting is bounded and the top level must be an object.
pub fn parse(input: &str) -> Result<Json, JsonError> {
    let mut parser = Parser::new(input.as_bytes());
    parser.skip_ws();
    let value = parser.parse_value(0)?;
    parser.skip_ws();
    if parser.pos != parser.bytes.len() {
        return Err(JsonError("trailing characters after JSON value".into()));
    }
    match &value {
        Json::Object(_) => Ok(value),
        _ => Err(JsonError("top level must be a JSON object".into())),
    }
}

struct Parser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Parser<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, pos: 0 }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn skip_ws(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.pos += 1;
        }
    }

    fn expect(&mut self, b: u8) -> Result<(), JsonError> {
        if self.peek() == Some(b) {
            self.pos += 1;
            Ok(())
        } else {
            Err(JsonError(format!(
                "expected '{}' at byte {}",
                b as char, self.pos
            )))
        }
    }

    fn parse_value(&mut self, depth: usize) -> Result<Json, JsonError> {
        if depth > MAX_DEPTH {
            return Err(JsonError("nesting depth exceeds limit".into()));
        }
        match self.peek() {
            Some(b'{') => self.parse_object(depth),
            Some(b'[') => self.parse_array(depth),
            Some(b'"') => Ok(Json::String(self.parse_string()?)),
            Some(b't') => self.parse_literal("true", Json::Bool(true)),
            Some(b'f') => self.parse_literal("false", Json::Bool(false)),
            Some(b'n') => self.parse_literal("null", Json::Null),
            Some(c) if c == b'-' || c.is_ascii_digit() => self.parse_number(),
            Some(_) => Err(JsonError(format!(
                "unexpected byte 0x{:02x} at position {}",
                self.peek().unwrap(),
                self.pos
            ))),
            None => Err(JsonError("unexpected end of input".into())),
        }
    }

    fn parse_literal(&mut self, lit: &str, value: Json) -> Result<Json, JsonError> {
        if self.bytes[self.pos..].starts_with(lit.as_bytes()) {
            self.pos += lit.len();
            Ok(value)
        } else {
            Err(JsonError(format!(
                "invalid literal at position {}",
                self.pos
            )))
        }
    }

    fn parse_object(&mut self, depth: usize) -> Result<Json, JsonError> {
        self.expect(b'{')?;
        let mut members: Vec<(String, Json)> = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(Json::Object(members));
        }
        loop {
            self.skip_ws();
            let key = self.parse_string()?;
            self.skip_ws();
            self.expect(b':')?;
            self.skip_ws();
            let value = self.parse_value(depth + 1)?;
            if members.iter().any(|(k, _)| *k == key) {
                return Err(JsonError(format!("duplicate object key {key:?}")));
            }
            members.push((key, value));
            self.skip_ws();
            match self.peek() {
                Some(b',') => {
                    self.pos += 1;
                }
                Some(b'}') => {
                    self.pos += 1;
                    return Ok(Json::Object(members));
                }
                _ => return Err(JsonError("expected ',' or '}' in object".into())),
            }
        }
    }

    fn parse_array(&mut self, depth: usize) -> Result<Json, JsonError> {
        self.expect(b'[')?;
        let mut items = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(Json::Array(items));
        }
        loop {
            self.skip_ws();
            items.push(self.parse_value(depth + 1)?);
            self.skip_ws();
            match self.peek() {
                Some(b',') => {
                    self.pos += 1;
                }
                Some(b']') => {
                    self.pos += 1;
                    return Ok(Json::Array(items));
                }
                _ => return Err(JsonError("expected ',' or ']' in array".into())),
            }
        }
    }

    fn parse_string(&mut self) -> Result<String, JsonError> {
        self.expect(b'"')?;
        let mut out = String::new();
        loop {
            let Some(b) = self.peek() else {
                return Err(JsonError("unterminated string".into()));
            };
            match b {
                b'"' => {
                    self.pos += 1;
                    return Ok(out);
                }
                b'\\' => {
                    self.pos += 1;
                    let esc = self
                        .peek()
                        .ok_or_else(|| JsonError("unterminated escape".into()))?;
                    self.pos += 1;
                    match esc {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{0008}'),
                        b'f' => out.push('\u{000C}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let cp = self.parse_hex4()?;
                            if (0xD800..=0xDBFF).contains(&cp) {
                                // High surrogate must be followed by a low.
                                if self.peek() != Some(b'\\') {
                                    return Err(JsonError("lone high surrogate".into()));
                                }
                                self.pos += 1;
                                if self.peek() != Some(b'u') {
                                    return Err(JsonError("lone high surrogate".into()));
                                }
                                self.pos += 1;
                                let low = self.parse_hex4()?;
                                if !(0xDC00..=0xDFFF).contains(&low) {
                                    return Err(JsonError("invalid low surrogate".into()));
                                }
                                let combined = 0x10000 + ((cp - 0xD800) << 10) + (low - 0xDC00);
                                out.push(
                                    char::from_u32(combined).ok_or_else(|| {
                                        JsonError("invalid surrogate pair".into())
                                    })?,
                                );
                            } else if (0xDC00..=0xDFFF).contains(&cp) {
                                return Err(JsonError("lone low surrogate".into()));
                            } else {
                                out.push(
                                    char::from_u32(cp)
                                        .ok_or_else(|| JsonError("invalid \\u escape".into()))?,
                                );
                            }
                        }
                        _ => return Err(JsonError("invalid escape character".into())),
                    }
                }
                0x00..=0x1F => {
                    return Err(JsonError("unescaped control character in string".into()));
                }
                _ => {
                    // Consume one UTF-8 code point verbatim; input is &str so
                    // it is already valid UTF-8.
                    let start = self.pos;
                    let rest = &self.bytes[start..];
                    let len = utf8_len(rest[0]);
                    if rest.len() < len {
                        return Err(JsonError("truncated UTF-8 sequence".into()));
                    }
                    let s = std::str::from_utf8(&rest[..len])
                        .map_err(|_| JsonError("invalid UTF-8".into()))?;
                    out.push_str(s);
                    self.pos += len;
                }
            }
        }
    }

    fn parse_hex4(&mut self) -> Result<u32, JsonError> {
        if self.pos + 4 > self.bytes.len() {
            return Err(JsonError("truncated \\u escape".into()));
        }
        let mut v: u32 = 0;
        for _ in 0..4 {
            let b = self.bytes[self.pos];
            let d = match b {
                b'0'..=b'9' => (b - b'0') as u32,
                b'a'..=b'f' => (b - b'a' + 10) as u32,
                b'A'..=b'F' => (b - b'A' + 10) as u32,
                _ => return Err(JsonError("invalid hex digit in \\u escape".into())),
            };
            v = v * 16 + d;
            self.pos += 1;
        }
        Ok(v)
    }

    fn parse_number(&mut self) -> Result<Json, JsonError> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        match self.peek() {
            Some(b'0') => {
                self.pos += 1;
            }
            Some(c) if c.is_ascii_digit() => {
                while matches!(self.peek(), Some(c) if c.is_ascii_digit()) {
                    self.pos += 1;
                }
            }
            _ => return Err(JsonError("invalid number".into())),
        }
        if self.peek() == Some(b'.') {
            self.pos += 1;
            if !matches!(self.peek(), Some(c) if c.is_ascii_digit()) {
                return Err(JsonError("invalid number fraction".into()));
            }
            while matches!(self.peek(), Some(c) if c.is_ascii_digit()) {
                self.pos += 1;
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            if !matches!(self.peek(), Some(c) if c.is_ascii_digit()) {
                return Err(JsonError("invalid number exponent".into()));
            }
            while matches!(self.peek(), Some(c) if c.is_ascii_digit()) {
                self.pos += 1;
            }
        }
        let text = std::str::from_utf8(&self.bytes[start..self.pos])
            .map_err(|_| JsonError("invalid number bytes".into()))?;
        let value: f64 = text
            .parse()
            .map_err(|_| JsonError(format!("number {text:?} is not representable")))?;
        if !value.is_finite() {
            return Err(JsonError(format!("number {text:?} is not finite")));
        }
        Ok(Json::Number(value))
    }
}

fn utf8_len(first: u8) -> usize {
    match first {
        0x00..=0x7F => 1,
        0xC0..=0xDF => 2,
        0xE0..=0xEF => 3,
        _ => 4,
    }
}

/// Escape a string per RFC 8785 §3.2.2.2 (shortest escapes, lowercase hex).
pub fn write_escaped_string(out: &mut Vec<u8>, s: &str) {
    out.push(b'"');
    for ch in s.chars() {
        match ch {
            '"' => out.extend_from_slice(b"\\\""),
            '\\' => out.extend_from_slice(b"\\\\"),
            '\u{0008}' => out.extend_from_slice(b"\\b"),
            '\u{000C}' => out.extend_from_slice(b"\\f"),
            '\n' => out.extend_from_slice(b"\\n"),
            '\r' => out.extend_from_slice(b"\\r"),
            '\t' => out.extend_from_slice(b"\\t"),
            c if (c as u32) < 0x20 => {
                out.extend_from_slice(format!("\\u{:04x}", c as u32).as_bytes());
            }
            c => out.extend_from_slice(c.encode_utf8(&mut [0u8; 4]).as_bytes()),
        }
    }
    out.push(b'"');
}

/// ES6 `Number::toString(n)` for finite doubles.
///
/// `-0` serializes as `"0"` (RFC 8785 §3.2.2.3). Digits are taken from
/// Rust's shortest round-trip `{:e}` representation and re-assembled under
/// the ECMAScript rules.
pub fn es6_number(n: f64) -> String {
    if n == 0.0 {
        return "0".to_string();
    }
    let sign = if n < 0.0 { "-" } else { "" };
    // `{:e}` on a finite double yields `d[.ddd]e[+-]X` with the shortest
    // round-trip mantissa and no trailing zeros (Rust normalization).
    let sci = format!("{:e}", n.abs());
    let (mantissa, exp_text) = sci.split_once('e').expect("LowerExp always emits 'e'");
    let exp: i32 = exp_text.parse().expect("LowerExp exponent is decimal");
    let digits: String = mantissa.chars().filter(|c| *c != '.').collect();
    let digits = digits.trim_end_matches('0');
    let digits = if digits.is_empty() { "0" } else { digits };
    let k = digits.len() as i32;
    let n_pt = exp + 1; // digits before the decimal point in plain form

    // ECMAScript Number::toString step 5-11 (Ryū-shaped classification).
    let body = if k <= n_pt && n_pt <= 21 {
        let mut s = digits.to_string();
        for _ in 0..(n_pt - k) {
            s.push('0');
        }
        s
    } else if 0 < n_pt && n_pt <= 21 {
        let pt = n_pt as usize;
        format!("{}.{}", &digits[..pt], &digits[pt..])
    } else if -6 < n_pt && n_pt <= 0 {
        let mut s = String::from("0.");
        for _ in 0..(-n_pt) {
            s.push('0');
        }
        s.push_str(digits);
        s
    } else {
        // Exponential form per ES6: `d.ddd e±X` — a positive exponent
        // carries the explicit `+` (String(1e21) === "1e+21").
        let e = n_pt - 1;
        if k == 1 {
            if e > 0 {
                format!("{digits}e+{e}")
            } else {
                format!("{digits}e{e}")
            }
        } else if e > 0 {
            format!("{}.{}e+{}", &digits[..1], &digits[1..], e)
        } else {
            format!("{}.{}e{}", &digits[..1], &digits[1..], e)
        }
    };
    format!("{sign}{body}")
}

/// Render a JSON value as compact JSON text (insertion order, ES6 numbers).
/// This is the generic writer for run-store records; JCS canonicalization
/// lives in [`crate::jcs`] and sorts keys instead.
pub fn render_compact(value: &Json) -> String {
    let mut out = Vec::new();
    fn write(value: &Json, out: &mut Vec<u8>) {
        match value {
            Json::Null => out.extend_from_slice(b"null"),
            Json::Bool(true) => out.extend_from_slice(b"true"),
            Json::Bool(false) => out.extend_from_slice(b"false"),
            Json::Number(n) => out.extend_from_slice(es6_number(*n).as_bytes()),
            Json::String(s) => write_escaped_string(out, s),
            Json::Array(items) => {
                out.push(b'[');
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        out.push(b',');
                    }
                    write(item, out);
                }
                out.push(b']');
            }
            Json::Object(members) => {
                out.push(b'{');
                for (i, (k, v)) in members.iter().enumerate() {
                    if i > 0 {
                        out.push(b',');
                    }
                    write_escaped_string(out, k);
                    out.push(b':');
                    write(v, out);
                }
                out.push(b'}');
            }
        }
    }
    write(value, &mut out);
    String::from_utf8(out).expect("compact JSON is valid UTF-8")
}

/// Quote a string as a JSON string literal (wire-compact escaping).
pub fn quote(s: &str) -> String {
    let mut out = Vec::with_capacity(s.len() + 2);
    write_escaped_string(&mut out, s);
    String::from_utf8(out).expect("escaped JSON is ASCII-safe UTF-8")
}

/// Build a compact JSON object from pre-rendered values (values must be
/// valid JSON text — strings arrive already quoted).
pub fn quote_object(pairs: &[(&str, &str)]) -> String {
    let mut out = String::from("{");
    for (i, (k, v)) in pairs.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str(&quote(k));
        out.push(':');
        out.push_str(v);
    }
    out.push('}');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_rejects_duplicate_keys() {
        assert!(parse(r#"{"a":1,"a":2}"#).is_err());
    }

    #[test]
    fn parse_rejects_non_object_top_level() {
        assert!(parse("[1,2]").is_err());
        assert!(parse("42").is_err());
    }

    #[test]
    fn parse_rejects_lone_surrogates() {
        assert!(parse(r#"{"a":"\ud800"}"#).is_err());
        assert!(parse(r#"{"a":"\udc00"}"#).is_err());
        assert!(parse(r#"{"a":"\ud800x"}"#).is_err());
        // Valid astral pair is accepted.
        let v = parse(r#"{"a":"😀"}"#).unwrap();
        assert_eq!(v.get("a").unwrap().as_str(), Some("😀"));
    }

    #[test]
    fn parse_rejects_infinite_exponent() {
        assert!(parse(r#"{"a":1e999}"#).is_err());
    }

    #[test]
    fn parse_rejects_raw_control_chars() {
        assert!(parse("{\"a\":\"\u{1}\"}").is_err());
    }

    #[test]
    fn parse_accepts_escaped_control_chars() {
        let v = parse("{\"a\":\"\\u0001\"}").unwrap();
        assert_eq!(v.get("a").unwrap().as_str(), Some("\u{1}"));
    }

    #[test]
    fn parse_number_forms() {
        assert_eq!(
            parse(r#"{"a":-0}"#).unwrap().get("a"),
            Some(&Json::Number(-0.0))
        );
        assert_eq!(
            parse(r#"{"a":1E+2}"#).unwrap().get("a"),
            Some(&Json::Number(100.0))
        );
        assert!(parse(r#"{"a":01}"#).is_err());
        assert!(parse(r#"{"a":1.}"#).is_err());
        assert!(parse(r#"{"a":.5}"#).is_err());
    }
}
