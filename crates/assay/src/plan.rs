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
/// `unjudged` (`Bench::unjudged`): the run gave no verdict, whatever the fate read from its code: UNKNOWN, never RED
/// (2026-12-23: a cold copy still compiling at the step's limit was said « RED on the original code »).
pub fn baseline_refusal(file: &str, fate: Option<Fate>, reds: &str, unjudged: Option<&str>) -> Option<(i32, String)> {
    if let Some(how) = unjudged {
        return Some((UNKNOWN, format!("MUTATION UNKNOWN: no verdict on the original code of {file} (unmutated baseline): {how}. No mutant judged, no proof written; run again, what was built is kept. {reds}")));
    }
    let refused = match fate {
        Some(Fate::Killed) => Some(format!("MUTATION REFUSED: the tests that judge {file} are RED on the original code (unmutated baseline): a mutant they turn red proves nothing. Make them green, then run again. Red: {reds}")),
        Some(Fate::Unbuilt) => Some(format!("MUTATION REFUSED: {file} does not build unmutated (baseline): no mutant of it can be judged.")),
        _ => None,
    };
    refused.map(|r| (REFUSED, r))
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

/// A step's time against its budget (C13): held, over it beside foreign load (LOAD: not judged), over it (SLOW), or a
/// mutant's (never judged). 🛑 ONE verdict carries the mark and the words' label (19/12/2026: `LOAD:` said `SLOW` words).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Budget {
    Held,
    Load,
    Slow,
    Mutant,
}

impl Budget {
    pub fn held(self) -> bool {
        self == Budget::Held
    }

    /// The prefix every line about an overrun carries: `LOAD` (excused, not judged) or `SLOW` (the alarm); none held.
    pub fn label(self) -> Option<&'static str> {
        match self {
            Budget::Held | Budget::Mutant => None,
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

pub fn exit_of(r: &assay_os::Ran, unknown_code: Option<i32>) -> Exit {
    let code = r.code;
    if r.timed_out {
        // Cut while the door had granted fewer cores than asked (C13): the machine's load, its code was never judged.
        return if r.short_of_cores.is_some() { Exit::Unknown } else { Exit::Red };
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

/// C14 `--mutate <test>` judges a defect placed by hand: a folder equal to the commit (`head`, its tree) holds none, and
/// « BLIND » would accuse the test (paid 2026-12-24). No commit yet = nothing to compare with, played.
pub fn nothing_broken(head: Option<&str>, folder: &str) -> Option<String> {
    (head == Some(folder)).then(|| "REFUSED: nothing is broken in the folder (it equals the commit): place the defect first, then name the test that must see it".to_string())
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
pub fn each_unknown(name: &str, r: &assay_os::Ran) -> Option<String> {
    (exit_of(r, Some(UNKNOWN)) == Exit::Unknown).then(|| format!("assay: {name} unknown {}", r.millis))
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

/// C30 `assay result <step> <test> --tree <tree>`: the only accepted form; anything else is refused by name. The tree
/// is REQUIRED (a reader never gets « the last one »).
pub fn result_args(a: &[String]) -> Option<(&str, &str, &str)> {
    match a {
        [step, test, flag, tree] if flag == "--tree" => Some((step.as_str(), test.as_str(), tree.as_str())),
        _ => None,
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
mod tests;
