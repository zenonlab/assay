//! Lock discipline of shell scripts (C32): every shared resource a project's scripts lock is DECLARED, every gesture
//! on it happens with its lock held in the mode it needs, every lock wait ends, and no two locks are ever taken in
//! opposite orders. The same idea as Clang's thread safety analysis (GUARDED_BY / REQUIRES), for `flock(1)`.
//!
//! Why: two scripts that share a resource without talking (a build and a give-back, a player and a VM stop) fail by
//! ORDER, which a test run rarely shows. The classic slip is « look, then act »: `flock -n FILE true` takes the lock
//! and lets go at once, then the script acts unlocked while another one took the lock in between.
//!
//! Declarations (`.assay-locks` at the project's root, one per line, `#` comments):
//!   resource <name> <lock path as written>...        the lock file(s) of a resource, e.g. `resource vm $VERROU_VM`
//!   act <name> shared|exclusive <regex>               a line matching the regex touches the resource
//! In the scripts, a stretch whose CALLER holds the lock says so on its header line (`name() {` or a `case` arm
//! `name)`), or alone on a comment line near the top for a whole script:
//!   `# needs-lock: <name> shared|exclusive`           its body is judged as held; every call `<script> <name>`,
//!                                                     `name` (same file) or `sh <script>` is judged like an act.
//! A function body starts with nothing held (the lines around its definition never run with it); a `case` arm starts
//! with what the `case` line held; a group's lock (`{ flock 9 …; } 9>f`) ends where the group closes.
//! Rules (each finding names its file and line):
//!   R1 a lock on a path no resource declares          R2 an act without its lock (or in a weaker mode)
//!   R3 a call of a needs-lock region without the lock R4 two locks taken in opposite orders (deadlock)
//!   R5 a wait without end (`flock` without -n, -u or -w)
//! The analysis is line based and path insensitive: a release on a line that also leaves (`continue`, `exit`,
//! `return`, `break`) applies to that path only and is not carried forward. Callers through a variable are not seen.

use std::collections::{BTreeMap, BTreeSet};

/// The mode a gesture needs or a lock holds. `Exclusive` satisfies `Shared`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Mode {
    Shared,
    Exclusive,
}

/// A rule broken, where.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Finding {
    pub file: String,
    pub line: usize,
    pub rule: &'static str,
    pub what: String,
}

/// One act declaration: a line matching `pattern` (a small regex, see `Pattern`) touches `resource` in `mode`.
#[derive(Clone, Debug)]
pub struct Act {
    pub resource: String,
    pub mode: Mode,
    pub pattern: Pattern,
}

/// The declarations of a project.
#[derive(Clone, Debug, Default)]
pub struct Decls {
    /// lock path as written (quotes removed) -> resource name
    pub paths: BTreeMap<String, String>,
    pub acts: Vec<Act>,
}

/// Reads `.assay-locks`. A malformed line is a named refusal, never skipped.
pub fn parse_decls(text: &str) -> Result<Decls, String> {
    let mut d = Decls::default();
    for (i, raw) in text.lines().enumerate() {
        let l = raw.trim();
        if l.is_empty() || l.starts_with('#') {
            continue;
        }
        let mut w = l.splitn(2, char::is_whitespace);
        let kind = w.next().unwrap_or("");
        let rest = w.next().unwrap_or("").trim();
        match kind {
            "resource" => {
                let mut it = rest.split_whitespace();
                let name = it.next().ok_or(format!(".assay-locks line {}: resource without a name", i + 1))?;
                let paths: Vec<&str> = it.collect();
                if paths.is_empty() {
                    return Err(format!(".assay-locks line {}: resource {name} names no lock path", i + 1));
                }
                for p in paths {
                    if let Some(old) = d.paths.insert(unquote(p), name.to_string()) {
                        return Err(format!(".assay-locks line {}: lock path {p} already belongs to {old}", i + 1));
                    }
                }
            }
            "act" => {
                let mut it = rest.splitn(3, char::is_whitespace);
                let (name, mode, pat) = (it.next().unwrap_or(""), it.next().unwrap_or(""), it.next().unwrap_or("").trim());
                let mode = mode_of(mode).ok_or(format!(".assay-locks line {}: act mode must be shared or exclusive", i + 1))?;
                if pat.is_empty() {
                    return Err(format!(".assay-locks line {}: act {name} has no pattern", i + 1));
                }
                let pattern = Pattern::new(pat).map_err(|e| format!(".assay-locks line {}: {e}", i + 1))?;
                d.acts.push(Act { resource: name.to_string(), mode, pattern });
            }
            other => return Err(format!(".assay-locks line {}: unknown kind « {other} » (resource, act)", i + 1)),
        }
    }
    let known: BTreeSet<&String> = d.paths.values().collect();
    if let Some(a) = d.acts.iter().find(|a| !known.contains(&a.resource)) {
        return Err(format!(".assay-locks: act on {} which no resource declares", a.resource));
    }
    Ok(d)
}

fn mode_of(s: &str) -> Option<Mode> {
    match s {
        "shared" => Some(Mode::Shared),
        "exclusive" => Some(Mode::Exclusive),
        _ => None,
    }
}

fn unquote(s: &str) -> String {
    s.trim().trim_matches('"').to_string()
}

/// A small regular expression: literal characters, `.` (any), `*` and `+` after an atom, `^` and `$` anchors,
/// `|` alternatives, `\` escapes. Enough for act lines; zero external crates.
#[derive(Clone, Debug)]
pub struct Pattern {
    alts: Vec<Vec<Atom>>,
}

#[derive(Clone, Debug)]
struct Atom {
    c: Option<char>, // None = any
    rep: Rep,
    anchor: Option<char>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Rep {
    One,
    Star,
    Plus,
}

impl Pattern {
    pub fn new(p: &str) -> Result<Pattern, String> {
        let mut alts = Vec::new();
        for alt in split_alts(p) {
            let mut atoms: Vec<Atom> = Vec::new();
            let mut ch = alt.chars().peekable();
            while let Some(c) = ch.next() {
                let atom = match c {
                    '\\' => Atom { c: Some(ch.next().ok_or("pattern ends with a backslash")?), rep: Rep::One, anchor: None },
                    '.' => Atom { c: None, rep: Rep::One, anchor: None },
                    '^' | '$' => Atom { c: None, rep: Rep::One, anchor: Some(c) },
                    '*' | '+' => {
                        let last = atoms.last_mut().ok_or("pattern repeats nothing")?;
                        if last.anchor.is_some() || last.rep != Rep::One {
                            return Err("pattern repeats an anchor or a repeat".to_string());
                        }
                        last.rep = if c == '*' { Rep::Star } else { Rep::Plus };
                        continue;
                    }
                    _ => Atom { c: Some(c), rep: Rep::One, anchor: None },
                };
                atoms.push(atom);
            }
            alts.push(atoms);
        }
        Ok(Pattern { alts })
    }

    /// True when the pattern matches somewhere in `s`.
    pub fn find(&self, s: &str) -> bool {
        let v: Vec<char> = s.chars().collect();
        self.alts.iter().any(|a| (0..=v.len()).any(|i| here(a, &v, i)))
    }
}

fn split_alts(p: &str) -> Vec<String> {
    let (mut out, mut cur, mut esc) = (Vec::new(), String::new(), false);
    for c in p.chars() {
        if esc {
            cur.push('\\');
            cur.push(c);
            esc = false;
        } else if c == '\\' {
            esc = true;
        } else if c == '|' {
            out.push(std::mem::take(&mut cur));
        } else {
            cur.push(c);
        }
    }
    if esc {
        cur.push('\\');
    }
    out.push(cur);
    out
}

fn here(a: &[Atom], v: &[char], i: usize) -> bool {
    let Some((first, rest)) = a.split_first() else { return true };
    let one = |j: usize| j < v.len() && first.c.is_none_or(|c| c == v[j]);
    match (first.anchor, first.rep) {
        (Some('^'), _) => i == 0 && here(rest, v, i),
        (Some(_), _) => i == v.len() && here(rest, v, i),
        (None, Rep::One) => one(i) && here(rest, v, i + 1),
        (None, rep) => {
            let mut j = i;
            if rep == Rep::Plus {
                if !one(j) {
                    return false;
                }
                j += 1;
            }
            loop {
                if here(rest, v, j) {
                    return true;
                }
                if !one(j) {
                    return false;
                }
                j += 1;
            }
        }
    }
}

/// A line as code: a whole-line comment is empty, a trailing ` # comment` is dropped, single-quoted text is blanked
/// (a pattern, never a call).
pub fn code_of(line: &str) -> String {
    let t = line.trim_start();
    if t.starts_with('#') {
        return String::new();
    }
    let (mut out, mut q, mut dq, mut prev) = (String::new(), false, false, ' ');
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        if c == '\\' && !q {
            // An escaped quote is text, never a quote: kept as a neutral mark so no later reader toggles on it.
            out.push('\\');
            match chars.next() {
                Some('"' | '\'' | '\\') => out.push('\u{1}'),
                Some(n) => out.push(n),
                None => {}
            }
            prev = 'x';
            continue;
        }
        if q {
            if c == '\'' {
                q = false;
                out.push('\'');
            }
        } else if c == '\'' && !dq {
            q = true;
            out.push('\'');
        } else if c == '"' {
            dq = !dq;
            out.push(c);
        } else if c == '#' && !dq && prev.is_whitespace() {
            break;
        } else {
            out.push(c);
        }
        prev = c;
    }
    out
}

/// One `flock` call read from a line segment.
#[derive(Clone, Debug, PartialEq)]
struct Flock {
    wait: Wait,
    mode: Mode,
    unlock: bool,
    target: Target,
    /// `flock … PATH command`: the command runs under the lock, the lock is gone after the segment
    runs_command: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Wait {
    Never,
    Bounded,
    Forever,
}

#[derive(Clone, Debug, PartialEq)]
enum Target {
    Fd(u32),
    Path(String),
}

fn words(seg: &str) -> Vec<String> {
    let (mut out, mut cur, mut dq) = (Vec::new(), String::new(), false);
    for c in seg.chars() {
        if c == '"' {
            dq = !dq;
            cur.push(c);
        } else if c.is_whitespace() && !dq {
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
        } else {
            cur.push(c);
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn parse_flock(seg: &str) -> Option<Flock> {
    let w = words(seg);
    let at = w.iter().position(|x| x == "flock")?;
    let mut f = Flock { wait: Wait::Forever, mode: Mode::Exclusive, unlock: false, target: Target::Fd(0), runs_command: false };
    let mut i = at + 1;
    while i < w.len() && w[i].starts_with('-') {
        let o = w[i].as_str();
        match o {
            "--nonblock" => f.wait = Wait::Never,
            "--timeout" | "--wait" => {
                f.wait = Wait::Bounded;
                i += 1;
            }
            "--unlock" => f.unlock = true,
            "--shared" => f.mode = Mode::Shared,
            "--exclusive" => f.mode = Mode::Exclusive,
            _ if o.starts_with("--") => {}
            _ => {
                let mut takes_value = false;
                for c in o[1..].chars() {
                    match c {
                        'n' => f.wait = Wait::Never,
                        'w' | 'E' => {
                            if c == 'w' {
                                f.wait = Wait::Bounded;
                            }
                            takes_value = true;
                        }
                        'u' => f.unlock = true,
                        's' => f.mode = Mode::Shared,
                        'x' | 'e' => f.mode = Mode::Exclusive,
                        _ => {}
                    }
                }
                if takes_value {
                    i += 1;
                }
            }
        }
        i += 1;
    }
    let t = w.get(i)?;
    f.target = match t.parse::<u32>() {
        Ok(n) => Target::Fd(n),
        Err(_) => {
            f.runs_command = w.len() > i + 1;
            Target::Path(unquote(t))
        }
    };
    Some(f)
}

/// Splits a line of code into the segments the shell runs in order (`;`, `&&`, `||`, `|`, `{`, `(`), quotes kept.
fn segments(code: &str) -> Vec<String> {
    let (mut out, mut cur, mut dq, mut sq) = (Vec::new(), String::new(), false, false);
    let v: Vec<char> = code.chars().collect();
    let mut i = 0;
    while i < v.len() {
        let c = v[i];
        if c == '"' && !sq {
            dq = !dq;
        } else if c == '\'' && !dq {
            sq = !sq;
        }
        // WARNING: the `&` of a redirection (`8>&-`, `2>&1`, `<&3`, `&>f`) is never a cut: cutting there hid every
        // `exec N>&-` release, the lock stayed held to the end of the script (public CI red, 2026-12-21).
        let redirection = c == '&' && (i > 0 && matches!(v[i - 1], '>' | '<') || v.get(i + 1) == Some(&'>'));
        let cut = !dq && !sq && !redirection && matches!(c, ';' | '|' | '&' | '{' | '(' | ')' | '}');
        if cut {
            if !cur.trim().is_empty() {
                out.push(std::mem::take(&mut cur));
            } else {
                cur.clear();
            }
        } else {
            cur.push(c);
        }
        i += 1;
    }
    if !cur.trim().is_empty() {
        out.push(cur);
    }
    out
}

fn leaves(code: &str) -> bool {
    words(code).iter().any(|w| matches!(w.trim_end_matches(';'), "continue" | "exit" | "return" | "break"))
}

/// `exec N> PATH`, `exec N>PATH`, `N>PATH` after a group: the fd it opens and its path.
fn opens(seg: &str) -> Vec<(u32, String)> {
    let mut out = Vec::new();
    let w = words(seg);
    for (k, x) in w.iter().enumerate() {
        let digits: String = x.chars().take_while(|c| c.is_ascii_digit()).collect();
        if digits.is_empty() {
            continue;
        }
        let rest = &x[digits.len()..];
        if !rest.starts_with('>') || rest.starts_with(">&") {
            continue;
        }
        let path = if rest.len() > 1 { rest[1..].to_string() } else { w.get(k + 1).cloned().unwrap_or_default() };
        if let Ok(n) = digits.parse() {
            if !path.is_empty() {
                out.push((n, unquote(&path)));
            }
        }
    }
    out
}

fn closes(seg: &str) -> Vec<u32> {
    words(seg)
        .iter()
        .filter_map(|x| x.strip_suffix(">&-").and_then(|d| d.parse().ok()))
        .collect()
}

/// A stretch of a script with its own lock state: a function body, a `case` arm, or a whole script. `needs` = what
/// its CALLER holds (a `# needs-lock:` annotation on its header line, or alone near the top for a whole script).
#[derive(Clone, Debug)]
struct Region {
    /// function or arm name; empty for a whole script
    name: String,
    start: usize,
    end: usize,
    needs: Option<(String, Mode)>,
    kind: Kind,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Function,
    Arm,
    Script,
}

fn needs_lock(line: &str) -> Option<(String, Mode)> {
    let at = line.find("# needs-lock:")?;
    let mut it = line[at + 13..].split_whitespace();
    let r = it.next()?.to_string();
    let m = mode_of(it.next()?)?;
    Some((r, m))
}

/// `{` minus `}` outside quotes: 0 on a one-line function.
fn brace_depth(code: &str) -> i32 {
    let (mut d, mut dq, mut sq) = (0, false, false);
    for c in code.chars() {
        match c {
            '"' if !sq => dq = !dq,
            '\'' if !dq => sq = !sq,
            '{' if !dq && !sq => d += 1,
            '}' if !dq && !sq => d -= 1,
            _ => {}
        }
    }
    d
}

/// `name() {`: the function's name.
fn function_head(code: &str) -> Option<&str> {
    let t = code.trim_start();
    let at = t.find("()")?;
    let name = &t[..at];
    let ok = !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    (ok && t[at + 2..].trim_start().starts_with('{')).then_some(name)
}

/// `pattern)` opening a `case` arm: its first alternative.
fn arm_head(code: &str) -> Option<String> {
    let t = code.trim_start();
    let close = t.find(')')?;
    let pat = &t[..close];
    let ok = !pat.is_empty() && !pat.contains(['(', ' ', '"', '$', '=', '[']);
    ok.then(|| pat.split('|').next().unwrap_or(pat).to_string())
}

fn regions(lines: &[&str]) -> Vec<Region> {
    let codes: Vec<String> = lines.iter().map(|l| code_of(l)).collect();
    let mut out = Vec::new();
    // A whole script whose caller holds a lock: the annotation alone on a comment line near the top.
    if let Some(i) = lines.iter().take(20).position(|l| l.trim_start().starts_with("# needs-lock:")) {
        out.push(Region { name: String::new(), start: 0, end: lines.len().saturating_sub(1), needs: needs_lock(lines[i]), kind: Kind::Script });
    }
    let mut cases = 0usize;
    let mut arm_until = None::<usize>;
    for (i, code) in codes.iter().enumerate() {
        let t = code.trim();
        if let Some(name) = function_head(code) {
            // The body ends where its braces balance again, continuation lines (`\`) and one-liners included.
            let mut depth = 0;
            let end = (i..lines.len())
                .find(|&j| {
                    depth += brace_depth(&codes[j]);
                    depth <= 0
                })
                .unwrap_or(lines.len() - 1);
            out.push(Region { name: name.to_string(), start: i, end, needs: needs_lock(lines[i]), kind: Kind::Function });
            continue;
        }
        if t.starts_with("case ") && t.ends_with(" in") {
            cases += 1;
            continue;
        }
        if t == "esac" || t.starts_with("esac ") || t.starts_with("esac;") {
            cases = cases.saturating_sub(1);
            continue;
        }
        if cases > 0 && arm_until.is_none_or(|u| i > u) {
            if let Some(name) = arm_head(code) {
                let end = (i..lines.len()).find(|&j| codes[j].trim_end().ends_with(";;") || codes[j].contains(";; ")).unwrap_or(lines.len() - 1);
                arm_until = Some(end);
                out.push(Region { name, start: i, end, needs: needs_lock(lines[i]), kind: Kind::Arm });
            }
        }
    }
    out
}

/// True when `seg` (a `flock` segment of `code`) comes right after a `{` or `(` that opens a group.
fn opens_group(code: &str, seg: &str) -> bool {
    code.find(seg.trim()).is_some_and(|at| code[..at].trim_end().ends_with(['{', '(']))
}

fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// Lock state along one stretch: which resource each fd names, which resources are held and how.
#[derive(Clone, Default)]
struct State {
    fds: BTreeMap<u32, String>,
    held: BTreeMap<String, Mode>,
}

fn hold(held: &mut BTreeMap<String, Mode>, r: &str, m: Mode) {
    let now = held.get(r).copied().map_or(m, |h| h.max(m));
    held.insert(r.to_string(), now);
}

/// The calls a segment makes of a needs-lock region: (resource, mode, what).
fn calls_in(seg: &str, path: &str, i: usize, all: &[(String, Region)]) -> Vec<(String, Mode, String)> {
    let w: Vec<String> = words(seg).into_iter().map(|x| x.trim_matches('"').to_string()).collect();
    let mut v = Vec::new();
    for (p, r) in all {
        let Some((res, mode)) = &r.needs else { continue };
        let me = file_name(p);
        // A path that runs the script, never an assignment that only names it (`V="$root/vm_start.sh"`).
        let named = |x: &String| file_name(x) == me && !x.contains('=');
        let hit = match r.kind {
            Kind::Script => p != path && w.iter().enumerate().any(|(k, x)| named(x) && (k == 0 || matches!(w[k - 1].as_str(), "sh" | "bash" | "exec" | "."))),
            Kind::Arm => w.windows(2).any(|x| named(&x[0]) && x[1] == r.name),
            Kind::Function => {
                (p != path && w.windows(2).any(|x| named(&x[0]) && x[1] == r.name))
                    || (p == path && w.first().is_some_and(|x| *x == r.name) && !(r.start <= i && i <= r.end))
            }
        };
        if hit {
            let shown = if r.name.is_empty() { me.to_string() } else { format!("{me} {}", r.name) };
            v.push((res.clone(), *mode, format!("call of {shown}")));
        }
    }
    v
}

/// Judges every script against the declarations. `scripts` = (path as named, text).
pub fn judge(decls: &Decls, scripts: &[(String, String)]) -> Vec<Finding> {
    let mut found = Vec::new();
    let mut all: Vec<(String, Region)> = Vec::new();
    for (path, text) in scripts {
        let lines: Vec<&str> = text.lines().collect();
        for r in regions(&lines) {
            if let Some((res, _)) = &r.needs {
                if !decls.paths.values().any(|v| v == res) {
                    found.push(Finding { file: path.clone(), line: r.start + 1, rule: "R1", what: format!("needs-lock names {res}, which no resource declares") });
                }
            }
            all.push((path.clone(), r));
        }
    }
    let mut order: BTreeMap<(String, String), (String, usize)> = BTreeMap::new();
    for (path, text) in scripts {
        let lines: Vec<&str> = text.lines().collect();
        let codes: Vec<String> = lines.iter().map(|l| code_of(l)).collect();
        let mine: Vec<&Region> = all.iter().filter(|(p, _)| p == path).map(|(_, r)| r).collect();
        let mut st = State::default();
        if let Some((r, m)) = mine.iter().find(|r| r.kind == Kind::Script).and_then(|r| r.needs.clone()) {
            hold(&mut st.held, &r, m);
        }
        // Stretches entered and not yet left: (last line, state to give back), innermost last.
        let mut stack: Vec<(usize, State)> = Vec::new();
        // A group's lock (`( flock 8 … ) 8>f`) is let go where the group closes.
        let mut drops: Vec<(usize, String)> = Vec::new();
        for (i, code) in codes.iter().enumerate() {
            for r in mine.iter().filter(|r| r.start == i && r.kind != Kind::Script) {
                stack.push((r.end, st.clone()));
                if r.kind == Kind::Function {
                    st.held.clear();
                }
                if let Some((res, m)) = &r.needs {
                    hold(&mut st.held, res, *m);
                }
            }
            if !code.trim().is_empty() {
                let leave = leaves(code);
                // The innermost stretch holding this line whose caller hands a lock down.
                let handed = mine.iter().filter(|r| r.start <= i && i <= r.end && r.needs.is_some()).max_by_key(|r| r.start).and_then(|r| r.needs.as_ref()).map(|n| n.0.clone());
                // Group redirections closing on this line or below (`{ flock 7 …` … `} 7>"$f"`): fd -> (path, line).
                let mut later: BTreeMap<u32, (String, usize)> = BTreeMap::new();
                for (j, c) in codes.iter().enumerate().skip(i).take(30) {
                    for (n, p) in segments(c).iter().flat_map(|s| opens(s)) {
                        let group = [format!(") {n}>"), format!("}} {n}>"), format!("){n}>"), format!("}}{n}>")].iter().any(|g| c.contains(g.as_str()));
                        if group {
                            later.entry(n).or_insert((p, j));
                        }
                    }
                }
                let mut line_held = st.held.clone();
                for seg in segments(code) {
                    for (n, p) in opens(&seg) {
                        // `exec N> FILE` on an fd that holds a lock closes the old open file: the lock goes with it.
                        if seg.contains("exec") {
                            if let Some(old) = st.fds.get(&n).cloned() {
                                line_held.remove(&old);
                                if !leave {
                                    st.held.remove(&old);
                                }
                            }
                        }
                        match decls.paths.get(&p) {
                            Some(r) => {
                                st.fds.insert(n, r.clone());
                            }
                            None if seg.contains("exec") => {
                                st.fds.remove(&n);
                            }
                            None => {}
                        }
                    }
                    for n in closes(&seg) {
                        if let Some(r) = st.fds.get(&n).cloned() {
                            line_held.remove(&r);
                            if !leave {
                                st.held.remove(&r);
                                st.fds.remove(&n);
                            }
                        }
                    }
                    if let Some(f) = parse_flock(&seg) {
                        let (resource, group_end, shown) = match &f.target {
                            Target::Path(p) => (decls.paths.get(p).cloned(), None, p.clone()),
                            // A group lock opens its group on this line (`{ flock 7` or `( flock 8`): an fd number
                            // reused by a group further down never names an fd this script opened with `exec`.
                            Target::Fd(n) => match (st.fds.get(n), later.get(n).filter(|_| opens_group(code, &seg) || !st.fds.contains_key(n))) {
                                (_, Some((p, j))) =>(decls.paths.get(p).cloned(), Some(*j), p.clone()),
                                (Some(r), None) => (Some(r.clone()), None, format!("fd {n}")),
                                (None, None) => (None, None, format!("fd {n} (opened nowhere this file shows)")),
                            },
                        };
                        if !f.unlock && f.wait == Wait::Forever {
                            found.push(Finding { file: path.clone(), line: i + 1, rule: "R5", what: format!("lock wait without end on {shown} (flock without -n, -u or -w)") });
                        }
                        // An fd the caller handed down inside a needs-lock stretch is that stretch's own lock.
                        let resource = resource.or_else(|| if matches!(f.target, Target::Fd(_)) { handed.clone() } else { None });
                        match resource {
                            None => found.push(Finding { file: path.clone(), line: i + 1, rule: "R1", what: format!("lock on {shown}, which no resource of .assay-locks declares") }),
                            Some(r) if f.unlock => {
                                line_held.remove(&r);
                                if !leave {
                                    st.held.remove(&r);
                                }
                            }
                            Some(r) => {
                                // « Look then act »: `flock -n FILE true` lets go at once and holds nothing.
                                let probe = matches!(&f.target, Target::Path(_)) && words(&seg).last().is_some_and(|w| w == "true");
                                if !probe {
                                    for h in line_held.keys().filter(|h| **h != r) {
                                        order.entry((h.clone(), r.clone())).or_insert((path.clone(), i + 1));
                                    }
                                    line_held.insert(r.clone(), f.mode);
                                    // `flock … FILE command`: the lock lives as long as that command, never after.
                                    // `if …; then flock …; fi` on one line: taken on ONE path, never past the `fi`.
                                    let s = seg.trim();
                                    let at = code.find(s).unwrap_or(0) + s.find("flock").unwrap_or(0);
                                    let branch = words(&code[..at + 1]).iter().any(|w| matches!(w.trim_end_matches(';'), "then" | "else" | "do"))
                                        && words(&code[at..]).iter().any(|w| matches!(w.trim_end_matches(';'), "fi" | "done"));
                                    if !f.runs_command && !branch {
                                        st.held.insert(r.clone(), f.mode);
                                        if let Some(j) = group_end {
                                            drops.push((j, r.clone()));
                                        }
                                    }
                                }
                            }
                        }
                    }
                    let mut need: Vec<(String, Mode, String, &'static str)> = Vec::new();
                    if parse_flock(&seg).is_none() {
                        for a in decls.acts.iter().filter(|a| a.pattern.find(&seg)) {
                            need.push((a.resource.clone(), a.mode, format!("act on {}", a.resource), "R2"));
                        }
                    }
                    for (r, m, w) in calls_in(&seg, path, i, &all) {
                        need.push((r, m, w, "R3"));
                    }
                    for (r, m, w, rule) in need {
                        match line_held.get(&r) {
                            Some(h) if *h >= m => {}
                            Some(_) => found.push(Finding { file: path.clone(), line: i + 1, rule, what: format!("{w} needs the {r} lock exclusive but holds it shared") }),
                            None => found.push(Finding { file: path.clone(), line: i + 1, rule, what: format!("{w} without the {r} lock") }),
                        }
                    }
                }
            }
            drops.retain(|(j, r)| {
                if *j == i {
                    st.held.remove(r);
                }
                *j != i
            });
            while stack.last().is_some_and(|(end, _)| *end <= i) {
                if let Some((_, back)) = stack.pop() {
                    st = back;
                }
            }
        }
    }
    for ((a, b), (f, l)) in &order {
        if let Some((f2, l2)) = order.get(&(b.clone(), a.clone())) {
            if a < b {
                found.push(Finding { file: f.clone(), line: *l, rule: "R4", what: format!("{a} then {b} here, {b} then {a} in {f2}:{l2}: deadlock") });
            }
        }
    }
    found.sort();
    found.dedup();
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d() -> Decls {
        parse_decls("resource vm $VERROU_VM\nresource zone $Z/.verrou\nact vm exclusive kill \"\\$p\"\nact zone exclusive rm -rf \"\\$Z\"\nact zone shared cargo ").unwrap()
    }
    fn run(text: &str) -> Vec<(&'static str, usize)> {
        judge(&d(), &[("x.sh".to_string(), text.to_string())]).into_iter().map(|f| (f.rule, f.line)).collect()
    }

    #[test]
    fn an_act_under_its_lock_passes_and_a_look_then_act_is_red() {
        assert!(run("exec 9>\"$VERROU_VM\"; flock -n 9 || exit 0\nkill \"$p\"\n").is_empty());
        assert_eq!(run("flock -n \"$VERROU_VM\" true || exit 0\nkill \"$p\"\n"), vec![("R2", 2)]);
        assert_eq!(run("kill \"$p\"\n"), vec![("R2", 1)]);
    }

    #[test]
    fn a_shared_lock_never_covers_an_exclusive_act() {
        assert_eq!(run("exec 8> \"$Z/.verrou\"\nflock -w 5 -s 8\nrm -rf \"$Z\"\ncargo build\n"), vec![("R2", 3)]);
        assert!(run("exec 8> \"$Z/.verrou\"\nflock -w 5 -x 8\nrm -rf \"$Z\"\ncargo build\n").is_empty());
    }

    /// The `&` of a redirection stays inside its command; a background `&` and `&&` still cut. Sabotage: `&` cut
    /// everywhere (the original), `exec 8>&-` never released anything.
    #[test]
    fn a_redirection_ampersand_never_cuts_a_command() {
        let s = |c: &str| segments(c).iter().map(|x| x.trim().to_string()).collect::<Vec<String>>();
        assert_eq!(s("exec 8>&-; x"), vec!["exec 8>&-", "x"]);
        assert_eq!(s("a 2>&1 && b &>f"), vec!["a 2>&1", "b &>f"]);
        assert_eq!(s("a <&3 & b"), vec!["a <&3", "b"]);
    }

    /// The shell closes the old open file when `exec N>` reopens fd N: its lock is gone. Sabotage: the reopen kept
    /// the lock (CI red 2026-12-21, drawn script `flock -x 8` then `exec 8> "$Z/.verrou"` then `rm -rf "$Z"`).
    #[test]
    fn reopening_a_locked_fd_lets_its_lock_go() {
        let t = "exec 8> \"$Z/.verrou\"\nflock -w 5 -x 8 || exit 3\nexec 8> \"$Z/.verrou\"\nrm -rf \"$Z\"\n";
        assert_eq!(run(t), vec![("R2", 4)]);
    }

    #[test]
    fn a_release_that_leaves_never_changes_the_path_that_goes_on() {
        let t = "exec 8> \"$Z/.verrou\"\nflock -w 5 -s 8\nif x; then exec 8>&-; continue; fi\ncargo build\nexec 8>&-\ncargo build\n";
        assert_eq!(run(t), vec![("R2", 6)]);
    }

    #[test]
    fn every_wait_ends_and_every_lock_is_declared() {
        assert_eq!(run("exec 9>\"$VERROU_VM\"; flock 9\n"), vec![("R5", 1)]);
        assert_eq!(run("exec 7>\"$other\"; flock -n 7\n"), vec![("R1", 1)]);
        assert!(run("exec 9>\"$VERROU_VM\"; flock -w \"$T\" 9 || abandon\nflock -u 9\n").is_empty());
        assert!(run("p() { ( flock -w 3 9 || exit 3; kill \"$p\" ) 9>\"$VERROU_VM\"; }\n").is_empty());
    }

    #[test]
    fn a_needs_lock_region_is_held_inside_and_judged_at_each_call() {
        let lib = "case \"$1\" in\nevincer) # needs-lock: zone exclusive\n  rm -rf \"$Z\" ;;\nlire) cat x ;;\nesac\nvider() { # needs-lock: zone exclusive\n  rm -rf \"$Z\"\n}\nvider\n".to_string();
        let good = "exec 8> \"$Z/.verrou\"; flock -w 5 -x 8 || exit 3; sh outils/chantier.sh evincer\n".to_string();
        let shared = "exec 8> \"$Z/.verrou\"; flock -w 5 -s 8 || exit 3; sh outils/chantier.sh evincer\n".to_string();
        let bad = "sh outils/chantier.sh evincer; sh outils/chantier.sh lire\n".to_string();
        let j = |c: &str| judge(&d(), &[("outils/chantier.sh".into(), lib.clone()), ("compiler.sh".into(), c.to_string())]).into_iter().map(|f| (f.file, f.rule, f.line)).collect::<Vec<_>>();
        // In its own file, a call of the needs-lock function without the lock is judged too (line 9).
        let own = ("outils/chantier.sh".to_string(), "R3", 9);
        assert_eq!(j(&good), vec![own.clone()]);
        assert_eq!(j(&shared), vec![("compiler.sh".to_string(), "R3", 1), own.clone()]);
        assert_eq!(j(&bad), vec![("compiler.sh".to_string(), "R3", 1), own]);
    }

    #[test]
    fn a_whole_script_can_need_its_callers_lock_and_a_function_starts_with_nothing_held() {
        let starter = "#!/bin/sh\n# needs-lock: vm exclusive\nkill \"$p\"\nflock -n 9 || exit 0\n".to_string();
        let caller = "exec 9>\"$VERROU_VM\"; flock -w 1 9 || exit 3\nsh ./vm_start.sh\nf() {\n  kill \"$p\"\n}\nkill \"$p\"\n".to_string();
        let f = judge(&d(), &[("vm_start.sh".into(), starter), ("lancer.sh".into(), caller)]);
        let got: Vec<(&str, &'static str, usize)> = f.iter().map(|x| (x.file.as_str(), x.rule, x.line)).collect();
        // Line 4 of the caller: a function body never inherits what the code around its definition holds.
        assert_eq!(got, vec![("lancer.sh", "R2", 4)], "{f:?}");
        let bare = judge(&d(), &[("vm_start.sh".into(), "# needs-lock: vm exclusive\n".into()), ("x.sh".into(), "sh vm_start.sh\necho vm_start.sh\nV=\"$r/vm_start.sh\"\n".into())]);
        assert_eq!(bare.iter().map(|x| (x.rule, x.line)).collect::<Vec<_>>(), vec![("R3", 1)]);
        // A function written on two lines (`\`) ends there: the code after it keeps its own lock.
        let t = "exec 9>\"$VERROU_VM\"; flock -w 1 9 || exit 3\nf() { echo a \\\n  b; }\nkill \"$p\"\n";
        assert!(run(t).is_empty(), "{:?}", run(t));
    }

    #[test]
    fn a_group_lock_ends_where_the_group_closes() {
        let t = "{ flock -n 9 || echo busy; flock -w 1 9 || exit 3\n  kill \"$p\"\n} 9>\"$VERROU_VM\"\nkill \"$p\"\np() { ( flock -w 1 9 || exit 3; kill \"$p\" ) 9>\"$VERROU_VM\"; }\n";
        assert_eq!(run(t), vec![("R2", 4)]);
    }

    #[test]
    fn two_locks_in_opposite_orders_are_a_deadlock() {
        let a = "exec 9>\"$VERROU_VM\"; flock -w 1 9 || exit 3\nexec 8>\"$Z/.verrou\"; flock -w 1 8 || exit 3\n";
        let b = "exec 8>\"$Z/.verrou\"; flock -w 1 8 || exit 3\nexec 9>\"$VERROU_VM\"; flock -w 1 9 || exit 3\n";
        let f = judge(&d(), &[("a.sh".into(), a.into()), ("b.sh".into(), b.into())]);
        assert_eq!(f.iter().filter(|x| x.rule == "R4").count(), 1, "{f:?}");
    }

    #[test]
    fn a_lock_taken_in_a_one_line_branch_never_outlives_its_fi() {
        let t = "exec 8> \"$Z/.verrou\"\nif x; then flock -w 5 -x 8 || exit 3; rm -rf \"$Z\"; fi\ncargo build\n";
        assert_eq!(run(t), vec![("R2", 3)]);
        let held = "exec 8> \"$Z/.verrou\"\nif x; then flock -w 5 -x 8 || exit 3; rm -rf \"$Z\"; fi\nflock -w 5 -s 8 || exit 3\ncargo build\n";
        assert!(run(held).is_empty());
        // Every lock of the branch, not only the first one after `then`.
        let second = "exec 8> \"$Z/.verrou\"\nif x; then flock -w 5 -x 8 || exit 3; rm -rf \"$Z\"; flock -w 5 -s 8 || exit 3; fi\ncargo build\n";
        assert_eq!(run(second), vec![("R2", 3)]);
    }

    #[test]
    fn quoted_text_is_never_code_even_after_an_escaped_quote() {
        // `\"` inside double quotes is no quote: the single-quoted text after it stays a pattern, never an act.
        assert!(run("echo \"$l\" | grep -q \"a='x \\\"b=\" && has \"$l\" 'kill \"$p\"'\n").is_empty());
        assert_eq!(run("echo \"\\\"\"; kill \"$p\"\n"), vec![("R2", 1)]);
        assert!(code_of("  # kill \"$p\"").is_empty() && !code_of("x # kill \"$p\"").contains("kill"));
    }

    #[test]
    fn declarations_refuse_what_they_cannot_mean() {
        assert!(parse_decls("resource vm\n").is_err());
        assert!(parse_decls("act vm exclusive kill\n").is_err());
        assert!(parse_decls("resource vm $A\nact vm sometimes kill\n").is_err());
        assert!(parse_decls("resource vm $A\nresource zone $A\n").is_err());
        assert!(parse_decls("lock vm $A\n").is_err());
    }

    #[test]
    fn patterns_match_like_a_regex() {
        let p = Pattern::new("^kill \"\\$p\"|systemctl poweroff").unwrap();
        assert!(p.find("kill \"$p\"") && p.find("ssh 'sudo -n systemctl poweroff'") && !p.find(" kill \"$p\""));
        assert!(Pattern::new("a.*b$").unwrap().find("xaZZb") && !Pattern::new("a.*b$").unwrap().find("abc"));
        assert!(Pattern::new("ab+c").unwrap().find("abbc") && !Pattern::new("ab+c").unwrap().find("ac"));
        assert!(Pattern::new("*a").is_err());
    }

    /// 20,000 drawn scripts (fixed seed) of one resource: the analysis must say « act without its lock » exactly
    /// where an independent step-by-step simulation of the shell says the lock is not held in the mode needed.
    #[test]
    fn the_analysis_agrees_with_a_simulation_on_drawn_scripts() {
        let mut seed: u64 = 0x5eed_1234;
        let mut next = |n: u64| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) % n
        };
        let (mut kinds, mut reds) = ([0usize; 8], 0);
        for _ in 0..20_000 {
            let len = 1 + next(8) as usize;
            let (mut text, mut open, mut held, mut want) = (String::new(), false, None::<Mode>, Vec::new());
            for line in 1..=len {
                let k = next(8) as usize;
                kinds[k] += 1;
                match k {
                    0 => { text.push_str("exec 8> \"$Z/.verrou\"\n"); open = true; held = None; }
                    1 if open => { text.push_str("flock -w 5 -x 8 || exit 3\n"); held = Some(Mode::Exclusive); }
                    2 if open => { text.push_str("flock -w 5 -s 8 || exit 3\n"); held = Some(Mode::Shared); }
                    3 => { text.push_str("exec 8>&-\n"); open = false; held = None; }
                    4 => { text.push_str("rm -rf \"$Z\"\n"); if held != Some(Mode::Exclusive) { want.push(line); } }
                    5 => { text.push_str("cargo build\n"); if held.is_none() { want.push(line); } }
                    6 => { text.push_str("if x; then exec 8>&-; exit 3; fi\n"); }
                    7 => { text.push_str("flock -n \"$Z/.verrou\" true || exit 0\n"); }
                    _ => text.push_str("echo nothing\n"),
                }
            }
            let got: Vec<usize> = judge(&d(), &[("s.sh".into(), text.clone())]).into_iter().filter(|f| f.rule == "R2").map(|f| f.line).collect();
            assert_eq!(got, want, "script:\n{text}");
            reds += usize::from(!want.is_empty());
        }
        assert!(kinds.iter().all(|&k| k > 1000), "every kind of line drawn often: {kinds:?}");
        assert!(reds > 2000 && reds < 18_000, "both verdicts drawn often: {reds} red of 20000");
    }
}
