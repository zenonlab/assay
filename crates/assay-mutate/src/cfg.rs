//! Code built only for ANOTHER system (C14): what a `#[cfg(...)]` says about a target, and the lines and files
//! it sets aside, so a mutant is never judged by a system that does not build it.

use super::*;

/// The system a build targets, as `#[cfg(...)]` reads it: `family` (`unix`, `windows`), `os` (`linux`, `macos`…).
pub struct Target<'a> {
    pub family: &'a str,
    pub os: &'a str,
}

/// The system this binary runs on: the one whose tests the bench plays.
pub const HERE: Target<'static> = Target { family: std::env::consts::FAMILY, os: std::env::consts::OS };

/// What a `cfg` predicate says about `t`: `Some` when it names only the system (`unix`, `windows`,
/// `target_os = "…"`, `target_family = "…"`, through `not`, `all`, `any`), `None` when it depends on anything
/// else (`test`, a feature): such code may be built here, so it is never set aside.
pub fn cfg_holds(p: &str, t: &Target) -> Option<bool> {
    let p = p.trim();
    let call = |name: &str| p.strip_prefix(name).map(str::trim_start).and_then(|r| r.strip_prefix('(')).and_then(|r| r.strip_suffix(')'));
    if let Some(inner) = call("not") {
        return cfg_holds(inner, t).map(|v| !v);
    }
    for (name, all) in [("all", true), ("any", false)] {
        if let Some(inner) = call(name) {
            let v: Vec<Option<bool>> = top_level_args(inner).iter().map(|a| cfg_holds(a, t)).collect();
            let decisive = Some(!all);
            return if v.contains(&decisive) { decisive } else if v.iter().all(|x| x.is_some()) { Some(all) } else { None };
        }
    }
    match p {
        "unix" => return Some(t.family == "unix"),
        "windows" => return Some(t.family == "windows"),
        _ => {}
    }
    let (k, v) = p.split_once('=')?;
    let v = v.trim().trim_matches('"');
    match k.trim() {
        "target_os" => Some(v == t.os),
        "target_family" => Some(v == t.family),
        _ => None,
    }
}

/// The comma-separated arguments of a predicate list, commas inside parentheses kept.
pub(crate) fn top_level_args(s: &str) -> Vec<&str> {
    let (mut out, mut depth, mut start) = (vec![], 0i32, 0);
    for (i, c) in s.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            ',' if depth == 0 => {
                out.push(&s[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(&s[start..]);
    out.into_iter().filter(|a| !a.trim().is_empty()).collect()
}

/// The predicate of a `#[cfg(…)]` attribute line and the code written after it on the same line.
pub(crate) fn cfg_attribute(line: &str) -> Option<(&str, &str)> {
    let rest = line.trim_start().strip_prefix("#[cfg(")?;
    let mut depth = 1i32;
    for (i, c) in rest.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some((&rest[..i], rest[i + 1..].trim_start().strip_prefix(']')?));
                }
            }
            _ => {}
        }
    }
    None
}

/// The braces of a line of code, outside strings, characters and `//` comments: `+1` / `-1` each.
pub(crate) fn braces(line: &str) -> Vec<i32> {
    let b = line.as_bytes();
    let (mut out, mut i, mut in_str) = (vec![], 0, false);
    while i < b.len() {
        match b[i] {
            b'\\' if in_str => i += 1,
            b'"' => in_str = !in_str,
            b'/' if !in_str && b.get(i + 1) == Some(&b'/') => break,
            b'\'' if !in_str && b.get(i + 2) == Some(&b'\'') => i += 2,
            b'{' if !in_str => out.push(1),
            b'}' if !in_str => out.push(-1),
            _ => {}
        }
        i += 1;
    }
    out
}

/// Is line `line` (1-based) of `text` compiled only for another system than `t`? It is when an enclosing item or
/// block, or the statement itself, carries a `#[cfg(…)]` that is false for `t` (`#[cfg(unix)]` then `fn x() {`,
/// `#[cfg(unix)] { … }`, `#[cfg(windows)] use x;`). Brace counting, never a parser: braces in strings, characters
/// and comments are skipped; an attribute whose predicate depends on anything else sets nothing aside.
pub fn elsewhere(text: &str, line: usize, t: &Target) -> bool {
    let (mut depth, mut gated, mut pending) = (0i32, Vec::<i32>::new(), false);
    for (i, raw) in text.lines().enumerate() {
        let mut code = raw;
        if let Some((pred, after)) = cfg_attribute(raw) {
            pending |= cfg_holds(pred, t) == Some(false);
            code = after;
        }
        let inside = pending || !gated.is_empty();
        let item = code.trim();
        let attribute_only = item.is_empty() || item.starts_with("#[");
        for d in braces(code) {
            if d > 0 {
                depth += 1;
                if pending {
                    gated.push(depth);
                    pending = false;
                }
            } else {
                if gated.last() == Some(&depth) {
                    gated.pop();
                }
                depth -= 1;
            }
        }
        if !attribute_only && item.ends_with(';') && !item.contains('{') {
            pending = false;
        }
        if i + 1 == line {
            return inside;
        }
    }
    false
}

/// Files a parent module compiles only for another system (`#[cfg(unix)]` then `mod unix;`): `parent` = the
/// declaring file's path. Every line of such a file is elsewhere.
pub fn elsewhere_files(parent: &str, text: &str, t: &Target) -> Vec<String> {
    let dir = module_dir(parent);
    text.lines()
        .enumerate()
        .filter_map(|(i, l)| out_of_line_module(l).filter(|_| elsewhere(text, i + 1, t)))
        .flat_map(|n| [format!("{dir}{n}.rs"), format!("{dir}{n}/mod.rs")])
        .collect()
}
