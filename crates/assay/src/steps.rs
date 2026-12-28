//! The kinds of step: the machine's benches, the load, batch, prepare, queue, the report and the end of a bench.

use super::*;

/// C13: a bench takes its slot among the machine's live benches once (`assay_os::join_machine`), so that every
/// other bench sees it as load. Paid on 2026-12-22: admit's bench ended RED « SLOW » while three other benches
/// played beside it and no `load-check` could know them. No slot = said, the bench runs on, unseen.
pub(crate) fn join_machine(b: &mut Bench) {
    if b.machine.is_some() {
        return;
    }
    let Some(dir) = assay_os::user_state_dir() else { return say("load: no user state folder, this bench is not registered on the machine") };
    let name = b.root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    match assay_os::join_machine(&dir.join("benches"), &name) {
        Ok(m) => {
            m.keep_pace();
            b.machine = Some(m);
        }
        Err(e) => say(&format!("load: this bench is not registered on the machine ({e})")),
    }
}

/// C13: what is load now: every OTHER live assay bench of the machine, then what the project's `load-check` names
/// (empty without the setting). A check that cannot run excuses nothing: said, and the overrun stays SLOW.
pub(crate) fn load_now(b: &Bench) -> String {
    let mut load: String = b.machine.as_ref().map(|m| m.others()).unwrap_or_default().iter().map(|o| format!("{o}\n")).collect();
    load.push_str(&project_load(b));
    load
}

pub(crate) fn project_load(b: &Bench) -> String {
    let Some(check) = b.s.load_check.as_deref() else { return String::new() };
    match shell(b, check, 10_000) {
        Ok(r) if r.ok() => r.output,
        Ok(r) => {
            say(&format!("load-check failed ({check}): {}", plan::red_lines(&r.output, None)));
            String::new()
        }
        Err(e) => {
            say(&format!("load-check could not run ({check}): {e}"));
            String::new()
        }
    }
}

/// C13: a GREEN file step over what its plan allowed is measured again and names the tests over their estimate, its
/// line labelled by the step's verdict (`LOAD` beside foreign load, `SLOW` otherwise); a red step is judged by its
/// red, never by its time. 🛑 Never a bare `SLOW:` here again (19/12/2026: printed after a LOAD verdict).
pub(crate) fn foreground_overrun(b: &mut Bench, step: &str, code: i32, ms: u64, allowed_ms: u64, over: &str) {
    if code != GREEN {
        return;
    }
    if let Some(label) = hold_judged(b, step, "foreground", ms, allowed_ms).label() {
        say(&format!("{label}: {step} foreground, over their estimate: {}", if over.is_empty() { "none (the plan itself took longer)" } else { over }));
    }
}

/// `hold` of a CHECK (batch, file, after): one over its budget is measured again, its mark not set. A deployment
/// (`prepare`) calls `hold` alone: its mark states what the target holds, slow or not.
pub(crate) fn hold_judged(b: &mut Bench, step: &str, what: &str, ms: u64, budget: u64) -> plan::Budget {
    let held = hold(b, step, what, ms, budget);
    if !held.held() {
        b.remeasure.push(step.to_string());
    }
    held
}

/// Budget held or ALARM (C13): the bench goes on and ends RED. Beside foreign load named by `load-check` (at the
/// step's start or now), the overrun is LOAD: not judged, mark not set, the bench ends UNKNOWN. A mutation's overrun is
/// said, never judged: its verdict is « seen or blind », and it sets no mark.
pub(crate) fn hold(b: &mut Bench, step: &str, what: &str, ms: u64, budget: u64) -> plan::Budget {
    if ms <= budget {
        return plan::Budget::Held;
    }
    if b.mutation.is_some() {
        say(&format!("NOT JUDGED: {step} {what} ({ms} ms, budget {budget} ms): a mutation rebuilds what it broke, its time is not the step's"));
        return plan::Budget::Mutant;
    }
    let mut now = load_now(b);
    now.extend(b.machine.as_ref().and_then(|m| m.slow_now()));
    let beside = plan::load_beside(&b.load_start, &now);
    if !beside.is_empty() {
        say(&format!("LOAD: {step} {what} ({ms} ms, budget {budget} ms) beside {}: not judged, measured again next time", beside.join(", ")));
        b.load.push(format!("{step} {what} ({ms} ms for {budget}) beside {}", beside.join(", ")));
        return plan::Budget::Load;
    }
    say(&format!("SLOW: {step} {what} ({ms} ms, budget {budget} ms): the bench ends RED, it goes on"));
    b.slow.push(format!("{step} {what} ({ms} ms for {budget})"));
    plan::Budget::Slow
}

use crate::plan::red_lines;

/// The red tests of one run, each with its cause, for the line that refuses a run (C14). 🛑 NEVER a red without its test:
/// 2026-12-22, « the tests that judge main.rs are RED » named none, and the same tests were green a minute later.
/// 2026-12-23: a run cut at its limit names no red test; the line then says HOW it ended and its last word, else a
/// machine short of memory reads as a red code.
fn reds_said(outcomes: &[Outcome], ended: &str, output: &str) -> String {
    let red = outcomes.iter().filter(|o| o.verdict == Verdict::Red);
    let said: Vec<String> = red.map(|o| format!("{} after {} ms ({})", o.test, o.millis, if o.message.is_empty() { "no message" } else { &o.message })).collect();
    if said.is_empty() { format!("no test named itself red, the run ended by {ended}; its last word: {}", unknown_cause(output)) } else { said.join("; ") }
}

/// C14: a mutant seen red, `reds` = by what. Its proof is written by `mutate_all` once EVERY hunk is judged, never here.
pub(crate) fn seen_red(b: &mut Bench, reds: String) -> Result<(), String> {
    b.fate = Some(Fate::Killed);
    b.mutant_tests = reds;
    Ok(())
}

/// A step cut at its limit, or whose target was unreachable, judged nothing: kept for the baseline (C14).
fn note_unjudged(b: &mut Bench, st: &StepSettings, r: &assay_os::Ran) {
    if r.timed_out || plan::exit_of(r, st.unknown_code) == plan::Exit::Unknown {
        b.unjudged = Some(format!("step {} ended by {}, its last word: {}", st.name, cause_of(r, st.limit_ms), unknown_cause(&r.output)));
    }
}

/// `judge`: may this step's red tests give the mutant's verdict? False for `--mutate <test>`: the step only builds for it.
pub(crate) fn batch(b: &mut Bench, st: &StepSettings, base: Option<String>, judge: bool) -> Result<Option<i32>, String> {
    let choice = select(b, st, base.as_deref())?;
    let names = match &choice {
        Choice::These(n) if n.is_empty() => {
            say("nothing to replay");
            if b.mutation.is_none() {
                b.state.write(assay_state::Name::step(&st.name)?, &b.tree).map_err(|e| e.to_string())?;
            }
            return Ok(None);
        }
        Choice::These(n) => Some(n.clone()),
        Choice::All => None,
    };
    say(&format!("selection: {}", names.as_ref().map(|n| n.join(" ")).unwrap_or_else(|| "all".into())));
    let line = remote::remote_line(&b.s.shell, st.remote.as_deref(), &plan::command_line(&st.run, names.as_deref(), &st.test_arg, &st.all_args));
    let r = shell(b, &line, remote::call_limit(st.remote.as_deref(), st.limit_ms, st.remote_limit_ms))?;
    note_unjudged(b, st, &r);
    let ms = r.millis;
    let n = st.count_word.as_ref().map(|w| plan::counted(&r.output, w));
    say(&format!("{}({ms} ms)", n.map(|n| format!("{n} tests run ")).unwrap_or_default()));
    if !judge {
        return Ok(built_for(b, st, &r));
    }
    if b.mutation.is_some() {
        if r.code != Some(0) && st.red_word.as_ref().is_some_and(|w| r.output.contains(w.as_str())) {
            say(&format!("\nMUTATION SEEN RED by step {} ({}): code put back on exit", st.name, b.mutation.clone().unwrap_or_default()));
            seen_red(b, plan::bench_red(&st.name, "red", &r.output))?;
            return Ok(Some(GREEN));
        }
        if r.code != Some(0) {
            say(&red_lines(&r.output, None));
            say(&plan::mutation_unbuilt(&st.name, b.mutation.as_deref().unwrap_or_default(), &r.output));
            b.fate = Some(Fate::Unbuilt);
            return Ok(Some(RED));
        }
        say(&format!("step {} green despite the mutation: the next step judges", st.name));
        return Ok(None);
    }
    if unreachable(st, &r) {
        return Ok(Some(UNKNOWN));
    }
    if !r.ok() {
        say(&red_lines(&r.output, st.red_word.as_deref()));
        say(&plan::bench_red(&st.name, &cause_of(&r, st.limit_ms), &r.output));
        return Ok(Some(RED));
    }
    if n == Some(0) {
        say(&format!("BENCH RED: {}: no test ran (selection \"{line}\"): a false green", st.name));
        return Ok(Some(RED));
    }
    let (which, budget) = plan::budget(&r.output, st.budget_ms, &st.exceptions)?;
    let held = hold_judged(b, &st.name, &which, ms, budget);
    // A slow batch step names its parts too (18/12/2026: only prepare steps did, a profile 1.2 s over said none).
    if let Some(w) = plan::slow_said(held, &st.name, &r.output) {
        say(&w);
    }
    if held.held() {
        b.state.write(assay_state::Name::step(&st.name)?, &b.tree).map_err(|e| e.to_string())?;
    }
    Ok(None)
}

/// C14 `--mutate <test>`: what the build step's end means for the named test. Its red tests are said, never the verdict.
fn built_for(b: &mut Bench, st: &StepSettings, r: &assay_os::Ran) -> Option<i32> {
    let named = b.mutation.clone().unwrap_or_default();
    if unreachable(st, r) {
        return Some(UNKNOWN);
    }
    if r.ok() || st.red_word.as_ref().is_some_and(|w| r.output.contains(w.as_str())) {
        say(&format!("step {} {}: {named} judges", st.name, if r.ok() { "built the mutation" } else { "sees the mutation too" }));
        return None;
    }
    say(&red_lines(&r.output, None));
    say(&plan::mutation_unbuilt(&st.name, &named, &r.output));
    b.fate = Some(Fate::Unbuilt);
    Some(RED)
}

/// The step exited with its declared « target unreachable » code (`plan::exit_of`, every step kind): said, unknown.
pub(crate) fn unreachable(st: &StepSettings, r: &assay_os::Ran) -> bool {
    if plan::exit_of(r, st.unknown_code) != plan::Exit::Unknown {
        return false;
    }
    say(&red_lines(&r.output, None));
    say(&format!("UNKNOWN: {} could not reach its target (code {:?}); nothing played", st.name, r.code));
    true
}

pub(crate) fn prepare(b: &mut Bench, st: &StepSettings) -> Result<Option<i32>, String> {
    let fp = shell(b, st.fingerprint.as_deref().unwrap_or(""), st.limit_ms)?;
    if fp.code != Some(0) {
        say(&fp.output);
        return Err(format!("REFUSED: fingerprint of step {} failed", st.name));
    }
    let fp = fp.output.trim().to_string();
    if b.state.read(assay_state::Name::step(&st.name)?).as_deref() == Some(fp.as_str()) {
        return Ok(None);
    }
    let r = shell(b, &remote::remote_line(&b.s.shell, st.remote.as_deref(), &st.run), remote::call_limit(st.remote.as_deref(), st.limit_ms, st.remote_limit_ms))?;
    let ms = r.millis;
    if unreachable(st, &r) {
        return Ok(Some(UNKNOWN));
    }
    if r.code != Some(0) {
        say(&r.output.lines().rev().take(5).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("\n"));
        say(&plan::bench_red(&st.name, &cause_of(&r, st.limit_ms), &r.output));
        return Ok(Some(RED));
    }
    let (which, budget) = plan::budget(&r.output, st.budget_ms, &st.exceptions)?;
    say(&format!("{} done ({ms} ms, {which})", st.name));
    // C27: what a green step reports (`assay-note`) reaches the log; the rest of its output is dropped.
    for note in plan::notes(&r.output) {
        say(&note);
    }
    // A deployment mark is kept even when slow: it states what the target really holds.
    let held = hold(b, &st.name, &which, ms, budget);
    if let Some(w) = plan::slow_said(held, &st.name, &r.output) {
        say(&w);
    }
    b.state.write(assay_state::Name::step(&st.name)?, &fp).map_err(|e| e.to_string())?;
    for step in plan::resets(&r.output) {
        b.state.remove(assay_state::Name::step(&step)?).map_err(|e| e.to_string())?;
    }
    Ok(None)
}

/// C19: why a queue step gave no verdict, said on the BENCH UNKNOWN line: the runner's last line that is not a
/// protocol line (`assay: <test> unknown`), else « no output ».
pub(crate) fn unknown_cause(output: &str) -> String {
    let said = output.lines().rev().map(str::trim).find(|l| !l.is_empty() && !l.starts_with("assay: ") && !l.starts_with("assay-red: "));
    said.unwrap_or("no output").chars().take(300).collect()
}

/// What the queue step plays in the foreground.
pub(crate) enum Front {
    Normal,
    Repair,
    Named(String),
    Auto(String),
}

pub(crate) fn queue(b: &mut Bench, st: &StepSettings, front_kind: &Front) -> Result<Option<i32>, String> {
    let tests = universe(b, st)?;
    let exists = |t: &str| tests.iter().any(|(c, _)| c.name == t);
    // C28: an exception naming a test NO queue step has is DEAD (it would silence the next one to take the name). The
    // exceptions are the bench's, not this step's: judged against this step alone, a second queue step refused every
    // pass (2026-12-22).
    let all_queues = owners(b)?;
    let dead = b.s.findings.dead_allows(&|t| owned(&all_queues, t));
    if !dead.is_empty() {
        return Err(format!("REFUSED: findings-allow names tests no queue step has (dead exceptions): {}", dead.join(", ")));
    }
    let mark = b.state.read(assay_state::Name::step(&st.name)?);
    let base = changed(b, mark.as_deref());
    let selection: Vec<String> = match front_kind {
        Front::Named(t) if !exists(t) => return Err(format!("REFUSED: unknown test {t}")),
        Front::Named(t) => vec![t.clone()],
        Front::Auto(base_tree) => match select(b, st, Some(base_tree))? {
            Choice::These(n) if !n.is_empty() => n,
            // No test can even reach the mutated file: the hunk is blind, said by `mutate_all`.
            Choice::These(_) => {
                say(&format!("MUTATION BLIND ({}): no test of step {} reaches this file", b.mutation.clone().unwrap_or_default(), st.name));
                b.fate = Some(Fate::Survived);
                return Ok(Some(RED));
            }
            // ⚠️ The refusal NAMES the mutant, like the blind case above: an unnamed one left the hunk unknown (13/12/2026).
            Choice::All => return Err(plan::selects_all_refusal(b.mutation.as_deref())),
        },
        _ if st.per_test_marks => {
            let (chosen, ms) = per_test_selection(b, st, &names_of(&tests), mark.as_deref())?;
            // C13: choosing the tests never costs more than the step's own budget, and never silently.
            hold(b, &st.name, "selection", ms, st.budget_ms);
            chosen
        }
        _ => match select(b, st, mark.as_deref())? {
            Choice::All => tests.iter().map(|(c, _)| c.name.clone()).collect(),
            Choice::These(n) => n,
        },
    };
    // C1 `--again`: the tests named for THIS step replay whatever changed; a name the step lacks is refused by name.
    let again = plan::again_for(&st.name, &b.again);
    if let Some(t) = again.iter().find(|t| !exists(t)) {
        return Err(format!("REFUSED: --again {}:{t}: step {} has no such test", st.name, st.name));
    }
    let selection = if matches!(front_kind, Front::Normal | Front::Repair) {
        if !again.is_empty() {
            say(&format!("again (C1): {} replayed on request: {}", again.len(), again.join(", ")));
        }
        assay_select::with_again(&names_of(&tests), &selection, &again)
    } else {
        selection
    };
    // C1 `marks test`: a test the selection left out saw nothing change since its own green: its mark moves to this tree.
    let untouched: Vec<String> = if st.per_test_marks && matches!(front_kind, Front::Normal | Front::Repair) {
        names_of(&tests).into_iter().filter(|t| !selection.contains(t)).collect()
    } else {
        vec![]
    };
    let snapshot = memory(&b.state);
    if snapshot.nothing_to_replay(&selection, &exists) {
        say("nothing to replay");
        write_test_marks(b, st, &names_of(&tests), &untouched, &[])?;
        b.state.write(assay_state::Name::step(&st.name)?, &b.tree).map_err(|e| e.to_string())?;
        return Ok(None);
    }
    let priority: Vec<String> = base
        .unwrap_or_default()
        .iter()
        .filter_map(|p| tests.iter().find(|(c, _)| &c.file == p).map(|(c, _)| c.name.clone()))
        .collect();
    let priority = if matches!(front_kind, Front::Normal | Front::Repair) { plan::priority_with_again(priority, &again) } else { priority };
    if b.front_lock.is_none() {
        b.front_lock = assay_os::lock(&b.state.path(assay_state::name::FRONT_LOCK)).ok();
    }
    b.state.write(assay_state::name::FRONT, &std::process::id().to_string()).map_err(|e| e.to_string())?;
    // C39: a step on request starts no background: nothing of it may wait there.
    if st.on_request.is_none() {
        b.queue_step = Some(st.name.clone());
    }
    if let Some(before) = &st.before {
        let r = shell(b, before, st.limit_ms)?;
        if r.code != Some(0) {
            say(&r.output);
            say(&format!("UNKNOWN: {} could not be prepared ({before}); nothing played", st.name));
            return Ok(Some(UNKNOWN));
        }
    }
    // spec/Memory.tla: the queue is read again and rewritten under state.lock, AFTER the preparation; the snapshot
    // above may be stale (the queue recorded a test meanwhile). NEVER write `snapshot`.
    let (front, allowed_ms, waiting) = with_memory(&b.state, |mem| {
    let mut allowed_ms = st.budget_ms;
    let front: Vec<String> = match front_kind {
        Front::Named(_) | Front::Auto(_) => selection.clone(),
        Front::Repair | Front::Normal => {
            let ceiling = |t: &str| tests.iter().find(|(c, _)| c.name == t).and_then(|(_, c)| *c).unwrap_or(st.ceiling_ms);
            let measured = |t: &str| mem.known(t, ceiling(t));
            let r = Request {
                budget_ms: st.budget_ms.saturating_sub(st.reserve_ms),
                first_rank_budgets: b.s.first_rank_budgets,
                priority: &priority,
                selection: &selection,
                queued: &mem.queued,
                queued_red: &mem.queued_red,
                exists: &exists,
                measured: &measured,
                ceiling_ms: &ceiling,
                lanes: st.lanes,
                all: st.foreground_all,
            };
            // Repair (C9): the reds alone; the rest queued by rank, like a normal run would rank it.
            let (front, back) = if matches!(front_kind, Front::Repair) { assay_queue::repair(&r) } else { assay_queue::choose(&r) };
            allowed_ms = assay_queue::allowance_ms(&r, &front, st.budget_ms, st.reserve_ms);
            mem.queued = assay_queue::queue_after(back, &mem.queued, &exists, &|t| owned(&all_queues, t));
            let _ = b.state.write(assay_state::name::QUEUED_FOR, &b.tree);
            front
        }
    };
    (front, allowed_ms, mem.queued.len())
    })?;
    // C9: a repair whose reds belong to another queue step plays nothing here (NEVER the runner without a name).
    if front.is_empty() {
        say(&format!("nothing of step {} in the foreground: its tests wait in the queue", st.name));
        return Ok(None);
    }
    say(&format!("foreground: {}", front.join(" ")));
    if waiting > 0 {
        say(&format!("background queue: {waiting} tests (played detached, one at a time; a red replays first next bench)"));
    }
    let line = remote::remote_line(&b.s.shell, st.remote.as_deref(), &plan::command_line(&st.run, Some(&front), &st.test_arg, &st.all_args));
    b.state.write(assay_state::name::LAST_RUN, &date()).map_err(|e| e.to_string())?;
    let r = shell_queue(b, st, &line, st.remote.as_deref())?;
    note_unjudged(b, st, &r);
    let ms = r.millis;
    print!("{}", r.output);
    // C28: the findings `assay between` said during the run, recalled before the verdict.
    b.findings.extend(assay_findings::lines(&r.output));
    let mut code = match plan::exit_of(&r, st.unknown_code) {
        plan::Exit::Green => GREEN,
        plan::Exit::Unknown => UNKNOWN,
        plan::Exit::Red => RED,
    };
    if code == UNKNOWN {
        b.unknown.push(format!("{} ({})", st.name, unknown_cause(&r.output)));
    }
    say(&format!("tests played ({ms} ms)"));
    let (outcomes, refused) = if matches!(front_kind, Front::Auto(_) | Front::Named(_)) { (plan::outcomes(&r.output), false) } else { judge_run(b, st, plan::outcomes(&r.output))? };
    if refused && code == GREEN {
        say(&format!("BENCH RED: a finding of step {} refuses it (above)", st.name));
        code = RED;
    }
    let outcomes = match front_kind {
        Front::Normal | Front::Repair if code == GREEN => confirm_slow(b, st, outcomes)?,
        _ => outcomes,
    };
    if code == GREEN && outcomes.iter().any(|o| o.verdict == Verdict::Red) {
        say(&format!("BENCH RED: {}: a test went red when it was replayed to confirm its time", st.name));
        code = RED;
    }
    b.played.extend(outcomes.iter().cloned());
    match front_kind {
        Front::Auto(_) => {
            let m = b.mutation.clone().unwrap_or_default();
            // A red made by a compile error is no test seeing the mutant (C14): the hunk's next line is tried.
            match plan::mutant_fate(code, &outcomes) {
                Fate::Unbuilt => {
                    say(&plan::mutation_unbuilt(&st.name, &m, &r.output));
                    b.fate = Some(Fate::Unbuilt);
                    return Ok(Some(RED));
                }
                Fate::Killed => {
                    say(&format!("{} ({m}, played by {})", fate_label(&m, &Fate::Killed), front.join(" ")));
                    seen_red(b, reds_said(&outcomes, &cause_of(&r, st.limit_ms), &r.output))?;
                    return Ok(Some(GREEN));
                }
                Fate::Survived => {
                    b.fate = Some(Fate::Survived);
                    b.mutant_tests = front.join(" ");
                    say(&format!("{} ({m}, code {code}, played by {})", fate_label(&m, &Fate::Survived), b.mutant_tests));
                    return Ok(Some(RED));
                }
            }
        }
        Front::Named(t) => {
            if code == RED {
                say(&format!("\nMUTATION SEEN RED ({t}): put the code back, then ONE green proof by the bench"));
                return Ok(Some(GREEN));
            }
            say(&format!("\nMUTATION BLIND ({t}, code {code}): the test does not see the defect"));
            return Ok(Some(RED));
        }
        _ => {}
    }
    let (over, regressed, mem) = with_memory(&b.state, |mem| {
        // C13: read against the PAST estimates, before this run joins them.
        let over = assay_queue::over_estimate(mem, &outcomes, 3);
        let regressed = st.regress_percent.map(|p| assay_queue::regressed(mem, &outcomes, p)).unwrap_or_default();
        mem.record(&outcomes, &b.key, &date(), b.s.red_message_chars);
        // C39: without a verdict it only stays unproven (no mark), it never waits for the background.
        if st.on_request.is_some() {
            mem.queued.retain(|t| !exists(t));
        }
        (over, regressed, mem.clone())
    })?;
    write_results(b, &st.name, &outcomes)?;
    if let Some((green, red)) = plan::marks_to_write(code, &outcomes, &untouched, &mem.queued, &mem.queued_red) {
        write_test_marks(b, st, &names_of(&tests), &green, &red)?;
    }
    if !mem.queued_red.is_empty() {
        mark_red(&b.state, &b.root, &b.key).map_err(|e| e.to_string())?;
    }
    foreground_overrun(b, &st.name, code, ms, allowed_ms, &over);
    // C13: a test slower than its own baseline is an alarm even when the step held (the step total hides it).
    let foreign = plan::load_beside(&b.load_start, &load_now(b));
    match plan::regression(code, &st.name, st.regress_percent.unwrap_or(0), &regressed, &foreign) {
        plan::Regression::None => {}
        plan::Regression::Load(l) => say(&l),
        plan::Regression::Red(l, slow) => {
            say(&l);
            b.slow.push(slow);
        }
    }
    if code != UNKNOWN {
        if let Some(after) = &st.after {
            let log = b.state.path(assay_state::name::PLAYED_TMP);
            std::fs::write(&log, &r.output).map_err(|e| e.to_string())?;
            let a = shell(b, &format!("{after} < \"{}\"", log.display()), st.limit_ms)?;
            if a.code != Some(0) {
                say(&a.output);
                say(&format!("BENCH RED: {} after-step ({after})", st.name));
                return Ok(Some(RED));
            }
            hold_judged(b, &st.name, "after", a.millis, st.after_budget_ms);
        }
    }
    if code == GREEN && !b.remeasure.contains(&st.name) {
        b.state.write(assay_state::Name::step(&st.name)?, &b.tree).map_err(|e| e.to_string())?;
    }
    for o in outcomes.iter().filter(|o| o.verdict == Verdict::Red) {
        say(&format!("recall: RED  {} {}", o.test, o.message.chars().take(600).collect::<String>()));
    }
    Ok(match code {
        GREEN => None,
        c => Some(c),
    })
}

/// C13: a test over its baseline is replayed ONCE before it is accused; slow twice, it is. Nothing is replayed beside
/// foreign load (that overrun is not judged at all). The replay is said, whatever it shows.
fn confirm_slow(b: &mut Bench, st: &StepSettings, outcomes: Vec<Outcome>) -> Result<Vec<Outcome>, String> {
    let Some(percent) = st.regress_percent else { return Ok(outcomes) };
    let mem = memory(&b.state);
    let slow = assay_queue::regressed(&mem, &outcomes, percent);
    let again = assay_queue::to_confirm(&slow);
    if again.is_empty() || !plan::load_beside(&b.load_start, &load_now(b)).is_empty() {
        return Ok(outcomes);
    }
    say(&format!("slow once, replayed to confirm (C13): {}", slow.join(", ")));
    let line = remote::remote_line(&b.s.shell, st.remote.as_deref(), &plan::command_line(&st.run, Some(&again), &st.test_arg, &st.all_args));
    let r = shell_queue(b, st, &line, st.remote.as_deref())?;
    print!("{}", r.output);
    b.findings.extend(assay_findings::lines(&r.output));
    let after = assay_queue::confirmed(&mem, &outcomes, &again, &plan::outcomes(&r.output), percent);
    let still = assay_queue::regressed(&mem, &after, percent);
    say(&format!("confirmed slow (C13): {} ({} ms to know)", if still.is_empty() { "none, a passing freeze".into() } else { still.join(", ") }, r.millis));
    Ok(after)
}

/// C28: every finding of this bench, said ONCE before the verdict, whatever the verdict.
pub(crate) fn recall_findings(b: &Bench) {
    if !b.findings.is_empty() {
        say(&format!("FINDINGS ({}): what tests did beyond their verdict (C28)", b.findings.len()));
        for f in &b.findings {
            say(&format!("   {}", f.trim_start_matches(assay_findings::PREFIX)));
        }
    }
}

pub(crate) fn order(b: &Bench) {
    let m = memory(&b.state);
    let list = std::fs::read_to_string(b.root.join(&b.s.work_list)).unwrap_or_default();
    if !m.queued_red.is_empty() {
        // 🛑 Never "run again" alone (2026-12-06: that order made one test replay three times on guessed fixes,
        // the time went to watching the bench; 2026-12-14: « replay ONCE » read as one replay PER red, a bench per
        // fix). The measured fix JOINS the batch: the next run proves it with every other task written meanwhile.
        let next = plan::next_task(&list, &b.s.work_item, &b.s.refusal_skips).unwrap_or_else(|| format!("none: write the next one in {}", b.s.work_list));
        say(&format!("ORDER: 1. MEASURE the cause of {} in the system (never guess). 2. Fix it (commit line `{} <command> => <what it showed>`). 3. Do NOT run again for this fix alone: write EVERY other task you can write now, then ONE run proves them all. Next task now: {next}", m.queued_red.join(" "), assay_quota::PROOF));
    } else if let Some(f) = m.flaky.first() {
        let t = assay_state::key(f);
        let msg: String = f.splitn(4, ' ').nth(3).unwrap_or("").chars().take(200).collect();
        say(&format!("ORDER: flaky {t} (red then green on the same code; its red: {msg}): find and fix its cause, THEN `assay flaky-fixed {t} \"<cause>\"`."));
    } else {
        let task = plan::next_task(&list, &b.s.work_item, &b.s.order_skips).unwrap_or_else(|| format!("none: write the next one in {}", b.s.work_list));
        say(&format!("ORDER: next task of {} (remove the finished line in its commit): {task}", b.s.work_list));
    }
}

pub(crate) fn report(b: &Bench) {
    let m = memory(&b.state);
    if !m.queued_red.is_empty() {
        say(&format!("BACKGROUND REDS: {}", m.queued_red.join(" ")));
        if let Some(v) = b.state.read(assay_state::name::FULL_GREEN) {
            say(&format!("   last GREEN full suite: tree {}; the regression is in the changes after it", &v[..v.len().min(7)]));
        }
    }
    if !m.flaky.is_empty() {
        say(&format!("FLAKY (red then green on the same code = a hidden bug): {}", m.flaky.iter().map(|l| assay_state::key(l)).collect::<Vec<_>>().join(" ")));
    }
}

/// Is a full suite due, from the state files: `full-running` (an EMPTY file = none running, like the
/// original's `-s`) and `full` (`<commit> <end> <duration>` of the last one). One reader for the bench
/// decided by `plan::full_suite_due` (proven against the original bench in old_bench.rs).
pub(crate) fn full_due(st: &assay_state::State, commit: &str, now: u64, ratio: u64) -> bool {
    let last = st.read(assay_state::name::FULL);
    let last = last.as_deref().and_then(|l| {
        let w: Vec<&str> = l.split_whitespace().collect();
        Some((w.first().copied()?, w.get(1)?.parse().ok()?, w.get(2)?.parse().ok()?))
    });
    plan::full_suite_due(st.read(assay_state::name::FULL_RUNNING).is_some(), last, commit, now, ratio)
}

/// Every exit path of `run` (C14, C7, C12, C11).
pub(crate) fn finish(b: &mut Bench, code: i32) -> i32 {
    let _ = b.state.remove(assay_state::name::FRONT);
    b.front_lock = None;
    if let Ok(Some(m)) = assay_mutate::restore(&b.root, &b.state) {
        say(&m);
    }
    if !b.played.is_empty() {
        let now = assay_os::now();
        let before = b.state.read(assay_state::name::QUOTA).and_then(|t| assay_quota::Reading::parse(&t));
        let seconds = assay_quota::cost(&b.played, b.mutation.is_some());
        let after = assay_quota::pay(b.s.quota, before, now, seconds);
        let _ = b.state.write(assay_state::name::QUOTA, &after.render());
        if b.s.quota.enforced {
            say(&format!("test time charged: {seconds} s (green tests only; pause {} x that time)", b.s.quota.ratio));
        } else {
            say(&format!("test time counted: {seconds} s (quota off: no pause)"));
        }
    }
    if let (Some(step), None) = (b.queue_step.clone(), &b.mutation) {
        // WARNING: a full suite is the suite of a TREE, never of a commit: the tests play the folder as it is,
        // so naming the run after HEAD certified a tree nobody tested (seen 2026-12-04: files edited while the
        // suite of a commit ran). `background` re-measures the tree after each test (C12).
        let commit = b.tree.clone();
        if !commit.is_empty() && full_due(&b.state, &commit, assay_os::now(), b.s.quota.ratio) {
            // The suite = every queue step this bench chose, never the last one alone: `full` certifies the TREE.
            let chosen: Vec<StepSettings> = b.s.steps.iter().filter(|s| b.queue_steps.contains(&s.name)).cloned().collect();
            let all: Result<Vec<_>, String> = chosen.iter().map(|s| universe(b, s)).collect();
            if let Ok(all) = all {
                let _ = with_memory(&b.state, |m| {
                    let _ = b.state.write(assay_state::name::QUEUED_FOR, &commit);
                    for (c, _) in all.into_iter().flatten() {
                        if !m.queued.contains(&c.name) {
                            m.queued.push(c.name);
                        }
                    }
                });
                let _ = b.state.write(assay_state::name::FULL_RUNNING, &format!("{commit} {}", assay_os::now()));
                let _ = b.state.remove(assay_state::name::FULL_MIXED);
                say(&format!("full suite of tree {} queued in the background (never waited for)", &commit[..7.min(commit.len())]));
            }
        }
        if !b.state.lines(assay_state::name::QUEUED).is_empty() {
            if let Err(e) = background_start(b, &step) {
                say(&e);
            }
        }
    }
    if let Some(cmd) = b.s.on_exit.clone() {
        if let Ok(r) = shell(b, &cmd, 600_000) {
            print!("{}", r.output);
        }
    }
    code
}


/// What `mutate_all` names the original code of a file while its baseline plays (C14): never a mutant.
pub(crate) const BASELINE: &str = ": unmutated baseline";

/// The word of a played verdict: a mutant is SEEN RED or BLIND; the baseline (nothing swapped) is RED or GREEN on
/// the original code. A green baseline once read "MUTATION BLIND", a red one "MUTATION SEEN RED" (2026-12-22).
pub(crate) fn fate_label(mutation: &str, fate: &Fate) -> &'static str {
    let words = if mutation.ends_with(BASELINE) {
        ["BASELINE RED on the original code", "BASELINE GREEN on the original code"]
    } else {
        ["MUTATION SEEN RED", "MUTATION BLIND"]
    };
    // The FATE is passed, never a bool written at each caller: a literal `true` there was blind to mutation (22/12).
    if matches!(fate, Fate::Killed) { words[0] } else { words[1] }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unknown_step_says_its_runners_last_word() {
        assert_eq!(unknown_cause("start\nassay model: CANNOT MEASURE: no TLC\nassay: Remote unknown 12\n\n"), "assay model: CANNOT MEASURE: no TLC");
        assert_eq!(unknown_cause("assay: Remote unknown 12\n"), "no output");
    }

    #[test]
    fn a_red_baseline_names_its_tests_and_their_cause() {
        let o = plan::outcomes("assay: door red 9012\nassay: config green 12\nassay: slow red 40\nassay-red: door panicked at door.rs:12");
        assert_eq!(reds_said(&o, "exit code 1", ""), "door after 9012 ms (panicked at door.rs:12); slow after 40 ms (no message)");
        let cut = "assay: config green 12\nforge: waiting at the door";
        let said = reds_said(&plan::outcomes(cut), "time limit 60000 ms reached", cut);
        assert!(said.contains("time limit 60000 ms reached") && said.contains("waiting at the door"), "{said}");
    }

    #[test]
    fn a_baseline_says_green_or_red_never_blind_or_seen() {
        let base = format!("crates/a/src/x.rs{BASELINE}");
        assert_eq!(fate_label(&base, &Fate::Survived), "BASELINE GREEN on the original code");
        assert_eq!(fate_label(&base, &Fate::Killed), "BASELINE RED on the original code");
        assert_eq!(fate_label("crates/a/src/x.rs:3 == => !=", &Fate::Killed), "MUTATION SEEN RED");
        assert_eq!(fate_label("crates/a/src/x.rs:3 == => !=", &Fate::Survived), "MUTATION BLIND");
    }

    /// C13 (2026-12-23): the VM waited 60 s at the memory door, the door reported it, the limit took it off, and the
    /// step was still SLOW: each step kind read a clock of its own beside the run's. Sabotage: that clock put back.
    #[test]
    fn a_wait_at_the_door_never_makes_a_step_slow() {
        let d = std::env::temp_dir().join(format!("assay-door-step-{}", std::process::id()));
        // An open wait since 1970: the whole second the step lasts is a wait.
        let (shell, run) = if cfg!(windows) {
            ("cmd /C", format!("(echo wait t 0)>%ADMIT_WAIT_REPORT% & waitfor /t 1 assaystep{} >NUL 2>NUL & exit 0", std::process::id()))
        } else {
            ("sh -c", "echo 'wait t 0' > \"$ADMIT_WAIT_REPORT\"; sleep 1".to_string())
        };
        let mut s = settings::read(&assay_config::parse(include_str!("../../../assay.conf")).unwrap()).unwrap();
        s.shell = shell.split(' ').map(String::from).collect();
        let mut step = s.steps[0].clone();
        (step.kind, step.fingerprint, step.run) = (settings::Kind::Prepare, Some("echo x".into()), run);
        (step.budget_ms, step.limit_ms, step.remote) = (200, 60_000, None);
        std::fs::create_dir_all(&d).unwrap();
        let mut b = Bench::new(d.clone(), State::new(&d).unwrap(), s);
        assert_eq!(prepare(&mut b, &step), Ok(None));
        assert!(b.slow.is_empty() && b.load.is_empty(), "the wait was judged as the step's own time: {:?} {:?}", b.slow, b.load);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// C36: only the detached queue's remote call can be superseded; a foreground queue call goes to its end.
    /// Sabotage (seen blind by assay's own mutation, 2026-12-28): `shell_queue` answering that it is no longer wanted.
    #[test]
    fn a_foreground_queue_call_is_never_called_off() {
        let d = std::env::temp_dir().join(format!("assay-kept-call-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let mut s = settings::read(&assay_config::parse(include_str!("../../../assay.conf")).unwrap()).unwrap();
        // Longer than the second between two questions of `assay_os::run_while`.
        let (shell, line) = if cfg!(windows) { ("cmd /C", format!("waitfor /t 2 assaykept{} >NUL 2>NUL & exit 0", std::process::id())) } else { ("sh -c", "sleep 2".to_string()) };
        s.shell = shell.split(' ').map(String::from).collect();
        let mut step = s.steps[0].clone();
        (step.limit_ms, step.remote) = (60_000, None);
        let b = Bench::new(d.clone(), State::new(&d).unwrap(), s);
        let r = shell_queue(&b, &step, &line, None).unwrap();
        assert!(r.ok() && !r.called_off, "{r:?}");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Sabotage (seen blind by assay's own mutation, 2026-12-23): the `!` of the after-step's hold dropped.
    #[test]
    fn a_check_over_its_budget_is_measured_again_and_one_that_held_is_not() {
        let d = std::env::temp_dir().join(format!("assay-judged-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let s = settings::read(&assay_config::parse(include_str!("../../../assay.conf")).unwrap()).unwrap();
        let mut b = Bench::new(d.clone(), State::new(&d).unwrap(), s);
        assert!(hold_judged(&mut b, "vm", "after", 30, 30).held() && b.remeasure.is_empty());
        assert!(!hold_judged(&mut b, "vm", "after", 31, 30).held());
        assert_eq!(b.remeasure, ["vm"]);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// One clock (`Ran::millis`, door waits taken off) for every step kind: a second one here counts the waits again.
    #[test]
    fn no_step_reads_a_clock_beside_the_runs_own() {
        let code = include_str!("steps.rs").split("mod tests").next().unwrap();
        assert!(!code.contains("Instant") && !code.contains(".elapsed()"), "a step's time is `Ran::millis`");
    }
}
