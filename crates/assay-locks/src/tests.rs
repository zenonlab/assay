//! The tests of the lock-discipline reader and its rules.

use super::*;

fn d() -> Decls {
    parse_decls("resource vm $VERROU_VM\nresource zone $Z/.verrou\nact vm exclusive kill \"\\$p\"\nact zone exclusive rm -rf \"\\$Z\"\nact zone shared cargo ").unwrap()
}
fn run(text: &str) -> Vec<(&'static str, usize)> {
    judge(&d(), &[("x.sh".to_string(), text.to_string())]).into_iter().map(|f| (f.rule, f.line)).collect()
}

#[test]
fn an_act_under_its_lock_passes_and_a_look_then_act_is_red() {
    assert!(run("exec 9>\"$VERROU_VM\"; flock -n 9 || exit 0\nkill \"$p\"\n").is_empty());
    assert_eq!(run("flock -n \"$VERROU_VM\" true || exit 0\nkill \"$p\"\n"), vec![("R2", 2)]);
    assert_eq!(run("kill \"$p\"\n"), vec![("R2", 1)]);
}

#[test]
fn a_shared_lock_never_covers_an_exclusive_act() {
    assert_eq!(run("exec 8> \"$Z/.verrou\"\nflock -w 5 -s 8\nrm -rf \"$Z\"\ncargo build\n"), vec![("R2", 3)]);
    assert!(run("exec 8> \"$Z/.verrou\"\nflock -w 5 -x 8\nrm -rf \"$Z\"\ncargo build\n").is_empty());
}

/// The `&` of a redirection stays inside its command; a background `&` and `&&` still cut. Sabotage: `&` cut
/// everywhere (the original), `exec 8>&-` never released anything.
#[test]
fn a_redirection_ampersand_never_cuts_a_command() {
    let s = |c: &str| segments(c).iter().map(|x| x.trim().to_string()).collect::<Vec<String>>();
    assert_eq!(s("exec 8>&-; x"), vec!["exec 8>&-", "x"]);
    assert_eq!(s("a 2>&1 && b &>f"), vec!["a 2>&1", "b &>f"]);
    assert_eq!(s("a <&3 & b"), vec!["a <&3", "b"]);
}

/// The shell closes the old open file when `exec N>` reopens fd N: its lock is gone. Sabotage: the reopen kept
/// the lock (CI red 2026-12-21, drawn script `flock -x 8` then `exec 8> "$Z/.verrou"` then `rm -rf "$Z"`).
#[test]
fn reopening_a_locked_fd_lets_its_lock_go() {
    let t = "exec 8> \"$Z/.verrou\"\nflock -w 5 -x 8 || exit 3\nexec 8> \"$Z/.verrou\"\nrm -rf \"$Z\"\n";
    assert_eq!(run(t), vec![("R2", 4)]);
}

#[test]
fn a_release_that_leaves_never_changes_the_path_that_goes_on() {
    let t = "exec 8> \"$Z/.verrou\"\nflock -w 5 -s 8\nif x; then exec 8>&-; continue; fi\ncargo build\nexec 8>&-\ncargo build\n";
    assert_eq!(run(t), vec![("R2", 6)]);
}

#[test]
fn every_wait_ends_and_every_lock_is_declared() {
    assert_eq!(run("exec 9>\"$VERROU_VM\"; flock 9\n"), vec![("R5", 1)]);
    assert_eq!(run("exec 7>\"$other\"; flock -n 7\n"), vec![("R1", 1)]);
    assert!(run("exec 9>\"$VERROU_VM\"; flock -w \"$T\" 9 || abandon\nflock -u 9\n").is_empty());
    assert!(run("p() { ( flock -w 3 9 || exit 3; kill \"$p\" ) 9>\"$VERROU_VM\"; }\n").is_empty());
}

#[test]
fn a_needs_lock_region_is_held_inside_and_judged_at_each_call() {
    let lib = "case \"$1\" in\nevincer) # needs-lock: zone exclusive\n  rm -rf \"$Z\" ;;\nlire) cat x ;;\nesac\nvider() { # needs-lock: zone exclusive\n  rm -rf \"$Z\"\n}\nvider\n".to_string();
    let good = "exec 8> \"$Z/.verrou\"; flock -w 5 -x 8 || exit 3; sh outils/chantier.sh evincer\n".to_string();
    let shared = "exec 8> \"$Z/.verrou\"; flock -w 5 -s 8 || exit 3; sh outils/chantier.sh evincer\n".to_string();
    let bad = "sh outils/chantier.sh evincer; sh outils/chantier.sh lire\n".to_string();
    let j = |c: &str| judge(&d(), &[("outils/chantier.sh".into(), lib.clone()), ("compiler.sh".into(), c.to_string())]).into_iter().map(|f| (f.file, f.rule, f.line)).collect::<Vec<_>>();
    // In its own file, a call of the needs-lock function without the lock is judged too (line 9).
    let own = ("outils/chantier.sh".to_string(), "R3", 9);
    assert_eq!(j(&good), vec![own.clone()]);
    assert_eq!(j(&shared), vec![("compiler.sh".to_string(), "R3", 1), own.clone()]);
    assert_eq!(j(&bad), vec![("compiler.sh".to_string(), "R3", 1), own]);
}

#[test]
fn a_whole_script_can_need_its_callers_lock_and_a_function_starts_with_nothing_held() {
    let starter = "#!/bin/sh\n# needs-lock: vm exclusive\nkill \"$p\"\nflock -n 9 || exit 0\n".to_string();
    let caller = "exec 9>\"$VERROU_VM\"; flock -w 1 9 || exit 3\nsh ./vm_start.sh\nf() {\n  kill \"$p\"\n}\nkill \"$p\"\n".to_string();
    let f = judge(&d(), &[("vm_start.sh".into(), starter), ("lancer.sh".into(), caller)]);
    let got: Vec<(&str, &'static str, usize)> = f.iter().map(|x| (x.file.as_str(), x.rule, x.line)).collect();
    // Line 4 of the caller: a function body never inherits what the code around its definition holds.
    assert_eq!(got, vec![("lancer.sh", "R2", 4)], "{f:?}");
    let bare = judge(&d(), &[("vm_start.sh".into(), "# needs-lock: vm exclusive\n".into()), ("x.sh".into(), "sh vm_start.sh\necho vm_start.sh\nV=\"$r/vm_start.sh\"\n".into())]);
    assert_eq!(bare.iter().map(|x| (x.rule, x.line)).collect::<Vec<_>>(), vec![("R3", 1)]);
    // A function written on two lines (`\`) ends there: the code after it keeps its own lock.
    let t = "exec 9>\"$VERROU_VM\"; flock -w 1 9 || exit 3\nf() { echo a \\\n  b; }\nkill \"$p\"\n";
    assert!(run(t).is_empty(), "{:?}", run(t));
}

#[test]
fn a_group_lock_ends_where_the_group_closes() {
    let t = "{ flock -n 9 || echo busy; flock -w 1 9 || exit 3\n  kill \"$p\"\n} 9>\"$VERROU_VM\"\nkill \"$p\"\np() { ( flock -w 1 9 || exit 3; kill \"$p\" ) 9>\"$VERROU_VM\"; }\n";
    assert_eq!(run(t), vec![("R2", 4)]);
}

#[test]
fn two_locks_in_opposite_orders_are_a_deadlock() {
    let a = "exec 9>\"$VERROU_VM\"; flock -w 1 9 || exit 3\nexec 8>\"$Z/.verrou\"; flock -w 1 8 || exit 3\n";
    let b = "exec 8>\"$Z/.verrou\"; flock -w 1 8 || exit 3\nexec 9>\"$VERROU_VM\"; flock -w 1 9 || exit 3\n";
    let f = judge(&d(), &[("a.sh".into(), a.into()), ("b.sh".into(), b.into())]);
    assert_eq!(f.iter().filter(|x| x.rule == "R4").count(), 1, "{f:?}");
}

#[test]
fn a_lock_taken_in_a_one_line_branch_never_outlives_its_fi() {
    let t = "exec 8> \"$Z/.verrou\"\nif x; then flock -w 5 -x 8 || exit 3; rm -rf \"$Z\"; fi\ncargo build\n";
    assert_eq!(run(t), vec![("R2", 3)]);
    let held = "exec 8> \"$Z/.verrou\"\nif x; then flock -w 5 -x 8 || exit 3; rm -rf \"$Z\"; fi\nflock -w 5 -s 8 || exit 3\ncargo build\n";
    assert!(run(held).is_empty());
    // Every lock of the branch, not only the first one after `then`.
    let second = "exec 8> \"$Z/.verrou\"\nif x; then flock -w 5 -x 8 || exit 3; rm -rf \"$Z\"; flock -w 5 -s 8 || exit 3; fi\ncargo build\n";
    assert_eq!(run(second), vec![("R2", 3)]);
}

#[test]
fn quoted_text_is_never_code_even_after_an_escaped_quote() {
    // `\"` inside double quotes is no quote: the single-quoted text after it stays a pattern, never an act.
    assert!(run("echo \"$l\" | grep -q \"a='x \\\"b=\" && has \"$l\" 'kill \"$p\"'\n").is_empty());
    assert_eq!(run("echo \"\\\"\"; kill \"$p\"\n"), vec![("R2", 1)]);
    assert!(code_of("  # kill \"$p\"").is_empty() && !code_of("x # kill \"$p\"").contains("kill"));
}

#[test]
fn declarations_refuse_what_they_cannot_mean() {
    assert!(parse_decls("resource vm\n").is_err());
    assert!(parse_decls("act vm exclusive kill\n").is_err());
    assert!(parse_decls("resource vm $A\nact vm sometimes kill\n").is_err());
    assert!(parse_decls("resource vm $A\nresource zone $A\n").is_err());
    assert!(parse_decls("lock vm $A\n").is_err());
}

#[test]
fn patterns_match_like_a_regex() {
    let p = Pattern::new("^kill \"\\$p\"|systemctl poweroff").unwrap();
    assert!(p.find("kill \"$p\"") && p.find("ssh 'sudo -n systemctl poweroff'") && !p.find(" kill \"$p\""));
    assert!(Pattern::new("a.*b$").unwrap().find("xaZZb") && !Pattern::new("a.*b$").unwrap().find("abc"));
    assert!(Pattern::new("ab+c").unwrap().find("abbc") && !Pattern::new("ab+c").unwrap().find("ac"));
    assert!(Pattern::new("*a").is_err());
}

/// 20,000 drawn scripts (fixed seed) of one resource: the analysis must say « act without its lock » exactly
/// where an independent step-by-step simulation of the shell says the lock is not held in the mode needed.
#[test]
fn the_analysis_agrees_with_a_simulation_on_drawn_scripts() {
    let mut seed: u64 = 0x5eed_1234;
    let mut next = |n: u64| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 33) % n
    };
    let (mut kinds, mut reds) = ([0usize; 8], 0);
    for _ in 0..20_000 {
        let len = 1 + next(8) as usize;
        let (mut text, mut open, mut held, mut want) = (String::new(), false, None::<Mode>, Vec::new());
        for line in 1..=len {
            let k = next(8) as usize;
            kinds[k] += 1;
            match k {
                0 => { text.push_str("exec 8> \"$Z/.verrou\"\n"); open = true; held = None; }
                1 if open => { text.push_str("flock -w 5 -x 8 || exit 3\n"); held = Some(Mode::Exclusive); }
                2 if open => { text.push_str("flock -w 5 -s 8 || exit 3\n"); held = Some(Mode::Shared); }
                3 => { text.push_str("exec 8>&-\n"); open = false; held = None; }
                4 => { text.push_str("rm -rf \"$Z\"\n"); if held != Some(Mode::Exclusive) { want.push(line); } }
                5 => { text.push_str("cargo build\n"); if held.is_none() { want.push(line); } }
                6 => { text.push_str("if x; then exec 8>&-; exit 3; fi\n"); }
                7 => { text.push_str("flock -n \"$Z/.verrou\" true || exit 0\n"); }
                _ => text.push_str("echo nothing\n"),
            }
        }
        let got: Vec<usize> = judge(&d(), &[("s.sh".into(), text.clone())]).into_iter().filter(|f| f.rule == "R2").map(|f| f.line).collect();
        assert_eq!(got, want, "script:\n{text}");
        reds += usize::from(!want.is_empty());
    }
    assert!(kinds.iter().all(|&k| k > 1000), "every kind of line drawn often: {kinds:?}");
    assert!(reds > 2000 && reds < 18_000, "both verdicts drawn often: {reds} red of 20000");
}
