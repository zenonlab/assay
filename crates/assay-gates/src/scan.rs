//! `assay gates`: the shared gates judged on every TRACKED file of the repository the command runs in.
//! One verdict for every project (arch-config, ctxroute-rs, assay): English, no machine path, no personal data.
//! Exit 0 = clean, 1 = findings (each NAMED, a private term is never printed), 2 = could not measure.
//! WARNING: exit 2 exists so « I could not measure » is never read as « it is clean ».
//!
//! EXCEPTIONS live in `.assay-gates` at the repository root, one per line: `<gate> <path> <type> <reason>`.
//! `<path>` is a file, or a folder when it ends with `/`. The type is a CLOSED list (`EXCEPTION_TYPES`);
//! an exception that excuses nothing is DEAD and RED: an excuse outliving its cause hides the next leak.

use crate::{copied, foreign_letters, machine_paths, personal};
use std::path::Path;
use std::process::Command;

/// The gates, by the name an exception gives them.
pub const GATES: [&str; 21] = ["english", "machine-path", "email", "fleet-ip", "phone", "iban", "identity", "private-word", "secret", "heavy-door", "ps-exit-code", "ps-param-shadow", "ps-drive-variable", "ps-function-dashdash", "yield-wake", "network-rest", "group-kill", "lock-discipline", "concurrency-model", "file-size", "copied-code"];

/// Why a file may hold what a gate refuses (closed list):
/// - `translation`: a catalogue or a localized file written in another language on purpose;
/// - `fixture`: test data that must hold the refused shape to prove a detector or a locale;
/// - `covered`: judged by a finer gate of the project, named in the reason;
/// - `oracle`: a frozen copy kept to compare against, never edited;
/// - `serialized`: one point serializes every process that touches the state (named in the reason: a single
///   daemon bound to its port, one kernel lock around the only writer), so there is no protocol to model (C37).
/// - `ceiling`: a number that only goes down, first word of the reason: the lines of a big code file (`file-size`), the
///   copied blocks of the whole repository (`copied-code .`).
pub const EXCEPTION_TYPES: [&str; 6] = ["translation", "fixture", "covered", "oracle", "serialized", "ceiling"];

/// Files over this size are not read (generated data, never written by hand).
pub const MAX_FILE_BYTES: u64 = 1024 * 1024;

#[derive(Debug, Clone, PartialEq)]
pub struct Exception {
    pub gate: String,
    pub path: String,
    pub kind: String,
    pub reason: String,
}

impl Exception {
    fn covers(&self, gate: &str, file: &str) -> bool {
        self.gate == gate && if self.path.ends_with('/') { file.starts_with(&self.path) } else { file == self.path }
    }
}

/// Reads `.assay-gates`; a malformed line, an unknown gate or type, or a missing reason is refused BY NAME.
pub fn parse_exceptions(text: &str) -> Result<Vec<Exception>, String> {
    let mut out = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut f = line.splitn(4, char::is_whitespace);
        let (gate, path, kind, reason) = (f.next().unwrap_or(""), f.next().unwrap_or(""), f.next().unwrap_or(""), f.next().unwrap_or("").trim());
        if !GATES.contains(&gate) {
            return Err(format!(".assay-gates:{}: unknown gate `{gate}` (one of: {})", n + 1, GATES.join(", ")));
        }
        if !EXCEPTION_TYPES.contains(&kind) {
            return Err(format!(".assay-gates:{}: unknown type `{kind}` (one of: {})", n + 1, EXCEPTION_TYPES.join(", ")));
        }
        if path.is_empty() || reason.is_empty() {
            return Err(format!(".assay-gates:{}: `<gate> <path> <type> <reason>`, the reason is required", n + 1));
        }
        if !ceiling_is_typed(gate, path, kind, reason) {
            return Err(format!(".assay-gates:{}: `file-size <path> ceiling <lines above {}> <reason>` or `copied-code . ceiling <copies above 0> <reason>`, and `ceiling` is for these two only", n + 1, crate::size::MAX_CODE_LINES));
        }
        out.push(Exception { gate: gate.into(), path: path.into(), kind: kind.into(), reason: reason.into() });
    }
    Ok(out)
}

/// Is a line that declares a ceiling, or should, well formed? `file-size` is never excused otherwise; `copied-code` has
/// its number for the whole repository (`.`) and excuses a file by any other type.
fn ceiling_is_typed(gate: &str, path: &str, kind: &str, reason: &str) -> bool {
    match (gate, kind) {
        ("file-size", "ceiling") => crate::size::ceiling_of(reason).is_some(),
        ("copied-code", "ceiling") => path == copied::WHOLE && copied::ceiling_of(reason).is_some(),
        ("copied-code", _) => path != copied::WHOLE,
        _ => gate != "file-size" && kind != "ceiling",
    }
}

/// Every finding of the gates on `files` (path, text), then every dead exception.
/// `terms` = private words (never printed), `identity` = this machine's account names (never printed).
pub fn judge(files: &[(String, String)], terms: &[String], identity: &[String], ex: &[Exception]) -> Vec<String> {
    judge_only(files, terms, identity, ex, &GATES)
}

/// `judge` restricted to the `selected` gates: findings of the others are not reported, and an exception
/// of a gate not selected is neither used nor dead (another run judges it).
pub fn judge_only(files: &[(String, String)], terms: &[String], identity: &[String], ex: &[Exception], selected: &[&str]) -> Vec<String> {
    let ex: Vec<Exception> = ex.iter().filter(|e| selected.contains(&e.gate.as_str())).cloned().collect();
    let ex = &ex[..];
    let mut used = vec![false; ex.len()];
    let mut out = Vec::new();
    for (path, text) in files {
        let mut hits: Vec<(&str, Vec<usize>)> = vec![
            ("english", foreign_letters(text)),
            ("machine-path", machine_paths(text)),
            ("email", personal::emails(text)),
            ("fleet-ip", personal::fleet_ips(text)),
            ("phone", personal::phones(text)),
            ("iban", personal::ibans(text)),
            ("identity", personal::term_lines(text, identity)),
            ("private-word", personal::term_lines(text, terms)),
            ("secret", crate::secret::findings(text)),
            ("heavy-door", crate::heavy::findings(path, text)),
            ("ps-exit-code", crate::powershell::exit_code_findings(path, text)),
            ("ps-param-shadow", crate::powershell::param_shadow_findings(path, text)),
            ("ps-drive-variable", crate::powershell::drive_variable_findings(path, text)),
            ("ps-function-dashdash", crate::powershell::function_dashdash_findings(path, text)),
            ("yield-wake", crate::yieldwake::findings(path, text)),
            ("network-rest", crate::netrest::findings(path, text)),
            ("group-kill", crate::groupkill::findings(path, text)),
        ];
        // A private word in the PATH itself is a leak too (line 0 = the path).
        if !personal::words_in(path, terms).is_empty() {
            hits.push(("private-word", vec![0]));
        }
        for (gate, lines) in hits {
            if lines.is_empty() || !selected.contains(&gate) {
                continue;
            }
            if let Some(i) = ex.iter().position(|e| e.covers(gate, path)) {
                used[i] = true;
                continue;
            }
            for n in lines {
                out.push(format!("{path}:{n}: {gate}"));
            }
        }
    }
    // lock-discipline (C32): judged on the repository as a whole (a call crosses scripts). A script that takes a lock
    // while `.assay-locks` declares nothing is red by R1: every shared resource of the fleet is declared at its commit.
    if selected.contains(&"lock-discipline") {
        for (path, line) in lock_findings(files) {
            match ex.iter().position(|e| e.covers("lock-discipline", &path)) {
                Some(i) => used[i] = true,
                None => out.push(format!("{path}:{line}: lock-discipline")),
            }
        }
    }
    // concurrency-model (C37): a lock shared between processes is proven by a TLA+ model that covers its file.
    if selected.contains(&"concurrency-model") {
        for (path, line) in crate::concurrency::findings(files) {
            match ex.iter().position(|e| e.covers("concurrency-model", &path)) {
                Some(i) => used[i] = true,
                None => out.push(format!("{path}:{line}: concurrency-model")),
            }
        }
    }
    // file-size: a code file above the limit is judged against its declared ceiling, which only goes down.
    if selected.contains(&"file-size") {
        for (path, text) in files.iter().filter(|(p, _)| crate::size::is_code(p)) {
            let i = ex.iter().position(|e| e.covers("file-size", path));
            if let Some(i) = i {
                used[i] = true;
            }
            let ceiling = i.and_then(|i| crate::size::ceiling_of(&ex[i].reason));
            if let Some(v) = crate::size::verdict(text.lines().count(), ceiling) {
                out.push(format!("{path}:0: file-size ({v})"));
            }
        }
    }
    // copied-code: one number for the repository, which only goes down.
    if selected.contains(&"copied-code") {
        let excused = |path: &str| ex.iter().position(|e| e.covers("copied-code", path));
        for i in files.iter().filter_map(|(p, _)| excused(p)) {
            used[i] = true;
        }
        let whole = excused(copied::WHOLE);
        if let Some(i) = whole {
            used[i] = true;
        }
        let copies = copied::blocks(files.iter().filter(|(p, _)| excused(p).is_none())).len();
        if let Some(v) = copied::verdict(copies, whole.and_then(|i| copied::ceiling_of(&ex[i].reason))) {
            out.push(format!("{}:0: copied-code ({v})", copied::WHOLE));
        }
    }
    for (e, u) in ex.iter().zip(used) {
        if !u {
            out.push(format!("dead exception: {} {} {} (excuses nothing: remove it)", e.gate, e.path, e.kind));
        }
    }
    out
}

/// Lock discipline of the shell scripts among `files` against their `.assay-locks` (none = nothing declared):
/// (path, line) of each finding; a malformed `.assay-locks` is itself a finding (line 0). `assay locks` names the rule.
pub fn lock_findings(files: &[(String, String)]) -> Vec<(String, usize)> {
    let decls = match files.iter().find(|(p, _)| p == ".assay-locks") {
        None => assay_locks::Decls::default(),
        Some((_, t)) => match assay_locks::parse_decls(t) {
            Ok(d) => d,
            Err(_) => return vec![(".assay-locks".to_string(), 0)],
        },
    };
    let scripts: Vec<(String, String)> = files.iter().filter(|(p, _)| p.ends_with(".sh")).cloned().collect();
    assay_locks::judge(&decls, &scripts).into_iter().map(|f| (f.file, f.line)).collect()
}

use crate::parse_terms;

/// Files of the repository holding `dir`, with their text (unreadable, binary or oversized skipped): the tracked
/// ones AND the new ones not ignored, so a file is judged before its `git add` (a commit hook sees it either way).
pub fn tracked(dir: &Path) -> Result<(String, Vec<(String, String)>), String> {
    let git = |args: &[&str]| Command::new("git").args(["-c", "safe.directory=*"]).args(args).current_dir(dir).output();
    let top = git(&["rev-parse", "--show-toplevel"]).map_err(|e| format!("git unavailable ({e})"))?;
    if !top.status.success() {
        return Err("not a git repository".into());
    }
    let root = String::from_utf8_lossy(&top.stdout).trim().to_string();
    let ls = git(&["-C", &root, "ls-files", "-z", "--cached", "--others", "--exclude-standard"]).map_err(|e| format!("git ls-files failed ({e})"))?;
    if !ls.status.success() {
        return Err("git ls-files failed".into());
    }
    let mut files = Vec::new();
    for p in String::from_utf8_lossy(&ls.stdout).split('\0').filter(|p| !p.is_empty()) {
        let abs = Path::new(&root).join(p);
        if std::fs::metadata(&abs).map(|m| m.len() > MAX_FILE_BYTES).unwrap_or(true) {
            continue;
        }
        if let Ok(t) = std::fs::read_to_string(&abs) {
            files.push((p.to_string(), t));
        }
    }
    if files.is_empty() {
        return Err("the repository tracks no readable file".into());
    }
    Ok((root, files))
}

/// The files the working tree changes from the last commit, new ones included (empty when git cannot say: the caller
/// then shows everything).
fn changed(root: &str) -> Vec<String> {
    let names = |args: &[&str]| {
        let o = Command::new("git").args(["-c", "safe.directory=*", "-C", root]).args(args).output();
        o.ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default()
    };
    let all = names(&["diff", "--name-only", "-z", "HEAD"]) + &names(&["ls-files", "-z", "--others", "--exclude-standard"]);
    all.split('\0').filter(|p| !p.is_empty()).map(String::from).collect()
}

/// The whole command: (exit code, report lines). Settings come from the environment, never guessed:
/// `PERSONAL_DATA_GUARD_TERMS_FILE` (private list, absent = generic mode, said), account and home.
pub fn run(dir: &Path, env: &dyn Fn(&str) -> Option<String>) -> (i32, Vec<String>) {
    run_only(dir, env, &GATES)
}

/// Parses `--only a,b`: every name must be a gate (an unknown name is refused BY NAME, never ignored).
pub fn parse_only(list: &str) -> Result<Vec<&'static str>, String> {
    let mut out = Vec::new();
    for name in list.split(',').map(str::trim).filter(|n| !n.is_empty()) {
        match GATES.iter().find(|g| **g == name) {
            Some(g) => out.push(*g),
            None => return Err(format!("unknown gate `{name}` (one of: {})", GATES.join(", "))),
        }
    }
    if out.is_empty() {
        return Err("--only names no gate".into());
    }
    Ok(out)
}

/// `run` restricted to the `selected` gates (`assay gates --only email,private-word`).
pub fn run_only(dir: &Path, env: &dyn Fn(&str) -> Option<String>, selected: &[&str]) -> (i32, Vec<String>) {
    let (root, files) = match tracked(dir) {
        Ok(x) => x,
        Err(e) => return (2, vec![format!("assay gates: CANNOT MEASURE: {e}")]),
    };
    let ex = match std::fs::read_to_string(Path::new(&root).join(".assay-gates")) {
        Ok(t) => match parse_exceptions(&t) {
            Ok(e) => e,
            Err(e) => return (2, vec![format!("assay gates: CANNOT MEASURE: {e}")]),
        },
        Err(_) => Vec::new(),
    };
    let mut notes = Vec::new();
    let terms = match env("PERSONAL_DATA_GUARD_TERMS_FILE") {
        None => {
            notes.push("assay gates: PERSONAL_DATA_GUARD_TERMS_FILE unset, private words NOT judged (generic mode)".to_string());
            Vec::new()
        }
        Some(f) => match std::fs::read_to_string(&f).ok().and_then(|t| parse_terms(&t)) {
            Some(t) if !t.is_empty() => t,
            _ => return (2, vec!["assay gates: CANNOT MEASURE: the private list is unreadable, malformed or empty".into()]),
        },
    };
    let origin = Command::new("git").args(["-c", "safe.directory=*", "remote", "get-url", "origin"]).current_dir(dir).output();
    let owner = origin.ok().filter(|o| o.status.success()).and_then(|o| crate::publisher(&String::from_utf8_lossy(&o.stdout)));
    let terms = crate::without_publisher(terms, owner.as_deref());
    let account = env("USER").or_else(|| env("USERNAME"));
    let home = env("HOME").or_else(|| env("USERPROFILE"));
    let identity = personal::identity(account.as_deref(), home.as_deref());
    let found = judge_only(&files, &terms, &identity, &ex, selected);
    if found.is_empty() {
        notes.push(format!("assay gates: {} tracked files, clean ({} exceptions)", files.len(), ex.len()));
        (0, notes)
    } else {
        notes.push(format!("assay gates: {} finding(s) in {} tracked files (a private term is never printed)", found.len(), files.len()));
        if found.iter().any(|f| f.contains(": copied-code (")) {
            let judged = files.iter().filter(|(p, _)| !ex.iter().any(|e| e.covers("copied-code", p)));
            notes.extend(copied::shown(&copied::blocks(judged), &changed(&root)));
        }
        notes.extend(found);
        (1, notes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(p: &str, t: &str) -> (String, String) {
        (p.into(), t.into())
    }

    #[test]
    fn a_script_lock_is_declared_in_every_repository_or_the_gate_is_red() {
        let script = f("tools/run.sh", "exec 9>\"$LOCK\"; flock -w 5 9 || exit 3\n");
        let only = ["lock-discipline"];
        // No `.assay-locks`: the lock is an undeclared shared resource.
        assert_eq!(judge_only(&[script.clone()], &[], &[], &[], &only), vec!["tools/run.sh:1: lock-discipline"]);
        let decl = f(".assay-locks", "resource job $LOCK\n");
        assert!(judge_only(&[script.clone(), decl], &[], &[], &[], &only).is_empty());
        assert_eq!(judge_only(&[script.clone(), f(".assay-locks", "lock job $LOCK\n")], &[], &[], &[], &only), vec![".assay-locks:0: lock-discipline"]);
        let ex = parse_exceptions("lock-discipline tools/ fixture a sample lock\n").unwrap();
        assert!(judge_only(&[script.clone()], &[], &[], &ex, &only).is_empty());
        // A gate not selected judges nothing; quoted text is a pattern, never a lock.
        assert!(judge_only(&[script], &[], &[], &[], &["english"]).is_empty());
        assert!(judge_only(&[f("t.sh", "grep -q 'flock 9' x\n")], &[], &[], &[], &only).is_empty());
    }

    #[test]
    fn a_big_code_file_is_red_unless_its_ceiling_holds_it_and_the_ceiling_only_goes_down() {
        let big = |n: usize| "x\n".repeat(n);
        let only = ["file-size"];
        let m = crate::size::MAX_CODE_LINES;
        assert_eq!(judge_only(&[f("src/main.rs", &big(m + 1))], &[], &[], &[], &only).len(), 1, "undeclared and over: red");
        assert!(judge_only(&[f("notes.md", &big(m + 1)), f("src/a.rs", &big(m))], &[], &[], &[], &only).is_empty(), "prose, or at the limit: clean");
        let ex = parse_exceptions("file-size src/main.rs ceiling 1000 one module per command is open\n").unwrap();
        assert!(judge_only(&[f("src/main.rs", &big(1000))], &[], &[], &ex, &only).is_empty(), "held by its ceiling");
        assert!(judge_only(&[f("src/main.rs", &big(1001))], &[], &[], &ex, &only)[0].contains("never raise"));
        assert!(judge_only(&[f("src/main.rs", &big(900))], &[], &[], &ex, &only)[0].contains("lower the ceiling to 900"));
        assert!(judge_only(&[f("src/main.rs", &big(10))], &[], &[], &ex, &only)[0].contains("remove its ceiling"));
        // A ceiling is typed: a number above the limit, `ceiling` for `file-size` only, `file-size` never excused otherwise.
        assert!(parse_exceptions("file-size src/main.rs ceiling many lines\n").is_err());
        assert!(parse_exceptions(&format!("file-size src/main.rs ceiling {m} at the limit\n")).is_err());
        assert!(parse_exceptions("file-size src/main.rs fixture 1000 big on purpose\n").is_err());
        assert!(parse_exceptions("english src/main.rs ceiling 1000 wrong gate\n").is_err());
    }

    #[test]
    fn copied_code_is_one_number_for_the_repository_and_a_file_is_excused_by_type() {
        let only = ["copied-code"];
        let block = "fn a(w: u32, h: u32) -> u32 {\n    let s = w.saturating_mul(2);\n    let t = h.saturating_mul(3);\n    let u = s.saturating_add(t);\n    u.saturating_sub(w).saturating_add(h)\n}\n";
        let two = [f("src/a.rs", block), f("old/b.rs", block)];
        let judge = |ex: &str| judge_only(&two, &[], &[], &parse_exceptions(ex).unwrap(), &only);
        assert!(judge("")[0].contains("over 0"), "undeclared: red");
        assert!(judge("copied-code . ceiling 1 to extract\n").is_empty(), "held by its number");
        assert!(judge("copied-code . ceiling 2 to extract\n")[0].contains("lower it to 1"));
        assert!(judge("copied-code old/ oracle frozen copy compared against\n").is_empty(), "a file kept as a copy on purpose");
        assert_eq!(judge("copied-code old/ oracle frozen\ncopied-code gone/ oracle frozen\n").len(), 1, "a dead excuse is red");
        assert!(judge_only(&two, &[], &[], &[], &["english"]).is_empty(), "not selected: judges nothing");
        for bad in ["copied-code src/a.rs ceiling 3 not the repository\n", "copied-code . ceiling many\n", "copied-code . oracle everything\n"] {
            assert!(parse_exceptions(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn exceptions_are_typed_and_dead_ones_are_red() {
        assert!(parse_exceptions("english po/ whim because").is_err(), "free type refused");
        assert!(parse_exceptions("spelling po/ translation x").is_err(), "unknown gate refused");
        assert!(parse_exceptions("english po/ translation").is_err(), "reason required");
        let ex = parse_exceptions("# c\nenglish po/ translation catalogues\nemail a.txt fixture detector sample\n").unwrap();
        let files = vec![f("po/fr.po", "d\u{e9}j\u{e0}"), f("src/x.rs", "caf\u{e9}")];
        assert_eq!(judge(&files, &[], &[], &ex), vec!["src/x.rs:1: english", "dead exception: email a.txt fixture (excuses nothing: remove it)"]);
    }

    #[test]
    fn private_and_identity_terms_are_never_printed() {
        let terms = vec!["Jane Doe".to_string()];
        let files = vec![f("notes/jane-doe.md", "ok"), f("a.md", "written by JANE_DOE")];
        let r = judge(&files, &terms, &["jdoe".to_string()], &[]);
        assert_eq!(r, vec!["notes/jane-doe.md:0: private-word", "a.md:1: private-word"]);
        assert!(r.iter().all(|l| !l.to_lowercase().contains("jane doe")));
        assert_eq!(judge(&[f("b.md", "home of jdoe")], &[], &["jdoe".to_string()], &[]), vec!["b.md:1: identity"]);
    }

    #[test]
    fn every_gate_named_in_one_judgement() {
        let mail = format!("{}@{}.fr", "a", "b");
        let ip = format!("{}.{}.1.2", 100, 100);
        let path = format!("/{}/x/y", "home");
        let r = judge(&[f("c.md", &format!("{mail}\n{ip}\n{path}"))], &[], &[], &[]);
        assert_eq!(r, vec!["c.md:3: machine-path", "c.md:1: email", "c.md:2: fleet-ip"]);
        let ex = parse_exceptions("english z.md translation not selected, never dead\n").unwrap();
        let only = judge_only(&[f("c.md", &format!("{mail}\n{ip}\n{path}"))], &[], &[], &ex, &["email"]);
        assert_eq!(only, vec!["c.md:1: email"]);
        let token = format!("k = {}{}", "ghp_", "a1B2c3D4e5F6".repeat(3));
        let red = judge(&[f("d.md", &token)], &[], &[], &[]);
        assert_eq!(red, vec!["d.md:1: secret"], "named by its line, the value never printed");
        assert_eq!(parse_only("email, fleet-ip"), Ok(vec!["email", "fleet-ip"]));
        assert!(parse_only("email,spelling").is_err(), "unknown gate refused by name");
        assert!(parse_only(" , ").is_err(), "empty selection refused");
    }
}
