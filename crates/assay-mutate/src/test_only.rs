//! C34 `tests-only`: which source files of a tree never reach the shipped program, told by the compiler's own mark on
//! the module's declaration (`#[cfg(test)]` then `mod x;`), never by a file name.

use crate::{module_dir, out_of_line_module};
use std::collections::{BTreeMap, BTreeSet};

/// The files every declaration of which is gated by one of `markers` (each a whole line, read by `cfg::gated_after`), or made by a file itself
/// such. `files` = `(path, text)` of the tree's sources. WARNING: one plain declaration anywhere and the file ships; a
/// file nobody declares (a crate root, a `#[path]` module) ships too: in doubt, its change is judged.
pub fn test_only_tree(files: &[(String, String)], markers: &[String]) -> BTreeSet<String> {
    let known: BTreeSet<&str> = files.iter().map(|f| f.0.as_str()).collect();
    // child => (its declaring file, gated)
    let mut declared: BTreeMap<String, Vec<(&str, bool)>> = BTreeMap::new();
    for (path, text) in files {
        let mut gate = false;
        for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
            if let Some(child) = out_of_line_module(line).and_then(|n| module_file(path, &n, &known)) {
                declared.entry(child).or_default().push((path, gate));
            }
            gate = markers.iter().any(|m| crate::cfg::gated_after(line, m).is_some_and(str::is_empty));
        }
    }
    let mut only: BTreeSet<String> = BTreeSet::new();
    // Each turn adds a level of modules: as many turns as the deepest nesting.
    loop {
        let more: Vec<String> =
            declared.iter().filter(|(c, by)| !only.contains(*c) && by.iter().all(|(p, gated)| *gated || only.contains(*p))).map(|(c, _)| c.clone()).collect();
        if more.is_empty() {
            return only;
        }
        only.extend(more);
    }
}

/// The file `mod name;` of `parent` designates among `known`: under the module's folder, else beside `parent` when
/// that one is a crate root with a name of its own (`[lib] path = "src/foundation.rs"`).
fn module_file(parent: &str, name: &str, known: &BTreeSet<&str>) -> Option<String> {
    let under = module_dir(parent);
    let beside = parent.rsplit_once('/').map(|(d, _)| format!("{d}/")).unwrap_or_default();
    [format!("{under}{name}.rs"), format!("{under}{name}/mod.rs"), format!("{beside}{name}.rs")].into_iter().find(|f| known.contains(f.as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_every_declaration_of_which_is_gated_never_ships() {
        let f = |p: &str, t: &str| (p.to_string(), t.to_string());
        let files = [
            f("s/a/mod.rs", "mod real;\n#[cfg(test)]\n\npub(crate) mod tests;\n#[cfg(test)]\nmod inline {\n}\n"),
            f("s/a/real.rs", "// #[cfg(test)] is quoted\nmod deep;\n"),
            f("s/a/real/deep.rs", ""),
            f("s/a/tests.rs", "mod help;\n"),
            f("s/a/tests/help.rs", "mod low;\n"),
            f("s/a/tests/help/low.rs", ""),
            f("s/root.rs", "#[cfg(any(test, feature = \"probe\"))]\npub mod probe;\n#[cfg(test)]\nmod both;\nmod gone;\n"),
            f("s/other.rs", "mod both;\n"),
            f("s/probe.rs", ""),
            f("s/both.rs", ""),
            f("s/a/inline.rs", ""),
            f("s/sys.rs", "#[cfg(all(test, unix))]\nmod low;\n"),
            f("s/sys/low.rs", ""),
        ];
        let only = |m: &[&str]| test_only_tree(&files, &m.iter().map(|x| x.to_string()).collect::<Vec<_>>()).into_iter().collect::<Vec<_>>();
        assert_eq!(only(&["#[cfg(test)]"]), ["s/a/tests.rs", "s/a/tests/help.rs", "s/a/tests/help/low.rs", "s/sys/low.rs"], "and all they declare");
        assert_eq!(only(&["#[cfg(test)]", "#[cfg(any(test, feature = \"probe\"))]"])[3], "s/probe.rs", "beside a named crate root");
        assert!(only(&[]).is_empty(), "no marker: every file ships");
    }
}
