//! THE QUEUE (contract C4, C5, C10, C11): which tests run in the FOREGROUND, which go to the
//! BACKGROUND, and what is remembered after each test. Pure functions: the caller reads the state,
//! calls, writes it back.
//! WARNING: nothing is ever lost: every selected test not played in the foreground goes to the queue.
//! WARNING: the ranks were paid for (2026-11-29/30): rank 0 under the plain budget ⇒ a new test sank
//! behind every other; background reds at rank 0 ⇒ 40.8 s for 30; rank 0 without a ceiling ⇒ 220 s in
//! the foreground and the quota emptied for 1 h 50. Do not change these rules without those numbers.

use std::collections::HashSet;

use assay_state::{Outcome, Verdict, key};

/// Longest a red message is kept, in characters: a state line stays one short line.
pub const MESSAGE_CHARS: usize = 300;
/// Green durations remembered per test.
pub const KEPT_DURATIONS: usize = 3;

/// Estimated duration of a test: the LONGEST of its last green runs (C5; paid 2026-11-29: 19 tests
/// picked on their best runs for 20 s took 34.6 s). Never measured: its ceiling.
pub fn estimate(last: &[u64], ceiling_ms: u64) -> u64 {
    last.iter().copied().max().unwrap_or(ceiling_ms)
}

/// What `choose` needs. `measured(test)` = its last green durations (empty: never measured).
pub struct Request<'a> {
    pub budget_ms: u64,
    /// Rank 0 may take up to this many budgets in the foreground (assay.conf `first-rank-budgets`).
    pub first_rank_budgets: u64,
    /// New or changed tests: rank 0 whatever happens.
    pub priority: &'a [String],
    /// Selection of THIS change (rank 2).
    pub selection: &'a [String],
    pub queued: &'a [String],
    pub queued_red: &'a [String],
    pub exists: &'a dyn Fn(&str) -> bool,
    pub measured: &'a dyn Fn(&str) -> Vec<u64>,
    pub ceiling_ms: &'a dyn Fn(&str) -> u64,
}

/// (foreground, new background queue). Rank 0 = priority or never measured, 1 = background red,
/// 2 = this change, 3 = queue; a test keeps its strongest rank; equal rank: shortest first.
/// Rank 0 runs up to `first_rank_budgets` budgets; the others while the budget holds; the first
/// always runs. A test that does not fit does not stop the scan: a shorter one may still fit.
pub fn choose(r: &Request) -> (Vec<String>, Vec<String>) {
    let (mut front, mut back) = (Vec::new(), Vec::new());
    let (mut sum, mut sum0, mut n, mut n0) = (0u64, 0u64, 0usize, 0usize);
    for (rank, ms, t) in ranked(r) {
        let fits = if rank == 0 {
            sum0 + ms <= r.first_rank_budgets * r.budget_ms || n0 == 0
        } else {
            sum + ms <= r.budget_ms || n == 0
        };
        if fits {
            sum += ms;
            n += 1;
            if rank == 0 {
                sum0 += ms;
                n0 += 1;
            }
            front.push(t);
        } else {
            back.push(t);
        }
    }
    (front, back)
}

/// What the foreground is ALLOWED to take (C13): the step's budget, or more when `choose` itself planned more
/// (rank 0 runs up to `first_rank_budgets` budgets, C4): then the planned estimates plus the reserve. A step
/// slower than what its own plan allowed is an ALARM; a step slower only because rank 0 was let through is not.
/// WARNING: paid 2026-12-10: rank 0 planned 59.7 s (within 4 budgets of 20 s), judged against 30 s ⇒ every
/// bench with new or changed tests ended RED by construction, the alarm said nothing true.
pub fn allowance_ms(r: &Request, front: &[String], budget_ms: u64, reserve_ms: u64) -> u64 {
    let planned: u64 = front.iter().map(|t| estimate(&(r.measured)(t), (r.ceiling_ms)(t))).sum();
    budget_ms.max(planned.saturating_add(reserve_ms))
}

/// REPAIR (C9): the background reds ALONE in the foreground; every other test waits in the queue IN
/// RANK ORDER (C4), exactly as `choose` would rank it. WARNING: never appended in arrival order (paid
/// 2026-12-05: a new test was played 71st of 71 in the background, behind every measured one).
pub fn repair(r: &Request) -> (Vec<String>, Vec<String>) {
    let reds: Vec<String> = r.queued_red.iter().filter(|t| (r.exists)(t)).cloned().collect();
    let back = ranked(r).into_iter().map(|(_, _, t)| t).filter(|t| !reds.contains(t)).collect();
    (reds, back)
}

/// Every candidate once, at its strongest rank, sorted (rank, estimate, name); vanished tests dropped.
fn ranked(r: &Request) -> Vec<(u8, u64, String)> {
    let never = |t: &String| (r.measured)(t).is_empty();
    let mut candidates: Vec<(u8, u64, String)> = Vec::new();
    let mut add = |rank: u8, t: &String| {
        if (r.exists)(t) {
            candidates.push((rank, estimate(&(r.measured)(t), (r.ceiling_ms)(t)), t.clone()));
        }
    };
    r.priority.iter().for_each(|t| add(0, t));
    r.selection.iter().chain(r.queued).filter(|t| never(t)).for_each(|t| add(0, t));
    r.queued_red.iter().for_each(|t| add(1, t));
    r.selection.iter().for_each(|t| add(2, t));
    r.queued.iter().for_each(|t| add(3, t));
    // Equal rank and duration: by NAME, as the original bench (`sort -k1,1n -k2,2n` falls back to the whole
    // line). Found by the differential test 2026-12-04: arrival order changed the background queue's order.
    candidates.sort_by(|a, b| (a.0, a.1, &a.2).cmp(&(b.0, b.1, &b.2)));
    let mut seen = HashSet::new();
    candidates.retain(|(_, _, t)| seen.insert(t.clone()));
    candidates
}

/// The queue's memory, one line per entry (state files `durations`, `queued`, `queued-red`,
/// `red-keys`, `flaky`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Memory {
    /// `test ms ms ms` (most recent first).
    pub durations: Vec<String>,
    pub queued: Vec<String>,
    pub queued_red: Vec<String>,
    /// `test key message`: each test's last red, under the code key it went red at.
    pub red_keys: Vec<String>,
    /// `test key date message`: red then green under the SAME key = a hidden bug (C10).
    pub flaky: Vec<String>,
}

impl Memory {
    /// Last green durations of a test.
    pub fn measured(&self, test: &str) -> Vec<u64> {
        self.durations
            .iter()
            .rev()
            .find(|l| key(l) == test)
            .map(|l| l.split_whitespace().skip(1).filter_map(|v| v.parse().ok()).collect())
            .unwrap_or_default()
    }

    /// Records a run played at code key `code_key` (empty = unknown key).
    pub fn record(&mut self, outcomes: &[Outcome], code_key: &str, date: &str) {
        for o in outcomes {
            let t = o.test.as_str();
            self.queued.retain(|x| x != t);
            self.queued_red.retain(|x| x != t);
            match o.verdict {
                Verdict::Green => {
                    let mut line = vec![o.millis.to_string()];
                    line.extend(self.measured(t).into_iter().take(KEPT_DURATIONS - 1).map(|v| v.to_string()));
                    self.durations.retain(|l| key(l) != t);
                    self.durations.push(format!("{t} {}", line.join(" ")));
                    let red = self.red_keys.iter().find(|l| {
                        let mut w = l.split_whitespace();
                        !code_key.is_empty() && w.next() == Some(t) && w.next() == Some(code_key)
                    });
                    if let Some(l) = red {
                        let message = l.splitn(3, ' ').nth(2).unwrap_or("").to_string();
                        if !self.flaky.iter().any(|i| key(i) == t) {
                            self.flaky.push(format!("{t} {code_key} {date} {message}"));
                        }
                    }
                    self.red_keys.retain(|l| key(l) != t);
                }
                Verdict::Red => {
                    self.queued_red.push(t.to_string());
                    self.red_keys.retain(|l| key(l) != t);
                    if !code_key.is_empty() {
                        let m = if o.message.is_empty() { "red without a message" } else { &o.message };
                        let m: String = m.chars().take(MESSAGE_CHARS).collect();
                        self.red_keys.push(format!("{t} {code_key} {m}"));
                    }
                }
                // Hardware unreachable: replayed later, never counted green.
                Verdict::Unknown => self.queued.push(t.to_string()),
            }
        }
    }

    /// A flaky test leaves the list ONLY with its written cause (C10): returns the line to journal.
    pub fn flaky_fixed(&mut self, test: &str, cause: &str) -> Result<String, String> {
        // At least four words (as the original bench): "fixed" or "not reproduced" is not a cause.
        if cause.split_whitespace().count() < 4 {
            return Err("REFUSED: a flaky test leaves the list only with its written cause (4 words or more)".into());
        }
        let i = self.flaky.iter().position(|l| key(l) == test).ok_or_else(|| format!("REFUSED: \"{test}\" is not flaky"))?;
        Ok(format!("{} ; cause: {cause}", self.flaky.remove(i)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(t: &[&str]) -> Vec<String> {
        t.iter().map(|s| s.to_string()).collect()
    }

    fn out(t: &str, verdict: Verdict, ms: u64, message: &str) -> Outcome {
        Outcome { test: t.into(), verdict, millis: ms, message: message.into() }
    }

    fn pick(budget: u64, sel: &[&str], queued: &[&str], reds: &[&str], m: &Memory) -> (Vec<String>, Vec<String>) {
        let (sel, queued, reds) = (v(sel), v(queued), v(reds));
        let measured = |t: &str| m.measured(t);
        choose(&Request {
            budget_ms: budget,
            first_rank_budgets: 4,
            priority: &[],
            selection: &sel,
            queued: &queued,
            queued_red: &reds,
            exists: &|t| t != "gone",
            measured: &measured,
            ceiling_ms: &|_| 60_000,
        })
    }

    fn memory(durations: &[&str]) -> Memory {
        Memory { durations: v(durations), ..Memory::default() }
    }

    #[test]
    fn shortest_first_and_the_rest_in_the_background() {
        let m = memory(&["a 5000", "b 1000", "c 3000"]);
        assert_eq!(pick(5000, &["a", "b", "c"], &[], &[], &m), (v(&["b", "c"]), v(&["a"])));
    }

    #[test]
    fn the_first_always_runs_even_too_long() {
        assert_eq!(pick(1000, &["a"], &[], &[], &memory(&["a 90000"])).0, v(&["a"]));
    }

    #[test]
    fn a_new_test_runs_up_to_first_rank_budgets() {
        let m = memory(&["old 100"]);
        let (front, back) = pick(50_000, &["n1", "n2", "n3", "old"], &[], &[], &m);
        assert_eq!(front, v(&["n1", "n2", "n3"]));
        assert_eq!(back, v(&["old"]), "the plain budget is already taken by rank 0");
        let (front, back) = pick(10_000, &["n1", "n2", "n3"], &[], &[], &m);
        assert_eq!((front.len(), back.len()), (1, 2));
    }

    #[test]
    fn the_foreground_is_allowed_what_its_own_plan_let_through() {
        let m = memory(&["n1 15000", "n2 15000", "n3 15000", "old 100"]);
        let measured = |t: &str| m.measured(t);
        let r = Request {
            budget_ms: 20_000,
            first_rank_budgets: 4,
            priority: &[],
            selection: &[],
            queued: &[],
            queued_red: &[],
            exists: &|_| true,
            measured: &measured,
            ceiling_ms: &|_| 60_000,
        };
        assert_eq!(allowance_ms(&r, &v(&["n1", "n2", "n3"]), 30_000, 10_000), 55_000, "rank 0 planned 45 s: allowed 45 + reserve");
        assert_eq!(allowance_ms(&r, &v(&["old"]), 30_000, 10_000), 30_000, "a small plan keeps the plain budget");
        assert_eq!(allowance_ms(&r, &v(&["never"]), 30_000, 10_000), 70_000, "never measured: its ceiling");
    }

    #[test]
    fn a_background_red_comes_before_the_change_within_the_budget() {
        let m = memory(&["r1 4000", "r2 4000", "s 1000"]);
        assert_eq!(pick(5000, &["s"], &[], &["r1", "r2"], &m), (v(&["r1", "s"]), v(&["r2"])));
    }

    #[test]
    fn repair_plays_the_reds_alone_and_queues_the_rest_by_rank() {
        let m = memory(&["a 1000", "b 2000", "r 3000"]);
        let (sel, queued, reds) = (v(&["b", "a", "new"]), v(&["z", "gone"]), v(&["r", "gone"]));
        let measured = |t: &str| m.measured(t);
        let (front, back) = repair(&Request {
            budget_ms: 1000,
            first_rank_budgets: 4,
            priority: &[],
            selection: &sel,
            queued: &queued,
            queued_red: &reds,
            exists: &|t| t != "gone",
            measured: &measured,
            ceiling_ms: &|_| 60_000,
        });
        assert_eq!(front, v(&["r"]), "the reds alone, a vanished one forgotten");
        assert_eq!(back, v(&["new", "z", "a", "b"]), "never measured first (rank 0), then shortest; nothing lost");
    }

    #[test]
    fn equal_rank_and_duration_go_by_name() {
        let m = memory(&["b 1000", "a 1000", "c 1000"]);
        assert_eq!(pick(1000, &["c", "b", "a"], &[], &[], &m), (v(&["a"]), v(&["b", "c"])));
    }

    #[test]
    fn a_vanished_test_is_forgotten_and_nothing_is_lost() {
        let m = memory(&["a 1000", "b 1000", "c 1000"]);
        assert_eq!(pick(1000, &["a"], &["b", "c", "gone"], &[], &m), (v(&["a"]), v(&["b", "c"])));
    }

    #[test]
    fn the_kept_duration_is_the_longest_of_the_last_three() {
        let mut m = Memory::default();
        for ms in [100, 900, 300, 200] {
            m.record(&[out("a", Verdict::Green, ms, "")], "k", "d");
        }
        assert_eq!(m.measured("a"), vec![200, 300, 900]);
        assert_eq!(estimate(&m.measured("a"), 60_000), 900);
        assert_eq!(estimate(&[], 42), 42);
    }

    #[test]
    fn red_then_green_under_the_same_key_is_flaky() {
        let mut m = Memory { queued: v(&["a"]), ..Memory::default() };
        m.record(&[out("a", Verdict::Red, 10, "RED window missing")], "k1", "d1");
        assert_eq!(m.queued_red, v(&["a"]));
        assert!(m.queued.is_empty());
        m.record(&[out("a", Verdict::Green, 10, "")], "k1", "d2");
        assert_eq!(m.flaky, v(&["a k1 d2 RED window missing"]));
        assert!(m.queued_red.is_empty() && m.red_keys.is_empty());
        let mut m = Memory::default();
        m.record(&[out("b", Verdict::Red, 10, "x")], "k1", "d1");
        m.record(&[out("b", Verdict::Green, 10, "")], "k2", "d2");
        assert!(m.flaky.is_empty(), "code changed between red and green: a real fix");
    }

    #[test]
    fn unknown_goes_back_to_the_queue_never_green() {
        let mut m = Memory::default();
        m.record(&[out("a", Verdict::Unknown, 10, "")], "k", "d");
        assert_eq!(m.queued, v(&["a"]));
        assert!(m.measured("a").is_empty());
    }

    #[test]
    fn a_flaky_test_leaves_only_with_its_cause() {
        let mut m = Memory { flaky: v(&["a k d msg"]), ..Memory::default() };
        assert!(m.flaky_fixed("a", " ").is_err());
        assert!(m.flaky_fixed("a", "fixed it now").is_err(), "three words are not a cause");
        assert!(m.flaky_fixed("z", "the wait was too short").is_err());
        assert_eq!(m.flaky_fixed("a", "the wait was too short").unwrap(), "a k d msg ; cause: the wait was too short");
        assert!(m.flaky.is_empty());
    }
}
