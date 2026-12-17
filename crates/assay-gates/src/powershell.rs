//! POWERSHELL gates (ps1, psm1): two traps of Windows PowerShell 5.1 that fail without a word at the line that
//! causes them, then show far away.
//! - PS-EXIT-CODE: `$p = Start-Process ... -PassThru` WITHOUT `-Wait` gives a process object whose `ExitCode`
//!   comes back EMPTY once the process has exited, unless its `Handle` was read while it ran. `$null -eq 0` is false:
//!   a launcher judging `$p.ExitCode -eq 0` calls every success a failure (measured: a polling `WaitForExit(2000)`
//!   loop, then `ExitCode` empty; one `$null = $p.Handle` right after the launch, then 0). Judged per VARIABLE.
//! - PS-PARAM-SHADOW: PowerShell names ignore case, so a script-scope `$bail = "..."` IS the parameter
//!   `[switch]$Bail`: the value is converted to the parameter's type and a string into a switch is refused at run
//!   time (« cannot convert ... to SwitchParameter »), on the branch that assigns it only. A variable inside a
//!   `function` body is that function's own (a new local): never judged.
//! - PS-DRIVE-VARIABLE: `"... $name: ..."` is a variable on a DRIVE called `name`; PowerShell refuses the whole file
//!   before its first line. Write `${name}:`.
//! - PS-FUNCTION-DASHDASH: a bare `--` given to a Verb-Noun command is eaten as its end of parameters; the program
//!   it wraps never receives it. Write `'--'`.
//! WARNING: each detector is pure and proven red on a sample; prose (comments) is never judged.

/// Source files the gates read.
pub fn judged(path: &str) -> bool {
    path.rsplit_once('.').is_some_and(|(_, e)| matches!(e.to_ascii_lowercase().as_str(), "ps1" | "psm1"))
}

/// Logical lines: a line ending with a backtick continues on the next one (PowerShell's line continuation).
/// Each logical line keeps the 1-based number of its first physical line.
fn logical_lines(text: &str) -> Vec<(usize, String)> {
    let mut out: Vec<(usize, String)> = Vec::new();
    // The logical line still open (its last physical line ended with a backtick).
    let mut open: Option<(usize, String)> = None;
    for (i, line) in text.lines().enumerate() {
        let t = line.trim_end();
        let (body, cont) = match t.strip_suffix('`') {
            Some(b) => (b, true),
            None => (t, false),
        };
        let (n, mut acc) = match open.take() {
            Some((n, mut a)) => {
                a.push(' ');
                (n, a)
            }
            None => (i + 1, String::new()),
        };
        acc.push_str(body);
        if cont {
            open = Some((n, acc));
        } else {
            out.push((n, acc));
        }
    }
    out.extend(open);
    out
}

fn is_name(v: &str) -> bool {
    !v.is_empty() && v.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// The variable a line assigns from `Start-Process ... -PassThru` without `-Wait` (`$p = Start-Process ...`).
fn launch_without_wait(line: &str) -> Option<String> {
    let t = line.trim_start();
    if t.starts_with('#') {
        return None;
    }
    let lower = t.to_ascii_lowercase();
    let at = lower.find("start-process")?;
    let has = |flag: &str| lower.split_whitespace().any(|w| w == flag || w.starts_with(&format!("{flag}:")));
    if !has("-passthru") || has("-wait") {
        return None;
    }
    let left = t[..at].trim_end().strip_suffix('=')?.trim_end();
    let name = left.rsplit(|c: char| c.is_whitespace() || c == '(').next()?;
    let var = name.strip_prefix('$')?;
    is_name(var).then(|| var.to_string())
}

/// Whether `text` reads `$<var>.<member>` (case ignored, as PowerShell does).
fn reads(text: &str, var: &str, member: &str) -> bool {
    let needle = format!("${var}.{member}").to_ascii_lowercase();
    let lower = text.to_ascii_lowercase();
    lower.match_indices(&needle).any(|(i, _)| !lower[i + needle.len()..].starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_'))
}

/// PS-EXIT-CODE: line numbers (1-based) of every launch whose exit code is read without its handle held.
pub fn exit_code_findings(path: &str, text: &str) -> Vec<usize> {
    if !judged(path) {
        return Vec::new();
    }
    let lines = logical_lines(text);
    let mut out = Vec::new();
    for (i, (n, line)) in lines.iter().enumerate() {
        let Some(v) = launch_without_wait(line) else { continue };
        // The variable names THIS launch until it is assigned again (`$p = Resolve-... $p` hands back another
        // object, judged where it is made): only the lines up to that reassignment read this launch.
        let assigns = |l: &str| {
            let lower = code_only(l).to_ascii_lowercase();
            let needle = format!("${}", v.to_ascii_lowercase());
            lower.trim_start().strip_prefix(&needle).is_some_and(|r| {
                let r = r.trim_start();
                r.starts_with('=') && !r.starts_with("==")
            })
        };
        let window: String = lines[i + 1..].iter().take_while(|(_, l)| !assigns(l)).map(|(_, l)| format!("{l}\n")).collect();
        if reads(&window, &v, "ExitCode") && !reads(&window, &v, "Handle") {
            out.push(*n);
        }
    }
    out
}

/// The code of a line without its comment and its quoted strings (both blanked), so braces and `$x =` inside
/// them count for nothing.
fn code_only(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut quote: Option<char> = None;
    for c in line.chars() {
        match quote {
            Some(q) if c == q => {
                quote = None;
                out.push(' ');
            }
            Some(_) => out.push(' '),
            None if c == '\'' || c == '"' => {
                quote = Some(c);
                out.push(' ');
            }
            None if c == '#' => break,
            None => out.push(c),
        }
    }
    out
}

/// The names (lowercase) of the `[switch]` parameters of the SCRIPT's `param(...)` block: the first `param(` met
/// at brace depth 0 (a function's own block is deeper or after `function`).
fn script_switches(text: &str) -> Vec<String> {
    let mut depth = 0i32;
    let mut block = String::new();
    let mut inside = 0i32;
    for line in text.lines() {
        let code = code_only(line);
        if inside == 0 {
            let lower = code.to_ascii_lowercase();
            let t = lower.trim_start();
            if depth == 0 && (t.starts_with("param(") || t.starts_with("param (")) {
                inside = 1;
                let start = lower.find('(').unwrap_or(0) + 1;
                block.push_str(&code[start..]);
                inside += code[start..].matches('(').count() as i32 - code[start..].matches(')').count() as i32;
                if inside <= 0 {
                    break;
                }
                continue;
            }
            depth += code.matches('{').count() as i32 - code.matches('}').count() as i32;
        } else {
            block.push(' ');
            block.push_str(&code);
            inside += code.matches('(').count() as i32 - code.matches(')').count() as i32;
            if inside <= 0 {
                break;
            }
        }
    }
    let lower = block.to_ascii_lowercase();
    let mut out = Vec::new();
    for (i, _) in lower.match_indices("[switch]") {
        let rest = lower[i + 8..].trim_start();
        if let Some(v) = rest.strip_prefix('$') {
            let name: String = v.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
            if is_name(&name) {
                out.push(name);
            }
        }
    }
    out
}

/// PS-PARAM-SHADOW: line numbers (1-based) where the script scope assigns to one of its `[switch]` parameters
/// (`$name = `, `$name += `), outside every `function` body.
pub fn param_shadow_findings(path: &str, text: &str) -> Vec<usize> {
    if !judged(path) {
        return Vec::new();
    }
    let switches = script_switches(text);
    if switches.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    // Brace depth at which each open function body started; a line inside one is that function's scope.
    let mut functions: Vec<i32> = Vec::new();
    let mut depth = 0i32;
    let mut in_param = false;
    for (n, line) in text.lines().enumerate() {
        let code = code_only(line);
        let lower = code.to_ascii_lowercase();
        let t = lower.trim_start();
        if !in_param && functions.is_empty() && depth == 0 && (t.starts_with("param(") || t.starts_with("param (")) {
            in_param = !code.contains(')') || code.matches('(').count() > code.matches(')').count();
            continue;
        }
        if in_param {
            in_param = !code.contains(')');
            continue;
        }
        if t.starts_with("function ") || t.starts_with("filter ") {
            functions.push(depth);
        }
        if functions.is_empty() {
            for s in &switches {
                let needle = format!("${s}");
                let hit = lower.match_indices(&needle).any(|(i, _)| {
                    let after = &lower[i + needle.len()..];
                    let boundary = !after.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_' || c == ':' || c == '.');
                    let rest = after.trim_start();
                    let value = rest.strip_prefix('=').filter(|v| !v.starts_with('=')).map(str::trim_start);
                    // A boolean converts to a switch: `$true`, `$false`, `[switch]...`, `[bool]...` are legal.
                    let boolean = |v: &str| ["$true", "$false", "[switch]", "[bool]"].iter().any(|b| v.starts_with(b));
                    boundary && (rest.starts_with("+=") || value.is_some_and(|v| !boolean(v)))
                });
                if hit {
                    out.push(n + 1);
                    break;
                }
            }
        }
        depth += code.matches('{').count() as i32 - code.matches('}').count() as i32;
        while functions.last().is_some_and(|d| depth <= *d && code.contains('}')) {
            functions.pop();
        }
    }
    out
}

/// The lines PowerShell parses as code: here-string bodies (`@"`...`"@`, `@'`...`'@`) are left out (declared: not
/// judged), each kept line is paired with its 1-based number.
fn code_lines(text: &str) -> Vec<(usize, &str)> {
    let mut out = Vec::new();
    let mut here: Option<&str> = None;
    for (i, line) in text.lines().enumerate() {
        let t = line.trim();
        if let Some(close) = here {
            if t.starts_with(close) {
                here = None;
            }
            continue;
        }
        if t.ends_with("@\"") {
            here = Some("\"@");
        } else if t.ends_with("@'") {
            here = Some("'@");
        }
        out.push((i + 1, line));
    }
    out
}

/// A line with its comment cut and its SINGLE-quoted strings and backtick-escaped characters blanked: what is left
/// is code and DOUBLE-quoted text, both of which PowerShell expands (`$x` is read in both).
fn expanded(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let (mut single, mut double, mut escaped) = (false, false, false);
    for c in line.chars() {
        if escaped {
            escaped = false;
            out.push(' ');
            continue;
        }
        match c {
            '\'' if !double => {
                single = !single;
                out.push(' ');
            }
            _ if single => out.push(' '),
            '`' => {
                escaped = true;
                out.push(' ');
            }
            '"' => {
                double = !double;
                out.push(c);
            }
            '#' if !double => break,
            _ => out.push(c),
        }
    }
    out
}

/// PS-DRIVE-VARIABLE: line numbers (1-based) where `$name:` is followed by anything but a name character, in code or
/// in a double-quoted string. PowerShell reads it as a variable on a DRIVE called `name`
/// (InvalidVariableReferenceWithDrive) and refuses the WHOLE file before its first line (paid: an installer dead
/// since its messages were translated, « $TailleGo: »). Valid forms stay green: a scope or drive followed by a name
/// (`$env:PATH`, `$script:x`), `${name}:`, a static member (`[x]::y`), anything in single quotes or escaped.
pub fn drive_variable_findings(path: &str, text: &str) -> Vec<usize> {
    if !judged(path) {
        return Vec::new();
    }
    let name_char = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let mut out = Vec::new();
    for (n, line) in code_lines(text) {
        let e = expanded(line);
        let hit = e.match_indices('$').any(|(i, _)| {
            let rest = &e[i + 1..];
            let name_len = rest.find(|c: char| !name_char(c)).unwrap_or(rest.len());
            let first_ok = rest.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_');
            let after = &rest[name_len..];
            first_ok && after.starts_with(':') && !after[1..].starts_with(|c: char| name_char(c) || c == ':')
        });
        if hit {
            out.push(n);
        }
    }
    out
}

/// Whether a word is a PowerShell command name of the Verb-Noun form (`Invoke-Natif`, `Write-Output`): a function,
/// a cmdlet or a script's function, never a program (`wsl.exe`) nor a path.
fn verb_noun(word: &str) -> bool {
    let Some((verb, noun)) = word.split_once('-') else { return false };
    let part = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    verb.chars().next().is_some_and(|c| c.is_ascii_alphabetic()) && verb.chars().all(|c| c.is_ascii_alphabetic()) && part(noun)
}

/// PS-FUNCTION-DASHDASH: line numbers (1-based) where a bare `--` is given to a Verb-Noun command. PowerShell eats it
/// as the end of THAT command's parameters, so the program the function wraps never receives it (paid: a native
/// launcher handed `admit run ... -- wsl.exe ...`, admit got `wsl.exe` as an option, « unknown option »). Write
/// `'--'`. A bare `--` given to a PROGRAM (`wsl.exe -- sh`) is passed through: green. Not seen: a command called
/// through a variable (`& $f -- x`), here-string bodies.
pub fn function_dashdash_findings(path: &str, text: &str) -> Vec<usize> {
    if !judged(path) {
        return Vec::new();
    }
    let kept: Vec<usize> = code_lines(text).into_iter().map(|(n, _)| n).collect();
    let mut out = Vec::new();
    for (n, line) in logical_lines(text) {
        if !kept.contains(&n) {
            continue;
        }
        let code = code_only(&line);
        let hit = code.split(['|', ';', '{', '}']).any(|statement| {
            let words: Vec<&str> = statement.split_whitespace().collect();
            // The command word: after an assignment (`$r = Cmd ...`) and a call operator (`& Cmd`, `. Cmd`).
            let mut k = 0;
            if words.len() > 1 && words[0].starts_with('$') && words[1] == "=" {
                k = 2;
            }
            if words.get(k).is_some_and(|w| *w == "&" || *w == ".") {
                k += 1;
            }
            words.get(k).is_some_and(|w| verb_noun(w.trim_start_matches('('))) && words[k + 1..].contains(&"--")
        });
        if hit {
            out.push(n);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_exit_code_read_without_the_handle_is_red() {
        let bad = "$p = Start-Process powershell.exe -ArgumentList 'a' -NoNewWindow -PassThru\nwhile (-not $p.WaitForExit(2000)) { }\n$code = $p.ExitCode\n";
        assert_eq!(exit_code_findings("x.ps1", bad), vec![1]);
        let held = bad.replace("while", "$null = $p.Handle\nwhile");
        assert!(exit_code_findings("x.ps1", &held).is_empty(), "the handle held: green");
        let waited = bad.replace("-PassThru", "-PassThru -Wait");
        assert!(exit_code_findings("x.ps1", &waited).is_empty(), "-Wait sets the exit code: green");
        assert!(exit_code_findings("x.ps1", &bad.replace("$p.ExitCode", "0")).is_empty(), "exit code never read: green");
        assert!(exit_code_findings("x.sh", bad).is_empty(), "only PowerShell is judged");
    }

    #[test]
    fn continued_lines_and_other_variables_are_judged() {
        let cont = "$x = 1\n$proc = Start-Process cmd.exe -ArgumentList '/c' `\n    -NoNewWindow -PassThru -RedirectStandardOutput o.txt\n$proc.WaitForExit()\nif ($proc.exitcode -ne 0) { }\n";
        assert_eq!(exit_code_findings("y.ps1", cont), vec![2], "a backtick continuation is one launch, case ignored");
        let other = format!("{cont}$q = Start-Process a -PassThru\n$null = $q.Handle\n$q.ExitCode\n");
        assert_eq!(exit_code_findings("y.ps1", &other), vec![2], "another variable's handle never excuses this one");
        assert!(exit_code_findings("y.ps1", "# $p = Start-Process a -PassThru\n$p.ExitCode\n").is_empty(), "a comment launches nothing");
        assert!(exit_code_findings("y.ps1", "$pp = Start-Process a -PassThru\n$pp.ExitCodeText\n").is_empty(), "another member is not ExitCode");
        let handed = "$p = Start-Process a -PassThru\n$p = Resolve-Porte $p\n$p.ExitCode\n";
        assert!(exit_code_findings("z.ps1", handed).is_empty(), "reassigned: another object, judged where it is made");
        let before = "$p = Start-Process a -PassThru\n$p.ExitCode\n$p = Resolve-Porte $p\n";
        assert_eq!(exit_code_findings("z.ps1", before), vec![1], "a read BEFORE the reassignment is this launch's");
    }

    #[test]
    fn a_script_scope_assignment_to_a_switch_parameter_is_red() {
        let script = "# head\nparam([switch]$Creer, [switch]$Bail, [string]$Fichier = 'x',\n      [int]$N = 1)\nif ($Creer) {\n    $bail = \"$Fichier.bail\"\n    Remove-Item $bail\n}\n";
        assert_eq!(param_shadow_findings("e.ps1", script), vec![5], "the paid case: $bail IS [switch]$Bail");
        let renamed = script.replace("$bail = ", "$fichierBail = ");
        assert!(param_shadow_findings("e.ps1", &renamed).is_empty(), "renamed: green");
        assert!(param_shadow_findings("e.ps1", &script.replace("[switch]$Bail", "[string]$Bail")).is_empty(), "a string parameter takes a string");
        assert!(param_shadow_findings("e.sh", script).is_empty(), "only PowerShell is judged");
    }

    #[test]
    fn functions_comparisons_and_strings_are_not_assignments() {
        let head = "param([switch]$Bail)\n";
        let func = format!("{head}function Stop-Bail {{\n    $bail = 'x'\n    if ($true) {{ $bail = 'y' }}\n}}\n$bail = 1\n");
        assert_eq!(param_shadow_findings("f.ps1", &func), vec![6], "inside a function: its own local; after it: the parameter");
        let compare = format!("{head}if ($bail -eq $true) {{ }}\n\"$bail = text\"\n# $bail = old\n$bailFile = 'z'\n$bail.IsPresent\n");
        assert!(param_shadow_findings("f.ps1", &compare).is_empty(), "comparison, string, comment, longer name, member");
        assert_eq!(param_shadow_findings("f.ps1", &format!("{head}$Bail += 1\n")), vec![2], "+= assigns too");
        let booleans = format!("{head}$Bail = $true\n$bail = [switch]$false\n$BAIL = [bool]1\n$bail = Get-Content x\n");
        assert_eq!(param_shadow_findings("f.ps1", &booleans), vec![5], "a boolean converts to a switch; anything else is red");
        assert!(param_shadow_findings("f.ps1", "function A {\n param([switch]$Bail)\n $bail = 2\n}\n").is_empty(), "a function's own param block is not the script's");
    }

    #[test]
    fn a_name_followed_by_a_colon_is_a_drive_variable() {
        let bad = "param([int]$TailleGo = 1)\nWrite-Output \"size $TailleGo: too small\"\nWrite-Host $l: x\n";
        assert_eq!(drive_variable_findings("i.ps1", bad), vec![2, 3], "in a double-quoted string and in code");
        let valid = "Write-Output \"${TailleGo}: ok $($l): ok $env:PATH $script:x [IO.Path]::Combine(1, 2)\"\n'$x: literal'\n\"`$x: escaped\"\n# $x: comment\n";
        assert!(drive_variable_findings("i.ps1", valid).is_empty(), "braces, subexpression, scope, drive, static member, single quotes, escape, comment");
        assert!(drive_variable_findings("i.ps1", "$h = @'\n$x: in a here-string\n'@\n").is_empty(), "here-string bodies are not judged (declared)");
        assert!(drive_variable_findings("i.sh", bad).is_empty(), "only PowerShell is judged");
        assert!(drive_variable_findings("i.ps1", "\"it's $x: here\"\n").len() == 1, "a single quote inside double quotes is text");
    }

    #[test]
    fn a_bare_dashdash_given_to_a_function_is_red() {
        let bad = "Invoke-Natif $admit run --name x -- wsl.exe -d a\n$r = Invoke-Natif a -- b\n& Invoke-Natif a `\n  -- b\n";
        assert_eq!(function_dashdash_findings("n.ps1", bad), vec![1, 2, 3], "plain, assigned, called and continued");
        let good = "Invoke-Natif $admit run '--' wsl.exe -d a\nwsl.exe -d a -- sh -c x\n& $exe run -- b\nInvoke-Natif a # -- b\nWrite-Output \"a -- b\"\n";
        assert!(function_dashdash_findings("n.ps1", good).is_empty(), "quoted, a program, a variable call, comment, string");
        assert_eq!(function_dashdash_findings("n.ps1", "Get-Item x | Invoke-Natif a -- b\nwsl.exe x; Start-It -- y\n"), vec![1, 2], "each statement of a pipeline or a line");
        assert!(function_dashdash_findings("n.ps1", "$s = @\"\nInvoke-Natif a -- b\n\"@\n").is_empty(), "here-string bodies are not judged (declared)");
        assert!(function_dashdash_findings("n.sh", bad).is_empty(), "only PowerShell is judged");
    }
}
