//! THE SHARED GATES of every project (`assay gates`, module `scan`), and assay's own, judged on every file of
//! the repository by `cargo test` (so every OS the tests run on judges them too).
//! - ENGLISH: no letter with a diacritic (the witness of another language; typographic symbols pass).
//! - NO MACHINE VALUE: no absolute path of a machine (drive letter, home directory, WSL mount).
//! - NO PERSONAL DATA (module `personal`, ported from the Node personal-data-guard): no real e-mail, no
//!   fleet IP, no account name, none of the maintainer's private list (`PERSONAL_DATA_GUARD_TERMS_FILE`, a
//!   JSON `{"terms": [...]}` kept OUTSIDE the repository; writing a term here would BE the leak).
//! - NO SECRET (module `secret`): no access token, no private key.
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

pub mod concurrency;
pub mod copied;
pub mod groupkill;
pub mod heavy;
pub mod netrest;
pub mod personal;
pub mod powershell;
pub mod scan;
pub mod secret;
pub mod size;
pub mod yieldwake;

/// Private terms found in `text` (whole words; case, diacritics and separators folded).
pub fn private_words<'a>(text: &str, terms: &'a [String]) -> Vec<&'a str> {
    personal::words_in(text, terms)
}

/// Reads the terms of `{"terms": ["a", "b"]}` without a JSON library: the strings of the `terms` array.
/// A file without a `"terms"` key is a LINE list: one term per line, blank lines and `#` comments skipped,
/// a byte-order mark ignored (the shape of a hand-kept list).
pub fn parse_terms(json: &str) -> Option<Vec<String>> {
    let Some(start) = json.find("\"terms\"") else {
        let lines = json.trim_start_matches('\u{feff}').lines().map(str::trim);
        return Some(lines.filter(|l| !l.is_empty() && !l.starts_with('#')).map(String::from).collect());
    };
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

/// The account a repository is published under: the owner segment of its `origin` URL
/// (`https://host/owner/name`, `git@host:owner/name`, `ssh://git@host/owner/name`). None when the URL has no
/// host-then-owner shape (a local path, an empty string).
pub fn publisher(url: &str) -> Option<String> {
    let url = url.trim();
    let rest = match url.find("://") {
        Some(i) => {
            let after = &url[i + 3..];
            &after[after.find('/')? + 1..]
        }
        None => {
            let colon = url.find(':')?;
            if !url[..colon].contains('@') {
                return None;
            }
            &url[colon + 1..]
        }
    };
    let owner = rest.split('/').next()?;
    if owner.is_empty() || !rest[owner.len()..].starts_with('/') {
        return None;
    }
    Some(owner.to_string())
}

/// The private list without the publishing account: that name is public BY CONSTRUCTION (it is in the URL every
/// clone carries), so judging it would refuse every file that names its own repository. Compared ignoring ASCII
/// case; every other term stays.
pub fn without_publisher(terms: Vec<String>, owner: Option<&str>) -> Vec<String> {
    match owner {
        Some(o) => terms.into_iter().filter(|t| !t.eq_ignore_ascii_case(o)).collect(),
        None => terms,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    #[test]
    fn publisher_reads_the_owner_of_every_url_shape() {
        assert_eq!(publisher("https://example.org/acme/tool.git").as_deref(), Some("acme"));
        assert_eq!(publisher("git@example.org:acme/tool.git").as_deref(), Some("acme"));
        assert_eq!(publisher("ssh://git@example.org/acme/tool").as_deref(), Some("acme"));
        assert_eq!(publisher("  https://example.org/acme/tool\n").as_deref(), Some("acme"));
        assert_eq!(publisher("/srv/git/tool.git"), None);
        assert_eq!(publisher("file:tool"), None);
        assert_eq!(publisher("https://example.org/acme"), None);
        assert_eq!(publisher("https://example.org"), None);
        assert_eq!(publisher(""), None);
    }

    #[test]
    fn parse_terms_reads_json_and_line_lists() {
        assert_eq!(parse_terms(r#"{"note": "x", "terms": ["a", "b\"c"]}"#), Some(vec!["a".to_string(), "b\"c".to_string()]));
        assert_eq!(parse_terms("\u{feff}# list\n alpha \n\n# more\nbeta\n"), Some(vec!["alpha".to_string(), "beta".to_string()]));
        assert_eq!(parse_terms("# only a comment\n"), Some(Vec::new()));
        assert_eq!(parse_terms(r#"{"terms": "no array"}"#), None);
    }

    #[test]
    fn without_publisher_drops_only_the_owner() {
        let terms = || vec!["Acme".to_string(), "secret".to_string()];
        assert_eq!(without_publisher(terms(), Some("acme")), vec!["secret".to_string()]);
        assert_eq!(without_publisher(terms(), Some("other")), terms());
        assert_eq!(without_publisher(terms(), None), terms());
    }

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
