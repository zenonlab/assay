//! Refusals of the week, every session of this machine together: how many times a guard had to stop a gesture
//! because what it knew had not reached the agent first. One ledger, `<week> \t <class> \t <n>` lines, where
//! `<week>` is the Monday (UTC) starting it and `<class>` a `refusal: …` class of the session report. PURE: the
//! shell reads the ledger, adds what a turn counted (`add`), writes it back.
//! WARNING: a delta, never a total, is added: the session report counts from the start of ITS session, so the
//! shell adds the difference between two reads of the same session (`deltas`).

use std::collections::BTreeMap;

/// Weeks kept (the newest), space is declared.
pub const WEEKS_MAX: usize = 8;

/// Civil date `YYYY-MM-DD` of a day number since 1970-01-01 (H. Hinnant's algorithm, exact, UTC).
pub fn civil(days: i64) -> String {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

/// The Monday starting the week of a time in seconds since the epoch (1970-01-01 was a Thursday).
pub fn week_of(epoch_s: u64) -> String {
    let d = (epoch_s / 86_400) as i64;
    civil(d - (d + 3).rem_euclid(7))
}

/// Refusal counts of a session report's failure classes.
pub fn refusals(failures: &BTreeMap<String, crate::report::Tally>) -> BTreeMap<String, u64> {
    failures.iter().filter(|(k, _)| k.starts_with("refusal: ")).map(|(k, t)| (k.clone(), t.n)).collect()
}

/// What grew between two reads of the same session (a class that shrank = a new session state: nothing added).
pub fn deltas(before: &BTreeMap<String, u64>, after: &BTreeMap<String, u64>) -> Vec<(String, u64)> {
    after.iter().filter_map(|(k, n)| n.checked_sub(*before.get(k).unwrap_or(&0)).filter(|d| *d > 0).map(|d| (k.clone(), d))).collect()
}

fn read(ledger: &str) -> BTreeMap<(String, String), u64> {
    let mut m = BTreeMap::new();
    for l in ledger.lines() {
        let mut f = l.splitn(3, '\t');
        if let (Some(w), Some(c), Some(n)) = (f.next(), f.next(), f.next().and_then(|n| n.trim().parse::<u64>().ok())) {
            *m.entry((w.to_string(), c.to_string())).or_insert(0) += n;
        }
    }
    m
}

/// The ledger with `deltas` added to `week`, only the newest `WEEKS_MAX` weeks kept.
pub fn add(ledger: &str, week: &str, deltas: &[(String, u64)]) -> String {
    let mut m = read(ledger);
    for (c, d) in deltas {
        *m.entry((week.to_string(), c.replace(['\t', '\n', '\r'], " "))).or_insert(0) += d;
    }
    let mut weeks: Vec<&String> = m.keys().map(|(w, _)| w).collect();
    weeks.dedup();
    let keep: Vec<String> = weeks.iter().rev().take(WEEKS_MAX).map(|w| w.to_string()).collect();
    m.iter().filter(|((w, _), _)| keep.contains(w)).map(|((w, c), n)| format!("{w}\t{c}\t{n}\n")).collect()
}

/// One line: the refusals of `week`, the most frequent first, with the previous week's total beside it.
pub fn text(ledger: &str, week: &str) -> String {
    let m = read(ledger);
    let mut this: Vec<(&String, &u64)> = m.iter().filter(|((w, _), _)| w == week).map(|((_, c), n)| (c, n)).collect();
    this.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
    let total: u64 = this.iter().map(|(_, n)| **n).sum();
    let before = m.keys().map(|(w, _)| w).filter(|w| w.as_str() < week).max();
    let prev = before.map(|p| format!(", week of {p}: {}", m.iter().filter(|((w, _), _)| w == p).map(|(_, n)| n).sum::<u64>())).unwrap_or_default();
    let causes: Vec<String> = this.iter().take(5).map(|(c, n)| format!("{} x{n}", c.trim_start_matches("refusal: "))).collect();
    format!("Refusals in the week of {week}, every session: {total}{prev}{}", if causes.is_empty() { String::new() } else { format!(" ({})", causes.join("; ")) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_week_starts_on_monday() {
        assert_eq!(civil(0), "1970-01-01");
        assert_eq!(week_of(0), "1969-12-29");
        // 2026-12-11 is a Friday, 2026-12-07 a Monday, and a Monday is its own week.
        assert_eq!(week_of(1_796_990_400), "2026-12-07");
        assert_eq!(week_of(1_796_601_600), "2026-12-07");
        assert_eq!(week_of(1_796_601_599), "2026-11-30");
    }

    /// Sabotages: the session total added again at every turn (a delta is added), a shrunk class added as a
    /// huge number, weeks never evicted, the previous week missing from the line.
    #[test]
    fn the_ledger_adds_deltas_keeps_eight_weeks_and_compares_with_last_week() {
        let b: BTreeMap<String, u64> = [("refusal: delivery guard".to_string(), 2), ("refusal: x".to_string(), 5)].into();
        let a: BTreeMap<String, u64> = [("refusal: delivery guard".to_string(), 3), ("refusal: x".to_string(), 1), ("refusal: y".to_string(), 1)].into();
        assert_eq!(deltas(&b, &a), vec![("refusal: delivery guard".to_string(), 1), ("refusal: y".to_string(), 1)]);
        let mut l = add("", "2026-11-30", &[("refusal: x".into(), 4)]);
        l = add(&l, "2026-12-07", &deltas(&b, &a));
        l = add(&l, "2026-12-07", &[("refusal: delivery guard".into(), 2)]);
        assert_eq!(text(&l, "2026-12-07"), "Refusals in the week of 2026-12-07, every session: 4, week of 2026-11-30: 4 (delivery guard x3; y x1)");
        for i in 0..12 {
            l = add(&l, &format!("2027-01-{:02}", i + 10), &[("refusal: z".into(), 1)]);
        }
        assert_eq!(l.lines().count(), WEEKS_MAX);
        assert!(!l.contains("2026-"), "oldest weeks evicted");
    }
}
