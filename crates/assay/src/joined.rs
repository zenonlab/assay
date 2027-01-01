//! C31: two starts of the same run are ONE run, and a new run never erases the verdict of the one before it.
//! Paid 2027-01-01: a commit started its mutation behind the same one started by hand; it waited, emptied the log and
//! replayed everything (33 minutes of verdict erased). Every order of two starts: spec/Start.tla.

use super::*;
use assay_state::name::{BENCH_BEFORE, BODY_ASKED, BODY_KEY, BODY_LOCK, STATE_LOCK};

/// Asks for the detached run of `args` on the tree as it is now; true = that very run is already going: joined.
pub(crate) fn ask(b: &Bench, args: &[String]) -> Result<bool, String> {
    let tree = assay_git::tree(&b.root, &assay_git::throwaway_index(&b.state.dir().join("")))?;
    join(&b.state, &format!("{tree}\n{}", args.join("\n")), START_LIMIT)
}

/// The decision of `ask`. A run asked whose body never came within `limit` is dead: never joined. 🛑 The key is read and
/// written under `state.lock` together with the mark "asked": two starts at the same instant give one run.
fn join(state: &State, key: &str, limit: Duration) -> Result<bool, String> {
    let same = || state.read(BODY_KEY).as_deref() == Some(key.trim_end());
    if same() {
        let_begin(state, limit);
    }
    let _held = assay_os::lock(&state.path(STATE_LOCK))?;
    let going = state.exists(BODY_ASKED) || assay_os::held(&state.path(BODY_LOCK)) == Some(true);
    if going && same() {
        return Ok(true);
    }
    let w = |n, t| state.write(n, t).map_err(|e| format!("REFUSED: the detached run is not noted ({e})"));
    w(BODY_KEY, key)?;
    // Until its body holds the lock, this run is "asked": `assay wait` waits for it, never calls it dead.
    w(BODY_ASKED, "")?;
    Ok(false)
}

/// The run just asked could not start: nobody may wait for it or join it.
pub(crate) fn forget(state: &State) {
    let _ = state.remove(BODY_ASKED);
    let _ = state.remove(BODY_KEY);
}

/// Called before the log is emptied: a log that holds a verdict is kept; one without says nothing worth keeping.
pub(crate) fn keep_before(state: &State, log: &Path) {
    if std::fs::read_to_string(log).is_ok_and(|t| verdict_lines(&t).next().is_some()) {
        let _ = std::fs::copy(log, state.path(BENCH_BEFORE));
    }
}

/// What the run before this one ended with, for `assay status` while this one has no verdict yet.
pub(crate) fn before(state: &State) -> Vec<String> {
    let log = std::fs::read_to_string(state.path(BENCH_BEFORE)).unwrap_or_default();
    verdict_lines(&log).map(|l| format!("the run before it: {l}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detached::tests::{BOTH, waiting};

    fn fresh(name: &str) -> (PathBuf, State) {
        let d = std::env::temp_dir().join(format!("assay-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let state = State::new(&d).unwrap();
        (d, state)
    }

    /// Sabotages: the second start always begins its own run; joins a run of other code, an ended one, a dead one.
    #[test]
    fn two_starts_of_the_same_run_are_one_run() {
        let (d, state) = fresh("joined");
        let soon = Duration::from_millis(30);
        let ask = |key: &str| join(&state, key, soon).unwrap();
        // A neighbour test that starts a process holds a copy of a released lock until its exec: DECLARED time, 2 s.
        let plays_again = |key: &str| {
            let t = Instant::now();
            while ask(key) {
                assert!(t.elapsed() < Duration::from_secs(2), "{key}: joined to a run that does not go");
            }
        };
        let body = || {
            let held = assay_os::lock(&state.path(BODY_LOCK)).unwrap();
            state.remove(BODY_ASKED).unwrap();
            held
        };
        assert!(!ask("tree\n"), "nothing goes: it starts");
        let held = body();
        assert!(ask("tree\n"), "the same run goes");
        assert!(!state.exists(BODY_ASKED), "nothing was asked beside it");
        assert!(!ask("other\n"), "other code is another run");
        assert!(ask("other\n"), "asked behind the one that goes: joined too");
        state.remove(BODY_ASKED).unwrap();
        drop(held);
        // Ended: asked again, it plays again. Then asked and its body never came: dead, never joined.
        plays_again("other\n");
        plays_again("other\n");
        forget(&state);
        assert!(!state.exists(BODY_ASKED) && !state.exists(BODY_KEY));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// The real command, its detach line only written down. Sabotages: `start` never asks whether its run already goes;
    /// it asks, then starts nothing or starts what it joined (blind 2027-01-01: only the mark was read).
    #[test]
    fn a_start_beside_the_same_run_starts_nothing() {
        let (d, state) = waiting("joined", false, BOTH);
        let conf = std::fs::read_to_string(d.join("assay.conf")).unwrap();
        std::fs::write(d.join("assay.conf"), conf.replace("detach native", "detach >>.git/started echo")).unwrap();
        let begun = |args: &[&str]| {
            assert_eq!(start(&d, &args.iter().map(|a| a.to_string()).collect::<Vec<_>>()), GREEN);
            let asked = state.exists(BODY_ASKED);
            let _ = state.remove(BODY_ASKED);
            let started = std::fs::remove_file(d.join(".git/started")).is_ok();
            assert_eq!(started, asked, "a run asked is started, a joined one is not");
            asked
        };
        let held = assay_os::lock(&state.path(BODY_LOCK)).unwrap();
        assert!(begun(&["--mutate", "auto"]));
        assert!(!begun(&["--mutate", "auto"]), "joined");
        assert!(begun(&[]), "other arguments are another run");
        std::fs::write(d.join("c.q"), "x").unwrap();
        assert!(begun(&[]), "the code changed: another run");
        drop(held);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Sabotages: the verdict erased with the log; a log without one put in its place.
    #[test]
    fn a_new_run_keeps_the_verdict_of_the_one_before() {
        let (d, state) = fresh("before");
        let log = state.path(assay_state::name::BENCH_LOG);
        assert!(before(&state).is_empty());
        for text in ["building\nBENCH RED: x\nEND 1\n", "building\n"] {
            std::fs::write(&log, text).unwrap();
            drop(begin(&state, &log).unwrap());
            assert_eq!(std::fs::read_to_string(&log).unwrap(), "");
            assert_eq!(before(&state), ["the run before it: BENCH RED: x", "the run before it: END 1"]);
        }
        let _ = std::fs::remove_dir_all(&d);
    }
}
