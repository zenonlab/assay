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

/// The arguments of the predicate `p` when it is `name(…)`.
fn call<'a>(p: &'a str, name: &str) -> Option<&'a str> {
    p.trim().strip_prefix(name)?.trim_start().strip_prefix('(')?.strip_suffix(')')
}

/// Whether code under the predicate `p` is built ONLY where `flag` holds: `flag` itself, one member of an `all(…)`,
/// every member of an `any(…)`. ⚠️ `any(test, feature = "x")` ships with that feature and `not(test)` is the shipped
/// code: neither requires `test`, in doubt the code is mutated.
pub(crate) fn requires(p: &str, flag: &str) -> bool {
    if let Some(inner) = call(p, "all") {
        return top_level_args(inner).iter().any(|a| requires(a, flag));
    }
    if let Some(inner) = call(p, "any") {
        let v = top_level_args(inner);
        return !v.is_empty() && v.iter().all(|a| requires(a, flag));
    }
    p.trim() == flag
}

/// What follows the attribute on `line` when it gates its item as `marker` does: the marker itself, or a `#[cfg(…)]`
/// that requires the marker's own predicate (`#[cfg(all(test, windows))]` for `#[cfg(test)]`). THE one reading of the
/// test marker: 2026-12-23, an exact prefix took a test's own `&&` for shipped code and said it blind.
pub(crate) fn gated_after<'a>(line: &'a str, marker: &str) -> Option<&'a str> {
    let l = line.trim_start();
    if let Some(after) = l.strip_prefix(marker) {
        return Some(after);
    }
    let (flag, _) = cfg_attribute(marker)?;
    let (p, after) = cfg_attribute(l)?;
    requires(p, flag).then_some(after)
}

/// What a `cfg` predicate says about `t`: `Some` when it names only the system (`unix`, `windows`,
/// `target_os = "…"`, `target_family = "…"`, through `not`, `all`, `any`), `None` when it depends on anything
/// else (`test`, a feature): such code may be built here, so it is never set aside.
pub fn cfg_holds(p: &str, t: &Target) -> Option<bool> {
    let p = p.trim();
    if let Some(inner) = call(p, "not") {
        return cfg_holds(inner, t).map(|v| !v);
    }
    for (name, all) in [("all", true), ("any", false)] {
        if let Some(inner) = call(p, name) {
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Sabotages: `any` read as `all`, an empty `any()`, the exact prefix alone.
    #[test]
    fn code_that_only_a_test_build_holds_is_test_code_whatever_the_form() {
        let m = "#[cfg(test)]";
        for l in ["#[cfg(test)] mod t;", "  #[cfg(all(test, windows))] mod t;", "#[cfg(all(unix, all(test, not(miri))))] mod t;", "#[cfg(any(all(test, unix), all(test, windows)))] mod t;"] {
            assert_eq!(gated_after(l, m).map(str::trim), Some("mod t;"), "{l}");
        }
        for l in ["#[cfg(any(test, feature = \"x\"))]", "#[cfg(not(test))]", "#[cfg(all(not(test), unix))]", "#[cfg(any())]", "#[cfg(windows)]", "#[cfg(feature = \"test\")]", "/// #[cfg(all(test, unix))]", "mod t;"] {
            assert_eq!(gated_after(l, m), None, "{l}");
        }
        let rules = Rules { swaps: vec![], drops: vec![], skip_lines: vec![], skip_containing: vec![], chain_swaps: vec![], binding_words: vec![], test_files: vec![], test_marker: Some(m.into()) };
        let text = "#[cfg(all(test, windows))]\nmod t {\n    a && b;\n}\nfn real() {\n    a && b;\n}\n";
        assert!(rules.after_test_marker(text, 3) && !rules.after_test_marker(text, 6));
        assert_eq!(rules.test_only_files("src/lib.rs", "#[cfg(all(test, unix))]\nmod low;\nmod real;\n"), ["src/low.rs", "src/low/mod.rs"]);
    }
}
