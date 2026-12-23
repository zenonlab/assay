//! `group-kill`: the `kill` PROGRAM never gets a negative number (a process group) without `--` before it. The one of
//! Ubuntu 24.04 (procps 4.0.4) reads `kill -KILL -1398999` as `-1`: every process of the machine. Paid 2026-12-23: a
//! build that had ended green, run as root on a server, ended docker, the databases and sshd, twice; other systems
//! read the same words right, so no test elsewhere could see it. In Rust, call kill(2) instead.
//! Known, declared: a negative number held in a variable (`kill -9 $group`) is not seen.

/// Lines (1-based) where the `kill` program is given a group without `--`; empty for a file neither Rust nor shell.
pub fn findings(path: &str, text: &str) -> Vec<usize> {
    let lines: Vec<&str> = text.lines().collect();
    if path.ends_with(".rs") {
        return (0..lines.len()).filter(|&i| rust_line(&lines, i)).map(|i| i + 1).collect();
    }
    let script = lines.first().is_some_and(|l| l.starts_with("#!") && l.contains("sh"));
    if !script && !path.ends_with(".sh") && !path.ends_with(".yml") {
        return Vec::new();
    }
    lines.iter().enumerate().filter(|(_, l)| shell_line(l)).map(|(i, _)| i + 1).collect()
}

/// The statement that starts the program: from this line to its `;`, six lines at most.
fn rust_line(lines: &[&str], at: usize) -> bool {
    let code: String = lines[at..].iter().take(6).map(|l| l.split("//").next().unwrap_or("")).collect();
    let own = lines[at].split("//").next().unwrap_or("");
    if !own.contains("Command::new(\"kill\")") {
        return false;
    }
    let call = code.split_once("Command::new(\"kill\")").map_or("", |(_, rest)| rest).split(';').next().unwrap_or("");
    call.contains("\"-{") && !call.contains("\"--\"")
}

/// `kill [-SIGNAL | -s SIGNAL] -<group>`: a second dashed word that is a number or a variable, no `--` before it.
fn shell_line(line: &str) -> bool {
    if line.trim_start().starts_with('#') {
        return false;
    }
    let words: Vec<&str> = line.split([' ', '\t', '(', '`']).filter(|w| !w.is_empty()).collect();
    words.iter().enumerate().filter(|(_, w)| **w == "kill" || w.ends_with("/kill")).any(|(i, _)| {
        // The words of THIS command: up to the first one that ends it, or `--` (the options are over).
        let ends = |w: &str| w == "--" || w.starts_with([';', '|', '&', ')']);
        let mut args = Vec::new();
        for w in words[i + 1..].iter().take_while(|w| !ends(w)) {
            args.push(w.trim_start_matches(['"', '\'']));
            if w.ends_with(';') {
                break;
            }
        }
        let group = |w: &str| w.strip_prefix('-').is_some_and(|r| r.starts_with(|c: char| c == '$' || c.is_ascii_digit()));
        args.iter().filter(|w| w.starts_with('-')).skip(1).any(|w| group(w))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_group_is_never_given_to_the_kill_program_without_its_end_of_options() {
        let call = |args: &str| format!("fn stop() {{\n    let _ = Command::new(\"kill\"){args}.status();\n}}\n");
        assert_eq!(findings("src/a.rs", &call(".arg(\"-KILL\").arg(format!(\"-{pid}\"))")), vec![2]);
        assert_eq!(findings("src/a.rs", &call("\n        .args([\"-KILL\", &format!(\"-{pid}\")])\n        ")), vec![2], "a call written over several lines");
        assert!(findings("src/a.rs", &call(".args([\"-KILL\", \"--\", &format!(\"-{pid}\")])")).is_empty(), "`--` ends the options");
        assert!(findings("src/a.rs", &call(".args([\"-TERM\", &pid.to_string()])")).is_empty(), "one process");
        assert!(findings("src/a.rs", &format!("{}let s = \"-{{x}}\";\n", call(".arg(\"-0\")"))).is_empty(), "the next statement is not the call's");
        assert!(findings("src/a.rs", "// Command::new(\"kill\").arg(\"-{pid}\");\n").is_empty(), "a comment starts nothing");
        for red in ["kill -9 -$pid", "kill -KILL \"-$pid\"", "x && /usr/bin/kill -s TERM -1234", "(kill -TERM -${g})", "kill -9 $a -$b"] {
            assert_eq!(findings("a.sh", red), vec![1], "{red}");
        }
        for green in ["kill -9 -- -$pid", "kill $pid", "kill -9 $pid", "kill -0 $p; x -9 -$y", "kill -0 $p ; x -9 -$y", "# kill -9 -$pid", "pkill -9 -$pid", "kill -9 $p | y -$z", "kill -$sig $pid", "kill -s TERM -x"] {
            assert!(findings("a.sh", green).is_empty(), "{green}");
        }
        assert_eq!(findings("ci.yml", "run: kill -9 -$pid\n"), vec![1], "a workflow runs shell");
        assert_eq!(findings(".githooks/pre-commit", "#!/bin/sh\nkill -9 -$pid\n"), vec![2], "a hook without an extension");
        assert!(findings("README.md", "kill -9 -$pid\n").is_empty(), "only code is judged");
        assert!(findings("tool", "#!/usr/bin/env python\nkill -9 -$pid\n").is_empty(), "not a shell");
    }
}
