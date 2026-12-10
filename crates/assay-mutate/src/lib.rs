//! AUTOMATIC MUTATION (contract C14): the bench breaks ONE line of the change itself, requires a test to
//! see it, then puts the code back. It fights the author's blind spot: a change no test can see is not
//! proven.
//! The operators, the comment and test markers are the PROJECT's (assay.conf), never written here: the
//! bench knows no language. Choose type-preserving swaps (`== !=`, `true false`) so the build still
//! passes and the red comes from a test.
//! WARNING: the original is kept BEFORE the mutation and put back on EVERY exit AND at the next bench's
//! entry: a bench killed halfway never leaves mutated code (`restore` is called unconditionally).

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
        t.match_indices(&format!(" {op} ")).map(|(i, _)| i + 1).find(|&i| !in_string(t, i))
    }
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
        self.plan(added, in_tests, rank, matches).hunks.into_iter().next().and_then(|h| h.into_iter().next())
    }

    /// The mutants of a change: every hunk of ADDED lines outside test files and test modules
    /// (`in_tests(file, line)`), lowest `rank` first (0 = cheapest to rebuild), then in diff order, so the
    /// mutants of one file follow each other and its build stays warm. A hunk of only blank, skipped (comment)
    /// or test lines is no code: neither a mutant nor `bare`.
    pub fn plan(&self, added: &[(String, usize, String)], in_tests: &dyn Fn(&str, usize) -> bool, rank: &dyn Fn(&str) -> u8, matches: &dyn Fn(&str, &str) -> bool) -> Plan {
        let mut ranked: Vec<(u8, Vec<Mutation>)> = vec![];
        let mut bare = vec![];
        for h in hunks(added) {
            let file = &h[0].0;
            if self.test_files.iter().any(|p| matches(p, file)) {
                continue;
            }
            // Cheap tests first: blank and skipped lines; `in_tests` reads the file (git) last.
            let code: Vec<&(String, usize, String)> = h.iter().filter(|(_, _, t)| !self.no_code(t)).filter(|(f, l, _)| !in_tests(f, *l)).collect();
            let Some(first) = code.first() else { continue };
            let c: Vec<Mutation> = code.iter().filter_map(|(f, l, t)| self.swap(t).map(|(from, to)| Mutation { file: f.clone(), line: *l, from, to, text: t.clone() })).collect();
            if c.is_empty() {
                bare.push(format!("{}:{}", first.0, first.1));
            } else {
                ranked.push((rank(file), c));
            }
        }
        ranked.sort_by_key(|(r, _)| *r);
        Plan { hunks: ranked.into_iter().map(|(_, c)| c).collect(), bare }
    }

    /// A line that is no code to mutate: blank, or skipped by the project's rules (a comment, an attribute).
    fn no_code(&self, t: &str) -> bool {
        let s = t.trim_start();
        s.is_empty() || self.skip_lines.iter().any(|p| s.starts_with(p.as_str())) || self.skip_containing.iter().any(|p| t.contains(p.as_str()))
    }

    /// True when line `line` comes AFTER a line holding the test marker that opens a test BLOCK. A marker
    /// followed by an out-of-line declaration (`mod proof;`) puts nothing after it in the tests: that marker
    /// makes another FILE test-only (`test_only_files`). WARNING: never `any line before holds the marker`
    /// again: a `#[cfg(test)] mod proof;` at the top of a file then hid the whole file from mutation.
    pub fn after_test_marker(&self, text: &str, line: usize) -> bool {
        let Some(m) = self.test_marker.as_deref() else { return false };
        let lines: Vec<&str> = text.lines().take(line.saturating_sub(1)).collect();
        lines.iter().enumerate().any(|(i, l)| {
            l.contains(m) && match lines[i + 1..].iter().find(|n| !n.trim().is_empty()) {
                Some(n) => out_of_line_module(n).is_none(),
                None => !l.trim_end().ends_with(';'),
            } && out_of_line_module(l.split(m).nth(1).unwrap_or("")).is_none()
        })
    }

    /// Files a parent module declares test-only: the declaration right after the test marker that names an
    /// out-of-line module (`#[cfg(test)]` then `mod proof;`). `parent` = the declaring file's path. Paid on
    /// 08/12/2026: such a file (compiled into the tests only) was mutated, no programme could see it.
    pub fn test_only_files(&self, parent: &str, text: &str) -> Vec<String> {
        let Some(m) = self.test_marker.as_deref() else { return vec![] };
        let lines: Vec<&str> = text.lines().collect();
        let mut names = vec![];
        for (i, l) in lines.iter().enumerate() {
            let Some(after) = l.split(m).nth(1) else { continue };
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

/// Applies the mutation under `root`, original kept in the state. Refused: a mutation already running,
/// a mutation with no effect (code put back at once).
pub fn apply(root: &Path, state: &State, m: &Mutation) -> Result<String, String> {
    if let Some(e) = state.read(RUNNING) {
        return Err(format!("REFUSED: a mutation is already running ({e})"));
    }
    let path = root.join(&m.file);
    let original = fs::read_to_string(&path).map_err(|e| format!("REFUSED: {} unreadable ({e})", m.file))?;
    fs::write(state.path(ORIGINAL), &original).map_err(|e| e.to_string())?;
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

/// Puts the original code back if a mutation is running; nothing running = `Ok(None)`.
pub fn restore(root: &Path, state: &State) -> Result<Option<String>, String> {
    let Some(e) = state.read(RUNNING) else { return Ok(None) };
    let file = e.split_whitespace().next().unwrap_or("").to_string();
    let original = fs::read(state.path(ORIGINAL)).map_err(|x| format!("ALERT: mutation original missing ({x}); {e}"))?;
    fs::write(root.join(&file), original).map_err(|x| x.to_string())?;
    state.remove(ORIGINAL).map_err(|x| x.to_string())?;
    state.remove(RUNNING).map_err(|x| x.to_string())?;
    Ok(Some(format!("mutation restored: {file}")))
}

/// The state record of the last automatic mutation's verdict (C14): what a commit gate reads.
pub const PROOF: assay_state::Name = assay_state::name::MUTATION_PROOF;

/// The proof's text: the tree the mutants were made on, then one `red <mutation>` per hunk a test saw (`none`
/// when no hunk could be broken), then one `bare <file:line>` per hunk no swap could break. A run with a blind
/// hunk writes NOTHING: the previous proof stays for its own tree. WARNING: the verdict stays on line 2 (`red …`
/// or `none`): a commit gate reads those two lines only (`proof_tree`, and its copy in that gate).
pub fn proof_text(tree: &str, red: &[String], bare: &[String]) -> String {
    let mut t = format!("{tree}\n");
    if red.is_empty() {
        t.push_str("none\n");
    }
    for m in red {
        t.push_str(&format!("red {m}\n"));
    }
    for b in bare {
        t.push_str(&format!("bare {b}\n"));
    }
    t
}

/// The tree a proof certifies, if the text is a proof (two lines, the second `red …` or `none`).
pub fn proof_tree(text: &str) -> Option<&str> {
    let mut l = text.lines();
    let (tree, verdict) = (l.next()?.trim(), l.next()?.trim());
    (!tree.is_empty() && (verdict == "none" || verdict.starts_with("red "))).then_some(tree)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_proof_names_its_tree_and_only_a_verdict_makes_one() {
        assert_eq!(proof_tree(&proof_text("abc", &["a.rs:3 == => !=".into()], &[])), Some("abc"));
        assert_eq!(proof_tree(&proof_text("abc", &[], &["a.rs:9".into()])), Some("abc"));
        assert_eq!(proof_text("abc", &["a.rs:3 x".into(), "b.rs:1 y".into()], &["c.rs:2".into()]), "abc\nred a.rs:3 x\nred b.rs:1 y\nbare c.rs:2\n");
        assert_eq!(proof_tree("abc\nblind x\n"), None);
        assert_eq!(proof_tree("abc\n"), None);
        assert_eq!(proof_tree("\nred x\n"), None);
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
        let p = rust().plan(&added, &none, &|f| if f.ends_with("b.rs") { 0 } else { 1 }, &m);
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

    #[test]
    fn an_out_of_line_test_module_hides_neither_its_parent_nor_is_mutated() {
        let r = rust();
        assert!(!r.after_test_marker(PARENT, 8), "`#[cfg(test)] mod proof;` must not hide the real code after it");
        assert!(!r.after_test_marker("#[cfg(test)] mod proof;\nfn a() {\n    a == b\n}\n", 3), "same, on one line");
        assert_eq!(r.test_only_files("src/dictation/mod.rs", PARENT), ["src/dictation/proof.rs", "src/dictation/proof/mod.rs"]);
        assert_eq!(r.test_only_files("src/x.rs", "#[cfg(test)] pub(crate) mod helper;\n"), ["src/x/helper.rs", "src/x/helper/mod.rs"]);
        assert!(r.test_only_files("src/x.rs", "#[cfg(test)]\nmod tests {\n").is_empty(), "an inline block names no file");
        assert!(module_parents("src/dictation/proof.rs").contains(&"src/dictation/mod.rs".to_string()));
        assert!(module_parents("src/dictation/proof/mod.rs").contains(&"src/dictation/mod.rs".to_string()));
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
        assert!(apply(&d, &st, &Mutation { line: 1, ..m }).unwrap_err().contains("no effect"));
        assert_eq!(fs::read_to_string(d.join("src/a.rs")).unwrap(), text, "refused: code put back");
        let _ = fs::remove_dir_all(&d);
    }
}
