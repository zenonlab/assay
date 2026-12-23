//! TLA+ models of a project's concurrent protocols, checked by TLC (CONTRACT C37). Pure decisions only: what a
//! model's header declares, what a TLC run means, which anchors and files are missing. The run itself is `assay model`.
//!
//! A model `<dir>/<Name>.tla` declares, on comment lines of its own text:
//! - `\* counter-examples: A B`: each a configuration `<dir>/A.cfg` (checked against `<Name>.tla`, or against
//!   `<dir>/A.tla` when that module exists) that removes one rule of today and MUST FAIL BY A VIOLATION. At least one:
//!   a model no negative check has seen red proves nothing (a model written by a machine can be vacuous).
//! - `\* anchored-by: <file> <test>`: a test of the code that pins the model to it (the code still takes the locks the
//!   model assumes). The file must exist and name the test as a whole word. At least one.
//! - `\* covers: <path>...`: the code the model speaks for (a folder ends with `/`). A bench step reruns the model
//!   when it changes (`select covers`); the shared gate `concurrency-model` refuses a lock taken in code no model covers.
//! - `\* seconds: N` (optional): the limit of ONE TLC run (default `DEFAULT_SECONDS`).
//! - `\* also-green: A B` (optional): more configurations that MUST pass (another size, another setting of today).
//! - A counter-example written `A=Inv` must fail by violating `Inv` ITSELF: a red on another invariant means the model
//!   drifted (BROKEN). TLC names a violated invariant but not a violated temporal property: that one is attributed only
//!   when the configuration declares exactly one property, never guessed out of the trace.
//!
//! WARNING: a counter-example that PASSES is BLIND (the model cannot see the bug it was written for) and one that fails
//! for another reason than a violation (syntax, missing constant) is BROKEN: both are red, never « failed as it must ».

/// What a model's header declares.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Header {
    pub counter_examples: Vec<String>,
    pub anchors: Vec<(String, String)>,
    pub covers: Vec<String>,
    pub seconds: u64,
    pub also_green: Vec<String>,
    /// (counter-example, the invariant or property it must violate) for each `A=Inv`.
    pub violates: Vec<(String, String)>,
}

pub const COUNTER_TAG: &str = "\\* counter-examples:";
pub const ALSO_GREEN_TAG: &str = "\\* also-green:";
pub const ANCHOR_TAG: &str = "\\* anchored-by:";
pub const COVERS_TAG: &str = "\\* covers:";
pub const SECONDS_TAG: &str = "\\* seconds:";
/// One TLC run is bounded: a model too big for this is said (BROKEN, over its limit), never waited on without end.
pub const DEFAULT_SECONDS: u64 = 600;

fn words_after<'a>(text: &'a str, tag: &'a str) -> impl Iterator<Item = (usize, Vec<&'a str>)> + 'a {
    text.lines().enumerate().filter_map(move |(n, l)| l.trim_start().strip_prefix(tag).map(|r| (n + 1, r.split_whitespace().collect())))
}

/// Paths a text's `\* covers:` lines name, with their line (the shared gate reads them from every tracked `.tla`).
pub fn covers_of(text: &str) -> Vec<(usize, String)> {
    words_after(text, COVERS_TAG).flat_map(|(n, w)| w.into_iter().map(move |p| (n, p.to_string()))).collect()
}

/// The well-formed anchors of a text (`file`, `test`), with their line: the shared gate judges them at every commit.
pub fn anchors_of(text: &str) -> Vec<(usize, String, String)> {
    words_after(text, ANCHOR_TAG).filter_map(|(n, w)| if let [f, t] = w[..] { Some((n, f.to_string(), t.to_string())) } else { None }).collect()
}

/// Reads the header of a model; every refusal is NAMED (a model without a negative check, an anchor or a cover is
/// refused, never run: it would be green and prove nothing).
pub fn header(text: &str) -> Result<Header, String> {
    let mut h = Header { seconds: DEFAULT_SECONDS, ..Header::default() };
    for (n, w) in words_after(text, COUNTER_TAG) {
        for c in w {
            match c.split_once('=') {
                None => h.counter_examples.push(c.to_string()),
                Some((name, inv)) if !name.is_empty() && !inv.is_empty() => {
                    h.counter_examples.push(name.to_string());
                    h.violates.push((name.to_string(), inv.to_string()));
                }
                Some(_) => return Err(format!("line {n}: `{c}`: a counter-example is `Name` or `Name=Invariant`")),
            }
        }
    }
    for (_, w) in words_after(text, ALSO_GREEN_TAG) {
        h.also_green.extend(w.into_iter().map(str::to_string));
    }
    for (n, w) in words_after(text, ANCHOR_TAG) {
        let [file, test] = w[..] else {
            return Err(format!("line {n}: `{ANCHOR_TAG} <file> <test>` (one anchor per line)"));
        };
        h.anchors.push((file.to_string(), test.to_string()));
    }
    h.covers = covers_of(text).into_iter().map(|(_, p)| p).collect();
    if let Some((n, w)) = words_after(text, SECONDS_TAG).next() {
        h.seconds = match w[..] {
            [s] => s.parse::<u64>().ok().filter(|s| *s > 0).ok_or(format!("line {n}: `{SECONDS_TAG} N`, N a whole number above 0"))?,
            _ => return Err(format!("line {n}: `{SECONDS_TAG} N`")),
        };
    }
    if h.counter_examples.is_empty() {
        return Err(format!("no `{COUNTER_TAG}`: a model no negative check has seen red proves nothing"));
    }
    if h.anchors.is_empty() {
        return Err(format!("no `{ANCHOR_TAG} <file> <test>`: nothing pins the model to the code it speaks for"));
    }
    if h.covers.is_empty() {
        return Err(format!("no `{COVERS_TAG}`: the code this model speaks for is not named"));
    }
    let mut seen = [h.counter_examples.clone(), h.also_green.clone()].concat();
    seen.sort();
    if let Some(w) = seen.windows(2).find(|w| w[0] == w[1]) {
        return Err(format!("configuration `{}` named twice", w[0]));
    }
    Ok(h)
}

/// The verdict of ONE TLC run.
#[derive(Debug, Clone, PartialEq)]
pub enum Verdict {
    /// Today's rules hold (the states line of TLC).
    Green(String),
    /// A counter-example failed by a violation, as it must (the violated line).
    FailedAsItMust(String),
    /// Today's rules are violated (the violated line).
    Red(String),
    /// Failed for another reason than a violation, or over its limit.
    Broken(String),
    /// A counter-example passed: the model cannot see the bug it was written for.
    Blind,
    /// TLC could not run at all (Java too old, the jar not a TLC): no verdict, said.
    CannotMeasure(String),
}

impl Verdict {
    /// True for the two verdicts a model wants: today green, each counter-example red by a violation.
    pub fn good(&self) -> bool {
        matches!(self, Verdict::Green(_) | Verdict::FailedAsItMust(_))
    }
}

fn first_line<'a>(out: &'a str, any: &[&str]) -> &'a str {
    out.lines().map(str::trim).find(|l| any.iter().any(|a| l.contains(a))).unwrap_or("")
}

/// What a TLC run means. `ok` = exit 0, `timed_out` = stopped at its limit, `must_fail` = a counter-example.
/// A green needs TLC's own words that the search ENDED without error, never an exit 0 alone.
pub fn verdict(out: &str, ok: bool, timed_out: bool, must_fail: bool) -> Verdict {
    const VIOLATION: [&str; 3] = ["is violated", "were violated", "Deadlock reached"];
    if out.contains("UnsupportedClassVersionError") {
        return Verdict::CannotMeasure("Java is too old for TLC (it needs Java 11 or later)".into());
    }
    if out.contains("tlc2.TLC") && (out.contains("ClassNotFoundException") || out.contains("Could not find or load main class")) {
        return Verdict::CannotMeasure("the jar holds no TLC (TLA2TOOLS must name tla2tools.jar)".into());
    }
    if timed_out {
        return Verdict::Broken("stopped at its limit (`\\* seconds:` of the model)".into());
    }
    let violated = !ok && VIOLATION.iter().any(|v| out.contains(v));
    match (must_fail, ok, violated) {
        (false, true, _) if out.contains("No error has been found") => Verdict::Green(first_line(out, &["distinct states found"]).to_string()),
        (false, true, _) => Verdict::Broken("exit 0 without TLC's « No error has been found »".into()),
        (false, false, true) => Verdict::Red(first_line(out, &VIOLATION).to_string()),
        (true, true, _) => Verdict::Blind,
        (true, false, true) => Verdict::FailedAsItMust(first_line(out, &VIOLATION).to_string()),
        (_, false, false) => Verdict::Broken(first_line(out, &["Error", "error"]).to_string()),
    }
}

/// True when `text` holds `word` as a whole identifier (letters, digits, `_` on neither side).
pub fn names_word(text: &str, word: &str) -> bool {
    let ident = |c: char| c.is_alphanumeric() || c == '_';
    !word.is_empty()
        && text.match_indices(word).any(|(i, _)| {
            text[..i].chars().next_back().is_none_or(|c| !ident(c)) && text[i + word.len()..].chars().next().is_none_or(|c| !ident(c))
        })
}

/// Each anchor that does not hold: the file cannot be read (`read` gives `None`) or does not name the test.
pub fn anchor_refusals(h: &Header, read: &dyn Fn(&str) -> Option<String>) -> Vec<String> {
    h.anchors
        .iter()
        .filter_map(|(file, test)| match read(file) {
            None => Some(format!("anchor {file}: no such file")),
            Some(t) if !names_word(&t, test) => Some(format!("anchor {file}: names no `{test}`")),
            Some(_) => None,
        })
        .collect()
}

/// One TLC run of a model: its configuration, the module it checks, whether it MUST fail, and the invariant or
/// property it must violate (`A=Inv` in the header; `None` = any violation).
#[derive(Debug, Clone, PartialEq)]
pub struct Check {
    pub config: String,
    pub module: String,
    pub must_fail: bool,
    pub wants: Option<String>,
}

/// The checks of model `name`, in order: today's rules first, then each `also-green` configuration, then each
/// counter-example (`has_module(x)` = a module `x.tla` exists beside it and is checked instead of the model).
pub fn checks(name: &str, h: &Header, has_module: &dyn Fn(&str) -> bool) -> Vec<Check> {
    let check = |c: &str, must_fail: bool| Check {
        config: c.to_string(),
        module: if c != name && has_module(c) { c.to_string() } else { name.to_string() },
        must_fail,
        wants: h.violates.iter().find(|(x, _)| x == c).map(|(_, i)| i.clone()),
    };
    std::iter::once(check(name, false))
        .chain(h.also_green.iter().map(|c| check(c, false)))
        .chain(h.counter_examples.iter().map(|c| check(c, true)))
        .collect()
}

/// The configurations a header names beside its model (also-green, then counter-examples).
fn named_configs(h: &Header) -> impl Iterator<Item = &String> {
    h.also_green.iter().chain(&h.counter_examples)
}

/// The properties a TLC configuration declares (`PROPERTY`/`PROPERTIES`, up to the next keyword; `\*` comments cut).
pub fn properties_of(cfg: &str) -> Vec<String> {
    let mut inside = false;
    let mut v = Vec::new();
    for w in cfg.lines().flat_map(|l| l.split("\\*").next().unwrap_or("").split_whitespace()) {
        if w.chars().all(|c| c.is_ascii_uppercase() || c == '_') && w.len() > 1 {
            inside = w == "PROPERTY" || w == "PROPERTIES";
        } else if inside {
            v.push(w.to_string());
        }
    }
    v
}

/// The invariant or property a red TLC run violated: TLC names an invariant (and an action property); it does NOT
/// name a temporal property, which is attributed only when the configuration declares exactly one (`props`), never
/// guessed out of the trace. `None` = not said (ambiguous, or no violation).
pub fn violated_name(out: &str, props: &[String]) -> Option<String> {
    for kind in ["Invariant ", "Property "] {
        if let Some(n) = out.lines().find_map(|l| l.split(kind).nth(1)?.strip_suffix(" is violated.")) {
            return Some(n.trim().to_string());
        }
    }
    match props {
        [one] if out.contains("Temporal properties were violated") => Some(one.clone()),
        _ => None,
    }
}

/// A counter-example red on ANOTHER rule than the one it was written against is BROKEN: the model drifted, and the
/// red it shows no longer proves that rule can be seen. Every other verdict is kept.
pub fn named(v: Verdict, out: &str, wants: Option<&str>, props: &[String]) -> Verdict {
    match (v, wants) {
        (Verdict::FailedAsItMust(l), Some(w)) => match violated_name(out, props) {
            Some(got) if got == w => Verdict::FailedAsItMust(l),
            got => Verdict::Broken(format!("red on `{}` but it must be red on `{w}` (the model drifted)", got.as_deref().unwrap_or("an unnamed rule"))),
        },
        (v, _) => v,
    }
}

/// Files of a models folder no model accounts for: a `.cfg` or a `.tla` that is neither a model nor a counter-example
/// of one is a check nobody runs (written, then forgotten: it would look like a proof). `stems` = (stem, extension).
pub fn orphans(files: &[(String, String)], models: &[(String, Header)]) -> Vec<String> {
    let known = |s: &str| models.iter().any(|(m, h)| m == s || named_configs(h).any(|c| c == s));
    files.iter().filter(|(s, e)| (e == "cfg" || e == "tla") && !known(s)).map(|(s, e)| format!("{s}.{e}")).collect()
}

/// A configuration of the model (its own, also-green, counter-example) that does not exist (`has_cfg`): named, before any run.
pub fn missing_configs(name: &str, h: &Header, has_cfg: &dyn Fn(&str) -> bool) -> Vec<String> {
    std::iter::once(name).chain(named_configs(h).map(String::as_str)).filter(|c| !has_cfg(c)).map(|c| format!("{c}.cfg: missing")).collect()
}

/// What `assay model <name>.tla` does with one model, decided from its folder alone: run its checks, say it is a
/// counter-example checked by its owner's run, or refuse it by name (every refusal at once, before any run).
#[derive(Debug, PartialEq)]
pub enum Plan {
    /// The checks in order, and the time limit of each run in seconds.
    Run(Vec<Check>, u64),
    CheckedWith(String),
    Refused(Vec<String>),
}

/// The plan of model `name` in a folder: `files` = its (stem, extension) entries, `read_model(stem)` = the text of
/// `stem.tla` there, `read_anchor(path)` = a file of the repository. A folder's models are its `.tla` files that hold a
/// header; a module without one is either a counter-example of one of them or refused with the header's reason.
pub fn plan(
    name: &str,
    files: &[(String, String)],
    read_model: &dyn Fn(&str) -> Option<String>,
    read_anchor: &dyn Fn(&str) -> Option<String>,
) -> Plan {
    let has = |s: &str, ext: &str| files.iter().any(|(f, e)| f == s && e == ext);
    let models: Vec<(String, Header)> =
        files.iter().filter(|(_, e)| e == "tla").filter_map(|(s, _)| Some((s.clone(), header(&read_model(s)?).ok()?))).collect();
    let Some(text) = read_model(name) else {
        return Plan::Refused(vec![format!("{name}.tla: unreadable")]);
    };
    let h = match header(&text) {
        Ok(h) => h,
        Err(e) => {
            return match models.iter().find(|(_, h)| named_configs(h).any(|c| c == name)) {
                Some((owner, _)) => Plan::CheckedWith(owner.clone()),
                None => Plan::Refused(vec![format!("{name}.tla: {e}")]),
            };
        }
    };
    let mut refused: Vec<String> = orphans(files, &models).into_iter().map(|o| format!("{o}: no model names it (a check nobody runs)")).collect();
    refused.extend(missing_configs(name, &h, &|c| has(c, "cfg")));
    refused.extend(anchor_refusals(&h, read_anchor));
    match refused.is_empty() {
        true => Plan::Run(checks(name, &h, &|c| has(c, "tla")), h.seconds),
        false => Plan::Refused(refused),
    }
}

/// The Java that runs TLC: `$JAVA_HOME/bin/java` when it exists (the convention every JDK installer follows),
/// else `java` from the PATH. `suffix` = the system's executable suffix (`std::env::consts::EXE_SUFFIX`).
pub fn java_of(java_home: Option<&str>, suffix: &str, is_file: &dyn Fn(&str) -> bool) -> String {
    java_home
        .filter(|h| !h.is_empty())
        .map(|h| format!("{}/bin/java{suffix}", h.trim_end_matches(['/', '\\'])))
        .filter(|j| is_file(j))
        .unwrap_or_else(|| "java".to_string())
}

/// The release `assay model` fetches by itself when this machine holds no TLC (2026-12-23: the jar was gone from the
/// state folder a day after a green run, every model UNKNOWN until a hand copied it back).
pub const JAR_URL: &str = "https://github.com/tlaplus/tlaplus/releases/download/v1.7.4/tla2tools.jar";
/// Its exact content, as `git hash-object` names it (git is on every machine that benches; no tool per system).
/// WARNING: both move together, after the release's SHA-256 was checked by hand (the CI job `model` holds it).
pub const JAR_BLOB: &str = "fed0509682d1db8eb9abf20afc38ff779b08d8e0";

/// The TLC jar: `TLA2TOOLS` when it names a file, else `tla2tools.jar` in assay's user state folder (one install
/// per machine, found by a service without the variable too); `None` = no TLC here (unknown, said).
pub fn jar_of(var: Option<&str>, state_dir: Option<&str>, is_file: &dyn Fn(&str) -> bool) -> Option<String> {
    let in_state = state_dir.map(|d| format!("{}/tla2tools.jar", d.trim_end_matches(['/', '\\'])));
    var.filter(|v| !v.is_empty()).map(str::to_string).into_iter().chain(in_state).find(|j| is_file(j))
}

/// Exit codes of `assay model`, the bench's own (C2): 0 every check good, 1 a check red (or a refusal said),
/// 3 unknown (TLC could not run: never green, never red).
pub const GOOD: i32 = 0;
pub const BAD: i32 = 1;
pub const UNKNOWN: i32 = 3;

/// The exit of `assay model` from its verdicts and the refusals it said (header, anchors, orphans, configs):
/// red wins over unknown, unknown over green; no verdict and no refusal = nothing was checked = unknown.
pub fn exit_code(verdicts: &[Verdict], refusals: usize) -> i32 {
    if refusals > 0 || verdicts.iter().any(|v| !v.good() && !matches!(v, Verdict::CannotMeasure(_))) {
        BAD
    } else if verdicts.is_empty() || verdicts.iter().any(|v| matches!(v, Verdict::CannotMeasure(_))) {
        UNKNOWN
    } else {
        GOOD
    }
}

/// The line `assay model` prints for one check.
pub fn line(config: &str, v: &Verdict) -> String {
    match v {
        Verdict::Green(s) => format!("{config}: GREEN ({s})"),
        Verdict::FailedAsItMust(s) => format!("{config}: failed as it must ({s})"),
        Verdict::Red(s) => format!("{config}: RED: {s}"),
        Verdict::Broken(s) => format!("{config}: BROKEN, failed for another reason than a violation: {s}"),
        Verdict::Blind => format!("{config}: BLIND, the counter-example passed (the model cannot see its bug)"),
        Verdict::CannotMeasure(s) => format!("{config}: CANNOT MEASURE: {s}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ck(config: &str, module: &str, must_fail: bool) -> Check {
        Check { config: config.into(), module: module.into(), must_fail, wants: None }
    }

    const HEAD: &str = "---- MODULE Front ----\n\\* counter-examples: FrontOld FrontFirst\n\\* anchored-by: src/a.rs the_front_holds\n\\* covers: src/a.rs src/b/\n====\n";

    #[test]
    fn a_model_header_names_its_counter_examples_anchors_and_covers_or_is_refused_by_name() {
        let h = header(HEAD).unwrap();
        assert_eq!(h.counter_examples, ["FrontOld", "FrontFirst"]);
        assert_eq!(h.anchors, [("src/a.rs".to_string(), "the_front_holds".to_string())]);
        assert_eq!(h.covers, ["src/a.rs", "src/b/"]);
        assert_eq!(h.seconds, DEFAULT_SECONDS);
        assert_eq!(header(&format!("{HEAD}\\* seconds: 90\n")).unwrap().seconds, 90);
        let without = |tag: &str| header(&HEAD.lines().filter(|l| !l.starts_with(tag)).collect::<Vec<_>>().join("\n")).unwrap_err();
        assert!(without(COUNTER_TAG).contains("negative check"));
        assert!(without(ANCHOR_TAG).contains("pins"));
        assert!(without(COVERS_TAG).contains("not named"));
        assert!(header(&HEAD.replace("the_front_holds", "")).unwrap_err().contains("one anchor per line"));
        assert!(header(&format!("{HEAD}\\* seconds: 0\n")).is_err());
        assert!(header(&format!("{HEAD}\\* seconds: 9 9\n")).is_err());
        assert!(header(&HEAD.replace("FrontFirst", "FrontOld")).unwrap_err().contains("named twice"));
    }

    #[test]
    fn a_tlc_run_is_green_only_when_tlc_says_so_and_a_counter_example_only_by_a_violation() {
        let ok = "Model checking completed. No error has been found.\n123 states generated, 45 distinct states found, 0 states left on queue.";
        let bad = "Error: Invariant Safe is violated.\nThe behavior up to this point is:";
        let dead = "Error: Deadlock reached.";
        let syntax = "Error: Parsing or semantic analysis failed.";
        assert_eq!(verdict(ok, true, false, false), Verdict::Green("123 states generated, 45 distinct states found, 0 states left on queue.".into()));
        assert!(matches!(verdict("", true, false, false), Verdict::Broken(_)));
        assert_eq!(verdict(bad, false, false, false), Verdict::Red("Error: Invariant Safe is violated.".into()));
        assert_eq!(verdict(bad, false, false, true), Verdict::FailedAsItMust("Error: Invariant Safe is violated.".into()));
        assert_eq!(verdict(dead, false, false, true), Verdict::FailedAsItMust("Error: Deadlock reached.".into()));
        assert_eq!(verdict(ok, true, false, true), Verdict::Blind);
        assert_eq!(verdict(syntax, false, false, true), Verdict::Broken(syntax.into()));
        assert_eq!(verdict(syntax, false, false, false), Verdict::Broken(syntax.into()));
        assert!(matches!(verdict(bad, false, true, true), Verdict::Broken(_)));
        assert!(matches!(verdict("java.lang.UnsupportedClassVersionError: tlc2/TLC", false, false, false), Verdict::CannotMeasure(_)));
        assert!(matches!(verdict("Error: Could not find or load main class tlc2.TLC", false, false, true), Verdict::CannotMeasure(_)));
        assert!(verdict(ok, true, false, false).good() && verdict(bad, false, false, true).good());
        assert!(!Verdict::Blind.good() && !verdict(bad, false, false, false).good());
    }

    #[test]
    fn an_anchor_holds_only_when_its_file_names_the_test_as_a_whole_word() {
        let h = header(HEAD).unwrap();
        let read = |t: &'static str| move |f: &str| (f == "src/a.rs").then(|| t.to_string());
        assert!(anchor_refusals(&h, &read("fn the_front_holds() {}")).is_empty());
        assert_eq!(anchor_refusals(&h, &read("fn the_front_holds_not() {}")), ["anchor src/a.rs: names no `the_front_holds`"]);
        assert_eq!(anchor_refusals(&h, &read("fn not_the_front_holds() {}")), ["anchor src/a.rs: names no `the_front_holds`"]);
        assert_eq!(anchor_refusals(&h, &|_: &str| None), ["anchor src/a.rs: no such file"]);
        assert!(names_word("x the_front_holds", "the_front_holds") && !names_word("abc", ""));
    }

    #[test]
    fn every_check_of_a_folder_belongs_to_a_model_and_has_its_configuration() {
        let h = header(HEAD).unwrap();
        let c = checks("Front", &h, &|m: &str| m == "FrontFirst");
        assert_eq!(c, [ck("Front", "Front", false), ck("FrontOld", "Front", true), ck("FrontFirst", "FrontFirst", true)]);
        let f = |v: &[(&str, &str)]| v.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect::<Vec<_>>();
        let models = [("Front".to_string(), h.clone())];
        assert!(orphans(&f(&[("Front", "tla"), ("Front", "cfg"), ("FrontOld", "cfg"), ("FrontFirst", "tla"), ("check", "sh")]), &models).is_empty());
        assert_eq!(orphans(&f(&[("Forgotten", "cfg"), ("Lone", "tla")]), &models), ["Forgotten.cfg", "Lone.tla"]);
        assert_eq!(missing_configs("Front", &h, &|c: &str| c != "FrontOld"), ["FrontOld.cfg: missing"]);
        assert!(missing_configs("Front", &h, &|_: &str| true).is_empty());
    }

    #[test]
    fn a_models_plan_is_decided_from_its_folder_runs_refusals_and_counter_examples_alike() {
        let f = |v: &[(&str, &str)]| v.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect::<Vec<_>>();
        let folder = f(&[("Front", "tla"), ("Front", "cfg"), ("FrontOld", "cfg"), ("FrontFirst", "tla"), ("FrontFirst", "cfg")]);
        let read = |s: &str| match s {
            "Front" => Some(HEAD.to_string()),
            "FrontFirst" => Some("---- MODULE FrontFirst ----\n====\n".to_string()),
            _ => None,
        };
        let anchors = |p: &str| (p == "src/a.rs").then(|| "fn the_front_holds() {}".to_string());
        let run = vec![ck("Front", "Front", false), ck("FrontOld", "Front", true), ck("FrontFirst", "FrontFirst", true)];
        assert_eq!(plan("Front", &folder, &read, &anchors), Plan::Run(run, DEFAULT_SECONDS));
        // A module without a header: a counter-example checked by its owner, else refused with the header's reason.
        assert_eq!(plan("FrontFirst", &folder, &read, &anchors), Plan::CheckedWith("Front".into()));
        let mut lone = folder.clone();
        lone.push(("Lone".into(), "tla".into()));
        let read_lone = |s: &str| if s == "Lone" { Some("---- MODULE Lone ----\n".to_string()) } else { read(s) };
        assert!(matches!(plan("Lone", &lone, &read_lone, &anchors), Plan::Refused(r) if r.len() == 1 && r[0].starts_with("Lone.tla: ")));
        assert_eq!(plan("Gone", &folder, &read, &anchors), Plan::Refused(vec!["Gone.tla: unreadable".into()]));
        // Every refusal at once: an orphan, a missing configuration, a dead anchor.
        let broken = f(&[("Front", "tla"), ("FrontFirst", "tla"), ("FrontFirst", "cfg"), ("Stray", "cfg")]);
        let Plan::Refused(r) = plan("Front", &broken, &read, &|_: &str| None) else { panic!("not refused") };
        assert_eq!(r.len(), 4, "{r:?}");
        assert!(r[0] == "Stray.cfg: no model names it (a check nobody runs)" && r[1] == "Front.cfg: missing" && r[2] == "FrontOld.cfg: missing");
    }

    #[test]
    fn also_green_configurations_pass_and_a_counter_example_must_be_red_on_the_rule_it_names() {
        let text = HEAD.replace("FrontOld FrontFirst", "FrontOld=Safe FrontFirst") + "\\* also-green: FrontBig FrontOne\n";
        let h = header(&text).unwrap();
        assert_eq!(h.also_green, ["FrontBig", "FrontOne"]);
        assert_eq!(h.counter_examples, ["FrontOld", "FrontFirst"]);
        assert_eq!(h.violates, [("FrontOld".to_string(), "Safe".to_string())]);
        let c = checks("Front", &h, &|m: &str| m == "FrontOne");
        let want = |mut c: Check, w: &str| {
            c.wants = Some(w.into());
            c
        };
        assert_eq!(
            c,
            [
                ck("Front", "Front", false),
                ck("FrontBig", "Front", false),
                ck("FrontOne", "FrontOne", false),
                want(ck("FrontOld", "Front", true), "Safe"),
                ck("FrontFirst", "Front", true)
            ]
        );
        // An also-green configuration is known to the folder and must exist, like a counter-example.
        let f = |v: &[(&str, &str)]| v.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect::<Vec<_>>();
        assert!(orphans(&f(&[("FrontBig", "cfg"), ("FrontOne", "tla")]), &[("Front".to_string(), h.clone())]).is_empty());
        assert_eq!(missing_configs("Front", &h, &|c: &str| c != "FrontBig"), ["FrontBig.cfg: missing"]);
        let folder = f(&[("Front", "tla"), ("FrontOne", "tla")]);
        let read = |s: &str| (s == "Front").then(|| text.clone()).or_else(|| (s == "FrontOne").then(|| "---- MODULE FrontOne ----\n".into()));
        assert_eq!(plan("FrontOne", &folder, &read, &|_: &str| None), Plan::CheckedWith("Front".into()));
        assert!(header(&format!("{HEAD}\\* also-green: FrontOld\n")).unwrap_err().contains("named twice"));
        assert!(header(&HEAD.replace("FrontOld ", "FrontOld= ")).unwrap_err().contains("Name=Invariant"));
        // The rule a red names: an invariant by TLC's words, a temporal property only when the config holds one.
        assert_eq!(properties_of("SPECIFICATION Spec\nPROPERTIES Live \\* ends\n  Fair\nINVARIANT Safe\n"), ["Live", "Fair"]);
        let inv = "Error: Invariant Safe is violated.";
        let temporal = "Error: Temporal properties were violated.";
        assert_eq!(violated_name(inv, &[]).as_deref(), Some("Safe"));
        assert_eq!(violated_name("Error: Property Step is violated.", &[]).as_deref(), Some("Step"));
        assert_eq!(violated_name(temporal, &["Live".into()]).as_deref(), Some("Live"));
        assert_eq!(violated_name(temporal, &["Live".into(), "Fair".into()]), None);
        let red = |out: &str| verdict(out, false, false, true);
        assert!(named(red(inv), inv, Some("Safe"), &[]).good());
        assert!(matches!(named(red(inv), inv, Some("Other"), &[]), Verdict::Broken(b) if b.contains("red on `Safe` but it must be red on `Other`")));
        assert!(matches!(named(red(temporal), temporal, Some("Live"), &["Live".into(), "Fair".into()]), Verdict::Broken(b) if b.contains("an unnamed rule")));
        assert!(named(red(temporal), temporal, Some("Live"), &["Live".into()]).good());
        assert_eq!(named(red(inv), inv, None, &[]), red(inv));
        assert_eq!(named(Verdict::Blind, inv, Some("Safe"), &[]), Verdict::Blind);
    }

    #[test]
    fn the_exit_says_red_before_unknown_and_unknown_before_green() {
        let g = Verdict::Green("s".into());
        let m = Verdict::FailedAsItMust("v".into());
        let u = Verdict::CannotMeasure("old".into());
        assert_eq!(exit_code(&[g.clone(), m.clone()], 0), GOOD);
        assert_eq!(exit_code(&[g.clone(), m.clone()], 1), BAD);
        assert_eq!(exit_code(&[g.clone(), Verdict::Blind], 0), BAD);
        assert_eq!(exit_code(&[u.clone(), Verdict::Broken("x".into())], 0), BAD);
        assert_eq!(exit_code(&[g.clone(), u.clone()], 0), UNKNOWN);
        assert_eq!(exit_code(&[], 0), UNKNOWN);
        assert_eq!(line("Front", &g), "Front: GREEN (s)");
        assert!(line("FrontOld", &Verdict::Blind).contains("BLIND"));
        assert!(line("X", &u).contains("CANNOT MEASURE: old") && line("X", &m).contains("failed as it must (v)"));
        assert!(line("X", &Verdict::Red("r".into())).contains("RED: r") && line("X", &Verdict::Broken("b".into())).contains("BROKEN"));
    }

    #[test]
    fn java_comes_from_java_home_when_it_holds_one_else_from_the_path() {
        let only = |want: &'static str| move |p: &str| p == want;
        assert_eq!(java_of(Some("/jdk/"), "", &only("/jdk/bin/java")), "/jdk/bin/java");
        assert_eq!(java_of(Some("jdk\\21"), ".exe", &only("jdk\\21/bin/java.exe")), "jdk\\21/bin/java.exe");
        assert_eq!(java_of(Some("/jdk"), "", &only("/elsewhere")), "java");
        assert_eq!(java_of(Some(""), "", &|_: &str| true), "java");
        assert_eq!(java_of(None, "", &|_: &str| true), "java");
    }

    #[test]
    fn the_jar_is_the_variables_else_the_one_in_assays_state_folder() {
        let only = |want: &'static str| move |p: &str| p == want;
        assert_eq!(jar_of(Some("/x/t.jar"), Some("/s"), &only("/x/t.jar")).as_deref(), Some("/x/t.jar"));
        assert_eq!(jar_of(Some("/x/t.jar"), Some("/s/"), &only("/s/tla2tools.jar")).as_deref(), Some("/s/tla2tools.jar"));
        assert_eq!(jar_of(None, Some("/s"), &only("/s/tla2tools.jar")).as_deref(), Some("/s/tla2tools.jar"));
        assert_eq!(jar_of(Some(""), None, &|_: &str| true), None);
        assert_eq!(jar_of(None, Some("/s"), &|_: &str| false), None);
    }
}
