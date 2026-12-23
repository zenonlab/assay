//! Pure decisions of the bench, kept apart from the I/O so each one is tested alone.

use assay_state::{Outcome, Verdict};

/// The bench's exit codes (C1): one list, read by `main.rs` and by every decision below.
pub const GREEN: i32 = 0;
pub const RED: i32 = 1;
pub const REFUSED: i32 = 2;
pub const UNKNOWN: i32 = 3;
pub const QUOTA: i32 = 4;

/// What the steps made of ONE mutant (C14).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fate {
    /// A test saw it.
    Killed,
    /// Every step ran and none saw it: the hunk is not tested.
    Survived,
    /// The mutated code does not build: the hunk's next candidate line is tried.
    Unbuilt,
}

/// C14: the fate of a mutant from its queue step's code and outcomes. A red made only by the compiler is no test
/// seeing it (`unbuilt`); any other red is a kill; anything else, the mutant lived.
pub fn mutant_fate(code: i32, outcomes: &[Outcome]) -> Fate {
    match code == RED {
        true if unbuilt(outcomes) => Fate::Unbuilt,
        true => Fate::Killed,
        false => Fate::Survived,
    }
}

/// C14: the files whose judging tests play on the original code first, one per distinct file, in hunk order; a
/// hunk already seen red against this base is not replayed, so its file needs no baseline for it.
pub fn baseline_files(hunks: &[(String, bool)]) -> Vec<String> {
    let mut files: Vec<String> = Vec::new();
    for (file, already_red) in hunks {
        if !already_red && !files.contains(file) {
            files.push(file.clone());
        }
    }
    files
}

/// C14, the unmutated baseline of one file: the tests that judge its mutants, played on the ORIGINAL code. Red
/// there (or unbuilt) = no mutant of that file can be judged: refused, `reds` (`steps::reds_said`) named, no proof.
/// ⚠️ NEVER skip it: 2026-12-21, a test red on the original code « saw » every mutant of its file, proof written.
pub fn baseline_refusal(file: &str, fate: Option<Fate>, reds: &str) -> Option<String> {
    match fate {
        Some(Fate::Killed) => Some(format!("MUTATION REFUSED: the tests that judge {file} are RED on the original code (unmutated baseline): a mutant they turn red proves nothing. Make them green, then run again. Red: {reds}")),
        Some(Fate::Unbuilt) => Some(format!("MUTATION REFUSED: {file} does not build unmutated (baseline): no mutant of it can be judged.")),
        _ => None,
    }
}

/// C14, after one mutant: (record it in the killed ledger, stop trying this hunk's lines). Only an unbuilt
/// mutant moves on to the hunk's next line; only a killed one is never replayed.
pub fn after_mutant(fate: Fate) -> (bool, bool) {
    (fate == Fate::Killed, fate != Fate::Unbuilt)
}

/// After a step ends with code `c`: (recall the findings and give the order, say the hardware was unreachable).
/// A mutant's red is said once by the mutation run, never as a bench red; an unknown is always said.
pub fn step_end(c: i32, mutating: bool) -> (bool, bool) {
    ((c == RED || c == UNKNOWN) && !mutating || c == UNKNOWN, c == UNKNOWN)
}

/// Runner protocol: `assay: <test> green|red|unknown <millis>` per test played, and
/// `assay-red: <test> <message>` for the first red line of a test (C16).
/// The time of `test` when it ran GREEN in this output (pure): the contagion proof replays one test alone and reads
/// only its own green verdict, never another test's, never a red one.
pub fn green_millis(outs: &[Outcome], test: &str) -> Option<u64> {
    outs.iter().find(|o| o.test == test && o.verdict == Verdict::Green).map(|o| o.millis)
}

pub fn outcomes(output: &str) -> Vec<Outcome> {
    let mut out: Vec<Outcome> = Vec::new();
    for l in output.lines().map(|l| l.trim_end_matches('\r')) {
        if let Some(rest) = l.strip_prefix("assay: ") {
            let w: Vec<&str> = rest.split_whitespace().collect();
            let verdict = match w.get(1) {
                Some(&"green") => Verdict::Green,
                Some(&"red") => Verdict::Red,
                Some(&"unknown") => Verdict::Unknown,
                _ => continue,
            };
            let Some(millis) = w.get(2).and_then(|m| m.parse().ok()) else { continue };
            out.push(Outcome { test: w[0].to_string(), verdict, millis, setup: w.get(3).and_then(|m| m.parse().ok()).unwrap_or(0), message: String::new() });
        }
    }
    for l in output.lines().map(|l| l.trim_end_matches('\r')) {
        if let Some((test, message)) = l.strip_prefix("assay-red: ").and_then(|r| r.split_once(' ')) {
            if let Some(o) = out.iter_mut().find(|o| o.test == test && o.message.is_empty()) {
                o.message = message.trim().to_string();
            }
        }
    }
    out
}

/// C13: a requirement follows the program, never silently. `recorded` = state `budgets` (`<step> <ms> <proof>`).
/// A step's budget may go DOWN freely; it goes UP only with a NEW `budget-revised` proof (the Pareto proof:
/// cause measured, gain tried and its number), never the proof of the last raise. Returns the state to write.
/// WARNING: paid 2026-12-17: a 30 s budget written for routes on one VM judged routes on throwaway copies
/// (4 s fixed each): red at every bench, and the only way out was an unexplained raise.
pub fn budget_revision(recorded: &[String], step: &str, budget_ms: u64, revised: Option<&str>) -> Result<Vec<String>, String> {
    let mine = |l: &&String| l.split(' ').next() == Some(step);
    let last = recorded.iter().find(mine).map(|l| {
        let mut p = l.splitn(3, ' ').skip(1);
        (p.next().and_then(|m| m.parse::<u64>().ok()).unwrap_or(0), p.next().unwrap_or("-").to_string())
    });
    let proof = revised.unwrap_or("-");
    if let Some((was, old)) = &last {
        if budget_ms > *was {
            match revised {
                None => return Err(format!("REFUSED: step {step}: budget raised from {was} to {budget_ms} ms without its proof: split first (fewer tests in the foreground), and raise only with `budget-revised '<cause measured; gain tried and its number>'`")),
                Some(r) if r == old => return Err(format!("REFUSED: step {step}: budget raised from {was} to {budget_ms} ms with the proof of the last raise: a new raise needs its own proof")),
                Some(_) => {}
            }
        }
    }
    let mut out: Vec<String> = recorded.iter().filter(|l| !mine(l)).cloned().collect();
    out.push(format!("{step} {budget_ms} {proof}"));
    Ok(out)
}

/// Every step through `budget_revision`, in order: the state to write, or None when it is already that.
pub fn budgets_after(recorded: &[String], steps: &[(&str, u64, Option<&str>)]) -> Result<Option<Vec<String>>, String> {
    let mut out = recorded.to_vec();
    for (name, ms, revised) in steps {
        out = budget_revision(&out, name, *ms, *revised)?;
    }
    Ok((out != recorded).then_some(out))
}

/// What a step's regressed tests (`assay_queue::regressed`) make of the bench (C13): nothing when the run was not
/// green or none regressed; LOAD (not judged) beside foreign heavy work; else RED, with the line said and the slow note.
#[derive(Debug, PartialEq, Eq)]
pub enum Regression {
    None,
    Load(String),
    Red(String, String),
}

pub fn regression(code: i32, step: &str, percent: u64, regressed: &[String], foreign: &[String]) -> Regression {
    if code != GREEN || regressed.is_empty() {
        return Regression::None;
    }
    if !foreign.is_empty() {
        return Regression::Load(format!("LOAD: {step} over their baseline beside {}: not judged, measured again next time", foreign.join(", ")));
    }
    let r = regressed.join(", ");
    Regression::Red(format!("SLOW: {step} over their baseline by more than {percent} %: {r}: the bench ends RED, it goes on"), format!("{step} regressed: {r}"))
}

/// The budget a run elected among the step's typed exceptions (`assay-budget <name>`), or the plain
/// budget. An undeclared name is a REFUSAL: an exception is a closed list, never free text.
pub fn budget(output: &str, plain: u64, exceptions: &[(String, u64)]) -> Result<(String, u64), String> {
    match output.lines().rev().find_map(|l| l.trim_end_matches('\r').strip_prefix("assay-budget ")) {
        None => Ok(("budget".into(), plain)),
        Some(n) => exceptions
            .iter()
            .find(|(e, _)| e == n.trim())
            .map(|(e, ms)| (e.clone(), *ms))
            .ok_or_else(|| format!("REFUSED: the run elected budget \"{}\", which assay.conf does not declare", n.trim())),
    }
}

/// Steps whose marks a run asked to reset (`assay-reset <step>`): their state is no longer what they set.
pub fn resets(output: &str) -> Vec<String> {
    output.lines().filter_map(|l| l.trim_end_matches('\r').strip_prefix("assay-reset ")).map(|s| s.trim().to_string()).collect()
}

/// Lines a GREEN prepare step reports to the bench log (`assay-note <text>`), the rest of its output dropped: a
/// step that splits its own time (a VM start: door, boot) is read in the verdict, never lost.
pub fn notes(output: &str) -> Vec<String> {
    output.lines().filter_map(|l| l.trim_end_matches('\r').strip_prefix("assay-note ")).map(|s| s.trim().to_string()).collect()
}

/// C13: the foreign load beside an overrun: every name `load-check` printed at the step's start or at its end, each
/// once, in the order seen. Empty = no load seen: the slowness is the step's own (SLOW). 🛑 Never a guess: a step is
/// excused only by work the project's own check NAMED (paid 2026-12-17: a pass beside a package build and an OS
/// install said SLOW four times, RED, and every number was meaningless).
pub fn load_beside(start: &str, end: &str) -> Vec<String> {
    let mut seen = std::collections::BTreeSet::new();
    start.lines().chain(end.lines()).map(str::trim).filter(|l| !l.is_empty() && seen.insert(*l)).map(str::to_string).collect()
}

/// A step's time against its budget (C13): held, over it beside foreign load (LOAD: not judged), or over it (SLOW).
/// 🛑 ONE verdict carries both the mark and the words' label (19/12/2026: `hold` said `LOAD:` but its words were
/// printed `SLOW <step> said:`, and a project reading `^SLOW` called an excused overrun red).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Budget {
    Held,
    Load,
    Slow,
}

impl Budget {
    pub fn held(self) -> bool {
        self == Budget::Held
    }

    /// The prefix every line about an overrun carries: `LOAD` (excused, not judged) or `SLOW` (the alarm); none held.
    pub fn label(self) -> Option<&'static str> {
        match self {
            Budget::Held => None,
            Budget::Load => Some("LOAD"),
            Budget::Slow => Some("SLOW"),
        }
    }
}

/// What a step over its budget said, its directives left out (last 5 lines), each line prefixed `<SLOW|LOAD> <step>
/// said: `, the label of the step's verdict: the step names its own parts (`copy 1.2 s, install 5.5 s`), so the
/// overrun is read, never guessed. The prefix makes them bench lines like the verdict line itself (18/12/2026:
/// unprefixed, a project's summary that relays bench lines by prefix dropped them, and a profile step 0.9 s over
/// showed no part).
pub fn slow_words(label: &str, step: &str, output: &str) -> String {
    let lines: Vec<&str> = output
        .lines()
        .map(|l| l.trim_end_matches('\r'))
        .filter(|l| !l.trim().is_empty() && !l.starts_with("assay-"))
        .collect();
    lines[lines.len().saturating_sub(5)..].iter().map(|l| format!("{label} {step} said: {l}")).collect::<Vec<_>>().join("\n")
}

/// What a step that did NOT hold its budget says (its words, `slow_words`, labelled by its verdict); a step that held
/// says nothing. One decision for every kind of step (18/12/2026: the batch path never said them).
pub fn slow_said(verdict: Budget, step: &str, output: &str) -> Option<String> {
    verdict.label().map(|l| slow_words(l, step, output))
}

/// Sum of the numbers right before `word` (`3 passed;` ⇒ 3): how many tests a batch really ran.
pub fn counted(output: &str, word: &str) -> u64 {
    output
        .lines()
        .flat_map(|l| {
            let w: Vec<&str> = l.split_whitespace().collect();
            (1..w.len()).filter(|&i| w[i] == word).filter_map(|i| w[i - 1].parse::<u64>().ok()).collect::<Vec<_>>()
        })
        .sum()
}

/// First work item (`<item> text`) whose text starts with none of `skips` (C8).
pub fn next_task(list: &str, item: &str, skips: &[String]) -> Option<String> {
    let prefix = format!("{item} ");
    list.lines()
        .filter_map(|l| l.trim_end_matches('\r').strip_prefix(&prefix))
        .find(|t| !skips.iter().any(|s| t.starts_with(s.as_str())))
        .map(str::to_string)
}

/// FULL SUITE (C12): due when none is running, this commit has not had one, and `ratio` times the last
/// suite's duration has passed since it ended. `last` = `commit end duration`.
pub fn full_suite_due(running: bool, last: Option<(&str, u64, u64)>, commit: &str, now: u64, ratio: u64) -> bool {
    if running {
        return false;
    }
    match last {
        None => true,
        Some((c, end, dur)) => c != commit && now >= end + ratio * dur,
    }
}

/// Name of a full suite that saw more than one tree: it certifies none (never equal to a tree id).
pub const MIXED: &str = "mixed";

/// C11: what the background queue makes of the `front` marker. The marker alone proves nothing: a foreground run
/// killed before its end leaves it, and the queue then yielded forever in silence (2026-12-15: 92 tests left, the
/// queue unit inactive, no reason anywhere). Only the kernel lock the foreground holds while the marker exists says
/// it is alive: `holder` = Some(true) held, Some(false) free, None unreadable.
#[derive(Debug, PartialEq, Eq)]
pub enum FrontMarker {
    /// No foreground bench: the queue plays.
    Absent,
    /// A live foreground bench: the queue yields (and says so).
    Yield,
    /// A dead bench's leftover: removed, said, the queue plays.
    Stale,
    /// The lock cannot be read: the queue yields, never guesses the hardware is free (said).
    Unknown,
}

/// What a step's exit says. ONE decision for every kind of step (prepare, batch, queue, background): the
/// batch kind once read `unknown-code` nowhere, and a profile that could not reach its virtual PC (code 3, declared
/// unknown) ended the bench RED (2026-12-15).
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Exit {
    Green,
    /// The step declared this code « target unreachable » (`unknown-code`): unknown, never green, never red.
    Unknown,
    Red,
}

pub fn exit_of(code: Option<i32>, timed_out: bool, unknown_code: Option<i32>) -> Exit {
    if timed_out {
        return Exit::Red;
    }
    if code == Some(0) {
        return Exit::Green;
    }
    // `is_some`: no code (killed by a signal) never equals an undeclared unknown code.
    if code.is_some() && code == unknown_code {
        return Exit::Unknown;
    }
    Exit::Red
}

/// C11: the background queue stops (tests kept, said) when its runner reached no target for this test: no verdict
/// printed AND the declared unknown code. A runner that printed verdicts is judged by them, whatever its code.
pub fn queue_stops(verdicts: usize, exit: Exit) -> bool {
    verdicts == 0 && exit == Exit::Unknown
}

/// C11/C12: a background run reaches its end (the running full suite ends, the idle wait may start) only
/// when no bench took over and no test still waits. WARNING: never « queue empty » while tests wait: the
/// full suite would be declared finished and the hardware switched off with tests left (52 waiting, 30/11/2026).
/// A tree that moved keeps its tests queued for the next bench, yet ends the suite (mixed, C12).
pub fn queue_done(front: bool, moved: bool, waiting: usize) -> bool {
    !front && (moved || waiting == 0)
}

pub fn front_marker(marker: bool, holder: Option<bool>) -> FrontMarker {
    if !marker {
        return FrontMarker::Absent;
    }
    // Written with `==` so that every mutant of it builds and is judged (literal patterns made it unbuildable).
    match holder {
        None => FrontMarker::Unknown,
        Some(held) if held == true => FrontMarker::Yield,
        Some(_) => FrontMarker::Stale,
    }
}

/// The tree a run OWNS is no longer the folder's: a full suite owns the tree it was queued for (C12,
/// moved = mixed), a background run the tree it started on (C11, moved = it stops). Any other tree
/// seen, unreadable included (empty), has moved.
pub fn tree_moved(owned: &str, seen: &str) -> bool {
    seen.is_empty() || seen != owned
}

/// Formats `{tests}` of a command line: each name through `arg` (`{}` = the name), or `all` when the
/// selection is everything.
pub fn command_line(run: &str, names: Option<&[String]>, arg: &str, all: &str) -> String {
    let tests = match names {
        None => all.to_string(),
        Some(n) => n.iter().map(|t| arg.replace("{}", t)).collect::<Vec<_>>().join(" "),
    };
    run.replace("{tests}", &tests)
}

/// The word of `remote` that receives a step's command line.
pub const REMOTE_RUN: &str = "{run}";

/// C36: WHERE a step's command runs. `remote <template>` (absent = here) replaces `{run}` by the command line
/// as ONE shell word (single quotes, a quote inside written `'\''`): `ssh host cd /dir '&&' {run}` hands the remote
/// shell the exact line, so its output (`assay: <test> green ...`) comes back on stdout and the verdicts are written
/// HERE by the same code as a local run. WARNING: the line is quoted for the LOCAL shell only, never twice: ssh joins
/// its words and the remote shell reads them once. Sending the tree is the step's `before` (it runs here).
pub fn remote_line(remote: Option<&str>, line: &str) -> String {
    match remote {
        None => line.to_string(),
        Some(t) => t.replace(REMOTE_RUN, &format!("'{}'", line.replace('\'', r"'\''"))),
    }
}

/// C36: no `{run}` would run something else than the step; quotes around it all, ONE unknown program: refused by name.
pub fn remote_refusal(step: &str, template: &str) -> Option<String> {
    (!template.contains(REMOTE_RUN) || template.starts_with(['\'', '"']))
        .then(|| format!("REFUSED: step {step}: `remote` must hold {REMOTE_RUN} (the step's line) and never start with a quote (read as it is)"))
}

/// C36: WHICH runs of a step go through `remote`. `All` (default): every run. `Background`: the detached queue only,
/// so a remote machine that needs minutes to get ready never holds the foreground (it stays here, in its budget).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RemoteFor {
    All,
    Background,
}

/// C36: the step's two templates, decided ONCE when `assay.conf` is read: (foreground runs, detached queue).
/// WARNING: the split lives here, never as a flag at each call site: five `true`/`false` written in main.rs were
/// blind to the mutation (2026-12-21); the foreground reads `remote`, the queue `remote_background`, nothing else.
pub fn remote_split(remote: Option<String>, remote_for: RemoteFor) -> (Option<String>, Option<String>) {
    match remote_for {
        RemoteFor::All => (remote.clone(), remote),
        RemoteFor::Background => (None, remote),
    }
}

/// C36: `remote-for all|background` read. Refused by name: another value, `remote-for` without `remote` (it would
/// say where nothing goes), `background` on a step that has no queue (it would never go anywhere).
pub fn remote_for_of(step: &str, value: Option<&str>, has_remote: bool, queue: bool) -> Result<RemoteFor, String> {
    let r = match value {
        None | Some("all") => RemoteFor::All,
        Some("background") => RemoteFor::Background,
        Some(o) => return Err(format!("REFUSED: step {step}: `remote-for {o}`: the values are `all` (default) or `background`")),
    };
    if value.is_some() && !has_remote {
        return Err(format!("REFUSED: step {step}: `remote-for` without `remote` (there is nowhere to send the runs)"));
    }
    if r == RemoteFor::Background && !queue {
        return Err(format!("REFUSED: step {step}: `remote-for background` is for a queue step (only it has a background)"));
    }
    Ok(r)
}

/// C36: `remote-limit N` (milliseconds of ONE remote call) read. A remote call prepares a whole machine, plays,
/// answers (tens of minutes on GitHub): the step's `limit`, sized for a local run, would cut it every time. So it is
/// REQUIRED with `remote`, refused without it, never 0.
pub fn remote_limit_of(step: &str, has_remote: bool, value: Option<&str>) -> Result<Option<u64>, String> {
    match (has_remote, value) {
        (false, None) => Ok(None),
        (false, Some(_)) => Err(format!("REFUSED: step {step}: `remote-limit` without `remote` (nothing is sent anywhere)")),
        (true, None) => Err(format!("REFUSED: step {step}: `remote` without `remote-limit` (milliseconds of one remote call: the step's `limit` would cut it)")),
        (true, Some(v)) => match v.parse::<u64>() {
            Ok(n) if n > 0 => Ok(Some(n)),
            _ => Err(format!("REFUSED: step {step}: `remote-limit {v}` is not a whole number of milliseconds above 0")),
        },
    }
}

/// C36: the limit of ONE call: `remote-limit` when the call leaves (its template is set), the step's `limit` here.
pub fn call_limit(remote: Option<&str>, limit_ms: u64, remote_limit_ms: Option<u64>) -> u64 {
    match (remote, remote_limit_ms) {
        (Some(_), Some(r)) => r,
        _ => limit_ms,
    }
}

/// C36: what ONE queue call plays. Here: the first queued test (a red names its test, a bench takes the machine back
/// between two tests). Remote: EVERY queued test in one call, since each call prepares a whole machine (GitHub: ~20 min
/// before the first test, 2026-12-21): one call per test paid that preparation per test.
pub fn queue_call(queued: &[String], remote: bool) -> Vec<String> {
    let n = if remote { queued.len() } else { 1 };
    queued.iter().take(n).cloned().collect()
}

/// C36: how the journal names one queue call: the test itself, or how many tests from which first one.
pub fn queue_label(call: &[String]) -> String {
    match call {
        [one] => one.clone(),
        [first, ..] => format!("{} tests from {first}", call.len()),
        [] => String::new(),
    }
}

/// Lines kept to SAY why a step went red: the red word, panics, errors. None of them (a runner killed
/// by its own budget, a crash without a word) ⇒ the last 5 lines: a red is never shown empty.
/// The verdict line of a mutation the step could not build. WARNING: it MUST carry the mutation and the
/// first red line ON ITSELF: a reader of the verdict lines alone (arch-config `detacher.sh etat`) saw
/// only "did not build the mutation", with no cause (2026-12-07).
pub fn mutation_unbuilt(step: &str, mutation: &str, output: &str) -> String {
    let first = red_lines(output, None);
    let first = first.lines().next().unwrap_or("no output").trim();
    format!("BENCH RED: step {step} did not build the mutation ({mutation}): {first}")
}

/// C14: what a selector is told about the mutant being judged: `ASSAY_MUTATED_FILE` = the broken file (the part of the
/// mutant's name before its `:line`). The selector then answers « who can SEE this line » (the tests of the code that
/// owns the file, like cargo-mutants testing the mutated file's package), never « what can this change break »: a
/// change to shared code reaches everything, a broken line is seen by its owner's tests (2026-12-18: every line of a
/// shared crate was refused « selects all », unprovable). Outside a mutation: nothing, the selection is unchanged.
pub fn mutation_env(mutation: Option<&str>) -> Option<(String, String)> {
    let file = mutation?.split(':').next()?.trim();
    (!file.is_empty()).then(|| ("ASSAY_MUTATED_FILE".to_string(), file.to_string()))
}

/// The refusal of a mutation whose step would select every test. WARNING: it MUST name the mutant (file, line,
/// swap) like the blind verdict: unnamed, the hunk to cover was unknown and the pass was lost (2026-12-13).
pub fn selects_all_refusal(mutation: Option<&str>) -> String {
    let m = mutation.filter(|m| !m.is_empty()).unwrap_or("no mutant named");
    format!("REFUSED: the mutation ({m}) selects all: cover that line with a test the step selects, or name one (--mutate <test>)")
}

/// C14: a queue run red ONLY because the mutated code did not build: every red test's first red line
/// (`assay-red:`) is a compiler `error`. Such a red is no test seeing the mutant (counted seen, a swap that breaks
/// the build would prove any hunk tested); the hunk's next line is tried. A red without a message is a test's.
pub fn unbuilt(outcomes: &[Outcome]) -> bool {
    let reds: Vec<&Outcome> = outcomes.iter().filter(|o| o.verdict == Verdict::Red).collect();
    !reds.is_empty() && reds.iter().all(|o| o.message.starts_with("error"))
}

/// What `assay each` says for ONE part it played: the runner protocol's verdict line, and for a red its first red
/// line (`FAILED`, a panic, an `error`…: `red_lines`), so the bench shows why without the whole output.
pub fn each_report(name: &str, green: bool, ms: u64, output: &str) -> Vec<String> {
    if green {
        return vec![format!("assay: {name} green {ms}")];
    }
    let first = red_lines(output, Some("FAILED"));
    let first = first.lines().next().map(str::trim).filter(|l| !l.is_empty()).unwrap_or("no output");
    vec![format!("assay: {name} red {ms}"), format!("assay-red: {name} {first}")]
}

/// A part that ended with the bench's unknown code (3: it could not measure, `assay model` without TLC) is UNKNOWN,
/// never red: its protocol line, and `assay each` goes on with the next part. Stopped at a limit is not unknown.
pub fn each_unknown(name: &str, code: Option<i32>, timed_out: bool, ms: u64) -> Option<String> {
    (code == Some(UNKNOWN) && !timed_out).then(|| format!("assay: {name} unknown {ms}"))
}

/// The exit of `assay each` once every part played without a red: unknown when one part was unknown, else green.
pub fn each_exit(unknowns: usize) -> i32 {
    if unknowns > 0 { UNKNOWN } else { GREEN }
}

/// C28: the last non-empty line a repair that worked printed, at most 400 characters; `None` when it said nothing.
/// It is shown with the finding: the repair is the last one to see the state before putting it back.
pub fn repair_said(output: &str) -> Option<String> {
    output.lines().map(str::trim).filter(|l| !l.is_empty()).last().map(|l| l.chars().take(400).collect())
}

pub fn red_lines(output: &str, word: Option<&str>) -> String {
    let marked: Vec<&str> = output
        .lines()
        .filter(|l| word.is_some_and(|w| l.contains(w)) || l.contains("panicked") || l.starts_with("error") || l.starts_with("RED") || l.contains("REFUSED"))
        .take(20)
        .collect();
    if !marked.is_empty() {
        return marked.join("\n");
    }
    let lines: Vec<&str> = output.lines().filter(|l| !l.trim().is_empty()).collect();
    lines[lines.len().saturating_sub(5)..].join("\n")
}

/// Arguments of EVERY detached run (`body`, `background`): the verb, then the repository root, then the
/// rest. WARNING: the root is PASSED, never taken from the working directory: a detach prefix
/// (`systemd-run`) starts the process in `/` (seen 2026-12-04: the bench ended `not a git repository`, and
/// the background queue never ran). A new detached verb goes through here, never its own vector.
/// C11: the folder a `background-copy` command printed (its last non-empty line), or why there is none.
/// C14: the folder of the bench's own mutation copy: `mutate-copy` when set, else `beside_state` (the `mutants`
/// folder of the project's bench state). 🛑 NEVER the system's temporary folder: under WSL it is Linux's `/tmp`,
/// which the project's Windows tools cannot run from (17/12/2026: arch-config's build goes through PowerShell, which
/// refused `\\wsl.localhost\...\compiler.ps1` as an unsigned network script: no mutant built). Beside the state
/// = on the project's own disk, seen by every tool that sees the project, on every system, one per project, kept
/// between runs so its build stays warm. A RELATIVE setting is read from the project root, never from the working
/// directory (a detached run starts elsewhere): `../<name>-mutants` keeps a project's `../sibling` path dependencies
/// valid (17/12/2026: safe-growth's copy inside `.git/assay` read `../ctxroute-rs` as `.git/assay/ctxroute-rs`, no
/// mutant built).
pub fn mutants_copy(setting: Option<&str>, root: &std::path::Path, beside_state: &std::path::Path) -> std::path::PathBuf {
    match setting {
        Some(s) => root.join(s),
        None => beside_state.to_path_buf(),
    }
}

pub fn copy_root(code: Option<i32>, output: &str) -> Result<String, String> {
    if code != Some(0) {
        return Err(format!("background-copy failed (code {code:?}): {}", output.trim()));
    }
    match output.lines().map(str::trim).filter(|l| !l.is_empty()).last() {
        Some(l) if l.starts_with('/') || l.chars().nth(1) == Some(':') => Ok(l.to_string()),
        _ => Err(format!("background-copy printed no absolute folder: {}", output.trim())),
    }
}

/// Longest cause carried by a `BENCH RED` line, in characters (the whole output stays in the journal).
pub const RED_CAUSE_CHARS: usize = 300;

/// The `BENCH RED` line of a red step: its name, how it ended, AND its last non-empty output line (C16). Pure.
/// WARNING: paid 2026-12-17: « BENCH RED: bureau (exit code 1) » while the step had printed its refusal; a reader
/// relaying the BENCH RED line alone (a status filter, a notification) lost the cause. The cause rides ON the line.
pub fn bench_red(step: &str, ended: &str, output: &str) -> String {
    // ⚠️ The LAST line is not always the cause: a test runner prints its failing test, then goes on with other
    // targets (arch-config 2026-12-18: « test result: ok. 4 passed » named as the cause of a failed `cargo test`).
    // A panic line names the test and its place; else a `... FAILED` line; only then the last line.
    let lines = || output.lines().rev().map(str::trim);
    let cause = lines()
        .find(|l| l.contains("panicked at"))
        .or_else(|| lines().find(|l| l.ends_with("FAILED")))
        .or_else(|| lines().find(|l| !l.is_empty()));
    match cause {
        Some(last) => format!("BENCH RED: {step} ({ended}): {}", last.chars().take(RED_CAUSE_CHARS).collect::<String>()),
        None => format!("BENCH RED: {step} ({ended}): no output"),
    }
}

/// C1 `--again <step>:<test>[,<step>:<test>…]` (2026-12-19): the tests to replay on unchanged code, read ONCE before
/// any test. A name without its step, an empty one, or a step this bench does not run is a NAMED refusal: a typo
/// never makes a pass that forced nothing. A test the step does not have is refused by the step itself.
pub fn again_of(arg: &str, steps: &[String]) -> Result<Vec<(String, String)>, String> {
    let mut out = Vec::new();
    for item in arg.split(',') {
        let Some((step, test)) = item.split_once(':').filter(|(s, t)| !s.is_empty() && !t.is_empty()) else {
            return Err(format!("REFUSED: --again « {item} »: write <step>:<test>"));
        };
        if !steps.iter().any(|s| s == step) {
            return Err(format!("REFUSED: --again {item}: step {step} is not played by this bench"));
        }
        out.push((step.to_string(), test.to_string()));
    }
    Ok(out)
}

/// C1 `--again`: the tests named for ONE step, in the order given (a name for another step never reaches it).
pub fn again_for(step: &str, again: &[(String, String)]) -> Vec<String> {
    again.iter().filter(|(s, _)| s == step).map(|(_, t)| t.clone()).collect()
}

/// C1 `--again`: a test named on the command line plays in THIS pass's FOREGROUND, at rank 0 like a changed test, never
/// left to the background queue. 🛑 Paid 2026-12-20: a test forced beside a load probe was queued behind four rank-0
/// tests, played after the pass, and the project reading its verdict in the pass read nothing.
pub fn priority_with_again(mut priority: Vec<String>, again: &[String]) -> Vec<String> {
    for t in again {
        if !priority.contains(t) {
            priority.push(t.clone());
        }
    }
    priority
}

/// C1 `--again` with `--mutate` = two passes asked as one: a mutant is judged by what reaches it, never forced tests.
pub fn again_with_mutation(again: bool, mutate: bool) -> Option<&'static str> {
    (again && mutate).then_some("REFUSED: --again and --mutate are two passes: a mutant is judged by what reaches it, never forced tests")
}

#[cfg(test)]
mod again_tests {
    use super::{again_for, again_of, again_with_mutation, priority_with_again};

    /// Sabotages: the forced test left out of rank 0 (queued behind the changed tests), a test named twice.
    #[test]
    fn a_test_forced_again_is_ranked_first_never_queued() {
        let v = |s: &[&str]| s.iter().map(|x| x.to_string()).collect::<Vec<String>>();
        assert_eq!(priority_with_again(v(&["85", "15"]), &v(&["09-volume"])), v(&["85", "15", "09-volume"]));
        assert_eq!(priority_with_again(v(&["09-volume"]), &v(&["09-volume"])), v(&["09-volume"]));
        assert_eq!(priority_with_again(vec![], &[]), Vec::<String>::new());
        let r = assay_queue::Request {
            budget_ms: 20_000,
            first_rank_budgets: 4,
            priority: &priority_with_again(v(&["a", "b"]), &v(&["forced"])),
            selection: &v(&["a", "b", "forced"]),
            queued: &[],
            queued_red: &[],
            exists: &|_| true,
            measured: &|_| vec![10_000],
            ceiling_ms: &|_| 60_000,
            lanes: 1,
            all: false,
        };
        assert!(assay_queue::choose(&r).0.contains(&"forced".to_string()), "a forced test plays in the foreground");
    }

    /// Sabotages seen red by the mutation (19/12/2026: both decisions were in main.rs, blind): a step's filter that
    /// lets another step's names through, the refusal on --again or --mutate alone.
    #[test]
    fn again_reaches_its_own_step_only_and_never_rides_a_mutation() {
        let pair = |s: &str, t: &str| (s.to_string(), t.to_string());
        let again = vec![pair("vm", "09-volume"), pair("statique", "12"), pair("vm", "42")];
        assert_eq!(again_for("vm", &again), vec!["09-volume", "42"]);
        assert_eq!(again_for("statique", &again), vec!["12"]);
        assert!(again_for("rust", &again).is_empty());
        assert!(again_with_mutation(true, true).is_some_and(|r| r.starts_with("REFUSED: --again and --mutate")));
        assert_eq!(again_with_mutation(true, false), None);
        assert_eq!(again_with_mutation(false, true), None);
        assert_eq!(again_with_mutation(false, false), None);
    }

    /// Sabotages seen red: a bare name accepted, an empty step or test accepted, a step outside the bench accepted,
    /// the second name dropped.
    #[test]
    fn again_names_a_step_and_a_test_or_is_refused_by_name() {
        let steps = vec!["statique".to_string(), "vm".to_string()];
        let pair = |s: &str, t: &str| (s.to_string(), t.to_string());
        assert_eq!(again_of("vm:09-volume,statique:12", &steps), Ok(vec![pair("vm", "09-volume"), pair("statique", "12")]));
        for bad in ["09-volume", "vm:", ":09-volume", "vm:a,,", "rust:x"] {
            let e = again_of(bad, &steps).expect_err(bad);
            assert!(e.starts_with("REFUSED: --again"), "{bad}: {e}");
        }
    }
}

#[cfg(test)]
mod red_cause_tests {
    use super::{RED_CAUSE_CHARS, bench_red};
    #[test]
    fn a_red_step_names_its_cause_on_the_bench_red_line() {
        assert_eq!(bench_red("bureau", "exit code 1", "copying\nREFUSED: package older than its code\n\n"),
            "BENCH RED: bureau (exit code 1): REFUSED: package older than its code");
        assert_eq!(bench_red("x", "exit code 2", "  \n"), "BENCH RED: x (exit code 2): no output", "silence is said");
        let long = "y".repeat(RED_CAUSE_CHARS + 50);
        assert_eq!(bench_red("x", "e", &long).len(), "BENCH RED: x (e): ".len() + RED_CAUSE_CHARS, "bounded");
    }

    /// A runner goes on past its failing test (arch-config 18/12: « 4 passed » of another target named the cause).
    #[test]
    fn a_failed_test_is_named_never_the_last_target() {
        let cargo = "test a ... ok\ntest b ... FAILED\nthread 'b' panicked at src/x.rs:3:5:\nfailures:\ntest result: FAILED\ntest result: ok. 4 passed";
        assert_eq!(bench_red("rust", "exit code 101", cargo), "BENCH RED: rust (exit code 101): thread 'b' panicked at src/x.rs:3:5:", "the panic, not the last target");
        assert_eq!(bench_red("rust", "e", "test b ... FAILED\ntest result: ok. 4 passed"), "BENCH RED: rust (e): test b ... FAILED", "a failed test without its panic line");
    }
}

#[cfg(test)]
mod copy_tests {
    use super::copy_root;
    #[test]
    fn the_background_plays_the_folder_the_copy_printed_never_the_live_one() {
        assert_eq!(copy_root(Some(0), "copied 3 files\n/dev/shm/copy\n\n"), Ok("/dev/shm/copy".into()));
        assert!(copy_root(Some(1), "/dev/shm/copy").is_err(), "a failed copy is never used");
        assert!(copy_root(None, "/dev/shm/copy").is_err(), "a copy cut by its delay is never used");
        assert!(copy_root(Some(0), "copied").is_err(), "no folder printed: refused, never the live folder");
        let drive = format!("{}:/copy", 'C');
        assert_eq!(copy_root(Some(0), &drive), Ok(drive.clone()));
    }

    #[test]
    fn mutants_play_beside_the_bench_state_never_the_system_temp_folder() {
        let state = std::env::current_dir().unwrap().join(".git/assay/mutants");
        let copy = super::mutants_copy(None, std::path::Path::new("proj"), &state);
        assert!(!copy.starts_with(std::env::temp_dir()), "under WSL the temp folder is Linux's: Windows tools cannot run there");
        assert!(copy.ends_with(".git/assay/mutants"));
    }

    #[test]
    fn mutants_copy_setting_wins_over_the_default() {
        use super::mutants_copy;
        use std::path::Path;
        let state = Path::new("proj/.git/assay/mutants");
        let root = Path::new("proj");
        assert_eq!(mutants_copy(None, root, state), state, "beside the project's bench state, on its own disk");
        assert_eq!(mutants_copy(Some("/r/m"), root, state), Path::new("/r/m"), "the setting wins");
    }

    /// 17/12/2026: a copy inside `.git/assay` read safe-growth's `../ctxroute-rs` inside `.git`, no mutant built.
    #[test]
    fn a_relative_mutants_copy_is_read_from_the_project_root() {
        use std::path::Path;
        let got = super::mutants_copy(Some("../proj-mutants"), Path::new("proj"), Path::new("proj/.git/assay/mutants"));
        assert_eq!(got, Path::new("proj/../proj-mutants"), "relative = from the root, never the working directory");
    }
}

pub fn detached_args(verb: &str, root: &str, rest: &[String]) -> Vec<String> {
    let mut a = vec![verb.to_string(), root.to_string()];
    a.extend(rest.iter().cloned());
    a
}

/// Input of a selector command: one changed path per line, EVERY line ended by `\n`. WARNING: never
/// `join("\n")`: a shell `while read` drops a last line without its newline, so ONE changed file selected
/// nothing (seen 2026-12-04: a static check edited, "nothing to replay", the bench GREEN on code never run).
pub fn selector_input(paths: &[String]) -> String {
    paths.iter().map(|p| format!("{p}\n")).collect()
}

/// The command line a detach prefix runs: every word quoted (a root may hold a space).
pub fn detached_line(prefix: &[String], me: &str, args: &[String]) -> String {
    format!("{} \"{me}\" {}", prefix.join(" "), args.iter().map(|x| format!("\"{x}\"")).collect::<Vec<_>>().join(" "))
}

/// C11: the step at which a bench TAKES OVER the hardware, so the background yields before it: the first
/// preparation that runs ahead of the queue step (it deploys to the hardware the background is using),
/// otherwise the queue step itself; none without a queue step. Paid 2026-12-05: taken over at the queue
/// step only, a deployment waited behind background tests (22 s for a 15 s budget).
pub fn takeover_at(kinds: &[&crate::settings::Kind], idle: bool) -> Option<usize> {
    use crate::settings::Kind;
    let q = queue_at(kinds)?;
    Some(if idle { q } else { kinds[..q].iter().position(|k| **k == Kind::Prepare).unwrap_or(q) })
}

/// Where the queue step stands among the chosen steps, if one was chosen.
pub fn queue_at(kinds: &[&crate::settings::Kind]) -> Option<usize> {
    kinds.iter().position(|k| **k == crate::settings::Kind::Queue)
}

/// C14: the tree an automatic mutation diffs against = the tree of the last mutation SEEN RED (`mutation-proof`,
/// verdict `red …`); `None` = no such proof yet, the caller then diffs from the EMPTY tree (every line is added).
/// WARNING: NEVER the last green, NEVER a `none` proof. A bench run without `--mutate` records the tree as green, so a
/// base taken from it hid every line written since: the next automatic mutation said « nothing to break » and its
/// proof let a commit gate pass code no mutation ever touched (2026-12-08, four crates moved into a project). A
/// `none` proof written by that hole would hide the same lines again, so only a RED proof moves the base.
/// A PARTIAL proof (a `blind`/`unbuilt` hunk) NEVER moves it: its `base` line is the base its run started from, so
/// the next run replays the unproven hunks (the red ones stay in the ledger of that base, never replayed).
pub fn mutation_base(proof: Option<&str>) -> Option<String> {
    let text = proof?;
    if !assay_mutate::proof_unproven(text).is_empty() {
        return assay_mutate::proof_base(text).map(str::to_string);
    }
    let mut l = text.lines();
    let (tree, verdict) = (l.next()?.trim(), l.next()?.trim());
    (!tree.is_empty() && verdict.starts_with("red ")).then(|| tree.to_string())
}

/// C1 `marks test`: the marks a queue run writes, `(now green, now red)`, or `None` when its verdict is UNKNOWN (a
/// run that proved nothing moves no mark). Green = played green + left out by the selection and waiting in no queue;
/// red = played red + every test waiting in the red queue (a red keeps no mark until it is green).
pub fn marks_to_write(code: i32, outcomes: &[Outcome], untouched: &[String], queued: &[String], queued_red: &[String]) -> Option<(Vec<String>, Vec<String>)> {
    if code == UNKNOWN {
        return None;
    }
    let waiting = |t: &String| queued.contains(t) || queued_red.contains(t);
    let of = |v: Verdict| outcomes.iter().filter(move |o| o.verdict == v).map(|o| o.test.clone());
    let green = of(Verdict::Green).chain(untouched.iter().filter(|t| !waiting(t)).cloned()).collect();
    let red = of(Verdict::Red).chain(queued_red.iter().cloned()).collect();
    Some((green, red))
}

#[cfg(test)]
mod tests {

    #[test]
    fn a_mutant_is_judged_only_by_tests_green_without_it() {
        assert!(baseline_refusal("a.rs", Some(Fate::Killed), "t (why)").is_some_and(|r| r.contains("a.rs") && r.contains("RED on the original") && r.ends_with("Red: t (why)")));
        assert!(baseline_refusal("a.rs", Some(Fate::Unbuilt), "").is_some_and(|r| r.contains("does not build")));
        assert_eq!(baseline_refusal("a.rs", Some(Fate::Survived), ""), None, "green on the original: its mutants are judged");
        assert_eq!(baseline_refusal("a.rs", None, ""), None);
        let h = |f: &str, red: bool| (f.to_string(), red);
        assert_eq!(baseline_files(&[h("a.rs", false), h("a.rs", false), h("b.rs", true), h("c.rs", false), h("b.rs", false)]), vec!["a.rs", "c.rs", "b.rs"], "one per file, a hunk already red needs none");
        assert!(baseline_files(&[h("a.rs", true)]).is_empty());
    }

    /// C14: a selector judging a mutant is told the broken FILE, and only then. Sabotages: the line kept in the
    /// path, the variable set outside a mutation, an empty name passed.
    #[test]
    fn a_selector_is_told_the_mutated_file_only_during_a_mutation() {
        use super::mutation_env;
        assert_eq!(mutation_env(Some("coquille/src/preview_memory.rs:282 && => ||")), Some(("ASSAY_MUTATED_FILE".to_string(), "coquille/src/preview_memory.rs".to_string())));
        assert_eq!(mutation_env(None), None, "a plain selection is told nothing");
        assert_eq!(mutation_env(Some("")), None, "an empty mutant names no file");
        assert_eq!(mutation_env(Some(":3 == => !=")), None, "a mutant without a file names no file");
    }

    /// C13: the load beside an overrun is what the check named at the start OR the end, each name once, blanks
    /// ignored; nothing named = no load (the step is SLOW). Sabotages: the end ignored, duplicates kept, blanks kept.
    #[test]
    fn the_load_beside_an_overrun_is_every_name_seen_once_and_none_without_a_name() {
        assert_eq!(super::load_beside("", ""), Vec::<String>::new(), "no name, no load");
        assert_eq!(super::load_beside("  \n\n", " \n"), Vec::<String>::new(), "blank lines are no load");
        assert_eq!(super::load_beside("", "os install\n"), vec!["os install".to_string()], "a load born during the step counts");
        assert_eq!(super::load_beside("package build\nos install\n", " os install \nvm\n"), vec!["package build".to_string(), "os install".to_string(), "vm".to_string()]);
    }

    /// Sabotages: `==` of the UNKNOWN test flipped, the queue filter dropped, the red queue left out of `red`.
    #[test]
    fn a_run_writes_the_marks_of_what_it_proved_and_nothing_when_unknown() {
        let o = |t: &str, v: Verdict| Outcome { test: t.into(), verdict: v, millis: 1, setup: 0, message: String::new() };
        let s = |t: &[&str]| t.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let outs = [o("a", Verdict::Green), o("b", Verdict::Red), o("c", Verdict::Unknown)];
        let (g, r) = super::marks_to_write(super::RED, &outs, &s(&["d", "e", "f"]), &s(&["e"]), &s(&["f"])).unwrap();
        assert_eq!(g, s(&["a", "d"]), "played green + untouched not waiting in a queue");
        assert_eq!(r, s(&["b", "f"]), "played red + the red queue");
        assert_eq!(super::marks_to_write(super::UNKNOWN, &outs, &[], &[], &[]), None, "an unknown run moves no mark");
        assert!(super::marks_to_write(super::GREEN, &[], &[], &[], &[]).is_some());
    }

    #[test]
    fn a_repair_that_worked_shows_its_last_line_and_says_nothing_when_silent() {
        assert_eq!(repair_said("first\n  cause: wpctl failed  \n\n"), Some("cause: wpctl failed".to_string()));
        assert_eq!(repair_said("\n  \n"), None);
        assert_eq!(repair_said(&"x".repeat(500)).map(|t| t.len()), Some(400));
    }
    #[test]
    fn the_proof_reads_only_its_own_green_time() {
        let o = |t: &str, v: Verdict, ms: u64| Outcome { test: t.into(), verdict: v, millis: ms, setup: 0, message: String::new() };
        let outs = [o("other", Verdict::Green, 1), o("t", Verdict::Red, 2), o("t", Verdict::Green, 3)];
        assert_eq!(super::green_millis(&outs, "t"), Some(3));
        assert_eq!(super::green_millis(&outs[..2], "t"), None, "a red alone proves nothing");
        assert_eq!(super::green_millis(&outs[..1], "t"), None, "another test's time is never taken");
    }

    use super::*;

    /// Sabotage (2026-12-15): the batch kind ignored `unknown-code`, a declared « unreachable » ended the bench red.
    #[test]
    fn a_declared_unknown_code_is_unknown_for_every_step_never_red_never_green() {
        assert_eq!(exit_of(Some(0), false, Some(3)), Exit::Green);
        assert_eq!(exit_of(Some(0), true, Some(3)), Exit::Red, "cut by its limit is never green");
        assert_eq!(exit_of(Some(3), false, Some(3)), Exit::Unknown);
        assert_eq!(exit_of(Some(3), true, Some(3)), Exit::Red, "cut by its limit is red even on the unknown code");
        assert_eq!(exit_of(Some(3), false, None), Exit::Red, "an undeclared code is red");
        assert_eq!(exit_of(Some(1), false, Some(3)), Exit::Red);
        assert_eq!(exit_of(None, false, None), Exit::Red, "killed by a signal is never an undeclared unknown");
        assert!(queue_stops(0, Exit::Unknown), "no verdict and unreachable: the queue stops, tests kept");
        assert!(!queue_stops(1, Exit::Unknown), "verdicts printed are judged");
        assert!(!queue_stops(0, Exit::Red), "a red runner is a red test, never a silent stop");
    }

    #[test]
    fn the_queue_is_never_done_while_tests_wait_or_a_bench_took_over() {
        assert!(queue_done(false, false, 0), "nothing waits: the queue is done");
        assert!(!queue_done(false, false, 3), "tests wait: never « queue empty », the full suite goes on");
        assert!(!queue_done(true, false, 0), "a bench took over: it resumes the queue, nothing ends here");
        assert!(!queue_done(true, true, 3), "a bench took over even on a moved tree");
        assert!(queue_done(false, true, 3), "a moved tree keeps its tests queued and ends the suite, mixed");
    }

    #[test]
    fn a_front_marker_whose_lock_is_free_is_a_dead_benchs_leftover_never_a_reason_to_yield() {
        assert_eq!(front_marker(false, Some(true)), FrontMarker::Absent);
        assert_eq!(front_marker(false, None), FrontMarker::Absent);
        assert_eq!(front_marker(true, Some(true)), FrontMarker::Yield);
        assert_eq!(front_marker(true, Some(false)), FrontMarker::Stale);
        assert_eq!(front_marker(true, None), FrontMarker::Unknown);
    }

    /// Sabotage (seen red 2026-12-08): taking the tree of a `none` proof, or no proof meaning « no base », hides
    /// the lines a commit adds.
    /// Sabotage: a red part without its `assay-red` line shows no cause; a green one with it is a lie.
    #[test]
    fn each_part_reports_its_verdict_and_its_first_red_line() {
        assert_eq!(each_report("core", true, 12, "test a ... FAILED"), ["assay: core green 12"]);
        assert_eq!(each_report("core", false, 7, "running 2 tests\ntest a ... ok\ntest b ... FAILED\nmore"), ["assay: core red 7", "assay-red: core test b ... FAILED"]);
        assert_eq!(each_report("core", false, 7, "error[E0425]: x\n"), ["assay: core red 7", "assay-red: core error[E0425]: x"]);
        let r = outcomes(&each_report("core", false, 7, "error: y").join("\n"));
        assert!(unbuilt(&r), "the protocol `assay each` writes is the one the bench reads");
    }

    /// Sabotage: an unknown read as red makes a machine without the tool fail every bench; a limit read as unknown
    /// hides a model too big to check.
    #[test]
    fn an_unknown_part_is_said_unknown_never_red_and_the_rest_still_plays() {
        let l = each_unknown("Front", Some(UNKNOWN), false, 9).unwrap();
        assert_eq!(l, "assay: Front unknown 9");
        assert_eq!(outcomes(&l)[0].verdict, Verdict::Unknown, "the protocol the bench reads");
        assert_eq!(each_unknown("Front", Some(UNKNOWN), true, 9), None);
        assert_eq!(each_unknown("Front", Some(RED), false, 9), None);
        assert_eq!(each_unknown("Front", None, false, 9), None);
        assert_eq!(each_exit(0), GREEN);
        assert_eq!(each_exit(2), UNKNOWN);
    }

    /// Sabotage (seen blind by assay, 2026-12-11): each `==` of these decisions swapped while they lived in main.rs.
    #[test]
    fn a_mutant_is_killed_lived_or_unbuilt_and_the_run_acts_on_it() {
        use crate::settings::Kind::{Batch, Prepare, Queue};
        let o = |out: &str| outcomes(out);
        assert_eq!(mutant_fate(RED, &o("assay: a red 9\nassay-red: a error[E0308]: x\n")), Fate::Unbuilt);
        assert_eq!(mutant_fate(RED, &o("assay: a red 9\nassay-red: a thread panicked\n")), Fate::Killed);
        assert_eq!(mutant_fate(GREEN, &o("assay: a green 9\n")), Fate::Survived);
        assert_eq!(after_mutant(Fate::Killed), (true, true));
        assert_eq!(after_mutant(Fate::Survived), (false, true));
        assert_eq!(after_mutant(Fate::Unbuilt), (false, false));
        assert_eq!(step_end(RED, false), (true, false));
        assert_eq!(step_end(RED, true), (false, false), "a mutant's red is said by the mutation run");
        assert_eq!(step_end(UNKNOWN, true), (true, true));
        assert_eq!(step_end(GREEN, false), (false, false));
        assert_eq!(queue_at(&[&Batch, &Prepare, &Queue]), Some(2));
        assert_eq!(queue_at(&[&Batch, &Prepare]), None);
    }

    /// Sabotage: a mutant that breaks the build counted as seen red proves a hunk no test reads.
    #[test]
    fn a_red_made_by_the_compiler_is_no_test_seeing_the_mutant() {
        let o = |out: &str| outcomes(out);
        assert!(unbuilt(&o("assay: a red 9\nassay-red: a error[E0308]: mismatched types\n")));
        assert!(!unbuilt(&o("assay: a red 9\nassay-red: a test t ... FAILED\n")), "a test's red is a kill");
        assert!(!unbuilt(&o("assay: a red 9\n")), "a red without a message is a test's");
        assert!(!unbuilt(&o("assay: a green 9\n")), "nothing red: nothing unbuilt");
        assert!(!unbuilt(&o("assay: a red 9\nassay-red: a error: x\nassay: b red 3\nassay-red: b thread panicked\n")), "one test saw it");
    }

    #[test]
    fn only_a_mutation_seen_red_moves_the_mutation_base() {
        assert_eq!(mutation_base(Some("abc\nred src/a.rs:3 == => !=\n")).as_deref(), Some("abc"));
        assert_eq!(mutation_base(Some("abc\nnone\n")), None, "a « nothing to break » proof never hides later lines");
        assert_eq!(mutation_base(None), None, "no proof yet: the whole code is added");
        assert_eq!(mutation_base(Some("abc\n")), None);
        assert_eq!(mutation_base(Some("\nred x\n")), None);
    }

    /// Sabotage (2026-12-11): a partial proof moving the base past its blind hunk (never replayed, never proven).
    #[test]
    fn a_partial_proof_never_moves_the_mutation_base() {
        assert_eq!(mutation_base(Some("abc\nblind src/a.rs:9 == => !=\nred src/b.rs:3 && => ||\nbase old\n")).as_deref(), Some("old"));
        assert_eq!(mutation_base(Some("abc\nred src/b.rs:3 && => ||\nunbuilt src/a.rs:9 < => <=\nbase old\n")).as_deref(), Some("old"), "wherever the unproven line sits");
        assert_eq!(mutation_base(Some("abc\nblind src/a.rs:9 == => !=\n")), None, "partial without its base: from the empty tree, never from its own");
    }

    #[test]
    fn an_unbuilt_mutation_names_itself_and_its_first_error_on_the_verdict_line() {
        let v = mutation_unbuilt("rust", "src/a.rs:3 == => !=", "Compiling x\nerror[E0308]: mismatched types\n --> src/a.rs:3\nerror: aborting");
        assert_eq!(v, "BENCH RED: step rust did not build the mutation (src/a.rs:3 == => !=): error[E0308]: mismatched types");
        assert!(mutation_unbuilt("rust", "m", "").ends_with(": no output"), "silent step: said, never blank");
        // 2026-12-07: the memory door refused the test run; the verdict named the build line instead.
        let r = mutation_unbuilt("rust", "m", "rust: build 11.00s\nforge: REFUSED by the memory door: memory left 9880 MB\ncode=0");
        assert!(r.ends_with(": forge: REFUSED by the memory door: memory left 9880 MB"), "{r}");
    }

    /// Sabotage seen red 13/12/2026: the mutant left out of the text.
    #[test]
    fn a_selects_all_refusal_names_its_mutant() {
        let r = selects_all_refusal(Some("src/core.rs:12 == => !="));
        assert!(r.contains("(src/core.rs:12 == => !=) selects all") && r.starts_with("REFUSED"), "{r}");
        assert!(selects_all_refusal(None).contains("no mutant named"), "never blank");
        assert!(selects_all_refusal(Some("")).contains("no mutant named"), "never blank");
    }

    #[test]
    fn the_bench_takes_over_before_deploying() {
        use crate::settings::Kind::{Batch, Prepare, Queue};
        assert_eq!(takeover_at(&[&Batch, &Prepare, &Prepare, &Queue], false), Some(1), "a deployment ahead of the queue");
        assert_eq!(takeover_at(&[&Batch, &Prepare, &Queue], true), Some(2), "nothing to play: preparations skipped");
        assert_eq!(takeover_at(&[&Batch, &Queue, &Prepare], false), Some(1), "no deployment ahead: at the queue");
        assert_eq!(takeover_at(&[&Batch, &Prepare], false), None, "no queue: the background is never asked to yield");
    }

    #[test]
    fn a_detached_run_carries_its_root() {
        let a = detached_args("body", "/my repo", &["/my repo/.git/assay/bench.log".into(), "--steps".into(), "x".into()]);
        assert_eq!(a, ["body", "/my repo", "/my repo/.git/assay/bench.log", "--steps", "x"]);
        let l = detached_line(&["systemd-run".into(), "--quiet".into()], "/bin/assay", &detached_args("background", "/my repo", &["vm".into()]));
        assert_eq!(l, "systemd-run --quiet \"/bin/assay\" \"background\" \"/my repo\" \"vm\"");
    }

    #[test]
    fn every_changed_path_reaches_a_line_reader() {
        assert_eq!(selector_input(&["tests/a.sh".into()]), "tests/a.sh\n", "one path: its line is ended");
        assert_eq!(selector_input(&["a".into(), "b".into()]), "a\nb\n");
        assert_eq!(selector_input(&[]), "");
    }

    #[test]
    fn a_red_is_never_shown_empty() {
        assert_eq!(red_lines("ok\ntest x ... FAILED\nmore", Some("FAILED")), "test x ... FAILED");
        // Seen 2026-12-04: the runner stopped by its own budget printed no red word, the bench said nothing.
        let killed = "a\nb\nc\nd\ne\nOVER BUDGET: cargo test ran past 40 s\n\n";
        assert_eq!(red_lines(killed, Some("FAILED")), "b\nc\nd\ne\nOVER BUDGET: cargo test ran past 40 s");
    }

    #[test]
    fn the_runner_protocol_is_read() {
        let o = outcomes("noise\nassay: 17-a green 8200 1100\nassay: 18-b red 900\nRED stuff\nassay-red: 18-b window missing\nassay: 19-c unknown 0\nassay: bad\n");
        assert_eq!(o.len(), 3);
        assert_eq!((o[0].test.as_str(), o[0].verdict, o[0].millis, o[0].setup, o[1].setup), ("17-a", Verdict::Green, 8200, 1100, 0));
        assert_eq!((o[1].verdict, o[1].message.as_str()), (Verdict::Red, "window missing"));
        assert_eq!(o[2].verdict, Verdict::Unknown);
    }

    #[test]
    fn a_typed_exception_is_elected_or_refused() {
        let e = vec![("deps".to_string(), 30_000)];
        assert_eq!(budget("x\n", 20_000, &e), Ok(("budget".into(), 20_000)));
        assert_eq!(budget("assay-budget deps\n", 20_000, &e), Ok(("deps".into(), 30_000)));
        assert!(budget("assay-budget free\n", 20_000, &e).unwrap_err().contains("does not declare"));
        assert_eq!(resets("assay-reset program\nassay-reset package\n"), vec!["program", "package"]);
        assert_eq!(notes("noise\nassay-note VM start: door 2 s\r\nassay-reset x\n"), vec!["VM start: door 2 s"]);
        assert!(notes("VM start: door 2 s\n").is_empty());
    }

    #[test]
    fn a_budget_goes_up_only_with_a_new_pareto_proof() {
        let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(budget_revision(&[], "vm", 30_000, None), Ok(v(&["vm 30000 -"])), "first seen: recorded");
        let was = v(&["rust 20000 -", "vm 30000 -"]);
        assert!(budget_revision(&was, "vm", 30_001, None).unwrap_err().contains("without its proof"));
        assert_eq!(budget_revision(&was, "vm", 30_000, None), Ok(v(&["rust 20000 -", "vm 30000 -"])), "same: kept");
        assert_eq!(budget_revision(&was, "vm", 25_000, None), Ok(v(&["rust 20000 -", "vm 25000 -"])), "down: free");
        let raised = budget_revision(&was, "vm", 40_000, Some("copies 18 s; clone cut tried")).unwrap();
        assert_eq!(raised, v(&["rust 20000 -", "vm 40000 copies 18 s; clone cut tried"]));
        assert!(budget_revision(&raised, "vm", 50_000, Some("copies 18 s; clone cut tried")).unwrap_err().contains("last raise"));
        assert!(budget_revision(&raised, "vm", 50_000, Some("lanes 4 measured")).is_ok());
        assert!(budget_revision(&v(&["vmx 1 -"]), "vm", 9, None).is_ok(), "another step's line never counts");
        let steps = [("rust", 20_000, None), ("vm", 30_000, None)];
        assert_eq!(budgets_after(&was, &steps), Ok(None), "unchanged: nothing written");
        assert_eq!(budgets_after(&[], &steps), Ok(Some(v(&["rust 20000 -", "vm 30000 -"]))));
        assert!(budgets_after(&was, &[("vm", 31_000, None)]).unwrap_err().contains("without its proof"));
    }

    #[test]
    fn a_regressed_test_turns_a_green_bench_red_unless_foreign_load_is_beside() {
        let r = vec!["54 7448 ms for 3237".to_string()];
        assert_eq!(regression(RED, "vm", 50, &r, &[]), Regression::None, "a red run is judged by its verdict");
        assert_eq!(regression(GREEN, "vm", 50, &[], &[]), Regression::None);
        match regression(GREEN, "vm", 50, &r, &[]) {
            Regression::Red(said, slow) => assert!(said.contains("more than 50 %: 54 7448 ms for 3237") && slow == "vm regressed: 54 7448 ms for 3237"),
            o => panic!("{o:?}"),
        }
        assert!(matches!(regression(GREEN, "vm", 50, &r, &["build".into()]), Regression::Load(l) if l.contains("beside build")));
    }

    #[test]
    fn the_words_of_a_slow_step_skip_the_bench_lines() {
        assert_eq!(
            slow_words("SLOW", "vm", "a\r\n\nassay-budget x\nb\nc\nd\ne\nf\r\nassay-reset y\n"),
            "SLOW vm said: b\nSLOW vm said: c\nSLOW vm said: d\nSLOW vm said: e\nSLOW vm said: f"
        );
    }

    #[test]
    fn a_slow_steps_words_are_bench_lines_named_by_their_step() {
        assert_eq!(slow_words("SLOW", "profil", "parts 1 2\n"), "SLOW profil said: parts 1 2");
        assert_eq!(slow_words("SLOW", "vm", ""), "");
    }

    #[test]
    fn only_a_step_over_its_budget_says_its_words() {
        assert_eq!(slow_said(Budget::Slow, "profil", "parts 1\n"), Some("SLOW profil said: parts 1".into()));
        // 19/12/2026: an overrun beside foreign load says its words as LOAD, never SLOW (a project reading `^SLOW`
        // called it red). Sabotage: both arms labelled SLOW.
        assert_eq!(slow_said(Budget::Load, "profil", "parts 1\n"), Some("LOAD profil said: parts 1".into()));
        assert_eq!(slow_said(Budget::Held, "profil", "parts 1\n"), None);
        // Only a held step holds (seen blind by assay's own mutation, 19/12/2026: `==` swapped to `!=`).
        assert!(Budget::Held.held());
        assert!(!Budget::Load.held() && !Budget::Slow.held());
        assert_eq!((Budget::Held.label(), Budget::Load.label(), Budget::Slow.label()), (None, Some("LOAD"), Some("SLOW")));
    }

    #[test]
    fn tests_run_are_counted() {
        let o = "test result: ok. 3 passed; 0 failed\ntest result: ok. 4 passed; 1 failed\n";
        assert_eq!(counted(o, "passed;"), 7);
        assert_eq!(counted("nothing", "passed;"), 0);
    }

    #[test]
    fn the_next_task_skips_the_declared_kinds() {
        let l = "# header\n- (bench) needs the VM\n- (owner) waits\n- write the doc\n";
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(next_task(l, "-", &s(&["(bench)", "(owner)"])), Some("write the doc".into()));
        assert_eq!(next_task(l, "-", &s(&["(owner)"])), Some("(bench) needs the VM".into()));
        assert_eq!(next_task("", "-", &[]), None);
    }

    #[test]
    fn the_full_suite_waits_ratio_times_its_duration() {
        assert!(full_suite_due(false, None, "c1", 0, 30));
        assert!(!full_suite_due(true, None, "c1", 0, 30));
        assert!(!full_suite_due(false, Some(("c1", 100, 60)), "c1", 99_999, 30), "one per commit");
        assert!(!full_suite_due(false, Some(("c0", 100, 60)), "c1", 100 + 30 * 60 - 1, 30));
        assert!(full_suite_due(false, Some(("c0", 100, 60)), "c1", 100 + 30 * 60, 30));
    }

    #[test]
    fn a_run_owns_only_the_tree_it_saw() {
        assert!(!tree_moved("t1", "t1"), "same tree: the background goes on, the suite certifies");
        assert!(tree_moved("t1", "t2"), "a file edited during the run: the background stops, the suite is mixed");
        assert!(tree_moved("t1", ""), "an unreadable tree is never the owned one");
        assert!(full_suite_due(false, Some((MIXED, 100, 60)), "t1", 100 + 30 * 60, 30), "a mixed suite is redone after the pause");
    }

    #[test]
    fn command_lines_are_built() {
        let n = vec!["a".to_string(), "b".to_string()];
        assert_eq!(command_line("cargo test {tests}", Some(&n), "-p {}", ""), "cargo test -p a -p b");
        assert_eq!(command_line("cargo test {tests}", None, "-p {}", "--workspace"), "cargo test --workspace");
    }
}

/// C30 `assay result <step> <test> --tree <tree>`: the only accepted form; anything else is refused by name. The tree
/// is REQUIRED (a reader never gets « the last one »).
pub fn result_args(a: &[String]) -> Option<(&str, &str, &str)> {
    match a {
        [step, test, flag, tree] if flag == "--tree" => Some((step.as_str(), test.as_str(), tree.as_str())),
        _ => None,
    }
}

#[cfg(test)]
mod result_args_tests {
    use super::result_args;

    /// Sabotage seen red: the flag test inverted, the tree made optional.
    #[test]
    fn a_result_is_asked_with_its_tree_or_refused() {
        let v = |x: &[&str]| x.iter().map(|s| s.to_string()).collect::<Vec<String>>();
        assert_eq!(result_args(&v(&["vm", "09", "--tree", "T"])), Some(("vm", "09", "T")));
        assert_eq!(result_args(&v(&["vm", "09", "--free", "T"])), None, "only --tree names the tree");
        assert_eq!(result_args(&v(&["vm", "09"])), None, "no tree: refused, never the last result");
    }
}

/// C3 `assay select <step> [--tree <tree>]`: the step, and the tree whose headers and manifests to read (absent: the
/// folder's tree, measured); the changed paths come on stdin, never as arguments (a path list on a command line has
/// no end a shell keeps). `--each`: every input line is its own case, its paths separated by tabs, one answer line
/// per input line (C34: a project proves its rules on thousands of cases with ONE read of the tree). `--mutated
/// <file>`: the selection a mutant of that file gets (C14). Each flag at most once, any order; anything else refused.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct SelectArgs<'a> {
    pub step: &'a str,
    pub tree: Option<&'a str>,
    pub mutated: Option<&'a str>,
    pub each: bool,
}

pub fn select_args(a: &[String]) -> Option<SelectArgs<'_>> {
    let (step, mut rest) = a.split_first()?;
    if step.starts_with("--") {
        return None;
    }
    let mut s = SelectArgs { step, ..Default::default() };
    while let Some((flag, more)) = rest.split_first() {
        rest = match (flag.as_str(), more) {
            ("--each", m) if !s.each => {
                s.each = true;
                m
            }
            ("--tree", [v, m @ ..]) if s.tree.is_none() => {
                s.tree = Some(v);
                m
            }
            ("--mutated", [v, m @ ..]) if s.mutated.is_none() => {
                s.mutated = Some(v);
                m
            }
            _ => return None,
        };
    }
    Some(s)
}

/// `--each`: one case per input line (blank = a case with no path), paths split by tabs.
pub fn cases_of(input: &str) -> Vec<Vec<String>> {
    input.lines().map(|l| l.split('\t').map(str::trim).filter(|p| !p.is_empty()).map(str::to_string).collect()).collect()
}

#[cfg(test)]
mod select_args_tests {
    use super::select_args;

    /// Sabotage: any count of words accepted, or the step taken from the wrong place.
    #[test]
    fn a_selection_names_one_step_or_is_refused() {
        let v = |x: &[&str]| x.iter().map(|s| s.to_string()).collect::<Vec<String>>();
        let s = |step, tree, mutated, each| Some(super::SelectArgs { step, tree, mutated, each });
        assert_eq!(select_args(&v(&["statique"])), s("statique", None, None, false));
        assert_eq!(select_args(&v(&["statique", "--tree", "HEAD"])), s("statique", Some("HEAD"), None, false));
        assert_eq!(select_args(&v(&["vm", "--each"])), s("vm", None, None, true));
        assert_eq!(select_args(&v(&["vm", "--each", "--tree", "t", "--mutated", "a.rs"])), s("vm", Some("t"), Some("a.rs"), true));
        assert_eq!(select_args(&v(&["vm", "--tree", "t", "--tree", "u"])), None, "a flag twice");
        assert_eq!(select_args(&v(&["vm", "--each", "--each"])), None, "a flag twice");
        assert_eq!(select_args(&v(&["vm", "--mutated"])), None, "a flag without its value");
        assert_eq!(select_args(&v(&["--each"])), None, "a flag is no step");
        assert_eq!(super::cases_of("a\tb\n\nc \n"), vec![vec!["a".to_string(), "b".to_string()], vec![], vec!["c".to_string()]]);
        assert_eq!(select_args(&v(&["statique", "--free", "HEAD"])), None, "only --tree names the tree");
        assert_eq!(select_args(&v(&[])), None, "no step: refused");
        assert_eq!(select_args(&v(&["statique", "a.sh"])), None, "paths come on stdin, never as arguments");
    }
}

/// C31: which detached bench `assay stop` ends. `held`: the body's kernel lock (Some(true) held, Some(false) free,
/// None unreadable); `pid`: the run it wrote UNDER that lock. Ok(None) = nothing running; a pid is trusted only while
/// the lock is held (a free lock means its writer is dead and the number may be anyone's now).
pub fn stop_target(held: Option<bool>, pid: Option<&str>) -> Result<Option<u32>, String> {
    match held {
        Some(false) => Ok(None),
        None => Err("REFUSED: the detached bench lock is unreadable: nothing ended".into()),
        Some(true) => match pid.and_then(|p| p.trim().parse::<u32>().ok()) {
            Some(p) => Ok(Some(p)),
            None => Err("REFUSED: the detached bench has not written its run yet (it is starting): ask again".into()),
        },
    }
}

#[cfg(test)]
mod stop_tests {
    use super::*;

    #[test]
    fn stop_ends_only_a_run_written_under_a_held_lock() {
        assert_eq!(stop_target(Some(false), Some("42")), Ok(None), "free lock: its writer is dead, never kill the number");
        assert_eq!(stop_target(Some(true), Some(" 42\n")), Ok(Some(42)));
        assert!(stop_target(Some(true), None).unwrap_err().contains("starting"));
        assert!(stop_target(Some(true), Some("x")).unwrap_err().contains("starting"));
        assert!(stop_target(None, Some("42")).unwrap_err().contains("unreadable"));
    }
}

/// C31: did `assay stop` end the bench? The body's end (`ended`: its lock released) is the proof; the kill's own
/// result is only the cause told when the body is still alive (a kill that reports an error after ending the run, a
/// child that had already exited, is a success).
pub fn stop_outcome(killed: Result<(), String>, ended: bool) -> Result<(), String> {
    match (ended, killed) {
        (true, _) => Ok(()),
        (false, Err(e)) => Err(format!("REFUSED: the detached bench is still running ({e})")),
        (false, Ok(())) => Err("REFUSED: the detached bench is still running after its run was ended".into()),
    }
}

#[cfg(test)]
mod stop_outcome_tests {
    use super::*;

    #[test]
    fn a_stop_is_proven_by_the_bodys_end_never_by_the_kills_code() {
        assert_eq!(stop_outcome(Err("code 255".into()), true), Ok(()), "a child already gone: the run is dead all the same");
        assert_eq!(stop_outcome(Ok(()), true), Ok(()));
        assert!(stop_outcome(Err("code 255".into()), false).unwrap_err().contains("code 255"));
        assert!(stop_outcome(Ok(()), false).unwrap_err().contains("still running"));
    }
}

#[cfg(test)]
mod remote_tests {
    use super::*;

    /// Reads ONE shell word as a POSIX shell does: '...' literal, a backslash outside quotes takes the next character.
    fn one_word(s: &str) -> String {
        let (mut out, mut quoted, mut chars) = (String::new(), false, s.chars());
        while let Some(c) = chars.next() {
            match (c, quoted) {
                ('\'', _) => quoted = !quoted,
                ('\\', false) => out.extend(chars.next()),
                (c, _) => out.push(c),
            }
        }
        out
    }

    #[test]
    fn a_remote_step_hands_its_exact_line_as_one_word_and_a_template_without_run_is_refused() {
        let line = r#"sh run.sh 'a b' "c" it's $HOME; echo \done"#;
        assert_eq!(remote_line(None, line), line, "no `remote`: the line runs here, untouched");
        let sent = remote_line(Some("ssh host cd /x '&&' {run}"), line);
        let word = sent.strip_prefix("ssh host cd /x '&&' ").expect("the template is kept around the line");
        assert_eq!(one_word(word), line, "the remote shell receives the exact line, quotes and $ included");
        assert!(remote_refusal("vm", "ssh host cd /x").unwrap().contains("{run}"));
        assert_eq!((remote_refusal("vm", "ssh host {run}"), remote_refusal("vm", "'sh x.sh {run}'").is_some()), (None, true));
    }

    #[test]
    fn a_remote_queue_plays_every_queued_test_in_one_call_bounded_by_its_own_limit() {
        let q: Vec<String> = ["03-a", "01-b", "07-c"].iter().map(|s| s.to_string()).collect();
        assert_eq!(queue_call(&q, false), vec!["03-a".to_string()], "here: one test per call, the first queued");
        assert_eq!(queue_call(&q, true), q, "remote: the whole queue in one call, in its order");
        assert!(queue_call(&[], true).is_empty() && queue_call(&[], false).is_empty());
        assert_eq!(queue_label(&q[..1]), "03-a", "one test: its own name");
        assert_eq!(queue_label(&q), "3 tests from 03-a", "a group: how many, from which");
        assert_eq!(call_limit(Some("sh d.sh {run}"), 60_000, Some(7_200_000)), 7_200_000, "a call that leaves has its own bound");
        assert_eq!(call_limit(None, 60_000, Some(7_200_000)), 60_000, "a call made here keeps the step's limit");
        assert_eq!(remote_limit_of("vm", true, Some("7200000")), Ok(Some(7_200_000)));
        assert_eq!(remote_limit_of("vm", false, None), Ok(None));
        assert!(remote_limit_of("vm", true, None).unwrap_err().contains("without `remote-limit`"));
        assert!(remote_limit_of("vm", false, Some("5")).unwrap_err().contains("without `remote`"));
        assert!(remote_limit_of("vm", true, Some("0")).unwrap_err().contains("above 0"));
    }

    #[test]
    fn a_background_only_remote_never_takes_a_foreground_run_and_is_refused_where_it_means_nothing() {
        let t = Some("sh far.sh {run}".to_string());
        assert_eq!(remote_split(t.clone(), RemoteFor::All), (t.clone(), t.clone()), "all: every run leaves");
        assert_eq!(remote_split(t.clone(), RemoteFor::Background), (None, t), "the foreground stays, the queue leaves");
        assert_eq!(remote_split(None, RemoteFor::All), (None, None), "no template: nothing leaves");
        assert_eq!(remote_for_of("vm", None, false, true), Ok(RemoteFor::All));
        assert_eq!(remote_for_of("vm", Some("all"), true, false), Ok(RemoteFor::All));
        assert_eq!(remote_for_of("vm", Some("background"), true, true), Ok(RemoteFor::Background));
        assert!(remote_for_of("vm", Some("front"), true, true).unwrap_err().contains("`remote-for front`"));
        assert!(remote_for_of("vm", Some("all"), false, true).unwrap_err().contains("without `remote`"));
        assert!(remote_for_of("rust", Some("background"), true, false).unwrap_err().contains("queue step"));
    }

    /// The real shell, not a model of it: the line run through `sh -c {run}` says what it says run directly.
    #[cfg(unix)]
    #[test]
    fn a_line_sent_through_a_shell_template_prints_what_it_prints_here() {
        let line = r#"printf '%s|' 'a b' "it's" '$x'"#;
        let run = |l: &str| std::process::Command::new("sh").arg("-c").arg(l).output().unwrap().stdout;
        assert_eq!(run(&remote_line(Some("sh -c {run}"), line)), run(line));
        assert_eq!(run(line), b"a b|it's|$x|");
    }
}
