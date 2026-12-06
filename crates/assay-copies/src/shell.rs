//! jscpd's OWN bash and PowerShell grammars (`@jscpd/tokenizer` src/languages/bash.ts and powershell.ts, NOT
//! upstream Prism: its command substitution `\$\([^)]+\)` does not nest), each pattern written as a matcher. The
//! regex each one reproduces is quoted above it; rule and pattern ORDER is the grammar's and decides ties.
//! WARNING: a matcher changed here must still answer exactly what its quoted regex answers (JS semantics,
//! backtracking included); token parity with jscpd is re-proven on a real tree after any change.


use crate::prism::{after_group, boundary, char_len, empty, line_end, list, new_line, pat, space, tokenize, word, words_at, Kind, Pat, Rule, Tok};
use std::collections::HashSet;
use std::sync::OnceLock;

pub fn bash(text: &str) -> Vec<Tok> {
    tokenize(text, BASH)
}

pub fn powershell(text: &str) -> Vec<Tok> {
    tokenize(text, PS_TOP)
}

const fn greedy(at: crate::prism::At, inside: Option<fn() -> &'static [Rule]>) -> Pat {
    Pat { at, greedy: true, inside }
}
const fn nested(at: crate::prism::At, inside: fn() -> &'static [Rule]) -> Pat {
    Pat { at, greedy: false, inside: Some(inside) }
}

// ---------------------------------------------------------------- bash

static BASH: &[Rule] = &[
    Rule { kind: Kind::Shebang, pats: &[pat(shebang)] },
    Rule { kind: Kind::Comment, pats: &[pat(comment)] },
    Rule { kind: Kind::Str, pats: STRING },
    Rule { kind: Kind::Variable, pats: VARIABLE },
    Rule { kind: Kind::Function, pats: &[pat(function)] },
    Rule { kind: Kind::Keyword, pats: &[pat(keyword)] },
    Rule { kind: Kind::Boolean, pats: &[pat(boolean)] },
    Rule { kind: Kind::Operator, pats: &[pat(operator)] },
    Rule { kind: Kind::Punct, pats: &[pat(punctuation)] },
    Rule { kind: Kind::Space, pats: &[pat(new_line)] },
    Rule { kind: Kind::Space, pats: &[pat(empty)] },
];
const STRING: &[Pat] = &[greedy(heredoc, Some(inside_string)), greedy(double_quoted, Some(inside_string)), greedy(single_quoted, None)];
const VARIABLE: &[Pat] = &[nested(arith, arith_inside), greedy(substitution, Some(substitution_inside)), pat(simple_variable)];
static INSIDE_STRING: &[Rule] = &[Rule { kind: Kind::Variable, pats: VARIABLE }];
static ARITH: &[Rule] = &[
    Rule { kind: Kind::Variable, pats: &[pat(arith_close), pat(arith_open)] },
    Rule { kind: Kind::Number, pats: &[pat(arith_number)] },
    Rule { kind: Kind::Operator, pats: &[pat(arith_operator)] },
    Rule { kind: Kind::Punct, pats: &[pat(arith_punctuation)] },
];
static SUBSTITUTION: &[Rule] = &[
    Rule { kind: Kind::Variable, pats: &[pat(substitution_edge)] },
    Rule { kind: Kind::Str, pats: STRING },
    Rule { kind: Kind::Function, pats: &[pat(function)] },
    Rule { kind: Kind::Keyword, pats: &[pat(keyword)] },
    Rule { kind: Kind::Boolean, pats: &[pat(boolean)] },
    Rule { kind: Kind::Operator, pats: &[pat(operator)] },
    Rule { kind: Kind::Punct, pats: &[pat(punctuation)] },
];
fn inside_string() -> &'static [Rule] {
    INSIDE_STRING
}
fn arith_inside() -> &'static [Rule] {
    ARITH
}
fn substitution_inside() -> &'static [Rule] {
    SUBSTITUTION
}

fn starts(h: &[u8], i: usize, s: &[u8]) -> bool {
    h.get(i..).is_some_and(|r| r.starts_with(s))
}
fn spaces_end(h: &[u8], mut j: usize) -> usize {
    loop {
        match space(h, j) {
            0 => return j,
            n => j += n,
        }
    }
}
/// `\r?\n` at `x`.
fn crlf(h: &[u8], x: usize) -> Option<usize> {
    if starts(h, x, b"\r\n") {
        Some(x + 2)
    } else {
        (h.get(x) == Some(&b'\n')).then_some(x + 1)
    }
}
/// The first `c` at or after `k`, with at least one byte before it (`[^c]+c`).
fn close_after(h: &[u8], k: usize, c: u8) -> Option<usize> {
    let n = h.get(k..)?.iter().position(|&x| x == c)?;
    (n > 0).then_some(k + n + 1)
}

/// `^#!\s*\/bin\/bash|^#!\s*\/bin\/sh`
fn shebang(h: &[u8], i: usize) -> Option<(usize, usize)> {
    if i != 0 || !h.starts_with(b"#!") {
        return None;
    }
    let j = spaces_end(h, 2);
    [&b"/bin/bash"[..], b"/bin/sh"].iter().find(|t| starts(h, j, t)).map(|t| (0, j + t.len()))
}

/// `(^|[^"{\$])#.*` lookbehind
fn comment(h: &[u8], i: usize) -> Option<(usize, usize)> {
    after_group(h, i, b"\"{$").into_iter().flatten().find(|&j| h.get(j) == Some(&b'#')).map(|j| (j, line_end(h, j + 1)))
}

/// `((?:^|[^<])<<\s*)["']?(\w+?)["']?\s*\r?\n(?:[\s\S])*?\r?\n\2` lookbehind greedy
fn heredoc(h: &[u8], i: usize) -> Option<(usize, usize)> {
    after_group(h, i, b"<").into_iter().flatten().find_map(|lt| {
        if !starts(h, lt, b"<<") {
            return None;
        }
        let from = spaces_end(h, lt + 2);
        let quote = |k: usize| matches!(h.get(k), Some(b'"' | b'\''));
        for q1 in [true, false] {
            let ws = if q1 { if quote(from) { from + 1 } else { continue } } else { from };
            let we = ws + h[ws..].iter().take_while(|&&c| word(c)).count();
            if we == ws {
                continue;
            }
            let w = &h[ws..we];
            for q2 in [true, false] {
                let m = if q2 { if quote(we) { we + 1 } else { continue } } else { we };
                // `\s*` greedy: every stop, longest first.
                let mut stops = vec![m];
                let mut x = m;
                while space(h, x) > 0 {
                    x += space(h, x);
                    stops.push(x);
                }
                for &x in stops.iter().rev() {
                    let Some(body) = crlf(h, x) else { continue };
                    for y in body..h.len() {
                        if let Some(z) = crlf(h, y) {
                            if starts(h, z, w) {
                                return Some((from, z + w.len()));
                            }
                        }
                    }
                }
            }
        }
        None
    })
}

/// `(^|[^\\](?:\\\\)*)"(?:\\[\s\S]|\$\([^)]+\)|\$(?!\()|`[^`]+`|[^"\\`$])*"` lookbehind greedy
fn double_quoted(h: &[u8], i: usize) -> Option<(usize, usize)> {
    let body = |mut k: usize| -> Option<usize> {
        while k < h.len() {
            k = match h[k] {
                b'"' => return Some(k + 1),
                b'\\' if k + 1 < h.len() => k + 1 + char_len(h, k + 1),
                b'\\' => return None,
                b'$' if h.get(k + 1) == Some(&b'(') => close_after(h, k + 2, b')')?,
                b'`' => close_after(h, k + 1, b'`')?,
                _ => k + 1,
            };
        }
        None
    };
    if i == 0 && h.first() == Some(&b'"') {
        if let Some(e) = body(1) {
            return Some((0, e));
        }
    }
    if i < h.len() && h[i] != b'\\' {
        let q = i + 1 + h[i + 1..].iter().take_while(|&&c| c == b'\\').count();
        if (q - i - 1) % 2 == 0 && h.get(q) == Some(&b'"') {
            return body(q + 1).map(|e| (q, e));
        }
    }
    None
}

/// `(^|[^$\\])'[^']*'` lookbehind greedy
fn single_quoted(h: &[u8], i: usize) -> Option<(usize, usize)> {
    after_group(h, i, b"$\\").into_iter().flatten().find_map(|q| {
        if h.get(q) != Some(&b'\'') {
            return None;
        }
        let n = h[q + 1..].iter().position(|&c| c == b'\'')?;
        Some((q, q + 1 + n + 1))
    })
}

/// `\$?\(\([\s\S]+?\)\)`
fn arith(h: &[u8], i: usize) -> Option<(usize, usize)> {
    let s = if starts(h, i, b"$((") { i + 3 } else if starts(h, i, b"((") { i + 2 } else { return None };
    (s + 1..h.len().saturating_sub(1)).find(|&k| &h[k..k + 2] == b"))").map(|k| (i, k + 2))
}

/// `\$\([^)]+\)|`[^`]+``  greedy
fn substitution(h: &[u8], i: usize) -> Option<(usize, usize)> {
    if starts(h, i, b"$(") {
        if let Some(e) = close_after(h, i + 2, b')') {
            return Some((i, e));
        }
    }
    if h.get(i) == Some(&b'`') {
        return close_after(h, i + 1, b'`').map(|e| (i, e));
    }
    None
}

/// `\$(?:[\w#?*!@]+|\{[^}]+\})`
fn simple_variable(h: &[u8], i: usize) -> Option<(usize, usize)> {
    if h.get(i) != Some(&b'$') {
        return None;
    }
    let n = h[i + 1..].iter().take_while(|&&c| word(c) || matches!(c, b'#' | b'?' | b'*' | b'!' | b'@')).count();
    if n > 0 {
        return Some((i, i + 1 + n));
    }
    if h.get(i + 1) == Some(&b'{') {
        return close_after(h, i + 2, b'}').map(|e| (i, e));
    }
    None
}

/// Inside a substitution: `^\$\(|^`|\)$|`$`
fn substitution_edge(h: &[u8], i: usize) -> Option<(usize, usize)> {
    if i == 0 && h.starts_with(b"$(") {
        return Some((0, 2));
    }
    if i == 0 && h.first() == Some(&b'`') {
        return Some((0, 1));
    }
    (i + 1 == h.len() && matches!(h[i], b')' | b'`')).then_some((i, i + 1))
}

/// Length of `[\s;|&]` at `i`.
fn delimiter(h: &[u8], i: usize) -> usize {
    if matches!(h.get(i), Some(b';' | b'|' | b'&')) { 1 } else { space(h, i) }
}
/// `(^|[\s;|&])(?:w1|w2|…)(?=$|[\s;|&])` lookbehind: the run up to the next delimiter is one of the words.
fn listed(h: &[u8], i: usize, words: &HashSet<&[u8]>) -> Option<(usize, usize)> {
    let d = delimiter(h, i);
    [(i == 0).then_some(0), (d > 0).then_some(i + d)].into_iter().flatten().find_map(|j| {
        let mut r = j;
        while r < h.len() && delimiter(h, r) == 0 {
            r += 1;
        }
        (r > j && words.contains(&h[j..r])).then_some((j, r))
    })
}
fn set(words: Vec<&'static str>) -> HashSet<&'static [u8]> {
    words.into_iter().map(str::as_bytes).collect()
}
fn function(h: &[u8], i: usize) -> Option<(usize, usize)> {
    static W: OnceLock<HashSet<&[u8]>> = OnceLock::new();
    listed(h, i, W.get_or_init(|| set(list(include_str!("words/bash-functions.txt")))))
}
fn keyword(h: &[u8], i: usize) -> Option<(usize, usize)> {
    static W: OnceLock<HashSet<&[u8]>> = OnceLock::new();
    let words = "let : . if then else elif fi for break continue while in case function select do done until echo exit return set declare";
    listed(h, i, W.get_or_init(|| set(words.split(' ').collect())))
}
fn boolean(h: &[u8], i: usize) -> Option<(usize, usize)> {
    static W: OnceLock<HashSet<&[u8]>> = OnceLock::new();
    listed(h, i, W.get_or_init(|| set(vec!["true", "false"])))
}

/// `&&?|\|\|?|==?|!=?|<<<?|>>|<=?|>=?|=~` (`=~` never wins: `==?` comes first)
fn operator(h: &[u8], i: usize) -> Option<(usize, usize)> {
    let next = |k: usize, c: u8| h.get(i + k) == Some(&c);
    let n = match *h.get(i)? {
        b'&' => 1 + next(1, b'&') as usize,
        b'|' => 1 + next(1, b'|') as usize,
        b'=' | b'!' => 1 + next(1, b'=') as usize,
        b'<' if next(1, b'<') => 2 + next(2, b'<') as usize,
        b'<' | b'>' if next(1, b'=') => 2,
        b'>' if next(1, b'>') => 2,
        b'<' | b'>' => 1,
        _ => return None,
    };
    Some((i, i + n))
}

/// `\$?\(\(?|\)\)?|\.\.|[{}[\];]`
fn punctuation(h: &[u8], i: usize) -> Option<(usize, usize)> {
    let next = |k: usize, c: u8| h.get(i + k) == Some(&c);
    let n = match *h.get(i)? {
        b'$' if next(1, b'(') => 2 + next(2, b'(') as usize,
        b'(' => 1 + next(1, b'(') as usize,
        b')' => 1 + next(1, b')') as usize,
        b'.' if next(1, b'.') => 2,
        b'{' | b'}' | b'[' | b']' | b';' => 1,
        _ => return None,
    };
    Some((i, i + n))
}

/// Arithmetic: `(^\$\(\([\s\S]+)\)\)` lookbehind (the LAST `))`)
fn arith_close(h: &[u8], i: usize) -> Option<(usize, usize)> {
    if i != 0 || !h.starts_with(b"$((") {
        return None;
    }
    (4..h.len().saturating_sub(1)).rev().find(|&k| &h[k..k + 2] == b"))").map(|k| (k, k + 2))
}
/// `^\$\(\(`
fn arith_open(h: &[u8], i: usize) -> Option<(usize, usize)> {
    (i == 0 && h.starts_with(b"$((")).then_some((0, 3))
}
fn digits_end(h: &[u8], k: usize) -> usize {
    k + h.get(k..).unwrap_or(&[]).iter().take_while(|c| c.is_ascii_digit()).count()
}
/// `\b0x[\dA-Fa-f]+\b|(?:\b\d+\.?\d*|\B\.\d+)(?:[Ee]-?\d+)?`
fn arith_number(h: &[u8], i: usize) -> Option<(usize, usize)> {
    if boundary(h, i) && starts(h, i, b"0x") {
        let n = h[i + 2..].iter().take_while(|c| c.is_ascii_hexdigit()).count();
        if n > 0 && boundary(h, i + 2 + n) {
            return Some((i, i + 2 + n));
        }
    }
    let mut j = if boundary(h, i) && h.get(i).is_some_and(u8::is_ascii_digit) {
        let j = digits_end(h, i);
        digits_end(h, j + (h.get(j) == Some(&b'.')) as usize)
    } else if !boundary(h, i) && h.get(i) == Some(&b'.') && h.get(i + 1).is_some_and(u8::is_ascii_digit) {
        digits_end(h, i + 1)
    } else {
        return None;
    };
    if matches!(h.get(j), Some(b'E' | b'e')) {
        let k = j + 1 + (h.get(j + 1) == Some(&b'-')) as usize;
        if digits_end(h, k) > k {
            j = digits_end(h, k);
        }
    }
    Some((i, j))
}
/// `--?|-=|\+\+?|\+=|!=?|~|\*\*?|\*=|\/=?|%=?|<<=?|>>=?|<=?|>=?|==?|&&?|&=|\^=?|\|\|?|\|=|\?|:`
fn arith_operator(h: &[u8], i: usize) -> Option<(usize, usize)> {
    let next = |k: usize, c: u8| h.get(i + k) == Some(&c);
    let n = match *h.get(i)? {
        c @ (b'-' | b'+' | b'*' | b'&' | b'|') => 1 + next(1, c) as usize,
        b'!' | b'/' | b'%' | b'^' | b'=' => 1 + next(1, b'=') as usize,
        c @ (b'<' | b'>') if next(1, c) => 2 + next(2, b'=') as usize,
        b'<' | b'>' => 1 + next(1, b'=') as usize,
        b'~' | b'?' | b':' => 1,
        _ => return None,
    };
    Some((i, i + n))
}
/// `\(\(?|\)\)?|,|;`
fn arith_punctuation(h: &[u8], i: usize) -> Option<(usize, usize)> {
    let n = match *h.get(i)? {
        c @ (b'(' | b')') => 1 + (h.get(i + 1) == Some(&c)) as usize,
        b',' | b';' => 1,
        _ => return None,
    };
    Some((i, i + n))
}

// ---------------------------------------------------------------- PowerShell

static PS_TOP: &[Rule] = &[
    Rule { kind: Kind::Comment, pats: &[pat(ps_block_comment), pat(ps_line_comment)] },
    Rule { kind: Kind::Str, pats: &[greedy(ps_double_quoted, Some(ps_string_inside)), greedy(ps_single_quoted, None)] },
    Rule { kind: Kind::Namespace, pats: &[pat(ps_namespace)] },
    Rule { kind: Kind::Boolean, pats: &[pat(ps_boolean)] },
    Rule { kind: Kind::Variable, pats: &[pat(ps_variable)] },
    Rule { kind: Kind::Function, pats: &[pat(ps_cmdlet), pat(ps_alias)] },
    Rule { kind: Kind::Keyword, pats: &[pat(ps_keyword)] },
    Rule { kind: Kind::Operator, pats: &[pat(ps_operator)] },
    Rule { kind: Kind::Punct, pats: &[pat(ps_punctuation)] },
    Rule { kind: Kind::Space, pats: &[pat(new_line)] },
    Rule { kind: Kind::Space, pats: &[pat(empty)] },
];
/// The grammar object as `init` built it, BEFORE jscpd appended `new_line`/`empty`: what `$(…)` inside a string
/// is tokenized with.
fn ps_plain() -> &'static [Rule] {
    &PS_TOP[..PS_TOP.len() - 2]
}
static PS_STRING_INSIDE: &[Rule] = &[
    Rule { kind: Kind::Function, pats: &[Pat { at: ps_subexpression, greedy: false, inside: Some(ps_plain) }] },
    Rule { kind: Kind::Boolean, pats: &[pat(ps_boolean)] },
    Rule { kind: Kind::Variable, pats: &[pat(ps_variable)] },
];
fn ps_string_inside() -> &'static [Rule] {
    PS_STRING_INSIDE
}

/// `(^|[^`])<#[\s\S]*?#>` lookbehind
fn ps_block_comment(h: &[u8], i: usize) -> Option<(usize, usize)> {
    after_group(h, i, b"`").into_iter().flatten().find_map(|j| {
        if !starts(h, j, b"<#") {
            return None;
        }
        let n = h.get(j + 2..)?.windows(2).position(|w| w == b"#>")?;
        Some((j, j + 2 + n + 2))
    })
}
/// `(^|[^`])#.*` lookbehind
fn ps_line_comment(h: &[u8], i: usize) -> Option<(usize, usize)> {
    after_group(h, i, b"`").into_iter().flatten().find(|&j| h.get(j) == Some(&b'#')).map(|j| (j, line_end(h, j + 1)))
}
/// `"(?:`[\s\S]|[^`"])*"` greedy
fn ps_double_quoted(h: &[u8], i: usize) -> Option<(usize, usize)> {
    if h.get(i) != Some(&b'"') {
        return None;
    }
    let mut k = i + 1;
    while k < h.len() {
        k = match h[k] {
            b'"' => return Some((i, k + 1)),
            b'`' if k + 1 < h.len() => k + 1 + char_len(h, k + 1),
            b'`' => return None,
            _ => k + 1,
        };
    }
    None
}
/// `'(?:[^']|'')*'` greedy: unclosed, the star backs off to the last `''` and closes on its first quote.
fn ps_single_quoted(h: &[u8], i: usize) -> Option<(usize, usize)> {
    if h.get(i) != Some(&b'\'') {
        return None;
    }
    let (mut k, mut last_pair) = (i + 1, None);
    while k < h.len() {
        if h[k] != b'\'' {
            k += 1;
        } else if h.get(k + 1) == Some(&b'\'') {
            last_pair = Some(k);
            k += 2;
        } else {
            return Some((i, k + 1));
        }
    }
    last_pair.map(|p| (i, p + 1))
}
/// In a string: `(^|[^`])\$\(.*?\)` lookbehind (first `)` on the line)
fn ps_subexpression(h: &[u8], i: usize) -> Option<(usize, usize)> {
    after_group(h, i, b"`").into_iter().flatten().find_map(|j| {
        if !starts(h, j, b"$(") {
            return None;
        }
        let end = line_end(h, j + 2);
        h[j + 2..end].iter().position(|&c| c == b')').map(|n| (j, j + 2 + n + 1))
    })
}
/// `\[[a-z](?:\[(?:\[[^\]]*]|[^\[\]])*]|[^\[\]])*]` i
fn ps_namespace(h: &[u8], i: usize) -> Option<(usize, usize)> {
    if h.get(i) != Some(&b'[') || !h.get(i + 1).is_some_and(u8::is_ascii_alphabetic) {
        return None;
    }
    // `\[(?:\[[^\]]*]|[^\[\]])*]` from just after its `[`.
    let inner = |mut k: usize| -> Option<usize> {
        loop {
            k = match *h.get(k)? {
                b']' => return Some(k + 1),
                b'[' => k + 1 + h.get(k + 1..)?.iter().position(|&c| c == b']')? + 1,
                _ => k + 1,
            };
        }
    };
    let mut k = i + 2;
    loop {
        k = match *h.get(k)? {
            b']' => return Some((i, k + 1)),
            b'[' => inner(k + 1)?,
            _ => k + 1,
        };
    }
}
/// `\$(?:true|false)\b` i
fn ps_boolean(h: &[u8], i: usize) -> Option<(usize, usize)> {
    if h.get(i) != Some(&b'$') {
        return None;
    }
    ["true", "false"].iter().find_map(|w| {
        let e = i + 1 + w.len();
        (e <= h.len() && h[i + 1..e].eq_ignore_ascii_case(w.as_bytes()) && boundary(h, e)).then_some((i, e))
    })
}
/// `\$\w+\b` i
fn ps_variable(h: &[u8], i: usize) -> Option<(usize, usize)> {
    if h.get(i) != Some(&b'$') {
        return None;
    }
    let n = h[i + 1..].iter().take_while(|&&c| word(c)).count();
    (n > 0).then_some((i, i + 1 + n))
}
/// Cmdlets, then aliases: `\b(?:…)\b` i, each list in its regex's order.
fn ps_cmdlet(h: &[u8], i: usize) -> Option<(usize, usize)> {
    static W: OnceLock<Vec<&str>> = OnceLock::new();
    words_at(h, i, W.get_or_init(|| list(include_str!("words/powershell-cmdlets.txt"))))
}
fn ps_alias(h: &[u8], i: usize) -> Option<(usize, usize)> {
    static W: OnceLock<Vec<&str>> = OnceLock::new();
    words_at(h, i, W.get_or_init(|| list(include_str!("words/powershell-aliases.txt"))))
}
/// `\b(?:Begin|Break|…|Workflow)\b` i
fn ps_keyword(h: &[u8], i: usize) -> Option<(usize, usize)> {
    const W: &[&str] = &[
        "Begin", "Break", "Catch", "Class", "Continue", "Data", "Define", "Do", "DynamicParam", "Else", "ElseIf", "End",
        "Exit", "Filter", "Finally", "For", "ForEach", "From", "Function", "If", "InlineScript", "Parallel", "Param",
        "Process", "Return", "Sequence", "Switch", "Throw", "Trap", "Try", "Until", "Using", "Var", "While", "Workflow",
    ];
    words_at(h, i, W)
}
/// `(\W?)(?:!|-(eq|ne|gt|ge|lt|le|sh[lr]|not|b?(?:and|x?or)|(?:Not)?(?:Like|Match|Contains|In)|Replace|Join|
/// is(?:Not)?|as)\b|-[-=]?|\+[+=]?|[*\/%]=?)` i lookbehind: `\W?` takes the char before when it can.
fn ps_operator(h: &[u8], i: usize) -> Option<(usize, usize)> {
    const WORDS: &[&str] = &[
        "eq", "ne", "gt", "ge", "lt", "le", "shl", "shr", "not", "and", "band", "or", "xor", "bor", "bxor", "like",
        "match", "contains", "in", "notlike", "notmatch", "notcontains", "notin", "replace", "join", "is", "isnot", "as",
    ];
    let core = |j: usize| -> Option<usize> {
        let next = |c: &[u8]| h.get(j + 1).is_some_and(|x| c.contains(x));
        match *h.get(j)? {
            b'!' => Some(j + 1),
            b'-' => {
                let r = j + 1 + h[j + 1..].iter().take_while(|&&c| word(c)).count();
                if r > j + 1 && WORDS.iter().any(|w| h[j + 1..r].eq_ignore_ascii_case(w.as_bytes())) {
                    return Some(r);
                }
                Some(j + 1 + next(b"-=") as usize)
            }
            b'+' => Some(j + 1 + next(b"+=") as usize),
            b'*' | b'/' | b'%' => Some(j + 1 + next(b"=") as usize),
            _ => None,
        }
    };
    if i < h.len() && !word(h[i]) {
        if let Some(e) = core(i + 1) {
            return Some((i + 1, e));
        }
    }
    core(i).map(|e| (i, e))
}
/// `[|{}[\];(),.]`
fn ps_punctuation(h: &[u8], i: usize) -> Option<(usize, usize)> {
    matches!(h.get(i), Some(b'|' | b'{' | b'}' | b'[' | b']' | b';' | b'(' | b')' | b',' | b'.')).then_some((i, i + 1))
}
