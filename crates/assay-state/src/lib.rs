//! What every assay crate shares: the outcome of one test, and the ONLY code that reads and writes the
//! bench state (`<repository>/.git/assay/`). WARNING: a crate never opens a state file itself; it goes
//! through `State`, which writes atomically (temporary file, then rename), so a bench killed in the
//! middle of a write never leaves a half-written file.

use std::fs;
use std::io;
use std::borrow::Cow;
use std::path::{Path, PathBuf};

/// The verdict of ONE test. `Unknown` = the hardware it needs could not be reached: never counted
/// green, replayed later (contract C15).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Green,
    Red,
    Unknown,
}

/// One test played: its name, verdict, duration and the first red line it printed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outcome {
    pub test: String,
    pub verdict: Verdict,
    pub millis: u64,
    pub message: String,
}

/// The NAME of one state file. WARNING: only this crate builds one (private field), so a caller can never
/// write a state name by hand: two spellings of the same file (« queued » here, « queue » there) would be
/// two files, a silent divergence. A new state file = one constant in `name`, nowhere else. The one
/// open family: a step's marker, named after its step in `assay.conf`, built by `Name::step`, which
/// refuses a step that would overwrite a state file (a step called `queued` = the queue lost).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Name(Cow<'static, str>);

impl Name {
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The marker of step `step` (its last green fingerprint or tree).
    pub fn step(step: &str) -> Result<Name, String> {
        if step.is_empty() || step.contains(['/', '\\']) || step.starts_with('.') {
            return Err(format!("REFUSED: step name \"{step}\" is not a plain file name"));
        }
        if name::ALL.iter().any(|n| n.as_str() == step) {
            return Err(format!("REFUSED: step name \"{step}\" is a bench state file: rename the step"));
        }
        Ok(Name(Cow::Owned(step.to_string())))
    }
}

/// Every state file of a project, the CLOSED list (`.git/assay/<name>`).
pub mod name {
    use super::Name;
    use std::borrow::Cow;
    pub const BACKGROUND_PLAYED_TMP: Name = Name(Cow::Borrowed("background-played.tmp"));
    pub const BACKGROUND_JOURNAL: Name = Name(Cow::Borrowed("background.journal"));
    pub const BACKGROUND_LOCK: Name = Name(Cow::Borrowed("background.lock"));
    pub const BACKGROUND_LOG: Name = Name(Cow::Borrowed("background.log"));
    pub const BENCH_LOCK: Name = Name(Cow::Borrowed("bench.lock"));
    pub const BENCH_LOG: Name = Name(Cow::Borrowed("bench.log"));
    pub const BODY_LOG: Name = Name(Cow::Borrowed("body.log"));
    /// Held by a detached bench body for its whole life (C31): its holder is the bench `assay stop` ends.
    pub const BODY_LOCK: Name = Name(Cow::Borrowed("body.lock"));
    /// The run a detached body started, written under `BODY_LOCK` (C31).
    pub const BODY_PID: Name = Name(Cow::Borrowed("body.pid"));
    /// C13: each step's budget as last accepted, lines `<step> <ms> <proof>`: a higher budget needs a NEW proof.
    pub const BUDGETS: Name = Name(Cow::Borrowed("budgets"));
    pub const CHANGED_TMP: Name = Name(Cow::Borrowed("changed.tmp"));
    pub const DURATIONS: Name = Name(Cow::Borrowed("durations"));
    pub const FLAKY: Name = Name(Cow::Borrowed("flaky"));
    pub const FLAKY_JOURNAL: Name = Name(Cow::Borrowed("flaky.journal"));
    pub const FRONT: Name = Name(Cow::Borrowed("front"));
    /// C11: held by the foreground run while `front` is written: the kernel releases it if that run dies, so a
    /// `front` with this lock FREE is a dead bench's leftover, never a reason for the queue to yield.
    pub const FRONT_LOCK: Name = Name(Cow::Borrowed("front.lock"));
    pub const FULL: Name = Name(Cow::Borrowed("full"));
    pub const FULL_GREEN: Name = Name(Cow::Borrowed("full-green"));
    pub const FULL_MIXED: Name = Name(Cow::Borrowed("full-mixed"));
    pub const FULL_RUNNING: Name = Name(Cow::Borrowed("full-running"));
    pub const IDLE: Name = Name(Cow::Borrowed("idle"));
    pub const IDLE_LOCK: Name = Name(Cow::Borrowed("idle.lock"));
    pub const LAST_RUN: Name = Name(Cow::Borrowed("last-run"));
    /// C14: the base tree, then the identity of every mutant seen red against it (never replayed).
    pub const MUTATION_KILLED: Name = Name(Cow::Borrowed("mutation-killed"));
    pub const MUTATION_ORIGINAL: Name = Name(Cow::Borrowed("mutation-original"));
    /// Read by other tools too (a commit guard compares it to the commit: contract C14).
    pub const MUTATION_PROOF: Name = Name(Cow::Borrowed("mutation-proof"));
    pub const MUTATION_RUNNING: Name = Name(Cow::Borrowed("mutation-running"));
    /// C14: the folder the running mutant was written in (the bench's own copy, never the working folder).
    pub const MUTATION_WHERE: Name = Name(Cow::Borrowed("mutation-where"));
    /// C14: the bench's own copy where mutants play (a folder; its index beside it, `mutants.index`).
    pub const MUTANTS: Name = Name(Cow::Borrowed("mutants"));
    /// Inputs of `assay probe choose`, written by another bench to prove parity.
    /// `assay between` (C28): the probe seen after the last test, the "before" of the next one.
    pub const PROBE: Name = Name(Cow::Borrowed("probe"));
    pub const PRIORITY: Name = Name(Cow::Borrowed("priority"));
    pub const SELECTION: Name = Name(Cow::Borrowed("selection"));
    pub const TESTS: Name = Name(Cow::Borrowed("tests"));
    pub const PLAYED_TMP: Name = Name(Cow::Borrowed("played.tmp"));
    pub const QUEUED: Name = Name(Cow::Borrowed("queued"));
    pub const QUEUED_RED: Name = Name(Cow::Borrowed("queued-red"));
    pub const QUOTA: Name = Name(Cow::Borrowed("quota"));
    pub const RED_COMMIT: Name = Name(Cow::Borrowed("red-commit"));
    pub const RED_KEY: Name = Name(Cow::Borrowed("red-key"));
    pub const RED_KEYS: Name = Name(Cow::Borrowed("red-keys"));
    pub const REPAIRED: Name = Name(Cow::Borrowed("repaired"));
    /// C1 `marks test`: each test's own last green, lines `<step> <test> <tree>` (one per existing test).
    /// C30: the result store, one line per test keyed by the tree it judged (`assay_select::results_after`).
    pub const RESULTS: Name = Name(Cow::Borrowed("results"));
    pub const TEST_MARKS: Name = Name(Cow::Borrowed("test-marks"));
    pub const ALL: &[Name] = &[TEST_MARKS, RESULTS, BACKGROUND_PLAYED_TMP, BACKGROUND_JOURNAL, BACKGROUND_LOCK, BACKGROUND_LOG, BENCH_LOCK, BENCH_LOG, BODY_LOCK, BODY_LOG, BODY_PID, BUDGETS, CHANGED_TMP, DURATIONS, FLAKY, FLAKY_JOURNAL, FRONT, FRONT_LOCK, FULL, FULL_GREEN, FULL_MIXED, FULL_RUNNING, IDLE, IDLE_LOCK, LAST_RUN, MUTATION_KILLED, MUTATION_ORIGINAL, MUTATION_PROOF, MUTATION_RUNNING, MUTATION_WHERE, MUTANTS, PROBE, PRIORITY, SELECTION, TESTS, PLAYED_TMP, QUEUED, QUEUED_RED, QUOTA, RED_COMMIT, RED_KEY, RED_KEYS, REPAIRED];
}

/// A project's bench state directory. One file = one list of lines.
pub struct State {
    dir: PathBuf,
}

impl State {
    pub fn new(dir: impl Into<PathBuf>) -> io::Result<State> {
        let dir = dir.into();
        fs::create_dir_all(&dir)?;
        Ok(State { dir })
    }

    /// The state directory itself (what a throwaway git index is placed beside).
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn path(&self, name: Name) -> PathBuf {
        self.dir.join(name.as_str())
    }

    /// Non-empty lines of `name`; a missing file has none.
    pub fn lines(&self, name: Name) -> Vec<String> {
        read_lines(&self.path(name))
    }

    /// Content of `name` without its final newline; missing or empty = `None`.
    pub fn read(&self, name: Name) -> Option<String> {
        let t = fs::read_to_string(self.path(name)).ok()?;
        let t = t.trim_end_matches(['\n', '\r']).to_string();
        (!t.is_empty()).then_some(t)
    }

    /// Replaces `name` with these lines, atomically.
    pub fn write_lines<S: AsRef<str>>(&self, name: Name, lines: &[S]) -> io::Result<()> {
        let mut t = String::new();
        for l in lines {
            t.push_str(l.as_ref());
            t.push('\n');
        }
        write_atomic(&self.path(name), &t)
    }

    pub fn write(&self, name: Name, text: &str) -> io::Result<()> {
        write_atomic(&self.path(name), &format!("{text}\n"))
    }

    pub fn exists(&self, name: Name) -> bool {
        self.path(name).exists()
    }

    /// Removes `name`; missing = nothing to do.
    pub fn remove(&self, name: Name) -> io::Result<()> {
        match fs::remove_file(self.path(name)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }
}

/// Non-empty lines of a file, Windows line ends removed; missing = none.
pub fn read_lines(path: &Path) -> Vec<String> {
    fs::read_to_string(path)
        .map(|t| t.lines().map(|l| l.trim_end_matches('\r').to_string()).filter(|l| !l.is_empty()).collect())
        .unwrap_or_default()
}

/// Writes `text` to a sibling file, then renames it over `path`: never a half-written file.
pub fn write_atomic(path: &Path, text: &str) -> io::Result<()> {
    let tmp = path.with_extension("writing");
    fs::write(&tmp, text)?;
    fs::rename(&tmp, path)
}

/// First whitespace-separated field of a state line (the test name, by convention).
pub fn key(line: &str) -> &str {
    line.split_whitespace().next().unwrap_or("")
}

#[cfg(test)]
mod tests {
    use super::*;

    const QUEUE: Name = Name(Cow::Borrowed("queue"));
    const CRLF: Name = Name(Cow::Borrowed("crlf"));

    #[test]
    fn every_state_name_is_unique_and_a_plain_file_name() {
        let mut seen = std::collections::BTreeSet::new();
        for n in name::ALL {
            assert!(seen.insert(n.as_str()), "{} twice", n.as_str());
            assert!(!n.as_str().is_empty() && !n.as_str().contains(['/', '\\']), "{:?}", n);
        }
    }

    #[test]
    fn a_step_never_takes_a_state_file_name() {
        assert_eq!(Name::step("rust").unwrap().as_str(), "rust");
        for bad in ["queued", "durations", "mutation-proof", "", "a/b", ".hidden"] {
            assert!(Name::step(bad).is_err(), "{bad} accepted");
        }
    }

    #[test]
    fn state_round_trips_and_tolerates_missing_files() {
        let d = std::env::temp_dir().join(format!("assay-state-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        let s = State::new(&d).unwrap();
        assert!(s.lines(QUEUE).is_empty());
        assert_eq!(s.read(QUEUE), None);
        s.write_lines(QUEUE, &["a", "b"]).unwrap();
        assert_eq!(s.lines(QUEUE), vec!["a", "b"]);
        fs::write(s.path(CRLF), "x\r\n\r\ny\r\n").unwrap();
        assert_eq!(s.lines(CRLF), vec!["x", "y"]);
        s.remove(QUEUE).unwrap();
        s.remove(QUEUE).unwrap();
        assert!(!s.exists(QUEUE));
        assert_eq!(key("t 12 13"), "t");
        let _ = fs::remove_dir_all(&d);
    }
}
