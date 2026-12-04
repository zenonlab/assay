//! What every assay crate shares: the outcome of one test, and the ONLY code that reads and writes the
//! bench state (`<repository>/.git/assay/`). WARNING: a crate never opens a state file itself; it goes
//! through `State`, which writes atomically (temporary file, then rename), so a bench killed in the
//! middle of a write never leaves a half-written file.

use std::fs;
use std::io;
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

    pub fn path(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }

    /// Non-empty lines of `name`; a missing file has none.
    pub fn lines(&self, name: &str) -> Vec<String> {
        read_lines(&self.path(name))
    }

    /// Content of `name` without its final newline; missing or empty = `None`.
    pub fn read(&self, name: &str) -> Option<String> {
        let t = fs::read_to_string(self.path(name)).ok()?;
        let t = t.trim_end_matches(['\n', '\r']).to_string();
        (!t.is_empty()).then_some(t)
    }

    /// Replaces `name` with these lines, atomically.
    pub fn write_lines<S: AsRef<str>>(&self, name: &str, lines: &[S]) -> io::Result<()> {
        let mut t = String::new();
        for l in lines {
            t.push_str(l.as_ref());
            t.push('\n');
        }
        write_atomic(&self.path(name), &t)
    }

    pub fn write(&self, name: &str, text: &str) -> io::Result<()> {
        write_atomic(&self.path(name), &format!("{text}\n"))
    }

    pub fn exists(&self, name: &str) -> bool {
        self.path(name).exists()
    }

    /// Removes `name`; missing = nothing to do.
    pub fn remove(&self, name: &str) -> io::Result<()> {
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

    #[test]
    fn state_round_trips_and_tolerates_missing_files() {
        let d = std::env::temp_dir().join(format!("assay-state-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        let s = State::new(&d).unwrap();
        assert!(s.lines("queue").is_empty());
        assert_eq!(s.read("queue"), None);
        s.write_lines("queue", &["a", "b"]).unwrap();
        assert_eq!(s.lines("queue"), vec!["a", "b"]);
        fs::write(s.path("crlf"), "x\r\n\r\ny\r\n").unwrap();
        assert_eq!(s.lines("crlf"), vec!["x", "y"]);
        s.remove("queue").unwrap();
        s.remove("queue").unwrap();
        assert!(!s.exists("queue"));
        assert_eq!(key("t 12 13"), "t");
        let _ = fs::remove_dir_all(&d);
    }
}
