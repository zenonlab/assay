//! THE TEST-TIME QUOTA (contract C7, C8, C9). A reservoir of seconds refills by one second every
//! `ratio` real seconds, capped at `full`. With `ratio 30, full 1`: one minute of green tests buys a
//! 30-minute pause, and two benches in a row are impossible. Only a GREEN run is paid, once; a mutation
//! run pays for everything it plays (its red is the proof). Pure functions: the caller reads and writes
//! the state line (`balance instant`).
//! WARNING: `ratio`, `full` and `quota` are the project owner's values, read from assay.conf, never written here.
//! `quota off` (C7): the reservoir is still paid and shown, but never refuses a bench (a framework option: a
//! project whose method already batches its proofs does not need the pause).

use assay_state::{Outcome, Verdict};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings {
    pub ratio: u64,
    pub full: i64,
    /// `quota on` = true. WARNING never defaulted: assay.conf says it, or the bench is refused.
    pub enforced: bool,
}

/// The written quota state: balance in seconds (negative = debt) at instant `at` (seconds since 1970).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reading {
    pub balance: i64,
    pub at: u64,
}

impl Reading {
    pub fn parse(text: &str) -> Option<Reading> {
        let mut w = text.split_whitespace();
        Some(Reading { balance: w.next()?.parse().ok()?, at: w.next()?.parse().ok()? })
    }
    pub fn render(&self) -> String {
        format!("{} {}", self.balance, self.at)
    }
}

/// Balance at `now`: the reading plus one second per `ratio` seconds elapsed, capped at `full`. No
/// reading = full reservoir.
pub fn balance(s: Settings, r: Option<Reading>, now: u64) -> i64 {
    match r {
        None => s.full,
        Some(r) => (r.balance + (now.saturating_sub(r.at) / s.ratio.max(1)) as i64).min(s.full),
    }
}

/// Refusal: the balance and the minutes until one second is available again.
#[derive(Debug, PartialEq, Eq)]
pub struct Refusal {
    pub balance: i64,
    pub minutes: u64,
}

pub fn may_run(s: Settings, r: Option<Reading>, now: u64) -> Result<(), Refusal> {
    let b = balance(s, r, now);
    if b > 0 || !s.enforced {
        return Ok(());
    }
    Err(Refusal { balance: b, minutes: ((1 - b) as u64 * s.ratio).div_ceil(60) })
}

/// Seconds to charge for these outcomes: per test, rounded up; green only, unless `all`.
pub fn cost(outcomes: &[Outcome], all: bool) -> u64 {
    outcomes.iter().filter(|o| all || o.verdict == Verdict::Green).map(|o| o.millis.div_ceil(1000)).sum()
}

/// The reading after paying `seconds` at `now`.
pub fn pay(s: Settings, r: Option<Reading>, now: u64, seconds: u64) -> Reading {
    Reading { balance: balance(s, r, now) - seconds as i64, at: now }
}

/// The line a fix commit carries to earn a repair (C9): the measurement that names the cause.
pub const PROOF: &str = "Measured:";

/// Why a repair is refused (C9); `None` = the reds alone replay, even with an empty reservoir.
#[derive(Debug, PartialEq, Eq)]
pub enum NoRepair {
    NoRed,
    SameCode,
    /// No commit since the red carries a `Measured:` line: a guess is never replayed for free.
    NoProof,
    /// These reds already had their repair: a second try waits for the quota like any run.
    AlreadyRepaired,
}

/// REPAIR (C9): reds in the background queue, code changed since the last red, a commit since that red
/// carrying the measured cause (`PROOF`), and none of these reds repaired before ⇒ the reds alone run
/// again, ONCE. A bench is never a trial-and-error loop: one measured fix, one replay, then the quota.
pub fn repair(reds_queued: bool, key_of_last_red: Option<&str>, current_key: &str, proof: bool, already_repaired: bool) -> Result<(), NoRepair> {
    if !reds_queued {
        Err(NoRepair::NoRed)
    } else if key_of_last_red == Some(current_key) {
        Err(NoRepair::SameCode)
    } else if !proof {
        Err(NoRepair::NoProof)
    } else if already_repaired {
        Err(NoRepair::AlreadyRepaired)
    } else {
        Ok(())
    }
}

/// Does this commit text (messages since the red) carry a measurement line?
pub fn has_proof(messages: &str) -> bool {
    messages.lines().any(|l| l.trim_start().starts_with(PROOF) && l.trim().len() > PROOF.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: Settings = Settings { ratio: 30, full: 1, enforced: true };

    fn o(v: Verdict, ms: u64) -> Outcome {
        Outcome { test: "t".into(), verdict: v, millis: ms, setup: 0, message: String::new() }
    }

    #[test]
    fn one_green_minute_costs_thirty_minutes() {
        let after = pay(S, None, 1000, cost(&[o(Verdict::Green, 60_000)], false));
        assert_eq!(after, Reading { balance: -59, at: 1000 });
        assert_eq!(may_run(S, Some(after), 1000 + 30 * 60 - 1), Err(Refusal { balance: 0, minutes: 1 }));
        assert_eq!(may_run(S, Some(after), 1000 + 30 * 60), Ok(()));
    }

    #[test]
    fn quota_off_never_refuses_but_still_counts() {
        let off = Settings { enforced: false, ..S };
        let after = pay(off, None, 0, 600);
        assert_eq!(after, Reading { balance: -599, at: 0 }, "still paid: the balance stays readable");
        assert_eq!(may_run(off, Some(after), 1), Ok(()));
        assert!(may_run(S, Some(after), 1).is_err(), "the same debt refuses when the quota is on");
    }

    #[test]
    fn two_benches_in_a_row_are_impossible() {
        let after = pay(S, None, 0, 1);
        assert!(may_run(S, Some(after), 1).is_err());
        assert_eq!(balance(S, Some(Reading { balance: -5, at: 0 }), 10_000_000), 1, "capped at full: no burst");
    }

    #[test]
    fn only_green_is_paid_except_mutation_runs() {
        let r = [o(Verdict::Green, 1500), o(Verdict::Red, 9000), o(Verdict::Unknown, 4000)];
        assert_eq!(cost(&r, false), 2, "rounded up, red and unknown free");
        assert_eq!(cost(&r, true), 2 + 9 + 4);
    }

    #[test]
    fn repair_needs_changed_code_a_measurement_and_happens_once() {
        assert_eq!(repair(true, Some("a"), "b", true, false), Ok(()));
        assert_eq!(repair(true, Some("a"), "a", true, false), Err(NoRepair::SameCode));
        assert_eq!(repair(false, Some("a"), "b", true, false), Err(NoRepair::NoRed));
        assert_eq!(repair(true, Some("a"), "b", false, false), Err(NoRepair::NoProof), "a guessed fix replays free");
        assert_eq!(repair(true, Some("a"), "b", true, true), Err(NoRepair::AlreadyRepaired), "a second free try");
    }

    #[test]
    fn proof_is_a_measurement_line() {
        assert!(has_proof("Fix the radio\n\nMeasured: nmcli radio wifi => enabled, the piece read off\n"));
        assert!(!has_proof("Fix the radio\n\nMeasured:\n"), "an empty proof");
        assert!(!has_proof("Fix the radio, probably a race"));
    }

    #[test]
    fn reading_round_trips() {
        let r = Reading { balance: -42, at: 1_700_000_000 };
        assert_eq!(Reading::parse(&r.render()), Some(r));
        assert_eq!(Reading::parse("abc"), None);
    }
}
