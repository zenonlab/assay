//! `assay probe`: the PURE decisions alone, one call each, on the files of a folder, so another
//! implementation of the same contract (a project's former bench) can be fed the same inputs and
//! compared to assay, decision by decision (differential tests: the proof of zero regression).
//! WARNING: no decision is written here: each command only reads files, calls the library, writes back.
//!   assay probe choose <dir> <budget ms> <first-rank budgets>
//!       reads `tests` (`name ceiling-ms` per line: the tests that exist), `priority`, `selection`, and the
//!       memory (`durations`, `queued`, `queued-red`); prints the foreground, writes the new `queued`.
//!   assay probe record <dir> <code key> <date>        runner output on stdin; updates the memory files.
//!   assay probe quota <file> <now> <ratio> <full> balance | may | pay [all]
//!       balance: prints it; may: exit 0, or 4 with `balance minutes`; pay: runner output on stdin,
//!       charges its greens (`all`: every test played), writes the new reading, prints the seconds.
//!   assay probe full <dir> <commit> <now> <ratio>
//!       reads `full-running` and `full`; prints `due` or `not-due` (the bench's own reader, `full_due`).
//!   assay probe mutate <base tree> <tree> [first]      (run in the project: its assay.conf)
//!       prints `file line from to`, the mutation the lines added from base to tree offer, or nothing.

use std::io::Read;

use assay_queue::{Request, choose};
use assay_quota::{Reading, Settings, balance, cost, may_run, pay};
use assay_state::State;

use crate::{memory, plan, save};

const GREEN: i32 = 0;
const REFUSED: i32 = 2;
const QUOTA: i32 = 4;

fn number<T: std::str::FromStr>(v: &str, what: &str) -> Result<T, String> {
    v.parse().map_err(|_| format!("REFUSED: {what} \"{v}\" is not a number"))
}

fn words(st: &State, name: assay_state::Name) -> Vec<String> {
    st.lines(name).iter().flat_map(|l| l.split_whitespace().map(str::to_string).collect::<Vec<_>>()).collect()
}

fn choose_cmd(a: &[String]) -> Result<i32, String> {
    let [dir, budget, first] = a else { return Err("usage: assay probe choose <dir> <budget ms> <first-rank budgets>".into()) };
    let front = choose_on(&State::new(dir.as_str()).map_err(|e| e.to_string())?, number(budget, "budget")?, number(first, "first-rank budgets")?)?;
    println!("{}", front.join(" "));
    Ok(GREEN)
}

/// The foreground `choose` makes from a state folder's files (the queue it leaves is saved there).
fn choose_on(st: &State, budget_ms: u64, first_rank_budgets: u64) -> Result<Vec<String>, String> {
    let tests: Vec<(String, u64)> = st
        .lines(assay_state::name::TESTS)
        .iter()
        .filter_map(|l| {
            let mut w = l.split_whitespace();
            Some((w.next()?.to_string(), w.next()?.parse().ok()?))
        })
        .collect();
    let mut mem = memory(st);
    let (priority, selection) = (words(st, assay_state::name::PRIORITY), words(st, assay_state::name::SELECTION));
    let exists = |t: &str| tests.iter().any(|(n, _)| n == t);
    let measured = |t: &str| mem.measured(t);
    let ceiling = |t: &str| tests.iter().find(|(n, _)| n == t).map(|(_, c)| *c).unwrap_or(0);
    let (front, back) = choose(&Request {
        budget_ms,
        first_rank_budgets,
        priority: &priority,
        selection: &selection,
        queued: &mem.queued,
        queued_red: &mem.queued_red,
        exists: &exists,
        measured: &measured,
        ceiling_ms: &ceiling,
        lanes: 1,
        all: false,
    });
    mem.queued = back;
    save(st, &mem)?;
    Ok(front)
}

fn record_cmd(a: &[String]) -> Result<i32, String> {
    let [dir, key, date] = a else { return Err("usage: assay probe record <dir> <code key> <date> < runner-output".into()) };
    let st = State::new(dir.as_str()).map_err(|e| e.to_string())?;
    let mut input = String::new();
    std::io::stdin().read_to_string(&mut input).map_err(|e| e.to_string())?;
    let mut mem = memory(&st);
    // The old bench's parity: its default length, never a project setting.
    mem.record(&plan::outcomes(&input), key, date, assay_queue::MESSAGE_CHARS);
    save(&st, &mem)?;
    Ok(GREEN)
}

fn quota_cmd(a: &[String]) -> Result<i32, String> {
    let usage = "usage: assay probe quota <file> <now> <ratio> <full> balance | may | pay [all]";
    let (Some(file), Some(now), Some(ratio), Some(full), Some(what)) = (a.first(), a.get(1), a.get(2), a.get(3), a.get(4)) else { return Err(usage.into()) };
    let s = Settings { ratio: number(ratio, "ratio")?, full: number(full, "full")?, enforced: true };
    let now: u64 = number(now, "now")?;
    let reading = std::fs::read_to_string(file).ok().and_then(|t| Reading::parse(&t));
    match (what.as_str(), a.get(5)) {
        ("balance", None) => println!("{}", balance(s, reading, now)),
        ("may", None) => {
            if let Err(r) = may_run(s, reading, now) {
                println!("{} {}", r.balance, r.minutes);
                return Ok(QUOTA);
            }
        }
        ("pay", all) if all.is_none_or(|w| w == "all") => {
            let mut input = String::new();
            std::io::stdin().read_to_string(&mut input).map_err(|e| e.to_string())?;
            let seconds = cost(&plan::outcomes(&input), all.is_some());
            std::fs::write(file, pay(s, reading, now, seconds).render()).map_err(|e| e.to_string())?;
            println!("{seconds}");
        }
        _ => return Err(usage.into()),
    }
    Ok(GREEN)
}

fn full_cmd(a: &[String]) -> Result<i32, String> {
    let [dir, commit, now, ratio] = a else { return Err("usage: assay probe full <dir> <commit> <now> <ratio>".into()) };
    let st = State::new(dir.as_str()).map_err(|e| e.to_string())?;
    let due = crate::full_due(&st, commit, number(now, "now")?, number(ratio, "ratio")?);
    println!("{}", if due { "due" } else { "not-due" });
    Ok(GREEN)
}

fn mutate_cmd(a: &[String]) -> Result<i32, String> {
    let usage = "usage: assay probe mutate <base tree> <tree> [first]   (in the project, its assay.conf)";
    let (Some(base), Some(tree)) = (a.first(), a.get(1)) else { return Err(usage.into()) };
    let only_first = match a.get(2).map(String::as_str) {
        None => false,
        Some("first") => true,
        Some(_) => return Err(usage.into()),
    };
    let (root, state, s) = crate::load(&std::env::current_dir().map_err(|e| e.to_string())?)?;
    let b = { let mut b = crate::Bench::new(root, state, s); b.tree = tree.clone(); b };
    let first = crate::first_ranked(&b)?;
    if let Some(m) = crate::mutation_on(&b, &first, base, only_first) {
        println!("{} {} {} {}", m.file, m.line, m.from, m.to);
    }
    Ok(GREEN)
}

pub fn probe(args: &[String]) -> i32 {
    let r = match args.first().map(String::as_str) {
        Some("mutate") => mutate_cmd(&args[1..]),
        Some("full") => full_cmd(&args[1..]),
        Some("choose") => choose_cmd(&args[1..]),
        Some("record") => record_cmd(&args[1..]),
        Some("quota") => quota_cmd(&args[1..]),
        _ => Err("usage: assay probe choose | record | quota | full | mutate (see `assay probe` in probe.rs)".into()),
    };
    r.unwrap_or_else(|e| {
        println!("{e}");
        REFUSED
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Sabotage: a selected name the step does not have (a test renamed away) played, the real one dropped.
    #[test]
    fn choose_plays_only_the_tests_the_step_has() {
        let d = std::env::temp_dir().join(format!("assay-probe-choose-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let st = State::new(&d).unwrap();
        st.write(assay_state::name::TESTS, "t1 5000\n").unwrap();
        st.write(assay_state::name::SELECTION, "t1 ghost\n").unwrap();
        assert_eq!(choose_on(&st, 10_000, 1).unwrap(), ["t1"]);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// The probe replays the OLD bench's plan: one lane, a queue for what does not fit (never `foreground all`).
    #[test]
    fn the_probe_plans_one_lane_and_leaves_a_queue() {
        let d = std::env::temp_dir().join(format!("assay-probe-queue-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let st = State::new(&d).unwrap();
        st.write(assay_state::name::TESTS, "t1 8000\nt2 8000\nt3 8000\n").unwrap();
        st.write(assay_state::name::SELECTION, "t1 t2 t3\n").unwrap();
        let front = choose_on(&st, 10_000, 1).unwrap();
        assert!(front.len() < 3, "everything in the foreground: {front:?}");
        let _ = std::fs::remove_dir_all(&d);
    }
}
