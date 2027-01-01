//! HEAVY-DOOR gate: a heavy program (a VM, a model server, a native build) starts only through a memory door.
//! The programs and the doors live in ONE list, `heavy.txt`, compiled in: every repository of the fleet is judged
//! against it, so a program added there covers them all (never a second list in a project).
//! WARNING: a launch is a program in COMMAND position (`command_position`), never a mere mention (a process
//! list, a log name, a sentence): the gate must stay quiet on prose or it gets excused into blindness.

/// The list, as written in `heavy.txt`.
pub const LIST: &str = include_str!("../heavy.txt");

/// Source files the gate reads (scripts and programs that can start a process). Prose is never judged.
pub const EXTENSIONS: [&str; 13] = ["sh", "bash", "ps1", "psm1", "rs", "py", "js", "mjs", "cjs", "ts", "bat", "cmd", "lua"];

#[derive(Debug, Clone, PartialEq)]
pub struct Program {
    /// Name, without `*` (a prefix when `prefix`).
    pub name: String,
    pub prefix: bool,
    /// Heavy only when followed by this argument (`cmake --build`).
    pub arg: Option<String>,
    /// Options that make it answer and leave (`light` lines of the list): asked with one, it holds nothing.
    pub light: Vec<String>,
}

/// (programs, doors) of a list; an unknown line kind is refused BY NAME (a typo would silently drop a program).
pub fn parse(list: &str) -> Result<(Vec<Program>, Vec<String>), String> {
    let (mut progs, mut doors, mut light) = (Vec::<Program>::new(), Vec::new(), Vec::new());
    for (n, line) in list.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (kind, rest) = line.split_once(' ').unwrap_or((line, ""));
        let rest = rest.trim();
        if rest.is_empty() {
            return Err(format!("heavy.txt:{}: `{kind}` names nothing", n + 1));
        }
        match kind {
            "program" => {
                let mut w = rest.split_whitespace();
                let first = w.next().unwrap_or("");
                let arg = w.next().map(str::to_string);
                let prefix = first.ends_with('*');
                progs.push(Program { name: first.trim_end_matches('*').to_string(), prefix, arg, light: Vec::new() });
            }
            "light" => light.push(rest.to_string()),
            "door" => doors.push(rest.to_string()),
            _ => return Err(format!("heavy.txt:{}: unknown kind `{kind}` (program, light or door)", n + 1)),
        }
    }
    if progs.is_empty() || doors.is_empty() {
        return Err("heavy.txt: no program or no door".into());
    }
    for p in &mut progs {
        p.light.clone_from(&light);
    }
    Ok((progs, doors))
}

/// Whether `path` is a source file the gate reads.
pub fn judged(path: &str) -> bool {
    path.rsplit_once('.').is_some_and(|(_, e)| EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
}

fn is_comment(line: &str) -> bool {
    let t = line.trim_start();
    ["#", "//", "--", "<#", "*", "REM ", "rem ", "::"].iter().any(|c| t.starts_with(c))
}

/// How a language starts a program: a SHELL runs a bare word (sh, bash, bat, cmd: a quoted one too); POWERSHELL
/// runs a bare word, but a QUOTED one only after `&` or `Start-Process` (else it is a string: a list, a regex, a
/// `ValidateSet`); a PROGRAM language (rs, py, js, ts, lua) only through a call that takes a program.
#[derive(Clone, Copy, PartialEq)]
enum Lang {
    Shell,
    PowerShell,
    Program,
}

fn lang(path: &str) -> Lang {
    match path.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).as_deref() {
        Some("ps1" | "psm1") => Lang::PowerShell,
        Some("sh" | "bash" | "bat" | "cmd") => Lang::Shell,
        _ => Lang::Program,
    }
}

/// What ends the text right before a command in a shell: an operator or a subshell.
const LAUNCH_ENDS: [&str; 6] = ["&", "|", ";", "(", "`", "{"];
/// Words that run the next word as a command (they must be the whole last word).
const LAUNCH_WORDS: [&str; 10] = ["exec", "sudo", "nohup", "time", "nice", "ionice", "Start-Process", "-FilePath", "-File", "Start-Detache"];
/// Calls of a program language that take a program as their first argument.
const LAUNCH_CALLS: [&str; 10] = ["Command::new(", "spawn(", "spawnSync(", "execFile(", "execFileSync(", "Popen(", "run(", "call(", "check_output(", "os.execute("];

/// Whether `before` (the line up to a program token) puts the token in command position, in `lang`.
fn launched_in(lang: Lang, before: &str) -> bool {
    let quoted = before.ends_with(['"', '\'']);
    match lang {
        Lang::Program => {
            let lead = before.trim_end_matches(['"', '\'']).trim_end().trim_end_matches('[').trim_end();
            LAUNCH_CALLS.iter().any(|c| lead.ends_with(c))
        }
        // A string OPENED before the token's own word (`'… & x -File $d\prog.ps1'`): text, never a command. The
        // token's own quote and folder (`& "$Bin\x.exe"`) are its word, so only the text up to the last blank counts.
        Lang::PowerShell if {
            let head = before.trim_end_matches(|c: char| !c.is_whitespace());
            head.matches('\'').count() % 2 == 1 || head.matches('"').count() % 2 == 1
        } =>
        {
            false
        }
        Lang::PowerShell if quoted || before.ends_with(['\\', '/']) => {
            // `& "$Bin\x.exe"`, `Start-Process "x"`: the quote (and its folder) must follow the call operator.
            let lead = before.trim_end_matches(|c: char| !c.is_whitespace()).trim_end();
            lead.ends_with('&') || lead.split_whitespace().last().is_some_and(|w| LAUNCH_WORDS.contains(&w))
        }
        // Inside a PowerShell string (an odd count of quotes before): text, never a command (`-match 'a|sd-cli'`).
        Lang::PowerShell if before.matches('\'').count() % 2 == 1 || before.matches('"').count() % 2 == 1 => false,
        _ => command_position(before),
    }
}

/// Whether the text before a program token puts it in command position (shell rules).
fn command_position(before: &str) -> bool {
    // The token's own folder and quote belong to it (`/usr/bin/x`, `"$Bin\x.exe"`, `'./x'`): cut them off at the
    // last space or operator character.
    let cut = before.char_indices().rev().find(|(_, c)| c.is_whitespace() || "=;|&(`[".contains(*c)).map(|(i, c)| i + c.len_utf8()).unwrap_or(0);
    let lead = before[..cut].trim_end();
    // `env A=1 B=2 prog`: the assignments, then `env`, are skipped.
    let mut words: Vec<&str> = lead.split_whitespace().collect();
    // An assignment WORD is `NAME=value`; a lead ending in `=` assigns the program's name, it does not run it.
    while words.last().is_some_and(|w| w.contains('=') && !w.ends_with('=') && !w.starts_with('-') && !w.contains('(')) {
        words.pop();
    }
    if words.last() == Some(&"env") {
        words.pop();
    }
    // An argument list opened right before (`Popen([`, `spawn("x", [`) belongs to the call.
    let lead = words.join(" ");
    let lead = lead.trim_end_matches('[');
    lead.is_empty() || LAUNCH_ENDS.iter().any(|l| lead.ends_with(l)) || words.last().is_some_and(|w| LAUNCH_WORDS.contains(w))
}

fn word_end(c: Option<char>) -> bool {
    c.is_none_or(|c| c.is_whitespace() || "\"'`);|&,]".contains(c))
}

/// Whether `p` starts as a command in `line` (a file in `lang`).
fn launches_of(lang: Lang, line: &str, p: &Program) -> bool {
    let mut from = 0;
    while let Some(i) = line[from..].find(&p.name).map(|i| i + from) {
        from = i + p.name.len();
        let prev = line[..i].chars().last();
        if prev.is_some_and(|c| c.is_alphanumeric() || c == '-' || c == '_' || c == '.') {
            continue;
        }
        let mut rest = &line[i + p.name.len()..];
        if p.prefix {
            rest = rest.trim_start_matches(|c: char| c.is_alphanumeric() || c == '_' || c == '-');
        }
        rest = rest.strip_prefix(".exe").unwrap_or(rest);
        rest = rest.trim_start_matches(['"', '\'']);
        if !word_end(rest.chars().next()) {
            continue;
        }
        if let Some(a) = &p.arg {
            if !rest.split_whitespace().take(3).any(|w| w.trim_matches(['"', '\'', ',']) == a) {
                continue;
            }
        }
        if !answers_and_leaves(rest, &p.light) && launched_in(lang, &line[..i]) {
            return true;
        }
    }
    false
}

/// Whether the command whose arguments are `rest` holds one of the `light` options, before the next command.
fn answers_and_leaves(rest: &str, light: &[String]) -> bool {
    let own = rest.split([';', '|', '&']).next().unwrap_or("");
    own.split_whitespace().any(|w| light.iter().any(|l| w.trim_matches(['"', '\'', ',', ')']) == l))
}

fn name_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The commands of a shell that answer the PROGRAM they were given (its path): their result is still that program.
const PROGRAM_ANSWERS: [&str; 9] = ["command", "which", "type", "whence", "realpath", "readlink", "echo", "printf", "cygpath"];

/// Whether `value` (from the `=` of an assignment to the heavy name) stands inside `$(reader ...`: the variable then
/// holds what the reader ANSWERS, not the program (2026-12-23: `x=$(count installer.ps1)` refused, a false red). A
/// command that answers its argument's path (`PROGRAM_ANSWERS`) still hands the program over.
fn answer_of_a_reader(value: &str) -> bool {
    let Some((_, inside)) = value.rsplit_once("$(") else {
        return false;
    };
    let first = inside.split_whitespace().next().unwrap_or("");
    !inside.contains(')') && !first.is_empty() && !PROGRAM_ANSWERS.contains(&first)
}

/// The variable of a script that `line` gives the heavy program `p` as its value (`$Bin = 'x\llama-server.exe'`, a
/// parameter's default, `bin=/usr/bin/llama-server`): the assignment nearest before the program's name.
/// 2026-12-23: every bench script of the model server kept its program in a variable, and none was refused.
fn holder_of(lang: Lang, line: &str, p: &Program) -> Option<String> {
    let at = line.match_indices(&p.name).map(|(i, _)| i).find(|i| {
        let rest = &line[i + p.name.len()..];
        let rest = if p.prefix { rest.trim_start_matches(|c: char| name_char(c) || c == '-') } else { rest };
        let rest = rest.strip_prefix(".exe").unwrap_or(rest);
        let before = line[..*i].chars().last();
        (word_end(rest.chars().next()) || rest.starts_with(['}', ';'])) && !before.is_some_and(|c| name_char(c) || c == '.')
    })?;
    let lead = line[..at].rsplit(';').next().unwrap_or("");
    let (left, _) = lead.rsplit_once('=')?;
    let left = left.trim_end();
    let start = left.char_indices().rev().take_while(|(_, c)| name_char(*c)).last().map(|(i, _)| i)?;
    let sigil = left[..start].ends_with('$');
    if lang == Lang::Shell && answer_of_a_reader(&lead[left.len()..]) {
        return None;
    }
    // PowerShell writes `$name =`; a shell `name=`, never `$name=` (there it is a comparison or a text).
    (sigil == (lang == Lang::PowerShell)).then(|| left[start..].to_string())
}

/// Whether `line` starts the program kept in the variable `name`. PowerShell runs a variable only after `&`,
/// `Start-Process` and the like (alone on its line it is a value); a shell wherever a command may stand.
fn launches_held(lang: Lang, line: &str, name: &str, light: &[String]) -> bool {
    line.match_indices('$').any(|(i, _)| {
        let word = line[i + 1..].trim_start_matches('{');
        let end = word.find(|c: char| !name_char(c)).unwrap_or(word.len());
        let same = if lang == Lang::PowerShell { word[..end].eq_ignore_ascii_case(name) } else { &word[..end] == name };
        let rest = word[end..].trim_start_matches(['}', '"', '\'']);
        if !same || !word_end(rest.chars().next()) || answers_and_leaves(rest, light) {
            return false;
        }
        let lead = line[..i].strip_suffix('"').unwrap_or(&line[..i]);
        if lang == Lang::PowerShell {
            let text = lead.matches('"').count() % 2 == 1 || lead.matches('\'').count() % 2 == 1;
            return !text && lead.split_whitespace().last().is_some_and(|w| w.ends_with('&') || LAUNCH_WORDS.contains(&w));
        }
        command_position(&line[..i])
    })
}

fn holds_door(line: &str, doors: &[String]) -> bool {
    doors.iter().any(|d| {
        line.match_indices(d.as_str()).any(|(i, _)| {
            let before = line[..i].chars().last();
            let after = line[i + d.len()..].chars().next();
            !before.is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '-') && !after.is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '-')
        })
    })
}

/// `--no-wait` (the CLI) or `wait: false` (a Rust request) on a line that goes through a door.
/// In Rust only the request field counts, outside a string literal (a test's sample text is no request).
/// Outside quotes too, in every language: a guard that SEARCHES for `--no-wait` and names it in its message is no
/// request (2026-12-13, arch-config guard 98).
fn refuses_at_once(path: &str, line: &str) -> bool {
    let (word, quotes): (&str, &[char]) = if path.ends_with(".rs") { ("wait: false", &['"']) } else { ("--no-wait", &['"', '\'']) };
    line.match_indices(word).any(|(i, _)| outside_quotes(&line[..i], quotes))
}

/// True when the end of `before` lies outside every literal opened by one of `quotes` (an escaped `\"` neither opens
/// nor closes one). In Rust `'` is a lifetime or a char, so only `"` counts there.
fn outside_quotes(before: &str, quotes: &[char]) -> bool {
    let mut open: Option<char> = None;
    let mut escaped = false;
    for c in before.chars() {
        if escaped {
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else if open == Some(c) {
            open = None;
        } else if open.is_none() && quotes.contains(&c) {
            open = Some(c);
        }
    }
    open.is_none()
}

/// Every variable of a script that holds a heavy program, with the options that make that program light. A program
/// language passes its program to a call the gate already reads; `cmake` is heavy by its argument, not by its name.
fn held_programs(lang: Lang, text: &str, progs: &[Program], doors: &[String]) -> Vec<(String, Vec<String>)> {
    if lang == Lang::Program {
        return Vec::new();
    }
    let lines = text.lines().filter(|l| !is_comment(l) && !holds_door(l, doors));
    let named = || progs.iter().filter(|p| p.arg.is_none());
    lines.flat_map(|l| named().filter_map(move |p| Some((holder_of(lang, l, p)?, p.light.clone())))).collect()
}

/// Line numbers of `text` (file `path`) that start a heavy program outside every door, or through a door asked to
/// refuse at once.
pub fn outside_door(path: &str, text: &str, progs: &[Program], doors: &[String]) -> Vec<usize> {
    if !judged(path) {
        return Vec::new();
    }
    let lang = lang(path);
    let held = held_programs(lang, text, progs, doors);
    let mut out = Vec::new();
    let mut prev_open: Option<&str> = None;
    for (n, line) in text.lines().enumerate() {
        // A byte-order mark opens some scripts (PowerShell with accents): it is not part of the first line.
        let line = line.trim_start_matches('\u{feff}');
        // ⚠️ A line CONTINUING a command (`\` `` ` `` `^`) is never a comment: `  --no-wait …` read as a Lua `--` comment
        // hid an option of the line above (2026-12-13, test a_door_asked_to_refuse_at_once_is_red).
        if prev_open.is_none() && is_comment(line) {
            continue;
        }
        let through_door = holds_door(line, doors) || prev_open.is_some_and(|p| holds_door(p, doors));
        let starts = |line| progs.iter().any(|p| launches_of(lang, line, p)) || held.iter().any(|(v, light)| launches_held(lang, line, v, light));
        if !through_door && starts(line) {
            out.push(n + 1);
        }
        // A door asked to REFUSE AT ONCE instead of waiting (2026-12-13: the bench VM was refused while a build held
        // the room for a minute). The door waits, and refuses by itself only what can never fit the machine.
        if through_door && refuses_at_once(path, line) && out.last() != Some(&(n + 1)) {
            out.push(n + 1);
        }
        let t = line.trim_end();
        prev_open = if t.ends_with('\\') || t.ends_with('`') || t.ends_with('^') { Some(line) } else { None };
    }
    out
}

/// The gate on one file with the compiled list.
pub fn findings(path: &str, text: &str) -> Vec<usize> {
    match parse(LIST) {
        Ok((p, d)) => outside_door(path, text, &p, &d),
        Err(_) => vec![0],
    }
}

/// Script files a typed command runs outside every door (`sh x.sh`, `powershell -File x.ps1`, `& .\x.ps1`,
/// `./x.sh`): every word with a judged script extension, quotes and a trailing `;` removed. The caller reads them
/// (one level). A script started THROUGH a door in its own simple command is counted whole by that door, so it is
/// not named (2027-01-01: `admit run ... -- bash build.sh`, the very form the refusal asks for, was refused).
/// WARNING: a door covers its own simple command only, never the one after `;` `|` `&` `(` or a new line.
pub fn scripts_named(command: &str) -> Vec<String> {
    const SCRIPTS: [&str; 6] = ["sh", "bash", "ps1", "psm1", "bat", "cmd"];
    let doors = parse(LIST).map(|(_, d)| d).unwrap_or_default();
    let joined = command.replace("\\\n", " ").replace("`\n", " ");
    let mut named = Vec::new();
    for simple in joined.split(['\n', ';', '|', '&', '(', '`']) {
        let mut before = String::new();
        for word in simple.split_whitespace() {
            let w = word.trim_matches(|c| c == '"' || c == '\'' || c == ')');
            let script = w.rsplit_once('.').is_some_and(|(s, e)| !s.is_empty() && SCRIPTS.contains(&e.to_ascii_lowercase().as_str()));
            if script && !holds_door(&before, &doors) {
                named.push(w.to_string());
            }
            before.push_str(word);
            before.push(' ');
        }
    }
    named
}

/// The refusal of a command an agent is about to run (CONTRACT C24): a heavy program launched outside a
/// door in the command itself (`powershell` = the PowerShell tool, else a POSIX shell) or in one of the
/// `scripts` it runs (path, text). `None` = it may run.
/// WARNING: the SAME list and the SAME matcher as the repository gate: a program added to heavy.txt is
/// refused at the keyboard and in every repository at once. Never a second list here.
pub fn command_refusal(command: &str, powershell: bool, scripts: &[(String, String)]) -> Option<String> {
    let typed = if powershell { "command.ps1" } else { "command.sh" };
    let mut found: Vec<String> = findings(typed, command).iter().map(|_| "the command itself".to_string()).collect();
    for (path, text) in scripts {
        for n in findings(path, text) {
            found.push(format!("{path}:{n}"));
        }
    }
    found.dedup();
    (!found.is_empty()).then(|| {
        format!(
            "REFUSED: a heavy program would start outside the machine's memory door ({}). On a machine without swap an \
             uncounted job freezes it. Start it through the door: `admit run --name <name> --max <MB> [--beside <MB>] -- <program>`, \
             `forge`, or the repository's own door (lancer_par_porte, Get-LancementPorte). Programs and doors: assay-gates heavy.txt.",
            found.join(", ")
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bad(path: &str, text: &str) -> Vec<usize> {
        findings(path, text)
    }

    #[test]
    fn a_typed_command_or_a_script_it_runs_is_refused_outside_the_door() {
        // In the command itself, POSIX and PowerShell.
        assert!(command_refusal("cd x && llama-server -m m.gguf", false, &[]).is_some());
        assert!(command_refusal("Start-Process llama-server.exe -ArgumentList $a", true, &[]).is_some());
        // Through the door: allowed.
        assert!(command_refusal("admit run --name t --max 9000 -- llama-server -m m.gguf", false, &[]).is_none());
        assert!(command_refusal("forge build --tests -q", false, &[]).is_none());
        // A mention is not a launch.
        assert!(command_refusal("grep -n llama-server notes.txt", false, &[]).is_none());
        // In a script the command runs (07/12/2026: the fake PC installer started by a job script, PC frozen).
        assert_eq!(scripts_named("powershell -NoProfile -File /opt/x/installer-linux.ps1 -Oui m; sh tests/a.sh"), vec!["/opt/x/installer-linux.ps1", "tests/a.sh"]);
        let job = ("job.ps1".to_string(), "& powershell -NoProfile -File $Tools\\installer-linux.ps1 -Disque 4\n".to_string());
        let why = command_refusal("powershell -File lancer-job.ps1", false, &[job]).unwrap();
        assert!(why.contains("job.ps1:1"), "{why}");
        let door = ("e.ps1".to_string(), "& $admit run --name f --max 1024 --beside 16384 -- powershell.exe -File \"$PSScriptRoot\\installer-linux.ps1\" @Reste\n".to_string());
        assert!(command_refusal("powershell -File e.ps1 -Installer", false, &[door]).is_none());
        // A PowerShell string holding a launch (a test fixture) is text; the token's own quote still launches.
        assert!(bad("t.ps1", "'Write-Output x; & powershell -File $d\\installer-linux.ps1' | Out-File j.ps1").is_empty());
        assert_eq!(bad("t.ps1", "& \"$Bin\\llama-server.exe\" -m x"), vec![1]);
    }

    #[test]
    fn a_script_started_through_a_door_is_counted_by_that_door() {
        // Started through a door: that door counts the whole script. It covers its own simple command, and only what
        // comes after it.
        assert!(scripts_named("cd x && admit run --name b --max 6400 -- bash tools/build.sh all > b.log 2>&1").is_empty());
        assert!(scripts_named("admit run --name b \\\n  -- bash build.sh").is_empty());
        assert!(scripts_named("admit run --name b `\n  -- powershell -File build.ps1").is_empty());
        for after in ["; bash y.sh", " && bash y.sh", " | bash y.sh", "\nbash y.sh", " $(bash y.sh)", " `bash y.sh`"] {
            assert_eq!(scripts_named(&format!("admit run --name b -- true{after}")), vec!["y.sh"], "{after}");
        }
        assert_eq!(scripts_named("bash y.sh admit run"), vec!["y.sh"]);
    }

    #[test]
    fn the_compiled_list_parses_and_typos_are_refused() {
        let (p, d) = parse(LIST).unwrap();
        assert!(p.iter().any(|p| p.name == "qemu-system-" && p.prefix));
        assert!(p.iter().any(|p| p.name == "cmake" && p.arg.as_deref() == Some("--build")));
        assert!(d.iter().any(|d| d == "lancer_par_porte"));
        assert!(parse("programm x\ndoor y").is_err());
        assert!(parse("program\ndoor y").is_err());
        assert!(parse("door y").is_err());
    }

    #[test]
    fn launches_outside_a_door_are_red() {
        assert_eq!(bad("a.sh", "qemu-system-x86_64 -m 2G disk.img"), vec![1]);
        assert_eq!(bad("a.sh", "x=1; /usr/bin/qemu-system-aarch64 -m 2G"), vec![1]);
        assert_eq!(bad("a.sh", "sudo env A=1 llama-server -m x.gguf"), vec![1]);
        assert_eq!(bad("a.ps1", "& \"$Bin\\sd-cli.exe\" -m x"), vec![1]);
        assert_eq!(bad("a.ps1", "Start-Process -FilePath llama-server.exe -ArgumentList $a"), vec![1]);
        assert_eq!(bad("a.rs", "let c = Command::new(\"sd-server\");"), vec![1]);
        assert_eq!(bad("a.py", "subprocess.Popen([\"ollama\", \"serve\"])"), vec![1]);
        assert_eq!(bad("a.ps1", "cmake --build build-vulkan --config Release"), vec![1]);
        assert_eq!(bad("b.sh", "ok\nfoo && makepkg -s"), vec![2]);
    }

    /// 2026-12-23: eight bench scripts started a model server through `$Bin`, none was refused.
    #[test]
    fn a_heavy_program_kept_in_a_variable_is_red_where_it_starts() {
        let ps = "param([int]$Port = 8090, [string]$Bin = 'b\\llama-server.exe')\n$p = Start-Process -FilePath $bin -ArgumentList $a\n";
        assert_eq!(bad("a.ps1", ps), vec![2]);
        assert_eq!(bad("a.ps1", "$x = Join-Path $d 'sd-cli.exe'\n& \"$x\" -m y"), vec![2]);
        assert_eq!(bad("a.ps1", "$x = \"$d\\sd-cli.exe\"; $n = 1\n$r = & ${x} -m y"), vec![2]);
        assert_eq!(bad("a.sh", "bin=/usr/bin/llama-server\n\"$bin\" -m y"), vec![2]);
        assert_eq!(bad("a.sh", "bin=${LLAMA:-llama-server}\nexec ${bin} -m y"), vec![2]);
        assert_eq!(bad("a.sh", "q=qemu-system-x86_64; n=1\nsudo $q -m 2G"), vec![2]);
        // The door on the starting line, another variable, a value or a text that only names it: quiet.
        assert!(bad("a.ps1", "$Bin = 'x\\llama-server.exe'\n$l = Get-LancementPorte 'texte' 9 $Bin $a\nStart-Process $l.Exe $l.Arguments").is_empty());
        assert!(bad("a.ps1", "$l = Get-LancementPorte 'texte' 9 'llama-server.exe'\nStart-Process $l").is_empty());
        assert!(bad("a.sh", "bin=llama-server\nadmit run --max 9 -- \"$bin\" -m y").is_empty());
        assert!(bad("a.ps1", "$Bin = 'x\\llama-server.exe'\n& $Binary -m y\n& $Bin\\tool.exe\n$Bin\nif (Test-Path $Bin) { 'a & $Bin' }").is_empty());
        assert!(bad("a.sh", "bin=llama-server\n[ -x \"$bin\" ] || echo \"$bin absent\"\n$binary -m y\n$BIN -m y").is_empty());
        assert!(bad("a.ps1", "$log = 'llama-server.log'\n& $log").is_empty(), "a file named after the program");
        assert!(bad("a.ps1", "$n = 'my.llama-server'\n& $n").is_empty(), "another program");
        assert!(bad("a.sh", "[ \"$bin\" = llama-server ] && x\n$bin -m y").is_empty(), "a comparison gives no value");
        assert!(bad("a.sh", "c=cmake\n$c --build x").is_empty(), "heavy by its argument, declared unseen through a variable");
        assert!(bad("a.sh", "# bin=llama-server\n$bin -m y").is_empty());
        // The answer of a command that READS the name is no program; one that answers its path still is.
        assert!(bad("a.sh", "x=$(count_lines llama-server)\n$x -m y").is_empty(), "a reader's answer");
        assert_eq!(bad("a.sh", "x=$(command -v llama-server)\n$x -m y"), vec![2]);
        assert_eq!(bad("a.sh", "x=$(cat y)/llama-server\n$x -m y"), vec![2], "the name stands after the answer");
        assert_eq!(bad("a.sh", "x=\"$(which llama-server)\"\n\"$x\" -m y"), vec![2]);
    }

    /// 2026-12-23: `qemu-system-x86_64 --version` was refused as if it started a machine.
    #[test]
    fn a_heavy_program_asked_a_question_is_light() {
        for ask in ["qemu-system-x86_64 --version", "llama-cli --list-devices 2>&1", "x=\"$(llama-server --help)\""] {
            assert!(bad("a.sh", ask).is_empty(), "{ask}");
        }
        assert!(bad("a.ps1", "$c = 'llama-cli.exe'\n$t = & $c --list-devices").is_empty());
        assert_eq!(bad("a.sh", "llama-server -m x; y --version"), vec![1], "the option of the NEXT command");
        assert_eq!(bad("a.sh", "llama-server -m x --versions"), vec![1], "another option");
    }

    /// 2026-12-13: the bench VM asked the door with --no-wait and was refused while a build held the room.
    #[test]
    fn a_door_asked_to_refuse_at_once_is_red() {
        assert_eq!(bad("a.sh", "\"$porte\" run --name x --max 9 --no-wait -- z"), vec![1]);
        assert!(bad("a.rs", "assert!(bad(\"a.rs\", \"admit::run(&Request { wait: false })\"));").is_empty(), "a sample in a string");
        assert_eq!(bad("a.sh", "admit run --name x \\\n  --max 9 --no-wait -- qemu-system-x86_64"), vec![2]);
        assert_eq!(bad("a.sh", "admit run --name x --max 9 \\\n  --no-wait -- qemu-system-x86_64"), vec![2], "an option opening a continued line");
        assert_eq!(bad("a.rs", "let r = admit::run(&Request { wait: false, ..q }, p, |_| ());"), vec![1]);
        assert!(bad("a.sh", "admit run --name x --max 9 -- z").is_empty(), "waiting is the rule");
        assert!(bad("a.sh", "# admit run --no-wait (said in a comment)").is_empty());
        assert!(bad("a.sh", "grep -- --no-wait notes.txt").is_empty(), "no door on the line");
    }

    /// 2026-12-13: arch-config guard 98 searches the door line for --no-wait and names it in its red message.
    #[test]
    fn a_refusing_option_counts_only_outside_quotes() {
        let guard = "echo \"$_f\" | grep -q -- '--no-wait' && echo \"lancer_par_porte: --no-wait (refused at once)\"";
        assert!(bad("a.sh", guard).is_empty(), "a guard that searches for the option and names it");
        assert_eq!(bad("a.sh", "lancer_par_porte u \"n\" 9 --no-wait 'q'"), vec![1], "quotes elsewhere on the line");
    }

    #[test]
    fn doors_mentions_and_prose_stay_quiet() {
        assert!(bad("a.sh", "lancer_par_porte vm \"bench VM\" 2600 qemu-system-x86_64 -m 2G").is_empty());
        assert!(bad("a.sh", "lancer_par_porte vm \"x\" 2600 \\\n  qemu-system-x86_64 -m 2G").is_empty());
        assert!(bad("a.sh", "admit run --max 900 -- llama-server -m x").is_empty());
        assert!(bad("a.ps1", "Get-Process llama-server -ErrorAction SilentlyContinue").is_empty());
        assert!(bad("a.sh", "pgrep -f qemu-system-x86_64").is_empty());
        assert!(bad("a.sh", "echo \"journal: llama-server.log\"").is_empty());
        assert!(bad("a.sh", "# qemu-system-x86_64 -m 2G").is_empty());
        assert!(bad("a.ps1", "cmake -B build -G Ninja").is_empty(), "configure is not the heavy build");
        assert!(bad("a.md", "qemu-system-x86_64 -m 2G").is_empty(), "prose is never judged");
        assert!(bad("a.sh", "my-llama-server --x").is_empty(), "another program");
        assert!(bad("a.ps1", "$exe=\"sd-cli.exe\"").is_empty(), "a name assigned is not a launch");
        assert!(bad("a.ps1", "$p = Join-Path $Bin 'llama-server.exe'").is_empty());
        // Measured on the fleet (07/12/2026): lists, a ValidateSet, a regex, a path test, a BOM before a comment.
        assert!(bad("a.rs", "    \"sd-server\",").is_empty(), "a name in a Rust list");
        assert!(bad("a.rs", "&& rife.join(\"rife-ncnn-vulkan.exe\").is_file()").is_empty());
        assert!(bad("a.ps1", "$script:M = @('sd-server', 'sd-cli', 'llama-server')").is_empty());
        assert!(bad("a.ps1", "function Get-B([ValidateSet('sd-cli', 'sd-server')][string]$Nom) {").is_empty());
        assert!(bad("a.ps1", "if ($txt -match 'generer-|sd-cli|sd-server') { }").is_empty());
        assert!(bad("a.ps1", "\u{feff}# Juge : sd-server.exe").is_empty(), "a byte-order mark then a comment");
        // ... while a quoted program after the call operator still runs.
        assert_eq!(bad("a.ps1", "if ($n) { & \"$rife\\rife-ncnn-vulkan.exe\" -i a }"), vec![1]);
        assert_eq!(bad("a.sh", "cmd=\"cd $M && makepkg -f\""), vec![1], "a shell command kept in a string runs later");
    }
}
