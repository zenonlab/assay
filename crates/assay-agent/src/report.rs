//! Where an agent's session went: tool time, failures, replays of a green test, waits on background work,
//! cause by cause, the costliest first. PURE: fed ONE transcript line at a time (`Report::line`), saved and
//! reloaded between turns (`to_json`, `from_json`), because a transcript reaches 2 GB (measured): it is
//! never read whole on every turn.
//! Transcript form read: Claude Code JSONL (`message.content[]` with `tool_use` / `tool_result`, `timestamp`).
//! Another harness's transcript gives an empty report (declared, never a wrong one).

use crate::window::Window;
use crate::{is_test, may_write_first, signature};
use assay_json::{Value, parse};
use std::collections::BTreeMap;

/// A failure costs the time from its start to the agent's NEXT gesture (reaction included), at most this.
pub const FAILURE_MAX_MS: u64 = 15 * 60_000;
/// A background wait longer than this is a human pause, not a wait.
pub const WAIT_MAX_MS: u64 = 30 * 60_000;
/// Gestures without an answer kept from one turn to the next (space is declared).
pub const OPEN_MAX: usize = 200;

/// Failure classes, first match wins: `<class> <substring>` lines, case ignored. DATA, as the outputs are
/// those of tools and hooks in any language.
const CLASSES: &str = include_str!("../failure-classes.txt");

fn class_of(text: &str) -> String {
    let low = text.to_lowercase();
    for line in CLASSES.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        if let Some((class, needle)) = line.split_once(' ')
            && low.contains(&needle.to_lowercase())
        {
            if class == "hook-refusal" {
                // One class per guard, named by its title: the first `# ` heading of the refusal, else the
                // words after `hook error:`. WARNING: positions are found in `text` itself, never in `low`
                // (lowercasing changes byte lengths outside ASCII: slicing `text` there would panic).
                let name = text.lines().find_map(|l| l.trim().strip_prefix("# ")).map(String::from).unwrap_or_else(|| {
                    let start = text.find("hook error:").map(|i| i + 11).unwrap_or(0);
                    text[start..].trim().split(['\n', '.', '(']).next().unwrap_or("").to_string()
                });
                return format!("refusal: {}", name.trim().chars().take(60).collect::<String>());
            }
            return class.to_string();
        }
    }
    "other".into()
}

/// The two words that name a gesture's kind in the report (the first command word, or the tool).
fn kind_of(tool: &str, command: &str) -> String {
    if command.is_empty() {
        return tool.to_lowercase();
    }
    if is_test(command) {
        return "test".into();
    }
    // The program of the first piece that is not a `cd`: wrappers (`timeout 9`, `time`, `env`), their
    // numbers and flags, and `VAR=x` are passed over (`cd x && timeout 9 make all` is `make`).
    for p in crate::pieces(command) {
        let mut words = p.split_whitespace().map(crate::base).filter(|w| !w.contains('='));
        let Some(first) = words.next() else { continue };
        if matches!(first.as_str(), "cd" | "pushd" | "set-location") {
            continue;
        }
        let wrapper = |w: &str| matches!(w, "timeout" | "time" | "env" | "export" | "sudo" | "nice");
        let program = std::iter::once(first).chain(words).find(|w| !wrapper(w) && !w.starts_with('-') && w.chars().any(char::is_alphabetic));
        if let Some(w) = program {
            return w;
        }
    }
    "shell".into()
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tally {
    pub n: u64,
    pub ms: u64,
    pub example: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Open {
    at: u64,
    kind: String,
    replay: bool,
    command: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
    pub gestures: u64,
    pub tool_ms: u64,
    pub failures: BTreeMap<String, Tally>,
    pub replays: Tally,
    pub waits: BTreeMap<String, Tally>,
    open: BTreeMap<String, Open>,
    waiting: BTreeMap<String, (u64, String)>,
    unpaid: Vec<(String, u64)>,
    /// The agent's last sign of life (its own line, or a tool's answer): a turn that ends stops the clock there.
    seen_at: u64,
    tests_since_edit: Vec<String>,
    /// Where each context window went (`window.rs`).
    pub window: Window,
}

/// Milliseconds since the epoch of an RFC 3339 UTC time (`2026-12-07T10:00:05.123Z`), or `None`.
pub fn epoch_ms(t: &str) -> Option<u64> {
    let b = t.as_bytes();
    if b.len() < 19 {
        return None;
    }
    let n = |a: usize, z: usize| t.get(a..z)?.parse::<u64>().ok();
    let (y, mo, d, h, mi, s) = (n(0, 4)?, n(5, 7)?, n(8, 10)?, n(11, 13)?, n(14, 16)?, n(17, 19)?);
    let ms = if b.get(19) == Some(&b'.') { t[20..].chars().take_while(char::is_ascii_digit).chain("000".chars()).take(3).collect::<String>().parse::<u64>().ok()? } else { 0 };
    // Days from civil (H. Hinnant's algorithm), exact for every Gregorian date.
    let (yy, mm) = if mo <= 2 { (y - 1, mo + 9) } else { (y, mo - 3) };
    let era = yy / 400;
    let yoe = yy - era * 400;
    let doy = (153 * mm + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(((days * 24 + h) * 60 + mi) * 60_000 + s * 1000 + ms)
}

fn text_of(v: &Value) -> String {
    match v {
        Value::Text(s) => s.clone(),
        other => other.to_json(),
    }
}

impl Report {
    /// One transcript line. A line that is not a transcript event is ignored.
    pub fn line(&mut self, l: &str) {
        let window = l.contains("\"usage\"") || l.contains("compact_boundary") || l.contains("hook_additional_context");
        let prompt = l.contains("\"type\":\"user\"") && !l.contains("\"tool_result\"");
        if !window && !prompt && !l.contains("tool_") && !l.contains("<task-id>") {
            return;
        }
        let Ok(v) = parse(l) else { return };
        // ONE parse per line: the window measure reads the same record (`window.rs`).
        self.window.event(&v);
        if let Some(Value::List(content)) = v.get("message").and_then(|m| m.get("content")) {
            for b in content.iter().filter(|b| b.str_at("type") == Some("tool_result")) {
                self.window.tool_output(b.get("content").map(text_of).unwrap_or_default().chars().count());
            }
        }
        let Some(at) = v.str_at("timestamp").and_then(epoch_ms) else { return };
        // A new prompt: the time since the agent's last line was the HUMAN's (or a night), never the failure's.
        // ⚠️ NEVER pay up to the next gesture across a prompt (2026-12-22: 15 of the 20 min charged to one refusal
        // were a 4 h 34 pause, cut at `FAILURE_MAX_MS`).
        if v.str_at("type") == Some("user") && prompt {
            self.pay(self.seen_at);
        } else {
            self.seen_at = at;
        }
        if let Some(i) = l.find("<task-id>") {
            let id: String = l[i + 9..].chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
            if let Some((since, kind)) = self.waiting.remove(&id) {
                let d = at.saturating_sub(since);
                if d > 0 && d < WAIT_MAX_MS {
                    let t = self.waits.entry(kind).or_default();
                    t.n += 1;
                    t.ms += d;
                }
            }
        }
        let Some(Value::List(content)) = v.get("message").and_then(|m| m.get("content")) else { return };
        for b in content {
            match b.str_at("type") {
                Some("tool_use") => self.use_(b, at),
                Some("tool_result") => self.result(b, at),
                _ => {}
            }
        }
    }

    /// Charges each failure not paid yet with the time from its gesture to `until`.
    fn pay(&mut self, until: u64) {
        for (class, since) in std::mem::take(&mut self.unpaid) {
            if let Some(t) = self.failures.get_mut(&class) {
                t.ms += until.saturating_sub(since).min(FAILURE_MAX_MS);
            }
        }
    }

    fn use_(&mut self, b: &Value, at: u64) {
        let tool = b.str_at("name").unwrap_or("").to_string();
        let input = b.get("input");
        let command = input.and_then(|i| i.str_at("command").or_else(|| i.str_at("prompt"))).unwrap_or("").to_string();
        self.gestures += 1;
        // A background job is LOST time only while the agent has nothing else to do: a tool call made
        // meanwhile moves its start to now, so only the idle tail before the notification counts
        // (07/12/2026: 18 min "lost" on 29 moved commands, the agent made 62, 28, 20... calls meanwhile;
        // idle tails were all under 10 s).
        for w in self.waiting.values_mut() {
            w.0 = w.0.max(at);
        }
        self.pay(at);
        let mut replay = false;
        // A shell command that may write (`sed -i`, `>`, a build) changes the code like an Edit does: the
        // SAME rule as `pre`'s refusal (`may_write_first`), so the report never counts a replay the
        // gate rightly let through (07/12/2026: `sed -i ... && test` was counted, 33 "replays").
        let writes = matches!(tool.as_str(), "Edit" | "Write" | "MultiEdit" | "NotebookEdit") || may_write_first(&command);
        if writes {
            self.tests_since_edit.clear();
        }
        if is_test(&command) {
            let sig = signature(&command);
            if self.tests_since_edit.contains(&sig) {
                replay = true;
            } else if !sig.is_empty() {
                self.tests_since_edit.push(sig);
                let n = self.tests_since_edit.len();
                if n > 50 {
                    self.tests_since_edit.drain(..n - 50);
                }
            }
        }
        let id = b.str_at("id").unwrap_or("").to_string();
        self.open.insert(id, Open { at, kind: kind_of(&tool, &command), replay, command: command.chars().take(120).collect() });
        while self.open.len() > OPEN_MAX {
            let oldest = self.open.iter().min_by_key(|(_, o)| o.at).map(|(k, _)| k.clone()).unwrap_or_default();
            self.open.remove(&oldest);
        }
    }

    fn result(&mut self, b: &Value, at: u64) {
        let Some(o) = b.str_at("tool_use_id").and_then(|id| self.open.remove(id)) else { return };
        let d = at.saturating_sub(o.at).min(FAILURE_MAX_MS);
        self.tool_ms += d;
        if o.replay {
            self.replays.n += 1;
            self.replays.ms += d;
            if self.replays.example.is_empty() {
                self.replays.example = o.command.clone();
            }
        }
        let text = b.get("content").map(text_of).unwrap_or_default();
        if let Some(i) = text.find("moved to the background (ID: ") {
            let id: String = text[i + 29..].chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
            self.waiting.insert(id, (at, o.kind.clone()));
            while self.waiting.len() > OPEN_MAX {
                let oldest = self.waiting.iter().min_by_key(|(_, w)| w.0).map(|(k, _)| k.clone()).unwrap_or_default();
                self.waiting.remove(&oldest);
            }
        }
        if !b.is_true("is_error") {
            return;
        }
        let class = class_of(&text.chars().take(2000).collect::<String>());
        let t = self.failures.entry(class.clone()).or_default();
        t.n += 1;
        if t.example.is_empty() {
            t.example = text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(140).collect();
        }
        self.unpaid.push((class, o.at));
    }

    /// Time lost: failures, replays of a green test, waits on background work.
    pub fn lost_ms(&self) -> u64 {
        self.failures.values().chain(self.waits.values()).map(|t| t.ms).sum::<u64>() + self.replays.ms
    }

    /// Lost share of the tool time, in per mille (0 with no tool time).
    pub fn lost_permille(&self) -> u64 {
        if self.tool_ms == 0 { 0 } else { self.lost_ms() * 1000 / self.tool_ms }
    }

    /// The report, one line per cause, the costliest first.
    pub fn text(&self, max_causes: usize) -> String {
        let min = |ms: u64| format!("{:.1} min", ms as f64 / 60_000.0);
        let mut causes: Vec<(u64, String)> = vec![];
        for (k, t) in &self.failures {
            causes.push((t.ms, format!("failure {k} x{}: {} (e.g. {})", t.n, min(t.ms), t.example.chars().take(90).collect::<String>())));
        }
        if self.replays.n > 0 {
            causes.push((self.replays.ms, format!("test run again on unchanged code x{}: {} (e.g. {})", self.replays.n, min(self.replays.ms), self.replays.example)));
        }
        for (k, t) in &self.waits {
            causes.push((t.ms, format!("wait on background {k} x{}: {}", t.n, min(t.ms))));
        }
        causes.sort_by(|a, b| b.0.cmp(&a.0));
        let lost: u64 = causes.iter().map(|c| c.0).sum();
        let mut out = format!("{} gestures, {} in tools, {} lost (failures, replays, background waits)", self.gestures, min(self.tool_ms), min(lost));
        for (_, c) in causes.into_iter().take(max_causes) {
            out.push_str("\n- ");
            out.push_str(&c);
        }
        out
    }

    pub fn to_json(&self) -> String {
        let tally = |t: &Tally| Value::Object(vec![("n".into(), num(t.n)), ("ms".into(), num(t.ms)), ("example".into(), Value::Text(t.example.clone()))]);
        let map = |m: &BTreeMap<String, Tally>| Value::Object(m.iter().map(|(k, t)| (k.clone(), tally(t))).collect());
        Value::Object(vec![
            ("gestures".into(), num(self.gestures)),
            ("tool_ms".into(), num(self.tool_ms)),
            ("failures".into(), map(&self.failures)),
            ("replays".into(), tally(&self.replays)),
            ("waits".into(), map(&self.waits)),
            ("open".into(), Value::Object(self.open.iter().map(|(k, o)| (k.clone(), Value::List(vec![num(o.at), Value::Text(o.kind.clone()), Value::Bool(o.replay), Value::Text(o.command.clone())]))).collect())),
            ("waiting".into(), Value::Object(self.waiting.iter().map(|(k, (a, kind))| (k.clone(), Value::List(vec![num(*a), Value::Text(kind.clone())]))).collect())),
            ("unpaid".into(), Value::List(self.unpaid.iter().map(|(c, a)| Value::List(vec![Value::Text(c.clone()), num(*a)])).collect())),
            ("seen_at".into(), num(self.seen_at)),
            ("tests_since_edit".into(), Value::List(self.tests_since_edit.iter().map(|s| Value::Text(s.clone())).collect())),
            ("window".into(), self.window.to_value()),
        ])
        .to_json()
    }

    /// The saved report; anything unreadable starts a fresh one (a report never blocks anything).
    pub fn from_json(text: &str) -> Report {
        let Ok(v) = parse(text) else { return Report::default() };
        let n = |v: Option<&Value>| match v {
            Some(Value::Number(s)) => s.parse::<u64>().unwrap_or(0),
            _ => 0,
        };
        let tally = |t: Option<&Value>| Tally { n: n(t.and_then(|t| t.get("n"))), ms: n(t.and_then(|t| t.get("ms"))), example: t.and_then(|t| t.str_at("example")).unwrap_or("").into() };
        let map = |m: Option<&Value>| match m {
            Some(Value::Object(e)) => e.iter().map(|(k, t)| (k.clone(), tally(Some(t)))).collect(),
            _ => BTreeMap::new(),
        };
        let list = |v: Option<&Value>| match v {
            Some(Value::List(l)) => l.clone(),
            _ => vec![],
        };
        let mut r = Report { gestures: n(v.get("gestures")), tool_ms: n(v.get("tool_ms")), failures: map(v.get("failures")), replays: tally(v.get("replays")), waits: map(v.get("waits")), seen_at: n(v.get("seen_at")), ..Report::default() };
        if let Some(Value::Object(e)) = v.get("open") {
            for (k, o) in e {
                let l = list(Some(o));
                r.open.insert(k.clone(), Open { at: n(l.first()), kind: l.get(1).and_then(Value::text).unwrap_or("").into(), replay: l.get(2) == Some(&Value::Bool(true)), command: l.get(3).and_then(Value::text).unwrap_or("").into() });
            }
        }
        if let Some(Value::Object(e)) = v.get("waiting") {
            for (k, w) in e {
                let l = list(Some(w));
                r.waiting.insert(k.clone(), (n(l.first()), l.get(1).and_then(Value::text).unwrap_or("").into()));
            }
        }
        r.unpaid = list(v.get("unpaid")).iter().map(|p| { let l = list(Some(p)); (l.first().and_then(Value::text).unwrap_or("").to_string(), n(l.get(1))) }).collect();
        r.tests_since_edit = list(v.get("tests_since_edit")).iter().filter_map(|s| s.text().map(String::from)).collect();
        r.window = Window::from_value(v.get("window"));
        r
    }
}

fn num(n: u64) -> Value {
    Value::Number(n.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Sabotage: the header comments of `failure-classes.txt` read as classes (`#` named a failure).
    #[test]
    fn a_comment_of_the_classes_file_is_never_a_class() {
        for c in CLASSES.lines().filter(|l| l.starts_with("# ")) {
            assert_ne!(class_of(&c[2..]), "#", "{c}");
        }
    }

    fn use_(id: &str, t: &str, name: &str, command: &str) -> String {
        format!(r#"{{"type":"assistant","timestamp":"{t}","message":{{"content":[{{"type":"tool_use","id":"{id}","name":"{name}","input":{{"command":{}}}}}]}}}}"#, assay_json::quote(command))
    }
    fn result(id: &str, t: &str, content: &str, error: bool) -> String {
        format!(r#"{{"type":"user","timestamp":"{t}","message":{{"content":[{{"type":"tool_result","tool_use_id":"{id}","content":{},"is_error":{error}}}]}}}}"#, assay_json::quote(content))
    }

    #[test]
    fn epoch_is_exact() {
        assert_eq!(epoch_ms("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(epoch_ms("2026-12-07T10:00:05.123Z"), Some(1_796_637_605_123));
        assert_eq!(epoch_ms("2000-03-01T00:00:00Z"), Some(951_868_800_000));
        assert_eq!(epoch_ms("bad"), None);
    }

    #[test]
    fn counts_a_replay_a_failure_paid_at_the_next_gesture_and_a_background_wait() {
        let mut r = Report::default();
        for l in [
            use_("a", "2026-12-07T10:00:00Z", "Bash", "cd x && cargo test -q"), result("a", "2026-12-07T10:00:05Z", "ok", false),
            use_("b", "2026-12-07T10:01:00Z", "Bash", "cd x && cargo test -q 2>&1 | tail -3"), result("b", "2026-12-07T10:01:05Z", "ok", false),
            use_("c", "2026-12-07T10:02:00Z", "Bash", "ls nope"), result("c", "2026-12-07T10:02:01Z", "ls: No such file or directory", true),
            use_("d", "2026-12-07T10:04:00Z", "Bash", "sh tests/banc.sh --vm"), result("d", "2026-12-07T10:04:10Z", "moved to the background (ID: bz1)", false),
            r#"{"type":"user","timestamp":"2026-12-07T10:09:10Z","message":{"content":"<task-notification><task-id>bz1</task-id></task-notification>"}}"#.to_string(),
        ] {
            r.line(&l);
        }
        assert_eq!(r.replays.n, 1);
        assert_eq!(r.failures["missing"].n, 1);
        assert_eq!(r.failures["missing"].ms, 120_000);
        assert_eq!(r.waits["test"].ms, 300_000);
        assert!(r.text(8).contains("wait on background test x1: 5.0 min"), "{}", r.text(8));
        // The window counts what tool RESULTS gave back, never a tool call's input.
        let out: usize = ["ok", "ok", "ls: No such file or directory", "moved to the background (ID: bz1)"].iter().map(|s| s.chars().count()).sum();
        assert_eq!(r.window.tool_chars, out as u64);
        assert_eq!(Report::from_json(&r.to_json()), r);
    }

    /// 2026-12-22: a refusal just before the end of a turn was charged with the human's 4 h 34 pause.
    #[test]
    fn a_failure_never_pays_for_the_pause_before_the_next_prompt() {
        let prompt = r#"{"type":"user","timestamp":"2026-12-07T14:00:00Z","message":{"content":"go on"}}"#.to_string();
        let said = r#"{"type":"assistant","timestamp":"2026-12-07T10:00:11Z","message":{"content":[{"type":"text","text":"done"}],"usage":{"input_tokens":1}}}"#.to_string();
        let mut r = Report::default();
        for l in [use_("a", "2026-12-07T10:00:00Z", "Bash", "ls nope"), result("a", "2026-12-07T10:00:01Z", "ls: No such file or directory", true), said] {
            r.line(&l);
        }
        // The turn ended: the state is saved, then read again at the next turn.
        let mut r = Report::from_json(&r.to_json());
        for l in [prompt, use_("b", "2026-12-07T14:00:05Z", "Bash", "ls")] {
            r.line(&l);
        }
        assert_eq!(r.failures["missing"].ms, 11_000, "up to the agent's last line, never the human's pause");
    }

    #[test]
    fn work_done_while_a_job_runs_in_the_background_is_no_wait() {
        let mut r = Report::default();
        for l in [
            use_("d", "2026-12-07T10:04:00Z", "Bash", "sh tests/banc.sh --vm"), result("d", "2026-12-07T10:04:10Z", "moved to the background (ID: bz2)", false),
            use_("e", "2026-12-07T10:08:00Z", "Bash", "ls"), result("e", "2026-12-07T10:08:01Z", "ok", false),
            r#"{"type":"user","timestamp":"2026-12-07T10:09:10Z","message":{"content":"<task-notification><task-id>bz2</task-id></task-notification>"}}"#.to_string(),
        ] {
            r.line(&l);
        }
        assert_eq!(r.waits["test"].ms, 70_000, "only the idle tail after the last call counts");
    }

    #[test]
    fn an_edit_between_two_identical_tests_is_no_replay() {
        let mut r = Report::default();
        for l in [use_("a", "2026-12-07T10:00:00Z", "Bash", "cargo test"), result("a", "2026-12-07T10:00:01Z", "ok", false),
            use_("e", "2026-12-07T10:00:02Z", "Edit", ""), result("e", "2026-12-07T10:00:03Z", "ok", false),
            use_("b", "2026-12-07T10:00:04Z", "Bash", "cargo test"), result("b", "2026-12-07T10:00:05Z", "ok", false)] {
            r.line(&l);
        }
        assert_eq!(r.replays.n, 0);
    }

    #[test]
    fn a_shell_write_before_a_test_is_no_replay_but_a_bare_rerun_is() {
        let mut r = Report::default();
        for l in [use_("a", "2026-12-07T10:00:00Z", "Bash", "cargo test"), result("a", "2026-12-07T10:00:01Z", "ok", false),
            use_("b", "2026-12-07T10:00:02Z", "Bash", "sed -i s/a/b/ src/x.rs && cargo test"), result("b", "2026-12-07T10:00:03Z", "ok", false),
            use_("c", "2026-12-07T10:00:04Z", "Bash", "echo x > src/y.rs"), result("c", "2026-12-07T10:00:05Z", "ok", false),
            use_("d", "2026-12-07T10:00:06Z", "Bash", "cargo test"), result("d", "2026-12-07T10:00:07Z", "ok", false),
            use_("e", "2026-12-07T10:00:08Z", "Bash", "cargo test"), result("e", "2026-12-07T10:00:09Z", "ok", false)] {
            r.line(&l);
        }
        assert_eq!(r.replays.n, 1);
    }

    #[test]
    fn a_hook_refusal_is_named_by_its_guard() {
        assert_eq!(class_of("PreToolUse:Bash hook error: LONG COMMAND REFUSED: every command"), "refusal: LONG COMMAND REFUSED: every command");
        assert_eq!(class_of("<tool_use_error>[ACTION REFUSED — read this]\n\n# \u{dc}nicode title first\n- x"), "refusal: \u{dc}nicode title first");
        assert_eq!(class_of("error[E0308]: mismatched types"), "build");
        assert_eq!(kind_of("Bash", "cd ~/x && timeout 9 make all"), "make");
        assert_eq!(kind_of("Bash", "cd ~/x && sh tests/verifier.sh"), "test");
    }
}
