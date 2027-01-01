//! What a step plays: the changed paths, the selector, per-test marks and the result store.

use super::*;

/// Paths changed from `base` (a step's last green, or the tree before a mutation); `None` = everything
/// (no mark, unknown mark).
pub(crate) fn changed(b: &Bench, base: Option<&str>) -> Option<Vec<String>> {
    assay_git::changed(&b.root, base?, &b.tree)
}

/// A step's tests, each with the ceiling its header gives.
pub(crate) type Tests = Vec<(Covered, Option<u64>)>;

/// What a step reads of the tree under test is read ONCE per tree: a selection asks it for every base (`marks test`)
/// and for every case (`--each`), 0.35 s each time on a disk seen across a virtual machine (2026-12-23: 5 cases,
/// 1.8 s). One entry, never a growing store. WARNING: only a read that SUCCEEDED is kept, a failed one is asked again.
pub(crate) fn read_once<T: Clone>(kept: &std::cell::RefCell<Option<(String, T)>>, key: String, read: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    if let Some(k) = kept.borrow().as_ref().filter(|k| k.0 == key) {
        return Ok(k.1.clone());
    }
    let got = read()?;
    *kept.borrow_mut() = Some((key, got.clone()));
    Ok(got)
}

/// The test files of a step, with their header.
pub(crate) fn covered(b: &Bench, st: &StepSettings) -> Result<Tests, String> {
    read_once(&b.tests_read, format!("{} {}", b.tree, st.name), || read_tests(b, st))
}

fn read_tests(b: &Bench, st: &StepSettings) -> Result<Tests, String> {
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
pub(crate) fn universe(b: &Bench, st: &StepSettings) -> Result<Tests, String> {
    if !matches!(st.select, Select::Crates) {
        return covered(b, st);
    }
    Ok(crates(b, st)?
        .into_iter()
        .map(|c| (Covered { file: format!("{}/Cargo.toml", c.dir), name: c.name, covers: vec![] }, None))
        .collect())
}

/// Each queue step of the bench and its tests: the queue, the results and `findings-allow` name a test ALONE, so a
/// name belongs to ONE step; two steps with the same name are refused.
pub(crate) type Owners = Vec<(String, std::collections::HashSet<String>)>;

pub(crate) fn queue_owners(steps: &[StepSettings], tests_of: &dyn Fn(&StepSettings) -> Result<Vec<String>, String>) -> Result<Owners, String> {
    let mut owners: Owners = Vec::new();
    for s in steps.iter().filter(|s| s.kind == Kind::Queue) {
        let tests: std::collections::HashSet<String> = tests_of(s)?.into_iter().collect();
        if let Some((o, t)) = owners.iter().find_map(|(o, seen)| seen.intersection(&tests).min().map(|t| (o, t))) {
            return Err(format!("REFUSED: test {t} is in two queue steps ({o}, {}): rename one, the queue names a test alone", s.name));
        }
        owners.push((s.name.clone(), tests));
    }
    Ok(owners)
}

/// The queue steps of THIS bench on its tree, with their tests.
pub(crate) fn owners(b: &Bench) -> Result<Owners, String> {
    queue_owners(&b.s.steps, &|s| Ok(universe(b, s)?.into_iter().map(|(c, _)| c.name).collect()))
}

/// Does any queue step have this test?
pub(crate) fn owned(owners: &Owners, test: &str) -> bool {
    owners.iter().any(|(_, tests)| tests.contains(test))
}

/// C14 `--mutate <test>`: for each step of the bench, true when it has nothing to do with the named test (a queue step
/// that does not own it). A test nobody owns, or whose step this bench does not play, is refused by name.
/// 🛑 Paid 2026-12-23: the name went to EVERY queue step; the first one lacking it refused the whole run.
pub(crate) fn strangers(owners: &Owners, steps: &[&str], test: &str) -> Result<Vec<bool>, String> {
    let (owner, _) = owners.iter().find(|(_, tests)| tests.contains(test)).ok_or(format!("REFUSED: unknown test {test}"))?;
    if !steps.contains(&owner.as_str()) {
        return Err(format!("REFUSED: test {test} belongs to step {owner}, which this bench does not play"));
    }
    Ok(steps.iter().map(|s| s != owner && owners.iter().any(|(o, _)| o == s)).collect())
}

pub(crate) fn crates(b: &Bench, st: &StepSettings) -> Result<Vec<Crate>, String> {
    read_once(&b.crates_read, format!("{} {}", b.tree, st.name), || read_crates(b, st))
}

fn read_crates(b: &Bench, st: &StepSettings) -> Result<Vec<Crate>, String> {
    let files = assay_git::files(&b.root, &b.tree)?;
    let (picked, ids): (Vec<String>, Vec<String>) = files.into_iter().filter(|(p, _)| st.manifests.iter().any(|m| assay_select::matches(m, p))).unzip();
    let texts = assay_git::show_objects(&b.root, &ids)?;
    Ok(picked
        .iter()
        .zip(texts)
        .map(|(p, text)| assay_select::read_manifest(p.rsplit_once('/').map(|(d, _)| d).unwrap_or(""), &text))
        .collect())
}

/// Why a command did not end green, in ONE place (every red of the bench says it the same way): the time limit, an
/// exit code, or no code at all = stopped from outside (a signal: a memory ceiling, a cut, a kill), never "code None".
/// Written with `if`, never a `match` on `true`/`false` patterns: a swapped literal there does not build, so the
/// mutation could never judge it (2026-12-22).
pub(crate) fn cause_of(r: &assay_os::Ran, limit_ms: u64) -> String {
    if r.timed_out {
        return format!("time limit {limit_ms} ms reached");
    }
    match r.code {
        Some(c) => format!("exit code {c}"),
        None => "stopped from outside, no exit code (a signal: memory ceiling, cut or kill)".to_string(),
    }
}

/// Refusal of a failed selector, never mute: it names the cause (time limit or exit code), the time taken and the
/// selector's own output (an empty output said as such).
pub(crate) fn selector_refusal(step: &str, r: &assay_os::Ran, limit_ms: u64) -> String {
    let cause = cause_of(r, limit_ms);
    let output = if r.output.trim().is_empty() { "(no output)" } else { r.output.trim_end() };
    format!("REFUSED: selector of step {step} failed: {cause} after {} ms:\n{output}", r.millis)
}

/// The tests a step replays for the changes from `base` (`None` = everything changed); a selector command reads
/// the changed paths on its input and the base in `ASSAY_BASE`.
pub(crate) fn select(b: &Bench, st: &StepSettings, base: Option<&str>) -> Result<Choice, String> {
    let Some(paths) = changed(b, base) else { return Ok(Choice::All) };
    let choice = select_paths(b, st, paths_with_mutated(paths, b.mutation.as_deref()), base)?;
    Ok(match choice {
        Choice::These(names) if on_original(b) => Choice::These(names.into_iter().filter(|n| !b.sane.contains(&(st.name.clone(), n.clone()))).collect()),
        other => other,
    })
}

/// C14: the unmutated baseline is playing. Its code is the same for every file, so a test green there once in a run is
/// not played again for the next file. Paid 2027-01-01: one project's baseline played the same suites file after file,
/// 115 times the longest, 42 min before its first mutant. NEVER true for a mutant: its code is its own.
pub(crate) fn on_original(b: &Bench) -> bool {
    b.mutation.as_deref().is_some_and(|m| m.ends_with(BASELINE))
}

/// C14: what the baseline just saw green.
pub(crate) fn keep_sane(b: &mut Bench, st: &StepSettings, names: &[String]) {
    if on_original(b) {
        b.sane.extend(names.iter().map(|n| (st.name.clone(), n.clone())));
    }
}

/// C14: during a mutation, a mutant OR the unmutated baseline of its file, the mutated file is a changed path even
/// when nothing differs. ⚠️ NEVER drop it: the baseline swaps nothing, so a selection by changed paths (`crates`,
/// `covers`) chose NO test and the baseline judged nothing, silently (assay's own bench, found 2026-12-22).
pub(crate) fn paths_with_mutated(mut paths: Vec<String>, mutation: Option<&str>) -> Vec<String> {
    if let Some((_, file)) = plan::mutation_env(mutation) {
        if !paths.contains(&file) {
            paths.push(file);
        }
    }
    paths
}

/// The step's selector on given paths: a bench pass (paths from git) and `assay select` (paths on stdin) share it.
pub(crate) fn select_paths(b: &Bench, st: &StepSettings, paths: Vec<String>, base: Option<&str>) -> Result<Choice, String> {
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
pub(crate) fn by_rules(b: &Bench, st: &StepSettings, file: &str, paths: &[String], base: Option<&str>) -> Result<Choice, String> {
    let (r, facts, units, owner) = rules_ready(b, st, file, base)?;
    Ok(assay_select::rules::decide(&r, &units, paths, &st.all_word, owner.as_deref(), &facts))
}

pub(crate) type Ready<'a> = (assay_select::rules::Rules, TreeFacts<'a>, std::collections::BTreeSet<String>, Option<String>);

/// What every case of a rules step shares: the rules, the tree's files, the units, the mutated file's owner.
pub(crate) fn rules_ready<'a>(b: &'a Bench, st: &'a StepSettings, file: &str, base: Option<&'a str>) -> Result<Ready<'a>, String> {
    use assay_select::rules;
    let r = rules::parse_rules(&assay_git::show(&b.root, &b.tree, file).map_err(|e| format!("REFUSED: rules file {file} not read ({e})"))?)?;
    let files = assay_git::files(&b.root, &b.tree)?;
    let ids = files.iter().cloned().collect();
    let facts = TreeFacts { b, st, base, files, ids, coverage: r.coverage.clone(), markers: r.tests_only.clone(), check: r.fresh.as_ref().map(|f| f.1.clone()), tests: Default::default() };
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

pub(crate) struct TreeFacts<'a> {
    b: &'a Bench,
    st: &'a StepSettings,
    base: Option<&'a str>,
    files: Vec<(String, String)>,
    /// Path ⇒ object id: one lookup per asked text, never a scan of the tree.
    ids: std::collections::BTreeMap<String, String>,
    coverage: Option<String>,
    /// `tests-only` lines of the rules file.
    markers: Vec<String>,
    check: Option<String>,
    /// The step's tests, read once (headers of every test file) and only if a rule asks.
    tests: std::cell::OnceCell<Option<Vec<(String, Vec<String>, String)>>>,
}

impl TreeFacts<'_> {
    fn command(&self, line: &str, env: Vec<(String, String)>) -> Option<String> {
        let line = line.replace("{root}", &self.b.root.display().to_string()).replace("{tree}", &self.b.tree);
        shell_with(self.b, &line, self.st.limit_ms, env).ok().filter(|r| r.ok()).map(|r| r.output)
    }

    /// C34: the sources of the tree that never ship. Not read = none: every change is then judged.
    fn unshipped(&self) -> std::collections::BTreeSet<String> {
        if self.markers.is_empty() {
            return Default::default();
        }
        read_once(&self.b.unshipped_read, format!("{} {:?}", self.b.tree, self.markers), || {
            use assay_select::rules::Facts;
            let sources: Vec<String> = self.files.iter().map(|f| f.0.clone()).filter(|p| p.ends_with(".rs")).collect();
            let texts = self.texts(&sources).ok_or("sources not read")?;
            let files: Vec<(String, String)> = sources.into_iter().zip(texts).map(|(p, t)| (p, t.unwrap_or_default())).collect();
            Ok(assay_mutate::test_only_tree(&files, &self.markers))
        })
        .unwrap_or_default()
    }
}

/// An answer that depends on `key` alone is asked once: `kept` holds the last one (one entry, never a growing store).
pub(crate) fn once<T: Clone>(kept: &std::cell::RefCell<Option<(String, T)>>, key: String, ask: impl FnOnce() -> T) -> T {
    let had = kept.borrow().as_ref().filter(|k| k.0 == key).map(|k| k.1.clone());
    had.unwrap_or_else(|| {
        let said = ask();
        *kept.borrow_mut() = Some((key, said.clone()));
        said
    })
}

impl assay_select::rules::Facts for TreeFacts<'_> {
    fn test_only(&self, path: &str) -> bool {
        self.unshipped().contains(path)
    }
    fn coverage(&self) -> Option<String> {
        // Outside a pass (`assay select`: no base) the project's coverage command never runs: it reads the state a
        // pass owns, and a query must not write it. `None` = everything, like a selector given no tree.
        self.base.filter(|b| !b.is_empty())?;
        // WARNING: about the TREE, so asked ONCE per tree and told no base: the selector runs once per distinct base,
        // and one project's map took minutes each time, 17 min before its first test (2026-12-23).
        let line = self.coverage.as_deref()?;
        once(&self.b.coverage_said, format!("{} {line}", self.b.tree), || {
            // The map diffs the whole tree by itself: told which files never ship, it sets their lines aside too.
            let only = self.unshipped().into_iter().collect::<Vec<_>>().join("\n");
            self.command(line, vec![("ASSAY_TESTS_ONLY".to_string(), only)])
        })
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
        self.check.as_deref().is_some_and(|c| self.command(c, vec![("ASSAY_BASE".to_string(), self.base.unwrap_or_default().to_string())]).is_some())
    }
}

/// `assay select <step>`: the step's choice for the paths given on stdin (a pre-commit asks it of its staged paths),
/// one line: the names, or the all-word. The bench's own selector, never a copy kept by the project (C3).
pub(crate) fn select_cmd(dir: &Path, sa: &plan::SelectArgs) -> i32 {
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
pub(crate) fn select_on(dir: &Path, sa: &plan::SelectArgs, input: &str) -> Result<String, String> {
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

pub(crate) fn names_of(tests: &[(Covered, Option<u64>)]) -> Vec<String> {
    tests.iter().map(|(c, _)| c.name.clone()).collect()
}

/// C1 `marks test`: the tests whose OWN last green saw a change they can see (the step's selector, run once per
/// distinct base, never once per test), plus the tests never green. Decision: `assay_select::groups_by_base` and
/// `chosen_in_group` (pure, tested); here only the selector calls, and the time choosing took (judged by the caller).
pub(crate) fn per_test_selection(b: &Bench, st: &StepSettings, tests: &[String], step_mark: Option<&str>) -> Result<(Vec<String>, u64), String> {
    let start = std::time::Instant::now();
    let marks = assay_select::marks_of(&b.state.read(assay_state::name::TEST_MARKS).unwrap_or_default(), &st.name);
    let groups = assay_select::groups_by_base(tests, &marks, step_mark);
    let (mut out, open) = assay_select::bounded_groups(groups, &b.tree, st.marks_bases);
    let calls = open.len();
    for (base, members) in open {
        let choice = select(b, st, Some(&base))?;
        out.extend(assay_select::chosen_in_group(&members, &choice));
    }
    let ms = start.elapsed().as_millis() as u64;
    say(&format!("selection (marks test): {} of {} tests, {calls} selector call(s), {ms} ms", out.len(), tests.len()));
    Ok((out, ms))
}

/// C1 `marks test`: the tests in `now_green` take this tree as their own last green, those in `now_red` lose
/// theirs (state `test-marks`).
pub(crate) fn write_test_marks(b: &Bench, st: &StepSettings, tests: &[String], now_green: &[String], now_red: &[String]) -> Result<(), String> {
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
pub(crate) fn write_results(b: &Bench, step: &str, outcomes: &[Outcome]) -> Result<(), String> {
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
pub(crate) fn result(dir: &Path, a: &[String]) -> i32 {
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


#[cfg(test)]
mod tests {
    use super::*;

    /// Paid 2026-12-22: a second queue step made every exception of the first one « dead », every pass refused.
    #[test]
    fn an_exception_lives_as_long_as_any_queue_step_has_its_test() {
        let c = assay_config::parse(include_str!("../../../assay.conf")).unwrap();
        let model = settings::read(&c).unwrap().steps[0].clone();
        let step = |name: &str, kind: Kind| StepSettings { name: name.into(), kind, ..model.clone() };
        let steps = [step("models", Kind::Queue), step("vm", Kind::Queue), step("static", Kind::Batch)];
        let known = queue_owners(&steps, &|s| Ok(vec![format!("{}-test", s.name)])).unwrap();
        assert!(owned(&known, "models-test") && owned(&known, "vm-test"), "each queue step's tests: {known:?}");
        assert!(!owned(&known, "static-test"), "a batch step's test is never played by the findings: {known:?}");
        assert!(queue_owners(&steps, &|_| Err("tree unreadable".into())).is_err(), "unreadable is refused, never empty");
        let twice = queue_owners(&steps, &|_| Ok(vec!["same".into()])).unwrap_err();
        assert!(twice.contains("same") && twice.contains("models") && twice.contains("vm"), "one name, one step: {twice}");
    }

    /// Paid 2026-12-23: 12 bases = the project's coverage map read 12 times, 17 min before the first test.
    #[test]
    fn coverage_is_asked_once_per_tree_whatever_the_bases() {
        use assay_select::rules::Facts;
        let d = std::env::temp_dir().join(format!("assay-coverage-once-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let (shell, line) = if cfg!(windows) { ("cmd /C", "echo %ASSAY_BASE%>> asked& echo 01-a") } else { ("sh -c", "echo \"$ASSAY_BASE\" >> asked; echo 01-a") };
        let mut s = settings::read(&assay_config::parse(include_str!("../../../assay.conf")).unwrap()).unwrap();
        s.shell = shell.split(' ').map(String::from).collect();
        let st = s.steps[0].clone();
        let mut b = Bench::new(d.clone(), State::new(&d).unwrap(), s);
        b.tree = "t1".into();
        let ask = |b: &Bench, base: &str| {
            let facts = TreeFacts { b, st: &st, base: Some(base), files: vec![], ids: Default::default(), coverage: Some(line.into()), markers: vec![], check: None, tests: Default::default() };
            facts.coverage().map(|o| o.trim().to_string())
        };
        assert_eq!((ask(&b, "B1"), ask(&b, "B2")), (Some("01-a".into()), Some("01-a".into())));
        let asked = std::fs::read_to_string(d.join("asked")).unwrap();
        assert!(asked.lines().count() == 1 && !asked.contains("B1"), "asked once, told no base: {asked:?}");
        assert_eq!(ask(&b, ""), None, "outside a pass the map is never read");
        b.tree = "t2".into();
        assert_eq!(ask(&b, "B1"), Some("01-a".into()));
        assert_eq!(std::fs::read_to_string(d.join("asked")).unwrap().lines().count(), 2, "another tree is asked again");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Paid 2026-12-23: every case and every base read the whole tree again, 1.8 s for 5 cases. Proven by taking the
    /// repository away after the first read: the same tree and step still answer, another tree or step reads again
    /// (and fails by name), and a failed read is never kept.
    #[test]
    fn a_tree_is_read_once_for_every_case_and_base() {
        let d = std::env::temp_dir().join(format!("assay-read-once-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("k")).unwrap();
        let git = |args: &[&str]| {
            let out = std::process::Command::new("git").arg("-C").arg(&d).args(args).output().unwrap();
            assert!(out.status.success(), "{args:?}");
            String::from_utf8(out.stdout).unwrap().trim().to_string()
        };
        git(&["init", "-q"]);
        std::fs::write(d.join("01-a.sh"), "# covers: k\n").unwrap();
        std::fs::write(d.join("k/Cargo.toml"), "[package]\nname = \"k\"\n").unwrap();
        git(&["add", "-A"]);
        let s = settings::read(&assay_config::parse(include_str!("../../../assay.conf")).unwrap()).unwrap();
        let mut st = s.steps[0].clone();
        (st.tests, st.covers_tag, st.manifests) = (vec!["*.sh".into()], "# covers:".into(), vec!["k/Cargo.toml".into()]);
        let mut b = Bench::new(d.clone(), State::new(&std::env::temp_dir().join(format!("assay-read-once-state-{}", std::process::id()))).unwrap(), s);
        b.tree = "no-such-tree".into();
        assert!(covered(&b, &st).is_err() && crates(&b, &st).is_err(), "an unknown tree is refused");
        assert!(b.tests_read.borrow().is_none() && b.crates_read.borrow().is_none(), "a failed read is never kept");
        b.tree = git(&["write-tree"]);
        let seen = |b: &Bench, st: &StepSettings| (names_of(&covered(b, st).unwrap()), crates(b, st).unwrap().into_iter().map(|c| c.name).collect::<Vec<_>>());
        let first = seen(&b, &st);
        assert_eq!(first, (vec!["01-a".to_string()], vec!["k".to_string()]));
        std::fs::rename(d.join(".git"), d.join("away")).unwrap();
        assert_eq!(seen(&b, &st), first, "the same tree is not read again");
        let mut other = st.clone();
        other.name = "other".into();
        assert!(covered(&b, &other).is_err() && crates(&b, &other).is_err(), "another step reads its own");
        b.tree = "t2".into();
        assert!(covered(&b, &st).is_err() && crates(&b, &st).is_err(), "another tree is read");
        let _ = std::fs::remove_dir_all(&d);
        let _ = std::fs::remove_dir_all(b.state.dir());
    }

    /// Paid 2026-12-23: a retouch of a test module replayed 104 routes. The real chain: a tree, its rules file, the
    /// project's map told which files never ship.
    #[test]
    fn a_file_that_never_ships_is_set_aside_and_named_to_the_projects_map() {
        let d = std::env::temp_dir().join(format!("assay-unshipped-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("src")).unwrap();
        let git = |args: &[&str]| {
            let out = std::process::Command::new("git").arg("-C").arg(&d).args(args).output().unwrap();
            assert!(out.status.success(), "{args:?}");
            String::from_utf8(out.stdout).unwrap().trim().to_string()
        };
        git(&["init", "-q"]);
        let (shell, map) = if cfg!(windows) { ("cmd /C", "echo %ASSAY_TESTS_ONLY%") } else { ("sh -c", "echo $ASSAY_TESTS_ONLY") };
        std::fs::write(d.join("rules.txt"), format!("tests-only #[cfg(test)]\ncoverage {map}\npath src/* coverage\ndefault all\n")).unwrap();
        std::fs::write(d.join("src/lib.rs"), "mod real;\n#[cfg(test)]\nmod proof;\n").unwrap();
        std::fs::write(d.join("src/real.rs"), "").unwrap();
        std::fs::write(d.join("src/proof.rs"), "").unwrap();
        std::fs::write(d.join("01-a.sh"), "# covers: x\n").unwrap();
        git(&["add", "-A"]);
        let mut s = settings::read(&assay_config::parse(include_str!("../../../assay.conf")).unwrap()).unwrap();
        s.shell = shell.split(' ').map(String::from).collect();
        let mut st = s.steps[0].clone();
        (st.tests, st.covers_tag, st.all_word) = (vec!["*.sh".into()], "# covers:".into(), "tout".into());
        let mut b = Bench::new(d.clone(), State::new(&std::env::temp_dir().join(format!("assay-unshipped-state-{}", std::process::id()))).unwrap(), s);
        b.tree = git(&["write-tree"]);
        let chosen = |p: &str| assay_select::choice_line(&by_rules(&b, &st, "rules.txt", &[p.to_string()], Some("base")).unwrap(), "tout");
        assert_eq!(chosen("src/proof.rs"), "", "never shipped: nothing to replay");
        assert_eq!(chosen("src/real.rs"), "src/proof.rs", "the map is asked, and told the file that never ships");
        let _ = std::fs::remove_dir_all(&d);
        let _ = std::fs::remove_dir_all(b.state.dir());
    }

    #[test]
    fn the_baseline_of_a_mutated_file_selects_by_that_file_though_nothing_differs() {
        let v = |s: &[&str]| s.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(paths_with_mutated(vec![], Some("crates/a/src/x.rs: unmutated baseline")), v(&["crates/a/src/x.rs"]), "baseline: nothing swapped, the file still selects");
        assert_eq!(paths_with_mutated(v(&["crates/a/src/x.rs"]), Some("crates/a/src/x.rs:3 == => !=")), v(&["crates/a/src/x.rs"]), "a mutant's file is never added twice");
        assert_eq!(paths_with_mutated(v(&["b.rs"]), None), v(&["b.rs"]), "no mutation: the changed paths only");
        assert_eq!(paths_with_mutated(vec![], None), Vec::<String>::new());
    }
}
