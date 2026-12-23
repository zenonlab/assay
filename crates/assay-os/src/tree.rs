//! Which programs a run cut at its limit still held (C16): the process table read once, its tree walked.

use std::io::Read;
use std::process::{Command, Stdio};
use std::time::Duration;

/// Programs named at most: the deepest ones, the work itself rather than the shells around it.
const NAMED: usize = 3;
/// Characters kept of one command line.
const LINE_CHARS: usize = 160;

/// One line of the process table: number, parent's number, command line.
type Process = (u32, u32, String);

/// The table as `<pid> <parent> <command line>` lines; any other line is ignored.
fn table(text: &str) -> Vec<Process> {
    let number = |s: &str| -> Option<(u32, String)> {
        let s = s.trim_start();
        let end = s.find(char::is_whitespace)?;
        Some((s[..end].parse().ok()?, s[end..].trim().to_string()))
    };
    text.lines().filter_map(|l| number(l).and_then(|(pid, rest)| number(&rest).map(|(parent, line)| (pid, parent, line)))).collect()
}

/// The programs under `root` that started no other, deepest first, `NAMED` at most; `root` itself when it started
/// none (a shell becomes its one command). `asker` (the program that read the
/// table) is left out. A table whose parents loop ends all the same: a process is visited once.
fn deepest(all: &[Process], root: u32, asker: u32) -> Vec<String> {
    let mut children: std::collections::HashMap<u32, Vec<&Process>> = std::collections::HashMap::new();
    all.iter().filter(|p| p.0 != asker).for_each(|p| children.entry(p.1).or_default().push(p));
    let mut seen = std::collections::HashSet::from([root]);
    let (mut level, mut leaves) = (vec![root], Vec::new());
    while !level.is_empty() {
        let mut next = Vec::new();
        for p in level.iter().filter_map(|n| children.get(n)).flatten() {
            if seen.insert(p.0) {
                next.push(p.0);
                if !children.contains_key(&p.0) {
                    leaves.push(*p);
                }
            }
        }
        level = next;
    }
    if leaves.is_empty() {
        leaves.extend(all.iter().find(|p| p.0 == root));
    }
    leaves.iter().rev().take(NAMED).map(|p| p.2.chars().take(LINE_CHARS).collect()).collect()
}

/// The words that print the process table here.
fn reader() -> Command {
    if cfg!(windows) {
        let mut c = Command::new("powershell");
        c.args(["-NoProfile", "-NonInteractive", "-Command", "Get-CimInstance Win32_Process | ForEach-Object { \"$($_.ProcessId) $($_.ParentProcessId) $($_.Name) $($_.CommandLine)\" }"]);
        c
    } else {
        let mut c = Command::new("ps");
        // One `-o` per column: BSD reads all that follows a `=` as the column title.
        c.args(["-A", "-ww", "-o", "pid=", "-o", "ppid=", "-o", "args="]);
        c
    }
}

/// The table's reader is cut after this: naming a held program never delays the cut it explains without end.
const READ_LIMIT: Duration = Duration::from_secs(5);

/// The output of `c` and its number; `None` = not started, or still silent after `limit` (then stopped).
fn read_within(mut c: Command, limit: Duration) -> Option<(u32, String)> {
    let mut child = c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let (mut out, (done, said)) = (child.stdout.take()?, std::sync::mpsc::channel());
    std::thread::spawn(move || {
        let mut b = Vec::new();
        let _ = out.read_to_end(&mut b);
        let _ = done.send(b);
    });
    let read = said.recv_timeout(limit).ok();
    if read.is_none() {
        let _ = child.kill();
    }
    let _ = child.wait();
    read.map(|b| (child.id(), String::from_utf8_lossy(&b).into_owned()))
}

/// What the tree of `root` still ran, for the last line of a cut run; empty = the table could not be read in time.
pub(crate) fn still_running(root: u32) -> Vec<String> {
    read_within(reader(), READ_LIMIT).map(|(asker, text)| deepest(&table(&text), root, asker)).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Sabotages: the shells named instead of their work; another tree's program; the reader itself; a loop never ended.
    #[test]
    fn a_cut_run_names_the_deepest_programs_of_its_own_tree() {
        let t = "  10 1 sh -c build\n 11 10 cargo build -q\n12 11 rustc --crate-name a\n13 11 rustc --crate-name b\n14 10 ps -A\n20 1 other\n21 20 rustc --crate-name far\nnoise\n";
        assert_eq!(deepest(&table(t), 10, 14), ["rustc --crate-name b", "rustc --crate-name a"]);
        assert_eq!(deepest(&table(t), 13, 14), ["rustc --crate-name b"], "it started none: itself");
        assert_eq!(deepest(&table("3 2 a\n2 3 b\n"), 2, 0), ["b"], "a loop ends");
        let long = format!("5 4 {}\n6 4 x\n7 4 y\n8 4 z\n", "w".repeat(LINE_CHARS + 9));
        let named = deepest(&table(&long), 4, 0);
        assert_eq!(deepest(&table(t), 99, 0), Vec::<String>::new(), "gone already");
        assert_eq!((named.len(), named[0].as_str()), (NAMED, "z"));
        assert_eq!(deepest(&table(&long[..LINE_CHARS + 13]), 4, 0)[0].len(), LINE_CHARS);
    }

    /// Sabotages: a reader waited for without end; its answer dropped.
    #[test]
    fn a_silent_reader_is_cut_and_an_answer_kept() {
        let _s = crate::tests::serial();
        let silent = format!("assaysilent{}", std::process::id());
        let of = |win: &[&str], unix: &[&str]| {
            let w = if cfg!(windows) { win } else { unix };
            let mut c = Command::new(w[0]);
            c.args(&w[1..]);
            c
        };
        let start = std::time::Instant::now();
        assert_eq!(read_within(of(&["waitfor", "/t", "30", &silent], &["sleep", "30"]), Duration::from_millis(200)), None);
        assert!(start.elapsed() < Duration::from_secs(8), "cut late");
        let (_, said) = read_within(of(&["cmd", "/C", "echo held"], &["echo", "held"]), READ_LIMIT).unwrap();
        assert_eq!(said.trim(), "held");
    }
}
