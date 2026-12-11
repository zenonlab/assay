//! What a coding agent does with its shell, judged (CONTRACT C24). PURE: no file, no process, no clock.
//! The I/O shell is `assay-agent-hook`; the forms a command can take are DATA (`verdicts.txt`).
//!
//! Why it exists: the costliest waste of an agent is its own method, not its tools: the same test run
//! again on unchanged code, a heavy job left running after its proof. A rule an agent can recite and still
//! break is stopped only by a hook that refuses.
//! - `is_test`, `signature`, `test_paths`: what a command is, and the part that renders a verdict.
//! - `green_output`: the output says green (in doubt: NOT green, so never a refusal of a useful run).
//! - `Ledger`: the green runs, keyed by signature + exact state of the folders the test runs in.

#![forbid(unsafe_code)]

pub mod report;
pub mod window;
pub mod week;

const VERDICTS: &str = include_str!("../verdicts.txt");
const HARNESSES: &str = include_str!("../harnesses.txt");

/// The harness's answer of kind `answer` (`deny`, `context`) carrying `text`, as its hook must print it;
/// `None` when that harness has no such answer declared (then the hook prints nothing: declared, not silent).
pub fn answer(harness: &str, answer: &str, text: &str) -> Option<String> {
    HARNESSES.lines().filter(|l| !l.starts_with('#')).find_map(|l| {
        let mut p = l.splitn(3, ' ');
        (p.next()? == harness && p.next()? == answer).then(|| p.next().unwrap_or("").replace("%TEXT%", &assay_json::quote(text)))
    })
}

/// A session counts for the lost-time ratchet only past this much tool time: a short window proves nothing.
pub const RATCHET_MIN_TOOL_MS: u64 = 60 * 60_000;

/// LOST-TIME RATCHET (C24): the lowest lost share, in per mille of tool time, that a session reached over at least
/// `RATCHET_MIN_TOOL_MS`. It ONLY goes down. Returns the new ratchet and the line said with the report: a share above
/// the ratchet is a regression of method, named against the best session ever measured.
pub fn ratchet(previous: Option<u64>, permille: u64, tool_ms: u64) -> (Option<u64>, String) {
    let pct = |p: u64| format!("{}.{} %", p / 10, p % 10);
    if tool_ms < RATCHET_MIN_TOOL_MS {
        let r = previous.map(|r| format!(", ratchet {}", pct(r))).unwrap_or_default();
        return (previous, format!("lost share {} (window under {} min of tools: not judged{r})", pct(permille), RATCHET_MIN_TOOL_MS / 60_000));
    }
    match previous {
        Some(r) if permille > r => (previous, format!("LOST SHARE ABOVE ITS RATCHET: {} against {} (best session): remove the costliest cause first", pct(permille), pct(r))),
        _ => (Some(permille), format!("lost share {}, ratchet now {}", pct(permille), pct(permille))),
    }
}

/// Heavy development work still held when the agent stops its turn: `admit jobs --below 2` lines
/// (`<pid>\t<priority>\t<yields>\t<age s>\t<name>`). A job is known by its NAME, never its pid: a mutation
/// campaign rebuilds the same project under a new pid per mutant, and a pid key announced it at EVERY turn end
/// (8 turns in a row, measured 2026-12-11), noise an agent learns to ignore. Returns the names to remember (every
/// name running now: a name absent at a stop is forgotten, so a later build of it is said again) and the
/// message, `None` when nothing new runs (a bench VM kept on with its reason is not nagged every turn).
pub fn forgotten(jobs: &str, said: &[String]) -> (Vec<String>, Option<String>) {
    let mut running: Vec<String> = vec![];
    let mut lines = vec![];
    for l in jobs.lines() {
        let f: Vec<&str> = l.splitn(5, '\t').collect();
        let (Some(pid), Some(name)) = (f.first().and_then(|p| p.parse::<u32>().ok()), f.get(4)) else { continue };
        let name = name.trim().to_string();
        if running.contains(&name) {
            continue;
        }
        running.push(name.clone());
        if said.contains(&name) {
            continue;
        }
        let age = f.get(3).and_then(|a| a.parse::<u64>().ok()).map_or(String::new(), |a| format!(", running for {} min", a / 60));
        lines.push(format!("- {name} (pid {pid}, priority {}{age})", f.get(1).unwrap_or(&"?")));
    }
    if lines.is_empty() {
        return (running, None);
    }
    let msg = format!(
        "HEAVY WORK STILL RUNNING at the end of your turn (development work holding memory through the door):\n{}\n\
         If its proof is done, stop it now; if it must stay on, say why in one line. Said once while it keeps running.",
        lines.join("\n")
    );
    (running, Some(msg))
}

/// The harnesses declared in `harnesses.txt`.
pub fn harnesses() -> Vec<String> {
    let mut h: Vec<String> = HARNESSES.lines().filter(|l| !l.starts_with('#') && !l.trim().is_empty()).filter_map(|l| l.split(' ').next().map(String::from)).collect();
    h.dedup();
    h
}

/// Typed replays: what changed OUTSIDE the folders a test runs in. Written `#replay:<kind>` in the command.
/// WARNING: a closed list; a free reason is refused (an exception nobody can judge is a hole).
pub const REPLAYS: [(&str, &str); 3] = [
    ("binary", "a program the test reads (outside the repository) was rebuilt or reinstalled"),
    ("machine", "the machine state the test reads changed (VM, service, disk)"),
    ("timing", "the test MEASURES a duration: repeating it is the measurement"),
];
/// The ledger keeps the newest green runs only (space is declared: about 60 KB).
pub const LEDGER_MAX: usize = 300;

struct Forms {
    words: Vec<Vec<String>>,
    files: Vec<String>,
    reads: Vec<String>,
    reds: Vec<String>,
    exits: Vec<String>,
    wraps: Vec<String>,
    cuts: Vec<String>,
}

fn forms() -> Forms {
    let mut f = Forms { words: vec![], files: vec![], reads: vec![], reds: vec![], exits: vec![], wraps: vec![], cuts: vec![] };
    for line in VERDICTS.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        let (kind, rest) = line.split_once(' ').unwrap_or((line, ""));
        match kind {
            "words" => f.words.push(rest.split_whitespace().map(str::to_lowercase).collect()),
            "file" => f.files.push(rest.to_lowercase()),
            "read" => f.reads.push(rest.to_lowercase()),
            "red" => f.reds.push(rest.to_lowercase()),
            "exit" => f.exits.push(rest.to_lowercase()),
            "wrap" => f.wraps.push(rest.to_lowercase()),
            "cut" => f.cuts.push(rest.to_lowercase()),
            // WARNING: an unknown kind is a broken list, refused by the test `the_list_reads_whole`.
            _ => {}
        }
    }
    f
}

/// Lines of `verdicts.txt` whose kind is unknown (the list must read whole).
pub fn unknown_lines() -> Vec<String> {
    VERDICTS
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter(|l| !matches!(l.split(' ').next(), Some("words" | "file" | "read" | "red" | "exit" | "wrap" | "cut")))
        .map(String::from)
        .collect()
}

fn unquote(t: &str) -> &str {
    t.trim_matches(|c| c == '\'' || c == '"' || c == '`' || c == '(' || c == ')')
}

/// The last path segment of a token, lowercase, `.exe` dropped.
fn base(t: &str) -> String {
    let t = unquote(t);
    let b = t.rsplit(['/', '\\']).next().unwrap_or(t).to_lowercase();
    b.strip_suffix(".exe").map(String::from).unwrap_or(b)
}

fn glob(pattern: &str, name: &str) -> bool {
    match pattern.split_once('*') {
        Some((a, b)) => name.len() >= a.len() + b.len() && name.starts_with(a) && name.ends_with(b),
        None => pattern == name,
    }
}

/// The pieces of a command line: cut on `;`, `&&`, `||`, `|` and new lines. A naive cut (quotes are not
/// honoured): a badly cut piece only gives another key (a run allowed), never a wrongful refusal.
fn pieces(command: &str) -> Vec<&str> {
    let mut out = vec![];
    let b = command.as_bytes();
    let (mut start, mut i) = (0, 0);
    while i < b.len() {
        let cut = match b[i] {
            b';' | b'\n' => 1,
            b'&' | b'|' if i + 1 < b.len() && b[i + 1] == b[i] => 2,
            b'|' => 1,
            _ => 0,
        };
        if cut > 0 {
            out.push(&command[start..i]);
            i += cut;
            start = i;
        } else {
            i += 1;
        }
    }
    out.push(&command[start..]);
    out
}

/// A piece that only reads: its first word is a `read` word and no `-i` / `--in-place` makes it write.
fn reads_only(f: &Forms, piece: &str) -> bool {
    let toks: Vec<&str> = piece.split_whitespace().collect();
    toks.first().is_some_and(|t| f.reads.contains(&base(t))) && !toks.iter().any(|t| t.starts_with("-i") || *t == "--in-place")
}

fn piece_is_test(f: &Forms, piece: &str) -> bool {
    let toks: Vec<&str> = piece.split_whitespace().collect();
    if reads_only(f, piece) {
        return false;
    }
    let bases: Vec<String> = toks.iter().map(|t| base(t)).collect();
    f.words.iter().any(|w| bases.windows(w.len()).any(|win| win == w.as_slice()))
        || bases.iter().any(|b| f.files.iter().any(|g| glob(g, b)))
}

/// The test's output reached the agent only in PART: a `cut` word (`head`, `tail`, `grep`…) starts a piece AFTER
/// the first test piece. Such a run is never recorded green: its red may be in what was cut away (2026-12-10: a
/// `| head -12` kept twelve lines of noise, the ROUGE lines after them were never read, the run counted green and
/// the next real run was refused). A cut before the test, or a redirection to a file, shows the whole verdict.
pub fn output_cut(command: &str) -> bool {
    let f = forms();
    let p = pieces(command);
    let Some(first) = p.iter().position(|x| piece_is_test(&f, x)) else { return false };
    p[first + 1..].iter().any(|x| x.split_whitespace().next().is_some_and(|w| f.cuts.contains(&base(w))))
}

/// Does this command run something that renders a verdict on code?
pub fn is_test(command: &str) -> bool {
    let f = forms();
    pieces(command).iter().any(|p| piece_is_test(&f, p))
}

fn without_redirections(piece: &str) -> String {
    let mut out = vec![];
    let mut skip = false;
    for t in piece.split_whitespace() {
        if skip {
            skip = false;
            continue;
        }
        let r = t.trim_start_matches(|c: char| c.is_ascii_digit());
        if r.starts_with('>') || r.starts_with('<') {
            // `> file`, `2>&1`, `>file`: the target goes too.
            let target = r.trim_start_matches(['>', '<', '&']);
            if target.is_empty() && !r.contains('&') {
                skip = true;
            }
            continue;
        }
        out.push(t);
    }
    out.join(" ")
}

/// The part of the command that renders the verdict: its test pieces, redirections and display around them
/// gone (`| tail -5`, `> log 2>&1`, `echo code $?` never change a verdict).
pub fn signature(command: &str) -> String {
    let f = forms();
    pieces(command)
        .iter()
        .filter(|p| piece_is_test(&f, p))
        .map(|p| without_redirections(p).trim_end_matches(['\'', '"', '`', ')']).trim().to_string())
        .collect::<Vec<_>>()
        .join(" ; ")
}

/// A path written the way a shell on any system writes it, as `X:/...` on Windows forms or as is elsewhere:
/// `/mnt/x/...` and `/x/...` (Windows drives seen from WSL and MSYS) become `X:/...`, `~/` the home.
fn path_of(token: &str, home: &str) -> Option<String> {
    let t = unquote(token).replace('\\', "/");
    let b = t.as_bytes();
    if b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'/' {
        return Some(t);
    }
    if let Some(r) = t.strip_prefix("/mnt/") {
        let mut c = r.chars();
        if let (Some(d), Some('/')) = (c.next(), c.next()) {
            return Some(format!("{}:/{}", d.to_ascii_uppercase(), &r[2..]));
        }
    }
    if b.len() >= 3 && b[0] == b'/' && b[1].is_ascii_lowercase() && b[2] == b'/' {
        return Some(format!("{}:/{}", (b[1] as char).to_ascii_uppercase(), &t[3..]));
    }
    if let Some(r) = t.strip_prefix("~/") {
        return Some(format!("{}/{r}", home.replace('\\', "/").trim_end_matches('/')));
    }
    if t.starts_with('/') && t.len() > 1 {
        return Some(t);
    }
    None
}

/// The folders a test RUNS in: the paths of its test pieces and of the `cd` pieces, redirections gone.
/// WARNING: never an output journal (`> log`, `cat log`): it changes every run, the key with it, and the
/// guard would go silent.
pub fn test_paths(command: &str, home: &str) -> Vec<String> {
    let f = forms();
    let mut out: Vec<String> = vec![];
    for p in pieces(command) {
        let cd = {
            let first = p.split_whitespace().next().map(|t| base(t)).unwrap_or_default();
            matches!(first.as_str(), "cd" | "pushd" | "set-location") || p.contains("sh -c 'cd ") || p.contains("sh -c \"cd ")
        };
        if !(cd || piece_is_test(&f, p)) {
            continue;
        }
        for t in without_redirections(p).split_whitespace() {
            if let Some(x) = path_of(t, home)
                && !out.contains(&x)
            {
                out.push(x);
            }
        }
    }
    out
}

/// `Ok(None)`: no replay asked · `Ok(Some(kind))`: a typed replay · `Err(kind)`: an unknown kind.
pub fn replay(command: &str) -> Result<Option<&'static str>, String> {
    let Some(i) = command.find("#replay:") else { return Ok(None) };
    let kind: String = command[i + 8..].chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
    REPLAYS.iter().find(|(k, _)| *k == kind).map(|(k, _)| Some(*k)).ok_or(kind)
}

fn replays_said() -> String {
    REPLAYS.iter().map(|(k, w)| format!("#replay:{k} ({w})")).collect::<Vec<_>>().join("; ")
}

/// C24: a test run is recorded green only when it did not fail, its output was shown whole (`output_cut`), and
/// that output says no red (`green_output`). One rule, read by the agent's `post`.
pub fn records_green(failed: bool, command: &str, output: &str) -> bool {
    !failed && !output_cut(command) && green_output(output)
}

/// Does the output say green? Any red word is NOT green, except when a zero counts it (`0 failed`,
/// `failed: 0`); `code N` with N not zero is red; work sent to the background has no verdict yet.
pub fn green_output(text: &str) -> bool {
    let low = text.to_lowercase();
    if low.contains("moved to the background") {
        return false;
    }
    let f = forms();
    // ⚠️ The zero that excuses a red word is on the SAME line: `# pass 0` then `# fail 1` (node --test) read as
    // « 0 fail » across the line break, a red run was kept green and its rerun refused (2026-12-10).
    for line in low.lines() {
        let words: Vec<&str> = line.split(|c: char| !(c.is_alphanumeric() || c == '_')).filter(|w| !w.is_empty()).collect();
        for (i, w) in words.iter().enumerate() {
            let zero_before = i > 0 && words[i - 1] == "0";
            let zero_after = words.get(i + 1) == Some(&"0");
            if f.reds.iter().any(|r| r == w) && !zero_before && !zero_after {
                return false;
            }
            if f.exits.iter().any(|e| e == w) && words.get(i + 1).is_some_and(|n| n.chars().all(|c| c.is_ascii_digit()) && *n != "0") {
                return false;
            }
        }
    }
    true
}

#[derive(Clone, Debug, PartialEq)]
pub struct Green {
    pub key: String,
    pub when: String,
    pub command: String,
}

/// The green runs, oldest first, one line each: `key \t when \t command`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Ledger(pub Vec<Green>);

impl Ledger {
    pub fn read(text: &str) -> Ledger {
        Ledger(
            text.lines()
                .filter_map(|l| {
                    let mut p = l.splitn(3, '\t');
                    Some(Green { key: p.next()?.into(), when: p.next()?.into(), command: p.next().unwrap_or("").into() })
                })
                .collect(),
        )
    }
    pub fn write(&self) -> String {
        self.0.iter().map(|g| format!("{}\t{}\t{}\n", g.key, g.when, g.command)).collect()
    }
    pub fn add(&mut self, key: &str, when: &str, command: &str) {
        self.0.retain(|g| g.key != key);
        self.0.push(Green { key: key.into(), when: when.into(), command: command.replace(['\t', '\n', '\r'], " ").chars().take(200).collect() });
        let n = self.0.len();
        if n > LEDGER_MAX {
            self.0.drain(..n - LEDGER_MAX);
        }
    }
    pub fn find(&self, key: &str) -> Option<&Green> {
        self.0.iter().find(|g| g.key == key)
    }
}

/// `NAME=value` (a shell assignment, no file written).
fn assignment(t: &str) -> bool {
    t.split_once('=').is_some_and(|(n, _)| !n.is_empty() && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') && !n.starts_with(|c: char| c.is_ascii_digit()))
}

/// The command a piece really starts, through its wrappers (`wrap` words of `verdicts.txt`) and assignments:
/// `wsl -d x -e sh -c 'cd y` starts `cd`; `s=$(date) ` starts nothing.
/// WARNING: without it a test run through `wsl` was never refused and never counted (07/12/2026: six
/// identical `verifier.sh` runs passed the gate and vanished from the report).
fn inner<'a>(f: &Forms, piece: &'a str) -> Vec<&'a str> {
    let toks: Vec<&str> = piece.split_whitespace().collect();
    let mut i = 0;
    while let Some(t) = toks.get(i) {
        if assignment(t) {
            // `s=$(date +%s%N)`: the substitution runs to its closing parenthesis, over several words.
            let mut open = t.matches("$(").count() as i64 - t.matches(')').count() as i64;
            i += 1;
            while open > 0 && i < toks.len() {
                open += toks[i].matches('(').count() as i64 - toks[i].matches(')').count() as i64;
                i += 1;
            }
        } else if f.wraps.contains(&base(t)) {
            match toks.iter().rposition(|x| matches!(x.to_lowercase().as_str(), "-c" | "-e" | "--" | "-command")) {
                Some(j) if j >= i => i = j + 1,
                _ => {
                    i += 1;
                    while toks.get(i).is_some_and(|x| x.starts_with('-') || x.parse::<f64>().is_ok()) {
                        i += 1;
                    }
                }
            }
        } else {
            break;
        }
    }
    toks[i.min(toks.len())..].to_vec()
}

/// Does a piece BEFORE the first test piece possibly change files (anything but `cd` and a `read` word,
/// or a redirection to a file)? Then the key, measured before the command runs, says nothing about the
/// code the test will see (`sed -i x && cargo test`, a sabotage): never refused.
/// WARNING: in doubt it lets the run go: a wrongful refusal stops real work, a missed one costs one run.
pub fn may_write_first(command: &str) -> bool {
    let f = forms();
    for p in pieces(command) {
        if piece_is_test(&f, p) {
            return false;
        }
        let toks = inner(&f, p);
        let Some(first) = toks.first().map(|t| base(t)) else { continue };
        let rest = toks.join(" ");
        let reads = matches!(first.as_str(), "cd" | "pushd" | "set-location") || reads_only(&f, &rest);
        let redirects = toks.iter().any(|t| {
            let r = t.trim_start_matches(|c: char| c.is_ascii_digit());
            r.starts_with('>') && !r.starts_with(">&") && !r.contains("/dev/null")
        });
        if !reads || redirects {
            return true;
        }
    }
    false
}

/// Before a command runs: the refusal to say, or `None` to let it run.
pub fn refusal(command: &str, key: &str, ledger: &Ledger) -> Option<String> {
    if !is_test(command) || may_write_first(command) {
        return None;
    }
    match replay(command) {
        Err(kind) => return Some(format!("REFUSED: unknown replay \"{kind}\". Closed kinds: {}.", replays_said())),
        Ok(Some(_)) => return None,
        Ok(None) => {}
    }
    let g = ledger.find(key)?;
    Some(format!(
        "REFUSED: this test is ALREADY GREEN on this exact code ({}): nothing changed since in the folders it runs in, \
         running it again cannot teach anything. Take that green and do the next thing; change the code first if you \
         expect another verdict. If what changed is OUTSIDE those folders, write a typed replay in the command: {}.",
        g.when,
        replays_said()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lost_time_ratchet_only_goes_down() {
        let h = RATCHET_MIN_TOOL_MS;
        // First judged session sets it; a better one lowers it; a worse one keeps it and is named ABOVE.
        assert_eq!(ratchet(None, 270, h).0, Some(270));
        assert_eq!(ratchet(Some(270), 150, h).0, Some(150));
        let (r, line) = ratchet(Some(150), 270, h);
        assert_eq!(r, Some(150));
        assert!(line.starts_with("LOST SHARE ABOVE ITS RATCHET: 27.0 % against 15.0 %"), "{line}");
        // Equal is no regression; a short window never moves it, even downward.
        assert!(!ratchet(Some(150), 150, h).1.contains("ABOVE"));
        assert_eq!(ratchet(Some(150), 10, h - 1).0, Some(150));
        assert!(ratchet(Some(150), 900, h - 1).1.contains("not judged"));
    }

    /// Sabotage (seen red 2026-12-10): a run shown through `| head` recorded green on noise, ROUGE cut away.
    #[test]
    fn a_verdict_shown_in_part_is_never_green() {
        assert!(output_cut("forge test -q | tail -5"));
        assert!(output_cut("wsl -d a -u root -e sh -c 'cd /x && sh tests/verifier.sh 95 2>&1 | head -12'"));
        assert!(output_cut("cargo test 2>&1 | Select-String FAILED"));
        assert!(!output_cut("forge test -q"), "the whole output");
        assert!(!output_cut("forge test -q > log 2>&1"), "a file holds it all");
        assert!(!output_cut("cat a | head -3 ; forge test -q"), "a cut BEFORE the test cuts nothing of it");
        assert!(!output_cut("git log | head"), "no test");
        // Sabotage (seen blind by assay, 2026-12-11): `||` swapped to `&&` in `post`, a cut green recorded.
        assert!(records_green(false, "forge test -q", "test result: ok. 3 passed"));
        assert!(!records_green(false, "forge test -q | tail -3", "test result: ok. 3 passed"));
        assert!(!records_green(true, "forge test -q", "test result: ok. 3 passed"));
        assert!(!records_green(false, "forge test -q", "test result: FAILED. 1 failed"));
    }

    #[test]
    fn the_list_reads_whole() {
        assert!(unknown_lines().is_empty(), "{:?}", unknown_lines());
        let f = forms();
        assert!(!f.words.is_empty() && !f.files.is_empty() && !f.reads.is_empty() && !f.reds.is_empty());
    }

    #[test]
    fn knows_the_fleet_test_commands_and_not_the_reads() {
        for t in ["cargo test -p x", "sh tests/verifier.sh 98-vm", "forge.exe test -q", "C:/bin/assay gates --only heavy-door",
            "stack fleet C:/x", "pwsh ./test-common.ps1", "wsl -d arch -u root -e sh -c 'cd /mnt/c/x && sh tests/verifier.sh'"] {
            assert!(is_test(t), "{t}");
        }
        for t in ["git status", "cargo build --release", "ls tests", "grep verifier.sh x", "cat test-a.ps1"] {
            assert!(!is_test(t), "{t}");
        }
    }

    #[test]
    fn the_signature_ignores_display_and_redirections() {
        let a = signature("cd x && sh tests/verifier.sh 98 2>&1 | tail -5");
        let b = signature("cd x && sh tests/verifier.sh 98 > /tmp/l.log 2>&1; echo \"code $?\"; cat /tmp/l.log");
        assert_eq!(a, b);
        assert_eq!(a, "sh tests/verifier.sh 98");
        assert_ne!(a, signature("sh tests/verifier.sh 64"));
    }

    #[test]
    fn paths_are_those_of_the_test_and_the_cd_never_a_journal() {
        let home = "C:\\Users\\u";
        assert_eq!(test_paths("cd ~/Desktop/x && sh tests/verifier.sh > C:/tmp/l.log 2>&1; cat C:/tmp/l.log", home), ["C:/Users/u/Desktop/x"]);
        assert_eq!(test_paths("wsl -e sh -c 'cd /mnt/c/a/b && sh tests/verifier.sh'", home), ["C:/a/b"]);
        assert_eq!(test_paths("cd /c/a/b && cargo test", home), ["C:/a/b"]);
        assert_eq!(test_paths("cd /home/u/p && cargo test", home), ["/home/u/p"]);
    }

    /// 2026-12-10: node --test printed `# pass 0` then `# fail 1`; the zero of the line above made it green.
    #[test]
    fn a_zero_excuses_a_red_word_on_its_own_line_only() {
        assert!(!green_output("not ok 1 - x.test.js\n# pass 0\n# fail 1"));
        assert!(green_output("# pass 8\n# fail 0"));
    }

    #[test]
    fn green_only_on_a_clean_output() {
        assert!(green_output("TOUT VERT (3 checks)\ntest result: ok. 5 passed; 0 failed"));
        assert!(green_output("# pass 8\n# fail 0"));
        assert!(!green_output("ROUGE x"));
        assert!(!green_output("code 1"));
        assert!(!green_output("PAS PRET : lance (detache), relancer
rc=4"));
        assert!(!green_output("rc=4"));
        assert!(green_output("rc=0 VERT"));
        assert!(!green_output("test result: FAILED. 1 failed"));
        assert!(!green_output("Command did not complete and was moved to the background"));
    }

    #[test]
    fn refuses_the_same_key_allows_a_typed_replay_refuses_an_unknown_one() {
        let mut l = Ledger::default();
        l.add("k", "yesterday", "cargo test");
        assert!(refusal("cargo test", "k", &l).unwrap().contains("ALREADY GREEN"));
        assert!(refusal("cargo test", "k2", &l).is_none());
        assert!(refusal("cargo test #replay:binary", "k", &l).is_none());
        assert!(refusal("cargo test #replay:wish", "k", &l).unwrap().contains("unknown replay"));
        assert!(refusal("git log", "k", &l).is_none());
        // A gesture that may change files BEFORE the test: the key is stale, never refused.
        assert!(refusal("sed -i s/a/b/ x.rs && cargo test", "k", &l).is_none());
        assert!(refusal("echo x > y.rs; cargo test", "k", &l).is_none());
        assert!(refusal("cd a && grep -c x f && cargo test 2>&1 > /tmp/log; sed -i s/a/b/ x", "k", &l).is_some());
        // Through a wrapper or behind an assignment, the gesture is judged by the command it starts.
        l.add("v", "yesterday", "sh tests/verifier.sh");
        assert!(refusal("wsl -d arch -u root -e sh -c 'cd /x/arch-config && sh tests/verifier.sh 2>&1 | tail -3'", "v", &l).is_some());
        assert!(refusal("s=$(date +%s%N); sh tests/verifier.sh", "v", &l).is_some());
        assert!(refusal("timeout 9 wsl -d arch -- sh -c 'sed -i s/a/b/ x && sh tests/verifier.sh'", "v", &l).is_none());
        assert!(refusal("wsl --terminate arch; sh tests/verifier.sh", "v", &l).is_none());
    }

    #[test]
    fn every_harness_answer_is_valid_json_carrying_the_text() {
        assert_eq!(harnesses(), ["claude", "codex", "gemini"]);
        for h in harnesses() {
            let deny = answer(&h, "deny", "no \"way\"\n").unwrap_or_else(|| panic!("{h} has no deny"));
            assert!(assay_json::parse(&deny).unwrap().all_text().contains("no \"way\"\n"), "{h}");
        }
        assert!(answer("claude", "context", "x").is_some());
        assert!(answer("gemini", "context", "x").is_none());
        assert!(answer("nobody", "deny", "x").is_none());
    }

    #[test]
    fn a_forgotten_heavy_job_is_said_once() {
        let v = |n: &[&str]| n.iter().map(|s| s.to_string()).collect::<Vec<String>>();
        let jobs = "19076\t0\tn\t1500\tbench VM\n200\t1\ty\t-\tbuild x\nbad line\n";
        let (names, msg) = forgotten(jobs, &[]);
        assert_eq!(names, v(&["bench VM", "build x"]));
        let msg = msg.unwrap();
        assert!(msg.contains("bench VM (pid 19076, priority 0, running for 25 min)") && msg.contains("build x (pid 200, priority 1)"), "{msg}");
        assert_eq!(forgotten(jobs, &names), (names.clone(), None));
        assert_eq!(forgotten("", &[]), (vec![], None));
    }

    #[test]
    fn a_heavy_job_is_known_by_its_name_not_its_pid() {
        let v = |n: &[&str]| n.iter().map(|s| s.to_string()).collect::<Vec<String>>();
        let names = v(&["bench VM", "build x"]);
        // A campaign rebuilding the same project under a new pid is the SAME job: said once (measured 2026-12-11).
        assert_eq!(forgotten("201\t1\ty\t-\tbuild x\n", &names), (v(&["build x"]), None));
        // Gone at a stop, it is forgotten: a later build of it is said again.
        let (gone, _) = forgotten("19076\t0\tn\t1500\tbench VM\n", &names);
        assert_eq!(gone, v(&["bench VM"]));
        assert!(forgotten("300\t1\ty\t-\tbuild x\n", &gone).1.is_some());
    }

    #[test]
    fn the_ledger_is_bounded_and_round_trips() {
        let mut l = Ledger::default();
        for i in 0..LEDGER_MAX + 5 {
            l.add(&format!("k{i}"), "w", "c\td");
        }
        assert_eq!(l.0.len(), LEDGER_MAX);
        assert_eq!(l.0[0].key, "k5");
        assert_eq!(Ledger::read(&l.write()), l);
    }
}
