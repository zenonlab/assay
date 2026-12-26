//! THE QUEUE (contract C4, C5, C10, C11): which tests run in the FOREGROUND, which go to the
//! BACKGROUND, and what is remembered after each test. Pure functions: the caller reads the state,
//! calls, writes it back.
//! WARNING: nothing is ever lost: every selected test not played in the foreground goes to the queue.
//! WARNING: the ranks were paid for (2026-11-29/30): rank 0 under the plain budget ⇒ a new test sank
//! behind every other; background reds at rank 0 ⇒ 40.8 s for 30; rank 0 without a ceiling ⇒ 220 s in
//! the foreground and the quota emptied for 1 h 50. Do not change these rules without those numbers.

use std::collections::HashSet;

pub mod lane;

use assay_state::{Outcome, Verdict, key};

/// Longest a red message is kept by DEFAULT, in characters (assay.conf `red-message-chars`): the WHOLE evidence of a red, so a flaky test keeps the cause its
/// red named. At 300, a route that names each lost step (about 1,500 characters) lost the step that failed, and
/// its flaky record could no longer be explained. Bounded all the same: one line per red or flaky test only.
pub const MESSAGE_CHARS: usize = 2000;
/// Green durations remembered per test.
pub const KEPT_DURATIONS: usize = 3;
/// The `durations` line of a test green on another machine only: known, no time measured here.
pub const AWAY: &str = "away";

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
    /// Tests the runner plays AT ONCE (assay.conf `lanes`, 1 = one after the other): the plan counts WALL time.
    pub lanes: usize,
    /// assay.conf `foreground all`: every candidate runs in the foreground, the queue stays empty.
    pub all: bool,
}

/// WALL time of tests played in this order by `lanes` runners, each next test taken by the first one free (list
/// scheduling: what a runner playing N at once does). 1 lane = the plain sum. Pure, tested.
pub fn wall_ms(durations: impl IntoIterator<Item = u64>, lanes: usize) -> u64 {
    let mut free = vec![0u64; lanes.max(1)];
    for ms in durations {
        let first = free.iter_mut().min().expect("one lane at least");
        *first += ms;
    }
    free.into_iter().max().unwrap_or(0)
}

/// (foreground, new background queue). Rank 0 = priority or never measured, 1 = background red,
/// 2 = this change, 3 = queue; a test keeps its strongest rank; equal rank: shortest first.
/// Rank 0 runs up to `first_rank_budgets` budgets; the others while the budget holds; the first
/// always runs. A test that does not fit does not stop the scan: a shorter one may still fit.
/// Budgets are WALL time over `lanes` runners (`wall_ms`); `all` = every candidate in the foreground.
pub fn choose(r: &Request) -> (Vec<String>, Vec<String>) {
    let (mut front, mut back) = (Vec::new(), Vec::new());
    let (mut taken, mut taken0): (Vec<u64>, Vec<u64>) = (Vec::new(), Vec::new());
    let with = |v: &[u64], ms: u64| wall_ms(v.iter().copied().chain([ms]), r.lanes);
    for (rank, ms, t) in ranked(r) {
        let fits = r.all
            || if rank == 0 {
                with(&taken0, ms) <= r.first_rank_budgets * r.budget_ms || taken0.is_empty()
            } else {
                with(&taken, ms) <= r.budget_ms || taken.is_empty()
            };
        if fits {
            taken.push(ms);
            if rank == 0 {
                taken0.push(ms);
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
    let planned = wall_ms(front.iter().map(|t| estimate(&(r.measured)(t), (r.ceiling_ms)(t))), r.lanes);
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
    /// `test ms ms/preparation ms` (most recent first), measured where the foreground plays; `test away` = never timed there.
    pub durations: Vec<String>,
    pub queued: Vec<String>,
    pub queued_red: Vec<String>,
    /// `test key message`: each test's last red, under the code key it went red at.
    pub red_keys: Vec<String>,
    /// `test key date message`: red then green under the SAME key = a hidden bug (C10).
    pub flaky: Vec<String>,
}

/// C13: a foreground over its budget NAMES the tests that took longer than their estimate, the biggest gap first,
/// at most `n` (« t 9100 ms for 5500 »); a test never measured has no estimate and is never accused.
/// Read BEFORE the run is recorded (its estimate is the past, never itself). Empty = no test over its estimate.
pub fn over_estimate(mem: &Memory, outcomes: &[Outcome], n: usize) -> String {
    let mut over: Vec<(u64, String)> = outcomes
        .iter()
        .filter_map(|o| {
            let last = mem.measured(&o.test);
            let e = last.iter().copied().max()?;
            (o.millis > e).then(|| (o.millis - e, format!("{} {} ms for {e}", o.test, o.millis)))
        })
        .collect();
    over.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    over.into_iter().take(n).map(|(_, l)| l).collect::<Vec<_>>().join(", ")
}

/// C13 regression against the BASELINE (assay.conf `regress-percent N`, Perfherder's way): each GREEN test slower
/// than the longest of its own last greens by more than `percent` %, named `<test> <ms> ms for <baseline>`, worst
/// first. 🛑 Judged on the test's OWN time, its preparation taken off both sides (2026-12-23: a VM copy resumed in 2.6 s
/// instead of 0.2, the hypervisor's doing, two healthy tests named regressed); the plan (C5) keeps the whole. A test never measured has no baseline: never named. Judged per test, so the requirement grows with
/// the suite (a step total would turn red only because tests were added).
pub fn regressed(mem: &Memory, outcomes: &[Outcome], percent: u64) -> Vec<String> {
    let mut over: Vec<(u64, String)> = outcomes
        .iter()
        .filter(|o| o.verdict == Verdict::Green)
        .filter_map(|o| {
            let own = o.millis.saturating_sub(o.setup);
            let base = mem.times(&o.test).into_iter().map(|(ms, setup)| ms.saturating_sub(setup)).max()?;
            (own.saturating_mul(100) > base.saturating_mul(100 + percent))
                .then(|| (own - base, format!("{} {own} ms for {base}", o.test)))
        })
        .collect();
    over.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    over.into_iter().map(|(_, l)| l).collect()
}

/// C13: a slow test is CONFIRMED before it is accused: at most this many are replayed once. More slow at once is no
/// passing freeze of one test: judged as measured.
pub const CONFIRM_MAX: usize = 3;

/// The tests to replay before the verdict, from the lines of `regressed`; empty = nothing to confirm.
pub fn to_confirm(slow: &[String]) -> Vec<String> {
    match slow.len() <= CONFIRM_MAX {
        true => slow.iter().filter_map(|l| l.split(' ').next()).map(str::to_string).collect(),
        false => vec![],
    }
}

/// The outcomes once the slow tests were replayed (2026-12-25: fixed work inside a VM took 517 ms instead of 25 for
/// 1.5 s while the same work beside it kept its pace: a freeze of the hypervisor, one healthy test accused at random).
/// The replay replaces the first run when it is back to its baseline, or RED (a red is never dropped); still slow, or
/// without a verdict, the first run stands: excused only by a green at its usual time.
pub fn confirmed(mem: &Memory, outcomes: &[Outcome], again: &[String], replay: &[Outcome], percent: u64) -> Vec<Outcome> {
    let settles = |r: &&Outcome| r.verdict == Verdict::Red || (r.verdict == Verdict::Green && regressed(mem, std::slice::from_ref(*r), percent).is_empty());
    outcomes
        .iter()
        .map(|o| match again.contains(&o.test) {
            true => replay.iter().rfind(|r| r.test == o.test).filter(settles).unwrap_or(o).clone(),
            false => o.clone(),
        })
        .collect()
}

/// C4: the queue is the BENCH's, shared by every queue step. What waits once a step has chosen: its own `back` first,
/// then the waiting tests of the OTHER queue steps, untouched; a name no step has any more is dropped.
/// 🛑 NEVER `back` alone: a second queue step wrote its one test over the 67 the first had queued (2026-12-22).
pub fn queue_after(back: Vec<String>, queued: &[String], mine: &dyn Fn(&str) -> bool, known: &dyn Fn(&str) -> bool) -> Vec<String> {
    let others: Vec<String> = queued.iter().filter(|t| !mine(t) && known(t)).cloned().collect();
    back.into_iter().chain(others).collect()
}

/// C11: which queue step the background plays next, and that step's waiting tests: the owner of the first waiting test
/// whose step has not stopped. A step that stopped (its target unreachable) never holds back the tests of another.
pub fn next_owner(queued: &[String], owners: &[(String, HashSet<String>)], stopped: &HashSet<String>) -> Option<(String, Vec<String>)> {
    let live = |t: &String| owners.iter().find(|(s, tests)| !stopped.contains(s) && tests.contains(t));
    let (step, tests) = queued.iter().find_map(live)?;
    Some((step.clone(), queued.iter().filter(|t| tests.contains(*t)).cloned().collect()))
}

impl Memory {
    /// C4: a pass has nothing to replay only when its selection is empty AND neither queue holds a test; one
    /// waiting test (unknown or red) is enough to play.
    /// Only THIS step's tests count (`mine`): the queue is the bench's, another step's waiting test is not a play here.
    pub fn nothing_to_replay(&self, selection: &[String], mine: &dyn Fn(&str) -> bool) -> bool {
        selection.is_empty() && !self.queued.iter().chain(&self.queued_red).any(|t| mine(t))
    }

    /// C4: a test the runner gave no verdict for goes back to the END of the queue, once (never lost, never green,
    /// never twice).
    pub fn queue_back(&mut self, test: &str) {
        self.queued.retain(|x| x != test);
        self.queued.push(test.to_string());
    }

    /// Last green durations of a test, its preparation included: what it costs the pass.
    pub fn measured(&self, test: &str) -> Vec<u64> {
        self.times(test).into_iter().map(|(ms, _)| ms).collect()
    }

    /// Its last greens as `(whole, preparation)`: a duration is written `ms`, or `ms/preparation` when it had one.
    fn times(&self, test: &str) -> Vec<(u64, u64)> {
        let read = |v: &str| match v.split_once('/') {
            Some((ms, setup)) => Some((ms.parse().ok()?, setup.parse().ok()?)),
            None => Some((v.parse().ok()?, 0)),
        };
        let line = self.durations.iter().rev().find(|l| key(l) == test);
        line.map(|l| l.split_whitespace().skip(1).filter_map(read).collect()).unwrap_or_default()
    }

    /// What the plan reads (C5): the durations measured HERE; a test only ever green on another machine is known, never
    /// new (rank 0), and costs its ceiling until it is measured here.
    pub fn known(&self, test: &str, ceiling_ms: u64) -> Vec<u64> {
        let here = self.measured(test);
        if here.is_empty() && self.durations.iter().any(|l| key(l) == test) { vec![ceiling_ms] } else { here }
    }

    /// C11, C5: what the background queue's verdicts change; returns the marks to write, `(green, red)`.
    /// `newer` = a bench has chosen the waiting tests for another tree since this queue started: they wait for THAT
    /// tree, nothing leaves a queue, only the greens of tests still waiting move their mark (to the tree they proved).
    /// 🛑 `away` = played on another machine than the foreground's: its time never joins the durations, the plan and
    /// the baseline are this machine's (2026-12-23: GitHub's 1.7 s for 3.3 s here, a 20 s plan took 34 s).
    pub fn record_queue(&mut self, outcomes: &[Outcome], code_key: &str, date: &str, message_chars: usize, away: bool, newer: bool) -> (Vec<String>, Vec<String>) {
        let of = |v: Verdict| outcomes.iter().filter(|o| o.verdict == v).map(|o| o.test.clone()).collect::<Vec<_>>();
        let (green, red) = (of(Verdict::Green), of(Verdict::Red));
        if newer {
            let waiting: HashSet<&String> = self.queued.iter().collect();
            return (green.into_iter().filter(|t| waiting.contains(t)).collect(), vec![]);
        }
        let here = self.durations.clone();
        self.record(outcomes, code_key, date, message_chars);
        if away {
            let lines: HashSet<&str> = here.iter().map(|l| key(l)).collect();
            let first: Vec<String> = green.iter().filter(|t| !lines.contains(t.as_str())).map(|t| format!("{t} {AWAY}")).collect();
            self.durations = here.iter().cloned().chain(first).collect();
        }
        (green, red)
    }

    /// Records a run played at code key `code_key` (empty = unknown key); a red message keeps its first
    /// `message_chars` characters (C10).
    pub fn record(&mut self, outcomes: &[Outcome], code_key: &str, date: &str, message_chars: usize) {
        for o in outcomes {
            let t = o.test.as_str();
            self.queued.retain(|x| x != t);
            self.queued_red.retain(|x| x != t);
            match o.verdict {
                Verdict::Green => {
                    let times = [(o.millis, o.setup)].into_iter().chain(self.times(t)).take(KEPT_DURATIONS);
                    let line: Vec<String> = times.map(|(ms, s)| if s == 0 { ms.to_string() } else { format!("{ms}/{s}") }).collect();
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
                        let m: String = m.chars().take(message_chars).collect();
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

/// What the machine says when a build asks the bench for room (C33). Read by the project's script (its service
/// manager), never guessed: the shared resource is up, a foreground bench is live, that live bench has already
/// started the resource (it needs it: never taken away), the background queue runs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RoomFacts {
    pub resource_up: bool,
    pub live_bench: bool,
    pub started_by_live: bool,
    pub queue_running: bool,
}

/// Who asks: `bench` = the bench's own build (a live bench that has not started the resource yet may lose an idle
/// one left by an earlier bench), `short` = memory is short (only then is anything stopped).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RoomAsk {
    pub bench: bool,
    pub short: bool,
}

/// What the script does, in this order. `StopResource` is done only under the resource's own lock, taken without
/// waiting by the script: a player holding it keeps the resource (I/O, never decided here).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoomAct {
    StopQueue,
    StopResource,
}

impl RoomAct {
    /// The word `assay make-room` prints for the script (one act per line, in order).
    pub fn word(self) -> &'static str {
        match self {
            RoomAct::StopQueue => "stop-queue",
            RoomAct::StopResource => "stop-resource",
        }
    }
}

/// MAKE ROOM (C33): a resource that is down frees nothing; a live bench keeps the resource it started (its queue
/// yields when memory is short and the ask is its own); the queue yields only when memory is short; otherwise the
/// idle resource is stopped. WARNING: never stop a resource a live bench has started (its placements are lost,
/// bench UNKNOWN: paid three times on 07/12/2026).
pub fn make_room(f: RoomFacts, a: RoomAsk) -> Vec<RoomAct> {
    if !f.resource_up {
        return vec![];
    }
    if f.live_bench && (!a.bench || !a.short || f.started_by_live) {
        return if a.bench && a.short && f.queue_running { vec![RoomAct::StopQueue] } else { vec![] };
    }
    let mut acts = vec![];
    if f.queue_running {
        if !a.short {
            return acts;
        }
        acts.push(RoomAct::StopQueue);
    }
    acts.push(RoomAct::StopResource);
    acts
}

/// `assay make-room` words: facts and ask as present words (`up live started queue bench short`), any other word
/// refused by name.
pub fn room_words(words: &[String]) -> Result<(RoomFacts, RoomAsk), String> {
    let (mut f, mut a) = (RoomFacts::default(), RoomAsk::default());
    for w in words {
        match w.as_str() {
            "up" => f.resource_up = true,
            "live" => f.live_bench = true,
            "started" => f.started_by_live = true,
            "queue" => f.queue_running = true,
            "bench" => a.bench = true,
            "short" => a.short = true,
            other => return Err(format!("REFUSED: make-room knows up, live, started, queue, bench, short, not \"{other}\"")),
        }
    }
    Ok((f, a))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pass_replays_while_anything_waits_and_a_test_without_verdict_goes_back_once() {
        let names = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let mut m = Memory::default();
        let mine = |_: &str| true;
        assert!(m.nothing_to_replay(&[], &mine));
        assert!(!m.nothing_to_replay(&names(&["a"]), &mine), "a selected test plays");
        m.queued_red = names(&["r"]);
        assert!(!m.nothing_to_replay(&[], &mine), "a red waiting in the queue plays");
        assert!(m.nothing_to_replay(&[], &|t| t != "r"), "another step's red is not a play here");
        m.queued_red.clear();
        m.queued = names(&["a", "b", "c"]);
        assert!(!m.nothing_to_replay(&[], &mine), "an unknown waiting in the queue plays");
        m.queue_back("a");
        assert_eq!(m.queued, names(&["b", "c", "a"]), "moved to the end, the others kept");
        m.queue_back("d");
        assert_eq!(m.queued, names(&["b", "c", "a", "d"]));
    }

    #[test]
    fn a_queue_step_never_drops_the_waiting_tests_of_another() {
        let (mine, known) = (|t: &str| t == "Front", |t: &str| t == "Front" || t.starts_with("0"));
        let after = queue_after(v(&["Front"]), &v(&["01-a", "Front", "gone", "02-b"]), &mine, &known);
        assert_eq!(after, v(&["Front", "01-a", "02-b"]), "its own first, the others kept in order, a vanished name dropped");
        assert_eq!(queue_after(vec![], &v(&["Front"]), &mine, &known), v(&[]), "played in the foreground: it waits no more");
    }

    #[test]
    fn the_background_plays_every_step_and_a_stopped_one_holds_no_other_back() {
        let own = |s: &str, t: &[&str]| (s.to_string(), v(t).into_iter().collect::<HashSet<_>>());
        let owners = [own("models", &["Front", "Stop"]), own("vm", &["01-a", "02-b"])];
        let q = v(&["Front", "01-a", "Stop", "02-b"]);
        let mut stopped = HashSet::new();
        assert_eq!(next_owner(&q, &owners, &stopped), Some(("models".into(), v(&["Front", "Stop"]))), "the first waiting test's step, its tests alone");
        stopped.insert("models".to_string());
        assert_eq!(next_owner(&q, &owners, &stopped), Some(("vm".into(), v(&["01-a", "02-b"]))));
        stopped.insert("vm".to_string());
        assert_eq!(next_owner(&q, &owners, &stopped), None);
        assert_eq!(next_owner(&v(&["gone"]), &owners, &HashSet::new()), None, "a name no step has is never played");
    }

    fn v(t: &[&str]) -> Vec<String> {
        t.iter().map(|s| s.to_string()).collect()
    }

    fn out(t: &str, verdict: Verdict, ms: u64, message: &str) -> Outcome {
        Outcome { test: t.into(), verdict, millis: ms, setup: 0, message: message.into() }
    }

    #[test]
    fn a_slow_foreground_names_the_tests_over_their_estimate_biggest_first() {
        let m = Memory { durations: vec!["a 1000 2000".into(), "b 5000".into(), "c 3000".into()], ..Memory::default() };
        let outs = [out("a", Verdict::Green, 2500, ""), out("b", Verdict::Green, 9000, ""), out("c", Verdict::Green, 3000, ""), out("new", Verdict::Green, 99000, "")];
        assert_eq!(over_estimate(&m, &outs, 3), "b 9000 ms for 5000, a 2500 ms for 2000");
        assert_eq!(over_estimate(&m, &outs, 1), "b 9000 ms for 5000");
        assert_eq!(over_estimate(&m, &[out("c", Verdict::Green, 3000, "")], 3), "");
    }

    #[test]
    fn a_test_slower_than_its_baseline_by_more_than_the_percent_is_named() {
        let m = Memory { durations: vec!["a 1000 2000".into(), "b 5000".into(), "c 3000".into()], ..Memory::default() };
        // a: 2500 for 2000 = +25 %; b: 9000 for 5000 = +80 %; c: 3600 for 3000 = +20 % exactly (not over).
        let outs = [out("a", Verdict::Green, 2500, ""), out("b", Verdict::Green, 9000, ""), out("c", Verdict::Green, 3600, ""), out("new", Verdict::Green, 99000, "")];
        assert_eq!(regressed(&m, &outs, 20), vec!["b 9000 ms for 5000", "a 2500 ms for 2000"]);
        assert_eq!(regressed(&m, &outs, 50), vec!["b 9000 ms for 5000"]);
        assert!(regressed(&m, &[out("b", Verdict::Red, 9000, "")], 20).is_empty(), "a red is judged by its verdict");
    }

    /// C13 (2026-12-25). Sabotages: a red replay dropped; a replay still slow excused; the limit of the replays gone.
    #[test]
    fn a_slow_test_is_accused_only_when_its_replay_is_slow_too() {
        let mut m = Memory::default();
        m.record(&[out("a", Verdict::Green, 2000, ""), out("b", Verdict::Green, 1000, "")], "k", "d", 300);
        let first = [out("a", Verdict::Green, 5000, ""), out("b", Verdict::Green, 1000, "")];
        let again = to_confirm(&regressed(&m, &first, 50));
        assert_eq!(again, ["a"]);
        let after = |replay: &[Outcome]| confirmed(&m, &first, &again, replay, 50);
        let back = after(&[out("a", Verdict::Green, 2100, "")]);
        assert_eq!((back[0].millis, back[1].millis), (2100, 1000), "a passing freeze: its real time is kept");
        assert!(regressed(&m, &back, 50).is_empty());
        assert_eq!(after(&[out("a", Verdict::Green, 4900, "")]), first, "slow twice: accused");
        assert_eq!(after(&[out("a", Verdict::Red, 900, "broken")])[0].verdict, Verdict::Red, "a red is never dropped");
        assert_eq!(after(&[out("a", Verdict::Unknown, 0, "")]), first, "no verdict excuses nothing");
        assert_eq!(after(&[]), first);
        assert_eq!(after(&[out("a", Verdict::Green, 2100, ""), out("b", Verdict::Red, 9, "x")])[1], first[1], "only what was asked");
        let lines = |n: usize| (0..n).map(|i| format!("t{i} 9 ms for 1")).collect::<Vec<_>>();
        assert_eq!((to_confirm(&lines(CONFIRM_MAX)).len(), to_confirm(&lines(CONFIRM_MAX + 1)).len()), (CONFIRM_MAX, 0));
    }

    /// Sabotages: the whole time judged against the whole time (a slow copy accuses the test); the preparation not kept
    /// in the memory (the next baseline is too high, a real regression hides); the plan fed the test's own time.
    #[test]
    fn a_slower_preparation_never_makes_a_test_regressed_and_still_counts_in_the_plan() {
        let with = |ms, setup| Outcome { setup, ..out("a", Verdict::Green, ms, "") };
        let mut m = Memory::default();
        m.record(&[with(3000, 1200)], "k", "d", 100);
        assert_eq!(m.durations, vec!["a 3000/1200"]);
        assert!(regressed(&m, &[with(7400, 5600)], 50).is_empty(), "1800 ms of test, as before");
        assert_eq!(regressed(&m, &[with(4000, 1200)], 50), vec!["a 2800 ms for 1800"], "the test itself got slower");
        m.record(&[with(7400, 5600)], "k", "d", 100);
        m.record(&[with(1900, 0)], "k", "d", 100);
        assert_eq!(m.durations, vec!["a 1900 7400/5600 3000/1200"]);
        assert_eq!(m.measured("a"), vec![1900, 7400, 3000], "the plan reads what the test costs the pass");
        m.record(&[with(2000, 0)], "k", "d", 100);
        assert_eq!(m.durations, vec!["a 2000 1900 7400/5600"]);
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
            lanes: 1,
            all: false,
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
            lanes: 1,
            all: false,
        };
        assert_eq!(allowance_ms(&r, &v(&["n1", "n2", "n3"]), 30_000, 10_000), 55_000, "rank 0 planned 45 s: allowed 45 + reserve");
        assert_eq!(allowance_ms(&r, &v(&["old"]), 30_000, 10_000), 30_000, "a small plan keeps the plain budget");
        assert_eq!(allowance_ms(&r, &v(&["never"]), 30_000, 10_000), 70_000, "never measured: its ceiling");
    }

    /// `lanes`: a runner playing N tests at once fills its budget in WALL time; `foreground all` leaves no queue;
    /// the allowance is the planned wall time (15/12/2026: 3 VM copies at once, the plan counted their sum, the
    /// background queue kept verdicts the pass needed).
    #[test]
    fn lanes_plan_wall_time_and_all_leaves_no_queue() {
        assert_eq!(wall_ms([3000, 1000, 1000, 1000], 1), 6000, "one lane = the sum");
        assert_eq!(wall_ms([3000, 1000, 1000, 1000], 3), 3000, "three lanes: the free one takes the next");
        assert_eq!(wall_ms([1000, 1000, 1000, 1000], 3), 2000, "the fourth waits for the first free");
        assert_eq!(wall_ms([], 3), 0);
        assert_eq!(wall_ms([5], 0), 5, "no lane counts as one");
        let m = memory(&["a 4000", "b 4000", "c 4000", "d 4000"]);
        let measured = |t: &str| m.measured(t);
        let (sel, none) = (v(&["a", "b", "c", "d"]), v(&[]));
        let req = |lanes: usize, all: bool| Request {
            budget_ms: 8000,
            first_rank_budgets: 4,
            priority: &none,
            selection: &sel,
            queued: &none,
            queued_red: &none,
            exists: &|_| true,
            measured: &measured,
            ceiling_ms: &|_| 60_000,
            lanes,
            all,
        };
        assert_eq!(choose(&req(1, false)), (v(&["a", "b"]), v(&["c", "d"])), "one lane: 8 s of sum");
        assert_eq!(choose(&req(2, false)).0.len(), 4, "two lanes: 8 s of wall time holds all four");
        assert_eq!(choose(&req(3, false)), (v(&["a", "b", "c", "d"]), v(&[])), "a fourth on a free lane at 4 s ends at 8 s");
        let small = Request { budget_ms: 1000, ..req(1, true) };
        assert_eq!(choose(&small), (v(&["a", "b", "c", "d"]), v(&[])), "all: nothing queued, whatever the budget");
        assert_eq!(allowance_ms(&small, &v(&["a", "b", "c", "d"]), 1000, 500), 16_500, "allowed: the planned wall + reserve");
        assert_eq!(allowance_ms(&req(3, true), &v(&["a", "b", "c", "d"]), 1000, 500), 8500, "three lanes: 8 s of wall + reserve");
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
            lanes: 1,
            all: false,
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

    /// Sabotages: the remote time joins the durations; a remote-only test counted new (rank 0) or without estimate.
    #[test]
    fn a_time_measured_on_another_machine_never_joins_this_ones() {
        let mut m = Memory { queued: v(&["a", "n"]), ..memory(&["a 3300"]) };
        let outs = [out("a", Verdict::Green, 1700, ""), out("n", Verdict::Green, 1600, "")];
        assert_eq!(m.record_queue(&outs, "K", "d", 100, true, false), (v(&["a", "n"]), v(&[])));
        assert_eq!((m.durations.clone(), m.queued.clone()), (v(&["a 3300", "n away"]), v(&[])));
        assert_eq!((m.known("a", 9), m.known("n", 9), m.known("new", 9)), (vec![3300], vec![9], vec![]));
        assert!(regressed(&m, &[out("n", Verdict::Green, 9000, "")], 50).is_empty(), "no baseline from another machine");
        m.record(&[out("n", Verdict::Green, 3100, "")], "K", "d", 100);
        assert_eq!(m.durations, v(&["a 3300", "n 3100"]), "measured here: the word goes");
        m.record_queue(&[out("a", Verdict::Green, 3400, "")], "K", "d", 100, false, false);
        assert_eq!(m.measured("a"), vec![3400, 3300], "the same machine: its time counts");
    }

    /// Sabotages: a verdict on an older tree takes a test out of the newer bench's queue, or clears its red.
    #[test]
    fn a_verdict_on_an_older_tree_leaves_the_newer_benchs_queues_alone() {
        let kept = Memory { queued: v(&["a", "b"]), queued_red: v(&["r"]), ..Memory::default() };
        let outs = [out("a", Verdict::Green, 1, ""), out("b", Verdict::Red, 1, "x"), out("r", Verdict::Green, 1, "")];
        let mut m = kept.clone();
        assert_eq!(m.record_queue(&outs, "K", "d", 100, true, true), (v(&["a"]), v(&[])), "the mark of a waiting green alone");
        assert_eq!(m, kept);
        assert_eq!(m.record_queue(&outs, "K", "d", 100, true, false), (v(&["a", "r"]), v(&["b"])));
        assert_eq!((m.queued, m.queued_red), (v(&[]), v(&["b"])));
    }

    #[test]
    fn the_kept_duration_is_the_longest_of_the_last_three() {
        let mut m = Memory::default();
        for ms in [100, 900, 300, 200] {
            m.record(&[out("a", Verdict::Green, ms, "")], "k", "d", MESSAGE_CHARS);
        }
        assert_eq!(m.measured("a"), vec![200, 300, 900]);
        assert_eq!(estimate(&m.measured("a"), 60_000), 900);
        assert_eq!(estimate(&[], 42), 42);
    }

    #[test]
    fn red_then_green_under_the_same_key_is_flaky() {
        let mut m = Memory { queued: v(&["a"]), ..Memory::default() };
        m.record(&[out("a", Verdict::Red, 10, "RED window missing")], "k1", "d1", MESSAGE_CHARS);
        assert_eq!(m.queued_red, v(&["a"]));
        assert!(m.queued.is_empty());
        m.record(&[out("a", Verdict::Green, 10, "")], "k1", "d2", MESSAGE_CHARS);
        assert_eq!(m.flaky, v(&["a k1 d2 RED window missing"]));
        assert!(m.queued_red.is_empty() && m.red_keys.is_empty());
        let mut m = Memory::default();
        m.record(&[out("b", Verdict::Red, 10, "x")], "k1", "d1", MESSAGE_CHARS);
        m.record(&[out("b", Verdict::Green, 10, "")], "k2", "d2", MESSAGE_CHARS);
        assert!(m.flaky.is_empty(), "code changed between red and green: a real fix");
    }

    #[test]
    fn a_flaky_test_keeps_its_whole_red_evidence_and_no_more() {
        let long = format!("{}CAUSE", "step; ".repeat(250));
        let mut m = Memory::default();
        m.record(&[out("a", Verdict::Red, 10, &long)], "k1", "d1", MESSAGE_CHARS);
        m.record(&[out("a", Verdict::Green, 10, "")], "k1", "d2", MESSAGE_CHARS);
        assert!(m.flaky[0].ends_with("CAUSE"), "the cause at the end of a long red is kept");
        m.record(&[out("b", Verdict::Red, 10, &"x".repeat(MESSAGE_CHARS + 50))], "k1", "d1", MESSAGE_CHARS);
        let kept = m.red_keys.iter().find(|l| key(l) == "b").map(|l| l.len()).unwrap_or(0);
        assert_eq!(kept, "b k1 ".len() + MESSAGE_CHARS, "bounded all the same");
        // The project's setting decides, never the default.
        m.record(&[out("c", Verdict::Red, 10, &"x".repeat(80))], "k1", "d1", 40);
        let kept = m.red_keys.iter().find(|l| key(l) == "c").map(|l| l.len()).unwrap_or(0);
        assert_eq!(kept, "c k1 ".len() + 40, "the length the project set");
    }

    #[test]
    fn unknown_goes_back_to_the_queue_never_green() {
        let mut m = Memory::default();
        m.record(&[out("a", Verdict::Unknown, 10, "")], "k", "d", MESSAGE_CHARS);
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

    /// C33 against the original shell policy, written as its own truth table (each of the 64 cases).
    #[test]
    fn make_room_equals_the_original_idle_stop_policy_on_every_case() {
        let (mut none, mut queue, mut res, mut both) = (0, 0, 0, 0);
        for n in 0..64u32 {
            let b = |i: u32| n & (1 << i) != 0;
            let f = RoomFacts { resource_up: b(0), live_bench: b(1), started_by_live: b(2), queue_running: b(3) };
            let a = RoomAsk { bench: b(4), short: b(5) };
            // The original script, step by step: `systemctl is-active arch-apercu || exit 0`, then the live bench
            // branch, then the queue branch, then the stop under the lock.
            let want: Vec<RoomAct> = if !f.resource_up {
                vec![]
            } else if f.live_bench && !(a.bench && a.short && !f.started_by_live) {
                if a.bench && a.short && f.queue_running { vec![RoomAct::StopQueue] } else { vec![] }
            } else if f.queue_running && !a.short {
                vec![]
            } else if f.queue_running {
                vec![RoomAct::StopQueue, RoomAct::StopResource]
            } else {
                vec![RoomAct::StopResource]
            };
            let got = make_room(f, a);
            assert_eq!(got, want, "case {n}: {f:?} {a:?}");
            match got.as_slice() {
                [] => none += 1,
                [RoomAct::StopQueue] => queue += 1,
                [RoomAct::StopResource] => res += 1,
                _ => both += 1,
            }
        }
        assert!(none > 0 && queue > 0 && res > 0 && both > 0, "{none} {queue} {res} {both}");
    }

    #[test]
    fn a_live_bench_keeps_the_resource_it_started_and_only_its_queue_yields() {
        let live = RoomFacts { resource_up: true, live_bench: true, started_by_live: true, queue_running: true };
        assert_eq!(make_room(live, RoomAsk { bench: true, short: true }), vec![RoomAct::StopQueue]);
        assert_eq!(make_room(live, RoomAsk { bench: false, short: true }), vec![]);
        // Before its start step, the resource is an earlier bench's, idle: stopped for the bench's own build.
        let before = RoomFacts { started_by_live: false, queue_running: false, ..live };
        assert_eq!(make_room(before, RoomAsk { bench: true, short: true }), vec![RoomAct::StopResource]);
        assert_eq!(make_room(RoomFacts::default(), RoomAsk { bench: true, short: true }), vec![]);
        let idle = RoomFacts { resource_up: true, ..RoomFacts::default() };
        assert_eq!(make_room(idle, RoomAsk::default()), vec![RoomAct::StopResource]);
        let queued = RoomFacts { queue_running: true, ..idle };
        assert_eq!(make_room(queued, RoomAsk::default()), vec![]);
        assert_eq!(room_words(&v(&["up", "short"])), Ok((idle, RoomAsk { bench: false, short: true })));
        assert!(room_words(&v(&["up", "later"])).unwrap_err().contains("\"later\""));
        assert_eq!((RoomAct::StopQueue.word(), RoomAct::StopResource.word()), ("stop-queue", "stop-resource"));
    }
}
