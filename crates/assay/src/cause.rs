//! C19, C36: why a command gave no verdict, in the words its own programs wrote for it, and what the detached queue
//! left to say: nobody reads its journal, so the next pass and `assay status` say it.

use super::*;

/// The words that open the line of a cause when the project declares none (`cause-words`): assay's own refusals.
pub(crate) const WORDS: [&str; 2] = ["REFUSED:", "UNKNOWN:"];

/// `cause-words` read: absent = `WORDS`; declared without a word = refused (nothing would ever name a cause).
pub(crate) fn words(declared: bool, given: Vec<String>) -> Result<Vec<String>, String> {
    match (declared, given.is_empty()) {
        (false, _) => Ok(WORDS.map(String::from).to_vec()),
        (_, false) => Ok(given),
        _ => Err("REFUSED: assay.conf: `cause-words` takes at least one word (absent = REFUSED: UNKNOWN:)".into()),
    }
}

/// The FIRST line that opens with a cause word (what follows a refusal is its echo); without one, the last line that
/// is not a protocol line (`assay: <test> unknown`), else « no output ».
pub(crate) fn of(output: &str, words: &[String]) -> String {
    let said = || output.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with("assay: ") && !l.starts_with("assay-red: "));
    let named = said().find(|l| words.iter().any(|w| l.starts_with(w.as_str())));
    named.or(said().next_back()).unwrap_or("no output").chars().take(300).collect()
}

/// `assay cause`: the cause in the output given on stdin, by the project's own words (a `remote` template asks it here
/// for a machine's log, never by a rule of its own).
pub(crate) fn command(dir: &Path, rest: &[String]) -> i32 {
    let [] = rest else {
        say("REFUSED: assay cause reads the text on stdin, it takes no argument");
        return REFUSED;
    };
    let mut text = String::new();
    let _ = std::io::Read::read_to_string(&mut std::io::stdin(), &mut text);
    match load(dir) {
        Ok((_, _, s)) => {
            say(&of(&text, &s.cause_words));
            GREEN
        }
        Err(e) => {
            say(&e);
            REFUSED
        }
    }
}

/// What a note of the detached queue is about: said while tests wait, or until the defects are played again.
pub(crate) const QUEUE: &str = "queue";
pub(crate) const DEFECTS: &str = "defects";

/// One line kept for the next pass and `assay status`. Written by the holder of `background.lock` alone, emptied when
/// the next queue starts.
pub(crate) fn note(state: &State, about: &str, text: &str) {
    let mut lines = state.lines(assay_state::name::BACKGROUND_SAID);
    lines.push(format!("{about}: {text}"));
    let _ = state.write_lines(assay_state::name::BACKGROUND_SAID, &lines);
}

/// The defects are looked at again: what the queue said of them is over.
pub(crate) fn forget_defects(state: &State) {
    let mut lines = state.lines(assay_state::name::BACKGROUND_SAID);
    lines.retain(|l| !l.starts_with(DEFECTS));
    let _ = state.write_lines(assay_state::name::BACKGROUND_SAID, &lines);
}

/// What the detached queue left to say. A stop is over once no test waits any more.
pub(crate) fn noted(state: &State) -> Vec<String> {
    let waiting = !state.lines(assay_state::name::QUEUED).is_empty();
    let lines = state.lines(assay_state::name::BACKGROUND_SAID).into_iter();
    lines.filter(|l| waiting || !l.starts_with(QUEUE)).map(|l| format!("BACKGROUND {l}")).collect()
}

/// C36 `remote-check`: why this queue is NOT sent, or nothing. Asked here before each remote call: a machine that needs
/// minutes to get ready must not be the one to say it.
pub(crate) fn not_sent(b: &Bench, st: &StepSettings) -> Option<String> {
    let check = st.remote_background.as_ref().and(st.remote_check.as_ref())?;
    match shell(b, check, st.limit_ms) {
        Ok(r) if r.ok() => None,
        Ok(r) if r.timed_out => Some(format!("`remote-check` cut at its limit ({} ms)", st.limit_ms)),
        Ok(r) => Some(of(&r.output, &b.s.cause_words)),
        Err(e) => Some(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Sabotage: a file name taken for the text, whose cause would be « no output ».
    #[test]
    fn the_cause_is_read_on_stdin_never_in_a_named_file() {
        assert_eq!(command(Path::new("."), &["log.txt".into()]), REFUSED);
    }

    fn own() -> Vec<String> {
        words(false, vec![]).unwrap()
    }

    /// Sabotages: the last word of a run kept although a refusal is written above it; the echo of a refusal for the cause.
    #[test]
    fn a_run_without_a_verdict_says_the_line_written_for_its_cause() {
        assert_eq!(of("start\nassay model: CANNOT MEASURE: no TLC\nassay: Remote unknown 12\n\n", &own()), "assay model: CANNOT MEASURE: no TLC");
        assert_eq!(of("assay: Remote unknown 12\nassay-red: a b\n", &own()), "no output");
        assert_eq!(of("start\n  REFUSED: assay.conf: x\nUNKNOWN: the queue\ncleaning\n", &own()), "REFUSED: assay.conf: x");
        let mine = words(true, vec!["ROUGE".into()]).unwrap();
        assert_eq!(of("REFUSED: x\nROUGE: no disk\nend\n", &mine), "ROUGE: no disk", "the project's words, and only them");
        assert!(words(true, vec![]).unwrap_err().contains("cause-words"));
    }

    /// Sabotages: a stop said for ever; what the queue said of the defects hidden with it.
    #[test]
    fn a_stop_of_the_queue_is_said_while_tests_wait_and_the_defects_until_they_play() {
        let p = crate::scratch::Scratch::new("noted");
        let state = State::new(p.0.join("state")).unwrap();
        state.write(assay_state::name::QUEUED, "a").unwrap();
        note(&state, QUEUE, "stopped");
        note(&state, DEFECTS, "blind");
        assert_eq!(noted(&state), ["BACKGROUND queue: stopped", "BACKGROUND defects: blind"]);
        state.write(assay_state::name::QUEUED, "").unwrap();
        assert_eq!(noted(&state), ["BACKGROUND defects: blind"]);
        forget_defects(&state);
        assert!(noted(&state).is_empty() && state.lines(assay_state::name::BACKGROUND_SAID).len() == 1);
    }

    /// Sabotages: sent although the check refused; the check never asked; its cause lost; a stop kept after a good run.
    #[test]
    fn a_queue_the_check_refuses_is_not_sent_and_its_cause_is_said() {
        for (check, sent) in [("echo REFUSED: too old&& exit 1", false), ("exit 0", true)] {
            let (d, state) = detached::tests::waiting(&format!("check-{sent}"), true, detached::tests::BOTH);
            let conf = std::fs::read_to_string(d.join("assay.conf")).unwrap();
            std::fs::write(d.join("assay.conf"), format!("{conf}remote-check {check}\n")).unwrap();
            note(&state, QUEUE, "an older stop");
            assert_eq!(background(&d, "q"), GREEN);
            let said = noted(&state).join("\n");
            assert_eq!((state.lines(assay_state::name::QUEUED).is_empty(), said.contains("REFUSED: too old")), (sent, !sent), "{said}");
            assert!(!said.contains("older"), "a queue that starts forgets what the one before said");
            let _ = std::fs::remove_dir_all(&d);
        }
    }

    /// Paid 2026-12-31: « the runner gave no verdict (unknown) », the refusal of the remote machine read by hand.
    #[test]
    fn a_queue_without_a_verdict_keeps_the_cause_its_machine_wrote() {
        let (d, state) = detached::tests::waiting("cause", true, "echo REFUSED: setting x&& echo over");
        assert_eq!(background(&d, "q"), GREEN);
        assert!(noted(&state).concat().contains("REFUSED: setting x"), "{:?}", noted(&state));
        assert!(state.read(assay_state::name::BACKGROUND_JOURNAL).unwrap().contains("(unknown): REFUSED: setting x"));
        let _ = std::fs::remove_dir_all(&d);
    }
}
