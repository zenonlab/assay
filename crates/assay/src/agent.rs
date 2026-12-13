//! `assay agent <pre|post|post-failure|stop|start> [--harness <name>]`: the I/O shell of the coding-agent
//! hooks (CONTRACT C24). It reads ONE hook payload on stdin and prints the harness's answer; every decision
//! is in `assay-agent` (pure), every system fact in `assay-os` / `assay-git`.
//! WARNING: FAIL-OPEN, always exit 0: a bug of OURS must never block an agent's tool call (a hook that
//! blocks by accident gets switched off, with everything it protected). Exit 2 is a refusal for several
//! harnesses: never returned here; a refusal is the harness's own JSON answer (`harnesses.txt`).
//! State (per user, never per repository): `assay_os::user_state_dir()/agent/`, every file bounded.

use assay_agent::report::Report;
use assay_agent::week;
use assay_agent::{Ledger, answer, harnesses, refusal, signature, test_paths};
use assay_json::Value;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

/// Waiting test runs (started, verdict not read yet): the newest kept (space is declared).
const PENDING_MAX: usize = 50;
/// Transcript bytes read per Stop at most: a 2 GB transcript is caught up over several turns.
const REPORT_CHUNK: u64 = 64 << 20;
/// Session reports kept, the newest.
const REPORTS_MAX: usize = 30;
/// Causes shown in a report.
const CAUSES: usize = 8;

fn state() -> Option<PathBuf> {
    let d = assay_os::user_state_dir()?.join("agent");
    std::fs::create_dir_all(&d).ok()?;
    Some(d)
}

fn safe(id: &str) -> String {
    id.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').take(80).collect()
}

/// The key of a test run: its verdict-rendering part + the exact state of each folder it runs in.
fn key(command: &str, cwd: &str) -> String {
    let mut dirs = test_paths(command, &assay_os::home());
    if dirs.is_empty() {
        dirs.push(cwd.to_string());
    }
    let states: Vec<String> = dirs.iter().map(|d| format!("{d}={}", assay_git::state_key(Path::new(d)).unwrap_or_else(|| "none".into()))).collect();
    format!("{} @ {}", signature(command), states.join(" "))
}

fn now_text() -> String {
    let s = assay_os::now();
    let r = s % 86_400;
    format!("{} {:02}:{:02} UTC", week::civil((s / 86_400) as i64), r / 3600, r % 3600 / 60)
}

fn with_lock<T>(dir: &Path, f: impl FnOnce() -> T) -> Option<T> {
    let _l = assay_os::lock(&dir.join("lock")).ok()?;
    Some(f())
}

/// Pending runs: `id \t key \t command` lines.
fn pending_take(dir: &Path, id: &str) -> Option<(String, String)> {
    let p = dir.join("pending.tsv");
    let text = std::fs::read_to_string(&p).unwrap_or_default();
    let mut found = None;
    let rest: String = text
        .lines()
        .filter(|l| {
            let mut f = l.splitn(3, '\t');
            if f.next() == Some(id) {
                found = Some((f.next().unwrap_or("").to_string(), f.next().unwrap_or("").to_string()));
                false
            } else {
                true
            }
        })
        .map(|l| format!("{l}\n"))
        .collect();
    let _ = std::fs::write(&p, rest);
    found
}

fn pending_put(dir: &Path, id: &str, key: &str, command: &str) {
    let p = dir.join("pending.tsv");
    let mut lines: Vec<String> = std::fs::read_to_string(&p).unwrap_or_default().lines().filter(|l| !l.starts_with(&format!("{id}\t"))).map(String::from).collect();
    lines.push(format!("{id}\t{key}\t{}", command.replace(['\t', '\n', '\r'], " ")));
    let n = lines.len();
    if n > PENDING_MAX {
        lines.drain(..n - PENDING_MAX);
    }
    let _ = std::fs::write(&p, lines.iter().map(|l| format!("{l}\n")).collect::<String>());
}

/// The id pairing a `pre` with its `post`: the harness's tool-call id, else the command itself.
fn call_id(v: &Value, command: &str) -> String {
    v.str_at("tool_use_id").map(String::from).unwrap_or_else(|| format!("cmd-{:016x}", fnv(command)))
}

fn fnv(s: &str) -> u64 {
    s.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3))
}

/// The scripts a command runs, read (one level; relative to the call's folder). Unreadable = skipped.
fn scripts_read(command: &str, cwd: &str) -> Vec<(String, String)> {
    assay_gates::heavy::scripts_named(command)
        .into_iter()
        .filter_map(|s| {
            let p = Path::new(&s);
            let p = if p.is_absolute() { p.to_path_buf() } else { Path::new(cwd).join(p) };
            std::fs::read_to_string(&p).ok().map(|t| (s, t))
        })
        .collect()
}

fn pre(v: &Value, harness: &str) -> Option<String> {
    let command = v.get("tool_input")?.str_at("command")?.to_string();
    // 🛑 MEMORY DOOR FIRST (07/12/2026: a fake PC installation started by hand outside admit froze the PC): a heavy
    //    program in the command or in a script it runs is refused, whatever the command is.
    let powershell = v.str_at("tool_name").is_some_and(|t| t.eq_ignore_ascii_case("PowerShell"));
    let cwd = v.str_at("cwd").unwrap_or(".");
    if let Some(why) = assay_gates::heavy::command_refusal(&command, powershell, &scripts_read(&command, cwd)) {
        return answer(harness, "deny", &why);
    }
    if !assay_agent::is_test(&command) {
        return None;
    }
    let dir = state()?;
    let k = key(&command, v.str_at("cwd").unwrap_or("."));
    let ledger = Ledger::read(&std::fs::read_to_string(dir.join("green.tsv")).unwrap_or_default());
    if let Some(why) = refusal(&command, &k, &ledger) {
        return answer(harness, "deny", &why);
    }
    with_lock(&dir, || pending_put(&dir, &call_id(v, &command), &k, &command));
    None
}

fn post(v: &Value, failed: bool) -> Option<String> {
    let command = v.get("tool_input")?.str_at("command")?.to_string();
    if !assay_agent::is_test(&command) {
        return None;
    }
    let dir = state()?;
    let id = call_id(v, &command);
    with_lock(&dir, || {
        let (k, _) = pending_take(&dir, &id)?;
        let out = v.get("tool_response").map(Value::all_text).unwrap_or_default();
        // A verdict seen in part (`| head`) is never green: its red may be in the part cut away.
        if !assay_agent::records_green(failed, &command, &out) {
            return None;
        }
        let p = dir.join("green.tsv");
        let mut ledger = Ledger::read(&std::fs::read_to_string(&p).unwrap_or_default());
        ledger.add(&k, &now_text(), &command);
        std::fs::write(&p, ledger.write()).ok()
    });
    None
}

/// End of a turn: the session report, then heavy development work still held through the memory door.
fn stop(v: &Value, harness: &str) -> Option<String> {
    let _ = report(v);
    if v.is_true("stop_hook_active") {
        // The agent is already answering a Stop refusal: never a loop.
        return None;
    }
    forgotten_work(v, harness)
}

/// `admit jobs --below 2` (the door's own list: development work, never what the human waits for). admit
/// absent or silent = nothing said. Each job (by name) is said once while it keeps running (`<sid>.said`).
fn forgotten_work(v: &Value, harness: &str) -> Option<String> {
    let sid = safe(v.str_at("session_id")?);
    let out = std::process::Command::new("admit").args(["jobs", "--below", "2"]).output().ok().filter(|o| o.status.success())?;
    let dir = state()?.join("reports");
    std::fs::create_dir_all(&dir).ok()?;
    let said_path = dir.join(format!("{sid}.said"));
    // One name per line (a name holds spaces); only what runs NOW is kept, so the file stays bounded by the door.
    let said: Vec<String> = std::fs::read_to_string(&said_path).unwrap_or_default().lines().map(String::from).collect();
    let (running, msg) = assay_agent::forgotten(&String::from_utf8_lossy(&out.stdout), &said);
    std::fs::write(&said_path, running.join("\n")).ok()?;
    answer(harness, "block-stop", &msg?)
}

/// Reads the transcript from where the last Stop left it, at most `REPORT_CHUNK` bytes, whole lines only.
fn report(v: &Value) -> Option<String> {
    let sid = safe(v.str_at("session_id")?);
    let transcript = PathBuf::from(v.str_at("transcript_path")?);
    let dir = state()?.join("reports");
    std::fs::create_dir_all(&dir).ok()?;
    let saved = dir.join(format!("{sid}.state"));
    let text = std::fs::read_to_string(&saved).unwrap_or_default();
    let (head, body) = text.split_once('\n').unwrap_or(("", ""));
    let mut f = std::fs::File::open(&transcript).ok()?;
    let size = f.metadata().ok()?.len();
    let (mut offset, mut report, mut partial) = match head.split_once(' ') {
        Some((o, p)) => (o.parse::<u64>().unwrap_or(0), Report::from_json(body), p.to_string()),
        None if size > REPORT_CHUNK => (size - REPORT_CHUNK, Report::default(), format!("read from byte {}: the start of the session is missing", size - REPORT_CHUNK)),
        None => (0, Report::default(), "whole".into()),
    };
    if offset > size {
        (offset, report, partial) = (0, Report::default(), "whole".into());
    }
    f.seek(SeekFrom::Start(offset)).ok()?;
    let mut buf = Vec::new();
    f.take(REPORT_CHUNK).read_to_end(&mut buf).ok()?;
    let mut lines: &[u8] = &buf;
    if offset > 0 && partial != "whole" && head.is_empty() {
        // A first read in the middle of a line: skip to the next whole line.
        let start = lines.iter().position(|b| *b == b'\n').map(|i| i + 1).unwrap_or(lines.len());
        lines = &lines[start..];
        offset += start as u64;
    }
    let end = lines.iter().rposition(|b| *b == b'\n').map(|i| i + 1).unwrap_or(0);
    let before = week::refusals(&report.failures);
    for l in lines[..end].split(|b| *b == b'\n') {
        report.line(&String::from_utf8_lossy(l));
    }
    // The week's refusals, every session of this machine: what this turn added (`week.rs`).
    let grew = week::deltas(&before, &week::refusals(&report.failures));
    let wp = dir.join("week.tsv");
    let this_week = week::week_of(assay_os::now());
    let week_line = with_lock(&dir, || {
        let ledger = std::fs::read_to_string(&wp).unwrap_or_default();
        let ledger = if grew.is_empty() { ledger } else { week::add(&ledger, &this_week, &grew) };
        if !grew.is_empty() {
            let _ = std::fs::write(&wp, &ledger);
        }
        week::text(&ledger, &this_week)
    })
    .unwrap_or_default();
    offset += end as u64;
    std::fs::write(&saved, format!("{offset} {partial}\n{}", report.to_json())).ok()?;
    let say = if partial == "whole" { String::new() } else { format!(" ({partial})") };
    // Lost-time ratchet, ONE file for every session of this machine (only goes down: `assay_agent::ratchet`).
    let rp = dir.join("ratchet");
    let before = std::fs::read_to_string(&rp).ok().and_then(|t| t.trim().parse::<u64>().ok());
    let (after, line) = assay_agent::ratchet(before, report.lost_permille(), report.tool_ms);
    if after != before {
        std::fs::write(&rp, format!("{}\n", after.unwrap_or_default())).ok()?;
    }
    std::fs::write(dir.join(format!("{sid}.txt")), format!("Session {sid}{say}\n{}\n{line}\nContext windows of this session (tokens: the harness's count):\n{}\n{week_line}\n", report.text(CAUSES), report.window.text())).ok()?;
    prune(&dir);
    None
}

/// The newest `REPORTS_MAX` sessions are kept, by write time.
fn prune(dir: &Path) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut states: Vec<(std::time::SystemTime, PathBuf)> = rd.flatten().filter(|e| e.path().extension().is_some_and(|x| x == "state")).filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path()))).collect();
    states.sort();
    let n = states.len();
    for (_, p) in states.into_iter().take(n.saturating_sub(REPORTS_MAX)) {
        let _ = std::fs::remove_file(p.with_extension("txt"));
        let _ = std::fs::remove_file(p.with_extension("said"));
        let _ = std::fs::remove_file(p);
    }
}

fn start(v: &Value, harness: &str) -> Option<String> {
    let sid = safe(v.str_at("session_id")?);
    let text = std::fs::read_to_string(state()?.join("reports").join(format!("{sid}.txt"))).ok()?;
    answer(harness, "context", &format!("Where this session lost its time (measured by `assay agent`):\n{text}The costliest cause first: do not repeat it."))
}

pub fn agent(args: &[String]) -> i32 {
    let event = args.first().map(String::as_str).unwrap_or("");
    let harness = args.iter().position(|a| a == "--harness").and_then(|i| args.get(i + 1)).map(String::as_str).unwrap_or("claude");
    if !harnesses().iter().any(|h| h == harness) || !matches!(event, "pre" | "post" | "post-failure" | "stop" | "start") {
        // A wiring mistake is said on stderr (the harness shows it), and still never blocks.
        eprintln!("assay agent: usage `assay agent <pre|post|post-failure|stop|start> [--harness {}]`", harnesses().join("|"));
        return 0;
    }
    let mut input = String::new();
    if std::io::stdin().read_to_string(&mut input).is_err() {
        return 0;
    }
    // An input that cannot be read is SAID (the harness shows stderr), never a silent allow: a judge that reads nothing
    // judges nothing (a Windows console's byte order mark let every job through, measured).
    let v = match assay_json::parse(&input) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("assay agent {event}: payload not read ({e}): nothing judged");
            return 0;
        }
    };
    let out = match event {
        "pre" => pre(&v, harness),
        "post" => post(&v, false),
        "post-failure" => post(&v, true),
        "stop" => stop(&v, harness),
        _ => start(&v, harness),
    };
    if let Some(o) = out {
        println!("{o}");
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Sabotage: a session id taken as a FILE NAME of the state folder. A slash or a dot kept = a path that leaves it.
    #[test]
    fn a_session_id_keeps_only_name_characters() {
        assert_eq!(safe("ab-c_9/../x:y"), "ab-c_9xy");
        assert_eq!(safe(&"z".repeat(200)).len(), 80, "bounded");
    }
}
