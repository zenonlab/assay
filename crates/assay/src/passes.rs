//! One pass: its detached start, `run`, the bench of steps, `play`, the judge of a run.

use super::*;

pub(crate) fn exe() -> Result<PathBuf, String> {
    assay_os::own_exe()
}

const HANDED_OVER: &str = "background queue: an earlier tree's queue still runs; this tree's follows it by itself";

pub(crate) fn background_start(b: &Bench, step: &str) -> Result<(), String> {
    let me = exe()?;
    // C11: with `background-copy`, the queue plays a FROZEN copy of this bench's tree (the way CI tests a commit,
    // never the working folder): editing the folder no longer stops it (2026-12-17: while code was written the
    // queue never drained). No copy = refused by name, never the live folder in its place.
    let root = match &b.s.background_copy {
        None => b.root.display().to_string(),
        Some(c) => {
            let r = shell(b, c, 120_000)?;
            match plan::copy_root(r.code, &r.output) {
                Ok(p) => p,
                Err(e) => return Err(format!("BACKGROUND NOT STARTED: {e}; {} tests wait in the queue until the next bench", b.state.lines(assay_state::name::QUEUED).len())),
            }
        }
    };
    // C11 hand-over (spec/Handover.tla): the wish is written BEFORE the lock is asked; a queue that still runs (it may
    // wait minutes for a remote machine) reads it once it has released that lock, and goes on with THIS tree.
    b.state.write(assay_state::name::BACKGROUND_NEXT, &format!("{step}\n{root}")).map_err(|e| e.to_string())?;
    let running = || assay_os::held(&b.state.path(assay_state::name::BACKGROUND_LOCK)) == Some(true);
    if running() {
        say(HANDED_OVER);
        return Ok(());
    }
    let args = plan::detached_args("background", &root, &[step.to_string()]);
    if detach_is_native(&b.s.detach) {
        assay_os::detach(&me, &args, &b.root, &b.state.path(assay_state::name::BACKGROUND_LOG))?;
    } else {
        let r = shell(b, &plan::detached_line(&b.s.detach, &me.display().to_string(), &args), 60_000)?;
        if let Some(e) = detach_refusal(r.code, b.state.lines(assay_state::name::QUEUED).len(), &r.output) {
            // Refused because the ending queue took the wish meanwhile: it plays, nothing waits.
            if running() {
                say(HANDED_OVER);
                return Ok(());
            }
            return Err(e);
        }
    }
    Ok(())
}

/// The `detach` command said whether it started the background: anything but 0 (killed = no code) is a named
/// refusal that says how many tests stay queued, never a silent start.
pub(crate) fn detach_refusal(code: Option<i32>, queued: usize, output: &str) -> Option<String> {
    (code != Some(0)).then(|| format!("BACKGROUND NOT STARTED (code {code:?}): {queued} tests wait in the queue until the next bench. {}", output.trim()))
}

/// C11: a background run that only WAITS to switch the hardware off keeps the detached slot (one unit
/// name), so the new queue could not start (paid 2026-12-05: 71 tests stalled 10 min, start refused in
/// silence). Ended here ONLY on proof: its kernel lock is held, and the PID was written under it.
pub(crate) fn end_idle(state: &assay_state::State) {
    let p = state.path(assay_state::name::IDLE_LOCK);
    if !matches!(assay_os::try_lock(&p), Ok(None)) {
        return;
    }
    let Some(pid) = state.read(assay_state::name::IDLE).and_then(|t| t.trim().parse::<u32>().ok()) else { return };
    match assay_os::terminate(pid) {
        // Waits for its death: the kernel releases the lock then.
        Ok(()) => drop(assay_os::lock(&p)),
        Err(e) => say(&format!("idle background run not ended: {e}")),
    }
}

/// C11 (spec/Front.tla): a stale `front` is removed only while THIS process holds `front.lock` (non-blocking): a bench
/// writes its marker only under that lock, so the marker removed is never a live bench's. Lock busy = a bench took
/// the front since it was read: false, the queue yields. NEVER remove the marker without this lock (FrontOldRemove.cfg).
pub(crate) fn remove_stale_front(state: &assay_state::State) -> bool {
    match assay_os::try_lock(&state.path(assay_state::name::FRONT_LOCK)) {
        Ok(Some(_held)) => {
            let _ = state.remove(assay_state::name::FRONT);
            true
        }
        _ => false,
    }
}

/// C11: is a live foreground bench holding the front? Some(true) its kernel lock is held, Some(false) free (the
/// holder is dead or gone), None unreadable. Asked of the kernel, never inferred from the `front` file.
pub(crate) fn front_holder(state: &assay_state::State) -> Option<bool> {
    assay_os::held(&state.path(assay_state::name::FRONT_LOCK))
}

pub(crate) fn run(dir: &Path, args: &[String]) -> i32 {
    let (root, state, s) = match load(dir) {
        Ok(x) => x,
        Err(e) => {
            say(&e);
            return REFUSED;
        }
    };
    let Some(_lock) = defects_queue::turn(&state, args, &s.steps) else {
        say("REFUSED: another bench runs on this repository");
        return REFUSED;
    };
    end_idle(&state);
    let mut steps: Option<Vec<String>> = None;
    let mut mutate: Option<String> = None;
    let mut again: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        match (args[i].as_str(), args.get(i + 1)) {
            ("--steps", Some(v)) => steps = Some(v.split(',').map(str::to_string).collect()),
            ("--mutate", Some(v)) => mutate = Some(v.clone()),
            ("--again", Some(v)) => again = Some(v.clone()),
            (a, _) => {
                say(&format!("REFUSED: unknown option {a}"));
                return REFUSED;
            }
        }
        i += 2;
    }
    let chosen = on_request::chosen(&s.steps, steps.as_deref());
    if let Some(unknown) = on_request::unknown_step(&s.steps, steps.as_deref()) {
        say(&format!("REFUSED: unknown step {unknown}"));
        return REFUSED;
    }
    let names: Vec<String> = chosen.iter().map(|st| st.name.clone()).collect();
    if let Some(refusal) = plan::again_with_mutation(again.is_some(), mutate.is_some()) {
        say(refusal);
        return REFUSED;
    }
    let again = match again.as_deref().map(|a| plan::again_of(a, &names)).transpose() {
        Ok(a) => a.unwrap_or_default(),
        Err(e) => {
            say(&e);
            return REFUSED;
        }
    };
    let mut b = Bench::new(root, state, s);
    b.again = again;
    if let Ok(Some(m)) = assay_mutate::restore(&b.root, &b.state) {
        say(&m);
    }
    let code = match bench(&mut b, &chosen, mutate) {
        Ok(c) => c,
        Err(e) => {
            say(&e);
            REFUSED
        }
    };
    finish(&mut b, code)
}

pub(crate) fn bench(b: &mut Bench, chosen: &[StepSettings], mutate: Option<String>) -> Result<i32, String> {
    measure(b)?;
    if let Some(c) = stale_inputs(b)? {
        return Ok(c);
    }
    let names: Vec<&str> = chosen.iter().map(|s| s.name.as_str()).collect();
    let chosen: Vec<&StepSettings> = chosen.iter().filter(|s| s.only_with.iter().all(|w| names.contains(&w.as_str()))).collect();
    b.steps = chosen.iter().map(|s| s.name.as_str()).collect::<Vec<_>>().join(" ");
    let charged = chosen.iter().any(|s| s.kind == Kind::Queue);
    let mut front = Front::Normal;
    if charged {
        let reading = b.state.read(assay_state::name::QUOTA).and_then(|t| assay_quota::Reading::parse(&t));
        if let Err(r) = assay_quota::may_run(b.s.quota, reading, assay_os::now()) {
            let queued = b.state.lines(assay_state::name::QUEUED_RED);
            let repaired = b.state.lines(assay_state::name::REPAIRED);
            // The proof lives in the commits since the red (`red-commit`): a fix measured, never guessed.
            let proof = b.state.read(assay_state::name::RED_COMMIT).and_then(|c| assay_git::messages_since(&b.root, c.trim()).ok()).is_some_and(|m| assay_quota::has_proof(&m));
            let decision = assay_quota::repair(!queued.is_empty(), b.state.read(assay_state::name::RED_KEY).as_deref(), &b.key, proof, queued.iter().any(|t| repaired.contains(t)));
            if mutate.is_none() && decision.is_ok() {
                front = Front::Repair;
                // spec/Memory.tla: the queue's `save` rewrites `repaired` too; written under state.lock, or the
                // once-only repair mark could be written away and a second repair let through (C9).
                let held = assay_os::lock(&b.state.path(assay_state::name::STATE_LOCK))?;
                b.state.write_lines(assay_state::name::REPAIRED, &queued).map_err(|e| e.to_string())?;
                drop(held);
                say(&format!("REPAIR: quota empty, measured fix of {}: ONLY these reds replay, ONCE; only a GREEN run is charged", queued.join(" ")));
            } else {
                match decision {
                    Err(assay_quota::NoRepair::NoProof) => say(&format!("REPAIR REFUSED: no commit since the red carries a `{} <command> => <what it showed>` line: measure the cause in the system first, a guessed fix never replays for free.", assay_quota::PROOF)),
                    Err(assay_quota::NoRepair::AlreadyRepaired) => say(&format!("REPAIR REFUSED: {} already had its one free replay: it waits for the quota, first in the queue.", queued.join(" "))),
                    _ => {}
                }
                say(&format!("BENCH REFUSED: test-time quota empty (balance {} s, ratio 1/{}). Next bench in {} min.", r.balance, b.s.quota.ratio, r.minutes));
                say("  An empty quota is NOT a blocker: do the next task without this proof (steps without a queue stay free).");
                let list = std::fs::read_to_string(b.root.join(&b.s.work_list)).unwrap_or_default();
                match plan::next_task(&list, &b.s.work_item, &b.s.refusal_skips) {
                    Some(t) => say(&format!("NEXT TASK (do not wait for the quota, do it now): {t}")),
                    None => say(&format!("NEXT TASK: none without a bench in {}: write the next one there and do it.", b.s.work_list)),
                }
                return Ok(QUOTA);
            }
        }
    }
    let queue_name = chosen.iter().find(|s| s.kind == Kind::Queue).map(|s| s.name.clone());
    match mutate.as_deref() {
        Some("auto") => {
            queue_name.as_ref().ok_or("REFUSED: --mutate needs a queue step")?;
            return mutate_all(b, &chosen);
        }
        // C41: every declared defect no test was seen red on, now; asked by name, a missing proof always counts.
        Some("defects") => return defects::play_open(b, &chosen, defects::Proof::Refuse),
        Some(t) => {
            front = named(b, t)?;
        }
        None => {}
    }
    play(b, &chosen, &front)
}

/// C14 `--mutate <test>`: the defect is the one YOU placed in the folder; none placed = refused, never the test's fault.
fn named(b: &mut Bench, test: &str) -> Result<Front, String> {
    if let Some(refusal) = plan::nothing_broken(assay_git::tree_of(&b.root, "HEAD").as_deref(), &b.tree) {
        return Err(refusal);
    }
    b.mutation = Some(test.to_string());
    Ok(Front::Named(test.to_string()))
}

/// C19: this queue step has nothing to play: no selected test, none of ITS tests waiting.
fn queue_idle(b: &mut Bench, q: &StepSettings) -> Result<bool, String> {
    let mine: std::collections::HashSet<String> = universe(b, q)?.into_iter().map(|(c, _)| c.name).collect();
    if !memory(&b.state).nothing_to_replay(&[], &|t| mine.contains(t)) {
        return Ok(false);
    }
    let mark = b.state.read(assay_state::Name::step(&q.name)?);
    Ok(matches!(select(b, q, mark.as_deref())?, Choice::These(ref n) if n.is_empty()))
}

/// C19: the queue step the preparation at `i` serves = the next one after it.
fn serves_queue(kinds: &[&Kind], i: usize) -> Option<usize> {
    (i..kinds.len()).find(|&j| *kinds[j] == Kind::Queue)
}

/// C19: does the bench go on after step `i` ended with `code`? Only an UNKNOWN queue step with another queue step after
/// it, in a normal pass (a mutant's verdict ends its run).
fn goes_on_without(code: i32, kinds: &[&Kind], i: usize, normal: bool) -> bool {
    normal && code == UNKNOWN && *kinds[i] == Kind::Queue && serves_queue(kinds, i + 1).is_some()
}

/// C14: a mutant step `i` did not see goes on to the next step that can judge it: blind only once EVERY judge missed
/// it. 🛑 Paid 2026-12-23: a first queue step without a test for the file ended the run blind, the others never asked.
/// Automatic mutation only: a named test has ONE judge, its own step.
fn next_judge(auto: bool, fate: Option<Fate>, judges: &[bool], i: usize) -> bool {
    auto && fate == Some(Fate::Survived) && judges[i + 1..].contains(&true)
}

/// C14: can a step of this kind judge a mutant? Every queue step; a batch step that declares `mutation judge`.
fn can_judge(kind: &Kind, declared: bool) -> bool {
    *kind == Kind::Queue || declared
}

/// C14, C41: this step BUILDS what a named test plays on, its own reds are no verdict. It starts from what the last
/// declared defect left built; without one, from its green mark.
pub(crate) fn build_for(b: &mut Bench, st: &StepSettings) -> Result<Option<i32>, String> {
    let base = b.built_from.clone().or(b.state.read(assay_state::Name::step(&st.name)?));
    batch(b, st, base, false)
}

/// The steps of one bench (or of one mutant, `front`), in order; the first verdict ends it.
pub(crate) fn play(b: &mut Bench, chosen: &[&StepSettings], front: &Front) -> Result<i32, String> {
    report(b);
    join_machine(b);
    // A queue with nothing to play (no selection, nothing queued, no background red) needs no preparation:
    // deployments are skipped, the queue says "nothing to replay" and sets its mark (never a deployment for nothing).
    // Judged queue step by queue step: a preparation serves the NEXT queue step, never the first one of the bench.
    let kinds: Vec<&Kind> = chosen.iter().map(|s| &s.kind).collect();
    b.queue_steps = on_request::in_background(chosen);
    let mut idle = vec![false; chosen.len()];
    if matches!(front, Front::Normal) {
        for (i, q) in chosen.iter().enumerate().filter(|(_, s)| s.kind == Kind::Queue) {
            idle[i] = queue_idle(b, q)?;
        }
    }
    if let Front::Named(t) = front {
        idle = strangers(&owners(b)?, &chosen.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), t)?;
    }
    let judges: Vec<bool> = chosen.iter().map(|s| can_judge(&s.kind, s.judges_mutation)).collect();
    let takeover = plan::takeover_at(&kinds, plan::queue_at(&kinds).is_some_and(|q| idle[q]));
    for (i, st) in chosen.iter().copied().enumerate() {
        let serves = serves_queue(&kinds, i);
        if st.kind == Kind::Prepare && serves.is_some_and(|q| idle[q]) {
            continue;
        }
        // C11: the background yields BEFORE the first deployment, not only at the queue (it holds the hardware).
        if takeover == Some(i) {
            if b.front_lock.is_none() {
                b.front_lock = assay_os::lock(&b.state.path(assay_state::name::FRONT_LOCK)).ok();
            }
            b.state.write(assay_state::name::FRONT, &std::process::id().to_string()).map_err(|e| e.to_string())?;
        }
        if idle[i] && matches!(front, Front::Named(_)) {
            continue;
        }
        say(&format!("\n== {}", st.name));
        b.load_start = load_now(b);
        let result = match (&st.kind, front) {
            (Kind::Batch, Front::Normal | Front::Repair) => batch(b, st, b.state.read(assay_state::Name::step(&st.name)?), true)?,
            (Kind::Batch, Front::Auto(before)) if st.judges_mutation => {
                batch(b, st, Some(before.clone()), true)?
            }
            // C14: it BUILDS what the named test plays on. 🛑 Paid 2026-12-23: skipped here while the deployment only
            // places what it built (since 2026-12-08), every named mutation of a route ended « programme missing ».
            (Kind::Batch, Front::Named(_)) if st.judges_mutation => build_for(b, st)?,
            (Kind::Batch, _) => None,
            (Kind::Prepare, _) => prepare(b, st)?,
            (Kind::Queue, f) => queue(b, st, f)?,
        };
        if let Some(c) = result {
            if next_judge(matches!(front, Front::Auto(_)), b.fate, &judges, i) {
                continue;
            }
            // C19: a queue step without a verdict never stops ANOTHER queue step (its target is not theirs): the bench
            // goes on and ends UNKNOWN. A preparation without its target still ends it: what follows needs it.
            if goes_on_without(c, &kinds, i, matches!(front, Front::Normal | Front::Repair)) {
                say(&format!("UNKNOWN: step {}: the next steps go on, the bench ends unknown", st.name));
                continue;
            }
            // A mutant's red is said by `mutate_all`, once for the whole run.
            let (recall, unknown) = plan::step_end(c, b.mutation.is_some());
            if recall {
                if unknown {
                    let who = if b.unknown.is_empty() { st.name.clone() } else { b.unknown.join(" ; ") };
                    say(&format!("\nBENCH UNKNOWN: target unreachable: {who} (no mark set, replay)"));
                }
                recall_findings(b);
                order(b);
            }
            return Ok(c);
        }
    }
    if b.mutation.is_some() {
        say(&format!("MUTATION BLIND ({}): no step saw it", b.mutation.clone().unwrap_or_default()));
        b.fate.get_or_insert(Fate::Survived);
        return Ok(RED);
    }
    // C41: only after a pass with nothing to say against it, before its verdict.
    if defects::asked_now(matches!(front, Front::Normal), [b.slow.len(), b.load.len(), b.unknown.len()]) {
        if let Some(code) = defects::after_green(b, chosen)? {
            return Ok(code);
        }
    }
    recall_findings(b);
    if !b.slow.is_empty() {
        say(&format!("\nBENCH RED: too slow: {}\nORDER: shorten these steps (measure part by part), NEVER raise the budget; write the task in {} if it does not fit in minutes.", b.slow.join(" ; "), b.s.work_list));
        return Ok(RED);
    }
    if !b.load.is_empty() {
        say(&format!("\nBENCH UNKNOWN: over budget beside foreign load: {}\nORDER: replay when the machine is free; a step is judged on its own time only.", b.load.join(" ; ")));
        return Ok(UNKNOWN);
    }
    if !b.unknown.is_empty() {
        say(&format!("\nBENCH UNKNOWN: target unreachable: {} (no mark set, replay)", b.unknown.join(" ; ")));
        order(b);
        return Ok(UNKNOWN);
    }
    say("\nBENCH GREEN");
    order(b);
    Ok(GREEN)
}

/// C28: the project's `stale-check` names what is older than its sources; each line follows `stale=<mode>`:
/// warn says it, refuse ends the bench RED, skip ends it UNKNOWN, repair runs `stale-repair` then checks again.
pub(crate) fn stale_inputs(b: &mut Bench) -> Result<Option<i32>, String> {
    use assay_findings::Mode;
    let Some(check) = b.s.stale_check.clone() else { return Ok(None) };
    let look = |b: &Bench| -> Result<Vec<String>, String> {
        let r = shell(b, &check, 60_000)?;
        if !r.ok() {
            return Err(format!("REFUSED: stale-check failed ({check}): {}", plan::red_lines(&r.output, None)));
        }
        Ok(assay_findings::stale(&r.output))
    };
    let mut found = look(b)?;
    if found.is_empty() {
        return Ok(None);
    }
    let mode = b.s.findings.mode(assay_findings::Kind::Stale);
    if mode == Mode::Repair {
        for l in &found {
            say(&format!("{l}: repaired"));
        }
        let repair = b.s.stale_repair.clone().unwrap_or_default();
        let start = Instant::now();
        let r = shell(b, &repair, 600_000)?;
        say(&format!("stale-repair: {} ms", start.elapsed().as_millis()));
        if !r.ok() {
            say(&plan::red_lines(&r.output, None));
            say(&format!("\nBENCH RED: stale inputs, and their repair failed ({repair})"));
            return Ok(Some(RED));
        }
        found = look(b)?;
        if found.is_empty() {
            return Ok(None);
        }
    }
    for l in &found {
        say(l);
        b.findings.push(l.clone());
    }
    Ok(match mode {
        Mode::Refuse | Mode::Repair => {
            say("\nBENCH RED: stale inputs (rebuild what is named, or let `stale=repair` do it)");
            Some(RED)
        }
        Mode::Skip => {
            say("\nBENCH UNKNOWN: stale inputs, nothing played (never green on stale inputs)");
            Some(UNKNOWN)
        }
        _ => None,
    })
}

/// C28, after a queue's run: a red without a cause (mute), and a CONTAGION (tests slower than their own past
/// right after the same test), proven by replaying the first slowed test ALONE. Returns the outcomes to record
/// (a skipped contagion turns the slowed tests UNKNOWN) and whether a finding refuses the step.
pub(crate) fn judge_run(b: &mut Bench, st: &StepSettings, outcomes: Vec<Outcome>) -> Result<(Vec<Outcome>, bool), String> {
    use assay_findings::{Kind, Mode};
    let p = b.s.findings.clone();
    let mut refused = false;
    for o in outcomes.iter().filter(|o| o.verdict == Verdict::Red && o.message.trim().is_empty()) {
        if let Some((l, r)) = assay_findings::mute_line(&p, &o.test) {
            say(&l);
            b.findings.push(l);
            refused |= r;
        }
    }
    let mut outcomes = outcomes;
    if p.mode(Kind::Contagion) == Mode::Off {
        return Ok((outcomes, refused));
    }
    let mem = memory(&b.state);
    let typ = |t: &str| assay_findings::typical(&mem.measured(t));
    let order: Vec<(String, u64)> = outcomes.iter().filter(|o| o.verdict != Verdict::Unknown).map(|o| (o.test.clone(), o.millis)).collect();
    let Some((culprit, slowed)) = assay_findings::contagion(&order, &typ, &p) else { return Ok((outcomes, refused)) };
    // 🛑 An ISOLATED step (each test on its own throwaway copy, several at once): a slow run is load, never a contagion
    // (15/12/2026: 37, 07, 09 slowed while 37 burnt 11 s of processor on its copy, « preparation » accused).
    if let Some(why) = &st.isolated {
        let l = assay_findings::load_line(&slowed, why);
        say(&l);
        b.findings.push(l);
        return Ok((outcomes, refused));
    }
    // The proof: the first slowed test, ALONE. One test replayed, only when a contagion is seen.
    let first = slowed[0].clone();
    let line = remote::remote_line(&b.s.shell, st.remote.as_deref(), &plan::command_line(&st.run, Some(std::slice::from_ref(&first)), &st.test_arg, &st.all_args));
    let alone = shell_queue(b, st, &line, st.remote.as_deref()).ok().and_then(|r| plan::green_millis(&plan::outcomes(&r.output), &first));
    let proof = alone.map(|ms| assay_findings::proven(ms, typ(&first), &p));
    let (l, r) = assay_findings::contagion_line(&p, &culprit, &slowed, proof);
    say(&l);
    b.findings.push(l);
    refused |= r;
    if p.mode(Kind::Contagion) == Mode::Skip {
        for o in outcomes.iter_mut().filter(|o| slowed.contains(&o.test)) {
            o.verdict = Verdict::Unknown;
        }
    }
    Ok((outcomes, refused))
}

/// C28: `assay between <step> <test|->`. The runner hands over, on stdin, the probe it read AFTER a test (`-` =
/// before the first one: the baseline). Every key that changed follows `state=<mode>`; a declared repair runs
/// HERE, never in the runner (one remedy, one place). Exit: 0 go on, 1 the test is RED (refused, or its repair
/// failed), 2 stop playing (skip: the tests left stay queued, never green on another state).
pub(crate) fn between(dir: &Path, step: &str, test: &str) -> i32 {
    use std::io::Read as _;
    let mut input = String::new();
    let _ = std::io::stdin().read_to_string(&mut input);
    between_on(dir, step, test, &input)
}


/// `detach native` (C11): assay starts the background itself; any other `detach` line is a command that does.
/// Pure, so a test sees it (written inside the starter it was blind to the mutation, 2026-12-22).
pub(crate) fn detach_is_native(detach: &[String]) -> bool {
    detach.first().map(String::as_str) == Some("native")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_step_without_its_target_never_stops_another_queue_step() {
        let k = [&Kind::Queue, &Kind::Batch, &Kind::Prepare, &Kind::Queue, &Kind::Batch];
        assert!(goes_on_without(UNKNOWN, &k, 0, true), "models unknown: the routes still play");
        assert!(!goes_on_without(RED, &k, 0, true), "a red ends the bench");
        assert!(!goes_on_without(UNKNOWN, &k, 2, true), "a preparation without its target: what follows needs it");
        assert!(!goes_on_without(UNKNOWN, &k, 3, true), "no queue step after it");
        assert!(!goes_on_without(UNKNOWN, &k, 0, false), "a mutant's run ends there");
        assert!(next_judge(true, Some(Fate::Survived), &[true, false, true], 0), "missed here: the next judge is asked");
        assert!(!next_judge(true, Some(Fate::Survived), &[true, false, false], 0), "no judge left: blind");
        assert!(!next_judge(true, Some(Fate::Killed), &[true, true], 0), "seen: the run ends");
        assert!(!next_judge(true, Some(Fate::Unbuilt), &[true, true], 0), "not built: no other step can judge it");
        assert!(!next_judge(false, Some(Fate::Survived), &[true, true], 0), "a named test: its own step is its one judge");
        assert_eq!([can_judge(&Kind::Queue, false), can_judge(&Kind::Batch, true), can_judge(&Kind::Batch, false), can_judge(&Kind::Prepare, false)], [true, true, false, false]);
        assert_eq!((serves_queue(&k, 2), serves_queue(&k, 4)), (Some(3), None), "a preparation serves the next queue step");
    }

    /// A bench on its own small project: a deployment, a queue step whose target is away, a queue step that plays.
    fn small_bench(name: &str) -> Bench {
        small_bench_with(name, "")
    }

    /// `small_bench` with one more step, played before the deployment.
    fn small_bench_with(name: &str, step: &str) -> Bench {
        let d = std::env::temp_dir().join(format!("assay-play-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        assert!(std::process::Command::new("git").arg("-C").arg(&d).args(["init", "-q"]).status().unwrap().success());
        let shell = if cfg!(windows) { "cmd /C" } else { "sh -c" };
        let queue = |name: &str, tests: &str, run: &str| format!("step {name}\nkind queue\nselect covers\ntests {tests}\ncovers-tag '# covers:'\nceiling-tag '# seconds:'\nall-word all\nrun {run}\nunknown-code 3\nbudget 60000\nreserve 0\nceiling 1000\nlimit 60000\n");
        let deploy = "step deploy\nkind prepare\nfingerprint echo one\nrun echo x> deployed\nbudget 60000\nlimit 60000\n";
        let conf = format!("shell {shell}\nratio 30\nfull 1\nquota on\nfindings state=off contagion=off mute=off stale=off\ndetach echo\nwork-list todo\nwork-item -\nfirst-rank-budgets 4\n{}{step}{deploy}{}", queue("away", "*.o", "echo checker away&& exit 3"), queue("q", "*.q", "echo assay: a green 1&& echo assay: b green 1"));
        for f in ["a.q", "b.q", "c.o"] {
            std::fs::write(d.join(f), "# covers: x\n# seconds: 1\n").unwrap();
        }
        let s = settings::read(&assay_config::parse(&conf).unwrap()).unwrap();
        let mut b = Bench::new(d.clone(), assay_state::State::new(&d.join(".git/assay")).unwrap(), s);
        measure(&mut b).unwrap();
        b
    }

    fn played(b: &mut Bench, steps: &[&str]) -> i32 {
        let all = b.s.steps.clone();
        let chosen: Vec<&StepSettings> = all.iter().filter(|s| steps.contains(&s.name.as_str())).collect();
        play(b, &chosen, &Front::Normal).unwrap()
    }

    /// C13 (2026-12-23): 17 min spent choosing the tests, no line said it. Sabotage: the hold of the selection dropped.
    #[test]
    fn choosing_the_tests_over_the_steps_budget_is_said_and_ends_red() {
        for (budget, said) in [(0, true), (600_000, false)] {
            let mut b = small_bench(&format!("choice-{budget}"));
            // A mark on another tree (git's empty one): one selector call, a git at least, never 0 ms.
            b.state.write(assay_state::name::TEST_MARKS, "q a 4b825dc642cb6eb9a060e54bf8d69288fbee4904").unwrap();
            b.s.steps.iter_mut().for_each(|s| s.budget_ms = budget);
            played(&mut b, &["q"]);
            assert_eq!(b.slow.iter().chain(&b.load).any(|s| s.starts_with("q selection ")), said, "budget {budget}: {:?} {:?}", b.slow, b.load);
            let _ = std::fs::remove_dir_all(&b.root);
        }
    }

    /// C13 (2026-12-25): a real step, its first run frozen. Sabotages: no replay; the replay's red not
    /// carried; a replay beside foreign load (`beside`: its red would show).
    #[test]
    fn a_step_replays_a_slow_test_once_and_accuses_it_only_if_slow_again() {
        for (name, second, code, slow) in [("back", "green 1000", GREEN, false), ("still", "green 5000", RED, true), ("red", "red 1000 x", RED, false), ("beside", "red 1000 x", GREEN, false)] {
            let mut b = small_bench(&format!("confirm-{name}"));
            // Its own machine: a bench of a neighbouring test is no load here.
            b.machine = Some(assay_os::join_machine(&b.root.join(".git/alone"), "t").unwrap());
            let _other = (name == "beside").then(|| assay_os::join_machine(&b.root.join(".git/alone"), "other").unwrap());
            let q = b.s.steps.iter_mut().find(|s| s.name == "q").unwrap();
            q.regress_percent = Some(50);
            q.run = if cfg!(windows) { "type now& copy /y next now>nul& rem" } else { "cat now; cp next now; :" }.into();
            std::fs::write(b.root.join("now"), "assay: a green 5000\nassay: b green 1000\n").unwrap();
            std::fs::write(b.root.join("next"), format!("assay: a {second}\n")).unwrap();
            b.state.write(assay_state::name::DURATIONS, "a 1000\nb 1000").unwrap();
            assert_eq!(played(&mut b, &["q"]), code, "{name}");
            assert_eq!(b.slow.iter().any(|s| s.contains("regressed: a 5000 ms for 1000")), slow, "{name}: {:?}", b.slow);
            assert_eq!(b.played.len(), 2, "{name}: one verdict per test");
            let _ = std::fs::remove_dir_all(&b.root);
        }
    }

    /// C14 (2026-12-23): a test named for the mutation plays in ITS step only; a mutant one queue step cannot see is
    /// shown to the next one. Sabotages: the name asked of every step; the run ended at the first blind step.
    #[test]
    fn a_mutation_reaches_the_step_that_owns_or_sees_the_test() {
        let mut b = small_bench("named");
        let steps = b.s.steps.clone();
        let all: Vec<&StepSettings> = steps.iter().collect();
        b.mutation = Some("a".into());
        assert_eq!(play(&mut b, &all, &Front::Named("a".into())).unwrap(), RED, "green on the broken code: blind");
        assert_eq!(b.played.iter().map(|o| o.test.as_str()).collect::<Vec<_>>(), ["a", "b"], "its own step played");
        assert!(b.unknown.is_empty(), "the other queue step was never asked: {:?}", b.unknown);
        let e = play(&mut b, &all, &Front::Named("z".into())).unwrap_err();
        assert_eq!(e, "REFUSED: unknown test z");
        let e = play(&mut b, &all[..1], &Front::Named("a".into())).unwrap_err();
        assert!(e.starts_with("REFUSED: test a belongs to step q"), "{e}");
        b.played.clear();
        b.mutation = Some("x:1 a => b".into());
        b.mutation_base = Some(b.tree.clone());
        let base = b.tree.clone();
        std::fs::write(b.root.join("a.q"), "# covers: x\n# seconds: 2\n").unwrap();
        measure(&mut b).unwrap();
        assert_eq!(play(&mut b, &all, &Front::Auto(base)).unwrap(), RED);
        assert_eq!(b.played.iter().map(|o| o.test.as_str()).collect::<Vec<_>>(), ["a", "b"], "the step that sees the file played");
        assert_eq!(b.fate, Some(Fate::Survived));
        let _ = std::fs::remove_dir_all(&b.root);
    }

    /// C14 (2026-12-24): a folder equal to the commit holds no defect, so no test can be called blind on it. Sabotage: the
    /// refusal not asked.
    #[test]
    fn a_test_is_never_called_blind_on_a_folder_where_nothing_is_broken() {
        let mut b = small_bench("unbroken");
        let git = |args: &[&str]| crate::scratch::git(&b.root, args);
        git(&["add", "-A"]);
        git(&["commit", "-q", "--allow-empty", "-m", "base"]);
        measure(&mut b).unwrap();
        let e = named(&mut b, "a").err().expect("nothing broken: refused");
        assert!(e.starts_with("REFUSED: nothing is broken"), "{e}");
        assert_eq!(b.mutation, None, "a refusal leaves no mutation behind");
        std::fs::write(b.root.join("a.q"), "# covers: x\n# seconds: 2\n").unwrap();
        measure(&mut b).unwrap();
        assert!(matches!(named(&mut b, "a"), Ok(Front::Named(ref t)) if t == "a"), "a defect is placed: played");
        let _ = std::fs::remove_dir_all(&b.root);
    }

    /// A small bench whose batch step builds, judges mutants, and ends as `end` says.
    fn bench_with_a_build(name: &str, end: &str) -> Bench {
        let step = format!("step build\nkind batch\nselect covers\ntests *.b\ncovers-tag '# covers:'\nall-word all\nrun echo x> built&& {end}\nmutation judge\nred-word test failed\nunknown-code 3\nbudget 60000\nlimit 60000\n");
        let mut b = small_bench_with(name, &step);
        std::fs::write(b.root.join("w.b"), "# covers: x\n").unwrap();
        measure(&mut b).unwrap();
        b
    }

    /// C14: outside `--mutate <test>`, the build step's own tests DO judge: a red ends a normal bench, a green is marked,
    /// and it kills an automatic mutant. Sabotage: either call told not to judge.
    #[test]
    fn the_build_step_judges_a_normal_bench_and_an_automatic_mutant() {
        for (end, code, marked) in [("exit 0", GREEN, true), ("echo test failed&& exit 1", RED, false)] {
            let mut b = bench_with_a_build("judges", end);
            assert_eq!(played(&mut b, &["build"]), code, "{end}");
            assert_eq!(b.state.read(assay_state::Name::step("build").unwrap()).is_some(), marked, "{end}");
            let _ = std::fs::remove_dir_all(&b.root);
        }
        let mut b = bench_with_a_build("judges", "echo test failed&& exit 1");
        b.mutation = Some("w.b:1 a => b".into());
        let base = b.tree.clone();
        b.mutation_base = Some(base.clone());
        std::fs::write(b.root.join("w.b"), "# covers: w.b\n").unwrap();
        measure(&mut b).unwrap();
        let steps = b.s.steps.clone();
        assert_eq!(play(&mut b, &steps.iter().collect::<Vec<_>>(), &Front::Auto(base)).unwrap(), GREEN);
        assert_eq!(b.fate, Some(Fate::Killed), "seen by the build step's tests");
        let _ = std::fs::remove_dir_all(&b.root);
    }

    /// C14 (2027-01-01): the original code is one code: its tests play once for all the files, a mutant's play each time.
    /// Sabotages: a green not kept (batch, queue); a mutant's tests left out like the baseline's.
    #[test]
    fn a_test_green_on_the_original_code_plays_once_whatever_the_files() {
        let mut b = bench_with_a_build("sane", "echo fine");
        let steps = b.s.steps.clone();
        let all: Vec<&StepSettings> = steps.iter().collect();
        b.mutation_base = Some(b.tree.clone());
        let before = Front::Auto(b.tree.clone());
        let mut played = |mutation: String| {
            b.mutation = Some(mutation);
            (b.fate, b.unjudged) = (None, None);
            b.played.clear();
            let _ = std::fs::remove_file(b.root.join("built"));
            play(&mut b, &all, &before).unwrap();
            assert_eq!(b.fate, Some(Fate::Survived), "{:?}", b.mutation);
            (b.root.join("built").exists(), b.played.len())
        };
        assert_eq!(played(format!("x{BASELINE}")), (true, 2), "the first file plays them");
        assert_eq!(played(format!("x{BASELINE}")), (false, 0), "the next file finds them green");
        assert_eq!(played("x:1 a => b".into()), (true, 2), "a mutant is its own code");
        let _ = std::fs::remove_dir_all(&b.root);
    }

    /// C14 (2026-12-23): a baseline cut at its limit, or whose machine is away, is UNKNOWN, never red nor unbuilt; one that
    /// ended by itself is judged. Sabotages: `timed_out` not read; the unknown code not read; the note of either step kind.
    #[test]
    fn a_baseline_that_gave_no_verdict_is_unknown_never_red() {
        let long = if cfg!(windows) { "waitfor /t 5 assaybaseline >NUL 2>NUL & exit 0" } else { "sleep 5" };
        for (end, limit, unjudged) in [(long, 300, true), ("exit 3", 60_000, true), ("exit 1", 60_000, false)] {
            let mut b = bench_with_a_build("cut", end);
            let base = b.tree.clone();
            (b.mutation, b.mutation_base) = (Some("w.b:1 a => b".into()), Some(base.clone()));
            std::fs::write(b.root.join("w.b"), "# covers: w.b\n").unwrap();
            measure(&mut b).unwrap();
            b.s.steps.iter_mut().for_each(|s| s.limit_ms = limit);
            let steps = b.s.steps.clone();
            play(&mut b, &steps.iter().collect::<Vec<_>>(), &Front::Auto(base)).unwrap();
            assert_eq!(b.unjudged.is_some(), unjudged, "{end}: {:?}", b.unjudged);
            let code = plan::baseline_refusal("w.b", b.fate, &b.mutant_tests, b.unjudged.as_deref()).map(|r| r.0);
            assert_eq!(code, Some(if unjudged { UNKNOWN } else { REFUSED }), "{end}");
            let _ = std::fs::remove_dir_all(&b.root);
        }
        // The queue step's own run: its declared unknown code.
        let mut b = small_bench("cut-queue");
        played(&mut b, &["away"]);
        assert!(b.unjudged.as_deref().is_some_and(|u| u.starts_with("step away ") && u.ends_with("checker away")), "{:?}", b.unjudged);
        let _ = std::fs::remove_dir_all(&b.root);
    }

    /// C14 (2026-12-23): the batch step that builds plays before the named test; its own red tests never end the run, a
    /// failed build and an unreachable machine do. Sabotages: the step skipped; its red taken for the verdict.
    #[test]
    fn a_named_mutation_builds_first_and_only_its_test_judges() {
        for (end, code, tests) in [("exit 0", RED, 2), ("echo test failed&& exit 1", RED, 2), ("echo no such crate&& exit 1", RED, 0), ("exit 3", UNKNOWN, 0)] {
            let mut b = bench_with_a_build("builds", end);
            let steps = b.s.steps.clone();
            b.mutation = Some("a".into());
            assert_eq!(play(&mut b, &steps.iter().collect::<Vec<_>>(), &Front::Named("a".into())).unwrap(), code, "{end}");
            assert!(b.root.join("built").exists(), "{end}: the build step did not play");
            assert_eq!(b.played.len(), tests, "{end}");
            assert_ne!(b.fate, Some(Fate::Killed), "{end}: the build step's tests are not the verdict");
            assert_eq!(b.state.read(assay_state::Name::step("build").unwrap()), None, "{end}: nothing is marked on broken code");
            let _ = std::fs::remove_dir_all(&b.root);
        }
    }

    /// C19: no deployment for a queue step that has nothing to play; one waiting test of ITS own is enough to deploy.
    #[test]
    fn a_deployment_waits_for_a_queue_step_that_has_something_to_play() {
        let mut b = small_bench("idle");
        let tree = b.tree.clone();
        b.state.write(assay_state::Name::step("q").unwrap(), &tree).unwrap();
        assert_eq!(played(&mut b, &["deploy", "q"]), GREEN);
        assert!(!b.root.join("deployed").exists(), "nothing to play: nothing deployed");
        assert_eq!(b.queue_steps, ["q"], "only the queue steps are the bench's queue steps");
        with_memory(&b.state, |m| m.queued.push("c".into())).unwrap();
        assert_eq!(played(&mut b, &["deploy", "q"]), GREEN);
        assert!(!b.root.join("deployed").exists(), "another step's waiting test deploys nothing here");
        with_memory(&b.state, |m| m.queued.push("a".into())).unwrap();
        assert_eq!(played(&mut b, &["deploy", "q"]), GREEN);
        assert!(b.root.join("deployed").exists(), "its own waiting test: deployed, then played");
        let _ = std::fs::remove_dir_all(&b.root);
    }

    /// C19, C12: a queue step without a verdict lets the next one play, the bench still ends UNKNOWN with the cause, and
    /// the full suite then queues every test of every queue step ONCE.
    #[test]
    fn a_bench_with_a_step_away_ends_unknown_and_queues_every_test_once() {
        let mut b = small_bench("away");
        let code = played(&mut b, &["away", "q"]);
        assert_eq!(b.unknown, ["away (checker away)"]);
        assert_eq!(b.played.iter().map(|o| o.test.as_str()).collect::<Vec<_>>(), ["a", "b"], "the next queue step played");
        assert_eq!(code, UNKNOWN, "never green while a step gave no verdict");
        assert_eq!(finish(&mut b, code), UNKNOWN);
        let mut queued = b.state.lines(assay_state::name::QUEUED);
        queued.sort();
        assert_eq!(queued, ["a", "b", "c"]);
        let _ = std::fs::remove_dir_all(&b.root);
    }

    #[test]
    fn only_the_word_native_lets_assay_start_the_background_itself() {
        let w = |s: &[&str]| s.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert!(detach_is_native(&w(&["native"])));
        assert!(!detach_is_native(&w(&["systemd-run", "--user"])));
        assert!(!detach_is_native(&w(&["natives"])));
        assert!(!detach_is_native(&[]));
    }

    #[test]
    fn a_detach_command_that_did_not_end_at_zero_is_a_named_refusal() {
        assert_eq!(detach_refusal(Some(0), 3, "started\n"), None);
        let e = detach_refusal(Some(1), 3, "  unit failed \n").expect("code 1 refuses");
        assert!(e.starts_with("BACKGROUND NOT STARTED (code Some(1)): 3 tests wait"), "{e}");
        assert!(e.ends_with("unit failed"), "{e}");
        assert!(detach_refusal(None, 0, "").is_some(), "killed, no code: refused");
    }
}
