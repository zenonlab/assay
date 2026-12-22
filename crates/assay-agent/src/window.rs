//! Where each context window went: what it started with (its floor), how full it got, how much hooks injected,
//! how much of that was injected TWICE in the same window, and how much tool output it carried. PURE, fed the
//! transcript events `Report::line` already parsed (one parse per line), saved with the report between turns.
//! Transcript form read (Claude Code JSONL, measured 2026-12-11): a window ends at a `system` record of subtype
//! `compact_boundary`, whose `compactMetadata.preTokens`/`postTokens` are the harness's own count; an `assistant`
//! record's `message.usage` gives the context of that request (input + cache read + cache creation); an
//! `attachment` of type `hook_additional_context` carries what hooks injected (`content`, strings).
//! A hook block is the text between two lines `---`, named by its first non-empty line: the same name twice in
//! one window is a REPEAT (knowledge already in the context, paid again).

use assay_json::Value;
use std::collections::BTreeMap;

/// Closed windows kept (the newest), space is declared.
pub const CLOSED_MAX: usize = 6;
/// Block names remembered in one window, at most: past it, new names are not tracked (said in the report).
pub const NAMES_MAX: usize = 4000;
/// A block shorter than this is no knowledge (a separator, a status line): never counted as a repeat.
pub const BLOCK_MIN: usize = 200;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Window {
    pub floor: u64,
    pub peak: u64,
    pub hook_chars: u64,
    pub repeat_chars: u64,
    pub tool_chars: u64,
    /// Name of each hook block seen in this window -> times seen.
    seen: BTreeMap<String, u64>,
    /// One line per closed window, the newest last.
    pub closed: Vec<String>,
}

fn num(v: Option<&Value>) -> u64 {
    match v {
        Some(Value::Number(s)) => s.parse::<u64>().unwrap_or(0),
        _ => 0,
    }
}

impl Window {
    /// One parsed transcript record.
    pub fn event(&mut self, v: &Value) {
        match v.str_at("type") {
            Some("system") if v.str_at("subtype") == Some("compact_boundary") => {
                let m = v.get("compactMetadata");
                self.close(num(m.and_then(|m| m.get("preTokens"))), num(m.and_then(|m| m.get("postTokens"))));
            }
            Some("assistant") => {
                let Some(u) = v.get("message").and_then(|m| m.get("usage")) else { return };
                let n = num(u.get("input_tokens")) + num(u.get("cache_read_input_tokens")) + num(u.get("cache_creation_input_tokens"));
                if self.floor == 0 {
                    self.floor = n;
                }
                self.peak = self.peak.max(n);
            }
            Some("attachment") => {
                let Some(a) = v.get("attachment").filter(|a| a.str_at("type") == Some("hook_additional_context")) else { return };
                let mut texts = vec![];
                collect(a.get("content"), &mut texts);
                for t in texts {
                    self.hook(&t);
                }
            }
            _ => {}
        }
    }

    /// Characters of tool output carried by the window.
    pub fn tool_output(&mut self, chars: usize) {
        self.tool_chars += chars as u64;
    }

    fn hook(&mut self, text: &str) {
        self.hook_chars += text.chars().count() as u64;
        let mut block = String::new();
        for l in text.lines().chain(std::iter::once("---")) {
            if l.trim() != "---" {
                block.push_str(l);
                block.push('\n');
                continue;
            }
            let size = block.chars().count();
            if size >= BLOCK_MIN {
                let name = identity(&block);
                if let Some(n) = self.seen.get_mut(&name) {
                    *n += 1;
                    self.repeat_chars += size as u64;
                } else if self.seen.len() < NAMES_MAX {
                    self.seen.insert(name, 1);
                }
            }
            block.clear();
        }
    }

    /// The line of the current window. `pre` = the harness's own count at compaction (0 = still open).
    pub fn line(&self, pre: u64, post: u64) -> String {
        let peak = self.peak.max(pre);
        let share = |n: u64| if peak == 0 { 0 } else { n * 100 / peak };
        let mut top: Vec<(&String, &u64)> = self.seen.iter().filter(|(_, n)| **n > 1).collect();
        top.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
        let names: Vec<String> = top.iter().take(3).map(|(k, n)| format!("{} x{n}", k.chars().take(50).collect::<String>())).collect();
        let mut out = format!(
            "window: floor {} tokens ({}% of its peak {}), hooks injected {} c, of which REPEATED in the same window {} c, tool output {} c",
            self.floor, share(self.floor), peak, self.hook_chars, self.repeat_chars, self.tool_chars
        );
        if pre > 0 {
            out.push_str(&format!(", compacted {pre} -> {post} tokens"));
        }
        if !names.is_empty() {
            out.push_str(&format!(" (repeated: {})", names.join("; ")));
        }
        if self.seen.len() >= NAMES_MAX {
            out.push_str(&format!(" (more than {NAMES_MAX} blocks: later ones not checked for repeats)"));
        }
        out
    }

    fn close(&mut self, pre: u64, post: u64) {
        let line = self.line(pre, post);
        let closed = std::mem::take(&mut self.closed);
        *self = Window { closed, ..Window::default() };
        self.closed.push(line);
        let n = self.closed.len();
        if n > CLOSED_MAX {
            self.closed.drain(..n - CLOSED_MAX);
        }
    }

    /// The last closed window then the current one, one line each: this text enters EVERY session start, so an older
    /// window is counted, never printed (2026-12-22: 6 closed lines, about 700 tokens of each start).
    pub fn text(&self) -> String {
        let mut out: Vec<String> = self.closed.last().iter().map(|l| format!("- closed {l}")).collect();
        if self.closed.len() > 1 {
            out.insert(0, format!("- {} older windows kept, not shown", self.closed.len() - 1));
        }
        out.push(format!("- current {}", self.line(0, 0)));
        out.join("\n")
    }

    pub fn to_value(&self) -> Value {
        let n = |x: u64| Value::Number(x.to_string());
        Value::Object(vec![
            ("floor".into(), n(self.floor)),
            ("peak".into(), n(self.peak)),
            ("hook".into(), n(self.hook_chars)),
            ("repeat".into(), n(self.repeat_chars)),
            ("tool".into(), n(self.tool_chars)),
            ("seen".into(), Value::Object(self.seen.iter().map(|(k, c)| (k.clone(), n(*c))).collect())),
            ("closed".into(), Value::List(self.closed.iter().map(|l| Value::Text(l.clone())).collect())),
        ])
    }

    pub fn from_value(v: Option<&Value>) -> Window {
        let Some(v) = v else { return Window::default() };
        let seen = match v.get("seen") {
            Some(Value::Object(e)) => e.iter().map(|(k, c)| (k.clone(), num(Some(c)))).collect(),
            _ => BTreeMap::new(),
        };
        let closed = match v.get("closed") {
            Some(Value::List(l)) => l.iter().filter_map(|t| t.text().map(String::from)).collect(),
            _ => vec![],
        };
        Window { floor: num(v.get("floor")), peak: num(v.get("peak")), hook_chars: num(v.get("hook")), repeat_chars: num(v.get("repeat")), tool_chars: num(v.get("tool")), seen, closed }
    }
}

fn collect(v: Option<&Value>, out: &mut Vec<String>) {
    match v {
        Some(Value::Text(s)) => out.push(s.clone()),
        Some(Value::List(l)) => l.iter().for_each(|x| collect(Some(x), out)),
        _ => {}
    }
}

/// What makes two blocks THE SAME knowledge: the file they come from (`[source: X]`), else their first line.
/// ⚠️ NEVER the first line alone, truncated: the parts of one split doc share a long title whose part number
/// (`… (3/5)`) lies past the cut, so five DIFFERENT parts were counted as one doc repeated five times
/// (17/12/2026: « x13 », « x5 » reported as repeats were parts 1..N, each delivered once).
fn identity(block: &str) -> String {
    let source = block.lines().map(str::trim).find_map(|l| l.find("[source: ").map(|i| &l[i..]));
    if let Some(s) = source {
        return s.find(']').map_or(s, |e| &s[..=e]).to_string();
    }
    block.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("").chars().take(80).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Sabotage: identity by the truncated first line (the parts of one split doc counted as repeats).
    #[test]
    fn the_parts_of_a_split_doc_are_not_repeats_the_same_source_is() {
        let title = "# A title long enough that the part number falls past the eighty characters cut, really";
        let part = |n: u32| format!("{title} ({n}/3)\n{}\n[source: docs/x-part{n}.md] [DOC {n}/3]", "x".repeat(BLOCK_MIN));
        let mut w = Window::default();
        w.event(&hook(&format!("{}\n---\n{}\n---\n{}", part(1), part(2), part(3))));
        assert_eq!(w.repeat_chars, 0, "three parts, three files, no repeat");
        w.event(&hook(&part(2)));
        assert!(w.repeat_chars > 0, "the same part delivered again IS a repeat");
        assert!(w.line(0, 0).contains("[source: docs/x-part2.md] x2"), "{}", w.line(0, 0));
    }
    use assay_json::{parse, quote};

    fn hook(text: &str) -> Value {
        parse(&format!(r#"{{"type":"attachment","attachment":{{"type":"hook_additional_context","content":[{}]}}}}"#, quote(text))).unwrap()
    }
    fn usage(n: u64) -> Value {
        parse(&format!(r#"{{"type":"assistant","message":{{"usage":{{"input_tokens":2,"cache_read_input_tokens":{n},"cache_creation_input_tokens":8}}}}}}"#)).unwrap()
    }
    fn doc(name: &str) -> String {
        format!("# {name}\n{}", "x".repeat(BLOCK_MIN))
    }

    /// Sabotages: the floor taken as the last request, a repeat counted across a compaction, a short block
    /// (a separator) counted as a repeat, the harness's count ignored.
    #[test]
    fn a_window_has_its_floor_peak_repeats_and_the_harness_count() {
        let mut w = Window::default();
        w.event(&usage(100));
        w.event(&usage(500));
        w.event(&usage(300));
        let a = doc("alpha");
        w.event(&hook(&format!("{a}\n---\n{}\n---\nshort", doc("beta"))));
        w.event(&hook(&format!("{a}\n---\nshort")));
        w.tool_output(42);
        assert_eq!((w.floor, w.peak), (110, 510));
        assert_eq!(w.repeat_chars, (a.chars().count() + 1) as u64, "alpha twice, short never");
        assert!(w.line(0, 0).contains("floor 110 tokens (21% of its peak 510)"), "{}", w.line(0, 0));
        assert!(w.line(0, 0).contains("repeated: # alpha x2"), "{}", w.line(0, 0));
        w.event(&parse(r#"{"type":"system","subtype":"compact_boundary","compactMetadata":{"preTokens":162553,"postTokens":23756}}"#).unwrap());
        assert!(w.closed[0].contains("compacted 162553 -> 23756 tokens"), "{}", w.closed[0]);
        assert!(w.closed[0].contains("peak 162553"), "the harness count is the peak: {}", w.closed[0]);
        assert!(w.closed[0].contains("tool output 42 c"));
        w.event(&hook(&a));
        assert_eq!(w.repeat_chars, 0, "a new window starts empty");
        assert_eq!(Window::from_value(Some(&w.to_value())), w);
    }

    /// Sabotage: closed windows never evicted (the saved state grows with the session).
    #[test]
    fn closed_windows_are_bounded() {
        let mut w = Window::default();
        for _ in 0..CLOSED_MAX + 3 {
            w.close(1, 1);
        }
        assert_eq!(w.closed.len(), CLOSED_MAX);
        assert!(w.text().ends_with(&w.line(0, 0)));
        // The text enters every session start: the newest closed window and the current one, the older ones counted.
        w.closed.push("the newest".into());
        assert_eq!(w.text().lines().count(), 3, "{}", w.text());
        assert!(w.text().starts_with(&format!("- {CLOSED_MAX} older windows kept, not shown\n- closed the newest\n")), "{}", w.text());
        w.closed.drain(..CLOSED_MAX);
        assert!(w.text().starts_with("- closed the newest\n- current "), "{}", w.text());
    }
}
