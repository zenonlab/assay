//! `assay`: the bench. It only assembles the crates; every decision is in a crate with its tests.
//!   assay run [--steps a,b] [--mutate auto|defects|<test>] [--again <step>:<test>,...]   the bench (exit 0 green, 1 red, 2 refused,
//!                                                     3 unknown, 4 quota refusal: C15)
//!   assay start [run options]                         the bench detached, log in the state directory
//!   assay status                                      verdict, reds, ORDER and END of the detached bench
//!   assay proven [--steps a,b]                        every test's green still holds for HEAD, or which do not (C38)
//!   assay stop                                        ends the detached bench and every program it started (C31)
//!   assay background <root> <step>                    plays the background queue (started by `run`;
//!                                                     the root is passed: `plan::detached_args`)
//!   assay flaky-fixed <test> "<cause>"               clears a flaky test with its written cause (C10)
//!   assay known <SETTINGS.md|->                       the settings of assay.conf another assay does not read (C36)
//!   assay cause                                       the cause written in the output on stdin (C19)
//!   assay each '<command with {}>' <name>...      the runner protocol, the command once per name (a step's run)
//!   assay between <step> <test|->                     the probe read after a test, on stdin: judged, repaired (C28)
//!   assay check                                       reads assay.conf whole, runs nothing
//!   assay init                                        writes assay.conf from the one template (C29)
//! WARNING: the configuration is read WHOLE before anything runs (C17); every exit path goes through
//! `finish` (mutation restored, quota paid, full suite queued, background started, `on-exit` run).

mod agent;
mod cause;
mod init;
mod joined;
#[cfg(test)]
mod old_bench;
mod plan;
mod remote;
mod settings;
mod commands;
mod defects;
mod defects_queue;
mod detached;
mod mutation;
mod on_request;
mod passes;
mod proven;
mod reads;
#[cfg(test)]
mod scratch;
mod selection;
mod steps;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use assay_queue::{Memory, Request};
use assay_select::rules::Facts as _;
use assay_select::{Choice, Covered, Crate};
use assay_state::{Outcome, State, Verdict};
use settings::{Kind, Select, Settings, StepSettings};

use plan::{Fate, GREEN, QUOTA, RED, REFUSED, UNKNOWN};
use commands::*;
use detached::*;
use mutation::*;
use passes::*;
use selection::*;
use steps::*;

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
    /// The tree the last declared defect was built from (C41): the next build starts from it, never from the green mark.
    built_from: Option<String>,
    queue_step: Option<String>,
    /// The queue steps this bench chose: its full suite is all of them (C12).
    queue_steps: Vec<String>,
    /// C19: the queue steps that gave no verdict, each with its runner's last word.
    unknown: Vec<String>,
    /// The steps of this bench (`ASSAY_STEPS`, space-separated): a command can tell which others run with it.
    steps: String,
    /// C28: every finding line of this bench, recalled before the verdict.
    findings: Vec<String>,
    /// C14: what the steps made of the mutant under play (none yet = nobody saw it).
    fate: Option<Fate>,
    /// C14: how the last step that gave NO verdict ended (cut at its limit, target unreachable), read by the baseline.
    unjudged: Option<String>,
    /// C14: `(step, test)` already green on the original code in this run: the baseline of the next file leaves them out.
    sane: std::collections::BTreeSet<(String, String)>,
    /// C14: the tests that played the mutant under play (`{tests}` of `blind-note`).
    mutant_tests: String,
    /// C11: the kernel lock held while `front` exists (released on exit or death): what the queue reads.
    front_lock: Option<assay_os::Lock>,
    /// C14: what every command sees while mutants play in the bench's copy (`mutate-env`, the copy's own index).
    copy_env: Vec<(String, String)>,
    /// C14: true while the mutants play: a command then never sees a caller's git repository.
    in_copy: bool,
    /// C1 `--again`: `(step, test)` replayed on this pass whatever changed (`plan::again_of`).
    again: Vec<(String, String)>,
    /// C13: this bench's slot among the machine's live benches (`join_machine`); None in unit tests and when no
    /// slot could be taken (said).
    machine: Option<assay_os::MachineBench>,
    /// C34: the project's coverage answer for the tree under test (`selection::once`), asked once whatever the bases.
    coverage_said: std::cell::RefCell<Option<(String, Option<String>)>>,
    /// C3: the step's test headers and crates of the tree under test, read once whatever the bases and the cases
    /// (`selection::read_once`).
    tests_read: std::cell::RefCell<Option<(String, selection::Tests)>>,
    crates_read: std::cell::RefCell<Option<(String, Vec<Crate>)>>,
    /// C34 `tests-only`: the files of the tree under test that never ship, read once.
    unshipped_read: std::cell::RefCell<Option<(String, std::collections::BTreeSet<String>)>>,
}

impl Bench {
    /// The ONE way to build a bench: every field starts empty, the run fills it (a literal per command drifted).
    fn new(root: PathBuf, state: State, s: Settings) -> Bench {
        Bench { root, state, s, tree: String::new(), key: String::new(), slow: vec![], load: vec![], load_start: String::new(), remeasure: vec![], played: vec![], mutation: None, mutation_base: None, built_from: None, queue_step: None, queue_steps: vec![], unknown: vec![], steps: String::new(), findings: vec![], fate: None, unjudged: None, sane: Default::default(), mutant_tests: String::new(), front_lock: None, copy_env: vec![], in_copy: false, again: vec![], machine: None, coverage_said: Default::default(), tests_read: Default::default(), crates_read: Default::default(), unshipped_read: Default::default() }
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
/// step's `limit` here (C36, `remote::call_limit`).
fn shell_queue(b: &Bench, st: &StepSettings, line: &str, remote: Option<&str>) -> Result<assay_os::Ran, String> {
    shell_queue_while(b, st, line, remote, &|| true)
}

/// `shell_queue`, as long as `wanted` says yes (C36: the detached queue's remote call, superseded by a newer tree).
fn shell_queue_while(b: &Bench, st: &StepSettings, line: &str, remote: Option<&str>, wanted: &dyn Fn() -> bool) -> Result<assay_os::Ran, String> {
    let mut env = vec![("ASSAY_LANES".to_string(), st.lanes.to_string())];
    env.extend(remote.and(st.remote_start_ms).map(|ms| (remote::REMOTE_START_VAR.to_string(), ms.to_string())));
    shell_while(b, line, remote::call_limit(remote, st.limit_ms, st.remote_limit_ms), env, wanted)
}

/// Every project command sees the bench's tree, state folder and steps; a selector also sees its base.
fn shell_with(b: &Bench, line: &str, limit_ms: u64, env: Vec<(String, String)>) -> Result<assay_os::Ran, String> {
    shell_while(b, line, limit_ms, env, &|| true)
}

fn shell_while(b: &Bench, line: &str, limit_ms: u64, mut env: Vec<(String, String)>, wanted: &dyn Fn() -> bool) -> Result<assay_os::Ran, String> {
    env.extend([
        ("ASSAY_TREE".to_string(), b.tree.clone()),
        ("ASSAY_STATE".to_string(), b.state.dir().join("").display().to_string()),
        ("ASSAY_STEPS".to_string(), b.steps.clone()),
    ]);
    env.extend(b.copy_env.iter().cloned());
    // C14: during a mutation every project command (the selector first) knows the broken file.
    env.extend(plan::mutation_env(b.mutation.as_deref()));
    let without: &[&str] = if b.in_copy { &assay_git::TIED_VARS } else { &[] };
    assay_os::run_while(wanted, without, &b.s.shell, line, &b.root, &env, Duration::from_millis(limit_ms))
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

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let dir = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let code = match args.first().map(String::as_str) {
        Some("run") => run(&dir, &args[1..]),
        Some("start") => start(&dir, &args[1..]),
        Some("body") if args.len() >= 3 => body(Path::new(&args[1]), &args[2], &args[3..]),
        Some("status") => status(&dir),
        Some("stop") => stop(&dir),
        Some("wait") => wait(&dir, &args[1..]),
        // C30: a verdict is asked by test AND tree, never read in a log.
        Some("result") => result(&dir, &args[1..]),
        // C38: does a green still hold for every test of the committed tree (asked before a publication)?
        Some("proven") => proven::proven(&dir, &args[1..]),
        // C41: which tests were never seen red on their declared defect?
        Some("defects") => defects::defects(&dir, &args[1..]),
        Some("next") => next(&dir),
        // C36: a remote template asks both here: does the assay over there read this project, why did its log end?
        Some("known") => known(&dir, &args[1..]),
        Some("cause") => cause::command(&dir, &args[1..]),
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
        // C40: which files of a folder a program opened, asked to the kernel.
        Some("reads") => reads::reads(&args[1..]),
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
            say("usage: assay run [--steps a,b] [--mutate auto|defects|<test>] [--again <step>:<test>,...] | start [run options] | status | wait [<seconds>] | result <step> <test> --tree <tree> | proven [--steps a,b] | defects [--placed] | known <SETTINGS.md|-> | cause | next | flaky-fixed <test> \"<cause>\" | between <step> <test|-> | each '<command with {}>' <name>... | check | init | agent <pre|post|post-failure|stop|start> [--harness h] | gates [--only a,b | --skip a,b | --list] | copies [--min-lines N] [--min-tokens N] [--ignore a,b*] [--list] <path>... | locks [<script>...] | reads <folder> <list> -- <program>... | model <model.tla>...");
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
        // The binary's whole code: main.rs before its tests, then EVERY module it declares (a module left out would
        // hide a `save(` outside the lock): the count of `mod` lines is checked, a new module must be read here.
        let src = include_str!("main.rs");
        let modules = [include_str!("agent.rs"), include_str!("cause.rs"), include_str!("defects.rs"), include_str!("defects_queue.rs"), include_str!("init.rs"), include_str!("joined.rs"), include_str!("mutation.rs"), include_str!("old_bench.rs"), include_str!("on_request.rs"), include_str!("plan.rs"), include_str!("proven.rs"), include_str!("reads.rs"), include_str!("remote.rs"), include_str!("settings.rs"), include_str!("selection.rs"), include_str!("steps.rs"), include_str!("passes.rs"), include_str!("detached.rs"), include_str!("commands.rs"), include_str!("scratch.rs")];
        let code = [&src[..src.find("mod tests {").unwrap()], &modules.concat()].concat();
        let code = code.as_str();
        let declared = src[..src.find("mod tests {").unwrap()].lines().filter(|l| l.starts_with("mod ")).count();
        assert_eq!(declared, modules.len(), "every module of the binary is read");
        assert_eq!(code.matches("save(").count() - code.matches("fn save(").count(), 1, "the memory is saved only inside with_memory");
        for f in ["fn write_results", "fn write_proof", "fn write_test_marks", "fn with_memory"] {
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
        // 🛑 The answer that ended the wait is the one judged: read once more, a new fork answers « held » (2027-01-01).
        let mut seen = front_holder(&st);
        while seen != Some(false) && t.elapsed() < std::time::Duration::from_secs(2) {
            std::thread::yield_now();
            seen = front_holder(&st);
        }
        assert_eq!(seen, Some(false), "a dead bench's front is free");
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
        let ran = |code| assay_os::Ran { code, timed_out: false, millis: 1, short_of_cores: None, called_off: false, output: String::new() };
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
        // C14 (17/12/2026): a mutant's step rebuilds what the mutant broke: its time says nothing of the step's, and
        // « the bench ends RED » was said by runs that ended 0.
        b.load_start.clear();
        b.mutation = Some("x.rs:1 a => b".into());
        assert_eq!(hold(&mut b, "test", "foreground", 31, 30), crate::plan::Budget::Mutant);
        assert_eq!((b.slow.len(), b.load.len()), (1, 1), "a mutant's time is neither SLOW nor LOAD");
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
        // « Alone » is judged on a folder no other bench ever joined: in this binary, a neighbour test that spawns
        // keeps a copy of a dropped slot's lock until its exec (macOS CI, 2026-12-22), so « freed right after the
        // drop » is never exact here. The release itself is proven alone in assay-os `tests/bench_slots.rs`.
        drop(other);
        b.machine = Some(assay_os::join_machine(&d.join("alone"), "admit").unwrap());
        assert_eq!(hold(&mut b, "test", "foreground", 41, 40), crate::plan::Budget::Slow, "alone again: an overrun is SLOW");
        // A machine far below its usual pace is load too, named (23/12/2026). Sabotage: `hold` without `slow_now`.
        std::fs::write(d.join("alone").join("pace"), "1 1\n".repeat(9)).unwrap();
        assert_eq!(hold(&mut b, "test", "foreground", 41, 40), crate::plan::Budget::Load, "a slow machine is no slow test");
        assert!(b.load[1].contains("beside a slow machine (computing takes"), "{:?}", b.load);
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
            let step = |name: &str, tests: &str, run: &str| format!("step {name}\nkind queue\nselect covers\ntests {tests}\ncovers-tag '# covers:'\nceiling-tag '# seconds:'\nall-word all\nrun {run}\nunknown-code 3\nbudget 1000\nreserve 0\nceiling 1000\nlimit 20000\n");
            let conf = format!("shell {shell}\nratio 30\nfull 1\nquota on\nfindings state=off contagion=off mute=off stale=off\ndetach native\nwork-list todo\nwork-item -\nfirst-rank-budgets 4\n{}{}", step("other", "*.o", "exit 3"), step("q", "*.q", run));
            std::fs::write(d.join("assay.conf"), conf).unwrap();
            for f in ["a.q", "b.q", "c.o"] {
                std::fs::write(d.join(f), "# covers: x\n# seconds: 1\n").unwrap();
            }
            std::fs::create_dir_all(d.join(".git/assay")).unwrap();
            std::fs::write(d.join(".git/assay/queued"), "c\na\nb\n").unwrap();
            // Started by the step whose target is unreachable: its test waits, the other step's tests play (2026-12-22).
            assert_eq!(background(&d, "other"), super::GREEN);
            let queued = std::fs::read_to_string(d.join(".git/assay/queued")).unwrap_or_default();
            let journal = std::fs::read_to_string(d.join(".git/assay/background.journal")).unwrap_or_default();
            let _ = std::fs::remove_dir_all(&d);
            (queued.split_whitespace().map(str::to_string).collect::<Vec<_>>(), journal)
        };
        let (left, journal) = play("edit", "echo x> f-{tests}.txt && echo assay: {tests} green 1");
        assert_eq!(left, ["c", "b"], "the test after the edit kept, never played on a stale tree");
        assert!(journal.contains("queue stopped: the folder"), "{journal}");
        let (left, journal) = play("same", "echo assay: {tests} green 1");
        assert_eq!(left, ["c"], "same tree: every test of the step that plays, by ITS runner; the stopped step keeps its own");
        assert!(journal.contains("queue stopped before c: no output") && !journal.contains("queue stopped: the folder"), "{journal}");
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
        let r = assay_os::Ran { code: None, timed_out: true, millis: 60_012, short_of_cores: None, called_off: false, output: String::new() };
        let m = selector_refusal("statique", &r, 60_000);
        assert!(m.contains("time limit 60000 ms reached") && m.contains("after 60012 ms") && m.ends_with("(no output)"), "{m}");
        let r = assay_os::Ran { code: Some(2), timed_out: false, millis: 15, short_of_cores: None, called_off: false, output: "bad pattern\n".into() };
        let m = selector_refusal("vm", &r, 60_000);
        assert!(m.contains("exit code 2") && m.ends_with("bad pattern"), "{m}");
        let r = assay_os::Ran { code: None, timed_out: false, millis: 9, short_of_cores: None, called_off: false, output: String::new() };
        assert!(super::cause_of(&r, 1).starts_with("stopped from outside"), "a step killed by a signal is named, never \"code None\"");
    }
}
