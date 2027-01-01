//! The automatic mutation of a change (C14): the bench's copy, one mutant per hunk, the proof.

use super::*;

/// C14: ONE mutant per hunk of the change, played one after the other (never two at once: a red could not say
/// which one it saw), cheapest files first and a file's mutants together (its build stays warm). A mutant seen red
/// is written to the ledger at once (`mutation-killed`) and never replayed against the same base: an interrupted
/// run resumes, a rerun after a fix replays only the blind hunks. Every blind hunk is named in ONE run. The proof
/// is written only when every hunk was seen red, on the tree BEFORE the mutants, and only if that tree did not move.
pub(crate) fn mutate_all(b: &mut Bench, chosen: &[&StepSettings]) -> Result<i32, String> {
    let (base, p) = mutation_plan(b)?;
    let before = b.tree.clone();
    // C14: mutants play in the bench's OWN copy of `before`, the way a CI checks out a commit; the working folder
    // is never written, so editing it during a run changes nothing (2026-12-17, operator: mutating in place is not
    // how professional tools work). ⚠️ NEVER back to `b.root`: a killed run left mutated code in the user's work.
    let live = b.root.clone();
    if p.hunks.is_empty() {
        return mutate_in_copy(b, chosen, base, p, &before, &live);
    }
    in_mutants_copy(b, |b| mutate_in_copy(b, chosen, base, p, &before, &live))?
}

/// C14: the tree mutations start from: the last mutation SEEN RED, never the last green; while there is none, the commit
/// the project declares (`mutate-from`), else the empty tree, every line then counts as added. Paid 2027-01-01: a
/// project of 91,000 lines whose state was new to the machine mutated all of them for a change of 1,750, hours ahead.
/// What is older than a declared start was never proven, and every run says so. An unknown commit is refused by name.
pub(crate) fn start_tree(b: &Bench) -> Result<Option<String>, String> {
    if let Some(proven) = plan::mutation_base(b.state.read(assay_mutate::PROOF).as_deref()) {
        return Ok(Some(proven));
    }
    let Some(from) = &b.s.mutate_from else { return Ok(assay_git::empty_tree(&b.root)) };
    let tree = assay_git::tree_of(&b.root, from).ok_or_else(|| format!("REFUSED: mutate-from {from}: no such commit in this repository"))?;
    say(&format!("MUTATION: no proof yet, it starts from {from} (mutate-from): the code older than it was NEVER mutated"));
    Ok(Some(tree))
}

/// C14, C41: `work` done in the bench's copy, brought to exactly its tree first; then the bench is the folder's again.
pub(crate) fn in_mutants_copy<T>(b: &mut Bench, work: impl FnOnce(&mut Bench) -> T) -> Result<T, String> {
    let (live, tree) = (b.root.clone(), b.tree.clone());
    let project = live.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if let Some(refusal) = assay_select::copy_refusal(b.s.mutate_copy.as_deref(), &cargo_manifests(&live, &tree)?, &project) {
        return Err(refusal);
    }
    let copy = plan::mutants_copy(b.s.mutate_copy.as_deref(), &live, &b.state.path(assay_state::name::MUTANTS));
    assay_git::sync_copy(&live, &tree, &copy)?;
    say(&format!("MUTATION: mutants play in the bench's copy {} (the working folder is never written)", copy.display()));
    let r = within_copy(b, copy, work);
    let _ = measure(b);
    Ok(r)
}

/// Every Cargo manifest of `tree`: (its folder, its text).
fn cargo_manifests(root: &Path, tree: &str) -> Result<Vec<(String, String)>, String> {
    let (paths, ids): (Vec<String>, Vec<String>) = assay_git::files(root, tree)?.into_iter().filter(|(p, _)| assay_select::rules::is_manifest(p)).unzip();
    let folders = paths.iter().map(|p| p.rsplit_once('/').map(|x| x.0).unwrap_or("").to_string());
    Ok(folders.zip(assay_git::show_objects(root, &ids)?).collect())
}

/// C14: `work` done with the bench in its copy (its root, `mutate-env`, no caller's git repository), then the bench given
/// back to the working folder, whatever `work` answered.
fn within_copy<T>(b: &mut Bench, copy: PathBuf, work: impl FnOnce(&mut Bench) -> T) -> T {
    let live = std::mem::replace(&mut b.root, copy);
    b.copy_env = b.s.mutate_env.clone();
    b.in_copy = true;
    let r = work(b);
    b.root = live;
    b.copy_env.clear();
    b.in_copy = false;
    r
}

/// C14: the mutants of `mutate_all`, played with `b.root` = the bench's copy (synced to `before`); `live` = the
/// working folder, where the work list is written (never the copy: a note there would be lost).
pub(crate) fn mutate_in_copy(b: &mut Bench, chosen: &[&StepSettings], base: Option<String>, p: assay_mutate::Plan, before: &str, live: &Path) -> Result<i32, String> {
    let before = before.to_string();
    for x in &p.bare {
        say(&format!("NOT JUDGED: hunk at {x} carries no swappable operator (recorded `bare` in the proof)"));
    }
    for x in &p.elsewhere {
        say(&format!("NOT JUDGED HERE: hunk at {x} is built only for another system (recorded `elsewhere`: its bench on that system judges it)"));
    }
    if let Some(l) = p.tests_said() {
        say(&l);
    }
    if p.hunks.is_empty() {
        say("AUTOMATIC MUTATION: no line added since the last mutation seen red carries a swappable operator (nothing to break)");
        // C14: « nothing to break » is a proof too, for THIS tree only (a commit gate reads it).
        b.state.write(assay_mutate::PROOF, &assay_mutate::proof_text(&before, &[], &[], &[], &p.bare, &p.elsewhere, None)).map_err(|e| e.to_string())?;
        return Ok(REFUSED);
    }
    let key = base.unwrap_or_default();
    let mut killed = assay_mutate::ledger_killed(b.state.read(assay_state::name::MUTATION_KILLED).as_deref(), &key);
    let describe = |m: &assay_mutate::Mutation| format!("{}:{} {} => {}", m.file, m.line, m.from, m.to);
    let (mut red, mut blind, mut unbuilt) = (vec![], vec![], vec![]);
    say(&format!("AUTOMATIC MUTATION: {} hunks, one mutant each", p.hunks.len()));
    // C14: a mutant is seen red only by tests GREEN without it (the unmutated baseline of cargo-mutants): each file's
    // judging tests play once on the original first (same selection as its mutants: `b.mutation` names the file, the
    // code is NOT swapped). ⚠️ NEVER remove it: a test red on the original « saw » every mutant (2026-12-21).
    let hunk_files: Vec<(String, bool)> = p.hunks.iter().filter_map(|h| Some((h.first()?.file.clone(), h.iter().any(|m| killed.contains(&assay_mutate::identity(m)))))).collect();
    b.sane.clear();
    for file in plan::baseline_files(&hunk_files) {
        say(&format!("\n=== unmutated baseline of {file} (its mutants' tests, on the original code)"));
        b.mutation = Some(format!("{file}{BASELINE}"));
        b.mutation_base = Some(before.clone());
        b.fate = None;
        b.mutant_tests.clear();
        b.unjudged = None;
        play(b, chosen, &Front::Auto(before.clone()))?;
        if let Some((code, refusal)) = plan::baseline_refusal(&file, b.fate, &b.mutant_tests, b.unjudged.as_deref()) {
            b.mutation = None;
            say(&format!("\n{refusal}"));
            return Ok(code);
        }
    }
    for h in &p.hunks {
        if let Some(m) = h.iter().find(|m| killed.contains(&assay_mutate::identity(m))) {
            say(&format!("already seen red against this base: {}", describe(m)));
            red.push(describe(m));
            continue;
        }
        let mut fate = Fate::Unbuilt;
        let mut last = String::new();
        for m in h {
            last = describe(m);
            say(&format!("\n=== mutant {last}"));
            say(&assay_mutate::apply(&b.root, &b.state, m)?);
            b.mutation = Some(last.clone());
            b.mutation_base = Some(before.clone());
            b.fate = None;
            b.mutant_tests.clear();
            measure(b)?;
            let played = play(b, chosen, &Front::Auto(before.clone()));
            if let Some(x) = assay_mutate::restore(&b.root, &b.state)? {
                say(&x);
            }
            measure(b)?;
            played?;
            fate = b.fate.unwrap_or(Fate::Survived);
            let (record, stop) = plan::after_mutant(fate);
            if record {
                killed.push(assay_mutate::identity(m));
                b.state.write(assay_state::name::MUTATION_KILLED, &assay_mutate::ledger_text(&key, &killed)).map_err(|e| e.to_string())?;
                red.push(last.clone());
            }
            if stop {
                break;
            }
        }
        match fate {
            Fate::Survived => blind.push((last, b.mutant_tests.clone())),
            Fate::Unbuilt => unbuilt.push(last),
            Fate::Killed => {}
        }
    }
    if b.tree != before {
        say("\nMUTATION REFUSED: the bench's copy changed during the run (no proof for a tree nobody mutated)");
        return Ok(REFUSED);
    }
    // C14: the proof is written for EVERY run on an unmoved tree, one verdict per hunk: a commit gate refuses the
    // files of a blind or unbuilt hunk and passes the others. ⚠️ NEVER back to « written only when all are red »:
    // 2026-12-11, one old blind hunk (dictation) refused a commit of another file (login screen) that was proven.
    let blind_lines: Vec<String> = blind.iter().map(|(m, _)| m.clone()).collect();
    b.state.write(assay_mutate::PROOF, &assay_mutate::proof_text(&before, &red, &blind_lines, &unbuilt, &p.bare, &p.elsewhere, Some(&key))).map_err(|e| e.to_string())?;
    if blind.is_empty() && unbuilt.is_empty() {
        say(&format!("\nMUTATION SEEN RED: every hunk ({}) is seen by a test; proof written", red.len()));
        return Ok(GREEN);
    }
    say("\nPARTIAL PROOF written: the files of the hunks below cannot be committed; every other file of this tree can");
    if !blind.is_empty() && !b.s.blind_note.is_empty() {
        let list = live.join(&b.s.work_list);
        let mut t = std::fs::read_to_string(&list).unwrap_or_default();
        for (m, tests) in &blind {
            t.push_str(&format!("{} {}\n", b.s.work_item, b.s.blind_note.replace("{mutation}", m).replace("{tests}", tests)));
        }
        std::fs::write(&list, t).map_err(|e| e.to_string())?;
    }
    say(&format!("\nMUTATION BLIND: {} of {} hunks no test sees (write the test that turns each red, then run again: hunks already seen red are not replayed)", blind.len(), p.hunks.len()));
    for (m, tests) in &blind {
        say(&format!("   BLIND {m} (played by: {})", if tests.is_empty() { "no test" } else { tests }));
    }
    for m in &unbuilt {
        say(&format!("   UNBUILT {m}: no line of this hunk builds once swapped (fix the project's mutate-swaps)"));
    }
    Ok(RED)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Sabotages: the declared start not read (the whole code mutated), kept once a proof exists, an unknown one passed.
    #[test]
    fn a_first_mutation_starts_from_the_declared_commit_until_a_proof_exists() {
        let p = crate::scratch::Scratch::new("mutate-from");
        p.write("a.rs", "x");
        for args in [&["add", "-A"][..], &["commit", "-q", "-m", "base"]] {
            crate::scratch::git(&p.0, args);
        }
        let s = settings::read(&assay_config::parse(include_str!("../../../assay.conf")).unwrap()).unwrap();
        let mut b = Bench::new(p.0.clone(), assay_state::State::new(&p.0.join(".git/assay")).unwrap(), s);
        assert_eq!(start_tree(&b).unwrap(), assay_git::empty_tree(&p.0), "nothing declared: the whole code");
        b.s.mutate_from = Some("HEAD".into());
        assert_eq!(start_tree(&b).unwrap(), assay_git::tree_of(&p.0, "HEAD"));
        b.s.mutate_from = Some("absent".into());
        assert!(start_tree(&b).unwrap_err().starts_with("REFUSED: mutate-from absent"));
        b.state.write(assay_mutate::PROOF, "abc\nred a.rs:3 == => !=\n").unwrap();
        assert_eq!(start_tree(&b).unwrap().as_deref(), Some("abc"), "a proof moves it");
    }

    /// C14: a command of the copy sees `mutate-env` and no caller's git repository; before and after, the bench is the
    /// working folder's. Sabotages: `in_copy` true in a new bench, never set for the work, or left set after it.
    #[test]
    fn a_bench_is_in_its_copy_only_while_its_mutants_play() {
        let mut s = settings::read(&assay_config::parse(include_str!("../../../assay.conf")).unwrap()).unwrap();
        s.mutate_env = vec![("FORGE_NAME".into(), "x-mutants".into())];
        let d = std::env::temp_dir().join(format!("assay-within-{}", std::process::id()));
        let mut b = Bench::new(d.clone(), assay_state::State::new(&d).unwrap(), s);
        let seen = |b: &Bench| (b.root.clone(), b.in_copy, b.copy_env.len());
        assert_eq!(seen(&b), (d.clone(), false, 0), "a new bench is the working folder's");
        assert_eq!(within_copy(&mut b, d.join("copy"), |b| seen(b)), (d.join("copy"), true, 1), "the work is the copy's");
        assert_eq!(seen(&b), (d.clone(), false, 0), "given back");
        let _ = std::fs::remove_dir_all(&d);
    }
}
