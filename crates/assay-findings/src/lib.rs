//! FINDINGS (C28): what a test did BEYOND its verdict, judged by one rule set for every project.
//!
//! Three questions are asked of every step, whatever the project:
//! - are its inputs up to date? (`stale`: a project command names what is older than its sources);
//! - are its effects declared? (`state`: a probe the project declares, read before and after each test;
//!   `contagion`: tests that run slower than their own past right after the same test);
//! - is its failure explained? (`mute`: a red test that printed no cause).
//!
//! Each kind of finding follows the mode the project chose: `off`, `warn`, `refuse`, `skip`, `repair`.
//! WARNING: pure decisions only. Running a repair, replaying a test, reading the state folder belong to the
//! binary; a decision moved there could no longer be tested alone.

/// The closed list of findings. A new kind = a variant here, its word, its modes, and its test.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A probe key changed across a test: the test left the system in another state.
    State,
    /// Several tests in a row slower than their own past, right after the same test.
    Contagion,
    /// A red test that printed no cause.
    Mute,
    /// An artifact older than its sources, named by the project's `stale-check`.
    Stale,
}

impl Kind {
    pub const ALL: [Kind; 4] = [Kind::State, Kind::Contagion, Kind::Mute, Kind::Stale];

    pub fn word(self) -> &'static str {
        match self {
            Kind::State => "state",
            Kind::Contagion => "contagion",
            Kind::Mute => "mute",
            Kind::Stale => "stale",
        }
    }

    pub fn parse(w: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|k| k.word() == w)
    }

    /// The modes that MEAN something for this kind. `repair` needs a command that can put things back (a
    /// state key, an artifact); `skip` needs something to set aside (the tests after a changed state, the
    /// slowed tests, the bench on stale inputs); a mute red can only be said or refused.
    pub fn allows(self, m: Mode) -> bool {
        match self {
            Kind::State | Kind::Stale => true,
            Kind::Contagion => m != Mode::Repair,
            Kind::Mute => matches!(m, Mode::Off | Mode::Warn | Mode::Refuse),
        }
    }
}

/// What the bench does with a finding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Not judged.
    Off,
    /// Said (`assay-finding:` line, recalled before the verdict); the verdict is unchanged.
    Warn,
    /// The test (or the bench, for a stale input) is RED, the finding named.
    Refuse,
    /// What cannot be trusted is set aside as UNKNOWN (never green), back in the queue.
    Skip,
    /// The project's repair command runs; a repair that fails is a refusal.
    Repair,
}

impl Mode {
    pub fn parse(w: &str) -> Option<Mode> {
        Some(match w {
            "off" => Mode::Off,
            "warn" => Mode::Warn,
            "refuse" => Mode::Refuse,
            "skip" => Mode::Skip,
            "repair" => Mode::Repair,
            _ => return None,
        })
    }
}

/// A typed exception: this test may change this key (or slow those after it, key `-`), for this reason.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Allow {
    pub kind: Kind,
    pub test: String,
    pub key: String,
    pub reason: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Policy {
    modes: Vec<(Kind, Mode)>,
    /// A test is slow above this percentage of its typical duration (150 = half again as long).
    pub slow_percent: u64,
    /// How many slow tests in a row make a contagion.
    pub slow_run: usize,
    /// `key command`: the command that puts this probe key back.
    pub repairs: Vec<(String, String)>,
    /// `repairs-red key 'command'`: the test that changed this key is RED by name AND the key is put back, so the
    /// tests after it run on the delivered state (a residue is the culprit's fault, never the next test's).
    pub repairs_red: Vec<(String, String)>,
    pub allows: Vec<Allow>,
}

impl Policy {
    pub fn mode(&self, k: Kind) -> Mode {
        self.modes.iter().find(|(x, _)| *x == k).map(|(_, m)| *m).unwrap_or(Mode::Off)
    }

    fn allowed(&self, kind: Kind, test: &str, key: &str) -> Option<&Allow> {
        self.allows.iter().find(|a| a.kind == kind && a.test == test && (a.key == key || a.key == "-"))
    }

    pub fn repair(&self, key: &str) -> Option<&str> {
        self.repairs.iter().find(|(k, _)| k == key).map(|(_, c)| c.as_str())
    }

    pub fn repair_red(&self, key: &str) -> Option<&str> {
        self.repairs_red.iter().find(|(k, _)| k == key).map(|(_, c)| c.as_str())
    }

    /// Reads `repairs-red key 'command'...` (pairs). Refused: a key that also has a plain `repairs` (two answers
    /// to one change), or a state mode that never repairs nor refuses (the setting would change nothing).
    pub fn with_repairs_red(mut self, words: &[String]) -> Result<Policy, String> {
        if words.is_empty() {
            return Ok(self);
        }
        if words.len() % 2 != 0 {
            return Err("REFUSED: repairs-red takes pairs (key 'command')".into());
        }
        if !matches!(self.mode(Kind::State), Mode::Refuse | Mode::Repair) {
            return Err("REFUSED: repairs-red needs findings state=refuse or state=repair: it would change nothing".into());
        }
        for p in words.chunks(2) {
            if self.repair(&p[0]).is_some() {
                return Err(format!("REFUSED: key {} has both repairs and repairs-red", p[0]));
            }
            self.repairs_red.push((p[0].clone(), p[1].clone()));
        }
        Ok(self)
    }

    /// Exceptions naming a test the project does not have: DEAD, refused by name (an exception left behind
    /// would silence the next test that takes the name).
    pub fn dead_allows(&self, exists: &dyn Fn(&str) -> bool) -> Vec<String> {
        self.allows.iter().filter(|a| !exists(&a.test)).map(|a| format!("{} {} {}", a.kind.word(), a.test, a.key)).collect()
    }
}

/// Reads the settings: `findings kind=mode...` (EVERY kind, once: never a default, C17), `slow-factor`,
/// `slow-run` (only when contagion is judged), `repairs key 'command'...`, `findings-allow kind test key
/// 'reason'...`. Anything else is refused by name.
pub fn policy(findings: &[String], slow: Option<(u64, u64)>, repairs: &[String], allows: &[String]) -> Result<Policy, String> {
    let mut modes: Vec<(Kind, Mode)> = Vec::new();
    for w in findings {
        let (k, m) = w.split_once('=').ok_or_else(|| format!("REFUSED: findings: \"{w}\" is not kind=mode"))?;
        let kind = Kind::parse(k).ok_or_else(|| format!("REFUSED: findings: unknown kind \"{k}\" (state, contagion, mute, stale)"))?;
        let mode = Mode::parse(m).ok_or_else(|| format!("REFUSED: findings: unknown mode \"{m}\" (off, warn, refuse, skip, repair)"))?;
        if !kind.allows(mode) {
            return Err(format!("REFUSED: findings: {k}={m} means nothing (a {k} finding cannot be {m}ed)"));
        }
        if modes.iter().any(|(x, _)| *x == kind) {
            return Err(format!("REFUSED: findings: {k} declared twice"));
        }
        modes.push((kind, mode));
    }
    if let Some(k) = Kind::ALL.into_iter().find(|k| !modes.iter().any(|(x, _)| x == k)) {
        return Err(format!("REFUSED: findings: kind {} not declared (every kind is, `off` included)", k.word()));
    }
    let contagion = modes.iter().any(|(k, m)| *k == Kind::Contagion && *m != Mode::Off);
    let (slow_percent, slow_run) = match (contagion, slow) {
        (false, None) => (0, 0),
        (false, Some(_)) => return Err("REFUSED: slow-factor and slow-run are set while contagion is off: they would change nothing".into()),
        (true, None) => return Err("REFUSED: findings: contagion is judged, `slow-factor` and `slow-run` are required".into()),
        (true, Some((p, _))) if p <= 100 => return Err(format!("REFUSED: slow-factor {p} is not above 100 (percent of the typical duration)")),
        (true, Some((_, r))) if r < 2 => return Err(format!("REFUSED: slow-run {r}: one slow test is noise, a contagion takes 2 or more")),
        (true, Some((p, r))) => (p, r as usize),
    };
    if repairs.len() % 2 != 0 {
        return Err("REFUSED: repairs takes pairs (key 'command')".into());
    }
    let repairs: Vec<(String, String)> = repairs.chunks(2).map(|p| (p[0].clone(), p[1].clone())).collect();
    if allows.len() % 4 != 0 {
        return Err("REFUSED: findings-allow takes groups of four (kind test key 'reason')".into());
    }
    let allows = allows
        .chunks(4)
        .map(|a| {
            let kind = Kind::parse(&a[0]).ok_or_else(|| format!("REFUSED: findings-allow: unknown kind \"{}\"", a[0]))?;
            if a[3].trim().is_empty() {
                return Err(format!("REFUSED: findings-allow {} {}: an exception without its reason", a[0], a[1]));
            }
            Ok(Allow { kind, test: a[1].clone(), key: a[2].clone(), reason: a[3].clone() })
        })
        .collect::<Result<Vec<_>, String>>()?;
    Ok(Policy { modes, slow_percent, slow_run, repairs, repairs_red: Vec::new(), allows })
}

/// A probe's answer: the `assay-probe key=value…` lines of a test's output, nothing else (a test's own output may
/// hold `x=y` words). `None` = no probe line at all: the state was NOT MEASURED, never « every key gone ».
/// ⚠️ NEVER read an absent probe as an empty one: paid on 10/12/2026, a launcher that skipped its epilogue made
/// « Hyprland gone » and ran a repair for nothing.
pub fn probe(text: &str) -> Option<Vec<(String, String)>> {
    let lines: Vec<&str> = text.lines().filter_map(|l| l.trim_end_matches('\r').strip_prefix("assay-probe ")).collect();
    (!lines.is_empty()).then(|| key_values(&lines))
}

/// C28 noise, for EVERY project: before the first test the launcher reads its probe TWICE, nothing in between (two
/// `assay-probe` lines, one read per line). A key whose value differs is a program's chatter (a timestamp, a warning),
/// never the state: each later test would be judged on it and go red for nothing. Paid on 2026-12-15 in a downstream
/// project: timestamped warnings in a sound key, 5 routes red. One read = stability NOT MEASURED, refused as well.
/// ⚠️ NEVER accept a single read here: a launcher that forgets the second read would bring the class back in silence.
pub fn steady(text: &str) -> Result<(), String> {
    let reads: Vec<Vec<(String, String)>> = text.lines().filter_map(|l| l.trim_end_matches('\r').strip_prefix("assay-probe ")).map(|l| key_values(&[l])).collect();
    let [first, .., last] = reads.as_slice() else {
        return Err("the probe is read once before the first test: read it twice (two `assay-probe` lines, nothing between) so its stability is measured".to_string());
    };
    let noisy: Vec<String> = changes(first, last).into_iter().map(|c| c.key).collect();
    if noisy.is_empty() {
        return Ok(());
    }
    Err(format!("probe key(s) {} changed between two reads with no test between: a program's chatter, not the state (send its stderr elsewhere)", noisy.join(", ")))
}

/// The probe as `between` keeps it (`render_probe`): one `key=value` per line.
pub fn stored(text: &str) -> Vec<(String, String)> {
    key_values(&text.lines().map(|l| l.trim_end_matches('\r')).collect::<Vec<_>>())
}

/// `key=value` words, one or more per line. A key seen twice keeps its last value. Sorted by key.
fn key_values(lines: &[&str]) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for l in lines {
        for w in l.split_whitespace() {
            if let Some((k, v)) = w.split_once('=').filter(|(k, _)| !k.is_empty()) {
                out.retain(|(x, _)| x != k);
                out.push((k.to_string(), v.to_string()));
            }
        }
    }
    out.sort();
    out
}

/// C28: the state kept after a test = what it left, except each key a repair PUT BACK, kept at the value it was put
/// back to (`repaired`: key, value before the test). Keeping the leftover accused the next test of « changing » the
/// key back (2026-12-15: arch-config 38 left a window, repaired, then 31 red for its absence). Empty value = no key.
pub fn kept_after_repairs(after: &[(String, String)], repaired: &[(String, String)]) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = after.iter().filter(|(k, _)| !repaired.iter().any(|(r, _)| r == k)).cloned().collect();
    out.extend(repaired.iter().filter(|(_, v)| !v.is_empty()).cloned());
    out.sort();
    out
}

pub fn render_probe(p: &[(String, String)]) -> String {
    p.iter().map(|(k, v)| format!("{k}={v}\n")).collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub key: String,
    pub before: String,
    pub after: String,
}

/// Keys whose value differs before and after a test; a key missing on one side has the empty value.
pub fn changes(before: &[(String, String)], after: &[(String, String)]) -> Vec<Change> {
    let get = |p: &[(String, String)], k: &str| p.iter().find(|(x, _)| x == k).map(|(_, v)| v.clone()).unwrap_or_default();
    let mut keys: Vec<&String> = before.iter().chain(after.iter()).map(|(k, _)| k).collect();
    keys.sort();
    keys.dedup();
    keys.into_iter()
        .map(|k| Change { key: k.clone(), before: get(before, k), after: get(after, k) })
        .filter(|c| c.before != c.after)
        .collect()
}

/// What `assay between` does about ONE changed key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Act {
    Say(String),
    /// `red`: the test is also RED (`repairs-red`), the state put back all the same. `before`: the value the key had
    /// before the test, handed to the command (`ASSAY_KEY`, `ASSAY_BEFORE`): it puts back THAT value, never a guess.
    Repair { key: String, command: String, line: String, red: bool, before: String },
    Refuse(String),
    Skip(String),
}

/// The line every finding is said on, read back by the bench (`lines`).
pub const PREFIX: &str = "assay-finding: ";

fn state_line(test: &str, c: &Change, what: &str) -> String {
    let v = |s: &str| if s.is_empty() { "(none)".to_string() } else { s.to_string() };
    format!("{PREFIX}state {test} {} {} -> {}: {what}", c.key, v(&c.before), v(&c.after))
}

/// The decision for each key a test changed. An ALLOWED change is still repaired when a repair exists (the
/// next tests need the state back), but it is no finding: the exception said why.
pub fn judge_state(p: &Policy, test: &str, changed: &[Change]) -> Vec<Act> {
    let mode = p.mode(Kind::State);
    let mut acts = Vec::new();
    for c in changed {
        if mode == Mode::Off {
            continue;
        }
        let repair = p.repair(&c.key);
        let repair_red = p.repair_red(&c.key);
        if let Some(a) = p.allowed(Kind::State, test, &c.key) {
            let line = state_line(test, c, &format!("allowed ({})", a.reason));
            acts.push(match repair.or(repair_red) {
                Some(cmd) => Act::Repair { key: c.key.clone(), command: cmd.to_string(), line, red: false, before: c.before.clone() },
                None => Act::Say(line),
            });
            continue;
        }
        if let (Mode::Refuse | Mode::Repair, Some(cmd)) = (mode, repair_red) {
            let line = state_line(test, c, "refused and put back: the test leaves it changed (put it back in the test); the tests after it run on the delivered state");
            acts.push(Act::Repair { key: c.key.clone(), command: cmd.to_string(), line, red: true, before: c.before.clone() });
            continue;
        }
        acts.push(match (mode, repair) {
            (Mode::Warn, _) => Act::Say(state_line(test, c, "warn: the test leaves it changed")),
            (Mode::Refuse, _) => Act::Refuse(state_line(test, c, "refused: the test leaves it changed (put it back in the test, or declare an exception)")),
            (Mode::Skip, _) => Act::Skip(state_line(test, c, "skipped: the tests after it would run on another state")),
            (_, Some(cmd)) => Act::Repair { key: c.key.clone(), command: cmd.to_string(), line: state_line(test, c, "repaired: put it back in the test, or declare an exception"), red: false, before: c.before.clone() },
            (_, None) => Act::Refuse(state_line(test, c, "refused: no repair declared for this key")),
        });
    }
    acts
}

/// A test after which NO probe line came: its state is not measured. Never a repair (nothing says what to put
/// back), never green under `refuse`/`repair`: the launcher has a hole (an epilogue skipped by the test's own
/// `exit`, a probe printed on another stream). The kept state stays the one measured before.
pub fn judge_unmeasured(p: &Policy, test: &str) -> Vec<Act> {
    let line = |what: &str| format!("{PREFIX}state {test}: no `assay-probe` line after it, the state it left is not measured: {what}");
    match p.mode(Kind::State) {
        Mode::Off => Vec::new(),
        Mode::Warn => vec![Act::Say(line("warn"))],
        Mode::Skip => vec![Act::Skip(line("skipped: the tests after it would run on an unknown state"))],
        Mode::Refuse | Mode::Repair => vec![Act::Refuse(line("refused: the launcher must print the probe after every test, even one that exits by itself"))],
    }
}

/// `between`'s exit code: 1 a refusal (the test is red), 2 a skip (stop playing, the rest stays queued), 0 go on.
pub fn exit_code(acts: &[Act], repair_failed: bool) -> i32 {
    if repair_failed || acts.iter().any(|a| matches!(a, Act::Refuse(_) | Act::Repair { red: true, .. })) {
        1
    } else if acts.iter().any(|a| matches!(a, Act::Skip(_))) {
        2
    } else {
        0
    }
}

/// The typical duration of a test: the MEDIAN of its last greens (one slow run in three does not move it).
pub fn typical(greens: &[u64]) -> Option<u64> {
    let mut v = greens.to_vec();
    v.sort_unstable();
    v.get(v.len() / 2).copied().filter(|_| !v.is_empty())
}

fn slow(ms: u64, typ: Option<u64>, percent: u64) -> bool {
    typ.is_some_and(|t| t > 0 && ms * 100 > t * percent)
}

/// A CONTAGION: the first run of at least `slow_run` tests in a row, each slower than `slow_percent` of its
/// typical duration. The culprit is the test played right before the run (`-` = the preparation). A test
/// never measured breaks the run: it has no past to be slower than.
pub fn contagion(order: &[(String, u64)], typ: &dyn Fn(&str) -> Option<u64>, p: &Policy) -> Option<(String, Vec<String>)> {
    if p.slow_run == 0 {
        return None;
    }
    let mut i = 0;
    while i < order.len() {
        let mut j = i;
        while j < order.len() && slow(order[j].1, typ(&order[j].0), p.slow_percent) {
            j += 1;
        }
        if j - i >= p.slow_run {
            let culprit = if i == 0 { "-".to_string() } else { order[i - 1].0.clone() };
            return Some((culprit, order[i..j].iter().map(|(t, _)| t.clone()).collect()));
        }
        i = j.max(i + 1);
    }
    None
}

/// The contagion is PROVEN when the first slowed test, replayed ALONE, is back to its typical time: the
/// slowness came from what ran before it, never from the test itself or the machine.
pub fn proven(alone_ms: u64, typ: Option<u64>, p: &Policy) -> bool {
    typ.is_some() && !slow(alone_ms, typ, p.slow_percent)
}

/// The contagion's line and whether it refuses the step. An ALLOWED culprit is said, never refused.
pub fn contagion_line(p: &Policy, culprit: &str, slowed: &[String], proof: Option<bool>) -> (String, bool) {
    let mode = p.mode(Kind::Contagion);
    let proof_word = match proof {
        Some(true) => "PROVEN (the first one replayed alone is back to its usual time)",
        Some(false) => "not proven (the first one is slow alone too: itself or the machine)",
        None => "not replayed",
    };
    let who = if culprit == "-" { "the preparation".to_string() } else { culprit.to_string() };
    if let Some(a) = p.allowed(Kind::Contagion, culprit, "-") {
        return (format!("{PREFIX}contagion {who}: {} slower after it, {proof_word}; allowed ({})", slowed.join(" "), a.reason), false);
    }
    let refused = mode == Mode::Refuse && proof == Some(true);
    let what = match (mode, refused) {
        (_, true) => "refused: make it leave the system as it found it, or declare an exception",
        (Mode::Skip, _) => "skipped: the slowed tests are UNKNOWN, back in the queue",
        _ => "warn",
    };
    (format!("{PREFIX}contagion {who}: {} slower than their usual time right after it, {proof_word}; {what}", slowed.join(" ")), refused)
}

/// The line of a slow run in an ISOLATED step (each test on its own throwaway copy, several at once): nothing crosses
/// from one test to the next, so the run is LOAD (tests sharing the machine at the same moment), never a contagion:
/// said, never refused, never skipped, never replayed; the step's budget (C13) judges the time. Pure, tested.
pub fn load_line(slowed: &[String], why: &str) -> String {
    format!("{PREFIX}load: {} slower than their usual time while other copies played ({why}): no contagion possible, the step budget judges the time", slowed.join(" "))
}

/// A red that says nothing: the reader cannot tell what broke. Its line and whether it refuses.
pub fn mute_line(p: &Policy, test: &str) -> Option<(String, bool)> {
    match p.mode(Kind::Mute) {
        Mode::Off => None,
        m => Some((format!("{PREFIX}mute {test}: red without a cause (print `assay-red: {test} <cause>`); {}", if m == Mode::Refuse { "refused" } else { "warn" }), m == Mode::Refuse)),
    }
}

/// A stale-check's answer: one line per stale artifact (`<artifact> <why>`), empty = everything fresh.
pub fn stale(output: &str) -> Vec<String> {
    output.lines().map(|l| l.trim_end_matches('\r').trim()).filter(|l| !l.is_empty()).map(|l| format!("{PREFIX}stale {l}")).collect()
}

/// Every finding line of a run's output, in order.
pub fn lines(output: &str) -> Vec<String> {
    output.lines().map(|l| l.trim_end_matches('\r')).filter(|l| l.starts_with(PREFIX)).map(str::to_string).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    fn pol(f: &[&str]) -> Policy {
        let slow = (!f.contains(&"contagion=off")).then_some((150, 3));
        policy(&s(f), slow, &s(&["pid", "sh fix.sh"]), &s(&["state", "54-relance", "pid", "it restarts the session"])).unwrap()
    }

    /// Sabotage (2026-12-15): the leftover kept, the next test accused of putting the key back.
    #[test]
    fn a_key_put_back_is_kept_at_its_value_before_never_the_leftover() {
        let p = |v: &[(&str, &str)]| v.iter().map(|(k, x)| (k.to_string(), x.to_string())).collect::<Vec<_>>();
        let after = p(&[("windows", "coquille-reglages,"), ("sound", "50")]);
        let kept = kept_after_repairs(&after, &p(&[("windows", "(none)")]));
        assert_eq!(kept, p(&[("sound", "50"), ("windows", "(none)")]));
        assert!(changes(&kept, &p(&[("sound", "50"), ("windows", "(none)")])).is_empty(), "the next test changes nothing");
        assert_eq!(kept_after_repairs(&after, &p(&[("windows", "")])), p(&[("sound", "50")]), "a key absent before stays absent");
        assert_eq!(kept_after_repairs(&after, &[]), p(&[("sound", "50"), ("windows", "coquille-reglages,")]));
    }

    #[test]
    fn every_kind_is_declared_once_with_a_mode_that_means_something() {
        let all = ["state=repair", "contagion=refuse", "mute=refuse", "stale=warn"];
        assert!(policy(&s(&all), Some((150, 3)), &[], &[]).is_ok());
        let e = policy(&s(&all[..3]), Some((150, 3)), &[], &[]).unwrap_err();
        assert!(e.contains("kind stale not declared"), "{e}");
        assert!(policy(&s(&["state=repair", "contagion=repair", "mute=off", "stale=off"]), Some((150, 3)), &[], &[]).unwrap_err().contains("means nothing"));
        assert!(policy(&s(&["state=off", "contagion=off", "mute=skip", "stale=off"]), None, &[], &[]).unwrap_err().contains("means nothing"));
        assert!(policy(&s(&["state=off", "state=warn", "contagion=off", "mute=off", "stale=off"]), None, &[], &[]).unwrap_err().contains("twice"));
        assert!(policy(&s(&["state=loud", "contagion=off", "mute=off", "stale=off"]), None, &[], &[]).unwrap_err().contains("unknown mode"));
        assert!(policy(&s(&["state=off", "contagion=warn", "mute=off", "stale=off"]), None, &[], &[]).unwrap_err().contains("slow-factor"));
        assert!(policy(&s(&["state=off", "contagion=off", "mute=off", "stale=off"]), Some((150, 3)), &[], &[]).unwrap_err().contains("change nothing"));
        assert!(policy(&s(&["state=off", "contagion=warn", "mute=off", "stale=off"]), Some((100, 3)), &[], &[]).unwrap_err().contains("not above 100"));
        assert!(policy(&s(&["state=off", "contagion=warn", "mute=off", "stale=off"]), Some((150, 1)), &[], &[]).unwrap_err().contains("noise"));
        assert!(policy(&s(&all), Some((150, 3)), &s(&["pid"]), &[]).unwrap_err().contains("pairs"));
        assert!(policy(&s(&all), Some((150, 3)), &[], &s(&["state", "t", "k", " "])).unwrap_err().contains("without its reason"));
        assert!(policy(&s(&all), Some((150, 3)), &[], &s(&["loud", "t", "k", "r"])).unwrap_err().contains("unknown kind"));
    }

    #[test]
    fn a_probe_reads_key_values() {
        let p = probe("assay-probe pid=12 tty=tty1\r\nnoise=1\nassay-probe pid=13 =x\n").unwrap();
        assert_eq!(p, vec![("pid".to_string(), "13".to_string()), ("tty".to_string(), "tty1".to_string())]);
        assert_eq!(render_probe(&p), "pid=13\ntty=tty1\n");
        assert_eq!(stored(&render_probe(&p)), p);
        // No probe line = not measured, never an empty state; an empty value is a measure.
        assert_eq!(probe("vert ok x=1\n"), None);
        assert_eq!(probe("assay-probe hyprland=\n"), Some(vec![("hyprland".to_string(), String::new())]));
        let c = changes(&stored("pid=12\ngone=1"), &stored("pid=13\nnew=2\n"));
        assert_eq!(c.iter().map(|c| (c.key.as_str(), c.before.as_str(), c.after.as_str())).collect::<Vec<_>>(), [("gone", "1", ""), ("new", "", "2"), ("pid", "12", "13")]);
        assert!(changes(&stored("pid=1"), &stored("pid=1")).is_empty());
    }

    /// Sabotage seen red (10/12/2026): repair chosen for every mode, or an allowed change refused.
    #[test]
    fn a_changed_state_follows_its_mode() {
        let c = vec![Change { key: "pid".into(), before: "1".into(), after: "2".into() }];
        let other = vec![Change { key: "tty".into(), before: "tty1".into(), after: "tty2".into() }];
        let act = |m: &str, t: &str, c: &[Change]| judge_state(&pol(&[&format!("state={m}"), "contagion=off", "mute=off", "stale=off"]), t, c);
        assert!(act("off", "a", &c).is_empty());
        assert!(matches!(&act("warn", "a", &c)[0], Act::Say(l) if l.contains("state a pid 1 -> 2: warn")));
        assert!(matches!(&act("refuse", "a", &c)[0], Act::Refuse(_)));
        assert!(matches!(&act("skip", "a", &c)[0], Act::Skip(_)));
        assert!(matches!(&act("repair", "a", &c)[0], Act::Repair { command, before, .. } if command == "sh fix.sh" && before == "1"));
        assert!(matches!(&act("repair", "a", &other)[0], Act::Refuse(l) if l.contains("no repair declared")), "no repair for the key: refused");
        // The exception: repaired (the next tests need it back) but said allowed, never refused.
        assert!(matches!(&act("refuse", "54-relance", &c)[0], Act::Repair { line, .. } if line.contains("allowed (it restarts the session)")));
        assert!(matches!(&act("refuse", "54-relance", &other)[0], Act::Refuse(_)), "the exception names its key only");
        assert_eq!(exit_code(&act("refuse", "a", &c), false), 1);
        assert_eq!(exit_code(&act("skip", "a", &c), false), 2);
        assert_eq!(exit_code(&act("repair", "a", &c), false), 0);
        assert_eq!(exit_code(&act("repair", "a", &c), true), 1, "a failed repair is a refusal");
        let p = policy(&s(&["state=off", "contagion=off", "mute=off", "stale=off"]), None, &[], &s(&["state", "54-relance", "pid", "r"])).unwrap();
        assert_eq!(p.dead_allows(&|t| t == "54-relance"), Vec::<String>::new());
        assert_eq!(p.dead_allows(&|_| false), ["state 54-relance pid"]);
    }

    /// Sabotage: one read accepted (stability never measured), or a changed key let through (noise judged as state).
    #[test]
    fn a_probe_key_that_changes_with_no_test_between_two_reads_is_noise_never_state() {
        assert!(steady("assay-probe a=1 b=2\n").unwrap_err().contains("read once"));
        assert!(steady("x\n").is_err(), "no read at all");
        let e = steady("assay-probe a=1 b=W_02:08:42\nvert\r\nassay-probe a=1 b=W_02:08:45\n").unwrap_err();
        assert!(e.contains("key(s) b changed"), "{e}");
        assert_eq!(steady("assay-probe a=1 b=2\nassay-probe a=1 b=2\r\n"), Ok(()));
    }

    /// Sabotage: `repairs-red` read as a plain repair (the culprit stays green), or as a plain refusal (the tests
    /// after it inherit the residue).
    #[test]
    fn a_residue_reds_its_test_by_name_and_is_put_back_for_the_next() {
        let win = vec![Change { key: "windows".into(), before: "".into(), after: "Thunar,".into() }];
        let with = |m: &str| pol(&[&format!("state={m}"), "contagion=off", "mute=off", "stale=off"]).with_repairs_red(&s(&["windows", "sh close.sh"])).unwrap();
        for m in ["repair", "refuse"] {
            let a = judge_state(&with(m), "23", &win);
            assert!(matches!(&a[0], Act::Repair { command, red: true, line, before, .. } if command == "sh close.sh" && line.contains("refused and put back") && before.is_empty()), "{m}");
            assert_eq!(exit_code(&a, false), 1, "{m}: the culprit is red");
        }
        // The plain keys keep their meaning: zero change for a project without repairs-red.
        let c = vec![Change { key: "pid".into(), before: "1".into(), after: "2".into() }];
        assert_eq!(exit_code(&judge_state(&with("repair"), "a", &c), false), 0);
        // An allowed change is put back, never red.
        let allowed = policy(&s(&["state=repair", "contagion=off", "mute=off", "stale=off"]), None, &[], &s(&["state", "54-relance", "windows", "r"]))
            .unwrap()
            .with_repairs_red(&s(&["windows", "sh close.sh"]))
            .unwrap();
        let a = judge_state(&allowed, "54-relance", &win);
        assert!(matches!(&a[..], [Act::Repair { red: false, .. }]), "{a:?}");
        assert_eq!(exit_code(&a, false), 0);
        let both = pol(&["state=repair", "contagion=off", "mute=off", "stale=off"]);
        assert!(both.clone().with_repairs_red(&s(&["pid", "x"])).unwrap_err().contains("both"));
        assert!(both.clone().with_repairs_red(&s(&["windows"])).unwrap_err().contains("pairs"));
        let off = pol(&["state=warn", "contagion=off", "mute=off", "stale=off"]);
        assert!(off.with_repairs_red(&s(&["windows", "x"])).unwrap_err().contains("change nothing"));
        let p = policy(&s(&["state=off", "contagion=off", "mute=off", "stale=off"]), None, &[], &s(&["state", "54-relance", "pid", "r"])).unwrap();
        assert_eq!(p.dead_allows(&|_| false), ["state 54-relance pid"]);
    }

    /// Sabotage seen red (10/12/2026): an unmeasured test repaired, or let through under `repair`.
    #[test]
    fn a_test_without_its_probe_is_not_measured_never_changed() {
        let act = |m: &str| judge_unmeasured(&pol(&[&format!("state={m}"), "contagion=off", "mute=off", "stale=off"]), "76-format");
        assert!(act("off").is_empty());
        assert!(matches!(&act("warn")[0], Act::Say(l) if l.contains("state 76-format: no `assay-probe` line")));
        assert!(matches!(&act("skip")[0], Act::Skip(_)));
        assert!(matches!(&act("refuse")[0], Act::Refuse(_)));
        assert!(matches!(&act("repair")[0], Act::Refuse(l) if l.contains("even one that exits by itself")), "nothing says what to put back");
    }

    /// The case of 10/12/2026: after 54, nine routes twice as slow. Sabotage seen red: the culprit taken as
    /// the first slowed test, or a run of 2 accepted for slow-run 3.
    #[test]
    fn a_contagion_names_the_test_before_it() {
        let p = pol(&["state=off", "contagion=refuse", "mute=off", "stale=off"]);
        let typ = |t: &str| match t {
            "new" => None,
            _ => Some(1000),
        };
        let o = |v: &[(&str, u64)]| v.iter().map(|(t, m)| (t.to_string(), *m)).collect::<Vec<_>>();
        let run = o(&[("a", 1000), ("54", 1000), ("b", 2100), ("c", 2400), ("d", 1900), ("e", 900)]);
        assert_eq!(contagion(&run, &typ, &p), Some(("54".into(), s(&["b", "c", "d"]))));
        assert_eq!(contagion(&o(&[("a", 1000), ("b", 2100), ("c", 2400), ("e", 900)]), &typ, &p), None, "two slow: noise");
        assert_eq!(contagion(&o(&[("b", 2100), ("c", 2400), ("d", 1600)]), &typ, &p), Some(("-".into(), s(&["b", "c", "d"]))));
        assert_eq!(contagion(&o(&[("a", 1), ("b", 2100), ("new", 9000), ("c", 2400), ("d", 1600)]), &typ, &p), None, "never measured breaks the run");
        assert_eq!(contagion(&o(&[("a", 1), ("b", 1500), ("c", 1500), ("d", 1500)]), &typ, &p), None, "exactly 150 %: not slower");
        assert_eq!(typical(&[3000, 1000, 1100]), Some(1100));
        assert_eq!(typical(&[]), None);
        assert!(proven(1100, Some(1000), &p) && !proven(2000, Some(1000), &p) && !proven(10, None, &p));
        let (l, refused) = contagion_line(&p, "54", &s(&["b", "c"]), Some(true));
        assert!(refused && l.contains("contagion 54: b c") && l.contains("PROVEN"), "{l}");
        assert!(!contagion_line(&p, "54", &s(&["b"]), Some(false)).1, "never refused unproven");
        let w = pol(&["state=off", "contagion=warn", "mute=off", "stale=off"]);
        assert!(!contagion_line(&w, "54", &s(&["b"]), Some(true)).1);
        let allowed = policy(&s(&["state=off", "contagion=refuse", "mute=off", "stale=off"]), Some((150, 3)), &[], &s(&["contagion", "54", "-", "a restart warms up"])).unwrap();
        assert!(!contagion_line(&allowed, "54", &s(&["b"]), Some(true)).1);
    }

    #[test]
    fn mute_and_stale_are_said() {
        let p = pol(&["state=off", "contagion=off", "mute=refuse", "stale=off"]);
        assert_eq!(mute_line(&p, "t").map(|x| x.1), Some(true));
        assert!(mute_line(&pol(&["state=off", "contagion=off", "mute=off", "stale=off"]), "t").is_none());
        assert_eq!(stale("\nassay older than its sources\r\n  \n"), ["assay-finding: stale assay older than its sources"]);
        assert_eq!(lines("x\nassay-finding: mute t: y\r\nz"), ["assay-finding: mute t: y"]);
    }
}
