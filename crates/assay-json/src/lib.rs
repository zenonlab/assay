//! The JSON a coding-agent harness sends to a hook, and the JSON a hook answers (RFC 8259).
//! WARNING: ZERO external crates (workspace rule): this reader is the whole of it. It reads any valid
//! document and refuses an invalid one by name; numbers stay text (`Value::Number`), never a float that
//! would round a large integer.

#![forbid(unsafe_code)]

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Null,
    Bool(bool),
    Number(String),
    Text(String),
    List(Vec<Value>),
    Object(Vec<(String, Value)>),
}

impl Value {
    /// The member `key` of an object; `None` for anything else.
    pub fn get(&self, key: &str) -> Option<&Value> {
        match self {
            Value::Object(m) => m.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }
    pub fn text(&self) -> Option<&str> {
        match self {
            Value::Text(s) => Some(s),
            _ => None,
        }
    }
    pub fn str_at(&self, key: &str) -> Option<&str> {
        self.get(key).and_then(Value::text)
    }
    pub fn is_true(&self, key: &str) -> bool {
        matches!(self.get(key), Some(Value::Bool(true)))
    }
    /// Every string of the document, one per line, in order (a tool's output, whatever its shape).
    /// WARNING: never `to_json` to search an output: escaped `\n` glues words (`\nfailed` reads `nfailed`).
    pub fn all_text(&self) -> String {
        let mut o = String::new();
        fn walk(v: &Value, o: &mut String) {
            match v {
                Value::Text(s) => {
                    o.push_str(s);
                    o.push('\n');
                }
                Value::List(l) => l.iter().for_each(|x| walk(x, o)),
                Value::Object(m) => m.iter().for_each(|(_, x)| walk(x, o)),
                _ => {}
            }
        }
        walk(self, &mut o);
        o
    }
    /// The document written back as JSON (objects keep their order).
    pub fn to_json(&self) -> String {
        let mut o = String::new();
        write(self, &mut o);
        o
    }
}

fn write(v: &Value, o: &mut String) {
    match v {
        Value::Null => o.push_str("null"),
        Value::Bool(b) => o.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => o.push_str(n),
        Value::Text(s) => o.push_str(&quote(s)),
        Value::List(l) => {
            o.push('[');
            for (i, x) in l.iter().enumerate() {
                if i > 0 {
                    o.push(',');
                }
                write(x, o);
            }
            o.push(']');
        }
        Value::Object(m) => {
            o.push('{');
            for (i, (k, x)) in m.iter().enumerate() {
                if i > 0 {
                    o.push(',');
                }
                o.push_str(&quote(k));
                o.push(':');
                write(x, o);
            }
            o.push('}');
        }
    }
}

/// A string as a JSON string literal.
pub fn quote(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    o.push('"');
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\t' => o.push_str("\\t"),
            c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

/// WARNING a leading byte order mark is skipped (RFC 8259 section 8.1 lets a parser ignore it): a Windows console set
/// to UTF-8 writes one in front of what it pipes to a program, and a hook that refused to read it allowed everything
/// it was asked to judge, in silence.
pub fn parse(text: &str) -> Result<Value, String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut p = Parser { b: text.as_bytes(), i: 0 };
    p.ws();
    let v = p.value(0)?;
    p.ws();
    if p.i != p.b.len() {
        return Err(format!("JSON: trailing text at byte {}", p.i));
    }
    Ok(v)
}

const MAX_DEPTH: usize = 256;

struct Parser<'a> {
    b: &'a [u8],
    i: usize,
}

impl Parser<'_> {
    fn ws(&mut self) {
        while self.i < self.b.len() && matches!(self.b[self.i], b' ' | b'\t' | b'\n' | b'\r') {
            self.i += 1;
        }
    }
    fn err<T>(&self, what: &str) -> Result<T, String> {
        Err(format!("JSON: {what} at byte {}", self.i))
    }
    fn lit(&mut self, word: &str, v: Value) -> Result<Value, String> {
        if self.b[self.i..].starts_with(word.as_bytes()) {
            self.i += word.len();
            Ok(v)
        } else {
            self.err("unknown word")
        }
    }
    fn value(&mut self, depth: usize) -> Result<Value, String> {
        if depth > MAX_DEPTH {
            return self.err("nested too deep");
        }
        match self.b.get(self.i) {
            None => self.err("unexpected end"),
            Some(b'n') => self.lit("null", Value::Null),
            Some(b't') => self.lit("true", Value::Bool(true)),
            Some(b'f') => self.lit("false", Value::Bool(false)),
            Some(b'"') => Ok(Value::Text(self.string()?)),
            Some(b'[') => {
                self.i += 1;
                let mut l = Vec::new();
                self.ws();
                if self.b.get(self.i) == Some(&b']') {
                    self.i += 1;
                    return Ok(Value::List(l));
                }
                loop {
                    self.ws();
                    l.push(self.value(depth + 1)?);
                    self.ws();
                    match self.b.get(self.i) {
                        Some(b',') => self.i += 1,
                        Some(b']') => {
                            self.i += 1;
                            return Ok(Value::List(l));
                        }
                        _ => return self.err("expected , or ]"),
                    }
                }
            }
            Some(b'{') => {
                self.i += 1;
                let mut m = Vec::new();
                self.ws();
                if self.b.get(self.i) == Some(&b'}') {
                    self.i += 1;
                    return Ok(Value::Object(m));
                }
                loop {
                    self.ws();
                    if self.b.get(self.i) != Some(&b'"') {
                        return self.err("expected a key");
                    }
                    let k = self.string()?;
                    self.ws();
                    if self.b.get(self.i) != Some(&b':') {
                        return self.err("expected :");
                    }
                    self.i += 1;
                    self.ws();
                    m.push((k, self.value(depth + 1)?));
                    self.ws();
                    match self.b.get(self.i) {
                        Some(b',') => self.i += 1,
                        Some(b'}') => {
                            self.i += 1;
                            return Ok(Value::Object(m));
                        }
                        _ => return self.err("expected , or }"),
                    }
                }
            }
            Some(c) if *c == b'-' || c.is_ascii_digit() => {
                let s = self.i;
                self.i += 1;
                while self.i < self.b.len() && matches!(self.b[self.i], b'0'..=b'9' | b'.' | b'e' | b'E' | b'+' | b'-') {
                    self.i += 1;
                }
                Ok(Value::Number(String::from_utf8_lossy(&self.b[s..self.i]).into_owned()))
            }
            Some(_) => self.err("unexpected character"),
        }
    }
    fn hex4(&mut self) -> Result<u32, String> {
        let h = self.b.get(self.i..self.i + 4).ok_or_else(|| "JSON: short \\u escape".to_string())?;
        let v = u32::from_str_radix(std::str::from_utf8(h).map_err(|_| "JSON: bad \\u escape")?, 16).map_err(|_| "JSON: bad \\u escape".to_string())?;
        self.i += 4;
        Ok(v)
    }
    fn string(&mut self) -> Result<String, String> {
        self.i += 1;
        let mut out: Vec<u8> = Vec::new();
        loop {
            match self.b.get(self.i) {
                None => return self.err("unterminated string"),
                Some(b'"') => {
                    self.i += 1;
                    return String::from_utf8(out).map_err(|_| "JSON: invalid UTF-8 in a string".into());
                }
                Some(b'\\') => {
                    self.i += 1;
                    let e = *self.b.get(self.i).ok_or_else(|| "JSON: unterminated escape".to_string())?;
                    self.i += 1;
                    let c = match e {
                        b'"' => '"',
                        b'\\' => '\\',
                        b'/' => '/',
                        b'b' => '\u{8}',
                        b'f' => '\u{c}',
                        b'n' => '\n',
                        b'r' => '\r',
                        b't' => '\t',
                        b'u' => {
                            let hi = self.hex4()?;
                            let cp = if (0xD800..0xDC00).contains(&hi) && self.b[self.i..].starts_with(b"\\u") {
                                self.i += 2;
                                let lo = self.hex4()?;
                                0x10000 + ((hi - 0xD800) << 10) + (lo.wrapping_sub(0xDC00) & 0x3FF)
                            } else {
                                hi
                            };
                            char::from_u32(cp).unwrap_or('\u{FFFD}')
                        }
                        _ => return self.err("unknown escape"),
                    };
                    let mut buf = [0u8; 4];
                    out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
                }
                Some(&c) => {
                    out.push(c);
                    self.i += 1;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_leading_byte_order_mark_is_skipped() {
        let v = parse("\u{feff}{\"a\":1}").expect("BOM in front of an object");
        assert_eq!(v, parse("{\"a\":1}").unwrap());
        assert!(parse("{\"a\":1}\u{feff}").is_err(), "only in FRONT: anywhere else it is text");
    }

    #[test]
    fn reads_a_hook_payload_and_writes_it_back() {
        // An escaped e-acute and the surrogate pair of U+1F600, built from the backslash code (the source stays ASCII).
        let esc: String = ["u00e9", "ud83d", "ude00"].iter().map(|h| format!("{}{h}", '\x5c')).collect();
        let v = parse(&(r#"{"tool_input":{"command":"cargo test \"x\"\n","n":12},"ok":true,"l":[1,null,""#.to_string() + &esc + r#""]}"#)).unwrap();
        assert_eq!(v.get("tool_input").unwrap().str_at("command"), Some("cargo test \"x\"\n"));
        assert!(v.is_true("ok"));
        assert_eq!(v.get("l").unwrap(), &Value::List(vec![Value::Number("1".into()), Value::Null, Value::Text("\u{e9}\u{1f600}".into())]));
        assert_eq!(parse(&v.to_json()).unwrap(), v);
    }

    #[test]
    fn refuses_invalid_documents_by_name() {
        for bad in ["", "{", "{\"a\" 1}", "[1,]x", "\"open", "tru", "{\"a\":1} x"] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }
}
