//! C39: a queue step that plays ONLY when it is named (`on-request '<reason>'`): a trial too long or too heavy for every
//! bench, still chosen, marked, judged and remembered here, never by a script of its own.

use super::*;

/// The steps of one run. None named: every step but those on request. Named: exactly those.
pub(crate) fn chosen(steps: &[StepSettings], asked: Option<&[String]>) -> Vec<StepSettings> {
    let plays = |s: &&StepSettings| match asked {
        Some(names) => names.contains(&s.name),
        None => s.on_request.is_none(),
    };
    steps.iter().filter(plays).cloned().collect()
}

/// The first asked name that is no step.
pub(crate) fn unknown_step<'a>(steps: &[StepSettings], asked: Option<&'a [String]>) -> Option<&'a String> {
    asked.unwrap_or_default().iter().find(|n| !steps.iter().any(|s| &s.name == *n))
}

/// The queue steps whose tests may wait in the background and make a full suite: never one on request.
pub(crate) fn in_background(steps: &[&StepSettings]) -> Vec<String> {
    steps.iter().filter(|s| s.kind == Kind::Queue && s.on_request.is_none()).map(|s| s.name.clone()).collect()
}

/// What `assay proven` was asked: every step not on request, or the ones named by `--steps a,b`. None = not its form.
pub(crate) fn proven_args(args: &[String]) -> Option<Option<Vec<String>>> {
    match args {
        [] => Some(None),
        [flag, names] if flag == "--steps" => Some(Some(names.split(',').map(str::to_string).collect())),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONF: &str = "shell sh -c\nratio 30\nfull 1\nquota off\nfindings state=off contagion=off mute=off stale=off\ndetach true\nwork-list todo\nwork-item -\nfirst-rank-budgets 4\n";

    fn step(name: &str, tests: &str, more: &str) -> String {
        format!("step {name}\nkind queue\nselect covers\ntests {tests}\ncovers-tag '# covers:'\nceiling-tag '# seconds:'\nall-word all\nrun sh play {{tests}}\nunknown-code 3\nbudget 20000\nreserve 0\nceiling 20000\nlimit 60000\n{more}")
    }

    fn words(w: &[&str]) -> Vec<String> {
        w.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn a_step_on_request_is_read_whole_or_refused_by_name() {
        let read = |more: &str| settings::read(&assay_config::parse(&format!("{CONF}{}", step("k", "*.k", more))).unwrap());
        let s = read("on-request 'an hour of virtual PCs'\n").unwrap();
        assert_eq!(s.steps[0].on_request.as_deref(), Some("an hour of virtual PCs"));
        assert!(s.steps[0].foreground_all, "asked by name: every selected test plays in this pass, none is left behind");
        assert!(read("").unwrap().steps[0].on_request.is_none());
        assert!(read("on-request ''\n").unwrap_err().contains("takes its reason"));
        assert!(read("on-request 'x'\nremote sh go {run}\nremote-limit 1000\n").unwrap_err().contains("on-request"), "no background, no remote queue");
        let batch = format!("{CONF}step b\nkind batch\nselect covers\ntests *.b\ncovers-tag '# covers:'\nall-word all\nrun x\nbudget 1\nlimit 1\non-request 'x'\n");
        assert!(settings::read(&assay_config::parse(&batch).unwrap()).unwrap_err().contains("queue step"));
    }

    #[test]
    fn proven_is_asked_whole_or_by_step() {
        assert_eq!(proven_args(&[]), Some(None));
        assert_eq!(proven_args(&words(&["--steps", "a,b"])), Some(Some(words(&["a", "b"]))));
        assert_eq!(proven_args(&words(&["--step", "a"])), None);
        assert_eq!(proven_args(&words(&["--steps"])), None);
    }

    /// Paid 2026-12-27 (arch-config): the install key's three trials were chosen by a script of their own, 31 minutes
    /// for one changed file. The real chain: a repository, its assay.conf, its runner, real passes.
    #[test]
    fn a_step_on_request_plays_only_when_named_and_is_never_queued() {
        let d = std::env::temp_dir().join(format!("assay-on-request-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let git = |args: &[&str]| {
            let out = std::process::Command::new("git").arg("-C").arg(&d).args(["-c", "user.name=t", "-c", "user.email=t"]).args(args).output().unwrap();
            assert!(out.status.success(), "{args:?} {}", String::from_utf8_lossy(&out.stderr));
        };
        let write = |f: &str, t: &str| std::fs::write(d.join(f), t).unwrap();
        git(&["init", "-q"]);
        write("assay.conf", &format!("{CONF}{}{}", step("q", "*.q", ""), step("k", "*.k", "on-request 'long'\n")));
        write("a.q", "# covers: x\n");
        write("trial.k", "# covers: y\n");
        write("other.k", "# covers: z\n");
        for f in ["x", "y", "z", "todo"] {
            write(f, "1\n");
        }
        // Each test answers what `.git/said-<test>` holds (green without it); the exit code follows, 3 = unknown.
        write("play", "c=0\nfor t; do v=$(cat .git/said-$t 2>/dev/null || echo green); echo \"$t\" >> .git/played; echo \"assay: $t $v 5\"; [ $v != red ] || c=1; [ $v != unknown ] || c=3; done\nexit $c\n");
        git(&["add", "-A"]);
        git(&["commit", "-q", "-m", "one"]);
        let played = || {
            let t = std::fs::read_to_string(d.join(".git/played")).unwrap_or_default();
            let _ = std::fs::remove_file(d.join(".git/played"));
            let mut l: Vec<String> = t.lines().map(str::to_string).collect();
            l.sort();
            l
        };
        let waiting = |f: &str| std::fs::read_to_string(d.join(".git/assay").join(f)).unwrap_or_default();
        let proven = |a: &[&str]| proven::proven(&d, &words(a));

        run(&d, &[]);
        assert_eq!(played(), ["a"], "not named: not played");
        assert!(waiting("queued").contains('a') && !waiting("queued").contains("trial"), "the full suite leaves it out: {}", waiting("queued"));
        assert_eq!(proven(&[]), GREEN, "a publication is not held by it");
        assert_eq!(proven(&["--steps", "k"]), RED, "asked by name, it is judged");
        assert_eq!(proven(&["--steps", "none"]), REFUSED);
        assert_eq!(proven(&["--step", "k"]), REFUSED);

        // Without a verdict it stays unproven, and never waits for a background that must not play it.
        write(".git/said-trial", "unknown");
        assert_eq!(run(&d, &words(&["--steps", "k"])), UNKNOWN);
        assert_eq!(played(), ["other", "trial"]);
        assert!(!waiting("queued").contains("trial"), "{}", waiting("queued"));
        assert_eq!(proven(&["--steps", "k"]), RED);

        write(".git/said-trial", "green");
        run(&d, &words(&["--steps", "k"]));
        assert!(played().contains(&"trial".to_string()));
        assert_eq!(proven(&["--steps", "k"]), GREEN);
        run(&d, &words(&["--steps", "k"]));
        assert_eq!(played(), Vec::<String>::new(), "a green is never played again");

        write("y", "2\n");
        run(&d, &words(&["--steps", "k"]));
        assert_eq!(played(), ["trial"], "only what the change touches");
        let _ = std::fs::remove_dir_all(&d);
    }
}
