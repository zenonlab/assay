//! `assay proven` (C38): is the COMMITTED tree proven, test by test? Asked before a publication.

use super::*;

/// The bench of the project at `dir`, on its COMMITTED tree (never the folder as it is).
pub(crate) fn committed(dir: &Path) -> Result<Bench, String> {
    let (root, state, s) = load(dir)?;
    let tree = assay_git::tree_of(&root, "HEAD").ok_or("REFUSED: no commit here to judge")?;
    let mut b = Bench::new(root, state, s);
    b.tree = tree;
    Ok(b)
}

/// The tests of each queue step with no green that still holds for HEAD: never green, red since, waiting in the
/// queue, or able to see a change made after their own last green. The same marks and the same selector as a run (C1):
/// what this names is exactly what the next run would play. Nothing is played, nothing is written. `asked` = the
/// steps named by `--steps`; none = every step but those on request (C39: no publication is held by them).
pub(crate) fn unproven(dir: &Path, asked: Option<&[String]>) -> Result<Vec<(String, Vec<String>)>, String> {
    let b = committed(dir)?;
    if let Some(n) = on_request::unknown_step(&b.s.steps, asked) {
        return Err(format!("REFUSED: unknown step {n}"));
    }
    let steps: Vec<StepSettings> = on_request::chosen(&b.s.steps, asked).into_iter().filter(|s| s.kind == Kind::Queue).collect();
    let mut out = Vec::new();
    for st in &steps {
        out.push((st.name.clone(), open_tests(&b, st)?));
    }
    // C41: under `refuse`, a test never seen red on its declared defect holds the publication too.
    if !out.is_empty() && asked.is_none() && b.s.defects.as_ref().is_some_and(|p| p.proof == defects::Proof::Refuse) {
        out.push(("defects".into(), defects::never_seen(&b)?));
    }
    Ok(out)
}

/// The tests of queue step `st` with no green that still holds for the bench's tree.
pub(crate) fn open_tests(b: &Bench, st: &StepSettings) -> Result<Vec<String>, String> {
    let tests = names_of(&universe(b, st)?);
    let mark = b.state.read(assay_state::Name::step(&st.name)?);
    if st.per_test_marks {
        return Ok(per_test_selection(b, st, &tests, mark.as_deref())?.0);
    }
    Ok(assay_select::chosen_in_group(&tests, &select(b, st, mark.as_deref())?))
}

/// What is said and the exit code: every test proven = 0; one that is not = 1, each named. No queue step at all proves
/// nothing: refused, never green.
pub(crate) fn proven_said(steps: &[(String, Vec<String>)]) -> (i32, Vec<String>) {
    if steps.is_empty() {
        return (REFUSED, vec!["REFUSED: assay.conf has no queue step: no test can prove this tree".into()]);
    }
    let open: Vec<String> = steps.iter().filter(|(_, t)| !t.is_empty()).map(|(s, t)| format!("NOT PROVEN {s}: {}", t.join(" "))).collect();
    if open.is_empty() {
        return (GREEN, vec!["PROVEN: every test is green on the committed code".into()]);
    }
    (RED, open)
}

pub(crate) fn proven(dir: &Path, args: &[String]) -> i32 {
    let Some(asked) = on_request::proven_args(args) else {
        say("usage: assay proven [--steps a,b]");
        return REFUSED;
    };
    let (code, lines) = match unproven(dir, asked.as_deref()) {
        Ok(steps) => proven_said(&steps),
        Err(e) => (REFUSED, vec![e]),
    };
    lines.iter().for_each(|l| say(l));
    code
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Paid 2026-12-21 (twice) and 2026-12-23: published while a test was known red here; the public CI said it. The
    /// real chain: a repository, its assay.conf, its marks. Sabotages: a change after the green not seen, a red kept.
    #[test]
    fn a_committed_tree_is_proven_only_when_no_test_waits_for_a_verdict() {
        let repo = crate::scratch::Scratch::new("proven");
        let d = repo.0.clone();
        std::fs::write(d.join("assay.conf"), "shell sh -c\nratio 30\nfull 1\nquota off\nfindings state=off contagion=off mute=off stale=off\ndetach native\nwork-list todo\nwork-item -\nfirst-rank-budgets 4\nstep q\nkind queue\nselect covers\ntests *.q\ncovers-tag '# covers:'\nceiling-tag '# seconds:'\nall-word all\nrun x\nunknown-code 3\nbudget 1000\nreserve 0\nceiling 1000\nlimit 20000\n").unwrap();
        for (f, t) in [("a.q", "# covers: x\n"), ("b.q", "# covers: y\n"), ("x", "1\n"), ("y", "1\n")] {
            std::fs::write(d.join(f), t).unwrap();
        }
        assert!(unproven(&d, None).unwrap_err().contains("no commit"), "nothing committed: refused, never proven");
        let first = repo.commit();
        let open = || proven_said(&unproven(&d, None).unwrap());
        assert_eq!(open(), (RED, vec!["NOT PROVEN q: a b".to_string()]), "never played");
        let marks = |t: String| std::fs::write(d.join(".git/assay/test-marks"), t).unwrap();
        marks(format!("q a {first}\nq b {first}\n"));
        assert_eq!(open().0, GREEN, "both green on this very tree");
        assert_eq!(proven(&d, &[]), GREEN);
        std::fs::write(d.join("x"), "2\n").unwrap();
        assert_eq!(open().0, GREEN, "the committed tree is judged, not the folder");
        let second = repo.commit();
        assert_eq!(open(), (RED, vec!["NOT PROVEN q: a".to_string()]), "only the test that can see the change");
        marks(format!("q a {second}\n"));
        assert_eq!(open(), (RED, vec!["NOT PROVEN q: b".to_string()]), "a red lost its mark: never proven");
        assert_eq!(proven_said(&[]).0, REFUSED, "no test proves nothing");
    }
}
