//! THE SHARED GATES of every project (`assay gates`, module `scan`), and assay's own, judged on every file of
//! the repository by `cargo test` (so every OS the tests run on judges them too).
//! - ENGLISH: no letter with a diacritic (the witness of another language; typographic symbols pass).
//! - NO MACHINE VALUE: no absolute path of a machine (drive letter, home directory, WSL mount).
//! - NO PERSONAL DATA (module `personal`, ported from the Node personal-data-guard): no real e-mail, no
//!   fleet IP, no account name, none of the maintainer's private list (`PERSONAL_DATA_GUARD_TERMS_FILE`, a
//!   JSON `{"terms": [...]}` kept OUTSIDE the repository; writing a term here would BE the leak).
//! - ZERO EXTERNAL CRATE (assay only): Cargo.lock holds workspace members only (no `source =` line).
//! WARNING: each detector is a pure function proven RED on a sample (tests below), and the scan proves it
//! read files (anti-vacuity floor): a gate that measures nothing never passes.

/// Line numbers (1-based) holding a letter with a diacritic.
pub fn foreign_letters(text: &str) -> Vec<usize> {
    let foreign = |c: char| c.is_alphabetic() && !c.is_ascii();
    text.lines().enumerate().filter(|(_, l)| l.chars().any(foreign)).map(|(i, _)| i + 1).collect()
}

/// Roots of a machine's user or mount directories (written without slashes so this file passes itself).
const HOME_ROOTS: [&str; 3] = ["home", "Users", "mnt"];

/// Line numbers holding an absolute machine path: a drive letter followed by a slash, or a home or
/// WSL-mount root (`HOME_ROOTS`).
pub fn machine_paths(text: &str) -> Vec<usize> {
    let drive = |l: &str| {
        let b = l.as_bytes();
        (0..b.len().saturating_sub(2)).any(|i| {
            b[i].is_ascii_alphabetic() && b[i + 1] == b':' && (b[i + 2] == b'\\' || b[i + 2] == b'/') && (i == 0 || !b[i - 1].is_ascii_alphanumeric())
        })
    };
    let home = |l: &str| HOME_ROOTS.iter().any(|d| l.contains(&format!("/{d}/")));
    text.lines().enumerate().filter(|(_, l)| drive(l) || home(l)).map(|(i, _)| i + 1).collect()
}

pub mod heavy;
pub mod personal;
pub mod scan;

/// Private terms found in `text` (whole words; case, diacritics and separators folded).
pub fn private_words<'a>(text: &str, terms: &'a [String]) -> Vec<&'a str> {
    personal::words_in(text, terms)
}

/// Reads the terms of `{"terms": ["a", "b"]}` without a JSON library: the strings of the `terms` array.
pub fn parse_terms(json: &str) -> Option<Vec<String>> {
    let start = json.find("\"terms\"")?;
    let rest = &json[start + 7..];
    let open = rest.find('[')?;
    let close = rest[open..].find(']')? + open;
    let mut out = Vec::new();
    let mut chars = rest[open + 1..close].chars();
    while let Some(c) = chars.next() {
        if c == '"' {
            let mut s = String::new();
            while let Some(c) = chars.next() {
                match c {
                    '\\' => s.extend(chars.next()),
                    '"' => break,
                    _ => s.push(c),
                }
            }
            out.push(s);
        }
    }
    Some(out)
}

/// External packages in a Cargo.lock: names of `[[package]]` blocks carrying a `source =` line.
pub fn external_crates(lock: &str) -> Vec<String> {
    lock.split("[[package]]")
        .filter(|b| b.lines().any(|l| l.trim_start().starts_with("source =")))
        .filter_map(|b| b.lines().find_map(|l| l.trim().strip_prefix("name = ")).map(|n| n.trim_matches('"').to_string()))
        .collect()
}

/// The assay.conf keys a source reads: the literal of every `text(`, `words(`, `number(`, `has(`,
/// `needs(`, `word(` call and of `opt(s, "...")`.
pub fn setting_keys(source: &str) -> Vec<String> {
    let mut keys: Vec<String> = Vec::new();
    for call in ["text(\"", "words(\"", "number(\"", "has(\"", "needs(\"", "word(\"", "opt(s, \""] {
        for (i, _) in source.match_indices(call) {
            let rest = &source[i + call.len()..];
            if let Some(end) = rest.find('"') {
                let k = &rest[..end];
                if !k.is_empty() && k.chars().all(|c| c.is_ascii_lowercase() || c == '-') && !keys.iter().any(|x| x == k) {
                    keys.push(k.to_string());
                }
            }
        }
    }
    keys.sort();
    keys
}

/// The keys a reference never names as `` `key` ``.
pub fn undocumented(keys: &[String], doc: &str) -> Vec<String> {
    keys.iter().filter(|k| !doc.contains(&format!("`{k}`"))).cloned().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    fn root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..")
    }

    fn report(what: &str, hits: Vec<String>) {
        assert!(hits.is_empty(), "{what}:\n{}", hits.join("\n"));
    }

    #[test]
    fn detectors_go_red_on_samples() {
        assert_eq!(foreign_letters("ok\nla clef est d\u{e9}j\u{e0} l\u{e0}\nok => fine"), vec![2]);
        let sample = format!("a\n{0}:\\cargo-target\n{0}:/x\n/{1}/u/x\nratio 30\nhttp://x", "R", "home");
        assert_eq!(machine_paths(&sample), vec![2, 3, 4]);
        let terms = vec!["Jane Doe".to_string(), "ab".to_string()];
        assert_eq!(private_words("by jane-doe, 2026", &terms), vec!["Jane Doe"]);
        assert!(private_words("janedoe ab", &terms).is_empty(), "whole words; too-short terms ignored");
        assert_eq!(parse_terms("{\"terms\": [\"a b\", \"c\\\"d\"]}"), Some(vec!["a b".into(), "c\"d".into()]));
        assert_eq!(external_crates("[[package]]\nname = \"x\"\nversion = \"1\"\n\n[[package]]\nname = \"serde\"\nsource = \"registry+https://x\"\n"), vec!["serde"]);
    }

    /// This repository judged by the SAME command every project runs (`assay gates`): English, no machine path,
    /// no e-mail, no fleet IP, no account name, no private word (list absent = generic mode, said on stderr;
    /// the commit hook refuses without it). An unreadable private list is exit 2, red here.
    #[test]
    fn the_repository_passes_its_own_gates() {
        let (_, files) = scan::tracked(&root()).expect("the gates cannot measure");
        assert!(files.len() >= 10, "anti-vacuity: only {} files read", files.len());
        let (code, lines) = scan::run(&root(), &|k| std::env::var(k).ok().filter(|v| !v.is_empty()));
        lines.iter().filter(|l| l.contains("NOT judged")).for_each(|l| eprintln!("{l}"));
        assert_eq!(code, 0, "{}", lines.join("\n"));
    }

    #[test]
    fn every_setting_is_documented() {
        assert_eq!(setting_keys("a.text(\"ratio\") s.words(\"x-y\") opt(s, \"red-word\") Ok(\"batch\")"), ["ratio", "red-word", "x-y"]);
        assert_eq!(undocumented(&["ratio".into(), "full".into()], "| `ratio` | x |"), ["full"]);
        let src = std::fs::read_to_string(root().join("crates/assay/src/settings.rs")).expect("settings.rs");
        let keys = setting_keys(&src);
        assert!(keys.len() >= 40, "anti-vacuity: only {} keys read from settings.rs", keys.len());
        let doc = std::fs::read_to_string(root().join("SETTINGS.md")).expect("SETTINGS.md");
        report("SETTING read by settings.rs but missing from SETTINGS.md", undocumented(&keys, &doc));
    }

    #[test]
    fn zero_external_crates() {
        let lock = std::fs::read_to_string(root().join("Cargo.lock")).expect("Cargo.lock");
        assert!(lock.contains("assay-state"), "anti-vacuity: Cargo.lock lists no member");
        report("EXTERNAL CRATE (write the code, never add a library)", external_crates(&lock));
    }
}
