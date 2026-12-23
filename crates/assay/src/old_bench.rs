//! ZERO REGRESSION AGAINST THE ORIGINAL BENCH, proven by brute force (C3, C4, C5, C7, C10, C12, C14).
//!
//! assay replaced a bench written in shell (queue, test-time counter, full suite, automatic sabotage). Its five
//! decisions were first proven identical by a differential check that drove the old scripts and `assay probe`
//! side by side on drawn inputs. The old scripts are gone; their RULES live on here, each one rewritten as an
//! independent oracle (never calling the code it judges) and compared with assay on thousands of drawn cases
//! (fixed seed, replayable). WARNING: an oracle never moves to make a test green: a red here means assay now
//! decides differently from the rule the bench was built on (a test skipped, a test played for nothing, a quota
//! wrongly paid, a mutant on the wrong line). Change the oracle only with the operator's decision to change the
//! rule, and say so in CONTRACT.md.
//! Declared gaps, outside the draw (as in the original check): the date of a flaky entry (clock), a red message
//! with several spaces in a row (the old script collapsed them), a reading dated after `now` (never written), a
//! red-message limit shorter than « red without a message » (the old script never cut that default).

use crate::plan;
use assay_mutate::Rules;
use assay_queue::{Memory, Request, choose};
use assay_quota::{Reading, Settings, balance, cost, may_run, pay};
use assay_state::{Outcome, Verdict};
use std::collections::{HashMap, HashSet};

/// Deterministic generator (xorshift64*): the same seed replays the same cases, zero dependency.
struct Gen(u64);
impl Gen {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    fn chance(&mut self, percent: usize) -> bool {
        self.below(100) < percent
    }
    /// A random subset of `from`, in a random order, no name twice.
    fn some(&mut self, from: &[String], percent: usize) -> Vec<String> {
        let mut v: Vec<String> = from.iter().filter(|_| self.chance(percent)).cloned().collect();
        for i in (1..v.len()).rev() {
            v.swap(i, self.below(i + 1));
        }
        v
    }
}

const CASES: usize = 20_000;

fn names(n: usize) -> Vec<String> {
    (0..n).map(|i| format!("r{i:02}")).collect()
}

// ---------------------------------------------------------------------------------------------------------------
// 1. The foreground choice (the old `file.sh choisir`): candidates ranked 0 priority or never measured, 1 background
// red, 2 this change, 3 queue; sorted by rank, then estimate, then NAME (`sort -k1,1n -k2,2n` falls back to the whole
// line); a test keeps its first (strongest) place; rank 0 up to `first` budgets, the others while the budget holds,
// the first always passing; whatever does not fit goes to the queue in candidate order.
#[allow(clippy::too_many_arguments)]
fn old_choose(priority: &[String], sel: &[String], queued: &[String], red: &[String], exists: &dyn Fn(&str) -> bool, measured: &dyn Fn(&str) -> Vec<u64>, ceiling: &dyn Fn(&str) -> u64, budget: u64, first: u64) -> (Vec<String>, Vec<String>) {
    let mut lines: Vec<(u64, String)> = vec![];
    lines.extend(priority.iter().map(|p| (0, p.clone())));
    lines.extend(sel.iter().chain(queued).filter(|p| measured(p).is_empty()).map(|p| (0, p.clone())));
    lines.extend(red.iter().map(|p| (1, p.clone())));
    lines.extend(sel.iter().map(|p| (2, p.clone())));
    lines.extend(queued.iter().map(|p| (3, p.clone())));
    let mut c: Vec<(u64, u64, String)> = lines
        .into_iter()
        .filter(|(_, p)| exists(p))
        .map(|(r, p)| {
            let d = measured(&p).into_iter().fold(None, |m: Option<u64>, x| Some(m.map_or(x, |m| m.max(x)))).unwrap_or_else(|| ceiling(&p));
            (r, d, p)
        })
        .collect();
    c.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)).then_with(|| format!("{} {} {}", a.0, a.1, a.2).cmp(&format!("{} {} {}", b.0, b.1, b.2))));
    let mut seen = HashSet::new();
    let (mut front, mut back) = (vec![], vec![]);
    let (mut z, mut s, mut n, mut nz) = (0u64, 0u64, 0u64, 0u64);
    for (r, d, p) in c {
        if !seen.insert(p.clone()) {
            continue;
        }
        let fits = if r == 0 { z + d <= first * budget || nz == 0 } else { s + d <= budget || n == 0 };
        if fits {
            if r == 0 {
                z += d;
                nz += 1;
            }
            s += d;
            n += 1;
            front.push(p);
        } else {
            back.push(p);
        }
    }
    (front, back)
}

#[test]
fn the_foreground_choice_equals_the_original_queue_on_twenty_thousand_cases() {
    let mut g = Gen(0x5EED_0001);
    let all = names(12);
    let (mut empty_back, mut some_back, mut rank0_over) = (0, 0, 0);
    for case in 0..CASES {
        let gone: HashSet<String> = all.iter().filter(|_| g.chance(8)).cloned().collect();
        let mut times: HashMap<String, Vec<u64>> = HashMap::new();
        let mut ceilings: HashMap<String, u64> = HashMap::new();
        for t in &all {
            let k = if g.chance(25) { 0 } else { 1 + g.below(3) };
            // Equal durations on purpose: the name must break the tie.
            times.insert(t.clone(), (0..k).map(|_| 1_000 * (1 + g.below(12)) as u64).collect());
            ceilings.insert(t.clone(), 1_000 * (5 + g.below(60)) as u64);
        }
        let (priority, sel, queued, red) = (g.some(&all, 10), g.some(&all, 30), g.some(&all, 40), g.some(&all, 15));
        // One case in three, a budget large enough for everything: the « all in front » answer is drawn too.
        let span = if g.chance(33) { 900 } else { 40 };
        let budget = 1_000 * (1 + g.below(span)) as u64;
        let exists = |t: &str| !gone.contains(t);
        let measured = |t: &str| times[t].clone();
        let ceiling = |t: &str| ceilings[t];
        let r = Request { budget_ms: budget, first_rank_budgets: 4, priority: &priority, selection: &sel, queued: &queued, queued_red: &red, exists: &exists, measured: &measured, ceiling_ms: &ceiling, lanes: 1, all: false };
        let want = old_choose(&priority, &sel, &queued, &red, &exists, &measured, &ceiling, budget, 4);
        assert_eq!(choose(&r), want, "case {case}: budget {budget}, priority {priority:?}, selection {sel:?}, queued {queued:?}, red {red:?}");
        if want.1.is_empty() { empty_back += 1 } else { some_back += 1 }
        if want.0.len() > 1 && priority.iter().any(|p| exists(p)) { rank0_over += 1 }
    }
    assert!(empty_back > 1_000 && some_back > 1_000 && rank0_over > 1_000, "every kind of answer drawn: {empty_back} all in front, {some_back} queued, {rank0_over} with rank 0");
}

// ---------------------------------------------------------------------------------------------------------------
// 2. What a run leaves behind (the old `file.sh noter`): a test played leaves the queue and the reds; green = its
// duration first of its last three, its red under the SAME code key makes it FLAKY (once, red message kept); red =
// background red, its red key rewritten (only with a key); unknown = back in the queue, never green.
fn old_record(m: &mut Memory, outs: &[Outcome], key: &str, date: &str, chars: usize) {
    let first_word = |l: &str| l.split(' ').next().unwrap_or("").to_string();
    for o in outs {
        let p = o.test.as_str();
        m.queued.retain(|x| x != p);
        m.queued_red.retain(|x| x != p);
        match o.verdict {
            Verdict::Green => {
                let old: Vec<String> = m.durations.iter().rev().find(|l| first_word(l) == p).map(|l| l.split(' ').skip(1).take(2).map(str::to_string).collect()).unwrap_or_default();
                m.durations.retain(|l| first_word(l) != p);
                let mut line = format!("{p} {}", o.millis);
                for v in old {
                    line = format!("{line} {v}");
                }
                m.durations.push(line);
                let red = m.red_keys.iter().find(|l| !key.is_empty() && first_word(l) == p && l.split(' ').nth(1) == Some(key));
                let message = red.map(|l| l.split(' ').skip(2).collect::<Vec<_>>().join(" ")).unwrap_or_default();
                if !message.is_empty() && !m.flaky.iter().any(|l| first_word(l) == p) {
                    m.flaky.push(format!("{p} {key} {date} {message}"));
                }
                m.red_keys.retain(|l| first_word(l) != p);
            }
            Verdict::Red => {
                m.queued_red.push(p.to_string());
                let cut: String = o.message.chars().take(chars).collect();
                m.red_keys.retain(|l| first_word(l) != p);
                if !key.is_empty() {
                    m.red_keys.push(format!("{p} {key} {}", if cut.is_empty() { "red without a message" } else { &cut }));
                }
            }
            Verdict::Unknown => m.queued.push(p.to_string()),
        }
    }
}

#[test]
fn a_recorded_run_equals_the_original_queue_memory_on_twenty_thousand_cases() {
    let mut g = Gen(0x5EED_0002);
    let all = names(8);
    let keys = ["", "k1", "k2"];
    let words = ["lost", "window", "missing", "timeout", "x"];
    let (mut flaky, mut red, mut unknown) = (0, 0, 0);
    for case in 0..CASES {
        let mut m = Memory::default();
        for t in &all {
            if g.chance(70) {
                let k = 1 + g.below(3);
                let d: Vec<String> = (0..k).map(|_| (100 * (1 + g.below(90))).to_string()).collect();
                m.durations.push(format!("{t} {}", d.join(" ")));
            }
            if g.chance(30) {
                let w: Vec<&str> = (0..1 + g.below(3)).map(|_| words[g.below(words.len())]).collect();
                m.red_keys.push(format!("{t} {} {}", keys[1 + g.below(2)], w.join(" ")));
            }
            if g.chance(10) {
                m.flaky.push(format!("{t} k1 D old cause"));
            }
        }
        m.queued = g.some(&all, 40);
        m.queued_red = g.some(&all, 20);
        let outs: Vec<Outcome> = (0..1 + g.below(6))
            .map(|_| {
                let verdict = [Verdict::Green, Verdict::Green, Verdict::Red, Verdict::Unknown][g.below(4)];
                let w: Vec<&str> = (0..g.below(4)).map(|_| words[g.below(words.len())]).collect();
                Outcome { test: all[g.below(all.len())].clone(), verdict, millis: 100 * (1 + g.below(90)) as u64, setup: 0, message: w.join(" ") }
            })
            .collect();
        // A red without a message: the old bench kept « red without a message » whole, assay cuts it to the limit like
        // any message. Same text from the limit of its own length up (no bench sets less): drawn there only.
        let silent_red = outs.iter().any(|o| o.verdict == Verdict::Red && o.message.is_empty());
        let (key, chars) = (keys[g.below(3)], if silent_red { 21 + g.below(12) } else { 1 + g.below(12) });
        let mut want = m.clone();
        old_record(&mut want, &outs, key, "D", chars);
        let before = m.clone();
        m.record(&outs, key, "D", chars);
        assert_eq!(m, want, "case {case}: key {key:?}, {chars} chars, run {outs:?}, memory {before:?}");
        if want.flaky.len() > before.flaky.len() { flaky += 1 }
        if outs.iter().any(|o| o.verdict == Verdict::Red) { red += 1 }
        if outs.iter().any(|o| o.verdict == Verdict::Unknown) { unknown += 1 }
    }
    assert!(flaky > 1_000 && red > 1_000 && unknown > 1_000, "every kind of run drawn: {flaky} flaky, {red} red, {unknown} unknown");
}

// ---------------------------------------------------------------------------------------------------------------
// 3. The test-time counter (the old `compteur.sh`): a reservoir filling by 1 s every `ratio` s, capped at `full`
// (empty reading = full); refused at 0 or below with the wait in minutes rounded up; paying debits the GREEN tests
// (every test played for a sabotage), each rounded up to the second.
#[test]
fn the_test_time_counter_equals_the_original_on_twenty_thousand_cases() {
    let mut g = Gen(0x5EED_0003);
    let (mut refused, mut allowed, mut capped) = (0, 0, 0);
    for case in 0..CASES {
        let (ratio, full) = (1 + g.below(60) as u64, 1 + g.below(3_600) as i64);
        let s = Settings { ratio, full, enforced: true };
        let r = g.chance(85).then(|| Reading { balance: g.below(full as usize + 5_000) as i64 - 5_000, at: 1_000_000 + g.below(100_000) as u64 });
        let now = r.map_or(1_000_000, |r| r.at) + g.below(200_000) as u64;
        let old_balance = match r {
            None => full,
            Some(r) => (r.balance + ((now - r.at) / ratio) as i64).min(full),
        };
        assert_eq!(balance(s, r, now), old_balance, "case {case}: balance");
        let old_may = if old_balance > 0 { Ok(()) } else { Err(((1 - old_balance) as u64 * ratio + 59) / 60) };
        assert_eq!(may_run(s, r, now).map_err(|e| e.minutes), old_may, "case {case}: refusal and its wait");
        let outs: Vec<Outcome> = (0..g.below(6)).map(|i| Outcome { test: format!("t{i}"), verdict: [Verdict::Green, Verdict::Red, Verdict::Unknown][g.below(3)], millis: 100 * g.below(900) as u64, setup: 0, message: String::new() }).collect();
        let all = g.chance(20);
        let old_cost: u64 = outs.iter().filter(|o| all || o.verdict == Verdict::Green).map(|o| o.millis / 1000 + u64::from(o.millis % 1000 > 0)).sum();
        assert_eq!(cost(&outs, all), old_cost, "case {case}: cost");
        assert_eq!(pay(s, r, now, old_cost), Reading { balance: old_balance - old_cost as i64, at: now }, "case {case}: payment");
        if old_may.is_err() { refused += 1 } else { allowed += 1 }
        if old_balance == full { capped += 1 }
    }
    assert!(refused > 1_000 && allowed > 1_000 && capped > 1_000, "every answer drawn: {refused} refused, {allowed} allowed, {capped} full");
}

// ---------------------------------------------------------------------------------------------------------------
// 4. The automatic full suite (the old `complete.sh lancer`): never while one runs, never twice for the same code,
// and only `ratio` times its duration after the last one ended (the boundary itself is due).
#[test]
fn the_full_suite_is_due_as_in_the_original_on_twenty_thousand_cases() {
    let mut g = Gen(0x5EED_0004);
    let (mut due, mut not_due) = (0, 0);
    for case in 0..CASES {
        let running = g.chance(15);
        let commits = ["c1", "c2", "c3"];
        let last = g.chance(85).then(|| (commits[g.below(3)], 1_000 + g.below(10_000) as u64, g.below(300) as u64));
        let (commit, ratio) = (commits[g.below(3)], 1 + g.below(40) as u64);
        let now = match last {
            Some((_, end, dur)) if g.chance(20) => end + ratio * dur - u64::from(g.chance(50)),
            _ => 1_000 + g.below(20_000) as u64,
        };
        let old = !running && last.is_none_or(|(c, end, dur)| c != commit && now >= end + ratio * dur);
        assert_eq!(plan::full_suite_due(running, last, commit, now, ratio), old, "case {case}: running {running}, last {last:?}, {commit} at {now}, ratio {ratio}");
        if old { due += 1 } else { not_due += 1 }
    }
    assert!(due > 1_000 && not_due > 1_000, "both answers drawn: {due} due, {not_due} not due");
}

// ---------------------------------------------------------------------------------------------------------------
// 5. The automatic sabotage (the old `saboter.sh choisir`) on a Rust bench's rules: the FIRST added line, outside test
// files, comments and test attributes, that carries a swappable operator outside any string (never `&& ||` on a line
// holding `let` or starting with one of them); never inside the item a `#[cfg(test)]` gates, never in a file a parent
// declares under it; the lines of a first-ranked folder (a piece) before the others.
const SWAPS: [(&str, &str); 8] = [("==", "!="), ("!=", "=="), ("true", "false"), ("false", "true"), ("&&", "||"), ("||", "&&"), ("<=", ">"), (">=", "<")];
// Declared gap (2026-12-23): the original knew this one form; assay also reads `#[cfg(all(test, …))]`, never drawn here.
const MARKER: &str = "#[cfg(test)]";
const SHAPES: [&str; 20] = [
    "    if a == b {", "    let ok = true;", "    x != y", "    // a == b", "    fn t() {} #[test] fn u() { a == b }", "        && b == c", "    if let Some(x) = y && z {", "    a || b",
    "    if a <= b {", "\tif a >= b {", "    let x = untrue;", "    f(a && b)", "#[cfg(test)]", "    v = false;", "    plain();", "    plain();", "    plain();", "    say(\"a == b\");",
    "    t = \"true\";", "    f(\"x\", true)",
];
const PIECES: [&str; 3] = ["a", "b", "foundation"];

/// The line with every string's content blanked (an escaped quote does not close the string).
fn blank(t: &str) -> String {
    let (mut o, mut q, mut p) = (String::new(), false, ' ');
    for c in t.chars() {
        if c == '"' && p != '\\' {
            q = !q;
            o.push(c);
        } else {
            o.push(if q { '_' } else { c });
        }
        p = c;
    }
    o
}

fn word_at(u: &str, w: &str) -> bool {
    let b = u.as_bytes();
    let edge = |i: Option<usize>| i.is_none_or(|i| !(b[i].is_ascii_alphanumeric() || b[i] == b'_'));
    u.match_indices(w).any(|(i, _)| edge(i.checked_sub(1)) && edge((i + w.len() < b.len()).then_some(i + w.len())))
}

fn old_swap(t: &str) -> Option<(&'static str, &'static str)> {
    let u = blank(t);
    SWAPS.into_iter().find(|(o, _)| {
        let mut v = if o.as_bytes()[0].is_ascii_alphabetic() { word_at(&u, o) } else { u.contains(&format!(" {o} ")) };
        let lead = u.trim_start_matches([' ', '\t']);
        if v && (*o == "&&" || *o == "||") && (lead.starts_with("&&") || lead.starts_with("||") || u.match_indices("let").any(|(i, _)| (i == 0 || !(u.as_bytes()[i - 1].is_ascii_alphanumeric() || u.as_bytes()[i - 1] == b'_')) && matches!(u.as_bytes().get(i + 3), Some(b' ' | b'\t')))) {
            v = false;
        }
        v
    })
}

/// Whether line `l` (1-based) lies in the item a test marker gates: from the marker to the item's first `;` met
/// before any brace, or to where the braces it opens close again (strings, char literals, `//` comments not counted).
fn old_gated(text: &str, l: usize) -> bool {
    let (mut g, mut d, mut op, mut ins, mut t) = (false, 0i32, false, false, false);
    for (i, line) in text.lines().enumerate().take(l) {
        let mut r = line;
        let lead = line.trim_start_matches([' ', '\t']);
        if !g && lead.starts_with(MARKER) {
            (g, d, op, ins, r) = (true, 0, false, false, &lead[MARKER.len()..]);
        }
        if g {
            if i + 1 == l {
                t = true;
            }
            let s: Vec<char> = r.chars().collect();
            let mut j = 0;
            let mut ended = false;
            while j < s.len() {
                let ch = s[j];
                if ins {
                    if ch == '\\' { j += 1 } else if ch == '"' { ins = false }
                } else if ch == '/' && s.get(j + 1) == Some(&'/') {
                    break;
                } else if ch == '\'' && s.get(j + 2) == Some(&'\'') && s.get(j + 1).is_some_and(|c| "{}\";".contains(*c)) {
                    j += 2;
                } else if ch == '"' {
                    ins = true;
                } else if ch == '{' {
                    d += 1;
                    op = true;
                } else if ch == '}' {
                    d -= 1;
                    if op && d <= 0 { ended = true; break }
                } else if ch == ';' && !op {
                    ended = true;
                    break;
                }
                j += 1;
            }
            if ended {
                g = false;
            }
        }
    }
    t
}

/// Whether a parent module declares `file` under the test marker (`#[cfg(test)] mod NAME;`), or is itself test-only.
fn old_test_file(texts: &HashMap<String, String>, file: &str, depth: u8) -> bool {
    if depth == 0 {
        return false;
    }
    let (dir, stem) = file.rsplit_once('/').map(|(d, f)| (d.to_string(), f.trim_end_matches(".rs").to_string())).unwrap_or_default();
    let (dir, name) = if stem == "mod" { dir.rsplit_once('/').map(|(d, n)| (d.to_string(), n.to_string())).unwrap_or_default() } else { (dir, stem) };
    let declared = |x: &str| {
        let x = x.trim_start_matches([' ', '\t']);
        let x = x.strip_prefix("pub").map(|r| if r.starts_with('(') { r.split_once(')').map_or(r, |(_, a)| a) } else { r }).unwrap_or(x).trim_start_matches([' ', '\t']);
        x.strip_prefix("mod").filter(|r| r.starts_with([' ', '\t'])).map(|r| r.trim_start_matches([' ', '\t'])).and_then(|r| r.strip_prefix(name.as_str())).is_some_and(|r| r.trim_matches([' ', '\t']) == ";")
    };
    for p in [format!("{dir}/mod.rs"), format!("{dir}/lib.rs"), format!("{dir}/main.rs"), format!("{dir}.rs")] {
        if p == file {
            continue;
        }
        let Some(t) = texts.get(&p) else { continue };
        let (mut c, mut h) = (false, false);
        for line in t.lines() {
            if c && !line.trim().is_empty() {
                h |= declared(line);
                c = false;
            }
            let lead = line.trim_start_matches([' ', '\t']);
            if let Some(r) = lead.strip_prefix(MARKER) {
                if r.trim_matches([' ', '\t']).is_empty() { c = true } else { h |= declared(r) }
            }
        }
        if h || old_test_file(texts, &p, depth - 1) {
            return true;
        }
    }
    false
}

fn old_sabotage(texts: &HashMap<String, String>, added: &[(String, usize, String)], piece_only: bool) -> Option<(String, usize, String, String)> {
    let mut best: Option<(u8, (String, usize, String, String))> = None;
    for (f, l, t) in added {
        let tests_path = f.ends_with("test.rs") || f.ends_with("tests.rs") || f.contains("/tests/");
        if tests_path || t.trim_start_matches([' ', '\t']).starts_with("//") || t.contains(MARKER) || t.contains("#[test]") {
            continue;
        }
        let Some((from, to)) = old_swap(t) else { continue };
        if old_gated(&texts[f], *l) || old_test_file(texts, f, 8) {
            continue;
        }
        let third = f.split('/').nth(2).unwrap_or("");
        let rank = u8::from(third.ends_with(".rs") || !PIECES.contains(&third));
        if piece_only && rank == 1 {
            continue;
        }
        if best.as_ref().is_none_or(|(r, _)| rank < *r) {
            best = Some((rank, (f.clone(), *l, from.to_string(), to.to_string())));
        }
    }
    best.map(|(_, m)| m)
}

#[test]
fn the_sabotaged_line_equals_the_original_on_twenty_thousand_cases() {
    let rules = Rules {
        swaps: SWAPS.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect(),
        // The old saboteur knew no drop (C20): the oracle keeps the original rule.
        drops: vec![],
        skip_lines: vec!["//".into()],
        skip_containing: vec![MARKER.into(), "#[test]".into()],
        chain_swaps: vec!["&&".into(), "||".into()],
        binding_words: vec!["let".into()],
        test_files: vec!["*test.rs".into(), "*tests.rs".into(), "*/tests/*".into()],
        test_marker: Some(MARKER.into()),
    };
    let first: Vec<String> = PIECES.iter().map(|p| format!("coquille/src/{p}/*")).collect();
    let rank = |f: &str| u8::from(!first.iter().any(|p| assay_select::matches(p, f)));
    let mut g = Gen(0x5EED_0005);
    let (mut none, mut piece, mut socle) = (0, 0, 0);
    for case in 0..CASES {
        let mut files = vec!["main.rs", "a/mod.rs", "b/view.rs", "c/mod.rs", "a/tests.rs", "b/tests/t.rs", "latest.rs", "b.rs"];
        // One case in five, a file is RENAMED: every line of the new one is added.
        let renamed = case % 5 == 0;
        if renamed {
            files[3] = "c/neuf.rs";
        }
        let mut texts = HashMap::new();
        let mut added = vec![];
        for f in &files {
            let mut lines: Vec<(&str, bool)> = (0..6 + g.below(7)).map(|_| (SHAPES[g.below(20)], renamed && *f == "c/neuf.rs")).collect();
            for _ in 0..g.below(3) {
                let at = g.below(lines.len() + 1);
                lines.insert(at, (SHAPES[g.below(20)], true));
            }
            let path = format!("coquille/src/{f}");
            added.extend(lines.iter().enumerate().filter(|(_, (_, new))| *new).map(|(i, (t, _))| (path.clone(), i + 1, t.to_string())));
            texts.insert(path, lines.iter().map(|(t, _)| *t).collect::<Vec<_>>().join("\n") + "\n");
        }
        texts.insert("coquille/src/pieces.rs".into(), "pub use coquille_a::A;\npub use coquille_b::B;\nuse coquille_foundation::S;\n".into());
        added.sort_by(|a, b| (&a.0, a.1).cmp(&(&b.0, b.1)));
        let show = |f: &str| texts.get(f).cloned();
        let in_tests = |f: &str, l: usize| rules.in_tests(f, l, &show);
        for piece_only in [false, true] {
            let mine: Vec<_> = added.iter().filter(|(f, _, _)| !piece_only || rank(f) == 0).cloned().collect();
            let got = rules.choose(&mine, &in_tests, &rank, &assay_select::matches).map(|m| (m.file, m.line, m.from, m.to));
            let want = old_sabotage(&texts, &added, piece_only);
            assert_eq!(got, want, "case {case} (piece only: {piece_only}): added {added:?}");
            match &want {
                None => none += 1,
                Some((f, ..)) if rank(f) == 0 => piece += 1,
                Some(_) => socle += 1,
            }
        }
    }
    assert!(none > 1_000 && piece > 1_000 && socle > 1_000, "every answer drawn: {none} nothing, {piece} piece line, {socle} other line");
}
