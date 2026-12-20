//! AUTOMATIC MUTATION (contract C14): the bench breaks ONE line of the change itself, requires a test to
//! see it, then puts the code back. It fights the author's blind spot: a change no test can see is not
//! proven.
//! The operators, the comment and test markers are the PROJECT's (assay.conf), never written here: the
//! bench knows no language. Choose type-preserving swaps (`== !=`, `true false`) so the build still
//! passes and the red comes from a test.
//! WARNING: the original is kept BEFORE the mutation and put back on EVERY exit AND at the next bench's
//! entry: a bench killed halfway never leaves mutated code (`restore` is called unconditionally).
//! The bench mutates its OWN copy of the tree (`assay_git::sync_copy`), never the working folder: the folder
//! the mutant was written in is kept in the state (`mutation-where`) and `restore` puts the original back THERE.

use std::fs;
use std::path::Path;

use assay_state::State;

/// The project's mutation rules (assay.conf `mutate-*`).
#[derive(Clone, Debug, Default)]
pub struct Rules {
    /// `(from, to)`: a word (`true`) matches whole words, a symbol (`==`) matches between spaces.
    pub swaps: Vec<(String, String)>,
    /// A line starting with one of these (after indentation) is never mutated (comments, attributes).
    pub skip_lines: Vec<String>,
    /// A line holding one of these ANYWHERE is never mutated (e.g. `#[test]` after other text).
    pub skip_containing: Vec<String>,
    /// A swap among these is refused on a line holding one of `binding_words` or starting with one of
    /// them (e.g. `&& ||` in a Rust `if let` chain, where `||` does not compile).
    pub chain_swaps: Vec<String>,
    pub binding_words: Vec<String>,
    /// Path patterns of test files: never mutated.
    pub test_files: Vec<String>,
    /// A line after one holding this marker is inside the test module (e.g. `#[cfg(test)]`).
    pub test_marker: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mutation {
    pub file: String,
    pub line: usize,
    pub from: String,
    pub to: String,
    /// The line as written, before the mutation: what the ledger of killed mutants recognises it by.
    pub text: String,
}

/// Every mutant the change offers (C14): ONE per hunk (consecutive added lines of one file), its candidates in
/// line order (the first that builds is played; a swap that does not compile gives way to the next line), plus
/// the hunks no swap can break (`bare`, `file:line`), said and recorded, never judged.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Plan {
    pub hunks: Vec<Vec<Mutation>>,
    pub bare: Vec<String>,
    /// Hunks compiled only for ANOTHER system (`#[cfg(unix)]` code on Windows): no test here can see them, so
    /// they are named, written in the proof, and judged by a bench on their own system (2026-12-11).
    pub elsewhere: Vec<String>,
}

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
fn top_level_args(s: &str) -> Vec<&str> {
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
fn cfg_attribute(line: &str) -> Option<(&str, &str)> {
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
fn braces(line: &str) -> Vec<i32> {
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

/// Added lines `(file, line, text)` grouped into hunks: a run of consecutive lines of ONE file.
pub fn hunks(added: &[(String, usize, String)]) -> Vec<Vec<(String, usize, String)>> {
    let mut out: Vec<Vec<(String, usize, String)>> = vec![];
    for a in added {
        match out.last_mut() {
            Some(h) if h.last().is_some_and(|(f, l, _)| *f == a.0 && l + 1 == a.1) => h.push(a.clone()),
            _ => out.push(vec![a.clone()]),
        }
    }
    out
}

/// What the ledger of killed mutants knows a mutant by: file, swap, and the line's TEXT (never its number: a
/// line moved by an edit above it is the same mutant). One identity per line of the ledger.
pub fn identity(m: &Mutation) -> String {
    format!("{} {} {} {}", m.file, m.from, m.to, m.text.trim())
}

/// The ledger's text: the base tree the mutants were drawn against, then one identity per killed mutant.
pub fn ledger_text(base: &str, killed: &[String]) -> String {
    let mut t = format!("{base}\n");
    for k in killed {
        t.push_str(k);
        t.push('\n');
    }
    t
}

/// The mutants already seen red against `base`. WARNING: a ledger of ANOTHER base is empty here: its kills were
/// judged on other code, and replaying nothing on their word would let a hunk pass that no test saw on this one.
pub fn ledger_killed(text: Option<&str>, base: &str) -> Vec<String> {
    let Some(t) = text else { return vec![] };
    let mut l = t.lines();
    if l.next().map(str::trim) != Some(base) {
        return vec![];
    }
    l.map(str::to_string).filter(|x| !x.trim().is_empty()).collect()
}

fn is_word(op: &str) -> bool {
    op.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Byte position of the first `op` in `t`: whole word for a word, surrounded by spaces for a symbol, never inside
/// a `"…"` string. LITERAL search (paid 2026-12-01: as a regex, `||` matched everything). A swap inside a string
/// only changes text no test is owed (2026-12-10: `"core.trustCtime=false"` came out as a blind hunk).
fn find(t: &str, op: &str) -> Option<usize> {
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
fn left_operand(t: &str, i: usize) -> bool {
    let before = t[..i].trim_end();
    let Some(c) = before.chars().next_back() else { return false };
    if !(c.is_ascii_alphanumeric() || c == '_' || matches!(c, ')' | ']' | '}' | '?' | '\'' | '"')) {
        return false;
    }
    let word = &before[before.trim_end_matches(|c: char| c.is_ascii_alphanumeric() || c == '_').len()..];
    !matches!(word, "move" | "return" | "in" | "else" | "break")
}

/// Byte `i` of `t` lies inside a `"…"` string: an odd number of unescaped double quotes before it.
fn in_string(t: &str, i: usize) -> bool {
    let b = t.as_bytes();
    (0..i).filter(|&k| b[k] == b'"' && (k == 0 || b[k - 1] != b'\\')).count() % 2 == 1
}

/// The mutated line, or `None` when `from` is not on it.
pub fn mutate(t: &str, from: &str, to: &str) -> Option<String> {
    let i = find(t, from)?;
    Some(format!("{}{to}{}", &t[..i], &t[i + from.len()..]))
}

impl Rules {
    /// The swap to apply on this line, or none.
    pub fn swap(&self, t: &str) -> Option<(String, String)> {
        let s = t.trim_start();
        if self.skip_lines.iter().any(|p| s.starts_with(p.as_str())) || self.skip_containing.iter().any(|p| t.contains(p.as_str())) {
            return None;
        }
        self.swaps
            .iter()
            .find(|(from, _)| {
                if find(t, from).is_none() {
                    return false;
                }
                let chain = self.chain_swaps.contains(from);
                !(chain && (self.chain_swaps.iter().any(|c| s.starts_with(c.as_str())) || self.binding_words.iter().any(|w| find(t, w).is_some())))
            })
            .cloned()
    }

    /// Picks the mutation: the first candidate of the first hunk of `plan`. None = nothing to break.
    pub fn choose(&self, added: &[(String, usize, String)], in_tests: &dyn Fn(&str, usize) -> bool, rank: &dyn Fn(&str) -> u8, matches: &dyn Fn(&str, &str) -> bool) -> Option<Mutation> {
        self.plan(added, in_tests, &|_, _| false, rank, matches).hunks.into_iter().next().and_then(|h| h.into_iter().next())
    }

    /// The mutants of a change: every hunk of ADDED lines outside test files and test modules
    /// (`in_tests(file, line)`), lowest `rank` first (0 = cheapest to rebuild), then in diff order, so the
    /// mutants of one file follow each other and its build stays warm. A hunk of only blank, skipped (comment)
    /// or test lines is no code: neither a mutant nor `bare`. Lines built only for another system
    /// (`elsewhere(file, line)`) are never mutated here; a hunk of only such lines is named `elsewhere`.
    pub fn plan(&self, added: &[(String, usize, String)], in_tests: &dyn Fn(&str, usize) -> bool, elsewhere: &dyn Fn(&str, usize) -> bool, rank: &dyn Fn(&str) -> u8, matches: &dyn Fn(&str, &str) -> bool) -> Plan {
        let mut ranked: Vec<(u8, Vec<Mutation>)> = vec![];
        let (mut bare, mut other) = (vec![], vec![]);
        for h in hunks(added) {
            let file = &h[0].0;
            if self.test_files.iter().any(|p| matches(p, file)) {
                continue;
            }
            // Cheap tests first: blank and skipped lines; `in_tests` reads the file (git) last.
            let code: Vec<&(String, usize, String)> = h.iter().filter(|(_, _, t)| !self.no_code(t)).filter(|(f, l, _)| !in_tests(f, *l)).collect();
            let Some(first) = code.first() else { continue };
            let code: Vec<&(String, usize, String)> = code.iter().copied().filter(|(f, l, _)| !elsewhere(f, *l)).collect();
            if code.is_empty() {
                other.push(format!("{}:{}", first.0, first.1));
                continue;
            }
            let first = code[0];
            let c: Vec<Mutation> = code.iter().filter_map(|(f, l, t)| self.swap(t).map(|(from, to)| Mutation { file: f.clone(), line: *l, from, to, text: t.clone() })).collect();
            if c.is_empty() {
                bare.push(format!("{}:{}", first.0, first.1));
            } else {
                ranked.push((rank(file), c));
            }
        }
        ranked.sort_by_key(|(r, _)| *r);
        Plan { hunks: ranked.into_iter().map(|(_, c)| c).collect(), bare, elsewhere: other }
    }

    /// A line that is no code to mutate: blank, or skipped by the project's rules (a comment, an attribute).
    fn no_code(&self, t: &str) -> bool {
        let s = t.trim_start();
        s.is_empty() || self.skip_lines.iter().any(|p| s.starts_with(p.as_str())) || self.skip_containing.iter().any(|p| t.contains(p.as_str()))
    }

    /// True when line `line` lies INSIDE the item a test marker gates: from the marker to that item's end (its `;`,
    /// or the brace that closes it). A marker followed by an out-of-line declaration (`mod proof;`) gates that one
    /// line: it makes another FILE test-only (`test_only_files`). WARNING: never `any line after a marker` again:
    /// a `#[cfg(test)] mod proof;` at the top of a file hid the whole file (2026-12-11), and a `#[cfg(test)] const`
    /// in forge-os hid the 650 lines of real code after it, never mutated, never said (2026-12-20).
    /// Whether line `line` of `file` is test code: a file under a test-only parent module, or a line after the test
    /// marker. A file `show` cannot read counts as test: never mutated on a guess.
    pub fn in_tests(&self, file: &str, line: usize, show: &dyn Fn(&str) -> Option<String>) -> bool {
        under_parent(file, show, &|p, t| self.test_only_files(p, t), 8) || show(file).map(|t| self.after_test_marker(&t, line)).unwrap_or(true)
    }

    pub fn after_test_marker(&self, text: &str, line: usize) -> bool {
        let Some(m) = self.test_marker.as_deref() else { return false };
        let lines: Vec<&str> = text.lines().collect();
        let target = line.saturating_sub(1);
        let mut i = 0;
        while i < lines.len() && i <= target {
            // WARNING: the marker counts only where it OPENS the line, as an attribute does. A comment naming it
            // (`/// e.g. #[cfg(test)]`) once hid the whole rest of its file, the mutation engine itself (2026-12-11).
            if !lines[i].trim_start().starts_with(m) {
                i += 1;
                continue;
            }
            let end = gated_item_end(&lines, i, m);
            if target <= end {
                return true;
            }
            i = end.saturating_add(1);
        }
        false
    }

    /// Files a parent module declares test-only: the declaration right after the test marker that names an
    /// out-of-line module (`#[cfg(test)]` then `mod proof;`). `parent` = the declaring file's path. Paid on
    /// 08/12/2026: such a file (compiled into the tests only) was mutated, no programme could see it.
    pub fn test_only_files(&self, parent: &str, text: &str) -> Vec<String> {
        let Some(m) = self.test_marker.as_deref() else { return vec![] };
        let lines: Vec<&str> = text.lines().collect();
        let mut names = vec![];
        for (i, l) in lines.iter().enumerate() {
            let Some(after) = l.trim_start().strip_prefix(m) else { continue };
            let decl = if after.trim().is_empty() { lines[i + 1..].iter().find(|n| !n.trim().is_empty()).copied() } else { Some(after) };
            if let Some(name) = decl.and_then(out_of_line_module) {
                names.push(name);
            }
        }
        let dir = module_dir(parent);
        names.into_iter().flat_map(|n| [format!("{dir}{n}.rs"), format!("{dir}{n}/mod.rs")]).collect()
    }
}

/// `mod NAME;` (with an optional `pub`/`pub(..)`) = an out-of-line module declaration: its NAME.
/// The last line (index) of the item the marker on line `at` gates, read from just after the marker (blank lines,
/// attributes and comments in between hold no `;` nor brace that counts): the item ends at its first `;` met before
/// any brace, or where the braces it opens close again. Braces inside strings, char literals and `//`
/// comments are not counted. An item still open at the end of the text runs past it (`usize::MAX`).
fn gated_item_end(lines: &[&str], at: usize, marker: &str) -> usize {
    let after = lines[at].trim_start().strip_prefix(marker).unwrap_or("");
    let (mut depth, mut opened, mut in_str) = (0i64, false, false);
    for (k, l) in lines.iter().enumerate().skip(at) {
        let code = if k == at { after } else { l };
        let b = code.as_bytes();
        let mut j = 0;
        while j < b.len() {
            let c = b[j];
            if in_str {
                if c == b'\\' {
                    j += 1;
                } else if c == b'"' {
                    in_str = false;
                }
            } else if c == b'/' && b.get(j + 1) == Some(&b'/') {
                break;
            } else if c == b'\'' && b.get(j + 2) == Some(&b'\'') && matches!(b.get(j + 1), Some(b'{' | b'}' | b'"' | b';')) {
                j += 2;
            } else if c == b'"' {
                in_str = true;
            } else if c == b'{' {
                depth += 1;
                opened = true;
            } else if c == b'}' {
                depth -= 1;
                if opened && depth <= 0 {
                    return k;
                }
            } else if c == b';' && !opened {
                return k;
            }
            j += 1;
        }
    }
    usize::MAX
}

fn out_of_line_module(line: &str) -> Option<String> {
    let t = line.trim();
    let t = t.strip_prefix("pub").map(|r| r.trim_start_matches(|c: char| c != ' ').trim_start()).unwrap_or(t);
    let name = t.strip_prefix("mod ")?.trim().strip_suffix(';')?.trim();
    (!name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || c == '_')).then(|| name.to_string())
}

/// The folder a file's child modules live in: `a/mod.rs`, `a/lib.rs`, `a/main.rs` ⇒ `a/`; `a/b.rs` ⇒ `a/b/`.
fn module_dir(file: &str) -> String {
    let (dir, name) = file.rsplit_once('/').unwrap_or(("", file));
    let pre = if dir.is_empty() { String::new() } else { format!("{dir}/") };
    match name {
        "mod.rs" | "lib.rs" | "main.rs" => pre,
        _ => format!("{pre}{}/", name.strip_suffix(".rs").unwrap_or(name)),
    }
}

/// The files that may declare `file` as their child module (Rust layout): the caller reads each that exists.
/// Whether a parent module of `file` (`module_parents`, at most `depth` levels up) names it in `declared`
/// (`Settings::test_only_files`, `elsewhere_files`), or is itself so named: an attribute on a `mod x;` holds for
/// every file below it. `show` reads a file of the tree (`None` = absent). The ONE walk of both questions.
pub fn under_parent(file: &str, show: &dyn Fn(&str) -> Option<String>, declared: &dyn Fn(&str, &str) -> Vec<String>, depth: u8) -> bool {
    depth > 0
        && module_parents(file).iter().any(|p| {
            p != file && show(p).is_some_and(|t| declared(p, &t).iter().any(|x| x == file) || under_parent(p, show, declared, depth - 1))
        })
}

/// Whether line `line` of `file` is built only for another system than `t`: the file under a parent built
/// elsewhere, or the line inside a `#[cfg]` false for `t`. An unreadable file is no evidence: built here.
pub fn built_elsewhere(file: &str, line: usize, show: &dyn Fn(&str) -> Option<String>, t: &Target) -> bool {
    under_parent(file, show, &|p, x| elsewhere_files(p, x, t), 8) || show(file).is_some_and(|x| elsewhere(&x, line, t))
}

pub fn module_parents(file: &str) -> Vec<String> {
    let (dir, name) = file.rsplit_once('/').unwrap_or(("", file));
    let (dir, _) = if name == "mod.rs" { dir.rsplit_once('/').map(|(d, n)| (d, n)).unwrap_or(("", dir)) } else { (dir, name) };
    let pre = if dir.is_empty() { String::new() } else { format!("{dir}/") };
    let mut p = vec![format!("{pre}mod.rs"), format!("{pre}lib.rs"), format!("{pre}main.rs")];
    if !dir.is_empty() {
        p.push(format!("{dir}.rs"));
    }
    p
}

const RUNNING: assay_state::Name = assay_state::name::MUTATION_RUNNING;
const ORIGINAL: assay_state::Name = assay_state::name::MUTATION_ORIGINAL;
const WHERE: assay_state::Name = assay_state::name::MUTATION_WHERE;

/// Applies the mutation under `root`, original kept in the state. Refused: a mutation already running,
/// a mutation with no effect (code put back at once).
pub fn apply(root: &Path, state: &State, m: &Mutation) -> Result<String, String> {
    if let Some(e) = state.read(RUNNING) {
        return Err(format!("REFUSED: a mutation is already running ({e})"));
    }
    let path = root.join(&m.file);
    let original = fs::read_to_string(&path).map_err(|e| format!("REFUSED: {} unreadable ({e})", m.file))?;
    fs::write(state.path(ORIGINAL), &original).map_err(|e| e.to_string())?;
    state.write(WHERE, &root.display().to_string()).map_err(|e| e.to_string())?;
    state.write(RUNNING, &format!("{} {} {} {}", m.file, m.line, m.from, m.to)).map_err(|e| e.to_string())?;
    let end = if original.contains("\r\n") { "\r\n" } else { "\n" };
    let mut lines: Vec<String> = original.lines().map(str::to_string).collect();
    match lines.get(m.line.wrapping_sub(1)).and_then(|t| mutate(t, &m.from, &m.to)) {
        Some(t) => {
            lines[m.line - 1] = t;
            let mut text = lines.join(end);
            if original.ends_with('\n') {
                text.push_str(end);
            }
            fs::write(&path, text).map_err(|e| e.to_string())?;
            Ok(format!("automatic mutation: {}:{} \"{}\" => \"{}\"", m.file, m.line, m.from, m.to))
        }
        None => {
            restore(root, state)?;
            Err(format!("REFUSED: mutation with no effect ({}:{})", m.file, m.line))
        }
    }
}

/// Puts the original code back if a mutation is running, in the folder it was written in (`mutation-where`; a
/// record from an older bench has none: `root`); nothing running = `Ok(None)`.
pub fn restore(root: &Path, state: &State) -> Result<Option<String>, String> {
    let Some(e) = state.read(RUNNING) else { return Ok(None) };
    let file = e.split_whitespace().next().unwrap_or("").to_string();
    let original = fs::read(state.path(ORIGINAL)).map_err(|x| format!("ALERT: mutation original missing ({x}); {e}"))?;
    let at = state.read(WHERE).map(|w| std::path::PathBuf::from(w.trim())).filter(|w| !w.as_os_str().is_empty()).unwrap_or_else(|| root.to_path_buf());
    fs::write(at.join(&file), original).map_err(|x| x.to_string())?;
    state.remove(ORIGINAL).map_err(|x| x.to_string())?;
    let _ = state.remove(WHERE);
    state.remove(RUNNING).map_err(|x| x.to_string())?;
    Ok(Some(format!("mutation restored: {file}")))
}

/// The state record of the last automatic mutation's verdict (C14): what a commit gate reads.
pub const PROOF: assay_state::Name = assay_state::name::MUTATION_PROOF;

/// The proof's text: the tree the mutants were made on, then one `blind <mutation>` per hunk no test saw and one
/// `unbuilt <mutation>` per hunk no swap built (FIRST: line 2 then names an unproven hunk, so a gate that reads
/// only lines 1-2 refuses the whole proof, fail-closed), one `red <mutation>` per hunk a test saw (`none` when
/// nothing at all could be broken), one `bare <file:line>` per hunk no swap could break, one `elsewhere <file:line>`
/// per hunk built for another system, and, when a hunk is unproven, `base <tree>`: the base this run started from,
/// so the next run replays the unproven hunks (never hidden by a moved base). WARNING: a commit gate judges each
/// file it commits against this text (`proof_tree` + `proof_unproven`, and their copy in that gate): a file named
/// by a `blind`/`unbuilt` line is refused, every other file of the tree passes. 2026-12-11: a proof written only
/// when EVERY hunk was red let one old blind hunk (dictation) block a commit of another file (login screen).
pub fn proof_text(tree: &str, red: &[String], blind: &[String], unbuilt: &[String], bare: &[String], elsewhere: &[String], base: Option<&str>) -> String {
    let mut t = format!("{tree}\n");
    for m in blind {
        t.push_str(&format!("blind {m}\n"));
    }
    for m in unbuilt {
        t.push_str(&format!("unbuilt {m}\n"));
    }
    if red.is_empty() && blind.is_empty() && unbuilt.is_empty() {
        t.push_str("none\n");
    }
    for m in red {
        t.push_str(&format!("red {m}\n"));
    }
    for b in bare {
        t.push_str(&format!("bare {b}\n"));
    }
    for e in elsewhere {
        t.push_str(&format!("elsewhere {e}\n"));
    }
    if let Some(b) = base.filter(|_| !blind.is_empty() || !unbuilt.is_empty()) {
        t.push_str(&format!("base {b}\n"));
    }
    t
}

/// The verdict words a proof's line 2 may carry.
const VERDICTS: [&str; 4] = ["none", "red ", "blind ", "unbuilt "];

/// The tree a proof certifies, if the text is a proof (line 1 a tree, line 2 a verdict).
pub fn proof_tree(text: &str) -> Option<&str> {
    let mut l = text.lines();
    let (tree, verdict) = (l.next()?.trim(), l.next()?.trim());
    (!tree.is_empty() && VERDICTS.iter().any(|v| verdict == "none" || (v.ends_with(' ') && verdict.starts_with(v)))).then_some(tree)
}

/// The files a proof does NOT prove: each one named by a `blind` or `unbuilt` line (`<file>:<line> …`).
pub fn proof_unproven(text: &str) -> Vec<&str> {
    let mut f: Vec<&str> = text
        .lines()
        .filter_map(|l| l.strip_prefix("blind ").or_else(|| l.strip_prefix("unbuilt ")))
        .filter_map(|m| m.split(':').next())
        .collect();
    f.dedup();
    f
}

/// The base a partial proof (one with an unproven hunk) started from, if it says one.
pub fn proof_base(text: &str) -> Option<&str> {
    text.lines().find_map(|l| l.strip_prefix("base ")).map(str::trim).filter(|b| !b.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIN: Target = Target { family: "windows", os: "windows" };
    const LINUX: Target = Target { family: "unix", os: "linux" };

    #[test]
    fn a_cfg_names_the_system_or_says_nothing() {
        assert_eq!(cfg_holds("unix", &WIN), Some(false));
        assert_eq!(cfg_holds("unix", &LINUX), Some(true));
        assert_eq!(cfg_holds("windows", &WIN), Some(true));
        assert_eq!(cfg_holds("not(windows)", &WIN), Some(false));
        assert_eq!(cfg_holds("target_os = \"macos\"", &LINUX), Some(false));
        assert_eq!(cfg_holds("target_family = \"unix\"", &LINUX), Some(true));
        assert_eq!(cfg_holds("all(unix, feature = \"x\")", &WIN), Some(false), "one false member decides all()");
        assert_eq!(cfg_holds("all(unix, feature = \"x\")", &LINUX), None, "a feature may be off");
        assert_eq!(cfg_holds("any(windows, target_os = \"linux\")", &LINUX), Some(true));
        assert_eq!(cfg_holds("any(windows, test)", &LINUX), None);
        assert_eq!(cfg_holds("all(unix, not(target_os = \"macos\"))", &LINUX), Some(true));
        assert_eq!(cfg_holds("test", &WIN), None);
    }

    /// Sabotage (seen red 2026-12-11): every line counted as built here, so `#[cfg(unix)]` code on Windows was
    /// mutated, played green by tests that never contain it, and reported BLIND (forge, three hunks).
    #[test]
    fn code_built_for_another_system_is_set_aside_by_its_braces() {
        let t = "fn a() {\n    let x = 1;\n}\n#[cfg(unix)]\nfn b() {\n    let s = \"}\";\n    if c == '{' { x(); }\n}\nfn c() {\n    #[cfg(unix)]\n    {\n        y();\n    }\n    #[cfg(windows)]\n    z();\n    w();\n}\n#[cfg(unix)]\nfn d(\n    a: u8,\n) -> u8 {\n    a\n}\nfn e() {}\n";
        let on = |l| elsewhere(t, l, &WIN);
        assert!(!on(2), "plain code");
        assert!(on(5) && on(6) && on(7) && on(8), "a unix fn, braces in a string and a char skipped");
        assert!(!on(9) && on(12) && !on(16), "a unix block inside a fn, then plain code again");
        assert!(!on(15), "a windows statement is built on Windows");
        assert!(elsewhere(t, 15, &LINUX) && !elsewhere(t, 12, &LINUX));
        assert!(on(19) && on(20) && on(22), "a signature over several lines");
        assert!(!on(24), "after the gated fn");
        let parent = "#[cfg(unix)]\nmod unix;\n#[cfg(windows)]\nmod win;\nmod both;\n#[cfg(test)]\nmod t;\n";
        assert_eq!(elsewhere_files("crates/x/src/lib.rs", parent, &WIN), ["crates/x/src/unix.rs", "crates/x/src/unix/mod.rs"]);
    }

    /// Sabotage (seen blind by assay, 2026-12-11): `depth > 0 &&` swapped to `||`, every file counted built
    /// elsewhere and nothing mutated; the walk was then copied twice in main.rs, untested.
    #[test]
    fn a_file_under_a_parent_built_elsewhere_is_elsewhere_too() {
        let files = |f: &str| match f {
            "src/lib.rs" => Some("#[cfg(unix)]\nmod unix;\nmod both;\n".to_string()),
            "src/unix.rs" => Some("mod deep;\n".to_string()),
            "src/both.rs" => Some("mod inner;\n".to_string()),
            _ => None,
        };
        let here = |p: &str, t: &str| elsewhere_files(p, t, &WIN);
        assert!(under_parent("src/unix.rs", &files, &here, 8), "named by its parent");
        assert!(under_parent("src/unix/deep.rs", &files, &here, 8), "below a file built elsewhere");
        assert!(!under_parent("src/unix/deep.rs", &files, &here, 1), "the walk stops at its depth");
        assert!(!under_parent("src/both/inner.rs", &files, &here, 8), "built on every system");
        assert!(!under_parent("src/lib.rs", &files, &here, 8), "the root has no parent naming it");
        // Sabotage (seen blind by assay, 2026-12-11): `||` swapped, a line gated in its own file was built here.
        let own = |f: &str| (f == "src/a.rs").then(|| "fn a() {}\n#[cfg(unix)]\nfn b() {\n    x();\n}\n".to_string());
        assert!(built_elsewhere("src/a.rs", 4, &own, &WIN) && !built_elsewhere("src/a.rs", 1, &own, &WIN));
        assert!(built_elsewhere("src/unix.rs", 1, &files, &WIN), "or under its parent");
        assert!(!built_elsewhere("src/gone.rs", 1, &own, &WIN), "unreadable: built here");
    }

    /// Sabotage (seen blind by assay, 2026-12-11): `unwrap_or(true)` swapped, an unreadable file was mutated.
    #[test]
    fn a_test_line_is_under_a_test_parent_or_after_the_marker() {
        let r = rust();
        let files = |f: &str| match f {
            "src/lib.rs" => Some("fn a() {}\n#[cfg(test)]\nmod proof;\n#[cfg(test)]\nmod t {\n    x();\n}\n".to_string()),
            "src/proof.rs" => Some("fn p() {}\n".to_string()),
            _ => None,
        };
        assert!(r.in_tests("src/proof.rs", 1, &files), "a test-only file");
        assert!(r.in_tests("src/lib.rs", 6, &files) && !r.in_tests("src/lib.rs", 1, &files), "after the marker only");
        assert!(r.in_tests("src/gone.rs", 1, &files), "unreadable: never mutated on a guess");
    }

    #[test]
    fn a_hunk_built_only_elsewhere_is_named_never_mutated() {
        let added: Vec<(String, usize, String)> = [("src/a.rs", 4, "    if a == b {"), ("src/a.rs", 5, "    x == y"), ("src/b.rs", 9, "    p == q")].iter().map(|(f, l, t)| (f.to_string(), *l, t.to_string())).collect();
        let m = |p: &str, f: &str| p.split('*').filter(|x| !x.is_empty()).all(|x| f.contains(x));
        let away = |f: &str, l: usize| f.ends_with("b.rs") || l == 4;
        let p = rust().plan(&added, &|_, _| false, &away, &|_| 0, &m);
        assert_eq!(p.elsewhere, ["src/b.rs:9"]);
        assert_eq!(p.hunks.len(), 1);
        assert_eq!(p.hunks[0].iter().map(|m| m.line).collect::<Vec<_>>(), [5], "the line built elsewhere is never a candidate");
    }

    /// Sabotage (2026-12-11): the proof written only when every hunk was red (one old blind hunk refused every
    /// commit of every other file); `blind` after `red` (a gate reading two lines passed a blind file); no `base`
    /// (the next run started after the blind hunk and never replayed it).
    #[test]
    fn a_proof_names_its_tree_and_only_a_verdict_makes_one() {
        let r = |x: &[&str]| x.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(proof_tree(&proof_text("abc", &r(&["a.rs:3 == => !="]), &[], &[], &[], &[], None)), Some("abc"));
        assert_eq!(proof_tree(&proof_text("abc", &[], &[], &[], &r(&["a.rs:9"]), &[], None)), Some("abc"));
        assert_eq!(proof_text("abc", &r(&["a.rs:3 x", "b.rs:1 y"]), &[], &[], &r(&["c.rs:2"]), &r(&["u.rs:4"]), Some("old")), "abc\nred a.rs:3 x\nred b.rs:1 y\nbare c.rs:2\nelsewhere u.rs:4\n", "all red: no base");
        assert_eq!(proof_tree("abc\nlost x\n"), None);
        assert_eq!(proof_tree("abc\n"), None);
        assert_eq!(proof_tree("\nred x\n"), None);
    }

    /// The exact proof of 2026-12-11 (login screen proven, dictation blind, notifications unbuilt): this literal is
    /// copied verbatim in safe-growth's `a_blind_hunk_refuses_its_own_file_and_never_another` (one contract, C14).
    #[test]
    fn a_partial_proof_lists_its_unproven_hunks_first_and_keeps_its_base() {
        let r = |x: &[&str]| x.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let mixed = proof_text("abc", &r(&["src/login.rs:40 && => ||"]), &r(&["src/dictation.rs:907 == => !="]), &r(&["src/notifications.rs:571 < => <="]), &[], &[], Some("old"));
        assert_eq!(mixed, "abc\nblind src/dictation.rs:907 == => !=\nunbuilt src/notifications.rs:571 < => <=\nred src/login.rs:40 && => ||\nbase old\n");
        assert_eq!(proof_tree(&mixed), Some("abc"));
        assert!(!mixed.lines().nth(1).unwrap().starts_with("red ") && mixed.lines().nth(1).unwrap() != "none", "a gate reading two lines refuses it");
        assert_eq!(proof_unproven(&mixed), ["src/dictation.rs", "src/notifications.rs"]);
        assert_eq!(proof_base(&mixed), Some("old"));
        assert!(proof_unproven(&proof_text("abc", &r(&["a.rs:3 x"]), &[], &[], &[], &[], None)).is_empty());
    }

    fn v(t: &[&str]) -> Vec<String> {
        t.iter().map(|s| s.to_string()).collect()
    }

    /// The Rust rules a project would write in its assay.conf.
    fn rust() -> Rules {
        let pairs = [("==", "!="), ("!=", "=="), ("true", "false"), ("false", "true"), ("&&", "||"), ("||", "&&"), ("<=", ">"), (">=", "<")];
        Rules {
            swaps: pairs.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect(),
            skip_lines: v(&["//", "#["]),
            skip_containing: v(&["#[test]"]),
            chain_swaps: v(&["&&", "||"]),
            binding_words: v(&["let"]),
            test_files: v(&["*/tests/*", "*/tests.rs"]),
            test_marker: Some("#[cfg(test)]".into()),
        }
    }

    fn s(a: &str, b: &str) -> Option<(String, String)> {
        Some((a.into(), b.into()))
    }

    #[test]
    fn operators_are_found_literally() {
        let r = rust();
        assert_eq!(r.swap("    if a == b {"), s("==", "!="));
        assert_eq!(r.swap("    let ok = true;"), s("true", "false"));
        assert_eq!(r.swap("    let x = untrue;"), None, "whole words only");
        assert_eq!(r.swap("    if a || b {"), s("||", "&&"));
        assert_eq!(r.swap("    // a == b"), None);
        assert_eq!(r.swap("    #[cfg(test)]"), None);
        assert_eq!(r.swap("    fn t() {} #[test] fn u() { a == b }"), None, "a marker anywhere on the line: never mutated");
        assert_eq!(r.swap("        && b"), None, "condition continuation: never && <=> ||");
        assert_eq!(r.swap("    if let Some(x) = y && x > 0 {"), None, "if let: || does not compile");
        assert_eq!(mutate("if a <= b {", "<=", ">"), Some("if a > b {".to_string()));
        assert_eq!(Rules::default().swap("if a == b {"), None, "no rules in assay.conf: nothing mutated");
        assert_eq!(r.swap(r#"    c.args(["-c", "core.trustCtime=false"]);"#), None, "a word inside a string is text, never code");
        assert_eq!(mutate(r#"say("a == b"); if c == d {"#, "==", "!="), Some(r#"say("a == b"); if c != d {"#.to_string()), "the operator OUTSIDE the string");
        assert_eq!(r.swap(r#"    let q = "say \"a\" == "; ok = true;"#), s("true", "false"), "an escaped quote does not close the string");
    }

    /// A closure without arguments is no `or` (2026-12-11: swapped, it never builds).
    #[test]
    fn the_bars_of_a_closure_are_never_swapped() {
        let r = rust();
        assert_eq!(r.swap("    std::thread::spawn(move || {"), None, "move ||: a closure");
        assert_eq!(r.swap(r#"    env_or("APPDATA", || join(&a))"#), None, ", ||: a closure");
        assert_eq!(r.swap("    fail_open(d, || {"), None);
        assert_eq!(mutate("let f = || a || b;", "||", "&&"), Some("let f = || a && b;".to_string()), "the `or` after the closure");
        assert_eq!(r.swap("    ok = f(x) || y[0] == 1;"), s("==", "!="), "after `)` the || is an or, the first swap rule still decides");
        assert_eq!(mutate("ok = f(x) || y;", "||", "&&"), Some("ok = f(x) && y;".to_string()));
        assert_eq!(mutate(" || x", "||", "&&"), None, "nothing before it: no left operand");
    }

    #[test]
    fn the_choice_skips_tests_and_prefers_the_low_rank() {
        let a = |f: &str, l: usize, t: &str| (f.to_string(), l, t.to_string());
        let added = [a("crates/base/src/a.rs", 3, "if x == 1 {"), a("crates/piece/src/b.rs", 9, "let ok = true;"), a("crates/piece/tests/t.rs", 1, "assert!(a == b);"), a("crates/piece/src/c.rs", 40, "assert!(a == b);")];
        let in_tests = |f: &str, l: usize| f.ends_with("c.rs") && l > 30;
        let rank = |f: &str| if f.contains("piece") { 0 } else { 1 };
        let m = |p: &str, f: &str| p.split('*').filter(|x| !x.is_empty()).all(|x| f.contains(x));
        let r = rust();
        let got = r.choose(&added, &in_tests, &rank, &m).unwrap();
        assert_eq!((got.file.as_str(), got.line, got.from.as_str()), ("crates/piece/src/b.rs", 9, "true"));
        assert_eq!(r.choose(&added[2..3], &in_tests, &rank, &m), None);
        assert!(r.after_test_marker("fn a() {}\n#[cfg(test)]\nmod t {\n", 4));
        // Sabotage (seen red 2026-12-11): `contains`, and a doc comment hid every line after it.
        assert!(!r.after_test_marker("/// a line after `#[cfg(test)]` is a test\nfn a() {\n    x == y\n", 3));
        assert!(r.test_only_files("src/lib.rs", "// see `#[cfg(test)]` then\nmod proof;\n").is_empty());
        assert!(!r.after_test_marker("fn a() {}\n#[cfg(test)]\n", 1));
    }

    /// Sabotage (2026-12-10): ONE mutant per commit let 212 untested lines pass beside a tested crate. Every hunk
    /// gets its own, a swap-less hunk is said `bare`, comments and tests are no hunk at all.
    #[test]
    fn every_hunk_gets_its_mutant_and_a_swapless_one_is_bare() {
        let a = |f: &str, l: usize, t: &str| (f.to_string(), l, t.to_string());
        let added = [
            a("src/a.rs", 3, "    let k = 1;"),
            a("src/a.rs", 4, "    if x == 1 {"),
            a("src/a.rs", 5, "    ok = true;"),
            a("src/a.rs", 20, "    use std::fs;"),
            a("src/a.rs", 30, "    // a == b"),
            a("src/b.rs", 31, "    if y != 2 {"),
            a("src/t/tests.rs", 1, "assert!(a == b);"),
        ];
        let none = |_: &str, _: usize| false;
        let m = |p: &str, f: &str| p.split('*').filter(|x| !x.is_empty()).all(|x| f.contains(x));
        let p = rust().plan(&added, &none, &|_, _| false, &|f| if f.ends_with("b.rs") { 0 } else { 1 }, &m);
        let at: Vec<Vec<(&str, usize)>> = p.hunks.iter().map(|h| h.iter().map(|x| (x.file.as_str(), x.line)).collect()).collect();
        assert_eq!(at, vec![vec![("src/b.rs", 31)], vec![("src/a.rs", 4), ("src/a.rs", 5)]], "one entry per hunk, cheapest first, its candidates in order");
        assert_eq!(p.bare, ["src/a.rs:20"], "a hunk no swap can break is said, a comment hunk is not");
        assert_eq!(hunks(&added).len(), 5, "line 31 of ANOTHER file opens a hunk even right after line 30");
    }

    #[test]
    fn the_ledger_knows_a_mutant_by_its_text_and_only_on_its_base() {
        let m = Mutation { file: "a.rs".into(), line: 4, from: "==".into(), to: "!=".into(), text: "    if x == 1 {".into() };
        let moved = Mutation { line: 40, ..m.clone() };
        assert_eq!(identity(&m), identity(&moved), "a line moved by an edit above is the same mutant");
        let t = ledger_text("base1", &[identity(&m)]);
        assert_eq!(ledger_killed(Some(&t), "base1"), [identity(&m)]);
        assert!(ledger_killed(Some(&t), "base2").is_empty(), "kills of another base prove nothing here");
        assert!(ledger_killed(None, "base1").is_empty());
    }

    // The real shape (a module that declares a test-only child file near its top, then real code after it).
    const PARENT: &str = "mod asr;\nmod canary;\n#[cfg(test)]\nmod proof;\nmod vad;\n\npub fn real() -> bool {\n    a == b\n}\n";

    /// forge-os, 2026-12-20: a `#[cfg(test)] const` near the middle of the file hid every line after it from mutation.
    /// Red on a sabotage: the old rule (`any marker before the line`) hides `real`.
    #[test]
    fn a_test_marker_gates_only_the_item_it_precedes() {
        let r = rust();
        let t = "#[cfg(test)]\nconst D: u32 = 8;\n\n#[cfg(test)]\n#[allow(dead_code)]\nmod t {\n    fn f() { let s = \"{\"; let c = '}'; } // {\n}\n\npub fn real() -> bool {\n    a == b\n}\n";
        assert!(r.after_test_marker(t, 2), "the gated const");
        assert!(r.after_test_marker(t, 7), "inside the gated module");
        assert!(r.after_test_marker(t, 8), "its closing brace");
        assert!(!r.after_test_marker(t, 11), "real code after a gated const and module is mutated");
        assert!(!r.after_test_marker(t, 3), "the blank line between two gated items");
        assert!(r.after_test_marker("fn a() {}\n#[cfg(test)] mod t { fn x() {\n    y();\n} }\nfn b() {}\n", 3), "an item on the marker's line");
        assert!(!r.after_test_marker("fn a() {}\n#[cfg(test)] mod t { fn x() {\n    y();\n} }\nfn b() {}\n", 5));
        assert!(r.after_test_marker("#[cfg(test)]\nmod t {\n    x();\n", 3), "an item still open at the end runs to the end");
        let attr = "#[cfg(test)]\n#[doc = \"a; b {\"]\n// c; {\nmod t {\n    x();\n}\nfn real() {}\n";
        assert!(r.after_test_marker(attr, 5) && !r.after_test_marker(attr, 7), "a `;` or brace in an attribute's string or a comment ends nothing");
    }

    #[test]
    fn an_out_of_line_test_module_hides_neither_its_parent_nor_is_mutated() {
        let r = rust();
        assert!(!r.after_test_marker(PARENT, 8), "`#[cfg(test)] mod proof;` must not hide the real code after it");
        assert!(!r.after_test_marker("#[cfg(test)] mod proof;\nfn a() {\n    a == b\n}\n", 3), "same, on one line");
        assert_eq!(r.test_only_files("src/dictation.rs", PARENT), ["src/dictation/proof.rs", "src/dictation/proof/mod.rs"]);
        assert_eq!(r.test_only_files("src/x.rs", "#[cfg(test)] pub(crate) mod helper;\n"), ["src/x/helper.rs", "src/x/helper/mod.rs"]);
        assert!(r.test_only_files("src/x.rs", "#[cfg(test)]\nmod tests {\n").is_empty(), "an inline block names no file");
        assert!(module_parents("src/dictation/proof.rs").contains(&"src/dictation.rs".to_string()));
        assert!(module_parents("src/dictation/proof/mod.rs").contains(&"src/dictation.rs".to_string()));
        assert!(module_parents("src/x/helper.rs").contains(&"src/x.rs".to_string()));
    }

    #[test]
    fn apply_then_restore_gives_back_the_file_byte_for_byte() {
        let d = std::env::temp_dir().join(format!("assay-mutate-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(d.join("src")).unwrap();
        let text = "fn f(a: u8) -> bool {\r\n    a == 1\r\n}\r\n";
        fs::write(d.join("src/a.rs"), text).unwrap();
        let st = State::new(d.join("state")).unwrap();
        let m = Mutation { file: "src/a.rs".into(), line: 2, from: "==".into(), to: "!=".into(), text: "    a == 1".into() };
        apply(&d, &st, &m).unwrap();
        assert_eq!(fs::read_to_string(d.join("src/a.rs")).unwrap(), "fn f(a: u8) -> bool {\r\n    a != 1\r\n}\r\n");
        assert!(apply(&d, &st, &m).unwrap_err().contains("already running"));
        assert!(restore(&d, &st).unwrap().is_some());
        assert_eq!(fs::read_to_string(d.join("src/a.rs")).unwrap(), text);
        assert_eq!(restore(&d, &st).unwrap(), None, "nothing running: nothing moves");
        assert!(apply(&d, &st, &Mutation { line: 1, ..m.clone() }).unwrap_err().contains("no effect"));
        assert_eq!(fs::read_to_string(d.join("src/a.rs")).unwrap(), text, "refused: code put back");
        // The mutant lives in the bench's copy: restored THERE, whatever folder the caller names.
        let live = d.join("live");
        fs::create_dir_all(live.join("src")).unwrap();
        fs::write(live.join("src/a.rs"), "work in progress").unwrap();
        apply(&d, &st, &m).unwrap();
        assert!(restore(&live, &st).unwrap().is_some());
        assert_eq!(fs::read_to_string(d.join("src/a.rs")).unwrap(), text, "the copy got its original back");
        assert_eq!(fs::read_to_string(live.join("src/a.rs")).unwrap(), "work in progress", "the working folder is never written");
        let _ = fs::remove_dir_all(&d);
    }
}
