//! Gate `concurrency-model` (CONTRACT C37): a lock shared between processes is a protocol, and a protocol is proven
//! by a TLA+ model whose counter-examples were seen red (`assay model`), never by reading the code once.
//! A code file that takes one of the points of `concurrency.txt` must be named by a `\* covers:` line of a tracked
//! `.tla` of the same repository; a cover that names no file is dead and red (it would excuse tomorrow's file), and so
//! is an anchor whose file no longer names its test (2026-12-23: tests moved to their own file, committed green, seen
//! only by the background mutation).
//! Line based: comments, Rust test modules, test folders and prose files are not code; a lock taken through a name
//! the list does not hold is not seen (said, never guessed).

const LIST: &str = include_str!("../concurrency.txt");

/// The points of the one list (`point <text>` lines).
pub fn points() -> Vec<&'static str> {
    LIST.lines().filter_map(|l| l.strip_prefix("point ")).map(str::trim).filter(|p| !p.is_empty()).collect()
}

/// Files judged as code: a source extension, outside a test or fixture folder.
fn judged(path: &str) -> bool {
    const CODE: [&str; 14] = ["rs", "sh", "ps1", "psm1", "py", "js", "mjs", "cjs", "ts", "go", "c", "cpp", "cs", "java"];
    let ext = path.rsplit_once('.').map(|(_, e)| e).unwrap_or("");
    let test_dir = path.split('/').rev().skip(1).any(|d| matches!(d, "tests" | "test" | "fixtures" | "fixture" | "spec"));
    CODE.contains(&ext) && !test_dir
}

/// A line that is a comment in the languages judged (the point is talked about, not taken).
fn comment(line: &str) -> bool {
    let t = line.trim_start();
    ["//", "#", "*", "/*", "--", "<#"].iter().any(|c| t.starts_with(c)) && !t.starts_with("#!") && !t.starts_with("#[")
}

/// The numbered code lines of a file: a Rust test module (`#[cfg(test)]` followed by `mod NAME {`) ends the code.
fn code_lines<'a>(path: &str, text: &'a str) -> Vec<(usize, &'a str)> {
    let lines: Vec<&str> = text.lines().collect();
    let mut out = Vec::new();
    for (i, l) in lines.iter().enumerate() {
        if path.ends_with(".rs") && l.trim_start().starts_with("#[cfg(test)]") {
            let next = lines[i + 1..].iter().find(|n| !n.trim().is_empty()).map(|n| n.trim_start()).unwrap_or("");
            if next.starts_with("mod ") && next.trim_end().ends_with('{') {
                break;
            }
        }
        if !comment(l) {
            out.push((i + 1, *l));
        }
    }
    out
}

/// A point is TAKEN when one of its occurrences lies outside a `"…"` literal: a checker that looks for the word
/// (`w == "flock"`) takes no lock; a point starting with a letter starts a word (`parse_flock` is a name, not the
/// call). Limit said: a lock sent as text (`sh -c "flock 9 …"`) is not seen.
fn taken(line: &str, point: &str) -> bool {
    let word = |c: char| c.is_alphanumeric() || c == '_';
    line.match_indices(point).any(|(i, _)| {
        let starts_word = !point.starts_with(word) || !line[..i].ends_with(word);
        starts_word && (line[..i].matches('"').count() - line[..i].matches("\\\"").count()) % 2 == 0
    })
}

fn covered_by(cover: &str, file: &str) -> bool {
    if cover.ends_with('/') { file.starts_with(cover) } else { file == cover }
}

/// The files a parent declares test-only (`#[cfg(test)]` then `mod tests;`), by mutation's ONE rule: a test module
/// moved to its own file (the remedy of `file-size`) is judged as it was inline.
fn test_files(files: &[(String, String)]) -> std::collections::HashSet<String> {
    let rules = assay_mutate::Rules { test_marker: Some("#[cfg(test)]".into()), ..Default::default() };
    files.iter().filter(|(p, _)| p.ends_with(".rs")).flat_map(|(p, t)| rules.test_only_files(p, t)).collect()
}

/// (path, line) of each finding: the first point of each code file no model covers, then each dead cover and each
/// dead anchor (on its `.tla` line).
pub fn findings(files: &[(String, String)]) -> Vec<(String, usize)> {
    let pts = points();
    let covers: Vec<(&str, usize, String)> =
        files.iter().filter(|(p, _)| p.ends_with(".tla")).flat_map(|(p, t)| assay_model::covers_of(t).into_iter().map(move |(n, c)| (p.as_str(), n, c))).collect();
    let tests = test_files(files);
    let mut out = Vec::new();
    for (path, text) in files.iter().filter(|(p, _)| judged(p) && !tests.contains(p)) {
        if covers.iter().any(|(_, _, c)| covered_by(c, path)) {
            continue;
        }
        if let Some((n, _)) = code_lines(path, text).into_iter().find(|(_, l)| pts.iter().any(|p| taken(l, p))) {
            out.push((path.clone(), n));
        }
    }
    for (tla, n, c) in &covers {
        if !files.iter().any(|(p, _)| covered_by(c, p)) {
            out.push((tla.to_string(), *n));
        }
    }
    for (tla, text) in files.iter().filter(|(p, _)| p.ends_with(".tla")) {
        for (n, file, test) in assay_model::anchors_of(text) {
            if !files.iter().any(|(p, t)| *p == file && assay_model::names_word(t, &test)) {
                out.push((tla.clone(), n));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(v: &[(&str, &str)]) -> Vec<(String, String)> {
        v.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
    }

    #[test]
    fn an_anchor_whose_file_no_longer_names_its_test_is_red_at_commit() {
        let tla = "x\n\\* anchored-by: src/a.rs the_stop_holds\n";
        assert!(findings(&f(&[("spec/A.tla", tla), ("src/a.rs", "fn the_stop_holds() {}\n")])).is_empty());
        let red = [("spec/A.tla".to_string(), 2)];
        assert_eq!(findings(&f(&[("spec/A.tla", tla), ("src/a.rs", "mod tests;\n"), ("src/a/tests.rs", "fn the_stop_holds() {}\n")])), red, "moved away");
        assert_eq!(findings(&f(&[("spec/A.tla", tla), ("src/a.rs", "fn the_stop_holds_too() {}\n")])), red, "a longer name is another test");
        assert_eq!(findings(&f(&[("spec/A.tla", tla)])), red, "no such file");
    }

    #[test]
    fn a_lock_taken_in_code_no_model_covers_is_red_and_a_dead_cover_too() {
        let lock = "fn a() {}\nlet g = with_lock(&p)?;\n";
        // Uncovered: the line of the first point.
        assert_eq!(findings(&f(&[("src/a.rs", lock)])), [("src/a.rs".to_string(), 2)]);
        // Covered by a file or by a folder.
        assert!(findings(&f(&[("src/a.rs", lock), ("spec/A.tla", "\\* covers: src/a.rs\n")])).is_empty());
        assert!(findings(&f(&[("src/a.rs", lock), ("spec/A.tla", "\\* covers: src/\n")])).is_empty());
        // A cover naming no file is dead, on its own line.
        assert_eq!(findings(&f(&[("spec/A.tla", "x\n\\* covers: src/gone.rs\n")])), [("spec/A.tla".to_string(), 2)]);
        // Talked about, tested or prose: not a point.
        assert!(findings(&f(&[("src/a.rs", "// with_lock( is how\n/// flock\n")])).is_empty());
        assert!(findings(&f(&[("tests/a.rs", lock), ("crates/x/tests/b.rs", lock), ("README.md", lock), ("spec/x.sh", "flock 9\n")])).is_empty());
        assert!(findings(&f(&[("src/a.rs", "fn a() {}\n#[cfg(test)]\nmod tests {\n    fn t() { with_lock(x); }\n}\n")])).is_empty());
        // The same module in its own file, declared by its parent; the same file declared without the marker is code.
        assert!(findings(&f(&[("src/lib.rs", "#[cfg(test)]\nmod checks;\n"), ("src/checks.rs", lock)])).is_empty());
        assert_eq!(findings(&f(&[("src/lib.rs", "mod checks;\n"), ("src/checks.rs", lock)])), [("src/checks.rs".to_string(), 2)]);
        // A test-only item before the module does not end the code (the gardes-module-tests rule).
        assert_eq!(findings(&f(&[("src/a.rs", "#[cfg(test)]\nconst X: u8 = 1;\nfn b() { try_lock(p); }\n")])), [("src/a.rs".to_string(), 3)]);
        // A checker that looks for the word takes no lock; the same word outside the literal does.
        assert!(findings(&f(&[("src/a.rs", "if w == \"flock\" { say(\"a \\\"flock\\\" seen\"); }\nfn parse_flock() {}\n")])).is_empty());
        assert_eq!(findings(&f(&[("src/b.rs", "x.with_lock(p);\n")])), [("src/b.rs".to_string(), 1)]);
        assert_eq!(findings(&f(&[("tools/y.sh", "echo \"x\"; flock -x 9\n")])), [("tools/y.sh".to_string(), 1)]);
        // Shell, attributes and shebangs are code.
        assert_eq!(findings(&f(&[("tools/x.sh", "#!/bin/sh\nflock -n 9 || exit 3\n")])), [("tools/x.sh".to_string(), 2)]);
        assert_eq!(points().len(), LIST.lines().filter(|l| l.starts_with("point ")).count());
        assert!(points().contains(&"flock"));
    }
}
