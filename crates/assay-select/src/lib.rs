//! SELECTION (contract C3): from changed paths to the tests that can go red. Pure functions: the caller
//! gives the paths (relative to the root, `/`-separated) and what it read from the project.
//! WARNING: when in doubt, EVERYTHING. A path no rule can attach reruns everything; only paths declared
//! WITHOUT EFFECT (`*.md`) run nothing. Header words (`# covers:`, `all`) come from assay.conf.

use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Choice {
    All,
    These(Vec<String>),
}

/// Path pattern: `*` = any run of characters INCLUDING `/` (like a shell `case`), `?` = one character.
/// A pattern without wildcards also covers everything BELOW it (`shell` covers `shell/src/x.rs`).
/// Linear-time matching (two pointers, one backtrack point): no exponential blow-up on many `*`.
pub fn matches(pattern: &str, path: &str) -> bool {
    let p: Vec<char> = pattern.trim_end_matches('/').chars().collect();
    let s: Vec<char> = path.chars().collect();
    let (mut i, mut j, mut star, mut mark) = (0usize, 0usize, None, 0usize);
    let glob = loop {
        if j < s.len() {
            if i < p.len() && (p[i] == '?' || p[i] == s[j]) {
                i += 1;
                j += 1;
            } else if i < p.len() && p[i] == '*' {
                star = Some(i);
                mark = j;
                i += 1;
            } else if let Some(st) = star {
                i = st + 1;
                mark += 1;
                j = mark;
            } else {
                break false;
            }
        } else {
            break p[i..].iter().all(|&c| c == '*');
        }
    };
    let dir = pattern.trim_end_matches('/');
    glob || (path.starts_with(dir) && path[dir.len()..].starts_with('/'))
}

fn any_of(patterns: &[String], path: &str) -> bool {
    patterns.iter().any(|m| matches(m, path))
}

/// A test with what it covers (its header) and its file.
#[derive(Clone, Debug)]
pub struct Covered {
    pub name: String,
    pub file: String,
    pub covers: Vec<String>,
}

/// Selection by covered paths. `all_if`: paths that rerun everything (the runner, the shared helper);
/// `no_effect`: paths that run nothing; `all_word`: the header word meaning "the whole repository".
/// A changed test file selects itself. A test covering `all_word` is selected as soon as a path with an
/// effect changed.
pub fn by_coverage(changed: &[String], tests: &[Covered], all_if: &[String], no_effect: &[String], all_word: &str) -> Choice {
    let mut chosen = BTreeSet::new();
    let mut effect = false;
    for f in changed.iter().filter(|f| !any_of(no_effect, f)) {
        effect = true;
        if any_of(all_if, f) {
            return Choice::All;
        }
        if let Some(t) = tests.iter().find(|t| &t.file == f) {
            chosen.insert(t.name.clone());
            continue;
        }
        for t in tests.iter().filter(|t| t.covers.iter().any(|c| c != all_word && matches(c, f))) {
            chosen.insert(t.name.clone());
        }
    }
    if effect {
        chosen.extend(tests.iter().filter(|t| t.covers.iter().any(|c| c == all_word)).map(|t| t.name.clone()));
    }
    Choice::These(chosen.into_iter().collect())
}

/// Words following `tag` on every header line that starts with it (`# covers: a b`).
pub fn header_words(text: &str, tag: &str) -> Vec<String> {
    text.lines().filter_map(|l| l.strip_prefix(tag)).flat_map(|l| l.split_whitespace().map(str::to_string)).collect()
}

/// `<tag> <seconds>` from a test header, in milliseconds.
pub fn header_seconds(text: &str, tag: &str) -> Option<u64> {
    text.lines().find_map(|l| l.strip_prefix(tag)).and_then(|v| v.split_whitespace().next()?.parse::<u64>().ok()).map(|s| s * 1000)
}

/// A workspace crate: its name, its directory, the crates it depends on (by path).
#[derive(Clone, Debug)]
pub struct Crate {
    pub name: String,
    pub dir: String,
    pub depends_on: Vec<String>,
}

/// Reads a Cargo manifest's package name and LOCAL dependencies (`path = "../x"`), made relative to the
/// repository root (`dir` of this crate + path).
pub fn read_manifest(dir: &str, text: &str) -> Crate {
    let (mut name, mut depends_on, mut section) = (String::new(), Vec::new(), String::new());
    for l in text.lines().map(str::trim) {
        if l.starts_with('[') {
            section = l.to_string();
            continue;
        }
        if section == "[package]" && l.starts_with("name") {
            name = l.split('"').nth(1).unwrap_or("").to_string();
        }
        if let Some(i) = l.find("path") {
            if let Some(p) = l[i..].split('"').nth(1) {
                depends_on.push(normalize(&format!("{dir}/{p}")));
            }
        }
    }
    Crate { name, dir: dir.to_string(), depends_on }
}

fn normalize(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for p in path.split('/') {
        match p {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            _ => parts.push(p),
        }
    }
    parts.join("/")
}

/// Selection by a project's own command: the names it printed, or everything when one of them is `all_word`.
pub fn by_command(output: &str, all_word: &str) -> Choice {
    let names: Vec<String> = output.split_whitespace().map(str::to_string).collect();
    if names.iter().any(|n| n == all_word) { Choice::All } else { Choice::These(names) }
}

/// Selection by the Cargo graph: the crate of each changed path PLUS every crate depending on it, even
/// remotely. A path outside every crate (root manifest, Cargo.lock, a tool) reruns everything.
pub fn by_crates(changed: &[String], crates: &[Crate], no_effect: &[String]) -> Choice {
    let mut touched = BTreeSet::new();
    for f in changed.iter().filter(|f| !any_of(no_effect, f)) {
        match crates.iter().filter(|c| f.starts_with(&format!("{}/", c.dir))).max_by_key(|c| c.dir.len()) {
            Some(c) => {
                touched.insert(c.dir.clone());
            }
            None => return Choice::All,
        }
    }
    let mut reverse: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for c in crates {
        for d in &c.depends_on {
            reverse.entry(d.as_str()).or_default().push(c.dir.as_str());
        }
    }
    let mut stack: Vec<String> = touched.iter().cloned().collect();
    while let Some(d) = stack.pop() {
        for u in reverse.get(d.as_str()).into_iter().flatten() {
            if touched.insert(u.to_string()) {
                stack.push(u.to_string());
            }
        }
    }
    Choice::These(crates.iter().filter(|c| touched.contains(&c.dir)).map(|c| c.name.clone()).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Sabotage (seen blind by assay's own mutation, 2026-12-11): `==` swapped to `!=` on the word test.
    #[test]
    fn a_command_selects_its_names_or_everything_on_the_all_word() {
        assert_eq!(by_command("a b\n", "ALL"), Choice::These(vec!["a".into(), "b".into()]));
        assert_eq!(by_command("a ALL", "ALL"), Choice::All);
        assert_eq!(by_command("", "ALL"), Choice::These(vec![]));
    }

    fn v(t: &[&str]) -> Vec<String> {
        t.iter().map(|s| s.to_string()).collect()
    }

    fn t(name: &str, covers: &[&str]) -> Covered {
        Covered { name: name.into(), file: format!("tests/static/{name}.sh"), covers: v(covers) }
    }

    #[test]
    fn patterns_like_the_shell() {
        assert!(matches("*.css", "shell/theme/a.css"));
        assert!(matches("shell", "shell/src/x.rs"));
        assert!(matches("shell/", "shell/src/x.rs"));
        assert!(!matches("shell", "shells/x.rs"));
        assert!(matches("wm.lua", "wm.lua"));
        assert!(matches("tests/vm/??-*.sh", "tests/vm/17-dictation.sh"));
        assert!(!matches("*.css", "a.rs"));
        assert!(matches("a*b*c", "aXbYc") && !matches("a*b*c", "aXbY"));
        assert!(!matches("*a*a*a*a*a*a*a*a*b", &"a".repeat(200)), "linear: no blow-up");
    }

    #[test]
    fn coverage_selects_the_covering_tests_and_the_changed_test() {
        let tests = [t("09-packages", &["packages.txt"]), t("16-game", &["wm.lua", "shell/src"]), t("00-form", &["all"])];
        let neutral = v(&["*.md"]);
        assert_eq!(by_coverage(&v(&["wm.lua"]), &tests, &[], &neutral, "all"), Choice::These(v(&["00-form", "16-game"])));
        assert_eq!(by_coverage(&v(&["tests/static/09-packages.sh"]), &tests, &[], &neutral, "all"), Choice::These(v(&["00-form", "09-packages"])));
        assert_eq!(by_coverage(&v(&["README.md"]), &tests, &[], &neutral, "all"), Choice::These(vec![]), "a doc runs nothing, not even `all`");
        assert_eq!(by_coverage(&v(&["tests/run.sh"]), &tests, &v(&["tests/run.sh"]), &neutral, "all"), Choice::All);
    }

    #[test]
    fn header_read_with_the_project_tags() {
        let h = "#!/bin/sh\n# covers: a.lua shell/src\n# covers: *.css\n# ceiling: 20\n";
        assert_eq!(header_words(h, "# covers:"), v(&["a.lua", "shell/src", "*.css"]));
        assert_eq!(header_seconds(h, "# ceiling:"), Some(20_000));
        assert_eq!(header_seconds("nothing", "# ceiling:"), None);
    }

    #[test]
    fn touched_crates_and_their_dependents() {
        let m = |d: &str, name: &str, deps: &str| read_manifest(d, &format!("[package]\nname = \"{name}\"\n[dependencies]\n{deps}"));
        let crates = [
            m("crates/common", "common", ""),
            m("crates/queue", "queue", "common = { path = \"../common\" }"),
            m("crates/cli", "cli", "queue = { path = \"../queue\" }\n"),
            m("crates/alone", "alone", ""),
        ];
        assert_eq!(crates[1].depends_on, v(&["crates/common"]));
        let neutral = v(&["*.md"]);
        assert_eq!(by_crates(&v(&["crates/common/src/lib.rs"]), &crates, &neutral), Choice::These(v(&["common", "queue", "cli"])));
        assert_eq!(by_crates(&v(&["crates/alone/src/lib.rs"]), &crates, &neutral), Choice::These(v(&["alone"])));
        assert_eq!(by_crates(&v(&["Cargo.lock"]), &crates, &neutral), Choice::All, "outside every crate: all");
        assert_eq!(by_crates(&v(&["crates/cli/NOTES.md"]), &crates, &neutral), Choice::These(vec![]));
    }
}
