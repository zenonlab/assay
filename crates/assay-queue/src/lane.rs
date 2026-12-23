//! LANES (contract C35): what a launcher that plays tests on N copies at once decides, pure, so no launcher keeps
//! its own copy of a verdict rule. The launcher does the acts (clone, play, read the copy's journal, judge, throw)
//! and asks here: `assay lane count|frozen|verdict|slowest`.
//! WARNING: a test is GREEN only when it ended 0, within its ceiling, its state judged clean and nothing made it
//! unknown; anything else is red or unknown, NAMED, never green by default.
//! WARNING: these rules were the shell of a launcher that plays tests on copies of a virtual machine (2026-12-21);
//! its project's guards replay them against this command.

/// Copies started at once: the lanes asked (at least 1), never more than the tests to play (0 tests = 0 copies).
pub fn count(asked: u64, tests: u64) -> u64 {
    asked.max(1).min(tests)
}

/// The code that says "unknown" (not proven), and the ones a test names itself with (its own red, cut by its ceiling).
pub const UNKNOWN: i32 = 3;
pub const OWN_RED: [i32; 2] = [1, 124];
/// The code of a remote session whose connection was lost (OpenSSH's own exit code for its errors).
pub const LOST: i32 = 255;

/// Whether a play may come from a FROZEN copy, so the launcher reads the copy's kernel journal and, if it froze,
/// replays ONCE on a fresh copy (a 2nd freeze = unknown): failed or over its ceiling, not already unknown, and at
/// least `least_ms` long (a freeze shorter than the kernel's lockup threshold is never written).
pub fn may_be_frozen(code: i32, ms: u64, ceiling_ms: u64, least_ms: u64) -> bool {
    (code != 0 || ms > ceiling_ms) && code != UNKNOWN && ms >= least_ms
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    Green,
    Red,
    TooLong,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Verdict {
    pub kind: Kind,
    /// The tests after this one are not played (the judge said the state it left must not be run on).
    pub skip_rest: bool,
    /// Why, one line each, for the launcher to print after its red marker and the test's name.
    pub causes: Vec<String>,
}

/// The verdict of one play: `code` of the test, `ms` it took, its `ceiling_ms`, `judge` = the code of the state
/// judge (`assay between`: 0 clean, 1 this test red, 2 stop the rest), `unknown` = the launcher could not prove it
/// (copy not started, frozen twice).
pub fn verdict(code: i32, ms: u64, ceiling_ms: u64, judge: i32, unknown: bool) -> Verdict {
    let mut causes = vec![];
    let mut code = code;
    let mut skip_rest = false;
    match judge {
        0 => {}
        1 => code = if code != 0 { code } else { 1 },
        2 => skip_rest = true,
        j => {
            causes.push(format!("assay between ended with code {j} (state not judged)"));
            code = if code != 0 { code } else { 1 };
        }
    }
    let kind = if unknown {
        Kind::Unknown
    } else if code != 0 {
        if code == LOST {
            causes.push(format!("ended with code {LOST}: connection to the copy lost"));
        } else if !OWN_RED.contains(&code) {
            causes.push(format!("ended with code {code} without a red of its own (script error in the test)"));
        }
        Kind::Red
    } else if ms > ceiling_ms {
        Kind::TooLong
    } else {
        Kind::Green
    };
    Verdict { kind, skip_rest, causes }
}

/// The slowest step of a too-long play: the longest gap between two timed lines of its output (`… [N ms]` at the
/// end of a line, or `<tag> N ms:` anywhere in it, the tag winning on a line with both), with the line it ended
/// on. `None` = no timed step.
pub fn slowest_step(output: &str, tag: &str) -> Option<(u64, String)> {
    let (mut last, mut best): (u64, Option<(u64, String)>) = (0, None);
    for l in output.lines() {
        let Some(n) = tagged(l, tag).or_else(|| bracketed(l)) else { continue };
        let gap = n.saturating_sub(last);
        if gap > best.as_ref().map_or(0, |b| b.0) {
            best = Some((gap, l.to_string()));
        }
        last = n;
    }
    best
}

fn digits(s: &str) -> &str {
    &s[..s.bytes().take_while(u8::is_ascii_digit).count()]
}

fn bracketed(l: &str) -> Option<u64> {
    let x = l.strip_suffix(" ms]")?.rsplit_once('[')?.1;
    (!x.is_empty() && digits(x) == x).then(|| x.parse().ok()).flatten()
}

/// The FIRST `<tag> N ms:` of the line (a tag not followed by a number is passed over, like a regex would).
fn tagged(l: &str, tag: &str) -> Option<u64> {
    let t = format!("{tag} ");
    l.match_indices(&t).find_map(|(i, _)| {
        let rest = &l[i + t.len()..];
        let d = digits(rest);
        (!d.is_empty() && rest[d.len()..].starts_with(" ms:")).then(|| d.parse().ok()).flatten()
    })
}

/// The first error a SHELL wrote in a test's output (`bash: line 459: mkfs.vfat: command not found`, `sh: 3: x: not
/// found`, any path to that shell, French `ligne`): a step of the test did not run, so what the test says after it
/// proves nothing. The ONE pattern of the fleet (a launcher asks `assay lane hollow`).
/// WARNING: a green over such a line is HOLLOW, never kept (2026-12-23: a remote route green with its disk never made).
/// The notice of a killed job (`bash: line 3:  4567 Killed`) is no error: it starts with a space or a number.
pub fn shell_error(output: &str) -> Option<&str> {
    output.lines().map(|l| l.trim_end_matches('\r')).find(|l| {
        let Some((who, rest)) = l.split_once(": ") else { return false };
        if !matches!(who.rsplit('/').next(), Some("bash" | "sh" | "dash")) {
            return false;
        }
        let rest = rest.strip_prefix("line ").or_else(|| rest.strip_prefix("ligne ")).unwrap_or(rest);
        let number = digits(rest);
        let said = rest[number.len()..].trim_start_matches([' ', '\u{a0}']).strip_prefix(": ");
        !number.is_empty() && said.and_then(|s| s.chars().next()).is_some_and(|c| c != ' ' && !c.is_ascii_digit())
    })
}

/// The cause a hollow green is red for, at most 300 characters of the shell's own line.
pub fn hollow(output: &str) -> Option<String> {
    shell_error(output).map(|l| format!("a step did not run: {}", l.chars().take(300).collect::<String>()))
}

/// Only `slowest` and `hollow` read their input: any other question never waits on stdin.
pub fn reads_input(args: &[String]) -> bool {
    matches!(args.first().map(String::as_str), Some("slowest" | "hollow"))
}

/// `assay lane <what> <args>` (stdin read only by `slowest` and `hollow`): the text to print and the exit code, or a refusal.
/// - `count <asked> <tests>` ⇒ the number of copies;
/// - `frozen <code> <ms> <ceiling-ms> <least-ms>` ⇒ exit 0 when the play may come from a frozen copy, 1 otherwise;
/// - `verdict <code> <ms> <ceiling-ms> <judge-code> <unknown 0|1>` ⇒ one `cause: …` line per cause, then
///   `<green|red|too-long|unknown> <go|skip-rest>`;
/// - `slowest <tag>` ⇒ `<gap ms> <line>` of the slowest timed step of the output on stdin, nothing (exit 1) if none;
/// - `hollow` ⇒ `a step did not run: <line>` when a shell wrote an error in the output on stdin, nothing (exit 1) if none.
pub fn command(args: &[String], stdin: &str) -> Result<(String, i32), String> {
    fn num<T: std::str::FromStr>(w: &str, what: &str) -> Result<T, String> {
        w.parse().map_err(|_| format!("REFUSED: assay lane: {what} \"{w}\" is not a whole number in range"))
    }
    // An exit code is what a shell gives: 0 to 255, never negative (a typo there must not pass for a verdict).
    let exit = |w: &str, what: &str| num::<u8>(w, what).map(i32::from);
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    Ok(match a.as_slice() {
        ["count", asked, tests] => (format!("{}\n", count(num(asked, "asked")?, num(tests, "tests")?)), 0),
        ["frozen", code, ms, ceiling, least] => {
            let f = may_be_frozen(exit(code, "code")?, num(ms, "ms")?, num(ceiling, "ceiling")?, num(least, "least")?);
            (String::new(), if f { 0 } else { 1 })
        }
        ["verdict", code, ms, ceiling, judge, unknown @ ("0" | "1")] => {
            let v = verdict(exit(code, "code")?, num(ms, "ms")?, num(ceiling, "ceiling")?, exit(judge, "judge")?, *unknown == "1");
            let kind = match v.kind {
                Kind::Green => "green",
                Kind::Red => "red",
                Kind::TooLong => "too-long",
                Kind::Unknown => "unknown",
            };
            let causes: String = v.causes.iter().map(|c| format!("cause: {c}\n")).collect();
            (format!("{causes}{kind} {}\n", if v.skip_rest { "skip-rest" } else { "go" }), 0)
        }
        ["slowest", tag] if !tag.is_empty() => match slowest_step(stdin, tag) {
            Some((gap, line)) => (format!("{gap} {line}\n"), 0),
            None => (String::new(), 1),
        },
        ["hollow"] => match hollow(stdin) {
            Some(cause) => (format!("{cause}\n"), 0),
            None => (String::new(), 1),
        },
        _ => return Err("REFUSED: assay lane count <asked> <tests> | frozen <code> <ms> <ceiling-ms> <least-ms> | verdict <code> <ms> <ceiling-ms> <judge-code> <0|1> | slowest <tag> | hollow".into()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lane_command_answers_each_question_or_refuses_by_name() {
        let c = |w: &str, i: &str| command(&w.split_whitespace().map(str::to_string).collect::<Vec<_>>(), i);
        assert_eq!(c("count 4 2", ""), Ok(("2\n".into(), 0)));
        let w = |s: &str| s.split_whitespace().map(str::to_string).collect::<Vec<_>>();
        assert!(reads_input(&w("slowest T")) && !reads_input(&w("count 4 2")) && !reads_input(&[]) && reads_input(&w("hollow")), "only slowest and hollow read stdin");
        assert_eq!(c("hollow", "ok\nbash: line 4: x: command not found\n"), Ok(("a step did not run: bash: line 4: x: command not found\n".into(), 0)));
        assert_eq!(c("hollow", "ok\n"), Ok((String::new(), 1)));
        assert_eq!(c("frozen 1 30000 10000 20000", ""), Ok((String::new(), 0)));
        assert_eq!(c("frozen 0 3000 10000 20000", ""), Ok((String::new(), 1)));
        assert_eq!(c("verdict 0 1 10 2 0", ""), Ok(("green skip-rest\n".into(), 0)));
        assert_eq!(c("verdict 0 11 10 0 0", ""), Ok(("too-long go\n".into(), 0)));
        assert_eq!(c("verdict 9 1 10 7 1", ""), Ok(("cause: assay between ended with code 7 (state not judged)\nunknown go\n".into(), 0)));
        assert_eq!(c("verdict 1 1 10 0 0", ""), Ok(("red go\n".into(), 0)));
        assert_eq!(c("slowest jalon", "a [5 ms]\n"), Ok(("5 a [5 ms]\n".into(), 0)));
        assert_eq!(c("slowest jalon", "x\n"), Ok((String::new(), 1)));
        for bad in ["", "count 1", "count x 2", "verdict 0 1 10 0 2", "frozen -1 1 1 1", "verdict 256 1 10 0 0", "verdict 0 1 10 -1 0", "frozen 1 1 1", "slowest", "nope"] {
            assert!(c(bad, "").is_err(), "{bad}");
        }
    }

    #[test]
    fn a_shell_error_makes_a_green_hollow_and_a_job_notice_does_not() {
        for bad in [
            "bash: line 459: mkfs.vfat: command not found",
            "bash: ligne 332: $2 : variable sans liaison",
            "bash: ligne 7\u{a0}: x : commande introuvable",
            "sh: 3: x: not found",
            "dash: 12: y: not found\r",
            "/usr/bin/bash: line 1: z: No such file or directory",
        ] {
            assert_eq!(shell_error(&format!("GREEN a\n{bad}\nGREEN b\n")), Some(bad.trim_end_matches('\r')), "{bad}");
        }
        for fine in [
            "bash: line 3:  4567 Killed  cat",
            "bash: line 3: 4567 Killed",
            "bash: line 3: ",
            "bash: line x: y",
            "bash: warning: y",
            "fish: 3: x: not found",
            "a bash: line 3: quoted",
            "mybash: 3: x",
            "sh",
            "sh: 12",
            "",
        ] {
            assert_eq!(shell_error(fine), None, "{fine}");
        }
        let long = format!("sh: 1: {}", "x".repeat(500));
        assert_eq!(hollow(&long).map(|c| c.chars().count()), Some(300 + "a step did not run: ".len()));
    }

    #[test]
    fn copies_never_outnumber_the_tests_and_one_is_the_least() {
        assert_eq!((count(0, 5), count(3, 5), count(8, 5), count(2, 0), count(1, 1)), (1, 3, 5, 0, 1));
    }

    #[test]
    fn only_a_long_failed_play_is_suspected_frozen() {
        let f = |c, ms| may_be_frozen(c, ms, 60_000, 20_000);
        assert!(f(1, 20_000), "at the threshold");
        assert!(f(0, 60_001), "over its ceiling");
        assert!(!f(0, 60_000), "green at its ceiling");
        assert!(!f(1, 19_999), "too short to be a freeze");
        assert!(!f(UNKNOWN, 30_000), "already unknown");
        assert!(f(124, 90_000), "cut");
    }

    #[test]
    fn a_play_is_green_only_when_everything_says_so() {
        let v = |c, ms, j, u| verdict(c, ms, 10_000, j, u);
        assert_eq!(v(0, 9_000, 0, false), Verdict { kind: Kind::Green, skip_rest: false, causes: vec![] });
        assert_eq!(v(0, 10_000, 0, false).kind, Kind::Green, "at its ceiling");
        assert_eq!(v(0, 10_001, 0, false).kind, Kind::TooLong);
        assert_eq!(v(1, 1, 0, false), Verdict { kind: Kind::Red, skip_rest: false, causes: vec![] });
        assert_eq!(v(124, 1, 0, false).causes.len(), 0, "a cut test names itself");
        assert_eq!(v(LOST, 1, 0, false).causes, vec!["ended with code 255: connection to the copy lost"]);
        assert_eq!(v(2, 1, 0, false).causes, vec!["ended with code 2 without a red of its own (script error in the test)"]);
        assert_eq!(v(0, 1, 1, false), Verdict { kind: Kind::Red, skip_rest: false, causes: vec![] }, "the judge found a leftover");
        assert_eq!(v(5, 1, 1, false).causes.len(), 1, "a red keeps its own code under a red judge");
        assert_eq!(v(0, 1, 2, false), Verdict { kind: Kind::Green, skip_rest: true, causes: vec![] });
        assert_eq!(v(0, 99_999, 2, false).kind, Kind::TooLong, "skipping the rest never clears this one");
        let j = v(0, 1, 7, false);
        assert_eq!((j.kind, j.causes), (Kind::Red, vec!["assay between ended with code 7 (state not judged)".to_string()]));
        assert_eq!(v(1, 99_999, 1, true).kind, Kind::Unknown, "unknown wins: never red nor green");
        assert_eq!(v(9, 1, 0, true).causes.len(), 0, "an unknown names no code");
    }

    #[test]
    fn the_slowest_step_is_the_longest_gap_between_timed_lines() {
        let out = "start\nvert a [100 ms]\njalon 900 ms: b\nnoise [x ms]\nROUGE c [1000 ms]\nx jalon y jalon 4000 ms: d\n";
        assert_eq!(slowest_step(out, "jalon"), Some((3000, "x jalon y jalon 4000 ms: d".to_string())));
        assert_eq!(slowest_step("vert a [500 ms]\n", "jalon"), Some((500, "vert a [500 ms]".to_string())));
        assert_eq!(slowest_step("nothing timed\njalon x ms: y\n[ ms]\n", "jalon"), None);
        assert_eq!(slowest_step("a [300 ms]\nb [200 ms]\n", "jalon"), Some((300, "a [300 ms]".to_string())), "a clock going back is no gap");
        assert_eq!(slowest_step("jalon 700 ms: z [50 ms]\n", "jalon"), Some((700, "jalon 700 ms: z [50 ms]".to_string())), "the tag wins on its line");
        assert_eq!(slowest_step("a [10 ms] tail\n", "jalon"), None, "a bracket not at the end is no time");
    }
}
