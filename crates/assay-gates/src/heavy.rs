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
}

/// (programs, doors) of a list; an unknown line kind is refused BY NAME (a typo would silently drop a program).
pub fn parse(list: &str) -> Result<(Vec<Program>, Vec<String>), String> {
    let (mut progs, mut doors) = (Vec::new(), Vec::new());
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
                progs.push(Program { name: first.trim_end_matches('*').to_string(), prefix, arg });
            }
            "door" => doors.push(rest.to_string()),
            _ => return Err(format!("heavy.txt:{}: unknown kind `{kind}` (program or door)", n + 1)),
        }
    }
    if progs.is_empty() || doors.is_empty() {
        return Err("heavy.txt: no program or no door".into());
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
const LAUNCH_WORDS: [&str; 9] = ["exec", "sudo", "nohup", "time", "nice", "ionice", "Start-Process", "-FilePath", "Start-Detache"];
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
        if launched_in(lang, &line[..i]) {
            return true;
        }
    }
    false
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

/// Line numbers of `text` (file `path`) that start a heavy program outside every door.
pub fn outside_door(path: &str, text: &str, progs: &[Program], doors: &[String]) -> Vec<usize> {
    if !judged(path) {
        return Vec::new();
    }
    let lang = lang(path);
    let mut out = Vec::new();
    let mut prev_open: Option<&str> = None;
    for (n, line) in text.lines().enumerate() {
        // A byte-order mark opens some scripts (PowerShell with accents): it is not part of the first line.
        let line = line.trim_start_matches('\u{feff}');
        if is_comment(line) {
            continue;
        }
        let through_door = holds_door(line, doors) || prev_open.is_some_and(|p| holds_door(p, doors));
        if !through_door && progs.iter().any(|p| launches_of(lang, line, p)) {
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

#[cfg(test)]
mod tests {
    use super::*;

    fn bad(path: &str, text: &str) -> Vec<usize> {
        findings(path, text)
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
