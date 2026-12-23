//! What a project's runner and the detached body call: `init`, `each`, `between`, `plan`, `background`, `start`.

use super::*;

/// `assay each '<command with {}>' <name>...`: plays the command once per name, `{}` = the name, in the project's
/// shell, and reports each in the runner protocol (`plan::each_report`). Stops at the first red (exit 1): the bench
/// keeps the rest for its background queue. ONE runner for every project whose tests split by name (paid
/// 2026-12-10: two projects carried the same shell script, byte for byte, and a third was about to copy it).
/// C29: writes `assay.conf` (and an empty `BACKLOG.md`, its work list) at `root` from the one template, the
/// crates read from the Cargo workspace (`forge.conf` `workdir` says where it is). Never overwrites: an existing
/// `assay.conf` is the project's, refused by name. The written file is read back whole (C17) before the answer.
pub(crate) fn init_on(root: &Path) -> Result<String, String> {
    let conf = root.join("assay.conf");
    if conf.exists() {
        return Err(format!("REFUSED: {} exists (the project's own; init never overwrites)", conf.display()));
    }
    let forge = std::fs::read_to_string(root.join("forge.conf")).ok();
    let prefix = init::prefix(forge.as_deref());
    let name = init::build_name(forge.as_deref(), &root.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default());
    let manifest = root.join(&prefix).join("Cargo.toml");
    let cargo = std::fs::read_to_string(&manifest).map_err(|e| format!("REFUSED: {} unreadable ({e}): not a Rust repository", manifest.display()))?;
    let text = init::render(&prefix, &init::members(&cargo), &name).ok_or_else(|| format!("REFUSED: {} declares no crate", manifest.display()))?;
    settings::read(&assay_config::parse(&text)?)?;
    std::fs::write(&conf, &text).map_err(|e| e.to_string())?;
    let mut done = format!("wrote {}", conf.display());
    let list = root.join("BACKLOG.md");
    if !list.exists() {
        std::fs::write(&list, "# Backlog\n\nOne line per open item: `- [ ] <binary sentence>`; a closed item becomes `- [x]`.\n").map_err(|e| e.to_string())?;
        done.push_str(&format!(", wrote {}", list.display()));
    }
    Ok(done)
}

pub(crate) fn each(dir: &Path, args: &[String]) -> i32 {
    let Some((template, names)) = args.split_first().filter(|(t, _)| t.contains("{}")) else {
        say("usage: assay each '<command with {}>' <name>...   ({} = the name; run by a step of assay.conf)");
        return REFUSED;
    };
    let (root, _, s) = match load(dir) {
        Ok(x) => x,
        Err(e) => {
            say(&e);
            return REFUSED;
        }
    };
    let mut unknowns = 0usize;
    for name in names {
        // The bench that runs this step holds its own limit and stops this whole tree: no second clock here.
        let r = match assay_os::run(&s.shell, &template.replace("{}", name), &root, &[], std::time::Duration::from_secs(86_400)) {
            Ok(r) => r,
            Err(e) => {
                say(&e);
                return REFUSED;
            }
        };
        print!("{}", r.output);
        if let Some(l) = plan::each_unknown(name, r.code, r.timed_out, r.millis) {
            say(&l);
            unknowns += 1;
            continue;
        }
        // C35: a green whose output holds a shell's error is hollow (a step never ran): red, named.
        if let Some(cause) = r.ok().then(|| assay_queue::lane::hollow(&r.output)).flatten() {
            say(&format!("assay: {name} red {}", r.millis));
            say(&format!("assay-red: {name} {cause}"));
            return RED;
        }
        let green = r.ok();
        for l in plan::each_report(name, green, r.millis, &r.output) {
            say(&l);
        }
        if !green {
            return RED;
        }
    }
    plan::each_exit(unknowns)
}

/// `between` on the runner's output already read (the probe lines among it): the whole decision and its effects.
pub(crate) fn between_on(dir: &Path, step: &str, test: &str, input: &str) -> i32 {
    let (root, state, s) = match load(dir) {
        Ok(x) => x,
        Err(e) => {
            say(&e);
            return REFUSED;
        }
    };
    let Some(st) = s.step(step).cloned() else {
        say(&format!("REFUSED: unknown step {step}"));
        return REFUSED;
    };
    let before = state.read(assay_state::name::PROBE).map(|t| assay_findings::stored(&t)).unwrap_or_default();
    // ⚠️ No probe line = NOT MEASURED: the kept state stays the last one measured, never overwritten by « nothing ».
    let mut measured: Option<Vec<(String, String)>> = None;
    let acts = match assay_findings::probe(input) {
        None if test == "-" => {
            say("REFUSED: no `assay-probe key=value` line on the input: the state before the first test is not measured");
            return REFUSED;
        }
        None => assay_findings::judge_unmeasured(&s.findings, test),
        Some(after) => {
            if let Err(e) = state.write(assay_state::name::PROBE, &assay_findings::render_probe(&after)) {
                say(&format!("REFUSED: probe not kept ({e})"));
                return REFUSED;
            }
            if test == "-" {
                // C28 noise: a key that changes with no test between two reads would make every test red for nothing.
                return match assay_findings::steady(input) {
                    Ok(()) => GREEN,
                    Err(e) => {
                        say(&format!("REFUSED: {e}"));
                        REFUSED
                    }
                };
            }
            let acts = assay_findings::judge_state(&s.findings, test, &assay_findings::changes(&before, &after));
            measured = Some(after);
            acts
        }
    };
    let mut repaired: Vec<(String, String)> = Vec::new();
    let mut b = Bench::new(root, state, s);
    b.steps = step.to_string();
    let mut failed: Option<String> = None;
    for a in &acts {
        match a {
            assay_findings::Act::Say(l) | assay_findings::Act::Refuse(l) | assay_findings::Act::Skip(l) => say(l),
            assay_findings::Act::Repair { key, command, line, before, .. } => {
                say(line);
                let r = shell_with(&b, command, st.limit_ms, vec![("ASSAY_KEY".into(), key.clone()), ("ASSAY_BEFORE".into(), before.clone())]);
                let why = match &r {
                    Ok(r) if r.ok() => None,
                    Ok(r) => Some(plan::red_lines(&r.output, None).lines().next().unwrap_or("no output").trim().to_string()),
                    Err(e) => Some(e.clone()),
                };
                match why {
                    Some(w) => {
                        say(&format!("{}state {test} {key}: repair FAILED ({command}): {w}", assay_findings::PREFIX));
                        failed.get_or_insert(format!("the state it left ({key}) could not be put back: {w}"));
                    }
                    None => {
                        // C28: what a repair that WORKED said is shown, never dropped: it is the only witness of why
                        // the state was left changed (read before the repair hides it).
                        if let Some(t) = r.as_ref().ok().and_then(|o| plan::repair_said(&o.output)) {
                            say(&format!("{}state {test} {key}: repaired, it said: {t}", assay_findings::PREFIX));
                        }
                        repaired.push((key.clone(), before.clone()))
                    }
                }
            }
        }
    }
    // C28: a key put back is kept at its value before the test, never the leftover (else the next test is accused).
    if let Some(after) = measured.filter(|_| !repaired.is_empty()) {
        if let Err(e) = b.state.write(assay_state::name::PROBE, &assay_findings::render_probe(&assay_findings::kept_after_repairs(&after, &repaired))) {
            say(&format!("REFUSED: probe not kept after its repair ({e})"));
            return REFUSED;
        }
    }
    let code = assay_findings::exit_code(&acts, failed.is_some());
    if code == 1 {
        let cause = failed.unwrap_or_else(|| acts.iter().find_map(|a| if let assay_findings::Act::Refuse(l) = a { Some(l.trim_start_matches(assay_findings::PREFIX).to_string()) } else { None }).unwrap_or_default());
        say(&format!("assay-red: {test} {cause}"));
    }
    code
}

/// The mutation: a line added since the queue step's last green; otherwise the most recent change of
/// the mutable paths that offers one (`mutate-history` commits), first-ranked files over the window first.
/// The patterns of the first-ranked files (`mutate-first`, the project's command), or none.
pub(crate) fn first_ranked(b: &Bench) -> Result<Vec<String>, String> {
    Ok(match &b.s.mutate_first {
        Some(cmd) => shell(b, cmd, 60_000)?.output.split_whitespace().map(str::to_string).collect(),
        None => vec![],
    })
}

/// Every mutant the lines added from `base` to the bench's tree offer (`only_first`: first-ranked files only).
pub(crate) fn plan_on(b: &Bench, first: &[String], base: &str, only_first: bool) -> Option<assay_mutate::Plan> {
    let rank = |f: &str| if first.iter().any(|p| assay_select::matches(p, f)) { 0 } else { 1 };
    // One `git show` per FILE, never per line (a big diff = hundreds of added lines).
    let texts = std::cell::RefCell::new(std::collections::HashMap::<String, Option<String>>::new());
    let show = |f: &str| texts.borrow_mut().entry(f.to_string()).or_insert_with(|| assay_git::show(&b.root, &b.tree, f).ok()).clone();
    // A file its parent module declares under the test marker (`#[cfg(test)] mod proof;`) is test-only, and so
    // is every file below it (08/12/2026: such a file was mutated; no programme contains it). Depth-bounded walk.
    let in_tests = |f: &str, l: usize| b.s.mutate.in_tests(f, l, &show);
    // C14: code built only for another system (`#[cfg(unix)]` on Windows, a `mod unix;` file) is never mutated
    // here: no test of this system contains it. Named `elsewhere`, judged by a bench on its own system.
    let elsewhere = |f: &str, l: usize| assay_mutate::built_elsewhere(f, l, &show, &assay_mutate::HERE);
    let added = assay_git::added(&b.root, base, &b.tree, &b.s.mutate_paths).ok()?;
    let added: Vec<_> = added.into_iter().filter(|(f, _, _)| b.s.mutate_paths.iter().any(|p| assay_select::matches(p, f)) && (!only_first || rank(f) == 0)).collect();
    Some(b.s.mutate.plan(&added, &in_tests, &elsewhere, &rank, &assay_select::matches))
}

/// The mutants of this bench and the base they were drawn against (the ledger's key). The swap-less hunks of
/// the change itself come back even when nothing can be broken.
pub(crate) fn mutation_plan(b: &Bench) -> Result<(Option<String>, assay_mutate::Plan), String> {
    let first = first_ranked(b)?;
    // C14: lines added since the last mutation SEEN RED (none yet: since the empty tree), never since the last green.
    let base = plan::mutation_base(b.state.read(assay_mutate::PROOF).as_deref()).or_else(|| assay_git::empty_tree(&b.root));
    let (mut bare, mut elsewhere) = (vec![], vec![]);
    if let Some(base) = base {
        if let Some(p) = plan_on(b, &first, &base, false) {
            if !p.hunks.is_empty() {
                return Ok((Some(base), p));
            }
            (bare, elsewhere) = (p.bare, p.elsewhere);
        }
    }
    let history = assay_git::commits_touching(&b.root, b.s.mutate_history, &b.s.mutate_history_paths);
    for only_first in [true, false] {
        for c in &history {
            if let Some(base) = assay_git::tree_of(&b.root, &format!("{c}^")) {
                if let Some(p) = plan_on(b, &first, &base, only_first).filter(|p| !p.hunks.is_empty()) {
                    return Ok((Some(base), p));
                }
            }
        }
    }
    Ok((None, assay_mutate::Plan { hunks: vec![], bare, elsewhere }))
}

pub(crate) fn background(dir: &Path, step: &str) -> i32 {
    let (root, state, s) = match load(dir) {
        Ok(x) => x,
        Err(e) => {
            say(&e);
            return REFUSED;
        }
    };
    if s.step(step).is_none() {
        return REFUSED;
    }
    let Ok(Some(lock)) = assay_os::try_lock(&state.path(assay_state::name::BACKGROUND_LOCK)) else { return GREEN };
    let mut b = Bench::new(root, state, s);
    join_machine(&mut b);
    if measure(&mut b).is_err() {
        return REFUSED;
    }
    let journal = |b: &Bench, title: &str, out: &str| {
        let p = b.state.path(assay_state::name::BACKGROUND_JOURNAL);
        let mut t = std::fs::read_to_string(&p).unwrap_or_default();
        t.push_str(&format!("== {} {title}\n{out}\n", date()));
        let cut = t.len().saturating_sub(200_000);
        let cut = (cut..t.len()).find(|&i| t.is_char_boundary(i)).unwrap_or(t.len());
        let _ = assay_state::write_atomic(&p, &t[cut..]);
    };
    // C11: yield to a LIVE foreground bench only, and say every stop. A `front` left by a dead bench (its kernel
    // lock free) is removed and the queue goes on (2026-12-15: 92 tests left, the queue gone, no reason anywhere).
    let yields = |b: &Bench| -> bool {
        let marker = b.state.exists(assay_state::name::FRONT);
        let holder = if marker { front_holder(&b.state) } else { None };
        match plan::front_marker(marker, holder) {
            plan::FrontMarker::Absent => false,
            plan::FrontMarker::Yield => {
                journal(b, "queue yielded: a live foreground bench holds the front (tests kept for it)", "");
                true
            }
            plan::FrontMarker::Stale => {
                if remove_stale_front(&b.state) {
                    journal(b, "stale front removed: no live bench holds its lock (a bench died before its end); the queue goes on", "");
                    false
                } else {
                    journal(b, "queue yielded: a new foreground bench took the front while it was read", "");
                    true
                }
            }
            plan::FrontMarker::Unknown => {
                journal(b, "queue yielded: the front lock cannot be read (never guessed free)", "");
                true
            }
        }
    };
    // The tree a running full suite certifies: any other tree seen at the start or after a test makes the
    // suite MIXED (C12). Residual, declared: an edit made AND undone within one test is not seen.
    let full_tree = |b: &Bench| b.state.read(assay_state::name::FULL_RUNNING).and_then(|r| r.split_whitespace().next().map(str::to_string));
    if let Some(f) = full_tree(&b) {
        if plan::tree_moved(&f, &b.tree) {
            let _ = b.state.write(assay_state::name::FULL_MIXED, &b.tree);
        }
    }
    // C11: this run OWNS the tree it started on. Re-measured after each test: once the folder is another
    // tree (an edit, a commit, unreadable), every further test would judge code that no longer exists
    // (05/12/2026: 56 routes played on a programme already fixed, the VM held). It stops, its tests kept
    // in the queue for the next bench, a running full suite ended MIXED (C12), the idle wait still done.
    let owned = b.tree.clone();
    let mut moved = false;
    // The queue is the BENCH's: each waiting test is played by ITS step's runner (`step` only says who started it), and a
    // step that stops leaves the others going on (2026-12-22: one model unknown would have held 67 routes back).
    let owners = match owners(&b) {
        Ok(o) => o,
        Err(e) => {
            journal(&b, &format!("queue not started: {e}; tests kept for the next bench"), "");
            return REFUSED;
        }
    };
    let mut stopped = std::collections::HashSet::new();
    loop {
        let Some((name, waiting)) = assay_queue::next_owner(&memory(&b.state).queued, &owners, &stopped) else { break };
        let Some(st) = b.s.step(&name).cloned() else { break };
        // C36: here one test per call; remote, the whole queue in one call (`plan::queue_call`).
        let batch = plan::queue_call(&waiting, st.remote_background.is_some());
        let t = plan::queue_label(&batch);
        if yields(&b) {
            return GREEN;
        }
        let _ = b.state.write(assay_state::name::LAST_RUN, &date());
        let line = plan::remote_line(st.remote_background.as_deref(), &plan::command_line(&st.run, Some(&batch), &st.test_arg, &st.all_args));
        let r = match shell_queue(&b, &st, &line, st.remote_background.as_deref()) {
            Ok(r) => r,
            Err(e) => {
                journal(&b, &format!("queue stopped before {t}: the runner could not start ({e}); tests kept for the next bench"), "");
                stopped.insert(name);
                continue;
            }
        };
        if yields(&b) {
            return GREEN;
        }
        let outcomes = plan::outcomes(&r.output);
        if plan::queue_stops(outcomes.len(), plan::exit_of(r.code, r.timed_out, st.unknown_code)) {
            journal(&b, &format!("queue stopped before {t}: {}", unknown_cause(&r.output)), &r.output);
            stopped.insert(name);
            continue;
        }
        // A runner that printed nothing for this test: unknown, back to the queue (never lost, never green).
        let played = if outcomes.is_empty() { batch.iter().map(|x| Outcome { test: x.clone(), verdict: Verdict::Unknown, millis: 0, message: String::new() }).collect() } else { outcomes };
        // spec/Memory.tla: recorded under state.lock, never over a memory read before the test.
        if let Err(e) = with_memory(&b.state, |mem| {
            mem.record(&played, &b.key, &date(), b.s.red_message_chars);
            for x in batch.iter().filter(|x| !outcomes_have(&played, x)) {
                mem.queue_back(x);
            }
        }) {
            journal(&b, &format!("memory not written after {t}: {e}"), "");
        }
        if let Err(e) = write_results(&b, &st.name, &played) {
            journal(&b, &format!("result store not written after {t}: {e}"), "");
        }
        if played.iter().any(|o| o.verdict == Verdict::Red) {
            let _ = mark_red(&b.state, &b.root, &b.key);
        }
        if let Some(after) = &st.after {
            let log = b.state.path(assay_state::name::BACKGROUND_PLAYED_TMP);
            let _ = std::fs::write(&log, &r.output);
            let _ = shell(&b, &format!("{after} < \"{}\"", log.display()), st.limit_ms);
        }
        journal(&b, &format!("end of {t}"), &r.output);
        if measure(&mut b).is_err() || plan::tree_moved(&owned, &b.tree) {
            moved = true;
            if full_tree(&b).is_some() {
                let _ = b.state.write(assay_state::name::FULL_MIXED, &b.tree);
            }
            journal(&b, "queue stopped: the folder is no longer the tree this run started on (tests kept for the next bench)", "");
            break;
        }
        if played.iter().all(|o| o.verdict == Verdict::Unknown) {
            journal(&b, &format!("queue stopped after {t}: the runner gave no verdict (unknown); tests kept for the next bench"), "");
            stopped.insert(name);
        }
    }
    if !plan::queue_done(b.state.exists(assay_state::name::FRONT), moved, b.state.lines(assay_state::name::QUEUED).len()) {
        return GREEN;
    }
    if let Some(r) = b.state.read(assay_state::name::FULL_RUNNING) {
        let w: Vec<&str> = r.split_whitespace().collect();
        if let (Some(c), Some(Ok(start))) = (w.first(), w.get(1).map(|s| s.parse::<u64>())) {
            let end = assay_os::now();
            let mixed = b.state.exists(assay_state::name::FULL_MIXED);
            let id = if mixed { plan::MIXED } else { c };
            let _ = b.state.write(assay_state::name::FULL, &format!("{id} {end} {}", end.saturating_sub(start)));
            if mixed {
                journal(&b, "full suite NOT certified: the tree changed while it ran (the next one is due after the pause)", "");
            } else if b.state.lines(assay_state::name::QUEUED_RED).is_empty() {
                let _ = b.state.write(assay_state::name::FULL_GREEN, c);
            }
        }
        let _ = b.state.remove(assay_state::name::FULL_RUNNING);
        let _ = b.state.remove(assay_state::name::FULL_MIXED);
    }
    let Some(idle) = b.s.idle.clone() else { return GREEN };
    let ended = assay_os::now();
    // The idle waiter holds `idle.lock` and writes its PID UNDER it: a new bench ends it (`end_idle`) instead
    // of finding the detached slot busy (C11).
    let Ok(Some(idle_lock)) = assay_os::try_lock(&b.state.path(assay_state::name::IDLE_LOCK)) else { return GREEN };
    let _ = b.state.write(assay_state::name::IDLE, &std::process::id().to_string());
    drop(lock);
    // DECLARED wait: "nobody wants the hardware any more" is undecidable from here (contract C11).
    std::thread::sleep(Duration::from_secs(b.s.idle_seconds));
    // Released BEFORE the idle command: a bench never ends this run in the middle of switching the hardware off.
    drop(idle_lock);
    let last = b.state.read(assay_state::name::LAST_RUN).and_then(|t| t.parse::<u64>().ok()).unwrap_or(0);
    if !b.state.exists(assay_state::name::FRONT) && last <= ended {
        let _ = shell(&b, &idle, 600_000);
    }
    GREEN
}

pub(crate) fn outcomes_have(o: &[Outcome], t: &str) -> bool {
    o.iter().any(|x| x.test == t && x.verdict != Verdict::Unknown)
}

pub(crate) fn flaky_fixed(dir: &Path, test: &str, cause: &str) -> i32 {
    let (_, state, _) = match load(dir) {
        Ok(x) => x,
        Err(e) => {
            say(&e);
            return REFUSED;
        }
    };
    let cleared = with_memory(&state, |m| {
        let line = m.flaky_fixed(test, cause)?;
        let p = state.path(assay_state::name::FLAKY_JOURNAL);
        let mut t = std::fs::read_to_string(&p).unwrap_or_default();
        t.push_str(&format!("{} {line}\n", date()));
        let keep: Vec<&str> = t.lines().collect();
        let keep = keep[keep.len().saturating_sub(500)..].join("\n");
        let _ = assay_state::write_atomic(&p, &format!("{keep}\n"));
        Ok::<(), String>(())
    })
    .and_then(|r| r);
    match cleared {
        Ok(()) => {
            say(&format!("flaky {test} cleared; cause kept in the state journal"));
            GREEN
        }
        Err(e) => {
            say(&e);
            REFUSED
        }
    }
}

pub(crate) fn start(dir: &Path, args: &[String]) -> i32 {
    let (root, state, s) = match load(dir) {
        Ok(x) => x,
        Err(e) => {
            say(&e);
            return REFUSED;
        }
    };
    let log = state.path(assay_state::name::BENCH_LOG);
    let mut rest = vec![log.display().to_string()];
    rest.extend(args.iter().cloned());
    let a = plan::detached_args("body", &root.display().to_string(), &rest);
    let b = Bench::new(root, state, s);
    let me = match exe() {
        Ok(m) => m,
        Err(e) => {
            say(&e);
            return REFUSED;
        }
    };
    let r = if b.s.detach.first().map(String::as_str) == Some("native") {
        assay_os::detach(&me, &a, &b.root, &b.state.path(assay_state::name::BODY_LOG)).map(|_| ())
    } else {
        shell(&b, &plan::detached_line(&b.s.detach, &me.display().to_string(), &a), 60_000).map(|_| ())
    };
    match r {
        Ok(()) => {
            say(&format!("bench started (log {}): assay status", log.display()));
            GREEN
        }
        Err(e) => {
            say(&e);
            REFUSED
        }
    }
}

/// Body of a detached bench: runs it with its output in the log, then writes `END <code>` there.
pub(crate) fn body(dir: &Path, log: &str, args: &[String]) -> i32 {
    let me = match exe() {
        Ok(m) => m,
        Err(_) => return REFUSED,
    };
    let Ok(out) = std::fs::File::create(log) else { return REFUSED };
    let Ok(err) = out.try_clone() else { return REFUSED };
    // C31: the body holds its kernel lock for its whole life and writes its run's pid UNDER it: `assay stop` ends
    // that run only while the lock proves it is this one.
    let state = load(dir).ok().map(|(_, st, _)| st);
    let held = state.as_ref().and_then(|st| assay_os::lock(&st.path(assay_state::name::BODY_LOCK)).ok());
    let mut c = std::process::Command::new(me);
    c.arg("run").args(args).current_dir(dir).stdout(out).stderr(err);
    assay_os::own_tree(&mut c);
    let code = match c.spawn() {
        Ok(mut child) => {
            if let (Some(st), Some(_)) = (&state, &held) {
                let _ = st.write(assay_state::name::BODY_PID, &child.id().to_string());
            }
            // C31 (spec/Stop.tla): the run ends but keeps its number; its pid leaves `body.pid` under `stop.lock`;
            // only then is it collected. NEVER collect first: `assay stop` could end a stranger.
            let _ = assay_os::wait_keeping_number(&mut child);
            if let Some(st) = &state {
                forget_run(st);
            }
            child.wait().ok().and_then(|s| s.code()).unwrap_or(REFUSED)
        }
        Err(_) => REFUSED,
    };
    let mut t = std::fs::read_to_string(log).unwrap_or_default();
    t.push_str(&format!("END {code}\n"));
    let _ = std::fs::write(log, t);
    drop(held);
    code
}

#[cfg(test)]
mod tests {
    /// C35: `assay each` never keeps a green whose shell wrote an error (a step that did not run), for every project.
    #[test]
    fn each_turns_a_hollow_green_red() {
        let d = std::env::temp_dir().join(format!("assay-each-hollow-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        assert!(std::process::Command::new("git").arg("-C").arg(&d).args(["init", "-q"]).status().unwrap().success());
        let shell = if cfg!(windows) { "shell cmd /C" } else { "shell sh -c" };
        let conf = include_str!("../../../assay.conf").lines().map(|l| if l.starts_with("shell ") { shell } else { l }).collect::<Vec<_>>().join("\n");
        std::fs::write(d.join("assay.conf"), conf).unwrap();
        let play = |template: &str| super::each(&d, &[template.to_string(), "a".to_string()]);
        let codes = (play("echo fine {}"), play("echo bash: line 3: {} not here"));
        let _ = std::fs::remove_dir_all(&d);
        assert_eq!(codes, (super::GREEN, super::RED));
    }
}
