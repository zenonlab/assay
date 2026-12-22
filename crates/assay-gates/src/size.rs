//! `file-size`: a code file holds at most `MAX_CODE_LINES` lines. A file already above it is declared in
//! `.assay-gates` as `file-size <path> ceiling <lines> <reason>` and judged against THAT number, which only goes
//! down: above it = red (`over`), below it = red until the ceiling is lowered to the file (`lower`), the file back
//! under the limit = the ceiling is dead. Why: a file nobody bounds only grows (assay `main.rs` reached 2,929 lines,
//! one module per command was never written), and a big file hides its decisions from the mutation.
//! WARNING: never raise a ceiling to pass: split the file. The ratchet is the point.

/// Lines a code file may hold before it must be split (whole file, its tests included: a reader reads it whole).
pub const MAX_CODE_LINES: usize = 800;

/// Extensions of written code (closed list): data, docs and generated files are not bounded here.
pub const CODE_EXTENSIONS: [&str; 17] = ["rs", "sh", "ps1", "psm1", "js", "mjs", "cjs", "ts", "tsx", "jsx", "py", "slint", "lua", "go", "c", "h", "cpp"];

/// Is `path` written code (by its extension)?
pub fn is_code(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => CODE_EXTENSIONS.contains(&ext),
        _ => false,
    }
}

/// The ceiling an exception reason declares: its first word, a whole number above the limit.
pub fn ceiling_of(reason: &str) -> Option<usize> {
    reason.split_whitespace().next().and_then(|w| w.parse().ok()).filter(|n| *n > MAX_CODE_LINES)
}

/// The verdict on one file: `None` = clean, `Some(text)` = the finding. `ceiling` = its declared ceiling, if any.
pub fn verdict(lines: usize, ceiling: Option<usize>) -> Option<String> {
    match ceiling {
        None if lines > MAX_CODE_LINES => Some(format!("{lines} lines, over {MAX_CODE_LINES}: split it")),
        None => None,
        Some(c) if lines > c => Some(format!("{lines} lines, over its ceiling {c}: split it, never raise the ceiling")),
        Some(c) if lines > MAX_CODE_LINES && lines < c => Some(format!("{lines} lines, under its ceiling {c}: lower the ceiling to {lines}")),
        Some(_) if lines <= MAX_CODE_LINES => Some(format!("{lines} lines, back under {MAX_CODE_LINES}: remove its ceiling")),
        Some(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_code_file_over_the_limit_is_red_and_a_ceiling_only_goes_down() {
        let m = MAX_CODE_LINES;
        assert_eq!(verdict(m, None), None, "at the limit: clean");
        assert!(verdict(m + 1, None).unwrap().contains("split it"), "one line over, undeclared: red");
        assert_eq!(verdict(1000, Some(1000)), None, "at its ceiling: clean");
        assert!(verdict(1001, Some(1000)).unwrap().contains("never raise"), "over its ceiling: red");
        assert!(verdict(999, Some(1000)).unwrap().contains("lower the ceiling to 999"), "under it: the ratchet asks to lower");
        assert!(verdict(m, Some(1000)).unwrap().contains("remove its ceiling"), "back under the limit: dead ceiling");
        assert_eq!(ceiling_of("1200 one module per command is open"), Some(1200));
        assert_eq!(ceiling_of(&format!("{m} at the limit is no ceiling")), None);
        assert_eq!(ceiling_of("many lines"), None);
        assert!(is_code("crates/assay/src/main.rs") && is_code("tests/vm/01-x.sh") && is_code("ui.slint"));
        assert!(!is_code("README.md") && !is_code("data/emojis.txt") && !is_code(".rs") && !is_code("Makefile"));
    }
}
