//! `copied-code`: the copied blocks of the WHOLE repository (Rust, shell, PowerShell) are counted by `assay-copies` and
//! judged against ONE number, zero unless `.assay-gates` declares `copied-code . ceiling <copies> <reason>`; it only
//! goes down. Why: until 2026-12-30 one repository out of twelve was guarded, at 5 lines; the others held up to 84
//! copies nobody saw. A file kept as a copy on purpose is excused by type (`oracle`, `fixture`, `covered`).
//! WARNING: never raise the ceiling to pass: move the copied block to one place both callers use.
//! Not seen, said: the same rule rewritten with other words, or an expression shorter than `MIN_LINES`. A check on a
//! value repeated in one line is made impossible by its type: one function builds the value, nobody else can.

use assay_copies::{detect, Lang, Settings, Source};

/// The smallest block that counts as a copy. Below, idioms (an import list, a match arm) drown the real ones: one line
/// and 25 tokens finds 746 blocks in arch-config, three lines and 40 tokens 58.
pub const MIN_LINES: u32 = 3;
pub const MIN_TOKENS: usize = 40;

/// The path an exception writes for the number of the whole repository.
pub const WHOLE: &str = ".";

/// One copied block: (file, first line) of the copy, then of the place it copies.
pub type Block = ((String, u32), (String, u32));

/// Every copied block among `files`, in the order the detector meets them.
pub fn blocks<'a>(files: impl Iterator<Item = &'a (String, String)>) -> Vec<Block> {
    let sources: Vec<Source> = files.filter_map(|(p, t)| Lang::of(p).map(|lang| Source { name: p.clone(), lang, text: t.clone() })).collect();
    let at = |(i, first, _): (usize, u32, u32)| (sources[i].name.clone(), first);
    detect(&sources, &Settings { min_lines: MIN_LINES, min_tokens: MIN_TOKENS, jscpd_limits: false }).iter().map(|c| (at(c.a), at(c.b))).collect()
}

/// The number a ceiling declares: the first word of its reason, above zero (zero is the rule, it is not declared).
pub fn ceiling_of(reason: &str) -> Option<usize> {
    reason.split_whitespace().next().and_then(|w| w.parse().ok()).filter(|n| *n > 0)
}

/// The verdict on the repository: `None` = clean, `Some(text)` = the finding.
pub fn verdict(copies: usize, ceiling: Option<usize>) -> Option<String> {
    match ceiling.unwrap_or(0) {
        c if copies > c => Some(format!("{copies} copied blocks, over {c}: move the block to one place both callers use, never raise the ceiling")),
        c if copies == c => None,
        c if copies > 0 => Some(format!("{copies} copied blocks, under the ceiling {c}: lower it to {copies}")),
        _ => Some("no copied block left: remove the ceiling".into()),
    }
}

/// The blocks to show when the number is exceeded: those with a side in a `changed` file; all of them if none has one.
pub fn shown(all: &[Block], changed: &[String]) -> Vec<String> {
    let of_change = |b: &&Block| changed.iter().any(|c| *c == b.0 .0 || *c == b.1 .0);
    let near: Vec<&Block> = all.iter().filter(of_change).collect();
    let list = if near.is_empty() { all.iter().collect() } else { near };
    list.iter().map(|(a, b)| format!("  {}:{} copies {}:{}", a.0, a.1, b.0, b.1)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const BLOCK: &str = "fn area(w: u32, h: u32) -> u32 {\n    let side = w.saturating_mul(2);\n    let top = h.saturating_mul(3);\n    let sum = side.saturating_add(top);\n    sum.saturating_sub(w).saturating_add(h)\n}\n";

    fn file(name: &str, text: &str) -> (String, String) {
        (name.into(), text.into())
    }

    #[test]
    fn a_block_in_two_files_is_seen_and_a_language_it_cannot_read_is_not() {
        let two = [file("a.rs", BLOCK), file("b.rs", BLOCK), file("a.md", BLOCK), file("b.md", BLOCK)];
        let seen = blocks(two.iter());
        assert_eq!(seen.len(), 1);
        let mut names = [seen[0].0 .0.as_str(), seen[0].1 .0.as_str()];
        names.sort_unstable();
        assert_eq!(names, ["a.rs", "b.rs"]);
        assert!(blocks(two[..1].iter()).is_empty(), "alone: no copy");
    }

    /// Sabotage: jscpd's own limits, which skip the longest files, where copies hide.
    #[test]
    fn a_file_of_any_length_is_read() {
        let long = (0..1_200).map(|i| format!("// line {i}\n")).collect::<String>() + BLOCK;
        assert_eq!(blocks([file("a.rs", &long), file("b.rs", BLOCK)].iter()).len(), 1);
    }

    /// Sabotages: the files kept as copies on purpose shown instead of the others; the change of the folder not read.
    #[test]
    fn a_red_number_shows_the_blocks_of_the_change_and_never_an_excused_file() {
        let d = std::env::temp_dir().join(format!("assay-copied-shown-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("old")).unwrap();
        let other = BLOCK.replace("saturating", "wrapping").replace("area", "size");
        for (name, text) in [("old/a.rs", BLOCK), ("old/b.rs", BLOCK), ("c.rs", BLOCK), ("d.rs", BLOCK), ("e.rs", &other), ("f.rs", &other), (".assay-gates", "copied-code old/ fixture kept\n")] {
            std::fs::write(d.join(name), text).unwrap();
        }
        let git = |args: &[&str]| assert!(std::process::Command::new("git").arg("-C").arg(&d).args(["-c", "user.name=t", "-c", "user.email=t"]).args(args).status().unwrap().success());
        git(&["init", "-q"]);
        git(&["add", "-A"]);
        git(&["commit", "-q", "--no-gpg-sign", "-m", "t"]);
        std::fs::write(d.join("c.rs"), format!("{BLOCK}// changed\n")).unwrap();
        let (code, notes) = crate::scan::run_only(&d, &|_| None, &["copied-code"]);
        let _ = std::fs::remove_dir_all(&d);
        let shown: Vec<&String> = notes.iter().filter(|n| n.contains(" copies ")).collect();
        assert_eq!((code, shown.len()), (1, 1), "{notes:?}");
        assert!(shown[0].contains("c.rs:") && shown[0].contains("d.rs:"), "{notes:?}");
    }

    #[test]
    fn the_number_only_goes_down() {
        assert_eq!(verdict(0, None), None);
        assert!(verdict(1, None).unwrap().contains("over 0"));
        assert_eq!(verdict(7, Some(7)), None);
        assert!(verdict(8, Some(7)).unwrap().contains("never raise"));
        assert!(verdict(6, Some(7)).unwrap().contains("lower it to 6"));
        assert!(verdict(0, Some(7)).unwrap().contains("remove the ceiling"));
        assert_eq!((ceiling_of("12 to extract"), ceiling_of("0 none"), ceiling_of("many")), (Some(12), None, None));
    }

    #[test]
    fn the_blocks_of_the_change_are_shown_first_and_all_when_the_change_has_none() {
        let b = |x: &str, y: &str| ((x.to_string(), 1), (y.to_string(), 9));
        let all = [b("a.rs", "b.rs"), b("c.rs", "d.rs"), b("e.rs", "a.rs")];
        assert_eq!(shown(&all, &["a.rs".into()]), ["  a.rs:1 copies b.rs:9", "  e.rs:1 copies a.rs:9"]);
        assert_eq!(shown(&all, &["z.rs".into()]).len(), 3);
    }
}
