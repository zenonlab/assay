//! A project's settings file (`assay.conf` at its root): the ONLY thing that differs between projects.
//! Line format, no library:
//!
//! ```text
//! # comment (also at the end of a line, outside quotes)
//! ratio 30                    project settings: `<name> <value...>`
//! step static                 opens a step; its settings follow until the next `step`
//! budget 10000
//! run sh tests/check.sh {test}
//! ```
//!
//! WARNING: a missing or malformed setting is a NAMED REFUSAL, never a default (contract C7): a value
//! invented by the bench would silently change a rule the project's owner wrote down.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

/// A `step <name>` section and its settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
    pub name: String,
    settings: BTreeMap<String, String>,
    /// The settings asked so far (`unread`).
    read: RefCell<BTreeSet<String>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    settings: BTreeMap<String, String>,
    pub steps: Vec<Step>,
    read: RefCell<BTreeSet<String>>,
}

/// Parses an `assay.conf`. Refused: a repeated setting, a repeated step, a line without a value.
pub fn parse(text: &str) -> Result<Config, String> {
    let mut c = Config { settings: BTreeMap::new(), steps: Vec::new(), read: RefCell::default() };
    for (i, raw) in text.lines().enumerate() {
        let line = strip_comment(raw).trim();
        if line.is_empty() {
            continue;
        }
        let (k, v) = match line.split_once(char::is_whitespace) {
            Some((k, v)) => (k, v.trim()),
            None => return Err(format!("REFUSED: assay.conf line {}: \"{line}\" has no value", i + 1)),
        };
        if k == "step" {
            if c.steps.iter().any(|s| s.name == v) {
                return Err(format!("REFUSED: assay.conf line {}: step \"{v}\" declared twice", i + 1));
            }
            c.steps.push(Step { name: v.to_string(), settings: BTreeMap::new(), read: RefCell::default() });
            continue;
        }
        let target = match c.steps.last_mut() {
            Some(s) => &mut s.settings,
            None => &mut c.settings,
        };
        if target.insert(k.to_string(), v.to_string()).is_some() {
            return Err(format!("REFUSED: assay.conf line {}: setting \"{k}\" declared twice", i + 1));
        }
    }
    Ok(c)
}

/// `#` opens a comment outside single or double quotes (a command may carry one).
fn strip_comment(line: &str) -> &str {
    let mut quote = None;
    for (i, ch) in line.char_indices() {
        match (quote, ch) {
            (None, '\'' | '"') => quote = Some(ch),
            (Some(q), _) if ch == q => quote = None,
            (None, '#') => return &line[..i],
            _ => {}
        }
    }
    line
}

fn text<'a>(m: &'a BTreeMap<String, String>, at: &str, name: &str) -> Result<&'a str, String> {
    m.get(name).map(String::as_str).ok_or_else(|| format!("REFUSED: setting \"{name}\" missing from assay.conf ({at})"))
}

fn number(m: &BTreeMap<String, String>, at: &str, name: &str) -> Result<u64, String> {
    let v = text(m, at, name)?;
    v.parse().map_err(|_| format!("REFUSED: setting \"{name}\" is not a whole number in assay.conf ({at}): \"{v}\""))
}

/// A list: words split on whitespace OUTSIDE quotes, quotes removed (`'#[test]'` = one word `#[test]`,
/// the only way to write a `#` that is not a comment).
fn words(m: &BTreeMap<String, String>, name: &str) -> Vec<String> {
    let Some(v) = m.get(name) else { return Vec::new() };
    let (mut out, mut cur, mut quote, mut open) = (Vec::new(), String::new(), None, false);
    for ch in v.chars() {
        match (quote, ch) {
            (None, '\'' | '"') => (quote, open) = (Some(ch), true),
            (Some(q), _) if ch == q => quote = None,
            (None, c) if c.is_whitespace() => {
                if open || !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
                open = false;
            }
            (_, c) => cur.push(c),
        }
    }
    if open || !cur.is_empty() {
        out.push(cur);
    }
    out
}

impl Config {
    pub fn text(&self, name: &str) -> Result<&str, String> {
        self.read.borrow_mut().insert(name.to_string());
        text(&self.settings, "project", name)
    }
    pub fn number(&self, name: &str) -> Result<u64, String> {
        self.read.borrow_mut().insert(name.to_string());
        number(&self.settings, "project", name)
    }
    /// A list setting: missing = empty list, which is a real value for a list (nothing declared).
    pub fn words(&self, name: &str) -> Vec<String> {
        self.read.borrow_mut().insert(name.to_string());
        words(&self.settings, name)
    }
    pub fn step(&self, name: &str) -> Result<&Step, String> {
        self.steps.iter().find(|s| s.name == name).ok_or_else(|| format!("REFUSED: step \"{name}\" missing from assay.conf"))
    }
    /// Every setting written in the file that nothing has read (`<name>` or `step <step>: <name>`). Asked once
    /// the whole configuration is read (C17): such a setting changes nothing, so the file lies. Paid 2026-12-08:
    /// the `mutate-*` settings written after a `step` line belonged to that step, the bench read empty swaps and
    /// answered "nothing to break" on every commit, with no word.
    pub fn unread(&self) -> Vec<String> {
        let mut out: Vec<String> = self.settings.keys().filter(|k| !self.read.borrow().contains(*k)).cloned().collect();
        for s in &self.steps {
            out.extend(s.settings.keys().filter(|k| !s.read.borrow().contains(*k)).map(|k| format!("step {}: {k}", s.name)));
        }
        out
    }
}

impl Step {
    pub fn text(&self, name: &str) -> Result<&str, String> {
        self.read.borrow_mut().insert(name.to_string());
        text(&self.settings, &format!("step {}", self.name), name)
    }
    pub fn number(&self, name: &str) -> Result<u64, String> {
        self.read.borrow_mut().insert(name.to_string());
        number(&self.settings, &format!("step {}", self.name), name)
    }
    pub fn words(&self, name: &str) -> Vec<String> {
        self.read.borrow_mut().insert(name.to_string());
        words(&self.settings, name)
    }
    pub fn has(&self, name: &str) -> bool {
        self.read.borrow_mut().insert(name.to_string());
        self.settings.contains_key(name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "# bench\nratio 30   # pause\nfull 1\nstep static\nbudget 10000\nrun sh -c 'echo # not a comment' {test}\nstep unit\nbudget 60000\n";

    #[test]
    fn reads_project_and_step_settings() {
        let c = parse(SAMPLE).unwrap();
        assert_eq!(c.number("ratio"), Ok(30));
        assert_eq!(c.steps.len(), 2);
        let s = c.step("static").unwrap();
        assert_eq!(s.number("budget"), Ok(10000));
        assert_eq!(s.text("run"), Ok("sh -c 'echo # not a comment' {test}"));
        assert_eq!(c.step("unit").unwrap().number("budget"), Ok(60000));
    }

    #[test]
    fn a_list_word_may_be_quoted_to_carry_a_hash() {
        let c = parse("marks // '#[test]' \"#[cfg(test)]\" '' # a comment\n").unwrap();
        assert_eq!(c.words("marks"), ["//", "#[test]", "#[cfg(test)]", ""]);
    }

    #[test]
    fn a_missing_or_wrong_setting_is_refused_never_invented() {
        let c = parse("ratio thirty\n").unwrap();
        assert!(c.number("ratio").unwrap_err().contains("not a whole number"));
        assert!(c.number("full").unwrap_err().contains("missing"));
        assert!(c.step("vm").unwrap_err().contains("missing"));
    }

    #[test]
    fn a_duplicate_is_refused() {
        assert!(parse("ratio 1\nratio 2\n").unwrap_err().contains("twice"));
        assert!(parse("step a\nstep a\n").unwrap_err().contains("twice"));
        assert!(parse("ratio\n").unwrap_err().contains("no value"));
    }

    /// Sabotage (seen red 2026-12-08): `unread` returning nothing let a project setting written after a `step` line
    /// sit in that step, read by nobody (empty mutation swaps: "nothing to break" on every commit).
    #[test]
    fn a_setting_nothing_reads_is_named() {
        let c = parse("ratio 30\nstep build\nbudget 10\nmutate-swaps == !=\n").unwrap();
        assert_eq!(c.unread(), ["ratio", "step build: budget", "step build: mutate-swaps"]);
        c.number("ratio").unwrap();
        c.step("build").unwrap().number("budget").unwrap();
        c.words("mutate-swaps");
        assert_eq!(c.unread(), ["step build: mutate-swaps"], "asked at the project level, it is still the step's");
        assert!(!c.step("build").unwrap().has("absent"));
        assert_eq!(c.unread(), ["step build: mutate-swaps"], "asking a missing setting adds nothing");
    }
}
