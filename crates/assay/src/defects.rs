//! C41: a test nobody ever saw fail protects nothing. The project declares, test by test, one real defect
//! (`defects <file>`); a green pass plays each test on ITS defect until it was seen red once, and again when the test
//! or its defect is rewritten.

use super::*;

/// What a missing proof does (`defects-proof`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Proof {
    /// The pass ends red on a defect no test sees, and `assay proven` is not.
    Refuse,
    /// Played and said, the verdict unchanged.
    Warn,
    /// Nothing is played by itself.
    Off,
}

/// The project's settings of C41.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Policy {
    /// The file of the defects, one line each (`rows`).
    pub table: String,
    pub proof: Proof,
    pub when: defects_queue::When,
    /// Words of a red message that prove nothing (a test CUT by its launcher says as much of a frozen machine).
    pub no_proof: Vec<String>,
}

/// The settings read together: one without the other is refused, never a default (C17).
pub fn policy(table: Option<&str>, proof: Option<&str>, when: Option<&str>, no_proof: Vec<String>) -> Result<Option<Policy>, String> {
    let (table, proof) = match (table, proof) {
        (None, None) if no_proof.is_empty() && when.is_none() => return Ok(None),
        (Some(t), Some(p)) if !t.trim().is_empty() => (t.trim().to_string(), p),
        _ => return Err("REFUSED: assay.conf: `defects <file>` and `defects-proof refuse|warn|off` go together (`defects-when`, `defects-no-proof` only with them)".into()),
    };
    let proof = match proof {
        "refuse" => Proof::Refuse,
        "warn" => Proof::Warn,
        "off" => Proof::Off,
        o => return Err(format!("REFUSED: assay.conf: `defects-proof {o}`: the values are refuse, warn or off")),
    };
    Ok(Some(Policy { table, proof, when: defects_queue::when_of(when)?, no_proof }))
}

/// One declared defect: `<test> @@ <file> @@ <text there exactly once> @@ <text put in its place>`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub test: String,
    pub file: String,
    pub old: String,
    pub new: String,
}

const CUT: &str = " @@ ";

impl Row {
    fn line(&self) -> String {
        [&self.test, &self.file, &self.old, &self.new].map(String::as_str).join(CUT)
    }
}

/// The table read whole: a line that is no defect is refused by its number, never skipped.
pub fn rows(text: &str) -> Result<Vec<Row>, String> {
    let lines = text.lines().enumerate().filter(|(_, l)| !l.trim().is_empty() && !l.starts_with('#'));
    lines
        .map(|(i, l)| match l.splitn(4, CUT).collect::<Vec<_>>()[..] {
            [test, file, old, new] if !test.is_empty() && !file.is_empty() && !old.is_empty() && old != new => Ok(Row { test: test.into(), file: file.into(), old: old.into(), new: new.into() }),
            _ => Err(format!("REFUSED: defects, line {}: the form is `<test> @@ <file> @@ <text there once> @@ <other text>`", i + 1)),
        })
        .collect()
}

/// `text` with the defect in place; none when its text is not there exactly once (nobody could say which one broke).
pub fn placed(text: &str, row: &Row) -> Option<String> {
    let at = text.find(&row.old)?;
    let rest = &text[at + row.old.len()..];
    (!rest.contains(&row.old)).then(|| format!("{}{}{rest}", &text[..at], row.new))
}

/// The proof of one row: the test's own content and the defect, so rewriting either one asks for a new proof.
fn proof_line(content: &str, row: &Row) -> String {
    format!("{content} {}", row.line())
}

/// What one test made of its defect.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Seen {
    /// Red, by this message.
    Red(String),
    /// Green on the broken code: the test is blind.
    Blind,
    /// The broken code does not build: the row proves nothing until it is rewritten.
    Unbuilt,
    /// No verdict, and why: asked again by the next pass.
    Unknown(String),
}

/// `fate`, `unjudged`: what the steps noted; `outcome`: the test's own verdict, the only one that proves anything.
pub fn seen(fate: Option<Fate>, unjudged: Option<&str>, outcome: Option<&Outcome>, no_proof: &[String]) -> Seen {
    if let Some(why) = unjudged {
        return Seen::Unknown(why.to_string());
    }
    if fate == Some(Fate::Unbuilt) {
        return Seen::Unbuilt;
    }
    let Some(o) = outcome else { return Seen::Unknown("it gave no verdict of its own".into()) };
    match o.verdict {
        Verdict::Green => Seen::Blind,
        Verdict::Unknown => Seen::Unknown("its target was not reached".into()),
        Verdict::Red if plan::mutant_fate(RED, std::slice::from_ref(o)) == Fate::Unbuilt => Seen::Unbuilt,
        Verdict::Red => match no_proof.iter().find(|w| o.message.contains(w.as_str())) {
            Some(w) => Seen::Unknown(format!("\"{w}\" proves nothing: {}", o.message)),
            None => Seen::Red(o.message.clone()),
        },
    }
}

/// The code of a pass whose defects left `blind` tests that see nothing and `unknown` ones without a verdict.
pub fn verdict(proof: Proof, blind: usize, unknown: usize) -> i32 {
    match (proof, blind, unknown) {
        (Proof::Refuse, 1.., _) => RED,
        (Proof::Refuse, 0, 1..) => UNKNOWN,
        _ => GREEN,
    }
}

/// The open defects are asked after an ordinary pass that has nothing against it: `against` = steps too slow, steps too
/// slow beside foreign load, targets not reached.
pub fn asked_now(ordinary: bool, against: [usize; 3]) -> bool {
    ordinary && against == [0; 3]
}

/// A row still to prove on the bench's tree.
struct Open {
    row: Row,
    step: String,
    /// The object of the test's own file.
    content: String,
    /// Its text stands exactly once in its file.
    has_place: bool,
}

/// The rows of the bench's tree without a proof, plus those whose defect has no place any more. A row naming no test is
/// refused: it would prove nothing for ever.
fn open(b: &Bench, p: &Policy) -> Result<Vec<Open>, String> {
    let all = rows(&assay_git::show(&b.root, &b.tree, &p.table)?)?;
    let ids: std::collections::HashMap<String, String> = assay_git::files(&b.root, &b.tree)?.into_iter().collect();
    let mut tests = std::collections::HashMap::new();
    for st in b.s.steps.iter().filter(|s| s.kind == Kind::Queue) {
        for (c, _) in universe(b, st)? {
            tests.insert(c.name, (st.name.clone(), ids.get(&c.file).cloned().unwrap_or_default()));
        }
    }
    let read: Vec<String> = all.iter().map(|r| ids.get(&r.file).cloned().unwrap_or_default()).collect();
    let known: Vec<String> = read.iter().filter(|i| !i.is_empty()).cloned().collect();
    let texts: std::collections::HashMap<&String, String> = known.iter().zip(assay_git::show_objects(&b.root, &known)?).collect();
    let proofs = b.state.lines(assay_state::name::DEFECTS_SEEN);
    let mut out = Vec::new();
    for (row, id) in all.into_iter().zip(&read) {
        let (step, content) = tests.get(&row.test).cloned().ok_or_else(|| format!("REFUSED: {}: no test is named {}", p.table, row.test))?;
        let has_place = texts.get(id).is_some_and(|t| placed(t, &row).is_some());
        if !has_place || !proofs.contains(&proof_line(&content, &row)) {
            out.push(Open { row, step, content, has_place });
        }
    }
    Ok(out)
}

/// The tests of the bench's tree without a proof, each once (`assay defects`, `assay proven`).
pub(crate) fn never_seen(b: &Bench) -> Result<Vec<String>, String> {
    let Some(p) = &b.s.defects else { return Ok(vec![]) };
    let mut names: Vec<String> = open(b, p)?.into_iter().map(|o| o.row.test).collect();
    names.dedup();
    Ok(names)
}

/// A proof is written at once (a killed run resumes), under state.lock; the proof of a row's former text leaves.
fn write_proof(b: &Bench, o: &Open) -> Result<(), String> {
    let _held = assay_os::lock(&b.state.path(assay_state::name::STATE_LOCK))?;
    let (line, row) = (proof_line(&o.content, &o.row), format!(" {}", o.row.line()));
    let mut lines = b.state.lines(assay_state::name::DEFECTS_SEEN);
    lines.retain(|l| !l.ends_with(&row));
    lines.push(line);
    b.state.write_lines(assay_state::name::DEFECTS_SEEN, &lines).map_err(|e| e.to_string())
}

/// One defect placed in the bench's copy, its test played, the text put back whatever happened.
fn play_one(b: &mut Bench, chosen: &[&StepSettings], o: &Open, no_proof: &[String]) -> Result<Seen, String> {
    let path = b.root.join(&o.row.file);
    let whole = std::fs::read_to_string(&path).map_err(|e| format!("REFUSED: {} unreadable in the copy ({e})", o.row.file))?;
    let Some(broken) = placed(&whole, &o.row) else { return Err(format!("REFUSED: {}: its defect has no place in the copy", o.row.test)) };
    let write = |t: &str| std::fs::write(&path, t).map_err(|e| format!("REFUSED: {} not written in the copy ({e})", o.row.file));
    let (from, unknown) = (b.played.len(), b.unknown.len());
    (b.fate, b.unjudged, b.mutation) = (None, None, Some(o.row.test.clone()));
    write(&broken)?;
    let played = measure(b).and_then(|_| play(b, chosen, &Front::Named(o.row.test.clone())));
    b.mutation = None;
    b.built_from = Some(b.tree.clone());
    write(&whole)?;
    measure(b)?;
    played?;
    b.unknown.truncate(unknown);
    let outcome = b.played[from..].iter().rev().find(|x| x.test == o.row.test);
    Ok(seen(b.fate, b.unjudged.as_deref(), outcome, no_proof))
}

/// The last defect may still be what the target holds (a deployed programme): the build and the deployments are played
/// again on the healthy tree before anything else uses it, still as a mutation: their time is the defect's, no step is
/// marked green by it. 🛑 The build starts from the tree of the LAST DEFECT: from its green mark nothing has changed, and
/// the broken programme would stay on the target.
fn put_back(b: &mut Bench, chosen: &[&StepSettings]) -> Result<Option<i32>, String> {
    if !chosen.iter().any(|s| s.kind == Kind::Prepare) {
        return Ok(None);
    }
    b.mutation = Some("the healthy code".into());
    say("\nMUTATION: the healthy code is deployed again");
    for st in chosen.iter().copied() {
        let ended = match st.kind {
            Kind::Batch if st.judges_mutation => build_for(b, st)?,
            Kind::Prepare => prepare(b, st)?,
            _ => None,
        };
        if ended.is_some() {
            return Ok(ended);
        }
    }
    (b.mutation, b.built_from) = (None, None);
    Ok(None)
}

/// Every open row this bench can prove: its step is played here, and its test is GREEN on the healthy code (a test red
/// without the defect « sees » it for nothing). The others wait, said.
pub(crate) fn play_open(b: &mut Bench, chosen: &[&StepSettings], proof: Proof) -> Result<i32, String> {
    let p = b.s.defects.clone().ok_or("REFUSED: assay.conf declares no `defects` file")?;
    cause::forget_defects(&b.state);
    let (mut blind, mut unknown, mut todo) = (0, 0, vec![]);
    let mut waiting: std::collections::HashMap<String, Vec<String>> = Default::default();
    for o in open(b, &p)? {
        if !o.has_place {
            blind += 1;
            say(&format!("MUTATION {}: its defect has no place in {} (its text is not there exactly once): rewrite its line in {}", o.row.test, o.row.file, p.table));
            continue;
        }
        let Some(st) = chosen.iter().copied().find(|s| s.name == o.step) else {
            say(&format!("MUTATION {}: never seen red, waits for a pass that plays step {}", o.row.test, o.step));
            continue;
        };
        if !waiting.contains_key(&o.step) {
            waiting.insert(o.step.clone(), proven::open_tests(b, st)?);
        }
        if waiting[&o.step].contains(&o.row.test) {
            say(&format!("MUTATION {}: never seen red, waits for its own green on this code", o.row.test));
            continue;
        }
        todo.push(o);
    }
    if !todo.is_empty() {
        say(&format!("\nMUTATION: {} test(s) never seen red on their defect, played now", todo.len()));
        let results = in_mutants_copy(b, |b| {
            let mut results = vec![];
            for o in &todo {
                // C41: a bench waits for this turn (`defects_queue::bench_turn`): it plays the rest itself.
                if b.state.exists(assay_state::name::BENCH_WAITS) {
                    break;
                }
                say(&format!("\n=== defect of {} ({})", o.row.test, o.row.file));
                let s = play_one(b, chosen, o, &p.no_proof)?;
                if matches!(s, Seen::Red(_)) {
                    write_proof(b, o)?;
                }
                results.push(s);
            }
            Ok::<_, String>(results)
        })?;
        let ended = put_back(b, chosen)?;
        let results = results?;
        if results.len() < todo.len() {
            say("MUTATION: a bench waits for its turn, the other defects are left to it");
        }
        unknown += todo.len() - results.len();
        for (o, s) in todo.iter().zip(results) {
            let said = match &s {
                Seen::Red(m) => format!("seen red ({m})"),
                Seen::Blind => "BLIND: green on the broken code, repair the test".to_string(),
                Seen::Unbuilt => format!("its defect does not build: rewrite its line in {}", p.table),
                Seen::Unknown(why) => format!("no proof, asked again next pass: {why}"),
            };
            say(&format!("MUTATION {}: {said}", o.row.test));
            blind += matches!(s, Seen::Blind | Seen::Unbuilt) as usize;
            unknown += matches!(s, Seen::Unknown(_)) as usize;
        }
        if let Some(code) = ended {
            return Ok(code);
        }
    }
    say(&format!("MUTATION defects: {blind} not seen, {unknown} without a verdict"));
    Ok(verdict(proof, blind, unknown))
}

/// After a pass with nothing red, slow or unknown: the open defects, none left = nothing played, nothing said.
pub(crate) fn after_green(b: &mut Bench, chosen: &[&StepSettings]) -> Result<Option<i32>, String> {
    let Some(p) = b.s.defects.clone().filter(|p| p.proof != Proof::Off) else { return Ok(None) };
    cause::forget_defects(&b.state);
    if open(b, &p)?.is_empty() {
        return Ok(None);
    }
    let code = play_open(b, chosen, p.proof)?;
    if code == RED {
        say("\nBENCH RED: a declared defect is seen by no test (MUTATION lines above)");
    }
    if code == UNKNOWN {
        say("\nBENCH UNKNOWN: a declared defect has no verdict yet (MUTATION lines above)");
    }
    Ok((code != GREEN).then_some(code))
}

/// `assay defects`: the tests of the COMMITTED tree never seen red as they are written today, one per line; 0 none,
/// 1 some. `assay defects --placed`: only « does each defect still have its place », read in the folder as it is.
pub(crate) fn defects(dir: &Path, args: &[String]) -> i32 {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    let answer = match words[..] {
        [] => proven::committed(dir).and_then(|b| never_seen(&b)),
        ["--placed"] => load(dir).and_then(|(root, _, s)| match s.defects {
            None => Ok(vec![]),
            Some(p) => {
                let read = |f: &str| std::fs::read_to_string(root.join(f));
                let all = rows(&read(&p.table).map_err(|e| format!("REFUSED: {} unreadable ({e})", p.table))?)?;
                Ok(all.into_iter().filter(|r| !read(&r.file).is_ok_and(|t| placed(&t, r).is_some())).map(|r| format!("{}: its text is not there exactly once in {}", r.test, r.file)).collect())
            }
        }),
        _ => Err("usage: assay defects [--placed]".into()),
    };
    match answer {
        Ok(lines) => {
            lines.iter().for_each(|l| say(l));
            if lines.is_empty() { GREEN } else { RED }
        }
        Err(e) => {
            say(&e);
            REFUSED
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn row(test: &str, old: &str, new: &str) -> Row {
        Row { test: test.into(), file: "x".into(), old: old.into(), new: new.into() }
    }

    #[test]
    fn the_two_settings_go_together_and_know_three_words() {
        let ask = |t, p, n: &[&str]| policy(t, p, None, n.iter().map(|w| w.to_string()).collect());
        assert_eq!(ask(None, None, &[]), Ok(None));
        assert_eq!(ask(Some("t"), Some("warn"), &["cut"]), Ok(Some(Policy { table: "t".into(), proof: Proof::Warn, when: defects_queue::When::Pass, no_proof: vec!["cut".into()] })));
        for (word, proof) in [("refuse", Proof::Refuse), ("off", Proof::Off)] {
            assert_eq!(ask(Some("t"), Some(word), &[]).unwrap().unwrap().proof, proof);
        }
        assert!(policy(None, None, Some("queue"), vec![]).is_err(), "a moment without defects");
        for bad in [ask(Some("t"), None, &[]), ask(None, Some("warn"), &[]), ask(None, None, &["cut"]), ask(Some(" "), Some("warn"), &[]), ask(Some("t"), Some("on"), &[])] {
            assert!(bad.unwrap_err().starts_with("REFUSED: assay.conf"));
        }
    }

    #[test]
    fn a_line_that_is_no_defect_is_refused_by_its_number() {
        assert_eq!(rows("# said\n\na @@ x @@ b c @@ d @@ e\n").unwrap(), [row("a", "b c", "d @@ e")]);
        for bad in ["a @@ x @@ b", "a @@ x @@ b @@ b", " @@ x @@ b @@ c", "a @@  @@ b @@ c", "a @@ x @@  @@ c"] {
            assert!(rows(&format!("# said\n{bad}\n")).unwrap_err().contains("line 2"), "{bad}");
        }
    }

    #[test]
    fn a_defect_is_placed_only_where_its_text_stands_once() {
        assert_eq!(placed("one two three", &row("a", "two", "2")).as_deref(), Some("one 2 three"));
        assert_eq!(placed("one two two", &row("a", "two", "2")), None);
        assert_eq!(placed("one", &row("a", "two", "2")), None);
    }

    #[test]
    fn only_the_tests_own_red_proves_it() {
        let o = |verdict, message: &str| Outcome { test: "a".into(), verdict, millis: 1, setup: 0, message: message.into() };
        let cut = ["cut:".to_string()];
        assert_eq!(seen(None, None, Some(&o(Verdict::Red, "no sound")), &cut), Seen::Red("no sound".into()));
        assert_eq!(seen(None, None, Some(&o(Verdict::Green, "")), &cut), Seen::Blind);
        assert_eq!(seen(None, None, Some(&o(Verdict::Red, "error: mismatched types")), &cut), Seen::Unbuilt);
        assert_eq!(seen(Some(Fate::Unbuilt), None, None, &cut), Seen::Unbuilt);
        for unknown in [
            seen(None, None, None, &cut),
            seen(None, None, Some(&o(Verdict::Unknown, "")), &cut),
            seen(None, Some("time limit"), Some(&o(Verdict::Red, "x")), &cut),
            seen(None, None, Some(&o(Verdict::Red, "a cut: no end after 75 s")), &cut),
        ] {
            assert!(matches!(unknown, Seen::Unknown(_)), "{unknown:?}");
        }
    }

    #[test]
    fn the_setting_decides_what_a_missing_proof_costs() {
        let all = |b, u| [Proof::Refuse, Proof::Warn, Proof::Off].map(|p| verdict(p, b, u));
        assert_eq!(all(0, 0), [GREEN, GREEN, GREEN]);
        assert_eq!(all(1, 0), [RED, GREEN, GREEN]);
        assert_eq!(all(2, 3), [RED, GREEN, GREEN]);
        assert_eq!(all(0, 1), [UNKNOWN, GREEN, GREEN]);
    }

    #[test]
    fn the_defects_are_asked_only_after_an_ordinary_pass_with_nothing_against_it() {
        assert!(asked_now(true, [0; 3]));
        for (ordinary, against) in [(false, [0; 3]), (true, [1, 0, 0]), (true, [0, 1, 0]), (true, [0, 0, 1])] {
            assert!(!asked_now(ordinary, against), "{ordinary} {against:?}");
        }
    }

    /// A small repository whose target (`held`) holds what was deployed; `log` = the tests played on a defect.
    pub(crate) struct Project(pub(crate) crate::scratch::Scratch);

    impl std::ops::Deref for Project {
        type Target = crate::scratch::Scratch;
        fn deref(&self) -> &Self::Target {
            &self.0
        }
    }

    impl Project {
        pub(crate) fn new(name: &str, table: &str) -> Project {
            let p = Project(crate::scratch::Scratch::new(&format!("defects-{name}")));
            p.conf("refuse");
            p.write("play", "c=0\nfor t; do grep -q sound \"$ASSAY_STATE/held\" || echo \"$t\" >> \"$ASSAY_STATE/log\"; if m=$(sh $t.q \"$ASSAY_STATE/held\"); then echo \"assay: $t green 5\"; else echo \"assay: $t red 5\"; echo \"assay-red: $t $m\"; c=1; fi; done\nexit $c\n");
            p.write("a.q", "# covers: x\ngrep -q sound \"$1\" || { echo mute; exit 1; }\n");
            p.write("b.q", "# covers: x\nexit 0\n");
            p.write("cut.q", "# covers: x\ngrep -q sound \"$1\" || { echo 'cut: no end'; exit 1; }\n");
            p.write("x", "sound\n");
            p.write("todo", "- one\n");
            p.write("table", table);
            p.commit();
            p
        }

        pub(crate) fn conf(&self, proof: &str) {
            self.write("assay.conf", &format!("shell sh -c\nratio 30\nfull 1\nquota off\nfindings state=off contagion=off mute=off stale=off\ndetach true\nwork-list todo\nwork-item -\nfirst-rank-budgets 4\nneutral assay.conf table\ndefects table\ndefects-proof {proof}\ndefects-no-proof cut:\nstep put\nkind prepare\nfingerprint cat x\nrun cp x \"$ASSAY_STATE/held\"\nbudget 20000\nlimit 60000\nstep after\nkind prepare\nfingerprint cat x\nrun cp x \"$ASSAY_STATE/held-after\"\nbudget 20000\nlimit 60000\nstep q\nkind queue\nselect covers\ntests *.q\ncovers-tag '# covers:'\nceiling-tag '# seconds:'\nall-word all\nrun sh play {{tests}}\nunknown-code 3\nbudget 20000\nreserve 0\nceiling 20000\nlimit 60000\nforeground all\n"));
        }

        pub(crate) fn state(&self, f: &str) -> String {
            std::fs::read_to_string(self.0.0.join(".git/assay").join(f)).unwrap_or_default().split_whitespace().collect::<Vec<_>>().join(" ")
        }

        /// One pass: its code, the tests it played on a defect.
        pub(crate) fn pass(&self, args: &[&str]) -> (i32, String) {
            let _ = std::fs::remove_file(self.0.0.join(".git/assay/log"));
            (run(&self.0.0, &args.iter().map(|a| a.to_string()).collect::<Vec<_>>()), self.state("log"))
        }

        pub(crate) fn asked(&self, args: &[&str]) -> i32 {
            defects(&self.0.0, &args.iter().map(|a| a.to_string()).collect::<Vec<_>>())
        }
    }

    /// Sabotages: a proof kept for a rewritten test, the defect left on the target.
    #[test]
    fn a_green_pass_plays_each_test_on_its_defect_until_it_was_seen_red_once() {
        let p = Project::new("once", "# one real defect per test\na @@ x @@ sound @@ noise\n");
        assert_eq!((p.asked(&[]), p.asked(&["--placed"]), p.asked(&["--what"])), (RED, GREEN, REFUSED));
        assert_eq!(p.pass(&[]), (GREEN, "a".to_string()));
        assert_eq!((p.asked(&[]), proven::proven(&p.0.0, &[])), (GREEN, GREEN));
        assert_eq!(p.state("held-after"), "sound", "every step of the deployment is played again, not the first alone");
        assert_eq!((p.state("held").as_str(), std::fs::read_to_string(p.0.0.join("x")).unwrap().trim()), ("sound", "sound"), "the target and the folder hold the healthy code");
        assert_eq!(p.pass(&[]), (GREEN, String::new()), "seen once, never replayed");
        p.write("a.q", "# covers: x\n# rewritten\ngrep -q sound \"$1\" || { echo mute; exit 1; }\n");
        p.commit();
        assert_eq!(p.asked(&[]), RED, "a rewritten test has no proof");
        assert_eq!(p.pass(&[]), (GREEN, "a".to_string()));
        assert_eq!(p.state("defects-seen").matches("a @@ x").count(), 1, "the proof of the former text left");
    }

    /// Sabotages: a build that starts from its green mark (nothing changed since: the broken programme stays on the target).
    #[test]
    fn a_defect_in_a_built_programme_leaves_the_target_before_the_next_test_and_at_the_end() {
        let p = Project::new("built", "a @@ x @@ sound @@ noise\nc @@ y @@ sound @@ noise\n");
        let conf = std::fs::read_to_string(p.0 .0.join("assay.conf")).unwrap();
        let build = "step build\nkind batch\nselect command sh pick\nall-word all\nrun cp x \"$ASSAY_STATE/built\"\nbudget 20000\nlimit 60000\nmutation judge\nstep put\n";
        let conf = conf.replace("step put\n", build).replacen("fingerprint cat x\nrun cp x ", "fingerprint cat \"$ASSAY_STATE/built\"\nrun cp \"$ASSAY_STATE/built\" ", 1);
        p.write("assay.conf", &conf);
        p.write("pick", "if grep -qx x; then echo all; fi\n");
        p.write("y", "sound\n");
        p.write("c.q", "# covers: y\ngrep -q sound \"$1\" || { echo 'cut: beside the defect of another'; exit 1; }\ngrep -q sound y || { echo mute; exit 1; }\n");
        p.commit();
        assert_eq!(p.pass(&[]).0, GREEN);
        assert_eq!((p.state("defects-seen").matches(" @@ ").count(), p.asked(&[])), (6, GREEN), "c red by its own defect, never by the one before");
        p.write("table", "a @@ x @@ sound @@ noises\n");
        p.commit();
        assert_eq!(p.pass(&[]), (GREEN, "a".to_string()));
        assert_eq!(p.state("held"), "sound", "the healthy programme is built again, then placed");
    }

    /// Sabotages: a blind test accepted under `refuse`, `off` that plays, `warn` that refuses.
    #[test]
    fn a_blind_test_ends_the_pass_as_the_setting_says() {
        let p = Project::new("blind", "b @@ x @@ sound @@ noise\n");
        assert_eq!(p.pass(&[]), (RED, "b".to_string()), "b sees nothing");
        assert_eq!(proven::proven(&p.0.0, &[]), RED, "no publication while a test is blind");
        p.conf("off");
        assert_eq!(p.pass(&[]), (GREEN, String::new()), "off plays nothing by itself");
        p.conf("warn");
        p.commit();
        assert_eq!(p.pass(&[]), (GREEN, "b".to_string()), "warn plays it and lets the pass go");
        assert_eq!(proven::proven(&p.0.0, &[]), GREEN);
    }

    /// Sabotages: a cut read as a proof, a line for no test skipped.
    #[test]
    fn a_cut_a_lost_place_and_an_unknown_test_are_no_proof() {
        let p = Project::new("none", "cut @@ x @@ sound @@ noise\n");
        assert_eq!(p.pass(&[]), (UNKNOWN, "cut".to_string()), "a cut proves nothing");
        assert_eq!(p.pass(&["--mutate", "defects"]), (UNKNOWN, "cut".to_string()), "asked by name");
        p.write("table", "a @@ x @@ gone @@ noise\n");
        assert_eq!((p.pass(&[]).0, p.asked(&["--placed"])), (RED, RED), "a defect without a place is named");
        p.write("table", "z @@ x @@ sound @@ noise\n");
        assert_eq!(p.pass(&[]).0, REFUSED, "a line for no test is refused");
    }
}
