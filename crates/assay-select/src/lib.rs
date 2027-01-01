//! SELECTION (contract C3): from changed paths to the tests that can go red. Pure functions: the caller
//! gives the paths (relative to the root, `/`-separated) and what it read from the project.
//! WARNING: when in doubt, EVERYTHING. A path no rule can attach reruns everything; only paths declared
//! WITHOUT EFFECT (`*.md`) run nothing. Header words (`# covers:`, `all`) come from assay.conf.

use std::collections::{BTreeMap, BTreeSet};

pub mod rules;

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
            if let Some(next) = (i < p.len() && p[i] != '*').then(|| one(&p, i, s[j])).flatten() {
                i = next;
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

/// One pattern character against `c`: `?`, a class `[0-9]` / `[!a-z]` / `[^x]` (a `[` without its `]` is a plain
/// character), or itself. The pattern index after it, or `None`.
fn one(p: &[char], i: usize, c: char) -> Option<usize> {
    match p[i] {
        '?' => Some(i + 1),
        '[' => match p[i + 1..].iter().skip(1).position(|&x| x == ']').map(|k| i + 2 + k) {
            Some(end) => {
                let (neg, set) = match p[i + 1] {
                    '!' | '^' => (true, &p[i + 2..end]),
                    _ => (false, &p[i + 1..end]),
                };
                let mut hit = false;
                let mut k = 0;
                while k < set.len() {
                    if k + 2 < set.len() && set[k + 1] == '-' {
                        hit |= set[k] <= c && c <= set[k + 2];
                        k += 3;
                    } else {
                        hit |= set[k] == c;
                        k += 1;
                    }
                }
                (hit != neg).then_some(end + 1)
            }
            None => (c == '[').then_some(i + 1),
        },
        x => (x == c).then_some(i + 1),
    }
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
/// A changed test file selects itself and the tests that cover it by path, never everything, even when `all_if`
/// matches it. A test covering `all_word` is selected as soon as a path with an
/// effect changed.
pub fn by_coverage(changed: &[String], tests: &[Covered], all_if: &[String], no_effect: &[String], all_word: &str) -> Choice {
    let mut chosen = BTreeSet::new();
    let mut effect = false;
    for f in changed.iter().filter(|f| !any_of(no_effect, f)) {
        effect = true;
        // A changed test file selects ITSELF, even inside an `all_if` folder (the shared helper's folder), never every
        // test. The tests that JUDGE the other tests (their form, their numbers) name that folder in their header: they
        // are selected below like for any path. Without them, two tests carrying one number entered a project unseen.
        match tests.iter().find(|t| &t.file == f) {
            Some(t) => {
                chosen.insert(t.name.clone());
            }
            None if any_of(all_if, f) => return Choice::All,
            None => {}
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

/// The changed paths a selector reads: one per line, `\r` and surrounding blanks dropped, empty lines skipped.
pub fn paths_of(input: &str) -> Vec<String> {
    input.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_string).collect()
}

/// A choice on one line: the all-word, or the names joined by one space (empty = nothing to play).
pub fn choice_line(c: &Choice, all_word: &str) -> String {
    match c {
        Choice::All => all_word.to_string(),
        Choice::These(t) => t.join(" "),
    }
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

/// C14: the first `path = "..."` of a Cargo manifest (its folder `dir`, from the repository root) that LEAVES the
/// repository. The mutants' copy, inside the repository by default, would look for it in the wrong place.
fn path_outside(dir: &str, text: &str) -> Option<String> {
    let lines = text.lines().map(str::trim).filter(|l| !l.starts_with('#'));
    let paths = lines.filter_map(|l| l[l.find("path")?..].split('"').nth(1));
    paths.map(str::to_string).find(|p| {
        let mut depth = 0i32;
        dir.split('/').chain(p.split('/')).any(|part| {
            depth += match part {
                "" | "." => 0,
                ".." => -1,
                _ => 1,
            };
            depth < 0
        })
    })
}

/// C14: why the mutants cannot build in the DEFAULT copy (2026-12-19: every hunk « did not build », a pass lost), or
/// none. `manifests` = (folder, text) of the tree; `setting` = `mutate-copy`: set, the project has chosen its place.
pub fn copy_refusal(setting: Option<&str>, manifests: &[(String, String)], project: &str) -> Option<String> {
    if setting.is_some() {
        return None;
    }
    let (dir, path) = manifests.iter().find_map(|(d, t)| Some((d, path_outside(d, t)?)))?;
    let file = if dir.is_empty() { "Cargo.toml".to_string() } else { format!("{dir}/Cargo.toml") };
    Some(format!("REFUSED: {file} depends on {path}, outside the repository: no mutant builds in the default copy; write `mutate-copy ../{project}-mutants` in assay.conf"))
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

/// Is `file` the package's, `dir` its folder? The package at the root of the repository (`dir` empty) holds its Cargo
/// target folders and its build script, never the rest of the root: a tool or the workspace's manifest reruns
/// everything. Paid 2027-01-01: one changed line of a root `src/main.rs` selected all, the whole mutation was refused.
fn holds(dir: &str, file: &str) -> bool {
    if dir.is_empty() {
        return file == "build.rs" || ["src/", "tests/", "examples/", "benches/"].iter().any(|d| file.starts_with(d));
    }
    file.strip_prefix(dir).is_some_and(|rest| rest.starts_with('/'))
}

/// Selection by the Cargo graph: the crate of each changed path PLUS every crate depending on it, even
/// remotely. A path outside every crate (root manifest, Cargo.lock, a tool) reruns everything.
pub fn by_crates(changed: &[String], crates: &[Crate], no_effect: &[String]) -> Choice {
    let mut touched = BTreeSet::new();
    for f in changed.iter().filter(|f| !any_of(no_effect, f)) {
        match crates.iter().filter(|c| holds(&c.dir, f)).max_by_key(|c| c.dir.len()) {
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

/// C1 `marks test` (2026-12-16): EACH test of a queue step has its own last green (state `test-marks`, lines
/// `<step> <test> <tree>`), like a build system's per-target test cache: one red no longer freezes the base of every
/// other test. A test replays when something it can see changed since ITS last green, or when it never was green.
/// This groups the tests by the base to diff from: its own mark, else the step's mark (a project switching level
/// starts from the old common base), else `None` = no green known = replayed. Groups = distinct trees (at most one
/// per test), so one selector call per group, never per test.
pub fn groups_by_base(tests: &[String], marks: &BTreeMap<String, String>, step_mark: Option<&str>) -> BTreeMap<Option<String>, Vec<String>> {
    let mut g: BTreeMap<Option<String>, Vec<String>> = BTreeMap::new();
    for t in tests {
        let base = marks.get(t).cloned().or_else(|| step_mark.map(str::to_string));
        g.entry(base).or_default().push(t.clone());
    }
    g
}

/// The choice of a group known without running the selector: no base (never green) = `All`; a base equal to the
/// current tree (green on this very tree) = nothing; any other base = `None`, the selector decides.
pub fn settled_choice(base: Option<&str>, tree: &str) -> Option<Choice> {
    match base {
        None => Some(Choice::All),
        Some(t) if t == tree => Some(Choice::These(vec![])),
        Some(_) => None,
    }
}

/// The tests a group replays: those of the group its selection names (`All` = the whole group), in group order.
/// ⚠️ The names go through a set: a `Vec::contains` here was O(members × chosen), 10^8 steps at 10,000 tests.
pub fn chosen_in_group(members: &[String], choice: &Choice) -> Vec<String> {
    match choice {
        Choice::All => members.to_vec(),
        Choice::These(n) => {
            let n: BTreeSet<&String> = n.iter().collect();
            members.iter().filter(|m| n.contains(m)).cloned().collect()
        }
    }
}

/// C1 `--again <step>:<test>` (2026-12-19): a test the caller names replays on THIS pass even when nothing it can see
/// changed (one test's cached green bypassed, like Bazel's `--nocache_test_results`): a proof whose CONDITIONS
/// changed (a foreign build beside it), never its code. It joins the selection in the step's test order; nothing
/// else replays for it. No name = the selection untouched. ⚠️ Through a set: never `Vec::contains` per test.
pub fn with_again(tests: &[String], chosen: &[String], again: &[String]) -> Vec<String> {
    if again.is_empty() {
        return chosen.to_vec();
    }
    let have: BTreeSet<&String> = chosen.iter().collect();
    let forced: BTreeSet<&String> = again.iter().collect();
    let mut out = chosen.to_vec();
    out.extend(tests.iter().filter(|t| forced.contains(t) && !have.contains(t)).cloned());
    out
}

/// At most this many selector calls per step and pass (C1 `marks test`), whatever the number of tests.
pub const MAX_BASES: usize = 16;

/// The groups of a step cut to a BOUNDED cost (C1, 2026-12-16): groups settled without the selector (never green,
/// green on this tree) cost nothing; of the others, the `max` largest go to the selector (one call each); every
/// smaller group past them is replayed whole. Over-replaying is always correct (never a test skipped), and the
/// selector cost stays O(max), never O(tests). In practice a pass advances every untouched test to the tree, so
/// distinct bases stay few; this bound holds for the worst case (10,000 tests, 10,000 bases).
/// Returns (tests chosen without the selector, groups left to the selector).
pub fn bounded_groups(groups: BTreeMap<Option<String>, Vec<String>>, tree: &str, max: usize) -> (Vec<String>, Vec<(String, Vec<String>)>) {
    let mut chosen = Vec::new();
    let mut open: Vec<(String, Vec<String>)> = Vec::new();
    for (base, members) in groups {
        match (settled_choice(base.as_deref(), tree), base) {
            (Some(c), _) => chosen.extend(chosen_in_group(&members, &c)),
            (None, Some(b)) => open.push((b, members)),
            (None, None) => chosen.extend(members),
        }
    }
    open.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then_with(|| a.0.cmp(&b.0)));
    for (_, members) in open.split_off(max.min(open.len())) {
        chosen.extend(members);
    }
    (chosen, open)
}

/// The marks of `step` read from the `test-marks` text (other steps' lines ignored, malformed lines skipped).
pub fn marks_of(text: &str, step: &str) -> BTreeMap<String, String> {
    text.lines()
        .filter_map(|l| {
            let mut w = l.split_whitespace();
            match (w.next(), w.next(), w.next(), w.next()) {
                (Some(s), Some(t), Some(tree), None) if s == step => Some((t.to_string(), tree.to_string())),
                _ => None,
            }
        })
        .collect()
}

/// The `test-marks` text after a run of `step` at `tree`: every test in `now_green` (played green, or proven
/// untouched since its own green by the selection) gets `tree`; a test in `now_red` LOSES its mark (never a failure
/// cached: it replays until green, whatever changed); the others keep theirs; a test the step no longer has is
/// dropped (one line per existing test: the file is bounded by the number of tests, forever). `now_red` wins over
/// `now_green`. Other steps' lines are kept as they are. Lines sorted: the same state is always the same text.
pub fn marks_after(text: &str, step: &str, tests: &[String], now_green: &[String], now_red: &[String], tree: &str) -> String {
    let mut out: Vec<String> = text
        .lines()
        .filter(|l| l.split_whitespace().next().is_some_and(|s| s != step))
        .map(str::to_string)
        .collect();
    let old = marks_of(text, step);
    // ⚠️ Sets, never `Vec::contains` in this loop: O(tests × played) was 10^8 steps at 10,000 tests.
    let now_red: BTreeSet<&String> = now_red.iter().collect();
    let now_green: BTreeSet<&String> = now_green.iter().collect();
    for t in tests {
        let m = if now_red.contains(t) {
            None
        } else if now_green.contains(t) {
            Some(tree.to_string())
        } else {
            old.get(t).cloned()
        };
        if let Some(m) = m {
            out.push(format!("{step} {t} {m}"));
        }
    }
    out.sort();
    out.iter().map(|l| format!("{l}\n")).collect()
}

/// C30 THE RESULT STORE: one line per test, `<step> <test> <tree> <green|red|unknown> <ms>`, the LAST verdict
/// each test got and the tree it got it on. Like Bazel's action cache or Chromium's ResultDB, a result is KEYED by
/// the code it judged: a reader asks « this test on this tree », never greps a log (2026-12-20: a launch judged a
/// route RED on a journal line of days ago, on another tree, while the route never ran). Bounded: one line per test.
pub fn results_after(text: &str, step: &str, played: &[(String, &'static str, u64)], tree: &str) -> String {
    // A bench without a tree records nothing: a result is never keyed on nothing (and nothing played changes nothing).
    if tree.is_empty() || played.is_empty() {
        return text.to_string();
    }
    let now: BTreeSet<&str> = played.iter().map(|(t, _, _)| t.as_str()).collect();
    let mut out: Vec<String> = text
        .lines()
        .filter(|l| {
            let mut w = l.split_whitespace();
            !(w.next() == Some(step) && w.next().is_some_and(|t| now.contains(t)))
        })
        .map(str::to_string)
        .collect();
    for (t, v, ms) in played {
        out.push(format!("{step} {t} {tree} {v} {ms}"));
    }
    out.sort();
    out.iter().map(|l| format!("{l}\n")).collect()
}

/// C30: the verdict of `test` of `step` ON `tree` (`green 1234`), or `None` = not played on that tree. A result of
/// another tree NEVER answers: that is the whole point.
pub fn result_of(text: &str, step: &str, test: &str, tree: &str) -> Option<String> {
    text.lines().find_map(|l| {
        let w: Vec<&str> = l.split_whitespace().collect();
        (w.len() == 5 && w[0] == step && w[1] == test && w[2] == tree).then(|| format!("{} {}", w[3], w[4]))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Sabotages: the root package never matched (all, as before), or matched for every file of the repository.
    #[test]
    fn the_package_at_the_root_holds_its_sources_and_nothing_else_of_the_root() {
        let c = |name: &str, dir: &str, on: &[&str]| Crate { name: name.into(), dir: dir.into(), depends_on: on.iter().map(|d| d.to_string()).collect() };
        let all = [c("app", "", &["crates/a"]), c("a", "crates/a", &[]), c("ab", "crates/ab", &[])];
        let of = |f: &str| by_crates(&[f.to_string()], &all, &[]);
        let these = |n: &[&str]| Choice::These(n.iter().map(|x| x.to_string()).collect());
        for f in ["src/main.rs", "tests/end.rs", "examples/e.rs", "benches/b.rs", "build.rs"] {
            assert_eq!(of(f), these(&["app"]), "{f}");
        }
        assert_eq!(of("crates/a/src/lib.rs"), these(&["app", "a"]));
        assert_eq!(of("crates/ab/src/lib.rs"), these(&["ab"]), "a name that only begins like another");
        for f in ["Cargo.toml", "Cargo.lock", "tools/build.rs", "srcs/x.rs"] {
            assert_eq!(of(f), Choice::All, "{f}");
        }
    }

    /// Deterministic generator (xorshift64*): the same seed replays the same cases, zero dependency.
    struct Gen(u64);
    impl Gen {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 >> 12;
            self.0 ^= self.0 << 25;
            self.0 ^= self.0 >> 27;
            self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
        }
        fn below(&mut self, n: usize) -> usize {
            (self.next() % n as u64) as usize
        }
    }

    /// The brute-force oracle of `by_crates`, written the other way round: for EACH crate, walk ITS dependencies
    /// (never the reverse graph) and ask whether one of them, or itself, owns a changed path with an effect.
    fn by_crates_oracle(changed: &[String], crates: &[Crate], no_effect: &[String]) -> Choice {
        let owner = |f: &str| crates.iter().filter(|c| f.starts_with(&format!("{}/", c.dir))).max_by_key(|c| c.dir.len()).map(|c| c.dir.clone());
        let mut owners = BTreeSet::new();
        for f in changed.iter().filter(|f| !no_effect.iter().any(|m| matches(m, f))) {
            match owner(f) {
                Some(o) => {
                    owners.insert(o);
                }
                None => return Choice::All,
            }
        }
        let reaches = |start: &Crate| {
            let mut seen = BTreeSet::new();
            let mut todo = vec![start.dir.clone()];
            while let Some(d) = todo.pop() {
                if owners.contains(&d) {
                    return true;
                }
                if seen.insert(d.clone()) {
                    todo.extend(crates.iter().filter(|c| c.dir == d).flat_map(|c| c.depends_on.clone()));
                }
            }
            false
        };
        Choice::These(crates.iter().filter(|c| reaches(c)).map(|c| c.name.clone()).collect())
    }

    /// The same proof for the header selection: 20,000 random test sets and changes against a brute force that
    /// asks, test by test, « does one changed path with an effect reach me? ».
    #[test]
    fn coverage_selection_equals_the_brute_force_on_twenty_thousand_random_cases() {
        let mut g = Gen(0xD1B5_4A32_D192_ED03);
        // `all_if` also matches every test file: a changed test must never select them all.
        let (all_if, no_effect, word) = (vec!["tests/*".to_string()], vec!["*.md".to_string()], "all");
        let paths = ["src/a.rs", "src/b/c.rs", "src/b/d.css", "doc/x.md", "tests/run.sh", "tools/t.sh", "Cargo.lock"];
        let covers = ["src", "src/b", "*.css", "src/a.rs", "tools", "tests", "all"];
        let (mut all, mut some, mut none) = (0, 0, 0);
        for case in 0..20_000 {
            let tests: Vec<Covered> = (0..1 + g.below(6))
                .map(|i| Covered {
                    name: format!("t{i}"),
                    file: format!("tests/t{i}.sh"),
                    covers: (0..g.below(3)).map(|_| covers[g.below(covers.len())].to_string()).collect(),
                })
                .collect();
            let changed: Vec<String> = (0..g.below(4))
                .map(|_| if g.below(5) == 0 { tests[g.below(tests.len())].file.clone() } else { paths[g.below(paths.len())].to_string() })
                .collect();
            let effect: Vec<&String> = changed.iter().filter(|f| !no_effect.iter().any(|m| matches(m, f))).collect();
            let is_test = |f: &String| tests.iter().any(|o| &o.file == f);
            let want = if effect.iter().any(|f| !is_test(f) && all_if.iter().any(|m| matches(m, f))) {
                Choice::All
            } else {
                let reached = |t: &Covered| {
                    effect.iter().any(|f| {
                        &t.file == *f || t.covers.iter().any(|c| c != word && matches(c, f))
                    }) || (!effect.is_empty() && t.covers.iter().any(|c| c == word))
                };
                let mut v: Vec<String> = tests.iter().filter(|t| reached(t)).map(|t| t.name.clone()).collect();
                v.sort();
                Choice::These(v)
            };
            let got = by_coverage(&changed, &tests, &all_if, &no_effect, word);
            assert_eq!(got, want, "case {case}: {changed:?} {tests:?}");
            match got {
                Choice::All => all += 1,
                Choice::These(t) if t.is_empty() => none += 1,
                Choice::These(_) => some += 1,
            }
        }
        assert!(all > 1000 && some > 1000 && none > 1000, "all {all}, some {some}, none {none}");
    }

    /// Reference scenarios (`scenarios.txt`) replayed against this repository's REAL manifests: a change plays
    /// exactly its listed crates. A dependency added between crates widens a line: red until the line is rewritten
    /// with its reason. Sabotage seen red: a line given one crate less.
    #[test]
    fn a_change_plays_exactly_its_reference_tests() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let mut crates = Vec::new();
        for e in std::fs::read_dir(root.join("crates")).unwrap().flatten() {
            if let Ok(t) = std::fs::read_to_string(e.path().join("Cargo.toml")) {
                crates.push(read_manifest(&format!("crates/{}", e.file_name().to_string_lossy()), &t));
            }
        }
        assert!(crates.len() > 5, "the manifests were read");
        let no_effect = vec!["*.md".to_string()];
        let mut lines = 0;
        for l in include_str!("../scenarios.txt").lines().filter(|l| !l.starts_with('#') && !l.trim().is_empty()) {
            let (path, want) = l.split_once(" => ").unwrap();
            let got = match by_crates(&[path.to_string()], &crates, &no_effect) {
                Choice::All => "all".to_string(),
                Choice::These(t) if t.is_empty() => "none".to_string(),
                Choice::These(mut t) => {
                    t.sort();
                    t.join(" ")
                }
            };
            assert_eq!(got, want, "a change to {path}");
            lines += 1;
        }
        assert!(lines >= 8, "every scenario line was replayed");
    }

    /// Operator 2026-12-20: « prove we never lose time, and never regress ». 20,000 random workspaces and changes:
    /// the selection equals the brute force, so it never skips a test that can go red (safety) and never runs one
    /// that cannot (time). Nested crate folders, shared folders, root files and no-effect files are all drawn.
    #[test]
    fn crate_selection_equals_the_brute_force_on_twenty_thousand_random_cases() {
        let mut g = Gen(0x9E37_79B9_7F4A_7C15);
        let no_effect = vec!["*.md".to_string()];
        let (mut all, mut some, mut none) = (0, 0, 0);
        for case in 0..20_000 {
            let n = 1 + g.below(10);
            let mut crates: Vec<Crate> = Vec::new();
            for i in 0..n {
                // A crate nested in an earlier one (`crates/c1/sub2`) half the time it can be.
                let dir = if i > 0 && g.below(3) == 0 { format!("{}/sub{i}", crates[g.below(i)].dir) } else { format!("crates/c{i}") };
                let depends_on = (0..i).filter(|_| g.below(3) == 0).map(|k| crates[k].dir.clone()).collect();
                crates.push(Crate { name: format!("k{i}"), dir, depends_on });
            }
            let changed: Vec<String> = (0..g.below(4))
                .map(|_| match g.below(6) {
                    0 => "Cargo.lock".to_string(),
                    1 => format!("{}/README.md", crates[g.below(n)].dir),
                    2 => "crates/elsewhere.rs".to_string(),
                    _ => format!("{}/src/f{}.rs", crates[g.below(n)].dir, g.below(3)),
                })
                .collect();
            let got = by_crates(&changed, &crates, &no_effect);
            assert_eq!(got, by_crates_oracle(&changed, &crates, &no_effect), "case {case}: {changed:?} {crates:?}");
            match got {
                Choice::All => all += 1,
                Choice::These(t) if t.is_empty() => none += 1,
                Choice::These(_) => some += 1,
            }
        }
        // Anti-vacuity: every kind of answer was drawn many times.
        assert!(all > 1000 && some > 1000 && none > 1000, "all {all}, some {some}, none {none}");
    }

    /// C30. Sabotages seen red: the tree dropped from the key (an old result answers), a replayed test kept twice
    /// (unbounded store), another step's line overwritten.
    #[test]
    fn a_result_is_asked_by_test_and_tree_and_another_tree_never_answers() {
        let s = |t: &str| t.to_string();
        let one = results_after("", "vm", &[(s("19-bt"), "red", 900), (s("02-a"), "green", 50)], "T1");
        assert_eq!(result_of(&one, "vm", "19-bt", "T1").as_deref(), Some("red 900"));
        assert_eq!(result_of(&one, "vm", "19-bt", "T2"), None, "a result of another tree never answers");
        let two = results_after(&format!("{one}rust x T0 green 5\n"), "vm", &[(s("19-bt"), "green", 800)], "T2");
        assert_eq!(result_of(&two, "vm", "19-bt", "T2").as_deref(), Some("green 800"));
        assert_eq!(result_of(&two, "vm", "19-bt", "T1"), None, "replaced, never kept twice");
        assert_eq!(two.lines().filter(|l| l.starts_with("vm 19-bt ")).count(), 1, "bounded: one line per test");
        assert_eq!(result_of(&two, "vm", "02-a", "T1").as_deref(), Some("green 50"), "an unplayed test keeps its line");
        assert_eq!(result_of(&two, "rust", "x", "T0").as_deref(), Some("green 5"), "another step untouched");
        assert_eq!(result_of(&two, "vm", "02-a", "T2"), None);
    }

    /// Sabotage seen red by the mutation: the tree guard turned into `&&` (a verdict keyed on an empty tree).
    #[test]
    fn a_result_is_never_keyed_on_no_tree() {
        let store = "vm 02-a T1 green 50\n";
        assert_eq!(results_after(store, "vm", &[("19-bt".to_string(), "red", 1)], ""), store, "no tree: nothing recorded");
        assert_eq!(results_after(store, "vm", &[], "T3"), store, "nothing played: the store unchanged");
    }

    /// Sabotages seen red: the forced test dropped, a forced name outside the step added, a test played twice,
    /// the step order lost, the selection changed with no name.
    #[test]
    fn a_test_named_again_replays_on_unchanged_code_and_only_it() {
        let v = |x: &[&str]| x.iter().map(|s| s.to_string()).collect::<Vec<String>>();
        let tests = v(&["a", "b", "c", "d"]);
        assert_eq!(with_again(&tests, &v(&["c"]), &[]), v(&["c"]), "no name: the selection untouched");
        assert_eq!(with_again(&tests, &[], &v(&["b"])), v(&["b"]), "unchanged code: the named test replays alone");
        assert_eq!(with_again(&tests, &v(&["c"]), &v(&["d", "a"])), v(&["c", "a", "d"]), "added in the step's order");
        assert_eq!(with_again(&tests, &v(&["b"]), &v(&["b"])), v(&["b"]), "never played twice");
        assert_eq!(with_again(&tests, &[], &v(&["z"])), Vec::<String>::new(), "a name the step lacks adds nothing");
    }

    /// Sabotages seen red: the own mark ignored (`marks.get` dropped), the step mark used for a test that has its
    /// own, `All` taken as nothing, a red test advanced, a removed test kept, another step's line dropped.
    #[test]
    fn each_test_replays_from_its_own_last_green() {
        let marks: BTreeMap<String, String> = [("a".to_string(), "T2".to_string()), ("b".to_string(), "T1".to_string())].into();
        let g = groups_by_base(&v(&["a", "b", "c"]), &marks, Some("T0"));
        assert_eq!(g.get(&Some("T2".into())), Some(&v(&["a"])), "a diffs from its own green");
        assert_eq!(g.get(&Some("T1".into())), Some(&v(&["b"])));
        assert_eq!(g.get(&Some("T0".into())), Some(&v(&["c"])), "no own mark: the step's mark");
        assert_eq!(groups_by_base(&v(&["c"]), &BTreeMap::new(), None).get(&None), Some(&v(&["c"])), "never green: replayed");
        assert_eq!(chosen_in_group(&v(&["a", "b"]), &Choice::All), v(&["a", "b"]));
        assert_eq!(chosen_in_group(&v(&["a", "b"]), &Choice::These(v(&["b", "z"]))), v(&["b"]), "only the group's own tests");
        assert_eq!(chosen_in_group(&v(&["a"]), &Choice::These(vec![])), Vec::<String>::new());
        assert_eq!(settled_choice(None, "T5"), Some(Choice::All), "never green: everything of the group");
        assert_eq!(settled_choice(Some("T5"), "T5"), Some(Choice::These(vec![])), "green on this tree: nothing");
        assert_eq!(settled_choice(Some("T4"), "T5"), None, "an older green: the selector decides");
    }

    /// Worst case at scale (2026-12-16): 10,000 tests, each with its own base. Sabotages: no cut (`split_off`
    /// skipped) = 9,998 selector calls; a cut group dropped instead of replayed = tests skipped; `Vec::contains`
    /// back in `chosen_in_group` / `marks_after` = 10^8 steps (seen in the time this test takes).
    #[test]
    fn selection_cost_is_bounded_at_ten_thousand_tests() {
        let tests: Vec<String> = (0..10_000).map(|i| format!("t{i:05}")).collect();
        let mut marks: BTreeMap<String, String> = tests.iter().map(|t| (t.clone(), format!("B{t}"))).collect();
        marks.insert("t00000".into(), "TREE".into());
        marks.remove("t00001");
        let (chosen, open) = bounded_groups(groups_by_base(&tests, &marks, None), "TREE", MAX_BASES);
        assert_eq!(open.len(), MAX_BASES, "at most MAX_BASES selector calls");
        assert!(!chosen.contains(&"t00000".to_string()), "green on this tree: not replayed");
        assert!(chosen.contains(&"t00001".to_string()), "never green: replayed");
        let in_open: usize = open.iter().map(|g| g.1.len()).sum();
        assert_eq!(chosen.len() + in_open, 9_999, "every other test either replayed or judged by the selector");
        let few: BTreeMap<Option<String>, Vec<String>> = [(Some("B1".to_string()), v(&["a", "b"])), (Some("B2".to_string()), v(&["c"]))].into();
        let (c, o) = bounded_groups(few, "TREE", 1);
        assert_eq!((c, o), (v(&["c"]), vec![("B1".to_string(), v(&["a", "b"]))]), "the largest group keeps its selector call, the smaller is replayed");
        let t = std::time::Instant::now();
        let all = chosen_in_group(&tests, &Choice::These(tests.clone()));
        let text = marks_after("", "vm", &tests, &tests, &tests[..5_000], "T");
        assert_eq!((all.len(), text.lines().count()), (10_000, 5_000));
        assert!(t.elapsed().as_millis() < 2_000, "sets, never a list searched in a loop: {} ms", t.elapsed().as_millis());
    }

    #[test]
    fn marks_file_bounded_and_per_step() {
        let text = "vm a T1\nvm b T1\nvm gone T1\nrust x T9\nbad line\n";
        assert_eq!(marks_of(text, "vm").get("a").map(String::as_str), Some("T1"));
        assert!(!marks_of(text, "vm").contains_key("x"), "another step's mark");
        let after = marks_after(text, "vm", &v(&["a", "b", "c"]), &v(&["a", "c"]), &[], "T5");
        assert_eq!(after, "bad line\nrust x T9\nvm a T5\nvm b T1\nvm c T5\n", "a, c advanced; b (not played) kept; gone dropped; rust kept");
        let red = marks_after(text, "vm", &v(&["a", "b"]), &v(&["a", "b"]), &v(&["b"]), "T5");
        assert_eq!(red, "bad line\nrust x T9\nvm a T5\n", "a red loses its mark even if also listed green: it replays until green");
    }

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

    /// A test that judges the other tests (one number each, a header each) names their folder: a test added or changed
    /// plays it. Paid: two tests entered a project with the same number, every bench green.
    #[test]
    fn a_changed_test_also_plays_the_tests_that_judge_the_tests() {
        let tests = [t("00-form", &["tests/static"]), t("09-packages", &["packages.txt"]), t("16-game", &["wm.lua"])];
        let changed = v(&["tests/static/09-packages.sh"]);
        for all_if in [v(&[]), v(&["tests/static"])] {
            assert_eq!(by_coverage(&changed, &tests, &all_if, &[], "all"), Choice::These(v(&["00-form", "09-packages"])));
        }
    }

    #[test]
    fn header_read_with_the_project_tags() {
        let h = "#!/bin/sh\n# covers: a.lua shell/src\n# covers: *.css\n# ceiling: 20\n";
        assert_eq!(header_words(h, "# covers:"), v(&["a.lua", "shell/src", "*.css"]));
        assert_eq!(header_seconds(h, "# ceiling:"), Some(20_000));
        assert_eq!(header_seconds("nothing", "# ceiling:"), None);
    }

    /// Sabotages: a path that stays inside refused (`depth < 0` turned `<=`), a chosen copy refused too.
    #[test]
    fn a_dependency_outside_the_repository_refuses_the_default_copy() {
        let m = |d: &str, deps: &str| (d.to_string(), format!("[package]\nname = \"x\"\n[dependencies]\n{deps}\n"));
        let inside = [m("", "a = { path = \"crates/a\" }"), m("crates/a", "b = { path = \"../b\" }"), m("crates/b", "r = { path = \"../..\" }")];
        assert_eq!(copy_refusal(None, &inside, "p"), None);
        assert_eq!(copy_refusal(None, &[m("crates/a", "# b = { path = \"../../../b\" }")], "p"), None, "a comment depends on nothing");
        let outside = [inside[0].clone(), m("crates/a", "s = { version = \"1\", path = \"../../../sib/x\" }")];
        let said = copy_refusal(None, &outside, "p").expect("refused");
        assert!(said.contains("crates/a/Cargo.toml depends on ../../../sib/x") && said.contains("`mutate-copy ../p-mutants`"), "{said}");
        assert!(copy_refusal(None, &[m("", "s = { path = \"../sib\" }")], "p").is_some_and(|t| t.starts_with("REFUSED: Cargo.toml ")));
        assert_eq!(copy_refusal(Some("../p-mutants"), &outside, "p"), None, "the project chose its place");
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

    #[test]
    fn given_paths_are_read_line_by_line_and_a_choice_prints_on_one_line() {
        assert_eq!(paths_of("a.sh\r\n\n  b/c.rs \n"), vec!["a.sh".to_string(), "b/c.rs".to_string()]);
        assert!(paths_of("\n \n").is_empty());
        assert_eq!(choice_line(&Choice::All, "tout"), "tout");
        assert_eq!(choice_line(&Choice::These(vec!["12-x".into(), "7-y".into()]), "tout"), "12-x 7-y");
        assert_eq!(choice_line(&Choice::These(vec![]), "tout"), "");
    }
}
