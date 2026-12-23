//! One pass: its detached start, `run`, the bench of steps, the mutation, `play`, the judge of a run.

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
    let Ok(Some(_lock)) = assay_os::try_lock(&state.path(assay_state::name::BENCH_LOCK)) else {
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
    let chosen: Vec<StepSettings> = s.steps.iter().filter(|st| steps.as_ref().is_none_or(|v| v.contains(&st.name))).cloned().collect();
    if let Some(unknown) = steps.iter().flatten().find(|n| !s.steps.iter().any(|st| &st.name == *n)) {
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
        Some(t) => {
            b.mutation = Some(t.to_string());
            front = Front::Named(t.to_string());
        }
        None => {}
    }
    play(b, &chosen, &front)
}

/// C14: ONE mutant per hunk of the change, played one after the other (never two at once: a red could not say
/// which one it saw), cheapest files first and a file's mutants together (its build stays warm). A mutant seen red
/// is written to the ledger at once (`mutation-killed`) and never replayed against the same base: an interrupted
/// run resumes, a rerun after a fix replays only the blind hunks. Every blind hunk is named in ONE run. The proof
/// is written only when every hunk was seen red, on the tree BEFORE the mutants, and only if that tree did not move.
pub(crate) fn mutate_all(b: &mut Bench, chosen: &[&StepSettings]) -> Result<i32, String> {
    let (base, p) = mutation_plan(b)?;
    let before = b.tree.clone();
    // C14: mutants play in the bench's OWN copy of `before`, the way a CI checks out a commit; the working folder
    // is never written, so editing it during a run changes nothing (2026-12-17, operator: mutating in place is not
    // how professional tools work). ⚠️ NEVER back to `b.root`: a killed run left mutated code in the user's work.
    let live = b.root.clone();
    if p.hunks.is_empty() {
        return mutate_in_copy(b, chosen, base, p, &before, &live);
    }
    let copy = plan::mutants_copy(b.s.mutate_copy.as_deref(), &b.root, &b.state.path(assay_state::name::MUTANTS));
    let index = assay_git::sync_copy(&b.root, &before, &copy)?;
    say(&format!("AUTOMATIC MUTATION: mutants play in the bench's copy {} (the working folder is never written)", copy.display()));
    b.root = copy;
    b.copy_env = b.s.mutate_env.clone();
    b.copy_env.push(("GIT_INDEX_FILE".to_string(), index.display().to_string()));
    let r = mutate_in_copy(b, chosen, base, p, &before, &live);
    b.root = live;
    b.copy_env.clear();
    let _ = measure(b);
    r
}

/// C14: the mutants of `mutate_all`, played with `b.root` = the bench's copy (synced to `before`); `live` = the
/// working folder, where the work list is written (never the copy: a note there would be lost).
pub(crate) fn mutate_in_copy(b: &mut Bench, chosen: &[&StepSettings], base: Option<String>, p: assay_mutate::Plan, before: &str, live: &Path) -> Result<i32, String> {
    let before = before.to_string();
    for x in &p.bare {
        say(&format!("NOT JUDGED: hunk at {x} carries no swappable operator (recorded `bare` in the proof)"));
    }
    for x in &p.elsewhere {
        say(&format!("NOT JUDGED HERE: hunk at {x} is built only for another system (recorded `elsewhere`: its bench on that system judges it)"));
    }
    if p.hunks.is_empty() {
        say("AUTOMATIC MUTATION: no line added since the last mutation seen red carries a swappable operator (nothing to break)");
        // C14: « nothing to break » is a proof too, for THIS tree only (a commit gate reads it).
        b.state.write(assay_mutate::PROOF, &assay_mutate::proof_text(&before, &[], &[], &[], &p.bare, &p.elsewhere, None)).map_err(|e| e.to_string())?;
        return Ok(REFUSED);
    }
    let key = base.unwrap_or_default();
    let mut killed = assay_mutate::ledger_killed(b.state.read(assay_state::name::MUTATION_KILLED).as_deref(), &key);
    let describe = |m: &assay_mutate::Mutation| format!("{}:{} {} => {}", m.file, m.line, m.from, m.to);
    let (mut red, mut blind, mut unbuilt) = (vec![], vec![], vec![]);
    say(&format!("AUTOMATIC MUTATION: {} hunks, one mutant each", p.hunks.len()));
    // C14: a mutant is seen red only by tests GREEN without it (the unmutated baseline of cargo-mutants): each file's
    // judging tests play once on the original first (same selection as its mutants: `b.mutation` names the file, the
    // code is NOT swapped). ⚠️ NEVER remove it: a test red on the original « saw » every mutant (2026-12-21).
    let hunk_files: Vec<(String, bool)> = p.hunks.iter().filter_map(|h| Some((h.first()?.file.clone(), h.iter().any(|m| killed.contains(&assay_mutate::identity(m)))))).collect();
    for file in plan::baseline_files(&hunk_files) {
        say(&format!("\n=== unmutated baseline of {file} (its mutants' tests, on the original code)"));
        b.mutation = Some(format!("{file}{BASELINE}"));
        b.mutation_base = Some(before.clone());
        b.fate = None;
        b.mutant_tests.clear();
        play(b, chosen, &Front::Auto(before.clone()))?;
        if let Some(refusal) = plan::baseline_refusal(&file, b.fate, &b.mutant_tests) {
            b.mutation = None;
            say(&format!("\n{refusal}"));
            return Ok(REFUSED);
        }
    }
    for h in &p.hunks {
        if let Some(m) = h.iter().find(|m| killed.contains(&assay_mutate::identity(m))) {
            say(&format!("already seen red against this base: {}", describe(m)));
            red.push(describe(m));
            continue;
        }
        let mut fate = Fate::Unbuilt;
        let mut last = String::new();
        for m in h {
            last = describe(m);
            say(&format!("\n=== mutant {last}"));
            say(&assay_mutate::apply(&b.root, &b.state, m)?);
            b.mutation = Some(last.clone());
            b.mutation_base = Some(before.clone());
            b.fate = None;
            b.mutant_tests.clear();
            measure(b)?;
            let played = play(b, chosen, &Front::Auto(before.clone()));
            if let Some(x) = assay_mutate::restore(&b.root, &b.state)? {
                say(&x);
            }
            measure(b)?;
            played?;
            fate = b.fate.unwrap_or(Fate::Survived);
            let (record, stop) = plan::after_mutant(fate);
            if record {
                killed.push(assay_mutate::identity(m));
                b.state.write(assay_state::name::MUTATION_KILLED, &assay_mutate::ledger_text(&key, &killed)).map_err(|e| e.to_string())?;
                red.push(last.clone());
            }
            if stop {
                break;
            }
        }
        match fate {
            Fate::Survived => blind.push((last, b.mutant_tests.clone())),
            Fate::Unbuilt => unbuilt.push(last),
            Fate::Killed => {}
        }
    }
    if b.tree != before {
        say("\nMUTATION REFUSED: the bench's copy changed during the run (no proof for a tree nobody mutated)");
        return Ok(REFUSED);
    }
    // C14: the proof is written for EVERY run on an unmoved tree, one verdict per hunk: a commit gate refuses the
    // files of a blind or unbuilt hunk and passes the others. ⚠️ NEVER back to « written only when all are red »:
    // 2026-12-11, one old blind hunk (dictation) refused a commit of another file (login screen) that was proven.
    let blind_lines: Vec<String> = blind.iter().map(|(m, _)| m.clone()).collect();
    b.state.write(assay_mutate::PROOF, &assay_mutate::proof_text(&before, &red, &blind_lines, &unbuilt, &p.bare, &p.elsewhere, Some(&key))).map_err(|e| e.to_string())?;
    if blind.is_empty() && unbuilt.is_empty() {
        say(&format!("\nMUTATION SEEN RED: every hunk ({}) is seen by a test; proof written", red.len()));
        return Ok(GREEN);
    }
    say("\nPARTIAL PROOF written: the files of the hunks below cannot be committed; every other file of this tree can");
    if !blind.is_empty() && !b.s.blind_note.is_empty() {
        let list = live.join(&b.s.work_list);
        let mut t = std::fs::read_to_string(&list).unwrap_or_default();
        for (m, tests) in &blind {
            t.push_str(&format!("{} {}\n", b.s.work_item, b.s.blind_note.replace("{mutation}", m).replace("{tests}", tests)));
        }
        std::fs::write(&list, t).map_err(|e| e.to_string())?;
    }
    say(&format!("\nMUTATION BLIND: {} of {} hunks no test sees (write the test that turns each red, then run again: hunks already seen red are not replayed)", blind.len(), p.hunks.len()));
    for (m, tests) in &blind {
        say(&format!("   BLIND {m} (played by: {})", if tests.is_empty() { "no test" } else { tests }));
    }
    for m in &unbuilt {
        say(&format!("   UNBUILT {m}: no line of this hunk builds once swapped (fix the project's mutate-swaps)"));
    }
    Ok(RED)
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

/// The steps of one bench (or of one mutant, `front`), in order; the first verdict ends it.
pub(crate) fn play(b: &mut Bench, chosen: &[&StepSettings], front: &Front) -> Result<i32, String> {
    report(b);
    join_machine(b);
    // A queue with nothing to play (no selection, nothing queued, no background red) needs no preparation:
    // deployments are skipped, the queue says "nothing to replay" and sets its mark (never a deployment for nothing).
    // Judged queue step by queue step: a preparation serves the NEXT queue step, never the first one of the bench.
    let kinds: Vec<&Kind> = chosen.iter().map(|s| &s.kind).collect();
    b.queue_steps = chosen.iter().filter(|s| s.kind == Kind::Queue).map(|s| s.name.clone()).collect();
    let mut idle = vec![false; chosen.len()];
    if matches!(front, Front::Normal) {
        for (i, q) in chosen.iter().enumerate().filter(|(_, s)| s.kind == Kind::Queue) {
            idle[i] = queue_idle(b, q)?;
        }
    }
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
        say(&format!("\n== {}", st.name));
        b.load_start = load_now(b);
        let result = match (&st.kind, front) {
            (Kind::Batch, Front::Normal | Front::Repair) => batch(b, st, b.state.read(assay_state::Name::step(&st.name)?))?,
            (Kind::Batch, Front::Auto(before)) if st.judges_mutation => {
                batch(b, st, Some(before.clone()))?
            }
            (Kind::Batch, _) => None,
            (Kind::Prepare, _) => prepare(b, st)?,
            (Kind::Queue, f) => queue(b, st, f)?,
        };
        if let Some(c) = result {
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
    let line = plan::remote_line(st.remote.as_deref(), &plan::command_line(&st.run, Some(std::slice::from_ref(&first)), &st.test_arg, &st.all_args));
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
        assert_eq!((serves_queue(&k, 2), serves_queue(&k, 4)), (Some(3), None), "a preparation serves the next queue step");
    }

    /// A bench on its own small project: a deployment, a queue step whose target is away, a queue step that plays.
    fn small_bench(name: &str) -> Bench {
        let d = std::env::temp_dir().join(format!("assay-play-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        assert!(std::process::Command::new("git").arg("-C").arg(&d).args(["init", "-q"]).status().unwrap().success());
        let shell = if cfg!(windows) { "cmd /C" } else { "sh -c" };
        let queue = |name: &str, tests: &str, run: &str| format!("step {name}\nkind queue\nselect covers\ntests {tests}\ncovers-tag '# covers:'\nceiling-tag '# seconds:'\nall-word all\nrun {run}\nunknown-code 3\nbudget 60000\nreserve 0\nceiling 1000\nlimit 60000\n");
        let deploy = "step deploy\nkind prepare\nfingerprint echo one\nrun echo x> deployed\nbudget 60000\nlimit 60000\n";
        let conf = format!("shell {shell}\nratio 30\nfull 1\nquota on\nfindings state=off contagion=off mute=off stale=off\ndetach echo\nwork-list todo\nwork-item -\nfirst-rank-budgets 4\n{}{deploy}{}", queue("away", "*.o", "echo checker away&& exit 3"), queue("q", "*.q", "echo assay: a green 1&& echo assay: b green 1"));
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
