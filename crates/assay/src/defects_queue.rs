//! C41 `defects-when queue`: the queue gives its greens long after the pass that waited for them; the defects of those
//! tests play at once, as a bench of their own that leaves its turn to any other.

use super::*;

/// When the open defects play by themselves (`defects-when`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum When {
    /// After an ordinary pass with nothing against it.
    Pass,
    /// And after a queue that turned one of their tests green.
    Queue,
}

/// `defects-when pass|queue` read: absent = `pass`, another word refused by name.
pub(crate) fn when_of(value: Option<&str>) -> Result<When, String> {
    match value {
        None | Some("pass") => Ok(When::Pass),
        Some("queue") => Ok(When::Queue),
        Some(o) => Err(format!("REFUSED: assay.conf: `defects-when {o}`: the values are pass (default) or queue")),
    }
}

/// The command the queue starts and the one a person types: the same.
const ASKED: [&str; 3] = ["run", "--mutate", "defects"];

/// The defects are played by a run of their own, its words in `log`.
#[cfg(not(test))]
fn play_alone(root: &Path, log: &Path) -> Result<i32, String> {
    let out = std::fs::File::create(log).map_err(|e| e.to_string())?;
    let err = out.try_clone().map_err(|e| e.to_string())?;
    let mut c = std::process::Command::new(exe()?);
    c.args(ASKED).current_dir(root).stdin(std::process::Stdio::null()).stdout(out).stderr(err);
    c.status().map(|s| s.code().unwrap_or(REFUSED)).map_err(|e| e.to_string())
}

/// Under test the programme is the test runner itself: started again it would play every test for ever.
#[cfg(test)]
fn play_alone(root: &Path, log: &Path) -> Result<i32, String> {
    let code = run(root, &ASKED[1..].iter().map(|a| a.to_string()).collect::<Vec<_>>());
    std::fs::write(log, format!("MUTATION played\nEND {code}\n")).map(|_| code).map_err(|e| e.to_string())
}

/// After a queue that gave `greens`: the tests never seen red among them play on their defects now. Gives the journal's
/// title and text, or nothing when there is nothing to play. 🛑 A test the queue did not turn green asks for nothing: a
/// blind one would hold the target after every queue for the same answer.
pub(crate) fn after_queue(b: &mut Bench, greens: &std::collections::BTreeSet<String>) -> Option<(String, String)> {
    let asked = b.s.defects.as_ref().is_some_and(|p| p.when == When::Queue && p.proof != defects::Proof::Off);
    if !asked || b.state.exists(assay_state::name::FRONT) {
        return None;
    }
    let open = match defects::never_seen(b) {
        Ok(tests) => tests.into_iter().filter(|t| greens.contains(t)).collect::<Vec<_>>().join(" "),
        Err(e) => return Some(("defects not played after the queue".into(), e)),
    };
    if open.is_empty() {
        return None;
    }
    b.machine = None;
    // spec/Turn.tla: an old request leaves BEFORE the mark that lets a bench write a new one.
    let _ = b.state.remove(assay_state::name::BENCH_WAITS);
    let _ = b.state.write(assay_state::name::BACKGROUND_DEFECTS, &open);
    let log = b.state.path(assay_state::name::BACKGROUND_DEFECTS_LOG);
    let ended = play_alone(&b.root, &log);
    let _ = b.state.remove(assay_state::name::BACKGROUND_DEFECTS);
    let text = std::fs::read_to_string(&log).unwrap_or_default();
    let title = match &ended {
        Ok(code) => format!("defects of {open} played after the queue, code {code}"),
        Err(e) => format!("defects of {open} not played after the queue: {e}"),
    };
    if ended != Ok(GREEN) {
        note_defects(&b.state, &title, &text);
    }
    Some((title, text))
}

fn note_defects(state: &State, title: &str, text: &str) {
    let said: Vec<String> = verdict_lines(text).filter(|l| l.starts_with("MUTATION")).collect();
    cause::note(state, cause::DEFECTS, &format!("{title}: {}", said.join("; ")));
}

/// The queue plays defects right now: its mark, and the kernel says it is alive.
fn queue_plays(state: &State) -> bool {
    state.exists(assay_state::name::BACKGROUND_DEFECTS) && assay_os::held(&state.path(assay_state::name::BACKGROUND_LOCK)) == Some(true)
}

/// THE turn of a bench. Another bench holds it: none, refused as ever. The queue's defects hold it: they are asked to
/// leave after the one they play (its target put back healthy), waited for `within` at most. 🛑 The mark is read AFTER the
/// lock was found busy, and the lock asked again after: a run that ended in between left it free (spec/Turn.tla).
pub(crate) fn bench_turn(state: &State, within: Duration) -> Option<assay_os::Lock> {
    let path = state.path(assay_state::name::BENCH_LOCK);
    for _ in 0..3 {
        if let Ok(Some(held)) = assay_os::try_lock(&path) {
            let _ = state.remove(assay_state::name::BENCH_WAITS);
            return Some(held);
        }
        if queue_plays(state) {
            let _ = state.write(assay_state::name::BENCH_WAITS, "");
            say("the background plays a declared defect: this bench starts once its target is healthy again");
            let _ = assay_os::released_within(&path, within);
        }
    }
    None
}

/// The run that plays the defects by name never waits for its turn: the bench that holds it plays them itself.
pub(crate) fn turn(state: &State, args: &[String], steps: &[StepSettings]) -> Option<assay_os::Lock> {
    if args.iter().any(|a| a == "defects") {
        return assay_os::try_lock(&state.path(assay_state::name::BENCH_LOCK)).ok().flatten();
    }
    // One defect at most, then the healthy code again: each step twice, by its own limit.
    bench_turn(state, Duration::from_millis(steps.iter().map(|s| 2 * s.limit_ms).sum()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::defects::tests::Project;

    /// The repository of C41 whose queue holds `test`, green on its healthy target.
    fn queued(name: &str, test: &str, when: &str) -> (Project, State) {
        let p = Project::new(name, &format!("{test} @@ x @@ sound @@ noise\n"));
        let conf = std::fs::read_to_string(p.0 .0.join("assay.conf")).unwrap();
        p.write("assay.conf", &conf.replace("defects-proof", &format!("{when}defects-proof")));
        p.commit();
        let state = State::new(p.0 .0.join(".git").join("assay")).unwrap();
        state.write(assay_state::name::QUEUED, test).unwrap();
        p.write(".git/assay/held", "sound\n");
        (p, state)
    }

    #[test]
    fn the_moment_of_the_defects_knows_two_words() {
        assert_eq!((when_of(None), when_of(Some("pass")), when_of(Some("queue"))), (Ok(When::Pass), Ok(When::Pass), Ok(When::Queue)));
        assert!(when_of(Some("night")).unwrap_err().contains("defects-when night"));
    }

    /// Sabotages: played without the setting; the proof waits for the next pass; the broken code left on the target.
    #[test]
    fn a_test_the_queue_turned_green_plays_its_defect_at_once_when_the_project_says_so() {
        for (when, played) in [("", false), ("defects-when queue\n", true)] {
            let (p, state) = queued(&format!("after-{}", when.len()), "a", when);
            assert_eq!(background(&p.0 .0, "q"), GREEN);
            assert!(state.lines(assay_state::name::QUEUED).is_empty());
            assert_eq!(p.asked(&[]) == GREEN, played, "{when}");
            assert_eq!((p.state("held").as_str(), state.exists(assay_state::name::BACKGROUND_DEFECTS)), ("sound", false));
            assert!(cause::noted(&state).is_empty(), "a proof found needs nobody");
            let _ = std::fs::remove_file(p.0 .0.join(".git/assay/log"));
            assert_eq!(background(&p.0 .0, "q"), GREEN);
            assert_eq!(p.state("log"), "", "a queue that turned nothing green plays nothing");
        }
    }

    /// Sabotage: the hardware switched off while tests still wait for it, or left on once the queue is empty.
    #[test]
    fn the_idle_command_runs_only_once_no_test_waits() {
        for (play, off) in [("exit 3\n", false), ("echo assay: a green 5\n", true)] {
            let (p, state) = queued(&format!("idle-{off}"), "a", "idle-seconds 0\nidle cp x .git/assay/turned-off\n");
            p.write("play", play);
            p.commit();
            assert_eq!(background(&p.0 .0, "q"), GREEN);
            assert_eq!((state.lines(assay_state::name::QUEUED).is_empty(), !p.state("turned-off").is_empty()), (off, off));
        }
    }

    /// Sabotage: a blind test found by the queue written in a journal nobody opens.
    #[test]
    fn a_blind_test_found_after_the_queue_is_said_by_the_next_pass() {
        let (p, state) = queued("after-blind", "b", "defects-when queue\n");
        background(&p.0 .0, "q");
        assert!(cause::noted(&state).concat().contains("defects of b played after the queue, code 1"), "{:?}", cause::noted(&state));
        assert_eq!(p.pass(&[]).0, RED);
        assert!(cause::noted(&state).is_empty(), "the pass played them itself: its own verdict stands");
    }

    /// Sabotages: a bench that waits not looked at between two defects; its request left for the next pass, blind then.
    #[test]
    fn the_defects_leave_their_turn_to_a_bench_that_waits() {
        let p = Project::new("turn", "a @@ x @@ sound @@ noise\n");
        assert_eq!(p.pass(&[]), (GREEN, "a".to_string()));
        p.write("a.q", "# covers: x\n# rewritten\ngrep -q sound \"$1\" || { echo mute; exit 1; }\n");
        p.conf("off");
        assert_eq!(p.pass(&[]).0, GREEN);
        p.write(".git/assay/bench-waits", "");
        assert_eq!(p.pass(&["--mutate", "defects"]), (UNKNOWN, String::new()), "nothing more is started, nothing is proven");
        p.conf("refuse");
        assert_eq!(p.pass(&[]), (GREEN, "a".to_string()), "the bench that has its turn plays them");
    }

    /// Sabotages: a second bench that waits instead of being refused; a bench refused because the queue plays a defect.
    #[test]
    fn a_bench_waits_for_a_defect_of_the_queue_and_is_refused_beside_another_bench() {
        let p = crate::scratch::Scratch::new("bench-turn");
        let state = State::new(p.0.join("state")).unwrap();
        let long = Duration::from_secs(60);
        let lock = |n| assay_os::lock(&state.path(n)).unwrap();
        let bench = lock(assay_state::name::BENCH_LOCK);
        assert!(bench_turn(&state, long).is_none() && !state.exists(assay_state::name::BENCH_WAITS), "another bench");
        state.write(assay_state::name::BACKGROUND_DEFECTS, "a").unwrap();
        assert!(bench_turn(&state, long).is_none() && !state.exists(assay_state::name::BENCH_WAITS), "a mark whose queue is dead");
        let queue = lock(assay_state::name::BACKGROUND_LOCK);
        assert!(turn(&state, &["--mutate".into(), "defects".into()], &[]).is_none() && !state.exists(assay_state::name::BENCH_WAITS), "the defects never wait");
        std::thread::scope(|s| {
            s.spawn(|| {
                while !state.exists(assay_state::name::BENCH_WAITS) {
                    std::thread::yield_now();
                }
                drop(bench);
            });
            assert!(bench_turn(&state, long).is_some());
        });
        assert!(!state.exists(assay_state::name::BENCH_WAITS), "its turn came: the request is over");
        drop(queue);
    }
}
