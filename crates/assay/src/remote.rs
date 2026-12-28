//! C36: where a step's command runs, here or through `remote <template>`: pure decisions with their tests.

/// The word of `remote` that receives a step's command line.
pub const REMOTE_RUN: &str = "{run}";

/// C36: WHERE a step's command runs. `remote <template>` (absent = here) replaces `{run}` by the command line
/// as ONE word of the LOCAL shell (`word`): `ssh host cd /dir '&&' {run}` hands the remote shell the exact line, so its
/// output (`assay: <test> green ...`) comes back on stdout and the verdicts are written HERE by the same code as a local
/// run. WARNING: quoted for the local shell only, never twice: ssh joins its words and the remote shell reads them
/// once. Sending the tree is the step's `before` (it runs here).
pub fn remote_line(shell: &[String], remote: Option<&str>, line: &str) -> String {
    match remote {
        None => line.to_string(),
        Some(t) => t.replace(REMOTE_RUN, &word(quotes_of(shell).unwrap_or(Quotes::Posix), line)),
    }
}

/// C36: how the project's `shell` reads one word.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Quotes {
    /// `'...'`, a quote inside written `'\''`.
    Posix,
    /// `cmd`: no quote of its own. The word is written for the PROGRAM that receives it (`"..."`, `\"` inside), then every
    /// character `cmd` would read is held by `^`.
    Cmd,
}

/// The quoting of `shell` by its program's name, or none: a shell nobody proved is refused, never tried.
pub fn quotes_of(shell: &[String]) -> Option<Quotes> {
    let program = shell.first()?.rsplit(['/', '\\']).next()?.to_ascii_lowercase();
    match program.strip_suffix(".exe").unwrap_or(&program) {
        "sh" | "bash" | "dash" | "zsh" | "ksh" => Some(Quotes::Posix),
        "cmd" => Some(Quotes::Cmd),
        _ => None,
    }
}

/// `line` as ONE word (2026-12-23: the POSIX form was written under `cmd` too, which cut it at its first space).
fn word(quotes: Quotes, line: &str) -> String {
    if quotes == Quotes::Posix {
        return format!("'{}'", line.replace('\'', r"'\''"));
    }
    let (mut argument, mut slashes) = (String::from("\""), 0);
    for c in line.chars() {
        // A run of backslashes is literal, unless a quote follows: doubled then, and the quote held by one more.
        argument.push_str(&"\\".repeat(if c == '"' { slashes + 1 } else { 0 }));
        slashes = if c == '\\' { slashes + 1 } else { 0 };
        argument.push(c);
    }
    argument.push_str(&"\\".repeat(slashes));
    argument.push('"');
    argument.chars().flat_map(|c| "()%!^\"<>&|".contains(c).then_some('^').into_iter().chain([c])).collect()
}

/// C36: no `{run}` would run something else than the step; quotes around it all, ONE unknown program: refused by name.
pub fn remote_refusal(step: &str, template: &str, shell: &[String]) -> Option<String> {
    if quotes_of(shell).is_none() {
        return Some(format!("REFUSED: step {step}: `remote` hands its line as one word, and no quoting is known for `shell {}`: use `sh -c` or `cmd /C`", shell.join(" ")));
    }
    (!template.contains(REMOTE_RUN) || template.starts_with(['\'', '"']))
        .then(|| format!("REFUSED: step {step}: `remote` must hold {REMOTE_RUN} (the step's line) and never start with a quote (read as it is)"))
}

/// C36: WHICH runs of a step go through `remote`. `All` (default): every run. `Background`: the detached queue only,
/// so a remote machine that needs minutes to get ready never holds the foreground (it stays here, in its budget).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RemoteFor {
    All,
    Background,
}

/// C36: the step's two templates, decided ONCE when `assay.conf` is read: (foreground runs, detached queue).
/// WARNING: the split lives here, never as a flag at each call site: five `true`/`false` written in main.rs were
/// blind to the mutation (2026-12-21); the foreground reads `remote`, the queue `remote_background`, nothing else.
pub fn remote_split(remote: Option<String>, remote_for: RemoteFor) -> (Option<String>, Option<String>) {
    match remote_for {
        RemoteFor::All => (remote.clone(), remote),
        RemoteFor::Background => (None, remote),
    }
}

/// C36: `remote-for all|background` read. Refused by name: another value, `remote-for` without `remote` (it would
/// say where nothing goes), `background` on a step that has no queue (it would never go anywhere).
pub fn remote_for_of(step: &str, value: Option<&str>, has_remote: bool, queue: bool) -> Result<RemoteFor, String> {
    let r = match value {
        None | Some("all") => RemoteFor::All,
        Some("background") => RemoteFor::Background,
        Some(o) => return Err(format!("REFUSED: step {step}: `remote-for {o}`: the values are `all` (default) or `background`")),
    };
    if value.is_some() && !has_remote {
        return Err(format!("REFUSED: step {step}: `remote-for` without `remote` (there is nowhere to send the runs)"));
    }
    if r == RemoteFor::Background && !queue {
        return Err(format!("REFUSED: step {step}: `remote-for background` is for a queue step (only it has a background)"));
    }
    Ok(r)
}

/// C36: `remote-limit N` (milliseconds of ONE remote call) read. A remote call prepares a whole machine, plays,
/// answers (tens of minutes on GitHub): the step's `limit`, sized for a local run, would cut it every time. So it is
/// REQUIRED with `remote`, refused without it, never 0.
pub fn remote_limit_of(step: &str, has_remote: bool, value: Option<&str>) -> Result<Option<u64>, String> {
    match (has_remote, value) {
        (false, None) => Ok(None),
        (false, Some(_)) => Err(format!("REFUSED: step {step}: `remote-limit` without `remote` (nothing is sent anywhere)")),
        (true, None) => Err(format!("REFUSED: step {step}: `remote` without `remote-limit` (milliseconds of one remote call: the step's `limit` would cut it)")),
        (true, Some(v)) => match v.parse::<u64>() {
            Ok(n) if n > 0 => Ok(Some(n)),
            _ => Err(format!("REFUSED: step {step}: `remote-limit {v}` is not a whole number of milliseconds above 0")),
        },
    }
}

/// C36: the limit of ONE call: `remote-limit` when the call leaves (its template is set), the step's `limit` here.
pub fn call_limit(remote: Option<&str>, limit_ms: u64, remote_limit_ms: Option<u64>) -> u64 {
    match (remote, remote_limit_ms) {
        (Some(_), Some(r)) => r,
        _ => limit_ms,
    }
}

/// C36: `remote-superseded N` (milliseconds) read: a remote queue call younger than N ends when a newer tree's queue
/// waits for it. Absent = a call always goes to its end. Refused by name where no detached queue leaves, and at 0.
pub fn superseded_of(step: &str, queue_leaves: bool, value: Option<&str>) -> Result<Option<u64>, String> {
    match (queue_leaves, value) {
        (_, None) => Ok(None),
        (false, Some(_)) => Err(format!("REFUSED: step {step}: `remote-superseded` is for a queue step with `remote` (only its detached queue waits for another machine)")),
        (true, Some(v)) => match v.parse::<u64>() {
            Ok(n) if n > 0 => Ok(Some(n)),
            _ => Err(format!("REFUSED: step {step}: `remote-superseded {v}` is not a whole number of milliseconds above 0 (absent = never ended)")),
        },
    }
}

/// C36: is this remote call still wanted? Not once a newer bench has chosen the waiting tests for its own tree (`newer`)
/// AND asked for its queue (`wish`), while the call is younger than `within`: past it the end is near, its greens are
/// worth the wait. WARNING: `newer` alone is not enough: a bench that chose then ended without a queue would have cost
/// the verdicts for nothing.
pub fn still_wanted(within: Option<u64>, elapsed_ms: u64, newer: bool, wish: bool) -> bool {
    !(newer && wish && within.is_some_and(|w| elapsed_ms < w))
}

/// C36: what ONE queue call plays. Here: the first queued test (a red names its test, a bench takes the machine back
/// between two tests). Remote: EVERY queued test in one call, since each call prepares a whole machine (GitHub: ~20 min
/// before the first test, 2026-12-21): one call per test paid that preparation per test.
pub fn queue_call(queued: &[String], remote: bool) -> Vec<String> {
    let n = if remote { queued.len() } else { 1 };
    queued.iter().take(n).cloned().collect()
}

/// C36: how the journal names one queue call: the test itself, or how many tests from which first one.
pub fn queue_label(call: &[String]) -> String {
    match call {
        [one] => one.clone(),
        [first, ..] => format!("{} tests from {first}", call.len()),
        [] => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shell(s: &str) -> Vec<String> {
        s.split(' ').map(str::to_string).collect()
    }

    /// Reads ONE shell word as a POSIX shell does: '...' literal, a backslash outside quotes takes the next character.
    fn one_word(s: &str) -> String {
        let (mut out, mut quoted, mut chars) = (String::new(), false, s.chars());
        while let Some(c) = chars.next() {
            match (c, quoted) {
                ('\'', _) => quoted = !quoted,
                ('\\', false) => out.extend(chars.next()),
                (c, _) => out.push(c),
            }
        }
        out
    }

    #[test]
    fn a_remote_step_hands_its_exact_line_as_one_word_and_a_template_without_run_is_refused() {
        let line = r#"sh run.sh 'a b' "c" it's $HOME; echo \done"#;
        assert_eq!(remote_line(&shell("sh -c"), None, line), line, "no `remote`: the line runs here, untouched");
        let sent = remote_line(&shell("sh -c"), Some("ssh host cd /x '&&' {run}"), line);
        let word = sent.strip_prefix("ssh host cd /x '&&' ").expect("the template is kept around the line");
        assert_eq!(one_word(word), line, "the remote shell receives the exact line, quotes and $ included");
        assert!(remote_refusal("vm", "ssh host cd /x", &shell("sh -c")).unwrap().contains("{run}"));
        assert_eq!((remote_refusal("vm", "ssh host {run}", &shell("cmd /C")), remote_refusal("vm", "'sh x.sh {run}'", &shell("sh -c")).is_some()), (None, true));
        assert!(remote_refusal("vm", "ssh host {run}", &shell("fish -c")).unwrap().contains("`shell fish -c`"), "an unproven shell");
    }

    #[test]
    fn a_remote_queue_plays_every_queued_test_in_one_call_bounded_by_its_own_limit() {
        let q: Vec<String> = ["03-a", "01-b", "07-c"].iter().map(|s| s.to_string()).collect();
        assert_eq!(queue_call(&q, false), vec!["03-a".to_string()], "here: one test per call, the first queued");
        assert_eq!(queue_call(&q, true), q, "remote: the whole queue in one call, in its order");
        assert!(queue_call(&[], true).is_empty() && queue_call(&[], false).is_empty());
        assert_eq!(queue_label(&q[..1]), "03-a", "one test: its own name");
        assert_eq!(queue_label(&q), "3 tests from 03-a", "a group: how many, from which");
        assert_eq!(call_limit(Some("sh d.sh {run}"), 60_000, Some(7_200_000)), 7_200_000, "a call that leaves has its own bound");
        assert_eq!(call_limit(None, 60_000, Some(7_200_000)), 60_000, "a call made here keeps the step's limit");
        assert_eq!(remote_limit_of("vm", true, Some("7200000")), Ok(Some(7_200_000)));
        assert_eq!(remote_limit_of("vm", false, None), Ok(None));
        assert!(remote_limit_of("vm", true, None).unwrap_err().contains("without `remote-limit`"));
        assert!(remote_limit_of("vm", false, Some("5")).unwrap_err().contains("without `remote`"));
        assert!(remote_limit_of("vm", true, Some("0")).unwrap_err().contains("above 0"));
    }

    #[test]
    fn a_remote_call_is_ended_only_by_a_newer_tree_that_waits_and_while_it_is_young() {
        assert!(!still_wanted(Some(100), 99, true, true));
        assert!(still_wanted(Some(100), 100, true, true), "near its end: its greens are worth the wait");
        assert!(still_wanted(Some(100), 1, false, true), "the same tree asked again");
        assert!(still_wanted(Some(100), 1, true, false), "a bench that never asked for its queue");
        assert!(still_wanted(None, 1, true, true), "no setting: every call goes to its end");
        assert_eq!((superseded_of("vm", true, None), superseded_of("vm", false, None)), (Ok(None), Ok(None)));
        assert_eq!(superseded_of("vm", true, Some("540000")), Ok(Some(540_000)));
        assert!(superseded_of("vm", false, Some("5")).unwrap_err().contains("queue step with `remote`"));
        for bad in ["0", "soon"] {
            assert!(superseded_of("vm", true, Some(bad)).unwrap_err().contains("above 0"));
        }
    }

    #[test]
    fn a_background_only_remote_never_takes_a_foreground_run_and_is_refused_where_it_means_nothing() {
        let t = Some("sh far.sh {run}".to_string());
        assert_eq!(remote_split(t.clone(), RemoteFor::All), (t.clone(), t.clone()), "all: every run leaves");
        assert_eq!(remote_split(t.clone(), RemoteFor::Background), (None, t), "the foreground stays, the queue leaves");
        assert_eq!(remote_split(None, RemoteFor::All), (None, None), "no template: nothing leaves");
        assert_eq!(remote_for_of("vm", None, false, true), Ok(RemoteFor::All));
        assert_eq!(remote_for_of("vm", Some("all"), true, false), Ok(RemoteFor::All));
        assert_eq!(remote_for_of("vm", Some("background"), true, true), Ok(RemoteFor::Background));
        assert!(remote_for_of("vm", Some("front"), true, true).unwrap_err().contains("`remote-for front`"));
        assert!(remote_for_of("vm", Some("all"), false, true).unwrap_err().contains("without `remote`"));
        assert!(remote_for_of("rust", Some("background"), true, false).unwrap_err().contains("queue step"));
    }

    /// Each shell by its program's name, wherever it is installed.
    #[test]
    fn a_shell_is_quoted_by_its_programs_name() {
        for (s, q) in [("sh -c", Some(Quotes::Posix)), ("/usr/bin/bash -c", Some(Quotes::Posix)), ("x\\CMD.EXE /C", Some(Quotes::Cmd)), ("powershell -Command", None), ("cmdx", None)] {
            assert_eq!(quotes_of(&shell(s)), q, "{s}");
        }
        assert_eq!(quotes_of(&[]), None);
    }

    /// The `cmd` word read back: `^` holds a character, then the program's own rule (`\"` a quote, `"` a border).
    #[test]
    fn a_line_for_cmd_is_held_whole() {
        assert_eq!(word(Quotes::Cmd, "sh a.sh b"), "^\"sh a.sh b^\"");
        assert_eq!(word(Quotes::Cmd, r#"say "x" & y|%P%"#), r#"^"say \^"x\^" ^& y^|^%P^%^""#);
        assert_eq!(word(Quotes::Cmd, r#"a\b\"c\"#), r#"^"a\b\\\^"c\\^""#);
    }

    /// The REAL shells, not a model of them: the line sent through `sh -c {run}` prints what it prints run directly.
    /// Windows plays the same line through `cmd /C` too (2026-12-23: cut at its first space there).
    #[test]
    fn a_line_sent_through_a_shell_template_prints_what_it_prints_here() {
        let line = r#"printf '%s|' 'a b' "it's" '$x' 'c & d' "e \"f\"" 'g\h' '%PATH%'"#;
        let shells: &[&str] = if cfg!(windows) { &["sh -c", "cmd /C"] } else { &["sh -c"] };
        for s in shells {
            let sent = remote_line(&shell(s), Some("sh -c {run}"), line);
            let r = assay_os::run(&shell(s), &sent, &std::env::temp_dir(), &[], std::time::Duration::from_secs(20)).unwrap();
            assert_eq!(r.output.trim(), r#"a b|it's|$x|c & d|e "f"|g\h|%PATH%|"#, "{s}");
        }
    }
}
