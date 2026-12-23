//! SELECTION BY RULES (contract C34): a step's `select rules <file>` names a rules file of the project. Each changed
//! path meets the FIRST `path` rule whose pattern it matches; the rule says what the path can make red. Like an
//! "affected" table (Nx, Bazel queries), written by the project, decided here, pure: what needs the disk or a
//! command (texts, diffs, a coverage map, a freshness check) comes through `Facts`.
//! WARNING: when in doubt, EVERYTHING. A rule that cannot decide (no base to diff, a changed line outside every
//! declaration, a failed coverage command) answers everything, never nothing.
//!
//! ```text
//! units app_ :: app/src/parts.rs               unit names: words <prefix>[a-z]*<suffix> in these files
//! not-unit core                                  a name that is never a unit
//! unit-strip -ui                                 a captured segment loses this ending before the unit check
//! unit-format -p app-{}                          a selected unit, as the step's runner takes it
//! always -p app                                  appended to every non-empty unit selection
//! owner-format -p {}                             a mutant is judged by the package owning its file (C14)
//! coverage sh tests/map.sh impact {root} {tree}  names (or the all-word) for `coverage` paths; failed = everything
//! fresh-when vm                                  with step vm in the pass, an EMPTY selection runs `fresh-check`
//! fresh-check sh vm_build.sh --fresh             … and, when it fails, becomes `fresh-select`
//! fresh-select -p app
//! tests-only #[cfg(test)]                        a Rust file declared `mod x;` under this line only is `skip`, whatever its path
//! path *.md skip                                 actions: skip, all, unit, covers, covers-as <template>, test,
//! path app/src/{unit}/* unit                       smoke, coverage, callers sh|slint tests,
//! default covers                                   callers sh|slint units <dir with {unit}> <file ending>
//! ```

use crate::{matches, Choice};
use std::collections::BTreeSet;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Lang {
    /// Shell functions `name()`; a function calling a changed one changed too.
    Sh,
    /// Slint `component`, `global`, `struct` declarations.
    Slint,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Who {
    /// The test files that name a changed declaration.
    Tests,
    /// The units whose files (`<dir>/*<ending>`, direct children) name it, then the tests covering those units.
    Units { dir: String, ending: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    Skip,
    All,
    Unit,
    Covers,
    CoversAs(String),
    Test,
    Smoke,
    Coverage,
    Callers(Lang, Who),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Rules {
    pub units_from: Option<(String, String, Vec<String>)>,
    pub not_units: Vec<String>,
    pub strip: String,
    pub unit_format: String,
    pub always: String,
    pub owner_format: Option<String>,
    pub coverage: Option<String>,
    /// Whole lines that gate a module out of the shipped program: a file declared only under them is `skip`.
    pub tests_only: Vec<String>,
    pub fresh: Option<(String, String, String)>,
    pub paths: Vec<(String, Action)>,
    pub default: Option<Action>,
}

/// A rules file. A line that is not understood is a NAMED REFUSAL (C7), never skipped.
pub fn parse_rules(text: &str) -> Result<Rules, String> {
    let mut r = Rules::default();
    let (mut when, mut check, mut sel) = (None, None, None);
    for (i, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (k, rest) = line.split_once(char::is_whitespace).map(|(k, v)| (k, v.trim())).unwrap_or((line, ""));
        let bad = |why: &str| format!("REFUSED: rules line {}: \"{line}\": {why}", i + 1);
        if rest.is_empty() {
            return Err(bad("no value"));
        }
        let words: Vec<String> = rest.split_whitespace().map(str::to_string).collect();
        match k {
            "units" if words.len() >= 3 => r.units_from = Some((words[0].clone(), words[1].clone(), words[2..].to_vec())),
            "units" => return Err(bad("takes a prefix, a suffix and at least one file")),
            "not-unit" => r.not_units.extend(words),
            "unit-strip" => r.strip = rest.to_string(),
            "unit-format" => r.unit_format = rest.to_string(),
            "always" => r.always = rest.to_string(),
            "owner-format" => r.owner_format = Some(rest.to_string()),
            "tests-only" => r.tests_only.push(rest.to_string()),
            "coverage" => r.coverage = Some(rest.to_string()),
            "fresh-when" => when = Some(rest.to_string()),
            "fresh-check" => check = Some(rest.to_string()),
            "fresh-select" => sel = Some(rest.to_string()),
            "path" => {
                let (p, a) = rest.split_once(char::is_whitespace).ok_or_else(|| bad("a path rule takes a pattern and an action"))?;
                r.paths.push((p.to_string(), action(a.trim()).map_err(|e| bad(&e))?));
            }
            "default" => r.default = Some(action(rest).map_err(|e| bad(&e))?),
            _ => return Err(bad("unknown setting")),
        }
    }
    r.fresh = match (when, check, sel) {
        (None, None, None) => None,
        (Some(w), Some(c), Some(s)) => Some((w, c, s)),
        _ => return Err("REFUSED: rules: fresh-when, fresh-check and fresh-select go together".into()),
    };
    if r.paths.iter().any(|(_, a)| *a == Action::Unit) && r.unit_format.is_empty() {
        return Err("REFUSED: rules: a `unit` action needs `unit-format`".into());
    }
    if r.paths.iter().any(|(p, _)| p.contains("{unit}")) && r.units_from.is_none() {
        return Err("REFUSED: rules: a {unit} pattern needs `units`".into());
    }
    if r.paths.iter().any(|(_, a)| *a == Action::Coverage) && r.coverage.is_none() {
        return Err("REFUSED: rules: a `coverage` action needs the `coverage` command".into());
    }
    Ok(r)
}

fn action(a: &str) -> Result<Action, String> {
    let w: Vec<&str> = a.split_whitespace().collect();
    Ok(match w.as_slice() {
        ["skip"] => Action::Skip,
        ["all"] => Action::All,
        ["unit"] => Action::Unit,
        ["covers"] => Action::Covers,
        ["covers-as", t] => Action::CoversAs(t.to_string()),
        ["test"] => Action::Test,
        ["smoke"] => Action::Smoke,
        ["coverage"] => Action::Coverage,
        ["callers", "sh", "tests"] => Action::Callers(Lang::Sh, Who::Tests),
        ["callers", "slint", "tests"] => Action::Callers(Lang::Slint, Who::Tests),
        ["callers", l, "units", d, e] if matches!(*l, "sh" | "slint") => {
            Action::Callers(if *l == "sh" { Lang::Sh } else { Lang::Slint }, Who::Units { dir: d.to_string(), ending: e.to_string() })
        }
        _ => return Err(format!("unknown action \"{a}\"")),
    })
}

/// Unit names: every `<prefix>[a-z]*<suffix>` in the texts (like `grep -o`), minus `not`.
pub fn units_in(texts: &[String], prefix: &str, suffix: &str, not: &[String]) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for t in texts {
        let mut at = 0;
        while let Some(k) = t[at..].find(prefix) {
            let start = at + k + prefix.len();
            let end = start + t[start..].bytes().take_while(u8::is_ascii_lowercase).count();
            if t[end..].starts_with(suffix) {
                out.insert(t[start..end].to_string());
                at = end + suffix.len();
            } else {
                at = at + k + 1;
            }
        }
    }
    out.retain(|u| !not.contains(u));
    out
}

/// The unit a `{unit}` pattern captures in `path`, if the pattern matches and the segment is a unit.
fn captured(pattern: &str, path: &str, units: &BTreeSet<String>, strip: &str) -> Option<Option<String>> {
    let Some((pre, post)) = pattern.split_once("{unit}") else {
        return matches(pattern, path).then_some(None);
    };
    let rest = path.strip_prefix(pre)?;
    let seg = rest.split('/').next().unwrap_or("");
    let after = &rest[seg.len()..];
    let u = if strip.is_empty() { seg } else { seg.strip_suffix(strip).unwrap_or(seg) };
    let tail = if post.is_empty() { after.is_empty() } else { matches(post, after) };
    (tail && !seg.is_empty() && units.contains(u)).then(|| Some(u.to_string()))
}

/// What the disk and the project's commands say, asked only when a rule needs it.
pub trait Facts {
    /// Whether a changed file never reaches the shipped program (`tests-only`); unread = it ships.
    fn test_only(&self, path: &str) -> bool;
    /// The coverage command's output; `None` = it failed.
    fn coverage(&self) -> Option<String>;
    /// Files' texts in the bench's tree, in order, read in ONE go (never one git process per file); an inner `None` =
    /// absent; the outer `None` = the read failed (the rule then answers everything, never nothing).
    fn texts(&self, paths: &[String]) -> Option<Vec<Option<String>>>;
    /// The changed line ranges (`start count`, git's `-U0` hunks) of a path between base and tree; `None` = no base.
    fn hunks(&self, path: &str) -> Option<Vec<(usize, usize)>>;
    /// Every path of the tree.
    fn files(&self) -> Vec<String>;
    /// The step's tests: name, header words, file; `None` = not read (everything).
    fn tests(&self) -> Option<Vec<(String, Vec<String>, String)>>;
    /// The steps of this pass.
    fn steps(&self) -> Vec<String>;
    /// `fresh-check` succeeded.
    fn fresh(&self) -> bool;
}

/// The step's answer for these changed paths: the all-word, or the words to give the runner (possibly none).
pub fn decide(r: &Rules, units: &BTreeSet<String>, changed: &[String], all_word: &str, owner: Option<&str>, f: &dyn Facts) -> Choice {
    let action_of = |p: &str| {
        if !r.tests_only.is_empty() && p.ends_with(".rs") && f.test_only(p) {
            return (Action::Skip, None);
        }
        match r.paths.iter().find_map(|(pat, a)| captured(pat, p, units, &r.strip).map(|u| (a, u))) {
            Some((a, u)) => (a.clone(), u),
            None => (r.default.clone().unwrap_or(Action::All), None),
        }
    };
    // WARNING: a path the rules leave OUT of the step (`skip`, e.g. a package outside the workspace) is never
    // judged by its owner: `-p <outside package>` is refused by cargo, and the old owner script only owned
    // the workspace's own sources.
    let inside = changed.iter().any(|p| !p.is_empty() && action_of(p).0 != Action::Skip);
    if let (Some(fmt), Some(o), true) = (&r.owner_format, owner, inside) {
        return Choice::These(fmt.replace("{}", o).split_whitespace().map(str::to_string).collect());
    }
    let (mut chosen, mut picked) = (BTreeSet::new(), BTreeSet::new());
    let (mut smoke, mut coverage) = (false, false);
    let mut callers: Vec<(Lang, Who, String)> = vec![];
    let Some(tests) = f.tests() else { return Choice::All };
    let covers = |p: &str, out: &mut BTreeSet<String>| {
        for (name, words, _) in &tests {
            if words.iter().any(|c| c == p || p.starts_with(&format!("{c}/")) || c.starts_with(&format!("{p}/"))) {
                out.insert(name.clone());
            }
        }
    };
    for p in changed.iter().filter(|p| !p.is_empty()) {
        let (a, u) = action_of(p);
        match a {
            Action::Skip => {}
            Action::All => return Choice::All,
            Action::Unit => match u {
                Some(u) => {
                    picked.insert(u);
                }
                None => return Choice::All,
            },
            Action::Covers => covers(p, &mut chosen),
            Action::CoversAs(t) => covers(&t.replace("{unit}", &u.unwrap_or_default()), &mut chosen),
            Action::Test => {
                chosen.insert(stem(p));
            }
            Action::Smoke => {
                smoke = true;
                covers(p, &mut chosen);
            }
            Action::Coverage => coverage = true,
            Action::Callers(l, w) => callers.push((l, w, p.clone())),
        }
    }
    if coverage {
        match f.coverage() {
            Some(out) if !out.split_whitespace().any(|w| w == all_word) => chosen.extend(out.split_whitespace().map(str::to_string)),
            _ => return Choice::All,
        }
        // The map answered: its routes AND the all-word tests, even when it names none (the old selector's
        // `choix=" "`): a changed socle line is never answered by nothing at all.
        smoke = true;
    }
    for (lang, who, p) in &callers {
        let (Some(Some(text)), Some(hunks)) = (f.texts(std::slice::from_ref(p)).and_then(|mut v| v.pop()), f.hunks(p)) else { return Choice::All };
        let mut names = enclosing(lang, &text, &hunks);
        if names.contains("?") {
            return Choice::All;
        }
        if *lang == Lang::Sh {
            names = closure(&text, names);
        }
        match who {
            Who::Tests => {
                let files: Vec<String> = tests.iter().map(|t| t.2.clone()).collect();
                let Some(texts) = f.texts(&files) else { return Choice::All };
                for ((name, _, _), text) in tests.iter().zip(texts) {
                    if text.is_some_and(|t| names.iter().any(|n| word_in(&t, n))) {
                        chosen.insert(name.clone());
                    }
                }
            }
            Who::Units { dir, ending } => {
                let all = f.files();
                let mut asked: Vec<(String, String)> = vec![];
                for q in units {
                    let d = format!("{}/", dir.replace("{unit}", q));
                    asked.extend(
                        all.iter().filter(|x| x.strip_prefix(&d).is_some_and(|s| !s.contains('/') && s.ends_with(ending.as_str()))).map(|x| (d.clone(), x.clone())),
                    );
                }
                let Some(texts) = f.texts(&asked.iter().map(|a| a.1.clone()).collect::<Vec<_>>()) else { return Choice::All };
                for ((d, _), text) in asked.iter().zip(texts) {
                    if text.is_some_and(|t| names.iter().any(|n| word_in(&t, n))) {
                        // The tests covering the unit's folder or something INSIDE it, never a test covering
                        // a parent of it (`app/src` is not "this unit").
                        let d = d.trim_end_matches('/');
                        for (name, words, _) in &tests {
                            if words.iter().any(|c| c == d || c.starts_with(&format!("{d}/"))) {
                                chosen.insert(name.clone());
                            }
                        }
                    }
                }
            }
        }
        smoke = true;
    }
    let mut words: Vec<String> = vec![];
    if !picked.is_empty() {
        words.extend(picked.iter().flat_map(|u| r.unit_format.replace("{}", u).split_whitespace().map(str::to_string).collect::<Vec<_>>()));
        words.extend(r.always.split_whitespace().map(str::to_string));
    }
    if !chosen.is_empty() || smoke {
        chosen.extend(tests.iter().filter(|(_, w, _)| w.iter().any(|x| x == all_word)).map(|(n, _, _)| n.clone()));
        words.extend(chosen);
    }
    if words.is_empty() {
        if let Some((step, _, sel)) = &r.fresh {
            if f.steps().contains(step) && !f.fresh() {
                return Choice::These(sel.split_whitespace().map(str::to_string).collect());
            }
        }
    }
    Choice::These(words)
}

fn stem(p: &str) -> String {
    let f = p.rsplit('/').next().unwrap_or(p);
    f.rsplit_once('.').map(|(s, _)| s).unwrap_or(f).to_string()
}

/// Names of the declarations enclosing the changed lines; `?` = a changed line outside every declaration (a blank
/// line or a comment never counts). A hunk of 0 lines marks its line (a deletion there).
pub fn enclosing(lang: &Lang, text: &str, hunks: &[(usize, usize)]) -> BTreeSet<String> {
    let mut lines = BTreeSet::new();
    for &(s, n) in hunks {
        lines.extend(s..s + n.max(1));
    }
    let (mut cur, mut open, mut one) = (String::new(), false, false);
    let mut out = BTreeSet::new();
    for (i, t) in text.lines().enumerate() {
        match lang {
            Lang::Slint => {
                if let Some(n) = slint_decl(t) {
                    cur = n;
                    open = true;
                }
            }
            Lang::Sh => {
                if let Some(n) = sh_decl(t) {
                    cur = n;
                    open = true;
                    one = t.trim_end().ends_with('}');
                }
            }
        }
        let note = t.trim_start();
        if lines.contains(&(i + 1)) && !(note.is_empty() || note.starts_with("//") || note.starts_with('#')) {
            out.insert(if open { cur.clone() } else { "?".to_string() });
        }
        if open && (t.starts_with('}') || one) {
            open = false;
            one = false;
        }
    }
    out
}

fn sh_decl(t: &str) -> Option<String> {
    let n: String = t.chars().take_while(|c| c.is_ascii_lowercase() || *c == '_').collect();
    (!n.is_empty() && t[n.len()..].starts_with("()")).then_some(n)
}

fn slint_decl(t: &str) -> Option<String> {
    let mut w = t.split(|c| c == ' ' || c == '\t').filter(|x| !x.is_empty());
    let ws = |t: &str| t.starts_with(|c: char| c != ' ' && c != '\t');
    if !ws(t) {
        return None;
    }
    let mut k = w.next()?;
    if k == "export" {
        k = w.next()?;
    }
    if !matches!(k, "component" | "global" | "struct") {
        return None;
    }
    let n: String = w.next()?.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-').collect();
    (!n.is_empty()).then_some(n)
}

/// A shell function calling a changed function changed too, until nothing is added. The function owning a line is
/// the last header above it (a line after a function's end still belongs to it, as the bench always read it).
pub fn closure(text: &str, mut names: BTreeSet<String>) -> BTreeSet<String> {
    loop {
        let mut more = names.clone();
        let mut cur = String::new();
        for t in text.lines() {
            if let Some(n) = sh_decl(t) {
                cur = n;
            }
            if cur.is_empty() {
                continue;
            }
            if names.iter().any(|n| *n != cur && called(t, n)) {
                more.insert(cur.clone());
            }
        }
        if more == names {
            return names;
        }
        names = more;
    }
}

fn called(t: &str, n: &str) -> bool {
    let b = |c: Option<char>| c.is_none_or(|c| !(c.is_ascii_lowercase() || c == '_'));
    t.match_indices(n).any(|(i, _)| b(t[..i].chars().next_back()) && b(t[i + n.len()..].chars().next()))
}

/// `grep -w`: the word appears with no word character (letter, digit, `_`) on either side.
pub fn word_in(t: &str, n: &str) -> bool {
    let b = |c: Option<char>| c.is_none_or(|c| !(c.is_ascii_alphanumeric() || c == '_'));
    !n.is_empty() && t.match_indices(n).any(|(i, _)| b(t[..i].chars().next_back()) && b(t[i + n.len()..].chars().next()))
}

/// A Cargo manifest path (`Cargo.toml` at the root or in any folder), never a file merely ending so.
pub fn is_manifest(p: &str) -> bool {
    p == "Cargo.toml" || p.ends_with("/Cargo.toml")
}

/// The cargo package that OWNS a Rust file (C14: a mutant is judged by the tests that can see its line), read from
/// the manifests (`dir`, text), never a list: `[lib]`/`[[bin]]` `path`, or cargo's implicit `src/lib.rs`,
/// `src/main.rs` when a package names no target. 1. the file IS a crate root; 2. else the LONGEST module folder of a
/// root holding it (`x/mod.rs` or `x.rs` ⇒ `x/`); 3. else climb the modules: a root in the module's folder declaring
/// `mod <stem>;` owns it, otherwise its parent module file. `None` = unknown (the normal selection then).
pub fn owner(file: &str, manifests: &[(String, String)], exists: &dyn Fn(&str) -> bool, read: &dyn Fn(&str) -> String) -> Option<String> {
    if !file.ends_with(".rs") {
        return None;
    }
    let mut roots: Vec<(String, String)> = vec![];
    for (dir, text) in manifests {
        let (mut sect, mut name, mut named) = ("", String::new(), false);
        for l in text.lines() {
            if l.starts_with('[') {
                sect = l;
            }
            if sect == "[package]" && name.is_empty() {
                if let Some(v) = value(l, "name") {
                    name = v;
                }
            }
            if sect == "[lib]" || sect == "[[bin]]" {
                if let Some(p) = value(l, "path") {
                    named = true;
                    roots.push((name.clone(), norm(&format!("{dir}/{p}"))));
                }
            }
        }
        if !name.is_empty() && !named {
            for imp in ["src/lib.rs", "src/main.rs"] {
                let p = norm(&format!("{dir}/{imp}"));
                if exists(&p) {
                    roots.push((name.clone(), p));
                }
            }
        }
    }
    if let Some((n, _)) = roots.iter().find(|(_, r)| r == file) {
        return Some(n.clone());
    }
    let folder = |r: &str| -> Option<String> {
        if let Some(d) = r.strip_suffix("/mod.rs") {
            Some(format!("{d}/"))
        } else if r.ends_with("/lib.rs") || r.ends_with("/main.rs") {
            None
        } else {
            r.strip_suffix(".rs").map(|d| format!("{d}/"))
        }
    };
    // The LONGEST folder wins; on a tie the first manifest read, as the bench always chose.
    let mut best: Option<(usize, &String)> = None;
    for (n, r) in &roots {
        if let Some(d) = folder(r).filter(|d| file.starts_with(d.as_str())) {
            if best.is_none_or(|(l, _)| d.len() > l) {
                best = Some((d.len(), n));
            }
        }
    }
    if let Some((_, n)) = best {
        return Some(n.clone());
    }
    let mut cur = file.to_string();
    loop {
        let m = cur.strip_suffix("/mod.rs").or_else(|| cur.strip_suffix(".rs"))?.to_string();
        let (dir, stem) = m.rsplit_once('/').map(|(d, s)| (format!("{d}/"), s.to_string()))?;
        for (n, r) in &roots {
            let rd = r.rsplit_once('/').map(|(d, _)| format!("{d}/")).unwrap_or_default();
            if rd == dir && declares(&read(r), &stem) {
                return Some(n.clone());
            }
        }
        let up = dir.trim_end_matches('/');
        if up.is_empty() || up == "src" || up.ends_with("/src") {
            return None;
        }
        cur = if exists(&format!("{up}/mod.rs")) {
            format!("{up}/mod.rs")
        } else if exists(&format!("{up}.rs")) {
            format!("{up}.rs")
        } else {
            return None;
        };
    }
}

fn value(l: &str, key: &str) -> Option<String> {
    let rest = l.strip_prefix(key)?.trim_start_matches(' ').strip_prefix('=')?.trim_start_matches(' ').strip_prefix('"')?;
    Some(rest.split('"').next().unwrap_or("").to_string())
}

fn declares(text: &str, stem: &str) -> bool {
    text.lines().any(|l| {
        let mut t = l.trim_start_matches([' ', '\t']);
        if let Some(r) = t.strip_prefix("pub") {
            let r = match r.strip_prefix('(') {
                Some(x) => match x.split_once(')') {
                    Some((inner, after)) if !inner.is_empty() && inner.bytes().all(|b| b.is_ascii_lowercase()) => after,
                    _ => return false,
                },
                None => r,
            };
            match r.strip_prefix(' ') {
                Some(x) => t = x,
                None => return false,
            }
        }
        t.strip_prefix("mod ").and_then(|x| x.strip_prefix(stem)).is_some_and(|x| x.trim_start_matches([' ', '\t']).starts_with(';'))
    })
}

/// `a/b/../c` ⇒ `a/c`, `./` and empty parts removed.
fn norm(p: &str) -> String {
    let mut s: Vec<&str> = vec![];
    for x in p.split('/') {
        match x {
            "" | "." => {}
            ".." if !s.is_empty() => {
                s.pop();
            }
            _ => s.push(x),
        }
    }
    s.join("/")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    struct Fake {
        files: BTreeMap<String, String>,
        hunks: BTreeMap<String, Vec<(usize, usize)>>,
        coverage: Option<String>,
        tests: Vec<(String, Vec<String>, String)>,
        steps: Vec<String>,
        fresh: bool,
        broken: bool,
    }
    impl Facts for Fake {
        fn test_only(&self, path: &str) -> bool {
            path.ends_with("/tests.rs") || path.ends_with("/probe.rs")
        }
        fn coverage(&self) -> Option<String> {
            self.coverage.clone()
        }
        fn texts(&self, p: &[String]) -> Option<Vec<Option<String>>> {
            (!self.broken).then(|| p.iter().map(|x| self.files.get(x).cloned()).collect())
        }
        fn hunks(&self, p: &str) -> Option<Vec<(usize, usize)>> {
            self.hunks.get(p).cloned()
        }
        fn files(&self) -> Vec<String> {
            self.files.keys().cloned().collect()
        }
        fn tests(&self) -> Option<Vec<(String, Vec<String>, String)>> {
            (!self.broken).then(|| self.tests.clone())
        }
        fn steps(&self) -> Vec<String> {
            self.steps.clone()
        }
        fn fresh(&self) -> bool {
            self.fresh
        }
    }

    const RUST: &str = "units k_ :: src/pieces.rs\nnot-unit socle\nunit-strip -ui\nunit-format -p k-{}\nalways -p k\n\
        owner-format -p {}\nfresh-when vm\nfresh-check sh fresh.sh\nfresh-select -p k\npath *.md skip\n\
        path k/src/{unit}/* unit\npath k/crates/{unit}/* unit\npath k/src/*/* all\npath k/proto-* skip\npath k/* all\ndefault skip\n";
    const VM: &str = "units k_ :: src/pieces.rs\nnot-unit socle\nunit-strip -ui\ncoverage sh map.sh {root} {tree}\n\
        path *.md skip\npath k/src/{unit}/* covers\npath k/src/*.rs coverage\npath k/src/*/* all\n\
        path t/commun.sh callers sh tests\npath k/theme/c.slint callers slint units k/src/{unit} .slint\n\
        path vm_*.sh smoke\npath k/crates/{unit}/Cargo.toml covers-as k/src/{unit}\npath k/src/* all\npath t/[0-9]*.sh test\ndefault covers\n";

    fn fake() -> Fake {
        let t = |n: &str, c: &[&str]| (n.to_string(), c.iter().map(|s| s.to_string()).collect(), format!("t/{n}.sh"));
        let mut files = BTreeMap::new();
        files.insert("src/pieces.rs".into(), "k_bar::x k_dock::y k_socle::z".into());
        files.insert("t/commun.sh".into(), "# top\nhelp() {\n  echo\n}\nouter() {\n  help x\n}\nlast() { echo; }\nVAR=1\n".into());
        files.insert("t/01-a.sh".into(), "outer 1".into());
        files.insert("t/02-b.sh".into(), "nothing".into());
        files.insert("t/03-c.sh".into(), "last".into());
        files.insert("k/theme/c.slint".into(), "export component Button {\n  x: 1;\n}\n\nstruct Size {\n}\n".into());
        files.insert("k/src/bar/ui.slint".into(), "Button { }".into());
        Fake {
            files,
            hunks: BTreeMap::new(),
            coverage: Some("02-b".into()),
            tests: vec![t("01-a", &["k/src/bar"]), t("02-b", &["k/src/dock/x.rs", "vm_x.sh"]), t("03-c", &["tout"])],
            steps: vec!["rust".into(), "vm".into()],
            fresh: true,
            broken: false,
        }
    }

    fn run(rules: &str, f: &Fake, changed: &[&str]) -> String {
        let r = parse_rules(rules).unwrap();
        let (p, s, n) = r.units_from.clone().unwrap();
        let units = units_in(&p_texts(f, &n), &p, &s, &r.not_units);
        let c: Vec<String> = changed.iter().map(|s| s.to_string()).collect();
        crate::choice_line(&decide(&r, &units, &c, "tout", None, f), "tout")
    }
    fn p_texts(f: &Fake, n: &[String]) -> Vec<String> {
        f.texts(n).unwrap().into_iter().flatten().collect()
    }

    #[test]
    fn a_rust_step_selects_the_touched_units_or_everything() {
        let f = fake();
        assert_eq!(run(RUST, &f, &["k/src/dock/a.rs", "k/crates/bar-ui/b.rs", "x.md"]), "-p k-bar -p k-dock -p k");
        assert_eq!(run(RUST, &f, &["k/src/socle/a.rs"]), "tout", "not a unit: everything");
        assert_eq!(run(RUST, &f, &["k/proto-x/a"]), "");
        assert_eq!(run(RUST, &f, &["k/Cargo.toml"]), "tout");
        assert_eq!(run(RUST, &f, &["README.md", "other/x"]), "");
        let stale = Fake { fresh: false, ..fake() };
        assert_eq!(run(RUST, &stale, &["x.md"]), "-p k", "an empty selection with a stale build builds it");
        let alone = Fake { fresh: false, steps: vec!["rust".into()], ..fake() };
        assert_eq!(run(RUST, &alone, &["x.md"]), "", "without the vm step nothing needs the build");
        let r = parse_rules(RUST).unwrap();
        assert_eq!(decide(&r, &BTreeSet::new(), &["k/x".into()], "tout", Some("k-dock"), &f), Choice::These(vec!["-p".into(), "k-dock".into()]));
        // A mutant in a path the rules skip (a prototype outside the workspace) is never given to its owner.
        assert_eq!(decide(&r, &BTreeSet::new(), &["k/proto-x/src/main.rs".into()], "tout", Some("k-proto"), &f), Choice::These(vec![]));
    }

    #[test]
    fn a_vm_step_selects_by_headers_coverage_callers_and_smoke() {
        let mut f = fake();
        assert_eq!(run(VM, &f, &["k/src/bar/mod.rs"]), "01-a 03-c", "a unit's path meets the headers, plus the all-tests");
        assert_eq!(run(VM, &f, &["k/src/core.rs"]), "02-b 03-c", "socle code: the coverage map");
        f.coverage = Some("tout".into());
        assert_eq!(run(VM, &f, &["k/src/core.rs"]), "tout");
        f.coverage = None;
        assert_eq!(run(VM, &f, &["k/src/core.rs"]), "tout", "a failed map: everything");
        let f = fake();
        assert_eq!(run(VM, &f, &["k/src/zzz/a.slint"]), "tout", "not a unit outside .rs");
        assert_eq!(run(VM, &f, &["k/crates/dock-ui/Cargo.toml"]), "02-b 03-c");
        assert_eq!(run(VM, &f, &["t/02-b.sh"]), "02-b 03-c");
        assert_eq!(run(VM, &f, &["vm_x.sh"]), "02-b 03-c");
        assert_eq!(run(VM, &f, &["vm_y.sh"]), "03-c", "smoke alone still plays the all-tests");
        assert_eq!(run(VM, &f, &["other/file"]), "");
        assert_eq!(run(VM, &f, &["t/commun.sh"]), "tout", "no base to diff: everything");
        let mut f = fake();
        f.hunks.insert("t/commun.sh".into(), vec![(3, 1)]);
        assert_eq!(run(VM, &f, &["t/commun.sh"]), "01-a 03-c", "help changed, outer calls it, 01-a calls outer");
        f.hunks.insert("t/commun.sh".into(), vec![(1, 1)]);
        assert_eq!(run(VM, &f, &["t/commun.sh"]), "03-c", "a comment changed: nothing but smoke");
        f.hunks.insert("t/commun.sh".into(), vec![(9, 0)]);
        assert_eq!(run(VM, &f, &["t/commun.sh"]), "tout", "a line outside every function");
        f.hunks.insert("k/theme/c.slint".into(), vec![(2, 1)]);
        assert_eq!(run(VM, &f, &["k/theme/c.slint"]), "01-a 03-c", "bar's .slint names Button, 01-a covers bar");
        f.hunks.insert("k/theme/c.slint".into(), vec![(6, 1)]);
        assert_eq!(run(VM, &f, &["k/theme/c.slint"]), "03-c", "Size named by no unit");
        f.hunks.insert("k/theme/c.slint".into(), vec![(2, 1)]);
        f.tests.push(("04-d".into(), vec!["k/src".into()], "t/04-d.sh".into()));
        f.tests.push(("05-e".into(), vec!["k/src/bar/ui.slint".into()], "t/05-e.sh".into()));
        assert_eq!(run(VM, &f, &["k/theme/c.slint"]), "01-a 03-c 05-e", "inside the unit, never a parent of it");
        assert_eq!(run(VM, &f, &["k/src/bar/mod.rs"]), "01-a 03-c 04-d", "a header covering a parent folder covers the path");
        f.coverage = Some(String::new());
        assert_eq!(run(VM, &f, &["k/src/core.rs"]), "03-c", "an empty map still plays the all-tests");
        let broken = Fake { broken: true, ..fake() };
        let r = parse_rules(VM).unwrap();
        let units: BTreeSet<String> = ["bar".to_string()].into();
        assert_eq!(decide(&r, &units, &["other/file".into()], "tout", None, &broken), Choice::All, "headers not read: everything");
        let mut half = fake();
        half.hunks.insert("t/commun.sh".into(), vec![(3, 1)]);
        let gone = |f: &Fake, p: &[&str]| {
            struct Blind<'a>(&'a Fake, bool);
            impl Facts for Blind<'_> {
                fn test_only(&self, p: &str) -> bool { self.0.test_only(p) }
                fn coverage(&self) -> Option<String> { self.0.coverage() }
                fn texts(&self, p: &[String]) -> Option<Vec<Option<String>>> { if self.1 && p.len() > 1 { None } else { self.0.texts(p) } }
                fn hunks(&self, p: &str) -> Option<Vec<(usize, usize)>> { self.0.hunks(p) }
                fn files(&self) -> Vec<String> { self.0.files() }
                fn tests(&self) -> Option<Vec<(String, Vec<String>, String)>> { self.0.tests() }
                fn steps(&self) -> Vec<String> { self.0.steps() }
                fn fresh(&self) -> bool { self.0.fresh() }
            }
            let c: Vec<String> = p.iter().map(|s| s.to_string()).collect();
            decide(&r, &units, &c, "tout", None, &Blind(f, true))
        };
        assert_eq!(gone(&half, &["t/commun.sh"]), Choice::All, "the tests' texts not read: everything, never nothing");
    }

    /// 2026-12-23: a retouch of a test module under a socle's folder replayed every route, 104 for nothing.
    #[test]
    fn a_file_that_never_ships_starts_nothing_where_the_rules_say_so() {
        let f = fake();
        let vm = format!("tests-only #[cfg(test)]\n{VM}");
        assert_eq!(run(&vm, &f, &["k/src/probe.rs", "k/src/bar/tests.rs"]), "", "neither the map nor the headers are asked");
        assert_eq!(run(&vm, &f, &["k/src/probe.rs", "k/src/bar/mod.rs"]), run(VM, &f, &["k/src/bar/mod.rs"]), "the shipped file still decides");
        assert_ne!(run(VM, &f, &["k/src/probe.rs"]), "", "no `tests-only` line: judged by its path");
    }

    #[test]
    fn a_rules_file_refuses_what_it_does_not_understand() {
        for bad in ["nonsense x", "path *.md", "path *.md explode", "units a b", "fresh-when vm", "path a unit", "path {unit}/x skip", "path x coverage", "skip"] {
            assert!(parse_rules(bad).is_err(), "{bad}");
        }
        assert!(parse_rules("# c\n\npath *.md skip\ndefault all\n").is_ok());
    }

    #[test]
    fn helpers_read_like_the_tools_they_replace() {
        assert_eq!(units_in(&["a k_ab:: k_:: k_x k_cd::".into()], "k_", "::", &["cd".into()]), ["", "ab"].iter().map(|s| s.to_string()).collect());
        assert!(word_in("a foo-bar b", "foo-bar") && !word_in("foo_bar", "foo") && word_in("x(foo)", "foo") && !word_in("", ""));
        assert!(called("x help1", "help") && !called("helper", "help") && called("help", "help"));
        assert_eq!(slint_decl("export component A-b {"), Some("A-b".into()));
        assert_eq!(slint_decl("  component A {"), None);
        assert_eq!(sh_decl("f_x() {"), Some("f_x".into()));
        assert_eq!(sh_decl("F() {"), None);
        assert_eq!(stem("t/01-a.sh"), "01-a");
        assert!(matches("t/[0-9]*.sh", "t/02-b.sh") && !matches("t/[0-9]*.sh", "t/x.sh") && matches("[!a]b", "cb") && !matches("[!a]b", "ab"));
        assert!(matches("a[b", "a[b") && matches("[a-c]", "b") && !matches("[a-c]", "d") && matches("[]x]", "]"));
        assert_eq!(norm("a/./b/../c//d"), "a/c/d");
    }

    #[test]
    fn a_rust_file_is_owned_by_the_package_whose_module_tree_holds_it() {
        assert!(is_manifest("Cargo.toml") && is_manifest("k/crates/a/Cargo.toml"));
        assert!(!is_manifest("k/src/x.rs") && !is_manifest("k/NotCargo.toml"), "only a manifest reads as one");
        let m = vec![
            ("k".to_string(), "[package]\nname = \"k\"\n[lib]\npath = \"src/foundation.rs\"\n".to_string()),
            ("k".to_string(), "[package]\nname = \"k-bin\"\n".to_string()),
            ("k/crates/desk".to_string(), "[package]\nname = \"k-desk\"\n[lib]\npath = \"../../src/desk/mod.rs\"\n".to_string()),
            ("k/crates/sizes".to_string(), "[package]\nname = \"k-sizes\"\n[lib]\npath = \"../../src/sizes.rs\"\n".to_string()),
        ];
        let files: BTreeMap<&str, &str> = [
            ("k/src/foundation.rs", "pub mod bus;\nmod preview;\npub(crate) mod inner ;\n"),
            ("k/src/main.rs", "mod computer;\n"),
            ("k/src/bus/mod.rs", "pub mod dbus;"),
            ("k/src/desk/mod.rs", ""),
        ]
        .into_iter()
        .collect();
        let ex = |p: &str| files.contains_key(p);
        let rd = |p: &str| files.get(p).unwrap_or(&"").to_string();
        let o = |f: &str| owner(f, &m, &ex, &rd);
        assert_eq!(o("k/src/foundation.rs").as_deref(), Some("k"));
        assert_eq!(o("k/src/desk/mod.rs").as_deref(), Some("k-desk"), "a crate root");
        assert_eq!(o("k/src/desk/deep/x.rs").as_deref(), Some("k-desk"), "under a module folder");
        assert_eq!(o("k/src/sizes/inner.rs").as_deref(), Some("k-sizes"));
        assert_eq!(o("k/src/preview.rs").as_deref(), Some("k"), "declared by a root");
        assert_eq!(o("k/src/inner.rs").as_deref(), Some("k"), "pub(crate) mod");
        assert_eq!(o("k/src/computer.rs").as_deref(), Some("k-bin"), "implicit main.rs");
        assert_eq!(o("k/src/bus/dbus.rs").as_deref(), Some("k"), "climbed through bus/mod.rs");
        assert_eq!(o("k/src/lost.rs"), None);
        assert_eq!(o("k/src/a.slint"), None);
        assert!(!declares("// mod preview;", "preview") && !declares("mod previews;", "preview") && !declares("pub(Crate) mod p;", "p"));
    }
}
