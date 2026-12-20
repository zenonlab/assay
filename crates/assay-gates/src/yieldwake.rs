//! `yield-wake`: a Rust file that reads `asked_to_yield` must be woken by the door's ledger (`LedgerWake`, or a
//! wrapper named `wait_ledger_change`), never only look at a fixed turn. Paid 2026-12-20: `admit run` and forge
//! looked once a second, a more important job waited 568 ms for room it was owed.
//! WARNING: judged per FILE (the reader and its wake live together); comments never count, either way.
//! Known, declared: a file that wakes in one loop and polls in another passes (a finer judge needs a Rust parser).

/// Words that wake a reader on a ledger write (admit's type, and the wrapper a project may give it).
pub const WAKES: [&str; 2] = ["LedgerWake", "wait_ledger_change"];

/// Lines (1-based) that read `asked_to_yield` in a `.rs` file that never names a ledger wake; empty otherwise.
pub fn findings(path: &str, text: &str) -> Vec<usize> {
    if !path.ends_with(".rs") {
        return Vec::new();
    }
    let code: Vec<(usize, &str)> = text
        .lines()
        .enumerate()
        .map(|(i, l)| (i + 1, l.split("//").next().unwrap_or("")))
        .filter(|(_, l)| !l.trim().is_empty())
        .collect();
    if code.iter().any(|(_, l)| WAKES.iter().any(|w| l.contains(w))) {
        return Vec::new();
    }
    code.iter()
        .filter(|(_, l)| l.contains("asked_to_yield") && !l.contains("fn asked_to_yield"))
        .map(|(n, _)| *n)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reader_of_asked_to_yield_must_be_woken_by_the_ledger() {
        let poll = "loop {\n    if h.asked_to_yield().is_some() { break }\n    std::thread::sleep(every);\n}\n";
        assert_eq!(findings("src/main.rs", poll), vec![2], "a fixed-turn reader is red");
        let woken = format!("let wake = admit::LedgerWake::new();\n{poll}");
        assert!(findings("src/main.rs", &woken).is_empty(), "a reader woken by the ledger passes");
        let wrapped = format!("{poll}forge_os::TreeGuard::wait_ledger_change(every);\n");
        assert!(findings("src/main.rs", &wrapped).is_empty(), "the wrapper counts as the wake");
        let commented = format!("// LedgerWake is not used here\n{poll}");
        assert_eq!(findings("src/main.rs", &commented), vec![3], "a wake named in a comment wakes nothing");
        assert!(findings("src/lib.rs", "pub fn asked_to_yield(&self) -> Option<String> {\n").is_empty(), "the definition is no reader");
        assert!(findings("src/lib.rs", "/// read `Hold::asked_to_yield` each turn\n").is_empty(), "a doc comment is no reader");
        assert!(findings("README.md", poll).is_empty(), "only Rust sources are judged");
    }
}
