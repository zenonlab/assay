//! jscpd's OWN Rust grammar (`@jscpd/tokenizer` src/languages/rust.ts), each pattern written as a matcher for the
//! `prism` engine. The regex each one reproduces is quoted above it; rule and pattern ORDER is the grammar's.
//! WARNING: a matcher changed here must still answer exactly what its quoted regex answers (JS semantics: no `u`
//! flag, so `.` and `[^…]` take ONE UTF-16 unit and a 4-byte character is two); parity re-proven on a real tree.

use crate::prism::{after_group, boundary, char_len, empty, line_end, new_line, pat, space, tokenize, word, Kind, Pat, Rule, Tok};

pub fn rust(text: &str) -> Vec<Tok> {
    tokenize(text, RUST)
}

static RUST: &[Rule] = &[
    Rule { kind: Kind::Comment, pats: &[pat(block_comment), pat(line_comment)] },
    Rule { kind: Kind::Str, pats: &[Pat { at: raw_string, greedy: true, inside: None }, Pat { at: string, greedy: true, inside: None }] },
    Rule { kind: Kind::Char, pats: &[pat(char)] },
    Rule { kind: Kind::Lifetime, pats: &[pat(lifetime)] },
    Rule { kind: Kind::Keyword, pats: &[pat(keyword)] },
    Rule { kind: Kind::Attribute, pats: &[Pat { at: attribute, greedy: true, inside: None }] },
    Rule { kind: Kind::Function, pats: &[pat(function), pat(macro_call)] },
    Rule { kind: Kind::Macro, pats: &[pat(macro_rules)] },
    Rule { kind: Kind::Number, pats: &[pat(number)] },
    Rule { kind: Kind::ClosureParams, pats: &[Pat { at: closure_params, greedy: false, inside: Some(closure_inside) }] },
    Rule { kind: Kind::Punct, pats: &[pat(punctuation)] },
    Rule { kind: Kind::Operator, pats: &[pat(operator)] },
    Rule { kind: Kind::Space, pats: &[pat(new_line)] },
    Rule { kind: Kind::Space, pats: &[pat(empty)] },
];
static CLOSURE: &[Rule] = &[
    Rule { kind: Kind::Punct, pats: &[pat(|h, i| matches!(h.get(i), Some(b'|' | b':' | b',')).then_some((i, i + 1)))] },
    Rule { kind: Kind::Operator, pats: &[pat(|h, i| matches!(h.get(i), Some(b'&' | b'*')).then_some((i, i + 1)))] },
];
fn closure_inside() -> &'static [Rule] {
    CLOSURE
}

fn starts(h: &[u8], i: usize, s: &[u8]) -> bool {
    h.get(i..).is_some_and(|r| r.starts_with(s))
}
/// A JS line terminator at `i` (`.` stops there): \n, \r, U+2028, U+2029.
fn line_break(h: &[u8], i: usize) -> bool {
    line_end(h, i) == i && i < h.len()
}

/// `(^|[^\\])\/\*[\s\S]*?\*\/` lookbehind
fn block_comment(h: &[u8], i: usize) -> Option<(usize, usize)> {
    after_group(h, i, b"\\").into_iter().flatten().find_map(|j| {
        if !starts(h, j, b"/*") {
            return None;
        }
        let n = h[j + 2..].windows(2).position(|w| w == b"*/")?;
        Some((j, j + 2 + n + 2))
    })
}
/// `(^|[^\\:])\/\/.*` lookbehind
fn line_comment(h: &[u8], i: usize) -> Option<(usize, usize)> {
    after_group(h, i, b"\\:").into_iter().flatten().find(|&j| starts(h, j, b"//")).map(|j| (j, line_end(h, j + 2)))
}

/// `b` optional before `at` (`b?` greedy: with it first).
fn with_b(h: &[u8], i: usize, at: impl Fn(usize) -> Option<usize>) -> Option<(usize, usize)> {
    if h.get(i) == Some(&b'b') {
        if let Some(e) = at(i + 1) {
            return Some((i, e));
        }
    }
    at(i).map(|e| (i, e))
}
/// `b?r(#*)"(?:\\.|(?!"\1)[^\\\r\n])*"\1` greedy
fn raw_string(h: &[u8], i: usize) -> Option<(usize, usize)> {
    with_b(h, i, |r| {
        if h.get(r) != Some(&b'r') {
            return None;
        }
        let n = h[r + 1..].iter().take_while(|&&c| c == b'#').count();
        let mut k = r + 1 + n;
        if h.get(k) != Some(&b'"') {
            return None;
        }
        k += 1;
        let close = |k: usize| h[k] == b'"' && h[k + 1..].iter().take(n).filter(|&&c| c == b'#').count() == n;
        while k < h.len() {
            if close(k) {
                return Some(k + 1 + n);
            }
            k = match h[k] {
                b'\\' if k + 1 < h.len() && !line_break(h, k + 1) => k + 1 + char_len(h, k + 1),
                b'\\' | b'\r' | b'\n' => return None,
                _ => k + 1,
            };
        }
        None
    })
}
/// `b?"(?:\\.|[^\\\r\n"])*"` greedy
fn string(h: &[u8], i: usize) -> Option<(usize, usize)> {
    with_b(h, i, |q| {
        if h.get(q) != Some(&b'"') {
            return None;
        }
        let mut k = q + 1;
        while k < h.len() {
            k = match h[k] {
                b'"' => return Some(k + 1),
                b'\\' if k + 1 < h.len() && !line_break(h, k + 1) => k + 1 + char_len(h, k + 1),
                b'\\' | b'\r' | b'\n' => return None,
                _ => k + 1,
            };
        }
        None
    })
}
/// `b?'(?:\\(?:x[0-7][\da-fA-F]|u{(?:[\da-fA-F]_*){1,6}|.)|[^\\\r\n\t'])'` (no closing `}` in jscpd's regex: a
/// `'\u{…}'` never closes, it is read as a lifetime)
fn char(h: &[u8], i: usize) -> Option<(usize, usize)> {
    with_b(h, i, |q| {
        if h.get(q) != Some(&b'\'') {
            return None;
        }
        let quote = |k: usize| (h.get(k) == Some(&b'\'')).then_some(k + 1);
        let j = q + 1;
        match *h.get(j)? {
            b'\\' => {
                let e = j + 1;
                if h.get(e) == Some(&b'x')
                    && h.get(e + 1).is_some_and(|c| (b'0'..=b'7').contains(c))
                    && h.get(e + 2).is_some_and(u8::is_ascii_hexdigit)
                {
                    if let Some(r) = quote(e + 3) {
                        return Some(r);
                    }
                }
                if starts(h, e, b"u{") {
                    let (mut k, mut n) = (e + 2, 0);
                    while n < 6 && h.get(k).is_some_and(u8::is_ascii_hexdigit) {
                        k += 1 + h[k + 1..].iter().take_while(|&&c| c == b'_').count();
                        n += 1;
                    }
                    if n > 0 {
                        if let Some(r) = quote(k) {
                            return Some(r);
                        }
                    }
                }
                // `.`: one UTF-16 unit, never a line terminator (a 4-byte character is two units: no `'` after).
                if e < h.len() && !line_break(h, e) && char_len(h, e) < 4 {
                    return quote(e + char_len(h, e));
                }
                None
            }
            b'\r' | b'\n' | b'\t' | b'\'' => None,
            _ if char_len(h, j) == 4 => None,
            _ => quote(j + char_len(h, j)),
        }
    })
}
/// `'[^\s>']+`
fn lifetime(h: &[u8], i: usize) -> Option<(usize, usize)> {
    if h.get(i) != Some(&b'\'') {
        return None;
    }
    let mut k = i + 1;
    while k < h.len() && space(h, k) == 0 && !matches!(h[k], b'>' | b'\'') {
        k += 1;
    }
    (k > i + 1).then_some((i, k))
}
/// `\b(?:abstract|…|yield)\b`
fn keyword(h: &[u8], i: usize) -> Option<(usize, usize)> {
    const W: &[&str] = &[
        "abstract", "alignof", "as", "be", "box", "break", "const", "continue", "crate", "do", "else", "enum", "extern", "false",
        "final", "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "offsetof", "once", "override",
        "priv", "pub", "pure", "ref", "return", "sizeof", "static", "self", "struct", "super", "true", "trait", "type", "typeof",
        "unsafe", "unsized", "use", "virtual", "where", "while", "yield",
    ];
    if !boundary(h, i) || !h.get(i).is_some_and(|&c| word(c)) {
        return None;
    }
    let e = i + h[i..].iter().take_while(|&&c| word(c)).count();
    W.iter().any(|w| w.as_bytes() == &h[i..e]).then_some((i, e))
}
/// `#!?\[.+?\]` greedy
fn attribute(h: &[u8], i: usize) -> Option<(usize, usize)> {
    if h.get(i) != Some(&b'#') {
        return None;
    }
    let b = i + 1 + (h.get(i + 1) == Some(&b'!')) as usize;
    if h.get(b) != Some(&b'[') || b + 1 >= h.len() || line_break(h, b + 1) {
        return None;
    }
    let end = line_end(h, b + 2);
    h[b + 2..end].iter().position(|&c| c == b']').map(|n| (i, b + 2 + n + 1))
}
fn word_end(h: &[u8], i: usize) -> Option<usize> {
    let e = i + h.get(i..)?.iter().take_while(|&&c| word(c)).count();
    (e > i).then_some(e)
}
/// `\w+(?=\s*\()`
fn function(h: &[u8], i: usize) -> Option<(usize, usize)> {
    let e = word_end(h, i)?;
    let mut k = e;
    while space(h, k) > 0 {
        k += space(h, k);
    }
    (h.get(k) == Some(&b'(')).then_some((i, e))
}
/// `\w+!(?=\s*\(|\[)`
fn macro_call(h: &[u8], i: usize) -> Option<(usize, usize)> {
    let e = word_end(h, i)?;
    if h.get(e) != Some(&b'!') {
        return None;
    }
    let mut k = e + 1;
    while space(h, k) > 0 {
        k += space(h, k);
    }
    (h.get(k) == Some(&b'(') || h.get(e + 1) == Some(&b'[')).then_some((i, e + 1))
}
/// `\w+!`
fn macro_rules(h: &[u8], i: usize) -> Option<(usize, usize)> {
    let e = word_end(h, i)?;
    (h.get(e) == Some(&b'!')).then_some((i, e + 1))
}
/// `\|[^|]*\|(?=\s*[{-])`
fn closure_params(h: &[u8], i: usize) -> Option<(usize, usize)> {
    if h.get(i) != Some(&b'|') {
        return None;
    }
    let e = i + 1 + h[i + 1..].iter().position(|&c| c == b'|')? + 1;
    let mut k = e;
    while space(h, k) > 0 {
        k += space(h, k);
    }
    matches!(h.get(k), Some(b'{' | b'-')).then_some((i, e))
}
/// `[{}[\];(),:]|\.+|->`
fn punctuation(h: &[u8], i: usize) -> Option<(usize, usize)> {
    match *h.get(i)? {
        b'{' | b'}' | b'[' | b']' | b';' | b'(' | b')' | b',' | b':' => Some((i, i + 1)),
        b'.' => Some((i, i + h[i..].iter().take_while(|&&c| c == b'.').count())),
        b'-' if h.get(i + 1) == Some(&b'>') => Some((i, i + 2)),
        _ => None,
    }
}
/// `[-+*\/%!^]=?|=[=>]?|@|&[&=]?|\|[|=]?|<<?=?|>>?=?`
fn operator(h: &[u8], i: usize) -> Option<(usize, usize)> {
    let at = |k: usize, s: &[u8]| h.get(i + k).is_some_and(|c| s.contains(c)) as usize;
    let n = match *h.get(i)? {
        b'-' | b'+' | b'*' | b'/' | b'%' | b'!' | b'^' => 1 + at(1, b"="),
        b'=' => 1 + at(1, b"=>"),
        b'@' => 1,
        b'&' => 1 + at(1, b"&="),
        b'|' => 1 + at(1, b"|="),
        c @ (b'<' | b'>') => {
            let d = at(1, &[c]);
            1 + d + at(1 + d, b"=")
        }
        _ => return None,
    };
    Some((i, i + n))
}

fn digits(h: &[u8], mut i: usize, ok: fn(u8) -> bool) -> usize {
    // d(?:_?d)*
    if !h.get(i).is_some_and(|&c| ok(c)) {
        return i;
    }
    i += 1;
    loop {
        if h.get(i).is_some_and(|&c| ok(c)) {
            i += 1;
        } else if h.get(i) == Some(&b'_') && h.get(i + 1).is_some_and(|&c| ok(c)) {
            i += 2;
        } else {
            return i;
        }
    }
}
/// `\b(?:0x[\dA-Fa-f](?:_?[\dA-Fa-f])*|0o[0-7](?:_?[0-7])*|0b[01](?:_?[01])*|(\d(?:_?\d)*)?\.?\d(?:_?\d)*
/// (?:[Ee][+-]?\d+)?)(?:_?(?:[iu](?:8|16|32|64)?|f32|f64))?\b` (every shape backed off until the last `\b` holds)
fn number(h: &[u8], i: usize) -> Option<(usize, usize)> {
    if !boundary(h, i) {
        return None;
    }
    let end_ok = |j: usize| j >= h.len() || !word(h[j]);
    // (?:_?(?:[iu](?:8|16|32|64)?|f32|f64))? : every end it can take, in the regex's try order, then none.
    let suffix = |j: usize| -> Vec<usize> {
        let mut ends = Vec::new();
        for k in [j + 1, j] {
            if k == j + 1 && h.get(j) != Some(&b'_') {
                continue;
            }
            if matches!(h.get(k), Some(b'i' | b'u')) {
                for w in [&b"8"[..], b"16", b"32", b"64"] {
                    if starts(h, k + 1, w) {
                        ends.push(k + 1 + w.len());
                    }
                }
                ends.push(k + 1);
            }
            for w in [&b"f32"[..], b"f64"] {
                if starts(h, k, w) {
                    ends.push(k + 3);
                }
            }
        }
        ends.push(j);
        ends
    };
    let pick = |j: usize| suffix(j).into_iter().find(|&e| end_ok(e));
    let hex = |c: u8| c.is_ascii_hexdigit();
    let oct = |c: u8| (b'0'..=b'7').contains(&c);
    let bin = |c: u8| c == b'0' || c == b'1';
    for (p, f) in [(&b"0x"[..], hex as fn(u8) -> bool), (b"0o", oct), (b"0b", bin)] {
        if starts(h, i, p) {
            let j = digits(h, i + 2, f);
            if j > i + 2 {
                if let Some(e) = pick(j) {
                    return Some((i, e));
                }
            }
        }
    }
    // (\d(?:_?\d)*)?\.?\d(?:_?\d)*(?:[Ee][+-]?\d+)?
    let exp = |j: usize| -> usize {
        if matches!(h.get(j), Some(b'e' | b'E')) {
            let k = j + 1 + matches!(h.get(j + 1), Some(b'+' | b'-')) as usize;
            let d = k + h.get(k..).unwrap_or(&[]).iter().take_while(|c| c.is_ascii_digit()).count();
            if d > k {
                return d;
            }
        }
        j
    };
    let dec = |c: u8| c.is_ascii_digit();
    let mut shapes = Vec::new();
    let a = digits(h, i, dec);
    if a > i {
        if h.get(a) == Some(&b'.') {
            let c = digits(h, a + 1, dec);
            if c > a + 1 {
                shapes.push(c);
            }
        }
        shapes.push(a);
    } else if h.get(i) == Some(&b'.') {
        let c = digits(h, i + 1, dec);
        if c > i + 1 {
            shapes.push(c);
        }
    }
    for s in shapes {
        for e in [exp(s), s] {
            if let Some(end) = pick(e) {
                return Some((i, end));
            }
        }
    }
    None
}
