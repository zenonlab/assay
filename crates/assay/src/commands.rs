//! `assay stop`, `wait`, `status`, `gates`, `locks`, `model` and `copies`: the commands around a pass.

use super::*;

/// C31: the run's pid leaves `body.pid` under `stop.lock`, so a stop reading it is never between the read and the
/// end while the number changes owner (spec/Stop.tla).
pub(crate) fn forget_run(st: &assay_state::State) {
    let guard = assay_os::lock(&st.path(assay_state::name::STOP_LOCK)).ok();
    let _ = st.remove(assay_state::name::BODY_PID);
    drop(guard);
}

/// `assay stop` (C31): ends the detached bench (`assay start`) with every program it started, puts a running
/// mutant's original back, and says so in the bench log. Nothing running = said, exit 0.
pub(crate) fn stop(dir: &Path) -> i32 {
    let (root, state, _) = match load(dir) {
        Ok(x) => x,
        Err(e) => {
            say(&e);
            return REFUSED;
        }
    };
    let lock = state.path(assay_state::name::BODY_LOCK);
    let_begin(&state, STOP_WAIT);
    // C31 (spec/Stop.tla): the pid is read AND ended under `stop.lock`; released before waiting for the body's end
    // (the body takes it to forget the run: holding it while waiting would wait for ever).
    let stop_lock = assay_os::lock(&state.path(assay_state::name::STOP_LOCK)).ok();
    let held = assay_os::held(&lock);
    let pid = match plan::stop_target(held, state.read(assay_state::name::BODY_PID).as_deref()) {
        Ok(Some(p)) => p,
        Ok(None) => {
            // No body alive: a mutant a killed or dead run left behind is put back now, never at the next bench.
            restore_said(&root, &state);
            say("no detached bench running");
            return GREEN;
        }
        Err(e) => {
            say(&e);
            return REFUSED;
        }
    };
    let killed = assay_os::terminate_tree(pid);
    drop(stop_lock);
    // The PROOF is the body's end, never the kill's exit code (2026-12-20: `taskkill /T` said 255 because a child had
    // already exited, the run was dead). The body ends when its run does; its lock is waited for, bounded.
    let ended = assay_os::released_within(&lock, STOP_WAIT);
    if let Err(e) = plan::stop_outcome(killed, ended) {
        say(&e);
        return REFUSED;
    }
    restore_said(&root, &state);
    let log = state.path(assay_state::name::BENCH_LOG);
    let mut t = std::fs::read_to_string(&log).unwrap_or_default();
    t.push_str("STOPPED by `assay stop`: no verdict\n");
    let _ = std::fs::write(&log, t);
    say(&format!("detached bench stopped (run {pid} and every program it started)"));
    GREEN
}

/// C31: how long `assay stop` waits for the body to end after its run was ended (declared: the kernel releases
/// the body's lock at its death; a body still alive after this means the kill did not reach its run).
pub(crate) const STOP_WAIT: Duration = Duration::from_secs(8);

/// Puts a running mutant's original back and says it (C31).
pub(crate) fn restore_said(root: &Path, state: &assay_state::State) {
    match assay_mutate::restore(root, state) {
        Ok(Some(m)) => say(&m),
        Ok(None) => {}
        Err(e) => say(&e),
    }
}

/// `assay wait [<seconds>]` (C31): blocks until the detached run ENDS (the kernel gives `body.lock` back), never a poll,
/// then says what `assay status` says and exits with the run's own code. Still running at the limit = said, unknown.
pub(crate) fn wait(dir: &Path, rest: &[String]) -> i32 {
    let Some(within) = wait_limit(rest) else {
        say("usage: assay wait [<seconds>]");
        return REFUSED;
    };
    match load(dir) {
        Ok((_, state, _)) => {
            let (code, lines) = ended(&state, within);
            lines.iter().for_each(|l| say(l));
            code
        }
        Err(e) => {
            say(&e);
            REFUSED
        }
    }
}

/// C31: how long `assay wait` waits when nothing is said (declared: a mutation of a big change is many builds).
const WAIT_DEFAULT_S: u64 = 540;

fn wait_limit(rest: &[String]) -> Option<Duration> {
    match rest {
        [] => Some(Duration::from_secs(WAIT_DEFAULT_S)),
        [s] => s.parse().ok().map(Duration::from_secs),
        _ => None,
    }
}

/// The least a free lock is given to answer that it is free.
const RELEASE_LOOK: Duration = Duration::from_millis(50);

/// C31: how long a body that was asked may take to hold its lock (declared: a process start on a loaded machine; past it
/// with the lock free, the body died before it ran).
pub(crate) const START_LIMIT: Duration = Duration::from_secs(20);

/// Waits until the body that was asked holds its lock (its mark is gone). `None` = it does, or nothing was asked;
/// else why it does not. The mark is read BEFORE the lock: a free lock alone says "ended" as well as "not begun".
fn not_begun(state: &assay_state::State, until: Instant, start_limit: Duration) -> Option<&'static str> {
    let mark = state.path(assay_state::name::BODY_ASKED);
    let mut free_since = None;
    while mark.exists() {
        let free = assay_os::held(&state.path(assay_state::name::BODY_LOCK)) != Some(true);
        if free && free_since.get_or_insert_with(Instant::now).elapsed() >= start_limit {
            let _ = state.remove(assay_state::name::BODY_ASKED);
            return Some("the detached run never began: its body died before it held `body.lock` (no verdict)");
        }
        if Instant::now() >= until {
            return Some("STILL RUNNING: the detached run was asked and has not begun yet: no verdict yet");
        }
        // DECLARED time: a kernel tells that a lock is RELEASED, never that it is TAKEN; bounded by both limits above.
        std::thread::sleep(Duration::from_millis(10));
    }
    None
}

/// Before a stop: a run asked and not begun is waited for, `limit` at most ("nothing running" would be said of a run
/// about to play). A body that holds its lock is there to be stopped: nothing is waited for.
pub(crate) fn let_begin(state: &assay_state::State, limit: Duration) {
    if assay_os::held(&state.path(assay_state::name::BODY_LOCK)) != Some(true) {
        // Twice: the lock must have been free for `limit` BEFORE the wait ends, or a dead body's mark stays (2027-01-01).
        let _ = not_begun(state, Instant::now() + limit * 2, limit);
    }
}

/// Does this log hold the verdict of the LAST run asked? Its END is the previous run's while a new one was asked and
/// has not begun (C31).
fn has_verdict(log: &str, asked: bool) -> bool {
    !asked && log.lines().any(|l| l.starts_with("END "))
}

/// The end of the detached run of `state`, waited for at most `within`: its exit code and the lines to say.
fn ended(state: &assay_state::State, within: Duration) -> (i32, Vec<String>) {
    let until = Instant::now() + within;
    if let Some(why) = not_begun(state, until, START_LIMIT) {
        return (UNKNOWN, vec![why.into()]);
    }
    if !assay_os::released_within(&state.path(assay_state::name::BODY_LOCK), until.saturating_duration_since(Instant::now()).max(RELEASE_LOOK)) {
        return (UNKNOWN, vec![format!("STILL RUNNING after {} s: no verdict yet", within.as_secs())]);
    }
    let log = std::fs::read_to_string(state.path(assay_state::name::BENCH_LOG)).unwrap_or_default();
    match log.lines().rev().find_map(|l| l.strip_prefix("END ")).and_then(|c| c.trim().parse().ok()) {
        Some(code) => (code, verdict_lines(&log).collect()),
        None => (UNKNOWN, vec!["no detached run holds `body.lock` here and its log has no END: it died, or it plays on another system (no verdict)".into()]),
    }
}

/// The first open task of the work list that needs no bench (C8): what to do instead of waiting or watching.
pub(crate) fn next_free(root: &Path, s: &Settings) -> String {
    let list = std::fs::read_to_string(root.join(&s.work_list)).unwrap_or_default();
    plan::next_task(&list, &s.work_item, &s.refusal_skips).unwrap_or_else(|| format!("none without a bench: write the next one in {} and do it", s.work_list))
}

/// `assay next` (C22): the next task without a bench, printed alone, for any tool that must name it.
pub(crate) fn next(dir: &Path) -> i32 {
    match load(dir) {
        Ok((root, _, s)) => {
            say(&next_free(&root, &s));
            GREEN
        }
        Err(e) => {
            say(&e);
            REFUSED
        }
    }
}

/// Characters kept of one verdict line. 🛑 The CAUSE of a refusal ends its line (what a cut run still ran): at 400 the
/// line stopped right before it (2026-12-23, two proofs refused for a day with nothing named).
const VERDICT_CHARS: usize = 1500;

/// What `assay status` shows of an ended bench: its verdict lines, and every hunk a mutation could not prove (2026-12-23:
/// « 3 of 12 hunks no test sees » named none, the proof file had to be opened). A refusal is a verdict: 2027-01-01, a run
/// refused after 33 min showed « END 2 » and not one word of why.
pub(crate) fn verdict_lines(log: &str) -> impl Iterator<Item = String> + '_ {
    let shown = ["recall: RED", "SLOW", "LOAD", "BENCH ", "ORDER", "END ", "MUTATION", "   BLIND ", "   UNBUILT ", "STOPPED", "REFUSED", "UNKNOWN", "ALERT"];
    log.lines().filter(move |l| shown.iter().any(|p| l.starts_with(p))).map(|l| l.chars().take(VERDICT_CHARS).collect())
}

pub(crate) fn status(dir: &Path) -> i32 {
    let (root, state, s) = match load(dir) {
        Ok(x) => x,
        Err(e) => {
            say(&e);
            return REFUSED;
        }
    };
    let Ok(t) = std::fs::read_to_string(state.path(assay_state::name::BENCH_LOG)) else {
        say("no bench (log missing)");
        return UNKNOWN;
    };
    if has_verdict(&t, state.path(assay_state::name::BODY_ASKED).exists()) {
        verdict_lines(&t).for_each(|l| say(&l));
    } else {
        // 🛑 C22: a running bench is NEVER watched (2026-12-06: hours lost polling it). No verdict yet = UNKNOWN, and
        // the answer is the work to do meanwhile, never its progress.
        say(&format!("RUNNING: no verdict yet. Do NOT watch it (no polling, no sleep). Next task now: {}", next_free(&root, &s)));
        say("Read the verdict with `assay status` once that task is done.");
        joined::before(&state).iter().for_each(|l| say(l));
        return UNKNOWN;
    }
    cause::noted(&state).iter().for_each(|l| say(l));
    GREEN
}

/// C36 `assay known <SETTINGS.md|->`: 0 the assay of that document reads every setting of this project, 1 it does not
/// (named, with the remedy), 2 cannot judge.
pub(crate) fn known(dir: &Path, rest: &[String]) -> i32 {
    let [from] = rest else {
        say("REFUSED: assay known <SETTINGS.md|-> (one document, `-` = stdin)");
        return REFUSED;
    };
    let mut said = String::new();
    let read = match from.as_str() {
        "-" => std::io::Read::read_to_string(&mut std::io::stdin(), &mut said).map(|_| said),
        f => std::fs::read_to_string(dir.join(f)),
    };
    let conf = assay_git::toplevel(dir).and_then(|r| std::fs::read_to_string(Path::new(&r).join("assay.conf")).map_err(|e| format!("REFUSED: assay.conf unreadable ({e})")));
    let asked = read.map_err(|e| format!("REFUSED: {from} unreadable ({e})")).and_then(|doc| remote::unknown_there(&assay_config::parse(&conf?)?.unread(), &doc));
    match asked {
        Ok(missing) if missing.is_empty() => GREEN,
        Ok(missing) => {
            say(&format!("REFUSED: that assay is older than this assay.conf, it does not read: {}. Publish (or install) the assay that does, then ask again", missing.join(", ")));
            RED
        }
        Err(e) => {
            say(&e);
            REFUSED
        }
    }
}

/// What `assay gates` was asked (C21), read from its words alone: pure, so a test sees each form (a comparison
/// written inside `gates` was blind to the mutation, 2026-12-22).
#[derive(Debug, PartialEq)]
pub(crate) enum GatesAsk<'a> {
    All,
    List,
    Only(&'a str),
    Skip(&'a str),
    Usage,
}

pub(crate) fn gates_ask(rest: &[String]) -> GatesAsk<'_> {
    match rest {
        [] => GatesAsk::All,
        [flag] if flag == "--list" => GatesAsk::List,
        [flag, list] if flag == "--only" => GatesAsk::Only(list),
        [flag, list] if flag == "--skip" => GatesAsk::Skip(list),
        _ => GatesAsk::Usage,
    }
}

/// `assay gates [--only gate,gate | --skip gate,gate | --list]` (C21): a project may run a subset (an oracle judged
/// for personal data only). `--skip` is what project hooks use: a gate added to assay later applies to every
/// repository at once, without one line written there. `--list` prints the gates, one per line: THE list every
/// other tool (stack) reads, never a copy.
pub(crate) fn gates(dir: &Path, rest: &[String]) -> i32 {
    let refused = |e: String| {
        say(&format!("assay gates: REFUSED: {e}"));
        2
    };
    let selected = match gates_ask(rest) {
        GatesAsk::All => assay_gates::scan::GATES.to_vec(),
        GatesAsk::List => {
            assay_gates::scan::GATES.iter().for_each(|g| say(g));
            return 0;
        }
        GatesAsk::Only(list) => match assay_gates::scan::parse_only(list) {
            Ok(g) => g,
            Err(e) => return refused(e),
        },
        GatesAsk::Skip(list) => match assay_gates::scan::parse_only(list) {
            Ok(skip) => assay_gates::scan::GATES.iter().copied().filter(|g| !skip.contains(g)).collect(),
            Err(e) => return refused(e),
        },
        GatesAsk::Usage => {
            say("usage: assay gates [--only gate,gate | --skip gate,gate | --list]");
            return 2;
        }
    };
    if selected.is_empty() {
        say("assay gates: REFUSED: every gate skipped (nothing would be judged)");
        return 2;
    }
    let (code, lines) = assay_gates::scan::run_only(dir, &|k| std::env::var(k).ok().filter(|v| !v.is_empty()), &selected);
    lines.iter().for_each(|l| say(l));
    code
}

/// `assay locks [<script>...]` (C32): the lock discipline of the project's shell scripts against `.assay-locks`
/// (crate `assay-locks`). No script named = every `*.sh` of the repository (tracked or new, `assay_gates::scan::tracked`,
/// the one file list of the gates). One line per finding `<file>:<line> <rule> <what>`, then the count.
/// 0 clean, 1 findings, 2 cannot judge (no or malformed `.assay-locks`, unreadable script).
pub(crate) fn locks(dir: &Path, rest: &[String]) -> i32 {
    let refuse = |e: &str| {
        say(&format!("assay locks: REFUSED: {e}"));
        2
    };
    let Ok(text) = std::fs::read_to_string(dir.join(".assay-locks")) else {
        return refuse(".assay-locks missing: declare every lock file and the acts each one guards (CONTRACT C32)");
    };
    let decls = match assay_locks::parse_decls(&text) {
        Ok(d) => d,
        Err(e) => return refuse(&e),
    };
    let scripts: Vec<(String, String)> = if rest.is_empty() {
        match assay_gates::scan::tracked(dir) {
            Ok((_, all)) => all.into_iter().filter(|(f, _)| f.ends_with(".sh")).collect(),
            Err(e) => return refuse(&e),
        }
    } else {
        let mut v = Vec::new();
        for n in rest {
            match std::fs::read_to_string(dir.join(n)) {
                Ok(t) => v.push((n.clone(), t)),
                Err(_) => return refuse(&format!("{n}: unreadable")),
            }
        }
        v
    };
    let found = assay_locks::judge(&decls, &scripts);
    for f in &found {
        say(&format!("{}:{} {} {}", f.file, f.line, f.rule, f.what));
    }
    say(&format!("assay locks: {} finding(s) in {} script(s)", found.len(), scripts.len()));
    i32::from(!found.is_empty())
}

/// C37: `url` fetched once into the state folder as `tla2tools.jar`, kept only when git names its content `blob`. Under
/// a name of its own until then: a cut or altered download never becomes the jar, two runs never share a file.
fn fetch_jar(state: Option<&str>, url: &str, blob: &str) -> Result<String, String> {
    let state = Path::new(state.ok_or("no state folder on this machine")?);
    std::fs::create_dir_all(state).map_err(|e| format!("{}: {e}", state.display()))?;
    let (jar, part) = (state.join("tla2tools.jar"), state.join(format!("tla2tools.jar.fetched-{}", std::process::id())));
    let part_text = part.to_string_lossy().into_owned();
    let program = |words: &[&str], last: &str| {
        let words: Vec<String> = words.iter().map(|w| w.to_string()).collect();
        assay_os::run(&words, last, state, &[], FETCH_LIMIT).map_err(|e| format!("{}: {e}", words[0]))
    };
    let fetched = program(&["curl", "-fsSL", "-o", &part_text], url).and_then(|r| {
        if !r.ok() {
            return Err(format!("{url} not fetched ({})", r.output.trim()));
        }
        let named = program(&["git", "hash-object", "--no-filters"], &part_text)?.output.trim().to_string();
        if named != blob {
            return Err(format!("{url} is not the pinned release ({named}, wanted {blob}): not kept"));
        }
        std::fs::rename(&part, &jar).map_err(|e| format!("{}: {e}", jar.display()))
    });
    let _ = std::fs::remove_file(&part);
    fetched?;
    say(&format!("assay model: TLC fetched once from {url}, content checked"));
    Ok(jar.to_string_lossy().into_owned())
}

/// Declared (a distant server, nobody to ask): a 2 MB file, then the machine is said without TLC.
const FETCH_LIMIT: Duration = Duration::from_secs(60);

/// `assay model <model.tla>...` (C37): each TLA+ model checked by TLC, today's rules green and each counter-example
/// red by a violation, its anchors and its folder checked first. Paths from the project root (the bench runs it as
/// `assay each 'assay model <dir>/{}.tla' {tests}`). The jar is `TLA2TOOLS`, Java is `JAVA_HOME`'s or the PATH's.
pub(crate) fn model(dir: &Path, rest: &[String]) -> i32 {
    use assay_model as m;
    if rest.is_empty() {
        say("usage: assay model <model.tla>...   (TLA2TOOLS = tla2tools.jar; Java from JAVA_HOME, else the PATH)");
        return REFUSED;
    }
    let state = assay_os::user_state_dir().map(|d| d.to_string_lossy().into_owned());
    let held = m::jar_of(std::env::var("TLA2TOOLS").ok().as_deref(), state.as_deref(), &|j| Path::new(j).is_file());
    let jar = match held.map(Ok).unwrap_or_else(|| fetch_jar(state.as_deref(), m::JAR_URL, m::JAR_BLOB)) {
        Ok(jar) => jar,
        Err(e) => {
            say(&format!(
                "assay model: CANNOT MEASURE: no TLC: {e}; set TLA2TOOLS to tla2tools.jar, or put it in {} (no verdict, never green)",
                state.as_deref().unwrap_or("assay's state folder")
            ));
            return m::UNKNOWN;
        }
    };
    let java = m::java_of(std::env::var("JAVA_HOME").ok().as_deref(), std::env::consts::EXE_SUFFIX, &|p| Path::new(p).is_file());
    let (mut verdicts, mut refusals) = (Vec::new(), 0usize);
    let refuse = |n: &mut usize, t: String| {
        say(&format!("assay model: REFUSED: {t}"));
        *n += 1;
    };
    for arg in rest {
        let path = dir.join(arg);
        let (Some(folder), Some(name)) = (path.parent(), path.file_stem().and_then(|s| s.to_str())) else {
            refuse(&mut refusals, format!("{arg}: not a model path"));
            continue;
        };
        let files: Vec<(String, String)> = std::fs::read_dir(folder)
            .map(|d| {
                d.flatten()
                    .filter_map(|e| {
                        let p = e.path();
                        Some((p.file_stem()?.to_str()?.to_string(), p.extension()?.to_str()?.to_string()))
                    })
                    .collect()
            })
            .unwrap_or_default();
        let read_model = |s: &str| std::fs::read_to_string(folder.join(format!("{s}.tla"))).ok();
        let (runs, seconds) = match m::plan(name, &files, &read_model, &|f| std::fs::read_to_string(dir.join(f)).ok()) {
            m::Plan::Run(runs, seconds) => (runs, seconds),
            // A counter-example module is checked by its model's run, never on its own.
            m::Plan::CheckedWith(owner) => {
                say(&format!("{name}: a counter-example of {owner}, checked with it"));
                verdicts.push(m::Verdict::FailedAsItMust(format!("checked with {owner}")));
                continue;
            }
            m::Plan::Refused(why) => {
                for w in why {
                    refuse(&mut refusals, format!("{w} (in {})", folder.display()));
                }
                continue;
            }
        };
        for m::Check { config: cfg, module, must_fail, wants } in runs {
            let meta = std::env::temp_dir().join(format!("assay-tlc-{}-{cfg}", std::process::id()));
            // One locale on every machine: a French one prints its thousands separator as an unreadable byte.
            let shell: Vec<String> = [&java, "-XX:+UseParallelGC", "-Duser.language=en", "-Duser.country=US", "-cp", &jar, "tlc2.TLC", "-workers", "auto", "-metadir"]
                .iter()
                .map(|s| s.to_string())
                .chain([meta.to_string_lossy().into_owned(), "-config".into(), format!("{cfg}.cfg")])
                .collect();
            let v = match assay_os::run(&shell, &format!("{module}.tla"), folder, &[], Duration::from_secs(seconds)) {
                Ok(r) => {
                    let props = m::properties_of(&std::fs::read_to_string(folder.join(format!("{cfg}.cfg"))).unwrap_or_default());
                    m::named(m::verdict(&r.output, r.ok(), r.timed_out, must_fail), &r.output, wants.as_deref(), &props)
                }
                Err(e) => m::Verdict::CannotMeasure(e),
            };
            let _ = std::fs::remove_dir_all(&meta);
            say(&m::line(&cfg, &v));
            verdicts.push(v);
        }
    }
    m::exit_code(&verdicts, refusals)
}

/// `assay copies [--min-lines N] [--min-tokens N] [--ignore a,b*] [--list] <path>...`: copied blocks between the
/// files under the paths (crate `assay-copies`, jscpd's verdict). Prints the number of copies on the first line,
/// then with `--list` one line per copy: `<language> <file> <first> <last> <file> <first> <last>`.
/// `--ignore` names path components to skip (`*` = any run of characters inside one component). Code 2 = refused.
pub(crate) fn copies(dir: &Path, rest: &[String]) -> i32 {
    let mut s = assay_copies::Settings { min_lines: 5, min_tokens: 50, jscpd_limits: false };
    let (mut ignore, mut list, mut paths) = (Vec::<String>::new(), false, Vec::<String>::new());
    let mut it = rest.iter();
    while let Some(a) = it.next() {
        let num = |v: Option<&String>| v.and_then(|v| v.parse::<usize>().ok());
        match a.as_str() {
            "--min-lines" => match num(it.next()) {
                Some(n) => s.min_lines = n as u32,
                None => return refuse_copies("--min-lines takes a number"),
            },
            "--min-tokens" => match num(it.next()) {
                Some(n) if n > 0 => s.min_tokens = n,
                _ => return refuse_copies("--min-tokens takes a number above 0"),
            },
            "--ignore" => match it.next() {
                Some(v) => ignore.extend(v.split(',').filter(|p| !p.is_empty()).map(String::from)),
                None => return refuse_copies("--ignore takes a list"),
            },
            "--list" => list = true,
            "--jscpd-limits" => s.jscpd_limits = true,
            // Parity proof with jscpd: `--tokens <out dir> <file>...` writes each file's tokens to
            // `<out dir>/<file, / as __>.tok`, one `line|value` per token, value escaped as JSON.stringify does.
            "--tokens" => {
                let Some(out) = it.next() else { return refuse_copies("--tokens takes an output folder") };
                for f in it.by_ref() {
                    let Some(lang) = assay_copies::Lang::of(f) else { return refuse_copies(&format!("{f}: no known language")) };
                    let Ok(text) = std::fs::read_to_string(dir.join(f)) else { return refuse_copies(&format!("{f}: unreadable")) };
                    let mut s = String::new();
                    for (line, v) in assay_copies::token_values(lang, &text) {
                        s.push_str(&format!("{line}|"));
                        for c in v.chars() {
                            match c {
                                '\\' => s.push_str("\\\\"),
                                '"' => s.push_str("\\\""),
                                '\n' => s.push_str("\\n"),
                                '\r' => s.push_str("\\r"),
                                '\t' => s.push_str("\\t"),
                                '\u{8}' => s.push_str("\\b"),
                                '\u{c}' => s.push_str("\\f"),
                                c if (c as u32) < 0x20 => s.push_str(&format!("\\u{:04x}", c as u32)),
                                c => s.push(c),
                            }
                        }
                        s.push('\n');
                    }
                    let name = Path::new(out).join(format!("{}.tok", f.replace('/', "__")));
                    if std::fs::write(&name, s).is_err() {
                        return refuse_copies(&format!("{}: unwritable", name.display()));
                    }
                }
                return 0;
            }
            p if p.starts_with("--") => return refuse_copies(&format!("unknown option {p}")),
            p => paths.push(p.to_string()),
        }
    }
    let files = match copies_files(dir, &paths, &ignore) {
        Ok(f) => f,
        Err(why) => return refuse_copies(&why),
    };
    let mut sources = Vec::new();
    for f in files.iter().rev() {
        let Some(lang) = assay_copies::Lang::of(f) else { continue };
        match std::fs::read(dir.join(f)) {
            Ok(b) => sources.push(assay_copies::Source { name: f.clone(), lang, text: String::from_utf8_lossy(&b).into_owned() }),
            Err(e) => return refuse_copies(&format!("{f}: {e}")),
        }
    }
    let found = assay_copies::detect(&sources, &s);
    println!("{}", found.len());
    if list {
        for c in &found {
            let n = |i: usize| &sources[i].name;
            println!("{} {} {} {} {} {} {}", c.lang.name(), n(c.a.0), c.a.1, c.a.2, n(c.b.0), c.b.1, c.b.2);
        }
    }
    0
}

/// The files `assay copies` reads, in jscpd's finder order (before jscpd reverses it). ⚠️ The order decides which
/// side of a copy is `b` and, for a block in three files, which pair is reported: NEVER sort or dedupe differently.
pub(crate) fn copies_files(dir: &Path, paths: &[String], ignore: &[String]) -> Result<Vec<String>, String> {
    if paths.is_empty() {
        return Err("no path given".into());
    }
    if let Some(p) = paths.iter().find(|p| !dir.join(p).exists()) {
        return Err(format!("{p} does not exist"));
    }
    let skip = |name: &str| ignore.iter().any(|p| glob_component(p, name));
    let mut files = Vec::new();
    // fast-glob 3.3.3 (jscpd's finder) runs its STATIC patterns (a file named on the command line) before every
    // folder pattern, each group in the order given.
    let (named, folders): (Vec<&String>, Vec<&String>) = paths.iter().partition(|p| dir.join(p).is_file());
    for p in named.into_iter().chain(folders) {
        walk_copies(&dir.join(p), p, &skip, &mut files);
    }
    let mut seen = std::collections::HashSet::new();
    files.retain(|f| seen.insert(f.clone()));
    Ok(files)
}

pub(crate) fn refuse_copies(why: &str) -> i32 {
    say(&format!("assay copies: REFUSED: {why}"));
    2
}

/// One path component against a pattern where `*` matches any run of characters.
pub(crate) fn glob_component(pat: &str, name: &str) -> bool {
    match pat.split_once('*') {
        None => pat == name,
        Some((head, tail)) => {
            name.len() >= head.len() && name.starts_with(head) && {
                let rest = &name[head.len()..];
                (0..=rest.len()).filter(|&i| rest.is_char_boundary(i)).any(|i| glob_component(tail, &rest[i..]))
            }
        }
    }
}

/// jscpd's reading order (fast-glob): breadth-first, a folder's files before its subfolders' files, names in
/// the order of a Windows drive (compared upper-cased). jscpd then reads the list from its END: when one block is
/// in three files, which pair is reported depends on it, so it is kept identical (the count of the copy gate
/// is the same either way on pairwise copies).
pub(crate) fn walk_copies(full: &Path, rel: &str, skip: &dyn Fn(&str) -> bool, out: &mut Vec<String>) {
    if full.is_file() {
        out.push(rel.replace('\\', "/"));
        return;
    }
    let mut queue = std::collections::VecDeque::from([(full.to_path_buf(), rel.trim_end_matches('/').to_string())]);
    while let Some((d, r)) = queue.pop_front() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        let mut names: Vec<(String, PathBuf)> =
            rd.flatten().map(|e| (e.file_name().to_string_lossy().into_owned(), e.path())).filter(|(n, _)| !skip(n)).collect();
        names.sort_by_key(|(n, _)| n.to_ascii_uppercase());
        for (n, p) in names {
            let child = if r == "." { n.clone() } else { format!("{r}/{n}") };
            if p.is_dir() {
                queue.push_back((p, child));
            } else {
                out.push(child);
            }
        }
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    /// 2026-12-23: a blind mutation said how many hunks, never which. Sabotage: the hunk lines left out.
    #[test]
    fn status_names_every_hunk_a_mutation_could_not_prove() {
        let log = "== build\n   BLIND a.rs:1 x => y (played by: t)\n   UNBUILT b.rs:2 x => y: no line builds\ncompiling BLIND\nMUTATION BLIND: 1 of 2\nEND 1\n";
        let shown: Vec<String> = verdict_lines(log).collect();
        assert_eq!(shown.len(), 4, "{shown:?}");
        assert!(shown[0].contains("a.rs:1") && shown[1].contains("b.rs:2") && shown[3] == "END 1");
    }

    /// Sabotages: an older assay answered as reading everything; an unreadable document answered as an old assay.
    #[test]
    fn a_project_newer_than_the_other_assay_is_told_by_its_exit_code() {
        let p = crate::scratch::Scratch::new("known");
        p.write("assay.conf", "ratio 30\nstep vm\nremote-start 5\n");
        for (doc, code) in [("`ratio` `remote-start`", GREEN), ("`ratio`", RED), ("nothing", REFUSED)] {
            p.write("doc.md", doc);
            assert_eq!(known(&p.0, &["doc.md".into()]), code, "{doc}");
        }
        assert_eq!(known(&p.0, &["absent.md".into()]), REFUSED);
        p.write("doc.md", "`ratio` `remote-start`");
        assert_eq!(known(&p.0, &["doc.md".into(), "doc.md".into()]), REFUSED, "one document at a time");
    }

    /// Sabotage: the refusal's own line left out, `END 2` alone.
    #[test]
    fn a_refused_run_says_why_in_its_status() {
        for why in ["REFUSED: a mutation is already running", "UNKNOWN: q could not be prepared", "ALERT: mutation original missing"] {
            assert_eq!(verdict_lines(&format!("== q\n{why}\nEND 2\n")).collect::<Vec<_>>(), [why, "END 2"]);
        }
    }

    #[test]
    fn the_cause_that_ends_a_verdict_line_is_shown() {
        let cause = format!("MUTATION REFUSED: {}, still running: rustc", "w".repeat(900));
        assert!(verdict_lines(&cause).next().unwrap().ends_with("rustc"), "the cause ends the line");
    }

    /// 2026-12-20: an agent waiting for a proof had no event to wait on and polled. Sabotages: a red run answered green,
    /// a run still alive answered as ended, a dead one as green.
    #[test]
    fn a_wait_ends_with_the_run_and_says_its_own_verdict() {
        let d = std::env::temp_dir().join(format!("assay-wait-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let state = assay_state::State::new(&d).unwrap();
        let log = |t: &str| std::fs::write(state.path(assay_state::name::BENCH_LOG), t).unwrap();
        log("step\nBENCH RED: x\nEND 1\n");
        assert_eq!(ended(&state, Duration::from_secs(8)), (1, vec!["BENCH RED: x".to_string(), "END 1".to_string()]));
        log("step\n");
        assert_eq!(ended(&state, Duration::from_secs(8)).0, UNKNOWN, "dead without a verdict: never green");
        let held = assay_os::lock(&state.path(assay_state::name::BODY_LOCK)).unwrap();
        log("END 0\n");
        let (code, said) = ended(&state, Duration::from_millis(50));
        assert!(code == UNKNOWN && said[0].starts_with("STILL RUNNING"), "{said:?}");
        drop(held);
        assert_eq!(wait_limit(&[]), Some(Duration::from_secs(WAIT_DEFAULT_S)));
        assert_eq!(wait_limit(&["8".into()]), Some(Duration::from_secs(8)));
        assert!(wait_limit(&["x".into()]).is_none() && wait_limit(&["8".into(), "9".into()]).is_none());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// 2026-12-23: `assay start` gave the hand back before its body held the lock; the `assay wait` after it read the
    /// free lock as a dead run (`stack release` stopped twice). Sabotages: the mark not looked at, the old verdict read.
    #[test]
    fn a_run_asked_and_not_begun_is_waited_for_never_called_dead() {
        let d = std::env::temp_dir().join(format!("assay-asked-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let state = assay_state::State::new(&d).unwrap();
        let log = state.path(assay_state::name::BENCH_LOG);
        std::fs::write(&log, "END 0\n").unwrap();
        state.write(assay_state::name::BODY_ASKED, "").unwrap();
        let (code, said) = ended(&state, Duration::from_millis(30));
        assert!(code == UNKNOWN && said[0].contains("has not begun"), "the previous verdict is never this run's: {said:?}");
        let (tx, rx) = std::sync::mpsc::channel();
        let (body, waited) = (assay_state::State::new(&d).unwrap(), &state);
        std::thread::scope(|s| {
            s.spawn(move || {
                rx.recv().unwrap();
                let held = begin(&body, &body.path(assay_state::name::BENCH_LOG)).unwrap().1;
                std::fs::write(body.path(assay_state::name::BENCH_LOG), "BENCH RED: y\nEND 1\n").unwrap();
                drop(held);
            });
            tx.send(()).unwrap();
            assert_eq!(ended(waited, Duration::from_secs(8)).0, 1, "this run's own verdict");
        });
        state.write(assay_state::name::BODY_ASKED, "").unwrap();
        let far = Instant::now() + Duration::from_secs(8);
        assert!(not_begun(&state, far, Duration::from_millis(30)).unwrap().contains("never began"));
        assert!(not_begun(&state, far, Duration::from_millis(30)).is_none(), "said once, its mark is gone");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Sabotages: a stop that never waits for a run about to begin, a status that shows the previous run's END.
    #[test]
    fn a_stop_waits_for_a_run_about_to_begin_and_a_status_never_shows_the_one_before() {
        let d = std::env::temp_dir().join(format!("assay-about-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let state = assay_state::State::new(&d).unwrap();
        let asked = || state.path(assay_state::name::BODY_ASKED).exists();
        state.write(assay_state::name::BODY_ASKED, "").unwrap();
        let_begin(&state, Duration::from_millis(30));
        assert!(!asked(), "lock free: the stop waited for the body, which never came");
        state.write(assay_state::name::BODY_ASKED, "").unwrap();
        let held = assay_os::lock(&state.path(assay_state::name::BODY_LOCK)).unwrap();
        let t = Instant::now();
        let_begin(&state, Duration::from_secs(8));
        assert!(asked() && t.elapsed() < Duration::from_secs(4), "a body that holds its lock is stopped at once");
        drop(held);
        assert!(has_verdict("x\nEND 0\n", false) && !has_verdict("x\nEND 0\n", true) && !has_verdict("x\n", false));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// The real `curl` and the real `git`, on a file of this machine. Sabotages: the content never compared, the part kept.
    #[test]
    fn the_checker_is_fetched_once_and_only_with_its_pinned_content() {
        let d = std::env::temp_dir().join(format!("assay-fetch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("release"), "a release\r\n").unwrap();
        let path = d.join("release").to_string_lossy().replace('\\', "/");
        let url = format!("file:///{}", path.trim_start_matches('/'));
        let state = d.join("state");
        let at = state.to_string_lossy().into_owned();
        let out = std::process::Command::new("git").args(["hash-object", "--no-filters"]).arg(d.join("release")).output().unwrap();
        let blob = String::from_utf8(out.stdout).unwrap().trim().to_string();
        let altered = fetch_jar(Some(&at), &url, "0000").unwrap_err();
        assert!(altered.contains("not the pinned release"), "{altered}");
        assert_eq!(std::fs::read_dir(&state).unwrap().count(), 0, "nothing kept of a refused file");
        assert!(fetch_jar(Some(&at), &format!("{url}-absent"), &blob).unwrap_err().contains("not fetched"));
        let jar = fetch_jar(Some(&at), &url, &blob).unwrap();
        assert_eq!(std::fs::read_to_string(&jar).unwrap(), "a release\r\n");
        assert_eq!(std::fs::read_dir(&state).unwrap().count(), 1, "the jar alone");
        assert!(fetch_jar(None, &url, &blob).is_err());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn gates_reads_each_form_of_its_words_and_refuses_any_other() {
        let w = |s: &[&str]| s.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(gates_ask(&w(&[])), GatesAsk::All);
        assert_eq!(gates_ask(&w(&["--list"])), GatesAsk::List);
        assert_eq!(gates_ask(&w(&["--only", "english"])), GatesAsk::Only("english"));
        assert_eq!(gates_ask(&w(&["--skip", "file-size"])), GatesAsk::Skip("file-size"));
        for bad in [&["--lists"][..], &["--only"], &["--onl", "x"], &["--skip", "x", "y"], &["english"]] {
            assert_eq!(gates_ask(&w(bad)), GatesAsk::Usage, "{bad:?}");
        }
    }
}
