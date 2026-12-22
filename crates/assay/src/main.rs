//! `assay`: the bench. It only assembles the crates; every decision is in a crate with its tests.
//!   assay run [--steps a,b] [--mutate auto|<test>] [--again <step>:<test>,...]   the bench (exit 0 green, 1 red, 2 refused,
//!                                                     3 unknown, 4 quota refusal: C15)
//!   assay start [run options]                         the bench detached, log in the state directory
//!   assay status                                      verdict, reds, ORDER and END of the detached bench
//!   assay stop                                        ends the detached bench and every program it started (C31)
//!   assay background <root> <step>                    plays the background queue (started by `run`;
//!                                                     the root is passed: `plan::detached_args`)
//!   assay flaky-fixed <test> "<cause>"               clears a flaky test with its written cause (C10)
//!   assay each '<command with {}>' <name>...      the runner protocol, the command once per name (a step's run)
//!   assay between <step> <test|->                     the probe read after a test, on stdin: judged, repaired (C28)
//!   assay check                                       reads assay.conf whole, runs nothing
//!   assay init                                        writes assay.conf from the one template (C29)
//! WARNING: the configuration is read WHOLE before anything runs (C17); every exit path goes through
//! `finish` (mutation restored, quota paid, full suite queued, background started, `on-exit` run).

mod agent;
mod init;
#[cfg(test)]
mod old_bench;
mod plan;
mod settings;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use assay_queue::{Memory, Request};
use assay_select::rules::Facts as _;
use assay_select::{Choice, Covered, Crate};
use assay_state::{Outcome, State, Verdict};
use settings::{Kind, Select, Settings, StepSettings};

use plan::{Fate, GREEN, QUOTA, RED, REFUSED, UNKNOWN};

/// Everything one bench works with.
struct Bench {
    root: PathBuf,
    state: State,
    s: Settings,
    tree: String,
    key: String,
    slow: Vec<String>,
    /// C13: overruns beside foreign load (`load-check`): not judged, the bench ends UNKNOWN when nothing else is red.
    load: Vec<String>,
    /// C13: what `load-check` named when the current step started.
    load_start: String,
    /// Steps whose verification was slow: mark not set, measured again next time (C13).
    remeasure: Vec<String>,
    /// Outcomes played by queue steps, charged on exit.
    played: Vec<Outcome>,
    mutation: Option<String>,
    /// The tree BEFORE an automatic mutation: what a proof of it certifies (C14, `mutation-proof`).
    mutation_base: Option<String>,
    queue_step: Option<String>,
    /// The steps of this bench (`ASSAY_STEPS`, space-separated): a command can tell which others run with it.
    steps: String,
    /// C28: every finding line of this bench, recalled before the verdict.
    findings: Vec<String>,
    /// C14: what the steps made of the mutant under play (none yet = nobody saw it).
    fate: Option<Fate>,
    /// C14: the tests that played the mutant under play (`{tests}` of `blind-note`).
    mutant_tests: String,
    /// C11: the kernel lock held while `front` exists (released on exit or death): what the queue reads.
    front_lock: Option<assay_os::Lock>,
    /// C14: what every command sees while mutants play in the bench's copy (`mutate-env`, the copy's own index).
    copy_env: Vec<(String, String)>,
    /// C1 `--again`: `(step, test)` replayed on this pass whatever changed (`plan::again_of`).
    again: Vec<(String, String)>,
    /// C13: this bench's slot among the machine's live benches (`join_machine`); None in unit tests and when no
    /// slot could be taken (said).
    machine: Option<assay_os::MachineBench>,
}

impl Bench {
    /// The ONE way to build a bench: every field starts empty, the run fills it (a literal per command drifted).
    fn new(root: PathBuf, state: State, s: Settings) -> Bench {
        Bench { root, state, s, tree: String::new(), key: String::new(), slow: vec![], load: vec![], load_start: String::new(), remeasure: vec![], played: vec![], mutation: None, mutation_base: None, queue_step: None, steps: String::new(), findings: vec![], fate: None, mutant_tests: String::new(), front_lock: None, copy_env: vec![], again: vec![], machine: None }
    }
}

/// One report line. A reader that closed early (`assay gates | head`) is not an error of the bench: the write
/// failure is dropped (println! panicked on the broken pipe), the exit code stays the verdict.
fn say(t: &str) {
    use std::io::Write as _;
    // Under test, through the captured `println!`: a raw stdout write escaped the capture and a unit test's
    // « SLOW » landed in a real bench's log as an alarm (2026-12-11). Outside tests, a closed pipe never panics.
    if cfg!(test) {
        println!("{t}");
        return;
    }
    let _ = writeln!(std::io::stdout(), "{t}");
}

fn shell(b: &Bench, line: &str, limit_ms: u64) -> Result<assay_os::Ran, String> {
    shell_with(b, line, limit_ms, vec![])
}

/// A queue step's runner: it also sees `ASSAY_LANES`, how many tests it plays at once (assay.conf `lanes`, THE one
/// source: the plan counts wall time on it, C4). WARNING: every queue run goes through here (foreground, contagion
/// replay, background queue), never `shell` alone: a runner told nothing would play one at a time, planned for N.
/// A queue step's call: bounded by `remote-limit` when it leaves (`remote` = the template it went through), by the
/// step's `limit` here (C36, `plan::call_limit`).
fn shell_queue(b: &Bench, st: &StepSettings, line: &str, remote: Option<&str>) -> Result<assay_os::Ran, String> {
    shell_with(b, line, plan::call_limit(remote, st.limit_ms, st.remote_limit_ms), vec![("ASSAY_LANES".to_string(), st.lanes.to_string())])
}

/// Every project command sees the bench's tree, state folder and steps; a selector also sees its base.
fn shell_with(b: &Bench, line: &str, limit_ms: u64, mut env: Vec<(String, String)>) -> Result<assay_os::Ran, String> {
    env.extend([
        ("ASSAY_TREE".to_string(), b.tree.clone()),
        ("ASSAY_STATE".to_string(), b.state.dir().join("").display().to_string()),
        ("ASSAY_STEPS".to_string(), b.steps.clone()),
    ]);
    env.extend(b.copy_env.iter().cloned());
    // C14: during a mutation every project command (the selector first) knows the broken file.
    env.extend(plan::mutation_env(b.mutation.as_deref()));
    assay_os::run(&b.s.shell, line, &b.root, &env, Duration::from_millis(limit_ms))
}

fn load(dir: &Path) -> Result<(PathBuf, State, Settings), String> {
    let root = PathBuf::from(assay_git::toplevel(dir)?);
    let text = std::fs::read_to_string(root.join("assay.conf")).map_err(|e| format!("REFUSED: assay.conf unreadable at the repository root ({e})"))?;
    let s = settings::read(&assay_config::parse(&text)?)?;
    // Rebuilt from its components: git prints `/`, the OS joins with its own separator; one spelling.
    let common: PathBuf = Path::new(&assay_git::common_dir(&root)?).components().collect();
    let state = State::new(common.join("assay")).map_err(|e| e.to_string())?;
    // C13: a raised budget is refused without its new Pareto proof, BEFORE any test (C17).
    let steps: Vec<(&str, u64, Option<&str>)> = s.steps.iter().map(|st| (st.name.as_str(), st.budget_ms, st.budget_revised.as_deref())).collect();
    {
        // spec/Memory.tla: every assay process reads and rewrites `budgets` here, under state.lock.
        let _held = assay_os::lock(&state.path(assay_state::name::STATE_LOCK))?;
        if let Some(budgets) = plan::budgets_after(&state.lines(assay_state::name::BUDGETS), &steps)? {
            state.write_lines(assay_state::name::BUDGETS, &budgets).map_err(|e| e.to_string())?;
        }
    }
    Ok((root, state, s))
}

fn neutral(s: &Settings) -> impl Fn(&str) -> bool + '_ {
    move |p: &str| s.neutral.iter().any(|m| assay_select::matches(m, p))
}

fn measure(b: &mut Bench) -> Result<(), String> {
    b.tree = assay_git::tree(&b.root, &assay_git::throwaway_index(&b.state.dir().join("")))?;
    let files = assay_git::files(&b.root, &b.tree)?;
    b.key = assay_git::code_key(&files, &neutral(&b.s));
    Ok(())
}

fn memory(st: &State) -> Memory {
    Memory {
        durations: st.lines(assay_state::name::DURATIONS),
        queued: st.lines(assay_state::name::QUEUED),
        queued_red: st.lines(assay_state::name::QUEUED_RED),
        red_keys: st.lines(assay_state::name::RED_KEYS),
        flaky: st.lines(assay_state::name::FLAKY),
    }
}

/// C4, C10, C30 (spec/Memory.tla): THE read-change-write of the bench's memory. `state.lock` is held from the read
/// to the write, so another process's write (the queue recording a red, the bench re-queuing, `flaky-fixed`) is
/// never written away. NEVER call `save` anywhere else (test `the_memory_is_rewritten_only_under_the_state_lock`),
/// ni lancer une commande ou appeler `write_results`/`write_test_marks` dans `change` : one state lock per
/// process, a second flock of the same process waits for ever on Linux.
fn with_memory<T>(st: &State, change: impl FnOnce(&mut Memory) -> T) -> Result<T, String> {
    let _held = assay_os::lock(&st.path(assay_state::name::STATE_LOCK))?;
    let mut m = memory(st);
    let out = change(&mut m);
    save(st, &m)?;
    Ok(out)
}

fn save(st: &State, m: &Memory) -> Result<(), String> {
    let w = |n: assay_state::Name, v: &[String]| st.write_lines(n, v).map_err(|e| e.to_string());
    w(assay_state::name::DURATIONS, &m.durations)?;
    w(assay_state::name::QUEUED, &m.queued)?;
    w(assay_state::name::QUEUED_RED, &m.queued_red)?;
    w(assay_state::name::RED_KEYS, &m.red_keys)?;
    // A repaired test that left the reds forgets its repair: red again later, it earns a new one (C9).
    let repaired: Vec<String> = st.lines(assay_state::name::REPAIRED).into_iter().filter(|t| m.queued_red.contains(t)).collect();
    w(assay_state::name::REPAIRED, &repaired)?;
    w(assay_state::name::FLAKY, &m.flaky)
}

/// A red was recorded: its code key, and the commit its fix must come after (the proof of C9 is searched
/// in the commits since this one).
fn mark_red(st: &State, root: &std::path::Path, key: &str) -> std::io::Result<()> {
    st.write(assay_state::name::RED_KEY, key)?;
    match assay_git::head(root) {
        Ok(h) => st.write(assay_state::name::RED_COMMIT, &h),
        Err(_) => Ok(()),
    }
}

fn date() -> String {
    assay_os::now().to_string()
}

/// Paths changed from `base` (a step's last green, or the tree before a mutation); `None` = everything
/// (no mark, unknown mark).
fn changed(b: &Bench, base: Option<&str>) -> Option<Vec<String>> {
    assay_git::changed(&b.root, base?, &b.tree)
}

/// The test files of a step, with their header.
fn covered(b: &Bench, st: &StepSettings) -> Result<Vec<(Covered, Option<u64>)>, String> {
    let files = assay_git::files(&b.root, &b.tree)?;
    let (picked, ids): (Vec<String>, Vec<String>) = files.into_iter().filter(|(p, _)| st.tests.iter().any(|t| assay_select::matches(t, p))).unzip();
    // One read for every header, by object id (`show_objects`): never one git process per test file, never a
    // `<tree>:<path>` name that walks the tree again for each.
    let texts = assay_git::show_objects(&b.root, &ids)?;
    let mut out = Vec::new();
    for (p, text) in picked.iter().zip(texts) {
        let name = Path::new(p).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let ceiling = if st.ceiling_tag.is_empty() { None } else { assay_select::header_seconds(&text, &st.ceiling_tag) };
        out.push((Covered { name, file: p.clone(), covers: assay_select::header_words(&text, &st.covers_tag) }, ceiling));
    }
    Ok(out)
}

/// The tests a queue step knows: its test files (`select covers`/`command`) or its crates (`select
/// crates`: one crate = one test, named after its package; a crate has no header, so its ceiling is
/// the step's).
fn universe(b: &Bench, st: &StepSettings) -> Result<Vec<(Covered, Option<u64>)>, String> {
    if !matches!(st.select, Select::Crates) {
        return covered(b, st);
    }
    Ok(crates(b, st)?
        .into_iter()
        .map(|c| (Covered { file: format!("{}/Cargo.toml", c.dir), name: c.name, covers: vec![] }, None))
        .collect())
}

fn crates(b: &Bench, st: &StepSettings) -> Result<Vec<Crate>, String> {
    let files = assay_git::files(&b.root, &b.tree)?;
    let (picked, ids): (Vec<String>, Vec<String>) = files.into_iter().filter(|(p, _)| st.manifests.iter().any(|m| assay_select::matches(m, p))).unzip();
    let texts = assay_git::show_objects(&b.root, &ids)?;
    Ok(picked
        .iter()
        .zip(texts)
        .map(|(p, text)| assay_select::read_manifest(p.rsplit_once('/').map(|(d, _)| d).unwrap_or(""), &text))
        .collect())
}

/// Selection of a step from these changed paths (`None` = everything changed).
/// The tests a step replays for the changes from `base`; a selector command reads the changed paths on
/// its input and the base in `ASSAY_BASE`.
/// Refusal of a failed selector, never mute: it names the cause (time limit or exit code), the time taken and the
/// selector's own output (an empty output said as such).
/// Why a command did not end green, in ONE place (every red of the bench says it the same way): the time limit, an
/// exit code, or no code at all = stopped from outside (a signal: a memory ceiling, a cut, a kill), never "code None".
fn cause_of(r: &assay_os::Ran, limit_ms: u64) -> String {
    match (r.timed_out, r.code) {
        (true, _) => format!("time limit {limit_ms} ms reached"),
        (false, Some(c)) => format!("exit code {c}"),
        (false, None) => "stopped from outside, no exit code (a signal: memory ceiling, cut or kill)".to_string(),
    }
}

fn selector_refusal(step: &str, r: &assay_os::Ran, limit_ms: u64) -> String {
    let cause = cause_of(r, limit_ms);
    let output = if r.output.trim().is_empty() { "(no output)" } else { r.output.trim_end() };
    format!("REFUSED: selector of step {step} failed: {cause} after {} ms:\n{output}", r.millis)
}

fn select(b: &Bench, st: &StepSettings, base: Option<&str>) -> Result<Choice, String> {
    let Some(paths) = changed(b, base) else { return Ok(Choice::All) };
    select_paths(b, st, paths, base)
}

/// The step's selector on given paths: a bench pass (paths from git) and `assay select` (paths on stdin) share it.
fn select_paths(b: &Bench, st: &StepSettings, paths: Vec<String>, base: Option<&str>) -> Result<Choice, String> {
    match &st.select {
        Select::Always => Ok(Choice::All),
        Select::Covers => Ok(assay_select::by_coverage(&paths, &covered(b, st)?.into_iter().map(|c| c.0).collect::<Vec<_>>(), &st.all_if, &st.no_effect, &st.all_word)),
        Select::Crates => Ok(assay_select::by_crates(&paths, &crates(b, st)?, &st.no_effect)),
        Select::Command(line) => {
            let input = b.state.path(assay_state::name::CHANGED_TMP);
            std::fs::write(&input, plan::selector_input(&paths)).map_err(|e| e.to_string())?;
            let env = vec![("ASSAY_BASE".to_string(), base.unwrap_or_default().to_string())];
            let r = shell_with(b, &format!("{line} < \"{}\"", input.display()), st.limit_ms, env)?;
            if !r.ok() {
                return Err(selector_refusal(&st.name, &r, st.limit_ms));
            }
            Ok(assay_select::by_command(&r.output, &st.all_word))
        }
        Select::Rules(file) => by_rules(b, st, file, &paths, base),
    }
}

/// C34: the step's rules file, read from the bench's tree, decided by `assay_select::rules` (pure); this glue only
/// reads what a rule asks (texts in one batch, diffs, the project's coverage and freshness commands).
fn by_rules(b: &Bench, st: &StepSettings, file: &str, paths: &[String], base: Option<&str>) -> Result<Choice, String> {
    let (r, facts, units, owner) = rules_ready(b, st, file, base)?;
    Ok(assay_select::rules::decide(&r, &units, paths, &st.all_word, owner.as_deref(), &facts))
}

type Ready<'a> = (assay_select::rules::Rules, TreeFacts<'a>, std::collections::BTreeSet<String>, Option<String>);

/// What every case of a rules step shares: the rules, the tree's files, the units, the mutated file's owner.
fn rules_ready<'a>(b: &'a Bench, st: &'a StepSettings, file: &str, base: Option<&'a str>) -> Result<Ready<'a>, String> {
    use assay_select::rules;
    let r = rules::parse_rules(&assay_git::show(&b.root, &b.tree, file).map_err(|e| format!("REFUSED: rules file {file} not read ({e})"))?)?;
    let files = assay_git::files(&b.root, &b.tree)?;
    let ids = files.iter().cloned().collect();
    let facts = TreeFacts { b, st, base, files, ids, coverage: r.coverage.clone(), check: r.fresh.as_ref().map(|f| f.1.clone()), tests: Default::default() };
    let units = match &r.units_from {
        Some((pre, suf, from)) => {
            let texts = facts.texts(from).ok_or_else(|| format!("REFUSED: rules file {file}: the unit files {from:?} not read"))?;
            rules::units_in(&texts.into_iter().flatten().collect::<Vec<_>>(), pre, suf, &r.not_units)
        }
        None => Default::default(),
    };
    let mutated = plan::mutation_env(b.mutation.as_deref()).map(|(_, f)| f);
    let owner = match (&r.owner_format, mutated) {
        (Some(_), Some(f)) => {
            let manifests: Vec<String> = facts.files.iter().map(|x| x.0.clone()).filter(|p| rules::is_manifest(p)).collect();
            let texts = facts.texts(&manifests).ok_or("REFUSED: the Cargo manifests not read")?;
            let pairs: Vec<(String, String)> = manifests.iter().zip(texts).map(|(p, t)| (p.rsplit_once('/').map(|x| x.0).unwrap_or("").to_string(), t.unwrap_or_default())).collect();
            rules::owner(&f, &pairs, &|p| facts.ids.contains_key(p), &|p| facts.texts(&[p.to_string()]).and_then(|mut v| v.pop()).flatten().unwrap_or_default())
        }
        _ => None,
    };
    Ok((r, facts, units, owner))
}

struct TreeFacts<'a> {
    b: &'a Bench,
    st: &'a StepSettings,
    base: Option<&'a str>,
    files: Vec<(String, String)>,
    /// Path ⇒ object id: one lookup per asked text, never a scan of the tree.
    ids: std::collections::BTreeMap<String, String>,
    coverage: Option<String>,
    check: Option<String>,
    /// The step's tests, read once (headers of every test file) and only if a rule asks.
    tests: std::cell::OnceCell<Option<Vec<(String, Vec<String>, String)>>>,
}

impl TreeFacts<'_> {
    fn command(&self, line: &str) -> Option<String> {
        let line = line.replace("{root}", &self.b.root.display().to_string()).replace("{tree}", &self.b.tree);
        let env = vec![("ASSAY_BASE".to_string(), self.base.unwrap_or_default().to_string())];
        shell_with(self.b, &line, self.st.limit_ms, env).ok().filter(|r| r.ok()).map(|r| r.output)
    }
}

impl assay_select::rules::Facts for TreeFacts<'_> {
    fn coverage(&self) -> Option<String> {
        // Outside a pass (`assay select`: no base) the project's coverage command never runs: it reads the state a
        // pass owns, and a query must not write it. `None` = everything, like a selector given no tree.
        self.base.filter(|b| !b.is_empty())?;
        self.command(self.coverage.as_deref()?)
    }
    fn texts(&self, paths: &[String]) -> Option<Vec<Option<String>>> {
        let ids: Vec<Option<&String>> = paths.iter().map(|p| self.ids.get(p)).collect();
        let found: Vec<String> = ids.iter().flatten().map(|s| s.to_string()).collect();
        let mut texts = assay_git::show_objects(&self.b.root, &found).ok()?.into_iter();
        Some(ids.iter().map(|i| i.and_then(|_| texts.next())).collect())
    }
    fn hunks(&self, path: &str) -> Option<Vec<(usize, usize)>> {
        assay_git::hunks(&self.b.root, self.base.filter(|x| !x.is_empty())?, &self.b.tree, path).ok()
    }
    fn files(&self) -> Vec<String> {
        self.files.iter().map(|f| f.0.clone()).collect()
    }
    fn tests(&self) -> Option<Vec<(String, Vec<String>, String)>> {
        self.tests.get_or_init(|| covered(self.b, self.st).ok().map(|v| v.into_iter().map(|(c, _)| (c.name, c.covers, c.file)).collect())).clone()
    }
    fn steps(&self) -> Vec<String> {
        self.b.steps.split_whitespace().map(str::to_string).collect()
    }
    fn fresh(&self) -> bool {
        self.check.as_deref().is_some_and(|c| self.command(c).is_some())
    }
}

/// `assay select <step>`: the step's choice for the paths given on stdin (a pre-commit asks it of its staged paths),
/// one line: the names, or the all-word. The bench's own selector, never a copy kept by the project (C3).
fn select_cmd(dir: &Path, sa: &plan::SelectArgs) -> i32 {
    let mut input = String::new();
    if let Err(e) = std::io::Read::read_to_string(&mut std::io::stdin(), &mut input) {
        say(&format!("REFUSED: changed paths not read ({e})"));
        return REFUSED;
    }
    match select_on(dir, sa, &input) {
        Ok(line) => {
            say(&line);
            GREEN
        }
        Err(e) => {
            say(&e);
            REFUSED
        }
    }
}

/// The line `assay select` prints. WARNING: the selector reads test headers and manifests IN A TREE: the one given
/// (`--tree`: a check that reads HEAD only, 2.2 s saved per call in a mirror whose index caches nothing), else the
/// folder's tree, measured first (`measure`); an empty tree made every selection fail at `git ls-tree` (2026-12-21,
/// the pre-commit of a project refused every commit).
fn select_on(dir: &Path, sa: &plan::SelectArgs, input: &str) -> Result<String, String> {
    let (root, state, s) = load(dir)?;
    let st = s.step(sa.step).cloned().ok_or_else(|| format!("REFUSED: unknown step {}", sa.step))?;
    let mut b = Bench::new(root, state, s);
    b.mutation = sa.mutated.map(str::to_string);
    let each = sa.each;
    match sa.tree {
        Some(t) => b.tree = t.to_string(),
        None => measure(&mut b)?,
    }
    if !each {
        return Ok(assay_select::choice_line(&select_paths(&b, &st, assay_select::paths_of(input), None)?, &st.all_word));
    }
    let cases = plan::cases_of(input);
    let lines: Vec<String> = match &st.select {
        // The rules and the tree read ONCE for every case.
        Select::Rules(file) => {
            let (r, facts, units, owner) = rules_ready(&b, &st, file, None)?;
            cases.iter().map(|c| assay_select::choice_line(&assay_select::rules::decide(&r, &units, c, &st.all_word, owner.as_deref(), &facts), &st.all_word)).collect()
        }
        _ => cases.into_iter().map(|c| select_paths(&b, &st, c, None).map(|x| assay_select::choice_line(&x, &st.all_word))).collect::<Result<_, _>>()?,
    };
    Ok(lines.join("\n"))
}

fn names_of(tests: &[(Covered, Option<u64>)]) -> Vec<String> {
    tests.iter().map(|(c, _)| c.name.clone()).collect()
}

/// C1 `marks test`: the tests whose OWN last green saw a change they can see (the step's selector, run once per
/// distinct base, never once per test), plus the tests never green. Decision: `assay_select::groups_by_base` and
/// `chosen_in_group` (pure, tested); here only the selector calls.
fn per_test_selection(b: &Bench, st: &StepSettings, tests: &[String], step_mark: Option<&str>) -> Result<Vec<String>, String> {
    let marks = assay_select::marks_of(&b.state.read(assay_state::name::TEST_MARKS).unwrap_or_default(), &st.name);
    let groups = assay_select::groups_by_base(tests, &marks, step_mark);
    let (mut out, open) = assay_select::bounded_groups(groups, &b.tree, st.marks_bases);
    let calls = open.len();
    for (base, members) in open {
        let choice = select(b, st, Some(&base))?;
        out.extend(assay_select::chosen_in_group(&members, &choice));
    }
    say(&format!("selection (marks test): {} of {} tests, {calls} selector call(s)", out.len(), tests.len()));
    Ok(out)
}

/// C1 `marks test`: the tests in `now_green` take this tree as their own last green, those in `now_red` lose
/// theirs (state `test-marks`).
fn write_test_marks(b: &Bench, st: &StepSettings, tests: &[String], now_green: &[String], now_red: &[String]) -> Result<(), String> {
    if !st.per_test_marks {
        return Ok(());
    }
    // spec/Memory.tla: read and written under state.lock, never inside `with_memory`.
    let _held = assay_os::lock(&b.state.path(assay_state::name::STATE_LOCK))?;
    let text = b.state.read(assay_state::name::TEST_MARKS).unwrap_or_default();
    let after = assay_select::marks_after(&text, &st.name, tests, now_green, now_red, &b.tree);
    b.state.write(assay_state::name::TEST_MARKS, after.trim_end()).map_err(|e| e.to_string())
}

/// C30: every verdict joins the result store under the tree it judged, foreground and background through THIS
/// function only (one write door). A bench without a tree records nothing: a result is never keyed on nothing.
fn write_results(b: &Bench, step: &str, outcomes: &[Outcome]) -> Result<(), String> {
    let played: Vec<(String, &'static str, u64)> = outcomes
        .iter()
        .map(|o| (o.test.clone(), match o.verdict { Verdict::Green => "green", Verdict::Red => "red", Verdict::Unknown => "unknown" }, o.millis))
        .collect();
    // spec/Memory.tla: the foreground and the queue both write here; read and written under state.lock.
    let _held = assay_os::lock(&b.state.path(assay_state::name::STATE_LOCK))?;
    let text = b.state.read(assay_state::name::RESULTS).unwrap_or_default();
    let after = assay_select::results_after(&text, step, &played, &b.tree);
    b.state.write(assay_state::name::RESULTS, after.trim_end()).map_err(|e| e.to_string())
}

/// C30 `assay result <step> <test> --tree <tree>`: the verdict of that test ON that tree (`green 812`, exit 0), or
/// « not played on <tree> » (exit UNKNOWN). The tree is REQUIRED: a reader never gets « the last one », whatever it was.
fn result(dir: &Path, a: &[String]) -> i32 {
    let Some((step, test, tree)) = plan::result_args(a) else {
        say("usage: assay result <step> <test> --tree <tree>");
        return REFUSED;
    };
    let state = match assay_git::toplevel(dir).and_then(|r| {
        let common: PathBuf = Path::new(&assay_git::common_dir(Path::new(&r))?).components().collect();
        assay_state::State::new(common.join("assay")).map_err(|e| e.to_string())
    }) {
        Ok(s) => s,
        Err(e) => {
            say(&format!("REFUSED: no bench state here ({e})"));
            return REFUSED;
        }
    };
    match assay_select::result_of(&state.read(assay_state::name::RESULTS).unwrap_or_default(), step, test, tree) {
        Some(v) => {
            say(&v);
            GREEN
        }
        None => {
            say(&format!("not played on {tree}"));
            UNKNOWN
        }
    }
}

/// C13: a bench takes its slot among the machine's live benches once (`assay_os::join_machine`), so that every
/// other bench sees it as load. Paid on 2026-12-22: admit's bench ended RED « SLOW » while three other benches
/// played beside it and no `load-check` could know them. No slot = said, the bench runs on, unseen.
fn join_machine(b: &mut Bench) {
    if b.machine.is_some() {
        return;
    }
    let Some(dir) = assay_os::user_state_dir() else { return say("load: no user state folder, this bench is not registered on the machine") };
    let name = b.root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    match assay_os::join_machine(&dir.join("benches"), &name) {
        Ok(m) => b.machine = Some(m),
        Err(e) => say(&format!("load: this bench is not registered on the machine ({e})")),
    }
}

/// C13: what is load now: every OTHER live assay bench of the machine, then what the project's `load-check` names
/// (empty without the setting). A check that cannot run excuses nothing: said, and the overrun stays SLOW.
fn load_now(b: &Bench) -> String {
    let mut load: String = b.machine.as_ref().map(|m| m.others()).unwrap_or_default().iter().map(|o| format!("{o}\n")).collect();
    load.push_str(&project_load(b));
    load
}

fn project_load(b: &Bench) -> String {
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
fn foreground_overrun(b: &mut Bench, step: &str, code: i32, ms: u64, allowed_ms: u64, over: &str) {
    if code != GREEN {
        return;
    }
    if let Some(label) = hold(b, step, "foreground", ms, allowed_ms).label() {
        say(&format!("{label}: {step} foreground, over their estimate: {}", if over.is_empty() { "none (the plan itself took longer)" } else { over }));
        b.remeasure.push(step.to_string());
    }
}

/// Budget held or ALARM (C13): the bench goes on and ends RED. Beside foreign load named by `load-check` (at the
/// step's start or now), the overrun is LOAD: not judged, mark not set, the bench ends UNKNOWN.
fn hold(b: &mut Bench, step: &str, what: &str, ms: u64, budget: u64) -> plan::Budget {
    if ms <= budget {
        return plan::Budget::Held;
    }
    let beside = plan::load_beside(&b.load_start, &load_now(b));
    if !beside.is_empty() {
        say(&format!("LOAD: {step} {what} ({ms} ms, budget {budget} ms) beside {}: not judged, measured again next time", beside.join(", ")));
        b.load.push(format!("{step} {what} ({ms} ms for {budget}) beside {}", beside.join(", ")));
        return plan::Budget::Load;
    }
    say(&format!("SLOW: {step} {what} ({ms} ms, budget {budget} ms): the bench ends RED, it goes on"));
    b.slow.push(format!("{step} {what} ({ms} ms for {budget})"));
    plan::Budget::Slow
}

use plan::red_lines;

/// C14: a mutant seen red. Its proof is written by `mutate_all` once EVERY hunk is judged, never here.
fn seen_red(b: &mut Bench) -> Result<(), String> {
    b.fate = Some(Fate::Killed);
    Ok(())
}

fn batch(b: &mut Bench, st: &StepSettings, base: Option<String>) -> Result<Option<i32>, String> {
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
    let line = plan::remote_line(st.remote.as_deref(), &plan::command_line(&st.run, names.as_deref(), &st.test_arg, &st.all_args));
    let start = Instant::now();
    let r = shell(b, &line, plan::call_limit(st.remote.as_deref(), st.limit_ms, st.remote_limit_ms))?;
    let ms = start.elapsed().as_millis() as u64;
    let n = st.count_word.as_ref().map(|w| plan::counted(&r.output, w));
    say(&format!("{}({ms} ms)", n.map(|n| format!("{n} tests run ")).unwrap_or_default()));
    if b.mutation.is_some() {
        if r.code != Some(0) && st.red_word.as_ref().is_some_and(|w| r.output.contains(w.as_str())) {
            say(&format!("\nMUTATION SEEN RED by step {} ({}): code put back on exit", st.name, b.mutation.clone().unwrap_or_default()));
            seen_red(b)?;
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
    let held = hold(b, &st.name, &which, ms, budget);
    // A slow batch step names its parts too (18/12/2026: only prepare steps did, a profile 1.2 s over said none).
    if let Some(w) = plan::slow_said(held, &st.name, &r.output) {
        say(&w);
    }
    if !held.held() {
        b.remeasure.push(st.name.clone());
    } else {
        b.state.write(assay_state::Name::step(&st.name)?, &b.tree).map_err(|e| e.to_string())?;
    }
    Ok(None)
}

/// The step exited with its declared « target unreachable » code (`plan::exit_of`, every step kind): said, unknown.
fn unreachable(st: &StepSettings, r: &assay_os::Ran) -> bool {
    if plan::exit_of(r.code, r.timed_out, st.unknown_code) != plan::Exit::Unknown {
        return false;
    }
    say(&red_lines(&r.output, None));
    say(&format!("UNKNOWN: {} could not reach its target (code {:?}); nothing played", st.name, r.code));
    true
}

fn prepare(b: &mut Bench, st: &StepSettings) -> Result<Option<i32>, String> {
    let fp = shell(b, st.fingerprint.as_deref().unwrap_or(""), st.limit_ms)?;
    if fp.code != Some(0) {
        say(&fp.output);
        return Err(format!("REFUSED: fingerprint of step {} failed", st.name));
    }
    let fp = fp.output.trim().to_string();
    if b.state.read(assay_state::Name::step(&st.name)?).as_deref() == Some(fp.as_str()) {
        return Ok(None);
    }
    let start = Instant::now();
    let r = shell(b, &plan::remote_line(st.remote.as_deref(), &st.run), plan::call_limit(st.remote.as_deref(), st.limit_ms, st.remote_limit_ms))?;
    let ms = start.elapsed().as_millis() as u64;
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

/// What the queue step plays in the foreground.
enum Front {
    Normal,
    Repair,
    Named(String),
    Auto(String),
}

fn queue(b: &mut Bench, st: &StepSettings, front_kind: &Front) -> Result<Option<i32>, String> {
    let tests = universe(b, st)?;
    let exists = |t: &str| tests.iter().any(|(c, _)| c.name == t);
    // C28: an exception naming a test this step does not have is DEAD (it would silence the next one to take the name).
    let dead = b.s.findings.dead_allows(&exists);
    if !dead.is_empty() {
        return Err(format!("REFUSED: findings-allow names tests step {} does not have (dead exceptions): {}", st.name, dead.join(", ")));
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
        _ if st.per_test_marks => per_test_selection(b, st, &names_of(&tests), mark.as_deref())?,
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
    if snapshot.nothing_to_replay(&selection) {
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
    b.queue_step = Some(st.name.clone());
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
            let measured = |t: &str| mem.measured(t);
            let ceiling = |t: &str| tests.iter().find(|(c, _)| c.name == t).and_then(|(_, c)| *c).unwrap_or(st.ceiling_ms);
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
            mem.queued = back;
            front
        }
    };
    (front, allowed_ms, mem.queued.len())
    })?;
    say(&format!("foreground: {}", front.join(" ")));
    if waiting > 0 {
        say(&format!("background queue: {waiting} tests (played detached, one at a time; a red replays first next bench)"));
    }
    let line = plan::remote_line(st.remote.as_deref(), &plan::command_line(&st.run, Some(&front), &st.test_arg, &st.all_args));
    b.state.write(assay_state::name::LAST_RUN, &date()).map_err(|e| e.to_string())?;
    let start = Instant::now();
    let r = shell_queue(b, st, &line, st.remote.as_deref())?;
    let ms = start.elapsed().as_millis() as u64;
    print!("{}", r.output);
    // C28: the findings `assay between` said during the run, recalled before the verdict.
    b.findings.extend(assay_findings::lines(&r.output));
    let mut code = match plan::exit_of(r.code, r.timed_out, st.unknown_code) {
        plan::Exit::Green => GREEN,
        plan::Exit::Unknown => UNKNOWN,
        plan::Exit::Red => RED,
    };
    say(&format!("tests played ({ms} ms)"));
    let (outcomes, refused) = if matches!(front_kind, Front::Auto(_) | Front::Named(_)) { (plan::outcomes(&r.output), false) } else { judge_run(b, st, plan::outcomes(&r.output))? };
    if refused && code == GREEN {
        say(&format!("BENCH RED: a finding of step {} refuses it (above)", st.name));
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
                    say(&format!("MUTATION SEEN RED ({m}, played by {})", front.join(" ")));
                    seen_red(b)?;
                    return Ok(Some(GREEN));
                }
                Fate::Survived => {
                    b.fate = Some(Fate::Survived);
                    b.mutant_tests = front.join(" ");
                    say(&format!("MUTATION BLIND ({m}, code {code}, played by {})", b.mutant_tests));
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
            let start = Instant::now();
            let log = b.state.path(assay_state::name::PLAYED_TMP);
            std::fs::write(&log, &r.output).map_err(|e| e.to_string())?;
            let a = shell(b, &format!("{after} < \"{}\"", log.display()), st.limit_ms)?;
            if a.code != Some(0) {
                say(&a.output);
                say(&format!("BENCH RED: {} after-step ({after})", st.name));
                return Ok(Some(RED));
            }
            let ams = start.elapsed().as_millis() as u64;
            if !hold(b, &st.name, "after", ams, st.after_budget_ms).held() {
                b.remeasure.push(st.name.clone());
            }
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

/// C28: every finding of this bench, said ONCE before the verdict, whatever the verdict.
fn recall_findings(b: &Bench) {
    if !b.findings.is_empty() {
        say(&format!("FINDINGS ({}): what tests did beyond their verdict (C28)", b.findings.len()));
        for f in &b.findings {
            say(&format!("   {}", f.trim_start_matches(assay_findings::PREFIX)));
        }
    }
}

fn order(b: &Bench) {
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

fn report(b: &Bench) {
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
fn finish(b: &mut Bench, code: i32) -> i32 {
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
            if let Some(st) = b.s.step(&step).cloned() {
                if let Ok(all) = universe(b, &st) {
                    let _ = with_memory(&b.state, |m| {
                        for (c, _) in all {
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

fn exe() -> Result<PathBuf, String> {
    std::env::current_exe().map_err(|e| e.to_string())
}

fn background_start(b: &Bench, step: &str) -> Result<(), String> {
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
    let args = plan::detached_args("background", &root, &[step.to_string()]);
    if b.s.detach.first().map(String::as_str) == Some("native") {
        assay_os::detach(&me, &args, &b.root, &b.state.path(assay_state::name::BACKGROUND_LOG))?;
    } else {
        let r = shell(b, &plan::detached_line(&b.s.detach, &me.display().to_string(), &args), 60_000)?;
        if r.code != Some(0) {
            return Err(format!("BACKGROUND NOT STARTED (code {:?}): {} tests wait in the queue until the next bench. {}", r.code, b.state.lines(assay_state::name::QUEUED).len(), r.output.trim()));
        }
    }
    Ok(())
}

/// C11: a background run that only WAITS to switch the hardware off keeps the detached slot (one unit
/// name), so the new queue could not start (paid 2026-12-05: 71 tests stalled 10 min, start refused in
/// silence). Ended here ONLY on proof: its kernel lock is held, and the PID was written under it.
fn end_idle(state: &assay_state::State) {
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
fn remove_stale_front(state: &assay_state::State) -> bool {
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
fn front_holder(state: &assay_state::State) -> Option<bool> {
    assay_os::held(&state.path(assay_state::name::FRONT_LOCK))
}

fn run(dir: &Path, args: &[String]) -> i32 {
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

fn bench(b: &mut Bench, chosen: &[StepSettings], mutate: Option<String>) -> Result<i32, String> {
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
fn mutate_all(b: &mut Bench, chosen: &[&StepSettings]) -> Result<i32, String> {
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
fn mutate_in_copy(b: &mut Bench, chosen: &[&StepSettings], base: Option<String>, p: assay_mutate::Plan, before: &str, live: &Path) -> Result<i32, String> {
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
        b.mutation = Some(format!("{file}: unmutated baseline"));
        b.mutation_base = Some(before.clone());
        b.fate = None;
        b.mutant_tests.clear();
        play(b, chosen, &Front::Auto(before.clone()))?;
        if let Some(refusal) = plan::baseline_refusal(&file, b.fate) {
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

/// The steps of one bench (or of one mutant, `front`), in order; the first verdict ends it.
fn play(b: &mut Bench, chosen: &[&StepSettings], front: &Front) -> Result<i32, String> {
    report(b);
    join_machine(b);
    // A queue with nothing to play (no selection, nothing queued, no background red) needs no preparation:
    // deployments are skipped, the queue says "nothing to replay" and sets its mark (never a deployment for nothing).
    let kinds: Vec<&Kind> = chosen.iter().map(|s| &s.kind).collect();
    let idle = match (front, plan::queue_at(&kinds).map(|i| chosen[i])) {
        (Front::Normal, Some(q)) => {
            let m = memory(&b.state);
            m.queued.is_empty() && m.queued_red.is_empty() && matches!(select(b, q, b.state.read(assay_state::Name::step(&q.name)?).as_deref())?, Choice::These(ref n) if n.is_empty())
        }
        _ => false,
    };
    let takeover = plan::takeover_at(&kinds, idle);
    for (i, st) in chosen.iter().copied().enumerate() {
        if idle && st.kind == Kind::Prepare {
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
            // A mutant's red is said by `mutate_all`, once for the whole run.
            let (recall, unknown) = plan::step_end(c, b.mutation.is_some());
            if recall {
                if unknown {
                    say("\nBENCH UNKNOWN: hardware unreachable (no mark set, replay)");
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
    say("\nBENCH GREEN");
    order(b);
    Ok(GREEN)
}

/// C28: the project's `stale-check` names what is older than its sources; each line follows `stale=<mode>`:
/// warn says it, refuse ends the bench RED, skip ends it UNKNOWN, repair runs `stale-repair` then checks again.
fn stale_inputs(b: &mut Bench) -> Result<Option<i32>, String> {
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
fn judge_run(b: &mut Bench, st: &StepSettings, outcomes: Vec<Outcome>) -> Result<(Vec<Outcome>, bool), String> {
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
fn between(dir: &Path, step: &str, test: &str) -> i32 {
    use std::io::Read as _;
    let mut input = String::new();
    let _ = std::io::stdin().read_to_string(&mut input);
    between_on(dir, step, test, &input)
}

/// `assay each '<command with {}>' <name>...`: plays the command once per name, `{}` = the name, in the project's
/// shell, and reports each in the runner protocol (`plan::each_report`). Stops at the first red (exit 1): the bench
/// keeps the rest for its background queue. ONE runner for every project whose tests split by name (paid
/// 2026-12-10: two projects carried the same shell script, byte for byte, and a third was about to copy it).
/// C29: writes `assay.conf` (and an empty `BACKLOG.md`, its work list) at `root` from the one template, the
/// crates read from the Cargo workspace (`forge.conf` `workdir` says where it is). Never overwrites: an existing
/// `assay.conf` is the project's, refused by name. The written file is read back whole (C17) before the answer.
fn init_on(root: &Path) -> Result<String, String> {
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

fn each(dir: &Path, args: &[String]) -> i32 {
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
fn between_on(dir: &Path, step: &str, test: &str, input: &str) -> i32 {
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
fn first_ranked(b: &Bench) -> Result<Vec<String>, String> {
    Ok(match &b.s.mutate_first {
        Some(cmd) => shell(b, cmd, 60_000)?.output.split_whitespace().map(str::to_string).collect(),
        None => vec![],
    })
}

/// Every mutant the lines added from `base` to the bench's tree offer (`only_first`: first-ranked files only).
fn plan_on(b: &Bench, first: &[String], base: &str, only_first: bool) -> Option<assay_mutate::Plan> {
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
fn mutation_plan(b: &Bench) -> Result<(Option<String>, assay_mutate::Plan), String> {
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

fn background(dir: &Path, step: &str) -> i32 {
    let (root, state, s) = match load(dir) {
        Ok(x) => x,
        Err(e) => {
            say(&e);
            return REFUSED;
        }
    };
    let Some(st) = s.step(step).cloned() else { return REFUSED };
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
    loop {
        let mem = memory(&b.state);
        // C36: here one test per call; remote, the whole queue in one call (`plan::queue_call`).
        let batch = plan::queue_call(&mem.queued, st.remote_background.is_some());
        if batch.is_empty() {
            break;
        }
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
                break;
            }
        };
        if yields(&b) {
            return GREEN;
        }
        let outcomes = plan::outcomes(&r.output);
        if plan::queue_stops(outcomes.len(), plan::exit_of(r.code, r.timed_out, st.unknown_code)) {
            journal(&b, &format!("queue stopped before {t}"), &r.output);
            return GREEN;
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
            break;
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

fn outcomes_have(o: &[Outcome], t: &str) -> bool {
    o.iter().any(|x| x.test == t && x.verdict != Verdict::Unknown)
}

fn flaky_fixed(dir: &Path, test: &str, cause: &str) -> i32 {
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

fn start(dir: &Path, args: &[String]) -> i32 {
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
fn body(dir: &Path, log: &str, args: &[String]) -> i32 {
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

/// C31: the run's pid leaves `body.pid` under `stop.lock`, so a stop reading it is never between the read and the
/// end while the number changes owner (spec/Stop.tla).
fn forget_run(st: &assay_state::State) {
    let guard = assay_os::lock(&st.path(assay_state::name::STOP_LOCK)).ok();
    let _ = st.remove(assay_state::name::BODY_PID);
    drop(guard);
}

/// `assay stop` (C31): ends the detached bench (`assay start`) with every program it started, puts a running
/// mutant's original back, and says so in the bench log. Nothing running = said, exit 0.
fn stop(dir: &Path) -> i32 {
    let (root, state, _) = match load(dir) {
        Ok(x) => x,
        Err(e) => {
            say(&e);
            return REFUSED;
        }
    };
    let lock = state.path(assay_state::name::BODY_LOCK);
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
const STOP_WAIT: Duration = Duration::from_secs(8);

/// Puts a running mutant's original back and says it (C31).
fn restore_said(root: &Path, state: &assay_state::State) {
    match assay_mutate::restore(root, state) {
        Ok(Some(m)) => say(&m),
        Ok(None) => {}
        Err(e) => say(&e),
    }
}

/// The first open task of the work list that needs no bench (C8): what to do instead of waiting or watching.
fn next_free(root: &Path, s: &Settings) -> String {
    let list = std::fs::read_to_string(root.join(&s.work_list)).unwrap_or_default();
    plan::next_task(&list, &s.work_item, &s.refusal_skips).unwrap_or_else(|| format!("none without a bench: write the next one in {} and do it", s.work_list))
}

/// `assay next` (C22): the next task without a bench, printed alone, for any tool that must name it.
fn next(dir: &Path) -> i32 {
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

fn status(dir: &Path) -> i32 {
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
    if t.lines().any(|l| l.starts_with("END ")) {
        for l in t.lines().filter(|l| ["recall: RED", "SLOW", "LOAD", "BENCH ", "ORDER", "END ", "MUTATION", "STOPPED"].iter().any(|p| l.starts_with(p))) {
            say(&l.chars().take(400).collect::<String>());
        }
    } else {
        // 🛑 C22: a running bench is NEVER watched (2026-12-06: hours lost polling it). No verdict yet = UNKNOWN, and
        // the answer is the work to do meanwhile, never its progress.
        say(&format!("RUNNING: no verdict yet. Do NOT watch it (no polling, no sleep). Next task now: {}", next_free(&root, &s)));
        say("Read the verdict with `assay status` once that task is done.");
        return UNKNOWN;
    }
    GREEN
}

/// `assay gates [--only gate,gate | --skip gate,gate | --list]` (C21): a project may run a subset (an oracle judged
/// for personal data only). `--skip` is what project hooks use: a gate added to assay later applies to every
/// repository at once, without one line written there. `--list` prints the gates, one per line: THE list every
/// other tool (stack) reads, never a copy.
fn gates(dir: &Path, rest: &[String]) -> i32 {
    let selected = match rest {
        [] => assay_gates::scan::GATES.to_vec(),
        [flag] if flag == "--list" => {
            assay_gates::scan::GATES.iter().for_each(|g| say(g));
            return 0;
        }
        [flag, list] if flag == "--only" || flag == "--skip" => match assay_gates::scan::parse_only(list) {
            Ok(g) if flag == "--only" => g,
            Ok(skip) => assay_gates::scan::GATES.iter().copied().filter(|g| !skip.contains(g)).collect(),
            Err(e) => {
                say(&format!("assay gates: REFUSED: {e}"));
                return 2;
            }
        },
        _ => {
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
fn locks(dir: &Path, rest: &[String]) -> i32 {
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

/// `assay model <model.tla>...` (C37): each TLA+ model checked by TLC, today's rules green and each counter-example
/// red by a violation, its anchors and its folder checked first. Paths from the project root (the bench runs it as
/// `assay each 'assay model <dir>/{}.tla' {tests}`). The jar is `TLA2TOOLS`, Java is `JAVA_HOME`'s or the PATH's.
fn model(dir: &Path, rest: &[String]) -> i32 {
    use assay_model as m;
    if rest.is_empty() {
        say("usage: assay model <model.tla>...   (TLA2TOOLS = tla2tools.jar; Java from JAVA_HOME, else the PATH)");
        return REFUSED;
    }
    let state = assay_os::user_state_dir().map(|d| d.to_string_lossy().into_owned());
    let Some(jar) = m::jar_of(std::env::var("TLA2TOOLS").ok().as_deref(), state.as_deref(), &|j| Path::new(j).is_file()) else {
        say(&format!(
            "assay model: CANNOT MEASURE: no TLC: set TLA2TOOLS to tla2tools.jar, or put it in {} (no verdict, never green)",
            state.as_deref().unwrap_or("assay's state folder")
        ));
        return m::UNKNOWN;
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
fn copies(dir: &Path, rest: &[String]) -> i32 {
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
fn copies_files(dir: &Path, paths: &[String], ignore: &[String]) -> Result<Vec<String>, String> {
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

fn refuse_copies(why: &str) -> i32 {
    say(&format!("assay copies: REFUSED: {why}"));
    2
}

/// One path component against a pattern where `*` matches any run of characters.
fn glob_component(pat: &str, name: &str) -> bool {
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
fn walk_copies(full: &Path, rel: &str, skip: &dyn Fn(&str) -> bool, out: &mut Vec<String>) {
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

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let dir = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let code = match args.first().map(String::as_str) {
        Some("run") => run(&dir, &args[1..]),
        Some("start") => start(&dir, &args[1..]),
        Some("body") if args.len() >= 3 => body(Path::new(&args[1]), &args[2], &args[3..]),
        Some("status") => status(&dir),
        Some("stop") => stop(&dir),
        // C30: a verdict is asked by test AND tree, never read in a log.
        Some("result") => result(&dir, &args[1..]),
        Some("next") => next(&dir),
        Some("background") if args.len() == 3 => background(Path::new(&args[1]), &args[2]),
        Some("flaky-fixed") if args.len() == 3 => flaky_fixed(&dir, &args[1], &args[2]),
        // C28: the runner hands the probe it read after a test; assay judges, repairs, answers by its exit code.
        Some("between") if args.len() == 3 => between(&dir, &args[1], &args[2]),
        // The runner protocol for tests split by name (one Rust crate, one package): no project writes its own.
        Some("each") => each(&dir, &args[1..]),
        // C29: a project's assay.conf comes from the ONE template, never from a sibling's copy.
        Some("init") => match assay_git::toplevel(&dir).and_then(|r| init_on(Path::new(&r))) {
            Ok(done) => {
                say(&done);
                GREEN
            }
            Err(e) => {
                say(&e);
                REFUSED
            }
        },
        // The coding-agent hooks (C24): one payload on stdin, the harness's answer on stdout, always exit 0.
        Some("agent") => agent::agent(&args[1..]),
        // The shared gates (English, machine paths, personal data) on the tracked files: 0 clean, 1 findings, 2 cannot measure.
        Some("gates") => gates(&dir, &args[1..]),
        Some("copies") => copies(&dir, &args[1..]),
        Some("locks") => locks(&dir, &args[1..]),
        // C37: TLA+ models checked by TLC, counter-examples required red.
        Some("model") => model(&dir, &args[1..]),
        // C3: a step's choice for given paths (a pre-commit), the selector of the bench itself.
        Some("select") => match plan::select_args(&args[1..]) {
            Some(sa) => select_cmd(&dir, &sa),
            None => {
                say("REFUSED: the form is `assay select <step> [--tree <tree>] [--mutated <file>] [--each]`, changed paths on stdin");
                REFUSED
            }
        },
        // C33: a build asks for room; the project's script gives the facts it read, assay answers the acts in order.
        Some("make-room") => match assay_queue::room_words(&args[1..]) {
            Ok((facts, ask)) => {
                for act in assay_queue::make_room(facts, ask) {
                    println!("{}", act.word());
                }
                GREEN
            }
            Err(e) => {
                say(&e);
                REFUSED
            }
        },
        // C35: a launcher playing tests on copies asks its verdicts here, never keeps its own copy of the rules.
        Some("lane") => {
            let mut stdin = String::new();
            if assay_queue::lane::reads_input(&args[1..]) {
                let _ = std::io::Read::read_to_string(&mut std::io::stdin(), &mut stdin);
            }
            match assay_queue::lane::command(&args[1..], &stdin) {
                Ok((text, code)) => {
                    print!("{text}");
                    code
                }
                Err(e) => {
                    say(&e);
                    REFUSED
                }
            }
        }
        Some("check") => match load(&dir) {
            Ok(_) => {
                say("assay.conf read whole: OK");
                GREEN
            }
            Err(e) => {
                say(&e);
                REFUSED
            }
        },
        _ => {
            say("usage: assay run [--steps a,b] [--mutate auto|<test>] [--again <step>:<test>,...] | start [run options] | status | result <step> <test> --tree <tree> | next | flaky-fixed <test> \"<cause>\" | between <step> <test|-> | each '<command with {}>' <name>... | check | init | agent <pre|post|post-failure|stop|start> [--harness h] | gates [--only a,b | --skip a,b | --list] | copies [--min-lines N] [--min-tokens N] [--ignore a,b*] [--list] <path>... | locks [<script>...] | model <model.tla>...");
            REFUSED
        }
    };
    std::process::exit(code);
}

#[cfg(test)]
mod tests {
    use super::{Bench, background, foreground_overrun, front_holder, remove_stale_front, with_memory, init_on, between_on, copies_files, glob_component, hold, selector_refusal};

    /// C3 `assay select` played on this very repository: a change in one crate selects the crates that can see it,
    /// on one line; an unknown step is refused by name. Seen red (2026-12-21): the tree never measured, every
    /// selection failed at `git ls-tree` and a project's pre-commit refused every commit.
    #[test]
    fn a_selection_for_given_paths_reads_the_measured_tree() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let line = super::select_on(dir, &crate::plan::SelectArgs { step: "test", ..Default::default() }, "crates/assay-os/src/lib.rs\n").expect("selection");
        let names: Vec<&str> = line.split(' ').collect();
        assert!(names.contains(&"assay-os") && names.contains(&"assay"), "{line}");
        assert!(!names.contains(&"assay-config"), "a crate that cannot see the change stays out: {line}");
        assert!(super::select_on(dir, &crate::plan::SelectArgs { step: "nope", ..Default::default() }, "").unwrap_err().contains("unknown step nope"));
    }

    /// C3 `assay select <step> --tree <tree>`: the headers and manifests of THAT tree are read, nothing measured; an
    /// unknown tree is refused by name. Sabotage: the given tree ignored (the folder measured, 2.2 s in a mirror).
    #[test]
    fn a_selection_in_a_given_tree_reads_that_tree() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let given = super::select_on(dir, &crate::plan::SelectArgs { step: "test", tree: Some("HEAD"), ..Default::default() }, "crates/assay-os/src/lib.rs\n").expect("given tree");
        assert!(given.split(' ').any(|n| n == "assay-os") && !given.split(' ').any(|n| n == "assay-config"), "a given tree is read: {given}");
        assert!(super::select_on(dir, &crate::plan::SelectArgs { step: "test", tree: Some("no-such-tree"), ..Default::default() }, "x\n").is_err(), "an unknown tree is refused by name");
    }

    /// C34 played for real on a throwaway project: a `select rules` step reads its rules, units, headers and Cargo
    /// manifests in the measured tree; `--each` answers one line per case; `--mutated` gives the owner's package; a
    /// rules file that is not in the tree is refused by name. Sabotage: the cases joined into one selection.
    #[test]
    fn a_rules_step_selects_each_case_and_a_mutant_by_its_owner() {
        let d = std::env::temp_dir().join(format!("assay-rules-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        for dir in ["k/src/bar", "t", ".git"] {
            std::fs::create_dir_all(d.join(dir)).unwrap();
        }
        assert!(std::process::Command::new("git").arg("-C").arg(&d).args(["init", "-q"]).status().unwrap().success());
        let shell = if cfg!(windows) { "cmd /C" } else { "sh -c" };
        let step = |name: &str, rules: &str| format!("step {name}\nkind queue\nselect rules {rules}\ntests t/*.sh\ncovers-tag '# covers:'\nceiling-tag '# ceiling:'\nall-word tout\nrun echo {{tests}}\nbudget 1000\nreserve 0\nceiling 1000\nlimit 20000\n");
        let conf = format!("shell {shell}\nratio 30\nfull 1\nquota off\ndetach native\nwork-list todo\nwork-item -\nfirst-rank-budgets 4\nfindings state=off contagion=off mute=off stale=off\n{}{}", step("v", "r.txt"), step("w", "nope.txt"));
        for (p, text) in [
            ("assay.conf", conf.as_str()),
            ("r.txt", "units k_ :: p.rs\nunit-format -p k-{}\nowner-format -p {}\npath *.md skip\npath k/src/{unit}/* covers\npath k/src/* all\ndefault covers\n"),
            ("p.rs", "k_bar:: k_dock::"),
            ("t/01-a.sh", "# covers: k/src/bar\n# ceiling: 1\n"),
            ("t/02-b.sh", "# covers: tout\n# ceiling: 1\n"),
            ("k/Cargo.toml", "[package]\nname = \"k\"\n[lib]\npath = \"src/lib.rs\"\n"),
            ("k/src/lib.rs", "mod deep;\n"),
            ("k/src/deep.rs", ""),
            ("k/src/bar/x.rs", ""),
        ] {
            std::fs::write(d.join(p), text).unwrap();
        }
        assert!(std::process::Command::new("git").arg("-C").arg(&d).args(["add", "-A"]).status().unwrap().success());
        let sa = |step, mutated, each| crate::plan::SelectArgs { step, tree: None, mutated, each };
        let each = super::select_on(&d, &sa("v", None, true), "k/src/bar/x.rs\nREADME.md\nk/src/zz/x.rs\tk/src/bar/x.rs\n").expect("each");
        assert_eq!(each, "01-a 02-b\n\ntout", "one answer line per case");
        assert_eq!(super::select_on(&d, &sa("v", None, false), "k/src/bar/x.rs\nREADME.md\n").unwrap(), "01-a 02-b");
        assert_eq!(super::select_on(&d, &sa("v", Some("k/src/deep.rs"), false), "k/src/zz/x.rs\n").unwrap(), "-p k", "a mutant: its owner's package");
        assert_eq!(super::select_on(&d, &sa("v", Some("t/01-a.sh"), false), "README.md\n").unwrap(), "", "no owner: the rules");
        assert!(super::select_on(&d, &sa("w", None, false), "x\n").unwrap_err().contains("rules file nope.txt not read"));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// spec/Memory.tla, MemoryNoLock.cfg: the memory is changed while state.lock is held, and only then; every other
    /// read-change-write of shared state holds it too. Sabotage: `with_memory` without the lock, a `save` outside it.
    #[test]
    fn the_memory_is_rewritten_only_under_the_state_lock() {
        let d = std::env::temp_dir().join(format!("assay-memlock-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let st = assay_state::State::new(&d).unwrap();
        let lock = st.path(assay_state::name::STATE_LOCK);
        let busy = with_memory(&st, |m| {
            m.queued.push("t".into());
            matches!(assay_os::try_lock(&lock), Ok(None))
        })
        .unwrap();
        assert!(busy, "state.lock is held while the memory changes");
        assert_eq!(st.lines(assay_state::name::QUEUED), vec!["t".to_string()], "the change is written");
        let src = include_str!("main.rs");
        let code = &src[..src.find("mod tests {").unwrap()];
        assert_eq!(code.matches("save(").count() - code.matches("fn save(").count(), 1, "the memory is saved only inside with_memory");
        for f in ["fn write_results", "fn write_test_marks", "fn with_memory"] {
            let body = &code[code.find(f).unwrap()..];
            let body = &body[..body.find("\n}\n").unwrap()];
            assert!(body.contains("STATE_LOCK"), "{f} holds state.lock");
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    /// spec/Front.tla, FrontOldRemove.cfg: a marker read as stale is removed only under front.lock; a bench that took
    /// the lock meanwhile keeps its marker. Sabotage: removing without the lock.
    #[test]
    fn a_stale_front_is_removed_only_under_its_lock() {
        let d = std::env::temp_dir().join(format!("assay-stale-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let st = assay_state::State::new(&d).unwrap();
        st.write(assay_state::name::FRONT, "1").unwrap();
        let held = assay_os::lock(&st.path(assay_state::name::FRONT_LOCK)).unwrap();
        assert!(!remove_stale_front(&st), "a bench holds the lock: the queue yields");
        assert!(st.exists(assay_state::name::FRONT), "the live bench keeps its marker");
        drop(held);
        // DECLARED time, as below: a forked neighbour may hold a copy of the lock until its exec; 2 s at most.
        let t = std::time::Instant::now();
        let mut removed = remove_stale_front(&st);
        while !removed && t.elapsed() < std::time::Duration::from_secs(2) {
            std::thread::yield_now();
            removed = remove_stale_front(&st);
        }
        assert!(removed && !st.exists(assay_state::name::FRONT), "no holder: the stale marker goes");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// C11 played for real: the front lock held by a live bench says « held », released (the bench ended or died:
    /// the kernel frees it) says « free ». Sabotage: reading `front` alone kept the queue yielding to a dead bench.
    #[test]
    fn the_front_is_held_only_while_a_live_bench_holds_its_kernel_lock() {
        let d = std::env::temp_dir().join(format!("assay-front-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let st = assay_state::State::new(&d).unwrap();
        let held = assay_os::lock(&st.path(assay_state::name::FRONT_LOCK)).unwrap();
        assert_eq!(front_holder(&st), Some(true), "a live bench holds the front");
        drop(held);
        // A neighbour test that starts a process holds a COPY of every open lock between its fork and its exec (a
        // flock belongs to the open file description; Linux CI 2026-12-17, macOS 2026-12-04: « free » read in that
        // instant failed). DECLARED time: no event says « every forked neighbour has exec'd »; 2 s at most, never
        // a pass when the front stays held (the sabotage, reading `front` alone, never frees).
        let t = std::time::Instant::now();
        while front_holder(&st) != Some(false) && t.elapsed() < std::time::Duration::from_secs(2) {
            std::thread::yield_now();
        }
        assert_eq!(front_holder(&st), Some(false), "a dead bench's front is free");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// C29 played for real: the conf written from the workspace found by forge.conf, its work list beside it,
    /// and a second init refused, the project's file untouched. Sabotage (seen red 2026-12-11): init overwrote.
    #[test]
    fn init_writes_the_template_once_and_never_overwrites() {
        let d = std::env::temp_dir().join(format!("assay-init-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("rs")).unwrap();
        std::fs::write(d.join("forge.conf"), "name x\nworkdir rs\n").unwrap();
        assert!(init_on(&d).unwrap_err().contains("not a Rust repository"));
        std::fs::write(d.join("rs/Cargo.toml"), "[workspace]\nmembers = [\"crates/*\"]\n").unwrap();
        let done = init_on(&d).unwrap();
        assert!(done.contains("assay.conf") && done.contains("BACKLOG.md"), "{done}");
        let conf = std::fs::read_to_string(d.join("assay.conf")).unwrap();
        assert!(conf.contains("\nmanifests rs/crates/*/Cargo.toml\n"));
        std::fs::write(d.join("assay.conf"), "mine\n").unwrap();
        assert!(init_on(&d).unwrap_err().contains("never overwrites"));
        assert_eq!(std::fs::read_to_string(d.join("assay.conf")).unwrap(), "mine\n");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// C19: a step's declared « target unreachable » code is unknown on every path that calls `unreachable` (prepare
    /// and batch). Sabotage (2026-12-15): the batch kind read `unknown-code` nowhere, a hardware profile that could
    /// not run (queue not empty, code 3) ended the bench RED.
    #[test]
    fn the_declared_unknown_code_is_unknown_on_the_batch_and_prepare_paths() {
        let text = include_str!("../../../assay.conf");
        let s = super::settings::read(&assay_config::parse(text).unwrap()).unwrap();
        let mut st = s.steps[0].clone();
        st.unknown_code = Some(3);
        let ran = |code| assay_os::Ran { code, timed_out: false, millis: 1, output: String::new() };
        assert!(super::unreachable(&st, &ran(Some(3))));
        assert!(!super::unreachable(&st, &ran(Some(1))), "another code stays red");
        assert!(!super::unreachable(&st, &ran(Some(0))));
        st.unknown_code = None;
        assert!(!super::unreachable(&st, &ran(Some(3))), "an undeclared code stays red");
    }

    /// C28 `isolated`: read on a queue step with its reason; refused without a reason or on a batch step; a slow run in
    /// such a step is said as LOAD, never a contagion. Sabotage: the reason not required, or kept on a batch step.
    /// C13: `budget-revised` takes its proof; `regress-percent` is read on a queue step, refused elsewhere.
    #[test]
    fn a_budget_proof_and_a_regression_percent_are_read_and_bounded() {
        let text = include_str!("../../../assay.conf");
        let with = |step: &str, extra: &str| text.replace(&format!("step {step}\n"), &format!("step {step}\n{extra}"));
        let read = |t: &str| super::settings::read(&assay_config::parse(t).unwrap());
        let step = |t: &str, n: &str| read(t).map(|s| s.steps.into_iter().find(|x| x.name == n).expect("step"));
        let q = step(text, "test").unwrap();
        assert_eq!((q.budget_revised, q.regress_percent), (None, None), "absent: no proof, the budget alone judges");
        let q = step(&with("test", "budget-revised 'copies 18 s; clone cut tried'\nregress-percent 30\n"), "test").unwrap();
        assert_eq!((q.budget_revised.as_deref(), q.regress_percent), (Some("copies 18 s; clone cut tried"), Some(30)));
        assert!(read(&with("test", "budget-revised ''\n")).unwrap_err().contains("takes its proof"));
        assert!(read(&with("build", "regress-percent 20\n")).unwrap_err().contains("is for a queue step"));
    }

    #[test]
    fn an_isolated_queue_step_says_load_never_contagion() {
        // The bench's own assay.conf (every global setting present): `build` is a batch step, `test` a queue step.
        let text = include_str!("../../../assay.conf");
        let with = |step: &str, extra: &str| text.replace(&format!("step {step}\n"), &format!("step {step}\n{extra}"));
        let read = |t: &str| super::settings::read(&assay_config::parse(t).unwrap());
        let queue = |t: &str| read(t).map(|s| s.steps.into_iter().find(|x| x.name == "test").expect("queue step test"));
        assert_eq!(queue(text).unwrap().isolated, None);
        let q = queue(&with("test", "isolated 'each test on its own throwaway copy'\n")).unwrap();
        assert_eq!(q.isolated.as_deref(), Some("each test on its own throwaway copy"));
        assert!(read(&with("test", "isolated ''\n")).unwrap_err().contains("takes its reason"));
        assert!(read(&with("build", "isolated 'copies'\n")).unwrap_err().contains("is for a queue step"));
        let l = assay_findings::load_line(&["37".to_string(), "07".to_string()], "copies");
        assert!(l.contains("load: 37 07") && l.contains("(copies)") && !l.contains("contagion the") && !l.contains("refused"));
        // C4 `lanes` and `foreground all`: a queue step only; 0 lanes and another word refused.
        let q = queue(text).unwrap();
        assert_eq!((q.lanes, q.foreground_all), (1, false), "defaults: one at a time, a bounded foreground");
        let q = queue(&with("test", "lanes 3\nforeground all\n")).unwrap();
        assert_eq!((q.lanes, q.foreground_all), (3, true));
        assert!(read(&with("test", "lanes 0\n")).unwrap_err().contains("1 at least"));
        assert!(read(&with("test", "foreground some\n")).unwrap_err().contains("the one value is `all`"));
        assert!(read(&with("build", "lanes 2\n")).unwrap_err().contains("`lanes` is for a queue step"));
        assert!(read(&with("build", "foreground all\n")).unwrap_err().contains("is for a queue step"));
    }

    /// C1 levels: a queue step marks each test by default, `marks step` keeps one mark; a batch step has only the step
    /// level; another word refused. Sabotage: the default flipped, or `marks test` accepted on a batch step.
    #[test]
    fn marks_level_read_per_step() {
        let text = include_str!("../../../assay.conf");
        let with = |step: &str, extra: &str| text.replace(&format!("step {step}\n"), &format!("step {step}\n{extra}"));
        let read = |t: &str| super::settings::read(&assay_config::parse(t).unwrap());
        let step = |t: &str, n: &str| read(t).map(|s| s.steps.into_iter().find(|x| x.name == n).expect("step"));
        assert!(step(text, "test").unwrap().per_test_marks, "a queue step: one mark per test by default");
        assert!(!step(&with("test", "marks step\n"), "test").unwrap().per_test_marks);
        assert!(!step(text, "build").unwrap().per_test_marks, "a batch step: the step level only");
        assert!(read(&with("build", "marks test\n")).unwrap_err().contains("is for a queue step"));
        assert!(read(&with("test", "marks some\n")).unwrap_err().contains("`test` (default) or `step`"));
    }

    /// C1 `marks-bases`: default, a value read, 0 refused, refused on a batch step.
    /// Sabotage seen red by assay's mutation (2026-12-16): the batch-step refusal turned into acceptance.
    #[test]
    fn marks_bases_read_per_step() {
        let text = include_str!("../../../assay.conf");
        let with = |step: &str, extra: &str| text.replace(&format!("step {step}\n"), &format!("step {step}\n{extra}"));
        let read = |t: &str| super::settings::read(&assay_config::parse(t).unwrap());
        let step = |t: &str, n: &str| read(t).map(|s| s.steps.into_iter().find(|x| x.name == n).expect("step"));
        assert_eq!(step(text, "test").unwrap().marks_bases, assay_select::MAX_BASES);
        assert_eq!(step(&with("test", "marks-bases 3\n"), "test").unwrap().marks_bases, 3);
        assert!(read(&with("test", "marks-bases 0\n")).unwrap_err().contains("1 at least"));
        assert!(read(&with("build", "marks-bases 3\n")).unwrap_err().contains("is for a queue step"));
    }

    /// C10 `red-message-chars`: default, a value read, 0 refused.
    #[test]
    fn red_message_chars_is_a_setting() {
        let text = include_str!("../../../assay.conf");
        let read = |t: &str| super::settings::read(&assay_config::parse(t).unwrap());
        assert_eq!(read(text).unwrap().red_message_chars, assay_queue::MESSAGE_CHARS);
        assert_eq!(read(&format!("red-message-chars 5000\n{text}")).unwrap().red_message_chars, 5000);
        assert!(read(&format!("red-message-chars 0\n{text}")).unwrap_err().contains("1 at least"));
    }

    /// C13: a step AT its budget holds; one millisecond over is the alarm, said once and kept for the verdict.
    /// Sabotage (seen blind by assay's own mutation, 2026-12-11): `ms <= budget` swapped to `ms > budget`.
    #[test]
    fn a_step_at_its_budget_holds_and_one_over_is_slow() {
        let text = include_str!("../../../assay.conf");
        let s = super::settings::read(&assay_config::parse(text).unwrap()).unwrap();
        let d = std::env::temp_dir().join(format!("assay-hold-{}", std::process::id()));
        let mut b = Bench::new(d.clone(), assay_state::State::new(&d).unwrap(), s);
        assert_eq!(hold(&mut b, "test", "foreground", 30, 30), crate::plan::Budget::Held);
        assert!(b.slow.is_empty());
        assert_eq!(hold(&mut b, "test", "foreground", 31, 30), crate::plan::Budget::Slow);
        assert_eq!(b.slow, vec!["test foreground (31 ms for 30)".to_string()]);
        // C13 (17/12/2026): an overrun beside foreign load named at the step's start is LOAD, never SLOW: not judged,
        // mark not set. Sabotage: the load ignored (the overrun lands in `slow`, the bench ends RED).
        b.load_start = "os install\n".into();
        assert_eq!(hold(&mut b, "test", "after", 50, 30), crate::plan::Budget::Load, "an overrun beside load sets no mark");
        assert_eq!(b.slow.len(), 1, "an overrun beside load is never SLOW");
        assert_eq!(b.load, vec!["test after (50 ms for 30) beside os install".to_string()]);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// C13 (22/12/2026): another live assay bench of the machine is load, with no `load-check` at all: admit's bench
    /// said SLOW beside three others. Sabotage: `load_now` without the machine's benches (the overrun lands in `slow`).
    #[test]
    fn another_live_bench_of_the_machine_is_load_never_slow() {
        let text = include_str!("../../../assay.conf");
        let s = super::settings::read(&assay_config::parse(text).unwrap()).unwrap();
        let d = std::env::temp_dir().join(format!("assay-beside-{}", std::process::id()));
        let mut b = Bench::new(d.clone(), assay_state::State::new(&d).unwrap(), s);
        b.machine = Some(assay_os::join_machine(&d.join("benches"), "admit").unwrap());
        let other = assay_os::join_machine(&d.join("benches"), "forge").unwrap();
        assert_eq!(hold(&mut b, "test", "foreground", 41, 40), crate::plan::Budget::Load, "a bench beside another is never judged");
        assert_eq!(b.load, vec!["test foreground (41 ms for 40) beside assay bench of forge".to_string()]);
        // A neighbour test that spawns keeps a copy of the lock between fork and exec (macOS CI, 2026-12-22): wait for
        // the kernel to release it, bounded, never read « free » right after the drop.
        let freed = other.lock_path();
        drop(other);
        assert!(assay_os::released_within(&freed, std::time::Duration::from_secs(5)), "the slot is released");
        assert_eq!(hold(&mut b, "test", "foreground", 41, 40), crate::plan::Budget::Slow, "alone again: an overrun is SLOW");
        b.machine = None;
        let _ = std::fs::remove_dir_all(&d);
    }

    /// C13 (19/12/2026): a green file step over its plan is measured again, beside load as well; a red one is judged by
    /// its red, never by its time. Sabotage (seen blind by assay's own mutation): `code != GREEN` swapped to `==`.
    #[test]
    fn a_green_step_over_its_plan_is_measured_again_a_red_one_never_timed() {
        let text = include_str!("../../../assay.conf");
        let s = super::settings::read(&assay_config::parse(text).unwrap()).unwrap();
        let d = std::env::temp_dir().join(format!("assay-overrun-{}", std::process::id()));
        let mut b = Bench::new(d.clone(), assay_state::State::new(&d).unwrap(), s);
        foreground_overrun(&mut b, "vm", 1, 31, 30, "");
        assert!(b.remeasure.is_empty() && b.slow.is_empty(), "a red step is never timed");
        foreground_overrun(&mut b, "vm", 0, 30, 30, "");
        assert!(b.remeasure.is_empty(), "a step that held is not measured again");
        foreground_overrun(&mut b, "vm", 0, 31, 30, "09-volume");
        assert_eq!((b.remeasure.clone(), b.slow.len()), (vec!["vm".to_string()], 1));
        b.load_start = "os install\n".into();
        foreground_overrun(&mut b, "vm", 0, 40, 30, "");
        assert_eq!((b.remeasure.len(), b.slow.len(), b.load.len()), (2, 1, 1), "beside load: measured again, never SLOW");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// C28 `between`, played for real on a project: the probe kept, a changed key repaired by its declared command,
    /// a failed repair = red, no probe = not measured (red, kept state untouched), the typed exception repaired and
    /// never red. Sabotage seen red (10/12/2026): a missing probe written as an empty state.
    #[test]
    fn between_keeps_the_probe_and_runs_the_declared_repair() {
        let d = std::env::temp_dir().join(format!("assay-between-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join(".git/assay")).unwrap();
        assert!(std::process::Command::new("git").arg("-C").arg(&d).args(["init", "-q"]).status().unwrap().success());
        let shell = if cfg!(windows) { "cmd /C" } else { "sh -c" };
        let conf = format!("shell {shell}\nratio 30\nfull 1\nquota on\nfindings state=repair contagion=off mute=off stale=off\nrepairs k 'echo fixed' bad 'exit 3'\nfindings-allow state 54 k 'it restarts the session'\ndetach native\nwork-list todo\nwork-item -\nstep q\nkind batch\nselect always\nrun echo assay: {{tests}} green 1\nbudget 1000\nlimit 20000\n");
        std::fs::write(d.join("assay.conf"), conf).unwrap();
        let kept = || std::fs::read_to_string(d.join(".git/assay/probe")).unwrap_or_default().trim_end().to_string() + "\n";
        assert_ne!(between_on(&d, "q", "-", "noise=1\n"), super::GREEN, "no baseline without a probe line");
        assert_eq!(between_on(&d, "q", "-", "assay-probe k=1 bad=1\n"), super::REFUSED, "one read: stability not measured");
        assert_eq!(between_on(&d, "q", "-", "assay-probe k=1 bad=1\nassay-probe k=1 bad=9\n"), super::REFUSED, "bad changed between two reads: noise");
        assert_eq!(between_on(&d, "q", "-", "assay-probe k=1 bad=1\nassay-probe k=1 bad=1\n"), super::GREEN);
        assert_eq!(kept(), "bad=1\nk=1\n");
        assert_eq!(between_on(&d, "q", "t1", "vert ok\nassay-probe k=2 bad=1\n"), 0, "k changed: repaired, go on");
        // Sabotage (2026-12-15, arch-config 38 then 31): the leftover kept as the state, the next test was accused
        // of « changing » the key back to its delivered value.
        assert_eq!(kept(), "bad=1\nk=1\n", "a repaired key is kept at the value put back, never at the leftover");
        assert_eq!(between_on(&d, "q", "t2", "assay-probe k=1 bad=2\n"), 1, "a failed repair is red");
        assert_eq!(between_on(&d, "q", "t3", "vert ok\n"), 1, "no probe: not measured, red under repair");
        assert_eq!(kept(), "bad=2\nk=1\n", "the kept state stays the last one measured, a failed repair keeps the leftover");
        assert_eq!(between_on(&d, "q", "54", "assay-probe k=3 bad=2\n"), 0, "the exception: repaired, never red");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// C11, played for real: a background run stops as soon as the folder is no longer the tree it started
    /// on, the untouched tests kept queued; on an unchanged tree it plays the whole queue. `echo` and `&&`
    /// read the same in `sh -c` and `cmd /C`: the same lines on every system.
    #[test]
    fn background_stops_once_the_tree_is_not_its_own() {
        let play = |name: &str, run: &str| {
            let d = std::env::temp_dir().join(format!("assay-bg-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(&d).unwrap();
            assert!(std::process::Command::new("git").arg("-C").arg(&d).args(["init", "-q"]).status().unwrap().success());
            let shell = if cfg!(windows) { "cmd /C" } else { "sh -c" };
            let conf = format!("shell {shell}\nratio 30\nfull 1\nquota on\nfindings state=off contagion=off mute=off stale=off\ndetach native\nwork-list todo\nwork-item -\nstep q\nkind batch\nselect always\nrun {run}\nbudget 1000\nlimit 20000\n");
            std::fs::write(d.join("assay.conf"), conf).unwrap();
            std::fs::create_dir_all(d.join(".git/assay")).unwrap();
            std::fs::write(d.join(".git/assay/queued"), "a\nb\n").unwrap();
            assert_eq!(background(&d, "q"), super::GREEN);
            let queued = std::fs::read_to_string(d.join(".git/assay/queued")).unwrap_or_default();
            let journal = std::fs::read_to_string(d.join(".git/assay/background.journal")).unwrap_or_default();
            let _ = std::fs::remove_dir_all(&d);
            (queued.split_whitespace().map(str::to_string).collect::<Vec<_>>(), journal)
        };
        let (left, journal) = play("edit", "echo x> f-{tests}.txt && echo assay: {tests} green 1");
        assert_eq!(left, ["b"], "the test after the edit kept, never played on a stale tree");
        assert!(journal.contains("queue stopped"), "{journal}");
        let (left, journal) = play("same", "echo assay: {tests} green 1");
        assert!(left.is_empty(), "same tree: the whole queue played, left {left:?}");
        assert!(!journal.contains("queue stopped"), "{journal}");
    }

    /// jscpd's finder order (fast-glob 3.3.3), measured against jscpd on 2026-12-06: files named on the command
    /// line first, then each folder breadth-first, names compared upper-cased; `--ignore` skips a whole component.
    #[test]
    fn copies_reads_files_in_jscpd_order() {
        let root = std::env::temp_dir().join(format!("assay-copies-order-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for f in ["t/b/y.rs", "t/b/x.rs", "t/c.rs", "t/A.rs", "t/proto-z/q.rs", "named.sh"] {
            let p = root.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, "x").unwrap();
        }
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let got = copies_files(&root, &s(&["t", "named.sh"]), &s(&["proto-*"]));
        let missing = copies_files(&root, &s(&["t", "gone"]), &[]);
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(got.unwrap(), s(&["named.sh", "t/A.rs", "t/c.rs", "t/b/x.rs", "t/b/y.rs"]));
        assert_eq!(missing.unwrap_err(), "gone does not exist");
        assert!(copies_files(&root, &[], &[]).is_err(), "no path = refused");
    }

    #[test]
    fn ignore_pattern_matches_one_component() {
        assert!(glob_component("proto-*", "proto-slint") && glob_component("target", "target"));
        assert!(glob_component("*-x*", "a-xb") && !glob_component("proto-*", "my-proto-a"));
        assert!(!glob_component("target", "targets") && glob_component("*", ""));
    }

    /// A failed selector is never a mute refusal: cause, time and output (or its absence) are named.
    #[test]
    fn selector_refusal_names_its_cause() {
        let r = assay_os::Ran { code: None, timed_out: true, millis: 60_012, output: String::new() };
        let m = selector_refusal("statique", &r, 60_000);
        assert!(m.contains("time limit 60000 ms reached") && m.contains("after 60012 ms") && m.ends_with("(no output)"), "{m}");
        let r = assay_os::Ran { code: Some(2), timed_out: false, millis: 15, output: "bad pattern\n".into() };
        let m = selector_refusal("vm", &r, 60_000);
        assert!(m.contains("exit code 2") && m.ends_with("bad pattern"), "{m}");
        let r = assay_os::Ran { code: None, timed_out: false, millis: 9, output: String::new() };
        assert!(super::cause_of(&r, 1).starts_with("stopped from outside"), "a step killed by a signal is named, never \"code None\"");
    }
}
