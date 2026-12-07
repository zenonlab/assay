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
}

fn is_word(op: &str) -> bool {
    op.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Byte position of the first `op` in `t`: whole word for a word, surrounded by spaces for a symbol.
/// LITERAL search (paid 2026-12-01: as a regex, `||` matched everything).
fn find(t: &str, op: &str) -> Option<usize> {
    if is_word(op) {
        let ident = |c: char| c.is_ascii_alphanumeric() || c == '_';
        t.match_indices(op).map(|(i, _)| i).find(|&i| !t[..i].chars().next_back().is_some_and(ident) && !t[i + op.len()..].chars().next().is_some_and(ident))
    } else {
        t.find(&format!(" {op} ")).map(|i| i + 1)
    }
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

    /// Picks the mutation: the first ADDED line that can be broken, outside test files and test
    /// modules (`in_tests(file, line)`), lowest `rank` first (0 = cheapest to rebuild). None = nothing.
    pub fn choose(&self, added: &[(String, usize, String)], in_tests: &dyn Fn(&str, usize) -> bool, rank: &dyn Fn(&str) -> u8, matches: &dyn Fn(&str, &str) -> bool) -> Option<Mutation> {
        let mut c: Vec<(u8, Mutation)> = added
            .iter()
            // Cheap tests first: the swap and the file pattern; `in_tests` reads the file (git) last.
            .filter_map(|(f, l, t)| {
                let (from, to) = self.swap(t)?;
                if self.test_files.iter().any(|p| matches(p, f)) || in_tests(f, *l) {
                    return None;
                }
                Some((rank(f), Mutation { file: f.clone(), line: *l, from, to }))
            })
            .collect();
        c.sort_by_key(|(r, _)| *r);
        c.into_iter().next().map(|(_, m)| m)
    }

    /// True when line `line` comes AFTER a line holding the test marker.
    pub fn after_test_marker(&self, text: &str, line: usize) -> bool {
        self.test_marker.as_ref().is_some_and(|m| text.lines().take(line.saturating_sub(1)).any(|l| l.contains(m.as_str())))
    }
}

const RUNNING: &str = "mutation-running";
const ORIGINAL: &str = "mutation-original";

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
pub const PROOF: &str = "mutation-proof";

/// The proof's text: the tree the mutation was made on, then `red <mutation>` (a test saw it) or `none`
/// (no added line could be broken). A blind mutation writes NOTHING: the previous proof stays for its own tree.
pub fn proof_text(tree: &str, red: Option<&str>) -> String {
    match red {
        Some(m) => format!("{tree}\nred {m}\n"),
        None => format!("{tree}\nnone\n"),
    }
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
        assert_eq!(proof_tree(&proof_text("abc", Some("a.rs:3 == => !="))), Some("abc"));
        assert_eq!(proof_tree(&proof_text("abc", None)), Some("abc"));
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

    #[test]
    fn apply_then_restore_gives_back_the_file_byte_for_byte() {
        let d = std::env::temp_dir().join(format!("assay-mutate-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(d.join("src")).unwrap();
        let text = "fn f(a: u8) -> bool {\r\n    a == 1\r\n}\r\n";
        fs::write(d.join("src/a.rs"), text).unwrap();
        let st = State::new(d.join("state")).unwrap();
        let m = Mutation { file: "src/a.rs".into(), line: 2, from: "==".into(), to: "!=".into() };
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
