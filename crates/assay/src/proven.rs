//! `assay proven` (C38): is the COMMITTED tree proven, test by test? Asked before a publication.

use super::*;

/// The tests of each queue step with no green that still holds for HEAD: never green, red since, waiting in the
/// queue, or able to see a change made after their own last green. The same marks and the same selector as a run (C1):
/// what this names is exactly what the next run would play. Nothing is played, nothing is written. `asked` = the
/// steps named by `--steps`; none = every step but those on request (C39: no publication is held by them).
pub(crate) fn unproven(dir: &Path, asked: Option<&[String]>) -> Result<Vec<(String, Vec<String>)>, String> {
    let (root, state, s) = load(dir)?;
    if let Some(n) = on_request::unknown_step(&s.steps, asked) {
        return Err(format!("REFUSED: unknown step {n}"));
    }
    let tree = assay_git::tree_of(&root, "HEAD").ok_or("REFUSED: no commit here to judge")?;
    let mut b = Bench::new(root, state, s);
    b.tree = tree;
    let steps: Vec<StepSettings> = on_request::chosen(&b.s.steps, asked).into_iter().filter(|s| s.kind == Kind::Queue).collect();
    let mut out = Vec::new();
    for st in &steps {
        let tests = names_of(&universe(&b, st)?);
        let mark = b.state.read(assay_state::Name::step(&st.name)?);
        let open = if st.per_test_marks {
            per_test_selection(&b, st, &tests, mark.as_deref())?.0
        } else {
            assay_select::chosen_in_group(&tests, &select(&b, st, mark.as_deref())?)
        };
        out.push((st.name.clone(), open));
    }
    Ok(out)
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
        let d = std::env::temp_dir().join(format!("assay-proven-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let git = |args: &[&str]| {
            let out = std::process::Command::new("git").arg("-C").arg(&d).args(["-c", "user.name=t", "-c", "user.email=t"]).args(args).output().unwrap();
            assert!(out.status.success(), "{args:?} {}", String::from_utf8_lossy(&out.stderr));
            String::from_utf8(out.stdout).unwrap().trim().to_string()
        };
        git(&["init", "-q"]);
        std::fs::write(d.join("assay.conf"), "shell sh -c\nratio 30\nfull 1\nquota off\nfindings state=off contagion=off mute=off stale=off\ndetach native\nwork-list todo\nwork-item -\nfirst-rank-budgets 4\nstep q\nkind queue\nselect covers\ntests *.q\ncovers-tag '# covers:'\nceiling-tag '# seconds:'\nall-word all\nrun x\nunknown-code 3\nbudget 1000\nreserve 0\nceiling 1000\nlimit 20000\n").unwrap();
        for (f, t) in [("a.q", "# covers: x\n"), ("b.q", "# covers: y\n"), ("x", "1\n"), ("y", "1\n")] {
            std::fs::write(d.join(f), t).unwrap();
        }
        assert!(unproven(&d, None).unwrap_err().contains("no commit"), "nothing committed: refused, never proven");
        let commit = |m: &str| {
            git(&["add", "-A"]);
            git(&["commit", "-q", "-m", m]);
            git(&["rev-parse", "HEAD^{tree}"])
        };
        let first = commit("one");
        let open = || proven_said(&unproven(&d, None).unwrap());
        assert_eq!(open(), (RED, vec!["NOT PROVEN q: a b".to_string()]), "never played");
        let marks = |t: String| std::fs::write(d.join(".git/assay/test-marks"), t).unwrap();
        marks(format!("q a {first}\nq b {first}\n"));
        assert_eq!(open().0, GREEN, "both green on this very tree");
        assert_eq!(proven(&d, &[]), GREEN);
        std::fs::write(d.join("x"), "2\n").unwrap();
        assert_eq!(open().0, GREEN, "the committed tree is judged, not the folder");
        commit("two");
        assert_eq!(open(), (RED, vec!["NOT PROVEN q: a".to_string()]), "only the test that can see the change");
        marks(format!("q a {}\n", git(&["rev-parse", "HEAD^{tree}"])));
        assert_eq!(open(), (RED, vec!["NOT PROVEN q: b".to_string()]), "a red lost its mark: never proven");
        assert_eq!(proven_said(&[]).0, REFUSED, "no test proves nothing");
        let _ = std::fs::remove_dir_all(&d);
    }
}
