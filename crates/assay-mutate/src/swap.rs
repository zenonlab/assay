//! The swaps of a line (C14): where a swapped symbol or word sits, where a dropped prefix sits, and the mutated
//! line. Literal search only, never inside a string.

pub(crate) fn is_word(op: &str) -> bool {
    op.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Byte position of the first `op` in `t`: whole word for a word, surrounded by spaces for a symbol, never inside
/// a `"…"` string. LITERAL search (paid 2026-12-01: as a regex, `||` matched everything). A swap inside a string
/// only changes text no test is owed (2026-12-10: `"core.trustCtime=false"` came out as a blind hunk).
pub(crate) fn find(t: &str, op: &str) -> Option<usize> {
    if is_word(op) {
        let ident = |c: char| c.is_ascii_alphanumeric() || c == '_';
        t.match_indices(op).map(|(i, _)| i).find(|&i| !in_string(t, i) && !t[..i].chars().next_back().is_some_and(ident) && !t[i + op.len()..].chars().next().is_some_and(ident))
    } else {
        t.match_indices(&format!(" {op} ")).map(|(i, _)| i + 1).find(|&i| !in_string(t, i) && left_operand(t, i))
    }
}

/// A swapped symbol is a BINARY operator: the text before byte `i` ends an operand. WARNING: `move || x`,
/// `f(|| x)` and `= || x` open a closure, never an `or`: swapped, they never build (2026-12-11: four `|| => &&`
/// mutants of one repository, no line of their hunk left to try, so no proof could ever be written).
pub(crate) fn left_operand(t: &str, i: usize) -> bool {
    let before = t[..i].trim_end();
    let Some(c) = before.chars().next_back() else { return false };
    if !(c.is_ascii_alphanumeric() || c == '_' || matches!(c, ')' | ']' | '}' | '?' | '\'' | '"')) {
        return false;
    }
    let word = &before[before.trim_end_matches(|c: char| c.is_ascii_alphanumeric() || c == '_').len()..];
    !matches!(word, "move" | "return" | "in" | "else" | "break")
}

/// Byte `i` of `t` lies inside a `"…"` string: an odd number of unescaped double quotes before it.
pub(crate) fn in_string(t: &str, i: usize) -> bool {
    let b = t.as_bytes();
    (0..i).filter(|&k| b[k] == b'"' && (k == 0 || b[k - 1] != b'\\')).count() % 2 == 1
}

/// A prefix symbol standing against its operand: never in a string, never right after a name or another symbol
/// of the same kind (`vec!`, `println!(`, `!!`), and followed by a name, `(`, `&` or `*` (never `!=`, never `#![`).
pub(crate) fn find_prefix(t: &str, op: &str) -> Option<usize> {
    let ident = |c: char| c.is_ascii_alphanumeric() || c == '_';
    t.match_indices(op).map(|(i, _)| i).find(|&i| {
        let before = t[..i].chars().next_back();
        let after = t[i + op.len()..].chars().next();
        !in_string(t, i) && !before.is_some_and(|c| ident(c) || op.contains(c)) && after.is_some_and(|c| ident(c) || matches!(c, '(' | '&' | '*'))
    })
}

/// The mutated line, or `None` when `from` is not on it. An empty `to` is a drop (`Rules::drops`).
pub fn mutate(t: &str, from: &str, to: &str) -> Option<String> {
    let i = if to.is_empty() { find_prefix(t, from)? } else { find(t, from)? };
    Some(format!("{}{to}{}", &t[..i], &t[i + from.len()..]))
}
