//! jscpd's OWN Prism core (the old array-based `matchGrammar` bundled in `@jscpd/tokenizer`), reproduced step by
//! step, and the JavaScript regex semantics its grammars rely on. A grammar is an ordered list of rules; a rule's
//! patterns are hand-written matchers (assay takes no external crate, so no regex engine), each one tried at a
//! byte of what the JS regex would see: the fragment alone, or the whole text for a `greedy` pattern.
//! WARNING: every quirk below is jscpd's verdict (a greedy match eats the fragments after it and re-matches them
//! once; the LAST fragment is matched non-greedily; `new_line`/`empty` only exist at the top level). NEVER
//! "simplify" one: token boundaries decide the copy count. Changed ⇒ token parity re-proven on a real tree.

/// A token's Prism type: jscpd hashes `type + value`, so two types never share a variant.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// Text no rule matched (jscpd's `default`).
    Plain,
    Comment,
    Str,
    Char,
    Lifetime,
    Attribute,
    Keyword,
    Function,
    Macro,
    Number,
    ClosureParams,
    Punct,
    Operator,
    Variable,
    Shebang,
    Boolean,
    Namespace,
    /// `new_line` / `empty`: jscpd's `mild` mode drops them (they still count for lines).
    Space,
}

#[derive(Clone, Copy, Debug)]
pub struct Tok {
    pub kind: Kind,
    pub start: usize,
    pub end: usize,
}

/// A pattern tried at byte `i` of `h`: `Some((from, to))`, `from` past the lookbehind group (Prism's
/// `lookbehind: true` drops group 1 from the token).
pub(crate) type At = fn(&[u8], usize) -> Option<(usize, usize)>;

pub(crate) struct Pat {
    pub at: At,
    pub greedy: bool,
    pub inside: Option<fn() -> &'static [Rule]>,
}

pub(crate) struct Rule {
    pub kind: Kind,
    pub pats: &'static [Pat],
}

pub(crate) const fn pat(at: At) -> Pat {
    Pat { at, greedy: false, inside: None }
}

/// One node of a token list: text no rule took yet, or a token (its pieces in `inner` when it has an `inside`).
/// Lists are doubly linked in ONE arena (`Arena`), as upstream Prism's `LinkedList`: jscpd's array `splice` moved
/// the whole tail at each match (measured 06/12/2026: 400 ms for the coquille's sources, quadratic per file).
#[derive(Clone, Copy)]
struct Node {
    /// `None` = text.
    kind: Option<Kind>,
    start: usize,
    end: usize,
    greedy: bool,
    /// Head and tail sentinels of the token's own list.
    inner: Option<(usize, usize)>,
    prev: usize,
    next: usize,
}

struct Arena(Vec<Node>);

impl Arena {
    fn push(&mut self, n: Node) -> usize {
        self.0.push(n);
        self.0.len() - 1
    }
    /// A new list holding `start..end` as one text node: its (head, tail) sentinels.
    fn list(&mut self, start: usize, end: usize) -> (usize, usize) {
        let blank = Node { kind: None, start: 0, end: 0, greedy: false, inner: None, prev: 0, next: 0 };
        let (h, t) = (self.push(blank), self.push(blank));
        let n = self.push(Node { start, end, prev: h, next: t, ..blank });
        self.0[h].next = n;
        self.0[t].prev = n;
        (h, t)
    }
    fn len(&self, i: usize) -> usize {
        self.0[i].end - self.0[i].start
    }
    fn is_tok(&self, i: usize) -> bool {
        self.0[i].kind.is_some()
    }
    fn next(&self, i: usize) -> usize {
        self.0[i].next
    }
    /// Links `n` after `at`; returns `n`.
    fn insert_after(&mut self, at: usize, mut n: Node) -> usize {
        let after = self.0[at].next;
        (n.prev, n.next) = (at, after);
        let id = self.push(n);
        self.0[at].next = id;
        self.0[after].prev = id;
        id
    }
}

/// JS `RegExp.exec` from `from`: the leftmost start where the pattern matches.
fn search(at: At, h: &[u8], from: usize) -> Option<(usize, usize)> {
    (from..=h.len()).find_map(|i| at(h, i))
}

/// `matchGrammar(text, strarr, grammar, index, startPos, oneshot, target)` over the list `(head, tail)`; `text` is
/// `src[ts..te]`, node ranges are absolute in `src`. Array index `i` becomes node `i`, `i++` becomes `next`.
#[allow(clippy::too_many_arguments)]
fn match_grammar(
    a: &mut Arena,
    src: &[u8],
    (ts, te): (usize, usize),
    (head, tail): (usize, usize),
    grammar: &[Rule],
    from_node: Option<usize>,
    start: usize,
    oneshot: bool,
    target: Option<usize>,
) {
    for (ri, rule) in grammar.iter().enumerate() {
        if target == Some(ri) {
            continue;
        }
        for p in rule.pats {
            // `index` 0 is the list's FIRST node when the pattern starts (nodes before it may have been replaced).
            let (mut i, mut pos) = (from_node.unwrap_or(a.next(head)), start);
            while i != tail {
                if a.is_tok(i) {
                    pos += a.len(i);
                    i = a.next(i);
                    continue;
                }
                let (first, end, del, ss, se, mf, mt);
                if p.greedy && a.next(i) != tail {
                    let Some((f, t)) = search(p.at, &src[ts..te], pos - ts) else { break };
                    let (from, to) = (ts + f, ts + t);
                    // for (k = i, p = pos; k < len && (p < to || (!strarr[k].type && !strarr[k-1].greedy)); ++k)
                    let (mut k, mut q, mut n) = (i, pos, 0);
                    while k != tail
                        && (q < to || (!a.is_tok(k) && !(a.0[k].prev != head && a.0[a.0[k].prev].greedy)))
                    {
                        q += a.len(k);
                        n += 1;
                        if from >= q {
                            i = a.next(i);
                            pos = q;
                            n -= 1;
                        }
                        k = a.next(k);
                    }
                    if a.is_tok(i) {
                        pos += a.len(i);
                        i = a.next(i);
                        continue;
                    }
                    (first, end, del, ss, se, mf, mt) = (i, k, n, pos, q, from, to);
                } else {
                    let (s, e) = (a.0[i].start, a.0[i].end);
                    match search(p.at, &src[s..e], 0) {
                        None => {
                            if oneshot {
                                break;
                            }
                            pos += e - s;
                            i = a.next(i);
                            continue;
                        }
                        Some((f, t)) => (first, end, del, ss, se, mf, mt) = (i, a.next(i), 1, s, e, s + f, s + t),
                    }
                }
                // splice: nodes first..end (excluded) become [before], wrapped, [after].
                let mut at = a.0[first].prev;
                a.0[at].next = end;
                a.0[end].prev = at;
                let text = Node { kind: None, start: 0, end: 0, greedy: false, inner: None, prev: 0, next: 0 };
                if mf > ss {
                    at = a.insert_after(at, Node { start: ss, end: mf, ..text });
                    pos += mf - ss;
                }
                let inner = p.inside.map(|g| {
                    let l = a.list(mf, mt);
                    match_grammar(a, src, (mf, mt), l, g(), None, mf, false, None);
                    l
                });
                let wrapped = Node { kind: Some(rule.kind), start: mf, end: mt, greedy: p.greedy, inner, ..text };
                i = a.insert_after(at, wrapped);
                if se > mt {
                    a.insert_after(i, Node { start: mt, end: se, ..text });
                }
                if del != 1 {
                    match_grammar(a, src, (ts, te), (head, tail), grammar, Some(i), pos, true, Some(ri));
                }
                if oneshot {
                    break;
                }
                pos += a.len(i);
                i = a.next(i);
            }
        }
    }
}

fn flatten(a: &Arena, (head, tail): (usize, usize), out: &mut Vec<Tok>) {
    let mut i = a.next(head);
    while i != tail {
        let n = a.0[i];
        match (n.kind, n.inner) {
            (None, _) => out.push(Tok { kind: Kind::Plain, start: n.start, end: n.end }),
            (Some(_), Some(l)) => flatten(a, l, out),
            (Some(Kind::Space), None) => {}
            (Some(kind), None) => out.push(Tok { kind, start: n.start, end: n.end }),
        }
        i = n.next;
    }
}

/// jscpd's tokens of `text` under `grammar` (nested tokens flattened, unmatched text `Kind::Plain`).
pub(crate) fn tokenize(text: &str, grammar: &[Rule]) -> Vec<Tok> {
    let src = text.as_bytes();
    let mut a = Arena(Vec::with_capacity(src.len() / 2 + 8));
    let l = a.list(0, src.len());
    if !src.is_empty() {
        match_grammar(&mut a, src, (0, src.len()), l, grammar, None, 0, false, None);
    }
    let mut out = Vec::new();
    flatten(&a, l, &mut out);
    out
}

// ---------------------------------------------------------------- JS regex semantics (no `u` flag)

/// `\w`: ASCII only in JS.
pub(crate) fn word(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}

/// `\b` at `i`.
pub(crate) fn boundary(h: &[u8], i: usize) -> bool {
    (i > 0 && word(h[i - 1])) != (i < h.len() && word(h[i]))
}

/// Byte length of the JS `\s` character at `i` (Unicode spaces included), 0 if none.
pub(crate) fn space(h: &[u8], i: usize) -> usize {
    match h.get(i..).unwrap_or(&[]) {
        [b'\t' | b'\n' | 0x0b | 0x0c | b'\r' | b' ', ..] => 1,
        [0xc2, 0xa0, ..] => 2,
        [0xe1, 0x9a, 0x80, ..] | [0xe3, 0x80, 0x80, ..] | [0xef, 0xbb, 0xbf, ..] | [0xe2, 0x81, 0x9f, ..] => 3,
        [0xe2, 0x80, c, ..] if *c <= 0x8a || matches!(c, 0xa8 | 0xa9 | 0xaf) => 3,
        _ => 0,
    }
}

/// End of `.*` from `i`: JS `.` stops at \n, \r, U+2028, U+2029.
pub(crate) fn line_end(h: &[u8], mut i: usize) -> usize {
    while i < h.len() {
        if matches!(h[i], b'\n' | b'\r') || h[i..].starts_with(&[0xe2, 0x80, 0xa8]) || h[i..].starts_with(&[0xe2, 0x80, 0xa9]) {
            break;
        }
        i += 1;
    }
    i
}

/// Byte length of the UTF-8 character at `i`.
pub(crate) fn char_len(h: &[u8], i: usize) -> usize {
    let c = h[i];
    let n = if c < 0x80 { 1 } else if c >> 5 == 0b110 { 2 } else if c >> 4 == 0b1110 { 3 } else { 4 };
    n.min(h.len() - i)
}

/// `(^|[^…])` as a lookbehind group: where the rest may start at `i` (`^` first, then one char not in `not`).
pub(crate) fn after_group(h: &[u8], i: usize, not: &[u8]) -> [Option<usize>; 2] {
    [(i == 0).then_some(0), (i < h.len() && !not.contains(&h[i])).then_some(i + 1)]
}

/// `\b(?:w1|w2|…)\b` with the `i` flag: the first word, in the regex's order, that fits.
pub(crate) fn words_at(h: &[u8], i: usize, words: &[&str]) -> Option<(usize, usize)> {
    if !boundary(h, i) || i >= h.len() {
        return None;
    }
    let c = h[i].to_ascii_lowercase();
    words.iter().find_map(|w| {
        let e = i + w.len();
        (w.as_bytes()[0].to_ascii_lowercase() == c
            && e <= h.len()
            && h[i..e].eq_ignore_ascii_case(w.as_bytes())
            && boundary(h, e))
        .then_some((i, e))
    })
}

/// Top-level `new_line` (`\n`) and `empty` (`[ \t\r\n\f\v]+`), appended by jscpd after the language's rules.
pub(crate) fn new_line(h: &[u8], i: usize) -> Option<(usize, usize)> {
    (h.get(i) == Some(&b'\n')).then_some((i, i + 1))
}
pub(crate) fn empty(h: &[u8], i: usize) -> Option<(usize, usize)> {
    let n = h[i..].iter().take_while(|&&c| matches!(c, b' ' | b'\t' | b'\r' | b'\n' | 0x0b | 0x0c)).count();
    (n > 0).then_some((i, i + n))
}
/// A word list file (one per line, the regex's order), read once.
pub(crate) fn list(text: &'static str) -> Vec<&'static str> {
    text.lines().map(str::trim).filter(|l| !l.is_empty()).collect()
}
