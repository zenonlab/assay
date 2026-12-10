//! COPIED CODE between files (`assay copies`): jscpd 4's detection, same settings, same verdict, in Rust and
//! without Node (arch-config's copy gate, 3.5 to 4.7 s under jscpd, the slowest of its static checks).
//! - Tokens: `lex` (jscpd's Prism grammars for Rust, bash, PowerShell; `mild` mode: whitespace dropped,
//!   comments kept). `jscpd:ignore-start` / `jscpd:ignore-end` drop the lines between them, as jscpd does.
//! - Detection: jscpd's Rabin-Karp loop reproduced step by step (`detect`), quirks included: a frame is
//!   `min_tokens` tokens and its end is the token AFTER them; only frames before the last one are looked up;
//!   the first occurrence stays in the store; a clone is kept when its lines differ by `min_lines` or more.
//! - Files: one store per language; a file under `min_lines` lines is skipped. jscpd also skips a file over
//!   100 KiB or 1000 lines (its `maxSize` and `maxLines` defaults): only with `jscpd_limits` (`--jscpd-limits`),
//!   for a parity run. A GATE reads every file: the biggest files are where copies hide (07/12/2026: four
//!   files of 1 025 to 2 941 lines were never read by the copy guard of a project).
//! WARNING: the verdict MUST stay jscpd's: any change here is re-proven against jscpd on a real tree and on
//! planted copies (tests below hold the planted cases).

pub mod prism;
pub mod rust;
pub mod shell;

use prism::Kind;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Lang {
    Rust,
    Bash,
    PowerShell,
}

impl Lang {
    /// jscpd's extensions for these formats (its tokenizer's table): rs; sh ksh bash; ps1 psd1 psm1.
    pub fn of(path: &str) -> Option<Lang> {
        let ext = path.rsplit_once('.').map(|(_, e)| e)?;
        match ext {
            "rs" => Some(Lang::Rust),
            "sh" | "ksh" | "bash" => Some(Lang::Bash),
            "ps1" | "psd1" | "psm1" => Some(Lang::PowerShell),
            _ => None,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Lang::Rust => "rust",
            Lang::Bash => "bash",
            Lang::PowerShell => "powershell",
        }
    }
}

pub struct Source {
    pub name: String,
    pub lang: Lang,
    pub text: String,
}

/// One copied block: where it is (`a`, the file read later) and the place it copies (`b`), lines 1-based.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Copy {
    pub lang: Lang,
    pub a: (usize, u32, u32),
    pub b: (usize, u32, u32),
}

pub struct Settings {
    pub min_lines: u32,
    pub min_tokens: usize,
    /// Skip what jscpd skips (over 100 KiB or 1000 lines). WARNING: never for a gate, only for parity with jscpd.
    pub jscpd_limits: bool,
}

const MAX_BYTES: usize = 100 * 1024;
const MAX_LINES: usize = 1000;

struct Token {
    hash: u64,
    line: u32,
    end_line: u32,
}

fn fnv(h: u64, bytes: &[u8]) -> u64 {
    bytes.iter().fold(h, |h, &c| (h ^ c as u64).wrapping_mul(0x100000001b3))
}

/// jscpd:ignore-start … jscpd:ignore-end regions, whole lines (start of the marker's line to the end of the
/// end marker's line).
fn ignored(text: &str) -> Vec<(usize, usize)> {
    let (s, e) = ("jscpd:ignore-start", "jscpd:ignore-end");
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(p) = text[from..].find(s) {
        let p = from + p;
        let line = text[..p].rfind('\n').map_or(0, |n| n + 1);
        let Some(q) = text[p + s.len()..].find(e) else { break };
        let q = p + s.len() + q;
        let end = text[q + e.len()..].find('\n').map_or(text.len(), |n| q + e.len() + n);
        out.push((line, end));
        from = end;
    }
    out
}

fn tokens(src: &Source) -> Vec<Token> {
    let raw = match src.lang {
        Lang::Rust => rust::rust(&src.text),
        Lang::Bash => shell::bash(&src.text),
        Lang::PowerShell => shell::powershell(&src.text),
    };
    let skip = ignored(&src.text);
    let b = src.text.as_bytes();
    let mut line = 1u32;
    let mut at = 0usize;
    let mut out = Vec::with_capacity(raw.len());
    for t in raw {
        line += b[at..t.start].iter().filter(|&&c| c == b'\n').count() as u32;
        let inner = b[t.start..t.end].iter().filter(|&&c| c == b'\n').count() as u32;
        at = t.start;
        if skip.iter().any(|&(s, e)| t.start < e && t.end > s) {
            continue;
        }
        let kind = match t.kind {
            Kind::Plain => 0u8,
            Kind::Comment => 1,
            Kind::Str => 2,
            Kind::Char => 3,
            Kind::Lifetime => 4,
            Kind::Attribute => 5,
            Kind::Keyword => 6,
            Kind::Function => 7,
            Kind::Macro => 16,
            Kind::ClosureParams => 17,
            Kind::Number => 8,
            Kind::Punct => 9,
            Kind::Operator => 10,
            Kind::Variable => 11,
            Kind::Shebang => 12,
            Kind::Boolean => 13,
            Kind::Namespace => 14,
            Kind::Space => 15,
        };
        let hash = fnv(fnv(0xcbf29ce484222325, &[kind]), &b[t.start..t.end]);
        out.push(Token { hash, line, end_line: line + inner });
    }
    out
}

/// The tokens of a text as `(line, value)`, ignored regions dropped: the parity proof against jscpd's own.
pub fn token_values(lang: Lang, text: &str) -> Vec<(u32, String)> {
    let src = Source { name: String::new(), lang, text: text.to_string() };
    let raw = match lang {
        Lang::Rust => rust::rust(text),
        Lang::Bash => shell::bash(text),
        Lang::PowerShell => shell::powershell(text),
    };
    let skip = ignored(text);
    let raw: Vec<_> = raw.into_iter().filter(|t| !skip.iter().any(|&(s, e)| t.start < e && t.end > s)).collect();
    tokens(&src).iter().zip(raw).map(|(t, r)| (t.line, text[r.start..r.end].to_string())).collect()
}

/// Whether jscpd reads this file at all (size, line count).
pub fn read_by_jscpd(text: &str, s: &Settings) -> bool {
    let lines = text.split('\n').count();
    lines >= s.min_lines as usize && (!s.jscpd_limits || (text.len() <= MAX_BYTES && lines <= MAX_LINES))
}

struct Frame {
    src: usize,
    start: u32,
    end: u32,
}

/// Every copy, sources read in the order given (jscpd reads its file list from the END: pass it reversed to
/// get the same `a`/`b` sides; the count does not depend on it for pairwise copies).
pub fn detect(sources: &[Source], s: &Settings) -> Vec<Copy> {
    let k = s.min_tokens;
    // Tokens of every file first, on every core (each file alone: order-free); detection then reads them IN ORDER,
    // one store per language, exactly as jscpd's loop (the order decides which side is `b`).
    let workers = std::thread::available_parallelism().map_or(1, |n| n.get()).min(sources.len().max(1));
    let next = std::sync::atomic::AtomicUsize::new(0);
    let mut all: Vec<Option<Vec<Token>>> = (0..sources.len()).map(|_| None).collect();
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                scope.spawn(|| {
                    let mut done = Vec::new();
                    loop {
                        let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some(src) = sources.get(i) else { break done };
                        if read_by_jscpd(&src.text, s) {
                            done.push((i, tokens(src)));
                        }
                    }
                })
            })
            .collect();
        for h in handles {
            for (i, t) in h.join().expect("a tokenizing thread panicked") {
                all[i] = Some(t);
            }
        }
    });
    let mut stores: std::collections::HashMap<Lang, std::collections::HashMap<u64, Frame>> = Default::default();
    let mut out = Vec::new();
    for (si, src) in sources.iter().enumerate() {
        let Some(toks) = all[si].take() else { continue };
        let store = stores.entry(src.lang).or_default();
        if toks.len() <= k {
            continue;
        }
        // Window hash over k token hashes, rolled (h = sum of t[i] * B^(k-1-i)).
        const B: u64 = 0x9e3779b97f4a7c15;
        let bk = (0..k - 1).fold(1u64, |p, _| p.wrapping_mul(B));
        let mut h = toks[..k].iter().fold(0u64, |h, t| h.wrapping_mul(B).wrapping_add(t.hash));
        let mut clone: Option<Copy> = None;
        let close = |c: Option<Copy>, out: &mut Vec<Copy>| {
            if let Some(c) = c {
                if c.a.2 - c.a.1 >= s.min_lines {
                    out.push(c);
                }
            }
        };
        for p in 0..toks.len() - k {
            if p > 0 {
                h = h.wrapping_sub(toks[p - 1].hash.wrapping_mul(bk)).wrapping_mul(B).wrapping_add(toks[p + k - 1].hash);
            }
            let (start, end) = (toks[p].line, toks[p + k].end_line);
            match store.get(&h) {
                Some(f) => {
                    let c = clone.get_or_insert(Copy { lang: src.lang, a: (si, start, end), b: (f.src, f.start, f.end) });
                    c.a.2 = end;
                    c.b.2 = f.end;
                }
                None => {
                    close(clone.take(), &mut out);
                    store.insert(h, Frame { src: si, start, end });
                }
            }
        }
        close(clone.take(), &mut out);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn src(name: &str, text: &str) -> Source {
        Source { name: name.into(), lang: Lang::of(name).unwrap(), text: text.into() }
    }
    const S: Settings = Settings { min_lines: 5, min_tokens: 50, jscpd_limits: true };
    const GATE: Settings = Settings { min_lines: 5, min_tokens: 50, jscpd_limits: false };

    fn rust_block() -> String {
        (0..12).map(|i| format!("    let value_{i} = compute(alpha, beta, {i}) + other[{i}];\n")).collect()
    }

    #[test]
    fn a_block_copied_between_two_files_is_one_copy_and_distinct_code_is_none() {
        let body = format!("fn f() {{\n{}}}\n", rust_block());
        let found = detect(&[src("a.rs", &body), src("b.rs", &body)], &S);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!((found[0].a.0, found[0].b.0), (1, 0));
        let lines = body.lines().count() as u32;
        assert!(found[0].a.1 >= 1 && found[0].a.1 < found[0].a.2 && found[0].a.2 <= lines, "line numbers inside the file: {:?} of {lines}", found[0].a);
        let other: String = (0..12).map(|i| format!("    x{i}.push(y{i} * {i});\n")).collect();
        assert!(detect(&[src("a.rs", &body), src("c.rs", &format!("fn g() {{\n{other}}}\n"))], &S).is_empty());
    }

    /// Sabotage: a raw string not greedy lets the comment rule cut it at its `//` (jscpd's verdict: one string).
    #[test]
    fn a_raw_string_holding_a_comment_mark_stays_one_string() {
        let text = "let s = r\"a // b\"; let t = 1;";
        let strs: Vec<&str> = rust::rust(text).iter().filter(|t| t.kind == Kind::Str).map(|t| &text[t.start..t.end]).collect();
        assert_eq!(strs, ["r\"a // b\""]);
        assert!(!rust::rust(text).iter().any(|t| t.kind == Kind::Comment), "no comment in this line");
    }

    #[test]
    fn under_min_lines_or_min_tokens_is_not_a_copy() {
        let short = "fn f() { let a = b(c, d, e) + g[1] * h(i, j, k) - l(m, n, o) / p[2] + q(r, s, t) * u[3] - v(w, x, y); }\n";
        assert!(detect(&[src("a.rs", short), src("b.rs", short)], &S).is_empty(), "one line is under 5 lines");
        let few = "fn f() {\n a;\n b;\n c;\n d;\n e;\n}\n";
        assert!(detect(&[src("a.rs", few), src("b.rs", few)], &S).is_empty(), "under 50 tokens");
    }

    #[test]
    fn ignored_lines_and_oversized_files_are_not_read() {
        let body = format!("// jscpd:ignore-start\nfn f() {{\n{}}}\n// jscpd:ignore-end\n", rust_block());
        assert!(detect(&[src("a.rs", &body), src("b.rs", &body)], &S).is_empty());
        let big = format!("fn f() {{\n{}}}\n{}", rust_block(), "//\n".repeat(1000));
        assert!(detect(&[src("a.rs", &big), src("b.rs", &big)], &S).is_empty(), "over 1000 lines: jscpd skips it");
        // A gate reads it: a copy inside a big file is still a copy.
        assert!(!detect(&[src("a.rs", &big), src("b.rs", &big)], &GATE).is_empty(), "over 1000 lines: a gate reads it");
        let heavy = format!("fn f() {{\n{}}}\n{}", rust_block(), "// padding padding padding padding padding padding\n".repeat(2200));
        assert!(!detect(&[src("a.rs", &heavy), src("b.rs", &heavy)], &GATE).is_empty(), "over 100 KiB: a gate reads it");
    }

    #[test]
    fn scripts_copies_are_seen_per_language() {
        let sh: String = (0..10).map(|i| format!("cp \"$src/file{i}\" \"$dst/out{i}\" && echo done {i} || exit {i}\n")).collect();
        assert_eq!(detect(&[src("a.sh", &sh), src("b.sh", &sh)], &S).len(), 1);
        assert!(detect(&[src("a.sh", &sh), src("b.ps1", &sh)], &S).is_empty(), "never across two languages");
        let ps: String = (0..10).map(|i| format!("Copy-Item -Path \"$src\\f{i}\" -Destination $dst{i} -Force\n")).collect();
        assert_eq!(detect(&[src("a.ps1", &ps), src("b.ps1", &ps)], &S).len(), 1);
    }

    #[test]
    fn lexer_boundaries_follow_prism() {
        let v = |t: &str| rust::rust(t).iter().map(|k| t[k.start..k.end].to_string()).collect::<Vec<_>>();
        assert_eq!(v("x.0 1..5 a->b"), ["x", ".0", "1", "..", "5", "a", "->", "b"]);
        assert_eq!(v("foo? 'a 'c' \"s\" #[x] y!(z)"), ["foo?", "'a", "'c'", "\"s\"", "#[x]", "y!", "(", "z", ")"]);
        let w = |t: &str| shell::bash(t).iter().map(|k| t[k.start..k.end].to_string()).collect::<Vec<_>>();
        assert_eq!(w("a=\"x $y z\" ../b && c"), ["a", "=", "\"x ", "$y", " z\"", "..", "/b", "&&", "c"]);
        assert_eq!(w("v=$(cat f | wc -l)"), ["v", "=", "$(", "cat", " f ", "|", " ", "wc", " -l", ")"]);
    }

    /// Expected values printed by jscpd 4.3.0 itself on these lines: the quirks of ITS grammars and of its old
    /// Prism core (a greedy match that eats the following fragments, a substitution that does not nest, a
    /// `'\u{…}'` read as a lifetime). Each one was a gap of the hand-written lexers replaced by `prism`.
    #[test]
    fn jscpd_quirks_are_kept() {
        let v = |f: fn(&str) -> Vec<prism::Tok>, t: &str| f(t).iter().map(|k| t[k.start..k.end].to_string()).collect::<Vec<_>>();
        assert_eq!(
            v(shell::bash, "racine=$(cd \"$(dirname \"$0\")/..\" && pwd); n=$(( a + 1 ))\n"),
            [
                "racine", "=", "$(", "cd", " \"", "$(", "dirname ", "\"", "$0", "\"", ")", "/", "..", "\"", "&&", "pwd", ")", ";",
                "n", "=", "$((", " a ", "+", " ", "1", " ", "))"
            ]
        );
        assert_eq!(
            v(shell::powershell, "Write-Host \"a $($x.Name) b\" -ForegroundColor Red; $y = 'it''s' -notlike 2\n"),
            [
                "Write-Host", "\"a ", "$", "(", "$x", ".", "Name", ")", " b\"", "-", "ForegroundColor", "Red", ";", "$y", "=",
                "'it''s'", "-notlike", "2"
            ]
        );
        assert_eq!(
            v(rust::rust, "let c = '\\u{1F600}'; t.0 |a| a + 1; r#\"q\"#\n"),
            ["let", "c", "=", "'\\u{1F600}", "';", "t", ".0", "|", "a", "|", "a", "+", "1", ";", "r#\"q\"#"]
        );
    }
}
