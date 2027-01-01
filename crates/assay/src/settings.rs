//! The project's `assay.conf`, read ONCE and WHOLE before any test runs (C17): a missing or malformed
//! setting refuses the bench before it touches anything.

use assay_config::{Config, Step};
use assay_mutate::Rules;
use assay_quota::Settings as Quota;

/// How a step finds its tests and plays them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    /// One command over the selection; its exit code is the verdict.
    Batch,
    /// One test at a time through the queue (foreground within the budget, the rest in the background),
    /// verdicts read from the runner's `assay:` lines. Charged to the quota.
    Queue,
    /// Run only when the fingerprint printed by `fingerprint` changed (a deployment, a build).
    Prepare,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Select {
    /// Test files matching `tests`, chosen by the paths their header covers.
    Covers,
    /// Cargo crates (`manifests`), chosen by the crate graph.
    Crates,
    /// The project's own selector: changed paths on stdin, names or `all` on stdout.
    Command(String),
    /// C34: the project's rules file (`select rules <file>`, read from the bench's tree), decided by assay.
    Rules(String),
    Always,
}

#[derive(Clone, Debug)]
pub struct StepSettings {
    pub name: String,
    pub kind: Kind,
    pub select: Select,
    pub tests: Vec<String>,
    pub manifests: Vec<String>,
    pub covers_tag: String,
    pub ceiling_tag: String,
    pub all_word: String,
    pub all_if: Vec<String>,
    pub no_effect: Vec<String>,
    /// Command line; `{tests}` = the selection, each name formatted by `test-arg` (`{}` = the name).
    pub run: String,
    pub test_arg: String,
    /// What `{tests}` becomes when everything is selected.
    pub all_args: String,
    pub budget_ms: u64,
    /// C13 `budget-revised '<proof>'`: why the budget was RAISED (cause measured, gain tried and its number).
    /// A budget higher than the one last accepted without a NEW proof is refused (`plan::budget_revision`).
    pub budget_revised: Option<String>,
    /// C13 `regress-percent N` (queue step): a green test slower than its own baseline by more than N % ends
    /// the bench RED, named (`assay_queue::regressed`). Absent = judged by the step budget alone.
    pub regress_percent: Option<u64>,
    /// Typed exceptions: `name ms`; the run elects one by printing `assay-budget <name>`.
    pub exceptions: Vec<(String, u64)>,
    pub limit_ms: u64,
    pub ceiling_ms: u64,
    /// A word whose preceding number counts tests run (`passed;`): zero counted = red (no false green).
    pub count_word: Option<String>,
    pub fingerprint: Option<String>,
    pub before: Option<String>,
    pub after: Option<String>,
    pub after_budget_ms: u64,
    pub unknown_code: Option<i32>,
    /// Steps that must run in the same bench for this one to run (e.g. a queue needs its deployment).
    pub only_with: Vec<String>,
    /// Batch step that also judges a mutation (`mutation judge`): its red `red-word` = mutation seen.
    pub judges_mutation: bool,
    pub red_word: Option<String>,
    /// Queue step: foreground time kept for the step's own preparation, out of its budget.
    pub reserve_ms: u64,
    /// Queue step whose tests each play on their OWN throwaway copy of the system, several at once (`isolated
    /// 'reason'`): no test can leave anything to the next, so a run of slow tests is LOAD, never a contagion (C28).
    pub isolated: Option<String>,
    /// Queue step: tests its runner plays AT ONCE (`lanes N`, default 1; given to the runner as `ASSAY_LANES`, the one
    /// source): the foreground is planned and judged in WALL time (C4, C13).
    pub lanes: usize,
    /// Queue step `foreground all`: every selected test runs in the foreground, the pass gives every verdict (C4).
    pub foreground_all: bool,
    /// C39 `on-request '<reason>'` (queue step): plays only when `--steps` names it, whole and here (`on_request.rs`).
    pub on_request: Option<String>,
    /// C1 level of the last-green mark (`marks test|step`, queue step): `test` (DEFAULT) = each test diffs from its OWN
    /// last green, one red never makes every other test replay; `step` = one mark for the whole step (the old level).
    pub per_test_marks: bool,
    /// C1 `marks-bases N` (queue step, default `assay_select::MAX_BASES`, 0 refused): at most N selector calls per
    /// pass; past them the smaller groups replay whole. Lower = cheaper selection, more replays.
    pub marks_bases: usize,
    /// C36 `remote <template>`: WHERE the step's FOREGROUND runs go (`{run}` = the command line as one shell
    /// word, `remote::remote_line`); absent = here. Refused without `{run}` (`remote::remote_refusal`). `None` under
    /// `remote-for background` (`remote::remote_split`): the foreground reads THIS field only.
    pub remote: Option<String>,
    /// C36: where the DETACHED QUEUE's runs go: `remote`, under `remote-for all` (default) or `background`.
    pub remote_background: Option<String>,
    /// C36 `remote-limit`: milliseconds of ONE remote call, required with `remote` (`remote::remote_limit_of`).
    pub remote_limit_ms: Option<u64>,
    /// C36 `remote-superseded`: the age (ms) under which a remote queue call ends for a newer tree (`remote::still_wanted`).
    pub remote_superseded_ms: Option<u64>,
    /// C36 `remote-start`: milliseconds a call waits for a machine before the queue plays here (`remote::no_machine`).
    pub remote_start_ms: Option<u64>,
    /// C36 `remote-check`: the command asked here before each call of the detached queue (`cause::not_sent`).
    pub remote_check: Option<String>,
}

impl StepSettings {
    /// C36, C5: the detached queue plays on another machine than the foreground: its times are not this one's.
    pub fn queue_elsewhere(&self) -> bool {
        self.remote_background.is_some() && self.remote.is_none()
    }

    /// C36: this step once no remote machine took its queue: everything plays here, by the rules of a local queue.
    pub fn here(self) -> StepSettings {
        StepSettings { remote: None, remote_background: None, remote_superseded_ms: None, ..self }
    }
}

#[derive(Clone, Debug)]
pub struct Settings {
    pub shell: Vec<String>,
    pub quota: Quota,
    pub first_rank_budgets: u64,
    /// C10 `red-message-chars N` (default `assay_queue::MESSAGE_CHARS`, 0 refused): how much of a red message is
    /// kept, so a flaky test keeps the whole cause its red named.
    pub red_message_chars: usize,
    pub neutral: Vec<String>,
    pub work_list: String,
    pub work_item: String,
    pub refusal_skips: Vec<String>,
    /// C19 `cause-words`: what opens the line of a cause in a command's output (`cause::of`).
    pub cause_words: Vec<String>,
    pub order_skips: Vec<String>,
    pub on_exit: Option<String>,
    pub detach: Vec<String>,
    /// C11: command printing a FROZEN copy of the tree the background queue plays (last line = its folder).
    pub background_copy: Option<String>,
    /// C13: command naming the foreign heavy work running now (one line each, nothing = none), read at each step's
    /// start and when it overruns: a step over its budget BESIDE foreign load is LOAD (bench UNKNOWN), never SLOW.
    pub load_check: Option<String>,
    pub idle_seconds: u64,
    pub idle: Option<String>,
    pub mutate: Rules,
    pub mutate_paths: Vec<String>,
    pub mutate_first: Option<String>,
    pub mutate_history: u64,
    /// The commit mutations start from while no proof exists (`mutate-from`); none = the whole code (C14).
    pub mutate_from: Option<String>,
    /// Paths whose commits make the history window (`mutate-history-paths`, default `mutate-paths`).
    pub mutate_history_paths: Vec<String>,
    /// C14: the folder of the bench's own copy where mutants play (`mutate-copy`; default: `mutants` beside the
    /// bench state, `plan::mutants_copy`). Never the working folder.
    pub mutate_copy: Option<String>,
    /// C14: `NAME=value` given to every command played in that copy (`mutate-env`), e.g. its own build folder.
    pub mutate_env: Vec<(String, String)>,
    pub blind_note: String,
    /// C41: the declared defects each test must have been seen red on (`defects`, `defects-proof`, `defects-when`, `defects-no-proof`).
    pub defects: Option<crate::defects::Policy>,
    /// C28: what a test did beyond its verdict, and what to do about it.
    pub findings: assay_findings::Policy,
    /// C28: command naming each stale artifact (one line each, empty = fresh), run before any step.
    pub stale_check: Option<String>,
    /// C28: command that rebuilds what `stale_check` named (`stale=repair`).
    pub stale_repair: Option<String>,
    pub steps: Vec<StepSettings>,
}

fn opt(s: &Step, name: &str) -> Option<String> {
    s.text(name).ok().map(str::to_string)
}

/// `NAME=value` words; a word without `=` or with an empty name is refused by name (C17).
fn assignments(words: &[String], name: &str) -> Result<Vec<(String, String)>, String> {
    words
        .iter()
        .map(|w| match w.split_once('=') {
            Some((k, v)) if !k.is_empty() => Ok((k.to_string(), v.to_string())),
            _ => Err(format!("REFUSED: assay.conf `{name}` takes NAME=value words, not \"{w}\"")),
        })
        .collect()
}

fn pairs(words: &[String], name: &str) -> Result<Vec<(String, String)>, String> {
    if words.len() % 2 != 0 {
        return Err(format!("REFUSED: assay.conf `{name}` takes pairs (from to)"));
    }
    Ok(words.chunks(2).map(|p| (p[0].clone(), p[1].clone())).collect())
}

fn step(s: &Step, shell: &[String]) -> Result<StepSettings, String> {
    let kind = match s.text("kind")? {
        "batch" => Kind::Batch,
        "queue" => Kind::Queue,
        "prepare" => Kind::Prepare,
        k => return Err(format!("REFUSED: step {}: kind \"{k}\" is not batch, queue or prepare", s.name)),
    };
    let select = match (&kind, s.text("select")) {
        (Kind::Prepare, _) => Select::Always,
        (_, Ok("covers")) => Select::Covers,
        (_, Ok("crates")) => Select::Crates,
        (_, Ok("always")) => Select::Always,
        (_, Ok(c)) if c.starts_with("command ") => Select::Command(c["command ".len()..].trim().to_string()),
        (_, Ok(c)) if c.starts_with("rules ") => Select::Rules(c["rules ".len()..].trim().to_string()),
        (_, Ok(c)) => return Err(format!("REFUSED: step {}: select \"{c}\" is not covers, crates, always, command <line> or rules <file>", s.name)),
        (_, Err(e)) => return Err(e),
    };
    let needs = |k: &str| s.text(k).map(str::to_string);
    // A tag or a word: ONE word, quotes allowed (`'# covers:'`: a `#` outside quotes opens a comment).
    let word = |k: &str| match s.words(k).as_slice() {
        [w] => Ok(w.clone()),
        _ => Err(format!("REFUSED: step {}: `{k}` takes one word (quote it if it holds a space or a #)", s.name)),
    };
    // A crate queue has no test file, hence no header: its tags are only asked of file tests.
    let covers = matches!(select, Select::Covers) || (kind == Kind::Queue && !matches!(select, Select::Crates));
    let exceptions = pairs(&s.words("exceptions"), "exceptions")?
        .into_iter()
        .map(|(n, v)| v.parse().map(|ms| (n.clone(), ms)).map_err(|_| format!("REFUSED: step {}: exception {n} is not a whole number", s.name)))
        .collect::<Result<_, _>>()?;
    let remote_for = crate::remote::remote_for_of(&s.name, opt(s, "remote-for").as_deref(), s.has("remote"), matches!(kind, Kind::Queue))?;
    let remote = match opt(s, "remote") {
        None => None,
        Some(t) => match crate::remote::remote_refusal(&s.name, &t, shell) {
            Some(refusal) => return Err(refusal),
            None => Some(t),
        },
    };
    let remote_limit_ms = crate::remote::remote_limit_of(&s.name, remote.is_some(), opt(s, "remote-limit").as_deref())?;
    let remote_superseded_ms = crate::remote::superseded_of(&s.name, remote.is_some() && matches!(kind, Kind::Queue), opt(s, "remote-superseded").as_deref())?;
    let remote_start_ms = crate::remote::start_of(&s.name, remote.is_some() && matches!(kind, Kind::Queue), remote_limit_ms, opt(s, "remote-start").as_deref())?;
    let remote_check = crate::remote::check_of(&s.name, remote.is_some() && matches!(kind, Kind::Queue), opt(s, "remote-check"))?;
    let (remote, remote_background) = crate::remote::remote_split(remote, remote_for);
    let on_request = match (s.has("on-request"), &kind) {
        (false, _) => None,
        (true, Kind::Queue) if s.has("remote") => return Err(format!("REFUSED: step {}: `on-request` plays here, it takes no `remote`", s.name)),
        (true, Kind::Queue) => match s.words("on-request").join(" ") {
            r if !r.trim().is_empty() => Some(r),
            _ => return Err(format!("REFUSED: step {}: `on-request` takes its reason (why no bench plays it by itself)", s.name)),
        },
        (true, _) => return Err(format!("REFUSED: step {}: `on-request` is for a queue step", s.name)),
    };
    Ok(StepSettings {
        name: s.name.clone(),
        select: select.clone(),
        tests: s.words("tests"),
        manifests: s.words("manifests"),
        covers_tag: if covers { word("covers-tag")? } else { String::new() },
        ceiling_tag: if kind == Kind::Queue && covers { word("ceiling-tag")? } else { String::new() },
        // The project's "everything" word: in test headers (covers) AND in a selector's answer (command).
        all_word: if covers || matches!(select, Select::Command(_) | Select::Rules(_)) { word("all-word")? } else { String::new() },
        all_if: s.words("all-if"),
        no_effect: s.words("no-effect"),
        run: needs("run")?,
        test_arg: opt(s, "test-arg").unwrap_or_else(|| "{}".into()),
        all_args: opt(s, "all-args").unwrap_or_default(),
        budget_ms: s.number("budget")?,
        budget_revised: match s.has("budget-revised") {
            false => None,
            true => match s.words("budget-revised").join(" ") {
                r if !r.trim().is_empty() => Some(r),
                _ => return Err(format!("REFUSED: step {}: `budget-revised` takes its proof (cause measured, gain tried and its number)", s.name)),
            },
        },
        regress_percent: match (s.has("regress-percent"), &kind) {
            (false, _) => None,
            (true, Kind::Queue) => Some(s.number("regress-percent")?),
            (true, _) => return Err(format!("REFUSED: step {}: `regress-percent` is for a queue step (tests with their own baseline)", s.name)),
        },
        exceptions,
        limit_ms: s.number("limit")?,
        ceiling_ms: if kind == Kind::Queue { s.number("ceiling")? } else { 0 },
        count_word: opt(s, "count-word"),
        fingerprint: if kind == Kind::Prepare { Some(needs("fingerprint")?) } else { None },
        before: opt(s, "before"),
        after: opt(s, "after"),
        after_budget_ms: if s.has("after") { s.number("after-budget")? } else { 0 },
        unknown_code: if s.has("unknown-code") { Some(s.number("unknown-code")? as i32) } else { None },
        only_with: s.words("only-with"),
        judges_mutation: s.text("mutation") == Ok("judge"),
        red_word: opt(s, "red-word"),
        reserve_ms: if kind == Kind::Queue { s.number("reserve")? } else { 0 },
        isolated: match (s.has("isolated"), &kind) {
            (false, _) => None,
            // Its words, quotes taken off (`'a reason'` reads `a reason`), never the raw text.
            (true, Kind::Queue) => match s.words("isolated").join(" ") {
                r if !r.trim().is_empty() => Some(r),
                _ => return Err(format!("REFUSED: step {}: `isolated` takes its reason (how each test gets its own system)", s.name)),
            },
            (true, _) => return Err(format!("REFUSED: step {}: `isolated` is for a queue step (tests that play one after another)", s.name)),
        },
        lanes: match (s.has("lanes"), &kind) {
            (false, _) => 1,
            (true, Kind::Queue) => match s.number("lanes")? {
                0 => return Err(format!("REFUSED: step {}: `lanes` is 1 at least (tests played at once)", s.name)),
                n => n as usize,
            },
            (true, _) => return Err(format!("REFUSED: step {}: `lanes` is for a queue step", s.name)),
        },
        foreground_all: match (opt(s, "foreground").as_deref(), &kind) {
            (None, _) => on_request.is_some(),
            (Some("all"), Kind::Queue) => true,
            (Some("all"), _) => return Err(format!("REFUSED: step {}: `foreground all` is for a queue step", s.name)),
            (Some(o), _) => return Err(format!("REFUSED: step {}: `foreground {o}`: the one value is `all`", s.name)),
        },
        per_test_marks: match (opt(s, "marks").as_deref(), &kind) {
            (None, Kind::Queue) | (Some("test"), Kind::Queue) => true,
            (None, _) | (Some("step"), _) => false,
            (Some("test"), _) => return Err(format!("REFUSED: step {}: `marks test` is for a queue step (one test = one mark)", s.name)),
            (Some(o), _) => return Err(format!("REFUSED: step {}: `marks {o}`: the values are `test` (default) or `step`", s.name)),
        },
        remote,
        remote_background,
        remote_limit_ms,
        remote_superseded_ms,
        remote_start_ms,
        remote_check,
        on_request,
        // C1: at most this many selector calls per pass at the `marks test` level (default MAX_BASES).
        marks_bases: match (s.has("marks-bases"), &kind) {
            (false, _) => assay_select::MAX_BASES,
            (true, Kind::Queue) => match s.number("marks-bases")? {
                0 => return Err(format!("REFUSED: step {}: `marks-bases` is 1 at least (selector calls per pass)", s.name)),
                n => n as usize,
            },
            (true, _) => return Err(format!("REFUSED: step {}: `marks-bases` is for a queue step (per-test marks)", s.name)),
        },
        kind,
    })
}

pub fn read(c: &Config) -> Result<Settings, String> {
    if c.steps.is_empty() {
        return Err("REFUSED: assay.conf declares no step".into());
    }
    let shell = c.words("shell");
    if shell.is_empty() {
        return Err("REFUSED: setting \"shell\" missing from assay.conf (project)".into());
    }
    let steps = c.steps.iter().map(|s| step(s, &shell)).collect::<Result<Vec<_>, _>>()?;
    for s in &steps {
        // A step's marker is a state file named after it: a step called like a state file would overwrite it.
        assay_state::Name::step(&s.name)?;
        if let Some(u) = s.only_with.iter().find(|u| !steps.iter().any(|t| &t.name == *u)) {
            return Err(format!("REFUSED: step {}: only-with names unknown step {u}", s.name));
        }
    }
    let ratio = c.number("ratio")?;
    // WARNING `quota` has no default (C7): `on` or `off`, anything else refused by name.
    let enforced = match c.text("quota")? {
        "on" => true,
        "off" => false,
        v => return Err(format!("REFUSED: setting \"quota\" is `on` or `off`, not `{v}`")),
    };
    if ratio == 0 {
        return Err("REFUSED: ratio 0 would mean an endless quota".into());
    }
    let detach = c.words("detach");
    if detach.is_empty() {
        return Err("REFUSED: setting \"detach\" missing from assay.conf (`native`, or a command prefix)".into());
    }
    let has_queue = steps.iter().any(|s| s.kind == Kind::Queue);
    // C28: every kind of finding declared with its mode (never a default); the slowness settings only when
    // contagion is judged; a stale-check only when stale is judged, its repair only in `repair` mode.
    let slow = match (c.text("slow-factor").is_ok(), c.text("slow-run").is_ok()) {
        (false, false) => None,
        _ => Some((c.number("slow-factor")?, c.number("slow-run")?)),
    };
    let findings = assay_findings::policy(&c.words("findings"), slow, &c.words("repairs"), &c.words("findings-allow"))?.with_repairs_red(&c.words("repairs-red"))?;
    let stale_mode = findings.mode(assay_findings::Kind::Stale);
    let stale_check = c.text("stale-check").ok().map(str::to_string);
    let stale_repair = c.text("stale-repair").ok().map(str::to_string);
    match (stale_mode, &stale_check, &stale_repair) {
        (assay_findings::Mode::Off, Some(_), _) | (assay_findings::Mode::Off, _, Some(_)) => {
            return Err("REFUSED: stale-check or stale-repair set while stale=off: they would change nothing".into());
        }
        (m, None, _) if m != assay_findings::Mode::Off => return Err("REFUSED: findings: stale is judged, `stale-check` is required".into()),
        (assay_findings::Mode::Repair, _, None) => return Err("REFUSED: findings: stale=repair, `stale-repair` is required".into()),
        (m, _, Some(_)) if m != assay_findings::Mode::Repair => return Err("REFUSED: stale-repair set while stale is not `repair`: it would change nothing".into()),
        _ => {}
    }
    let settings = Settings {
        findings,
        stale_check,
        stale_repair,
        shell,
        quota: Quota { ratio, full: c.number("full")? as i64, enforced },
        first_rank_budgets: if has_queue { c.number("first-rank-budgets")? } else { 0 },
        red_message_chars: red_message_chars(&c)?,
        neutral: c.words("neutral"),
        work_list: c.text("work-list")?.to_string(),
        work_item: c.text("work-item")?.to_string(),
        refusal_skips: c.words("refusal-skips"),
        cause_words: crate::cause::words(c.text("cause-words").is_ok(), c.words("cause-words"))?,
        order_skips: c.words("order-skips"),
        on_exit: c.text("on-exit").ok().map(str::to_string),
        background_copy: c.text("background-copy").ok().map(str::to_string),
        load_check: c.text("load-check").ok().map(str::to_string),
        detach,
        idle_seconds: if c.text("idle").is_ok() { c.number("idle-seconds")? } else { 0 },
        idle: c.text("idle").ok().map(str::to_string),
        mutate: Rules {
            swaps: pairs(&c.words("mutate-swaps"), "mutate-swaps")?,
            drops: c.words("mutate-drops"),
            skip_lines: c.words("mutate-skip-lines"),
            skip_containing: c.words("mutate-skip-containing"),
            chain_swaps: c.words("mutate-chain-swaps"),
            binding_words: c.words("mutate-binding-words"),
            test_files: c.words("mutate-test-files"),
            test_marker: c.words("mutate-test-marker").into_iter().next(),
        },
        mutate_paths: c.words("mutate-paths"),
        mutate_history_paths: match c.words("mutate-history-paths") { w if w.is_empty() => c.words("mutate-paths"), w => w },
        mutate_first: c.text("mutate-first").ok().map(str::to_string),
        mutate_copy: c.text("mutate-copy").ok().map(str::to_string),
        mutate_from: c.text("mutate-from").ok().map(str::to_string),
        mutate_env: assignments(&c.words("mutate-env"), "mutate-env")?,
        mutate_history: if c.words("mutate-swaps").is_empty() { 0 } else { c.number("mutate-history")? },
        blind_note: c.text("blind-note").map(str::to_string).unwrap_or_default(),
        defects: crate::defects::policy(c.text("defects").ok(), c.text("defects-proof").ok(), c.text("defects-when").ok(), c.words("defects-no-proof"))?,
        steps,
    };
    // C17: a setting nothing reads changes nothing: refused by name (a global setting written after a `step`
    // line belongs to that step; a typo is a new name).
    let unread = c.unread();
    if !unread.is_empty() {
        return Err(format!("REFUSED: assay.conf: setting(s) read by nothing: {} (a project setting written after a `step` line belongs to that step)", unread.join(", ")));
    }
    Ok(settings)
}

/// C10: `red-message-chars N`, absent = `assay_queue::MESSAGE_CHARS`; 0 would keep no evidence at all: refused.
fn red_message_chars(c: &assay_config::Config) -> Result<usize, String> {
    if c.text("red-message-chars").is_err() {
        return Ok(assay_queue::MESSAGE_CHARS);
    }
    match c.number("red-message-chars")? {
        0 => Err("REFUSED: `red-message-chars` is 1 at least (a red kept without its evidence explains nothing)".into()),
        n => Ok(n as usize),
    }
}

impl Settings {
    /// The step named `name`, or none: the ONE lookup of a step by name (C17), never a `find` copied at each command.
    pub fn step(&self, name: &str) -> Option<&StepSettings> {
        self.steps.iter().find(|x| x.name == name)
    }
}

#[cfg(test)]
mod step_tests {
    /// A step is found by its exact name only. Sabotage: `==` turned to `!=` hands the other step.
    #[test]
    fn a_step_is_found_by_its_exact_name_and_only_it() {
        let s = super::read(&assay_config::parse(include_str!("../../../assay.conf")).unwrap()).unwrap();
        assert_eq!(s.step("build").map(|x| x.name.as_str()), Some("build"));
        assert_eq!(s.step("test").map(|x| x.name.as_str()), Some("test"));
        assert!(s.step("tes").is_none() && s.step("").is_none(), "a near name is no step");
    }

    /// C36: a `remote` step under a shell whose quoting nobody proved is refused when the settings are read.
    #[test]
    fn a_remote_step_needs_a_shell_whose_quoting_is_known() {
        let conf = |shell: &str, remote: &str| {
            let text = include_str!("../../../assay.conf").replacen("shell sh -c", shell, 1).replacen("select crates\n", &format!("select crates\n{remote}"), 1);
            super::read(&assay_config::parse(&text).unwrap()).map(|_| ())
        };
        let remote = "remote ssh h {run}\nremote-limit 1000\n";
        assert_eq!((conf("shell sh -c", remote), conf("shell cmd /C", remote)), (Ok(()), Ok(())));
        assert_eq!(conf("shell fish -c", ""), Ok(()), "no remote: any shell");
        assert!(conf("shell fish -c", remote).unwrap_err().contains("`shell fish -c`"));
    }

    /// A rules step without a covers tag still reads its all-word (its answer may be it). Sabotage: `||` turned `&&`.
    #[test]
    fn a_rules_step_reads_its_all_word_without_a_covers_tag() {
        let text = include_str!("../../../assay.conf").replacen("select crates\n", "select rules r.txt\nall-word tout\n", 1);
        let s = super::read(&assay_config::parse(&text).unwrap()).unwrap();
        assert_eq!(s.step("build").map(|x| x.all_word.as_str()), Some("tout"));
    }
}
