//! The tests of the bench's pure decisions (`plan.rs`), one module per family of clauses.

use super::*;

mod again_tests {
    use super::{again_for, again_of, again_with_mutation, priority_with_again};

    /// Sabotages: the forced test left out of rank 0 (queued behind the changed tests), a test named twice.
    #[test]
    fn a_test_forced_again_is_ranked_first_never_queued() {
        let v = |s: &[&str]| s.iter().map(|x| x.to_string()).collect::<Vec<String>>();
        assert_eq!(priority_with_again(v(&["85", "15"]), &v(&["09-volume"])), v(&["85", "15", "09-volume"]));
        assert_eq!(priority_with_again(v(&["09-volume"]), &v(&["09-volume"])), v(&["09-volume"]));
        assert_eq!(priority_with_again(vec![], &[]), Vec::<String>::new());
        let r = assay_queue::Request {
            budget_ms: 20_000,
            first_rank_budgets: 4,
            priority: &priority_with_again(v(&["a", "b"]), &v(&["forced"])),
            selection: &v(&["a", "b", "forced"]),
            queued: &[],
            queued_red: &[],
            exists: &|_| true,
            measured: &|_| vec![10_000],
            ceiling_ms: &|_| 60_000,
            lanes: 1,
            all: false,
        };
        assert!(assay_queue::choose(&r).0.contains(&"forced".to_string()), "a forced test plays in the foreground");
    }

    /// Sabotages seen red by the mutation (19/12/2026: both decisions were in main.rs, blind): a step's filter that
    /// lets another step's names through, the refusal on --again or --mutate alone.
    #[test]
    fn again_reaches_its_own_step_only_and_never_rides_a_mutation() {
        let pair = |s: &str, t: &str| (s.to_string(), t.to_string());
        let again = vec![pair("vm", "09-volume"), pair("statique", "12"), pair("vm", "42")];
        assert_eq!(again_for("vm", &again), vec!["09-volume", "42"]);
        assert_eq!(again_for("statique", &again), vec!["12"]);
        assert!(again_for("rust", &again).is_empty());
        assert!(again_with_mutation(true, true).is_some_and(|r| r.starts_with("REFUSED: --again and --mutate")));
        assert_eq!(again_with_mutation(true, false), None);
        assert_eq!(again_with_mutation(false, true), None);
        assert_eq!(again_with_mutation(false, false), None);
    }

    /// Sabotages seen red: a bare name accepted, an empty step or test accepted, a step outside the bench accepted,
    /// the second name dropped.
    #[test]
    fn again_names_a_step_and_a_test_or_is_refused_by_name() {
        let steps = vec!["statique".to_string(), "vm".to_string()];
        let pair = |s: &str, t: &str| (s.to_string(), t.to_string());
        assert_eq!(again_of("vm:09-volume,statique:12", &steps), Ok(vec![pair("vm", "09-volume"), pair("statique", "12")]));
        for bad in ["09-volume", "vm:", ":09-volume", "vm:a,,", "rust:x"] {
            let e = again_of(bad, &steps).expect_err(bad);
            assert!(e.starts_with("REFUSED: --again"), "{bad}: {e}");
        }
    }
}

mod red_cause_tests {
    use super::{RED_CAUSE_CHARS, bench_red};
    #[test]
    fn a_red_step_names_its_cause_on_the_bench_red_line() {
        assert_eq!(bench_red("bureau", "exit code 1", "copying\nREFUSED: package older than its code\n\n"),
            "BENCH RED: bureau (exit code 1): REFUSED: package older than its code");
        assert_eq!(bench_red("x", "exit code 2", "  \n"), "BENCH RED: x (exit code 2): no output", "silence is said");
        let long = "y".repeat(RED_CAUSE_CHARS + 50);
        assert_eq!(bench_red("x", "e", &long).len(), "BENCH RED: x (e): ".len() + RED_CAUSE_CHARS, "bounded");
    }

    /// A runner goes on past its failing test (arch-config 18/12: « 4 passed » of another target named the cause).
    #[test]
    fn a_failed_test_is_named_never_the_last_target() {
        let cargo = "test a ... ok\ntest b ... FAILED\nthread 'b' panicked at src/x.rs:3:5:\nfailures:\ntest result: FAILED\ntest result: ok. 4 passed";
        assert_eq!(bench_red("rust", "exit code 101", cargo), "BENCH RED: rust (exit code 101): thread 'b' panicked at src/x.rs:3:5:", "the panic, not the last target");
        assert_eq!(bench_red("rust", "e", "test b ... FAILED\ntest result: ok. 4 passed"), "BENCH RED: rust (e): test b ... FAILED", "a failed test without its panic line");
    }
}

mod copy_tests {
    use super::copy_root;
    #[test]
    fn the_background_plays_the_folder_the_copy_printed_never_the_live_one() {
        assert_eq!(copy_root(Some(0), "copied 3 files\n/dev/shm/copy\n\n"), Ok("/dev/shm/copy".into()));
        assert!(copy_root(Some(1), "/dev/shm/copy").is_err(), "a failed copy is never used");
        assert!(copy_root(None, "/dev/shm/copy").is_err(), "a copy cut by its delay is never used");
        assert!(copy_root(Some(0), "copied").is_err(), "no folder printed: refused, never the live folder");
        let drive = format!("{}:/copy", 'C');
        assert_eq!(copy_root(Some(0), &drive), Ok(drive.clone()));
    }

    #[test]
    fn mutants_play_beside_the_bench_state_never_the_system_temp_folder() {
        let state = std::env::current_dir().unwrap().join(".git/assay/mutants");
        let copy = super::mutants_copy(None, std::path::Path::new("proj"), &state);
        assert!(!copy.starts_with(std::env::temp_dir()), "under WSL the temp folder is Linux's: Windows tools cannot run there");
        assert!(copy.ends_with(".git/assay/mutants"));
    }

    #[test]
    fn mutants_copy_setting_wins_over_the_default() {
        use super::mutants_copy;
        use std::path::Path;
        let state = Path::new("proj/.git/assay/mutants");
        let root = Path::new("proj");
        assert_eq!(mutants_copy(None, root, state), state, "beside the project's bench state, on its own disk");
        assert_eq!(mutants_copy(Some("/r/m"), root, state), Path::new("/r/m"), "the setting wins");
    }

    /// 17/12/2026: a copy inside `.git/assay` read safe-growth's `../ctxroute-rs` inside `.git`, no mutant built.
    #[test]
    fn a_relative_mutants_copy_is_read_from_the_project_root() {
        use std::path::Path;
        let got = super::mutants_copy(Some("../proj-mutants"), Path::new("proj"), Path::new("proj/.git/assay/mutants"));
        assert_eq!(got, Path::new("proj/../proj-mutants"), "relative = from the root, never the working directory");
    }
}

mod decision_tests {

    #[test]
    fn a_mutant_is_judged_only_by_tests_green_without_it() {
        assert!(baseline_refusal("a.rs", Some(Fate::Killed), "t (why)", None).is_some_and(|(c, r)| c == super::REFUSED && r.contains("a.rs") && r.contains("RED on the original") && r.ends_with("Red: t (why)")));
        assert!(baseline_refusal("a.rs", Some(Fate::Unbuilt), "", None).is_some_and(|(_, r)| r.contains("does not build")));
        assert_eq!(baseline_refusal("a.rs", Some(Fate::Survived), "", None), None, "green on the original: its mutants are judged");
        assert_eq!(baseline_refusal("a.rs", None, "", None), None);
        for fate in [Fate::Killed, Fate::Unbuilt, Fate::Survived] {
            let (c, r) = baseline_refusal("a.rs", Some(fate), "t", Some("step test ended by time limit 9 ms reached")).unwrap();
            assert!(c == super::UNKNOWN && r.contains("a.rs") && r.contains("time limit 9 ms reached") && !r.contains("RED"), "{r}");
        }
        let h = |f: &str, red: bool| (f.to_string(), red);
        assert_eq!(baseline_files(&[h("a.rs", false), h("a.rs", false), h("b.rs", true), h("c.rs", false), h("b.rs", false)]), vec!["a.rs", "c.rs", "b.rs"], "one per file, a hunk already red needs none");
        assert!(baseline_files(&[h("a.rs", true)]).is_empty());
    }

    /// C14: a selector judging a mutant is told the broken FILE, and only then. Sabotages: the line kept in the
    /// path, the variable set outside a mutation, an empty name passed.
    #[test]
    fn a_selector_is_told_the_mutated_file_only_during_a_mutation() {
        use super::mutation_env;
        assert_eq!(mutation_env(Some("coquille/src/preview_memory.rs:282 && => ||")), Some(("ASSAY_MUTATED_FILE".to_string(), "coquille/src/preview_memory.rs".to_string())));
        assert_eq!(mutation_env(None), None, "a plain selection is told nothing");
        assert_eq!(mutation_env(Some("")), None, "an empty mutant names no file");
        assert_eq!(mutation_env(Some(":3 == => !=")), None, "a mutant without a file names no file");
    }

    /// C13: the load beside an overrun is what the check named at the start OR the end, each name once, blanks
    /// ignored; nothing named = no load (the step is SLOW). Sabotages: the end ignored, duplicates kept, blanks kept.
    #[test]
    fn the_load_beside_an_overrun_is_every_name_seen_once_and_none_without_a_name() {
        assert_eq!(super::load_beside("", ""), Vec::<String>::new(), "no name, no load");
        assert_eq!(super::load_beside("  \n\n", " \n"), Vec::<String>::new(), "blank lines are no load");
        assert_eq!(super::load_beside("", "os install\n"), vec!["os install".to_string()], "a load born during the step counts");
        assert_eq!(super::load_beside("package build\nos install\n", " os install \nvm\n"), vec!["package build".to_string(), "os install".to_string(), "vm".to_string()]);
    }

    /// Sabotages: `==` of the UNKNOWN test flipped, the queue filter dropped, the red queue left out of `red`.
    #[test]
    fn a_run_writes_the_marks_of_what_it_proved_and_nothing_when_unknown() {
        let o = |t: &str, v: Verdict| Outcome { test: t.into(), verdict: v, millis: 1, setup: 0, message: String::new() };
        let s = |t: &[&str]| t.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let outs = [o("a", Verdict::Green), o("b", Verdict::Red), o("c", Verdict::Unknown)];
        let (g, r) = super::marks_to_write(super::RED, &outs, &s(&["d", "e", "f"]), &s(&["e"]), &s(&["f"])).unwrap();
        assert_eq!(g, s(&["a", "d"]), "played green + untouched not waiting in a queue");
        assert_eq!(r, s(&["b", "f"]), "played red + the red queue");
        assert_eq!(super::marks_to_write(super::UNKNOWN, &outs, &[], &[], &[]), None, "an unknown run moves no mark");
        assert!(super::marks_to_write(super::GREEN, &[], &[], &[], &[]).is_some());
    }

    #[test]
    fn a_repair_that_worked_shows_its_last_line_and_says_nothing_when_silent() {
        assert_eq!(repair_said("first\n  cause: wpctl failed  \n\n"), Some("cause: wpctl failed".to_string()));
        assert_eq!(repair_said("\n  \n"), None);
        assert_eq!(repair_said(&"x".repeat(500)).map(|t| t.len()), Some(400));
    }
    #[test]
    fn the_proof_reads_only_its_own_green_time() {
        let o = |t: &str, v: Verdict, ms: u64| Outcome { test: t.into(), verdict: v, millis: ms, setup: 0, message: String::new() };
        let outs = [o("other", Verdict::Green, 1), o("t", Verdict::Red, 2), o("t", Verdict::Green, 3)];
        assert_eq!(super::green_millis(&outs, "t"), Some(3));
        assert_eq!(super::green_millis(&outs[..2], "t"), None, "a red alone proves nothing");
        assert_eq!(super::green_millis(&outs[..1], "t"), None, "another test's time is never taken");
    }

    use super::*;

    fn ran(code: Option<i32>, timed_out: bool) -> assay_os::Ran {
        assay_os::Ran { code, timed_out, millis: 9, short_of_cores: None, called_off: false, output: String::new() }
    }

    /// 2026-12-20: a build given 1 core of 7 was cut at its limit and called RED. Sabotage: the grant read on a run that ended.
    #[test]
    fn a_step_cut_short_of_cores_is_the_machines_load_never_a_red() {
        let short = |code, timed_out| assay_os::Ran { short_of_cores: Some((1, 7)), ..ran(code, timed_out) };
        assert_eq!(exit_of(&short(None, true), None), Exit::Unknown);
        assert_eq!(exit_of(&short(Some(1), false), None), Exit::Red, "it ended by itself: its own verdict");
        assert!(each_unknown("Front", &short(None, true)).is_some());
    }

    /// Sabotage (2026-12-15): the batch kind ignored `unknown-code`, a declared « unreachable » ended the bench red.
    #[test]
    fn a_declared_unknown_code_is_unknown_for_every_step_never_red_never_green() {
        assert_eq!(exit_of(&ran(Some(0), false), Some(3)), Exit::Green);
        assert_eq!(exit_of(&ran(Some(0), true), Some(3)), Exit::Red, "cut by its limit is never green");
        assert_eq!(exit_of(&ran(Some(3), false), Some(3)), Exit::Unknown);
        assert_eq!(exit_of(&ran(Some(3), true), Some(3)), Exit::Red, "cut by its limit is red even on the unknown code");
        assert_eq!(exit_of(&ran(Some(3), false), None), Exit::Red, "an undeclared code is red");
        assert_eq!(exit_of(&ran(Some(1), false), Some(3)), Exit::Red);
        assert_eq!(exit_of(&ran(None, false), None), Exit::Red, "killed by a signal is never an undeclared unknown");
        assert!(queue_stops(0, Exit::Unknown), "no verdict and unreachable: the queue stops, tests kept");
        assert!(!queue_stops(1, Exit::Unknown), "verdicts printed are judged");
        assert!(!queue_stops(0, Exit::Red), "a red runner is a red test, never a silent stop");
    }

    #[test]
    fn the_queue_is_never_done_while_tests_wait_or_a_bench_took_over() {
        assert!(queue_done(false, false, 0), "nothing waits: the queue is done");
        assert!(!queue_done(false, false, 3), "tests wait: never « queue empty », the full suite goes on");
        assert!(!queue_done(true, false, 0), "a bench took over: it resumes the queue, nothing ends here");
        assert!(!queue_done(true, true, 3), "a bench took over even on a moved tree");
        assert!(queue_done(false, true, 3), "a moved tree keeps its tests queued and ends the suite, mixed");
    }

    #[test]
    fn a_front_marker_whose_lock_is_free_is_a_dead_benchs_leftover_never_a_reason_to_yield() {
        assert_eq!(front_marker(false, Some(true)), FrontMarker::Absent);
        assert_eq!(front_marker(false, None), FrontMarker::Absent);
        assert_eq!(front_marker(true, Some(true)), FrontMarker::Yield);
        assert_eq!(front_marker(true, Some(false)), FrontMarker::Stale);
        assert_eq!(front_marker(true, None), FrontMarker::Unknown);
    }

    /// Sabotage (seen red 2026-12-08): taking the tree of a `none` proof, or no proof meaning « no base », hides
    /// the lines a commit adds.
    /// Sabotage: a red part without its `assay-red` line shows no cause; a green one with it is a lie.
    #[test]
    fn each_part_reports_its_verdict_and_its_first_red_line() {
        assert_eq!(each_report("core", true, 12, "test a ... FAILED"), ["assay: core green 12"]);
        assert_eq!(each_report("core", false, 7, "running 2 tests\ntest a ... ok\ntest b ... FAILED\nmore"), ["assay: core red 7", "assay-red: core test b ... FAILED"]);
        assert_eq!(each_report("core", false, 7, "error[E0425]: x\n"), ["assay: core red 7", "assay-red: core error[E0425]: x"]);
        let r = outcomes(&each_report("core", false, 7, "error: y").join("\n"));
        assert!(unbuilt(&r), "the protocol `assay each` writes is the one the bench reads");
    }

    /// Sabotage: an unknown read as red makes a machine without the tool fail every bench; a limit read as unknown
    /// hides a model too big to check.
    #[test]
    fn an_unknown_part_is_said_unknown_never_red_and_the_rest_still_plays() {
        let l = each_unknown("Front", &ran(Some(UNKNOWN), false)).unwrap();
        assert_eq!(l, "assay: Front unknown 9");
        assert_eq!(outcomes(&l)[0].verdict, Verdict::Unknown, "the protocol the bench reads");
        assert_eq!(each_unknown("Front", &ran(Some(UNKNOWN), true)), None);
        assert_eq!(each_unknown("Front", &ran(Some(RED), false)), None);
        assert_eq!(each_unknown("Front", &ran(None, false)), None);
        assert_eq!(each_exit(0), GREEN);
        assert_eq!(each_exit(2), UNKNOWN);
    }

    /// Sabotage (seen blind by assay, 2026-12-11): each `==` of these decisions swapped while they lived in main.rs.
    #[test]
    fn a_mutant_is_killed_lived_or_unbuilt_and_the_run_acts_on_it() {
        use crate::settings::Kind::{Batch, Prepare, Queue};
        let o = |out: &str| outcomes(out);
        assert_eq!(mutant_fate(RED, &o("assay: a red 9\nassay-red: a error[E0308]: x\n")), Fate::Unbuilt);
        assert_eq!(mutant_fate(RED, &o("assay: a red 9\nassay-red: a thread panicked\n")), Fate::Killed);
        assert_eq!(mutant_fate(GREEN, &o("assay: a green 9\n")), Fate::Survived);
        assert_eq!(after_mutant(Fate::Killed), (true, true));
        assert_eq!(after_mutant(Fate::Survived), (false, true));
        assert_eq!(after_mutant(Fate::Unbuilt), (false, false));
        assert_eq!(step_end(RED, false), (true, false));
        assert_eq!(step_end(RED, true), (false, false), "a mutant's red is said by the mutation run");
        assert_eq!(step_end(UNKNOWN, true), (true, true));
        assert_eq!(step_end(GREEN, false), (false, false));
        assert_eq!(queue_at(&[&Batch, &Prepare, &Queue]), Some(2));
        assert_eq!(queue_at(&[&Batch, &Prepare]), None);
    }

    /// Sabotage: a mutant that breaks the build counted as seen red proves a hunk no test reads.
    #[test]
    fn a_red_made_by_the_compiler_is_no_test_seeing_the_mutant() {
        let o = |out: &str| outcomes(out);
        assert!(unbuilt(&o("assay: a red 9\nassay-red: a error[E0308]: mismatched types\n")));
        assert!(!unbuilt(&o("assay: a red 9\nassay-red: a test t ... FAILED\n")), "a test's red is a kill");
        assert!(!unbuilt(&o("assay: a red 9\n")), "a red without a message is a test's");
        assert!(!unbuilt(&o("assay: a green 9\n")), "nothing red: nothing unbuilt");
        assert!(!unbuilt(&o("assay: a red 9\nassay-red: a error: x\nassay: b red 3\nassay-red: b thread panicked\n")), "one test saw it");
    }

    #[test]
    fn only_a_mutation_seen_red_moves_the_mutation_base() {
        assert_eq!(mutation_base(Some("abc\nred src/a.rs:3 == => !=\n")).as_deref(), Some("abc"));
        assert_eq!(mutation_base(Some("abc\nnone\n")), None, "a « nothing to break » proof never hides later lines");
        assert_eq!(mutation_base(None), None, "no proof yet: the whole code is added");
        assert_eq!(mutation_base(Some("abc\n")), None);
        assert_eq!(mutation_base(Some("\nred x\n")), None);
    }

    /// Sabotage (2026-12-11): a partial proof moving the base past its blind hunk (never replayed, never proven).
    #[test]
    fn a_partial_proof_never_moves_the_mutation_base() {
        assert_eq!(mutation_base(Some("abc\nblind src/a.rs:9 == => !=\nred src/b.rs:3 && => ||\nbase old\n")).as_deref(), Some("old"));
        assert_eq!(mutation_base(Some("abc\nred src/b.rs:3 && => ||\nunbuilt src/a.rs:9 < => <=\nbase old\n")).as_deref(), Some("old"), "wherever the unproven line sits");
        assert_eq!(mutation_base(Some("abc\nblind src/a.rs:9 == => !=\n")), None, "partial without its base: from the empty tree, never from its own");
    }

    #[test]
    fn an_unbuilt_mutation_names_itself_and_its_first_error_on_the_verdict_line() {
        let v = mutation_unbuilt("rust", "src/a.rs:3 == => !=", "Compiling x\nerror[E0308]: mismatched types\n --> src/a.rs:3\nerror: aborting");
        assert_eq!(v, "BENCH RED: step rust did not build the mutation (src/a.rs:3 == => !=): error[E0308]: mismatched types");
        assert!(mutation_unbuilt("rust", "m", "").ends_with(": no output"), "silent step: said, never blank");
        // 2026-12-07: the memory door refused the test run; the verdict named the build line instead.
        let r = mutation_unbuilt("rust", "m", "rust: build 11.00s\nforge: REFUSED by the memory door: memory left 9880 MB\ncode=0");
        assert!(r.ends_with(": forge: REFUSED by the memory door: memory left 9880 MB"), "{r}");
    }

    /// Sabotage seen red 13/12/2026: the mutant left out of the text.
    #[test]
    fn a_selects_all_refusal_names_its_mutant() {
        let r = selects_all_refusal(Some("src/core.rs:12 == => !="));
        assert!(r.contains("(src/core.rs:12 == => !=) selects all") && r.starts_with("REFUSED"), "{r}");
        assert!(selects_all_refusal(None).contains("no mutant named"), "never blank");
        assert!(selects_all_refusal(Some("")).contains("no mutant named"), "never blank");
    }

    #[test]
    fn the_bench_takes_over_before_deploying() {
        use crate::settings::Kind::{Batch, Prepare, Queue};
        assert_eq!(takeover_at(&[&Batch, &Prepare, &Prepare, &Queue], false), Some(1), "a deployment ahead of the queue");
        assert_eq!(takeover_at(&[&Batch, &Prepare, &Queue], true), Some(2), "nothing to play: preparations skipped");
        assert_eq!(takeover_at(&[&Batch, &Queue, &Prepare], false), Some(1), "no deployment ahead: at the queue");
        assert_eq!(takeover_at(&[&Batch, &Prepare], false), None, "no queue: the background is never asked to yield");
    }

    #[test]
    fn a_detached_run_carries_its_root() {
        let a = detached_args("body", "/my repo", &["/my repo/.git/assay/bench.log".into(), "--steps".into(), "x".into()]);
        assert_eq!(a, ["body", "/my repo", "/my repo/.git/assay/bench.log", "--steps", "x"]);
        let l = detached_line(&["systemd-run".into(), "--quiet".into()], "/bin/assay", &detached_args("background", "/my repo", &["vm".into()]));
        assert_eq!(l, "systemd-run --quiet \"/bin/assay\" \"background\" \"/my repo\" \"vm\"");
    }

    #[test]
    fn every_changed_path_reaches_a_line_reader() {
        assert_eq!(selector_input(&["tests/a.sh".into()]), "tests/a.sh\n", "one path: its line is ended");
        assert_eq!(selector_input(&["a".into(), "b".into()]), "a\nb\n");
        assert_eq!(selector_input(&[]), "");
    }

    #[test]
    fn a_red_is_never_shown_empty() {
        assert_eq!(red_lines("ok\ntest x ... FAILED\nmore", Some("FAILED")), "test x ... FAILED");
        // Seen 2026-12-04: the runner stopped by its own budget printed no red word, the bench said nothing.
        let killed = "a\nb\nc\nd\ne\nOVER BUDGET: cargo test ran past 40 s\n\n";
        assert_eq!(red_lines(killed, Some("FAILED")), "b\nc\nd\ne\nOVER BUDGET: cargo test ran past 40 s");
    }

    #[test]
    fn the_runner_protocol_is_read() {
        let o = outcomes("noise\nassay: 17-a green 8200 1100\nassay: 18-b red 900\nRED stuff\nassay-red: 18-b window missing\nassay: 19-c unknown 0\nassay: bad\n");
        assert_eq!(o.len(), 3);
        assert_eq!((o[0].test.as_str(), o[0].verdict, o[0].millis, o[0].setup, o[1].setup), ("17-a", Verdict::Green, 8200, 1100, 0));
        assert_eq!((o[1].verdict, o[1].message.as_str()), (Verdict::Red, "window missing"));
        assert_eq!(o[2].verdict, Verdict::Unknown);
    }

    #[test]
    fn a_typed_exception_is_elected_or_refused() {
        let e = vec![("deps".to_string(), 30_000)];
        assert_eq!(budget("x\n", 20_000, &e), Ok(("budget".into(), 20_000)));
        assert_eq!(budget("assay-budget deps\n", 20_000, &e), Ok(("deps".into(), 30_000)));
        assert!(budget("assay-budget free\n", 20_000, &e).unwrap_err().contains("does not declare"));
        assert_eq!(resets("assay-reset program\nassay-reset package\n"), vec!["program", "package"]);
        assert_eq!(notes("noise\nassay-note VM start: door 2 s\r\nassay-reset x\n"), vec!["VM start: door 2 s"]);
        assert!(notes("VM start: door 2 s\n").is_empty());
    }

    #[test]
    fn a_budget_goes_up_only_with_a_new_pareto_proof() {
        let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(budget_revision(&[], "vm", 30_000, None), Ok(v(&["vm 30000 -"])), "first seen: recorded");
        let was = v(&["rust 20000 -", "vm 30000 -"]);
        assert!(budget_revision(&was, "vm", 30_001, None).unwrap_err().contains("without its proof"));
        assert_eq!(budget_revision(&was, "vm", 30_000, None), Ok(v(&["rust 20000 -", "vm 30000 -"])), "same: kept");
        assert_eq!(budget_revision(&was, "vm", 25_000, None), Ok(v(&["rust 20000 -", "vm 25000 -"])), "down: free");
        let raised = budget_revision(&was, "vm", 40_000, Some("copies 18 s; clone cut tried")).unwrap();
        assert_eq!(raised, v(&["rust 20000 -", "vm 40000 copies 18 s; clone cut tried"]));
        assert!(budget_revision(&raised, "vm", 50_000, Some("copies 18 s; clone cut tried")).unwrap_err().contains("last raise"));
        assert!(budget_revision(&raised, "vm", 50_000, Some("lanes 4 measured")).is_ok());
        assert!(budget_revision(&v(&["vmx 1 -"]), "vm", 9, None).is_ok(), "another step's line never counts");
        let steps = [("rust", 20_000, None), ("vm", 30_000, None)];
        assert_eq!(budgets_after(&was, &steps), Ok(None), "unchanged: nothing written");
        assert_eq!(budgets_after(&[], &steps), Ok(Some(v(&["rust 20000 -", "vm 30000 -"]))));
        assert!(budgets_after(&was, &[("vm", 31_000, None)]).unwrap_err().contains("without its proof"));
    }

    #[test]
    fn a_regressed_test_turns_a_green_bench_red_unless_foreign_load_is_beside() {
        let r = vec!["54 7448 ms for 3237".to_string()];
        assert_eq!(regression(RED, "vm", 50, &r, &[]), Regression::None, "a red run is judged by its verdict");
        assert_eq!(regression(GREEN, "vm", 50, &[], &[]), Regression::None);
        match regression(GREEN, "vm", 50, &r, &[]) {
            Regression::Red(said, slow) => assert!(said.contains("more than 50 %: 54 7448 ms for 3237") && slow == "vm regressed: 54 7448 ms for 3237"),
            o => panic!("{o:?}"),
        }
        assert!(matches!(regression(GREEN, "vm", 50, &r, &["build".into()]), Regression::Load(l) if l.contains("beside build")));
    }

    #[test]
    fn the_words_of_a_slow_step_skip_the_bench_lines() {
        assert_eq!(
            slow_words("SLOW", "vm", "a\r\n\nassay-budget x\nb\nc\nd\ne\nf\r\nassay-reset y\n"),
            "SLOW vm said: b\nSLOW vm said: c\nSLOW vm said: d\nSLOW vm said: e\nSLOW vm said: f"
        );
    }

    #[test]
    fn a_slow_steps_words_are_bench_lines_named_by_their_step() {
        assert_eq!(slow_words("SLOW", "profil", "parts 1 2\n"), "SLOW profil said: parts 1 2");
        assert_eq!(slow_words("SLOW", "vm", ""), "");
    }

    #[test]
    fn only_a_step_over_its_budget_says_its_words() {
        assert_eq!(slow_said(Budget::Slow, "profil", "parts 1\n"), Some("SLOW profil said: parts 1".into()));
        // 19/12/2026: an overrun beside foreign load says its words as LOAD, never SLOW (a project reading `^SLOW`
        // called it red). Sabotage: both arms labelled SLOW.
        assert_eq!(slow_said(Budget::Load, "profil", "parts 1\n"), Some("LOAD profil said: parts 1".into()));
        assert_eq!(slow_said(Budget::Held, "profil", "parts 1\n"), None);
        // Only a held step holds (seen blind by assay's own mutation, 19/12/2026: `==` swapped to `!=`).
        assert!(Budget::Held.held());
        assert!(!Budget::Load.held() && !Budget::Slow.held());
        assert_eq!((Budget::Held.label(), Budget::Load.label(), Budget::Slow.label()), (None, Some("LOAD"), Some("SLOW")));
    }

    #[test]
    fn tests_run_are_counted() {
        let o = "test result: ok. 3 passed; 0 failed\ntest result: ok. 4 passed; 1 failed\n";
        assert_eq!(counted(o, "passed;"), 7);
        assert_eq!(counted("nothing", "passed;"), 0);
    }

    #[test]
    fn the_next_task_skips_the_declared_kinds() {
        let l = "# header\n- (bench) needs the VM\n- (owner) waits\n- write the doc\n";
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(next_task(l, "-", &s(&["(bench)", "(owner)"])), Some("write the doc".into()));
        assert_eq!(next_task(l, "-", &s(&["(owner)"])), Some("(bench) needs the VM".into()));
        assert_eq!(next_task("", "-", &[]), None);
    }

    #[test]
    fn the_full_suite_waits_ratio_times_its_duration() {
        assert!(full_suite_due(false, None, "c1", 0, 30));
        assert!(!full_suite_due(true, None, "c1", 0, 30));
        assert!(!full_suite_due(false, Some(("c1", 100, 60)), "c1", 99_999, 30), "one per commit");
        assert!(!full_suite_due(false, Some(("c0", 100, 60)), "c1", 100 + 30 * 60 - 1, 30));
        assert!(full_suite_due(false, Some(("c0", 100, 60)), "c1", 100 + 30 * 60, 30));
    }

    #[test]
    fn a_run_owns_only_the_tree_it_saw() {
        assert!(!tree_moved("t1", "t1"), "same tree: the background goes on, the suite certifies");
        assert!(tree_moved("t1", "t2"), "a file edited during the run: the background stops, the suite is mixed");
        assert!(tree_moved("t1", ""), "an unreadable tree is never the owned one");
        assert!(full_suite_due(false, Some((MIXED, 100, 60)), "t1", 100 + 30 * 60, 30), "a mixed suite is redone after the pause");
    }

    #[test]
    fn command_lines_are_built() {
        let n = vec!["a".to_string(), "b".to_string()];
        assert_eq!(command_line("cargo test {tests}", Some(&n), "-p {}", ""), "cargo test -p a -p b");
        assert_eq!(command_line("cargo test {tests}", None, "-p {}", "--workspace"), "cargo test --workspace");
    }
}

mod result_args_tests {
    use super::result_args;

    /// Sabotage seen red: the flag test inverted, the tree made optional.
    #[test]
    fn a_result_is_asked_with_its_tree_or_refused() {
        let v = |x: &[&str]| x.iter().map(|s| s.to_string()).collect::<Vec<String>>();
        assert_eq!(result_args(&v(&["vm", "09", "--tree", "T"])), Some(("vm", "09", "T")));
        assert_eq!(result_args(&v(&["vm", "09", "--free", "T"])), None, "only --tree names the tree");
        assert_eq!(result_args(&v(&["vm", "09"])), None, "no tree: refused, never the last result");
    }
}

mod select_args_tests {
    use super::select_args;

    /// Sabotage: any count of words accepted, or the step taken from the wrong place.
    #[test]
    fn a_selection_names_one_step_or_is_refused() {
        let v = |x: &[&str]| x.iter().map(|s| s.to_string()).collect::<Vec<String>>();
        let s = |step, tree, mutated, each| Some(super::SelectArgs { step, tree, mutated, each });
        assert_eq!(select_args(&v(&["statique"])), s("statique", None, None, false));
        assert_eq!(select_args(&v(&["statique", "--tree", "HEAD"])), s("statique", Some("HEAD"), None, false));
        assert_eq!(select_args(&v(&["vm", "--each"])), s("vm", None, None, true));
        assert_eq!(select_args(&v(&["vm", "--each", "--tree", "t", "--mutated", "a.rs"])), s("vm", Some("t"), Some("a.rs"), true));
        assert_eq!(select_args(&v(&["vm", "--tree", "t", "--tree", "u"])), None, "a flag twice");
        assert_eq!(select_args(&v(&["vm", "--each", "--each"])), None, "a flag twice");
        assert_eq!(select_args(&v(&["vm", "--mutated"])), None, "a flag without its value");
        assert_eq!(select_args(&v(&["--each"])), None, "a flag is no step");
        assert_eq!(super::cases_of("a\tb\n\nc \n"), vec![vec!["a".to_string(), "b".to_string()], vec![], vec!["c".to_string()]]);
        assert_eq!(select_args(&v(&["statique", "--free", "HEAD"])), None, "only --tree names the tree");
        assert_eq!(select_args(&v(&[])), None, "no step: refused");
        assert_eq!(select_args(&v(&["statique", "a.sh"])), None, "paths come on stdin, never as arguments");
    }
}

mod stop_tests {
    use super::*;

    #[test]
    fn stop_ends_only_a_run_written_under_a_held_lock() {
        assert_eq!(stop_target(Some(false), Some("42")), Ok(None), "free lock: its writer is dead, never kill the number");
        assert_eq!(stop_target(Some(true), Some(" 42\n")), Ok(Some(42)));
        assert!(stop_target(Some(true), None).unwrap_err().contains("starting"));
        assert!(stop_target(Some(true), Some("x")).unwrap_err().contains("starting"));
        assert!(stop_target(None, Some("42")).unwrap_err().contains("unreadable"));
    }
}

mod stop_outcome_tests {
    use super::*;

    #[test]
    fn a_stop_is_proven_by_the_bodys_end_never_by_the_kills_code() {
        assert_eq!(stop_outcome(Err("code 255".into()), true), Ok(()), "a child already gone: the run is dead all the same");
        assert_eq!(stop_outcome(Ok(()), true), Ok(()));
        assert!(stop_outcome(Err("code 255".into()), false).unwrap_err().contains("code 255"));
        assert!(stop_outcome(Ok(()), false).unwrap_err().contains("still running"));
    }
}
