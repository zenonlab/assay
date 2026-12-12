//! PERSONAL DATA a secret scanner does not catch: a real e-mail, a machine IP of the private fleet, the
//! name of the account or of its home folder, a word of the maintainer's private list.
//! Ported from the Node `personal-data-guard` (its rules, kept here one for one):
//! - E-MAIL: a local part, `@`, then a domain with a dot, except the domains reserved for documentation (RFC 2606: `example.`, `test.`, and the TLDs `example`, `test`, `invalid`, `localhost`).
//! - MACHINE IP: the CGNAT block 100.64/10 (the private fleet's addresses). Documentation ranges never match it.
//! - IDENTITY: account name and home folder's last segment, read from the environment, never written here;
//!   generic accounts (`runner`, `root`...) are words, never identities (13 false positives measured on a CI).
//! - Names are compared FOLDED on both sides: diacritics stripped, case lowered, every separator one space,
//!   whole words only (a short first name is a sub-word of common words).
//! WARNING: no term to protect is ever written in this file: writing one would BE the leak.

/// Accounts that are words on some machine (CI runners, containers), never an identity.
pub const GENERIC_ACCOUNTS: [&str; 14] =
    ["runner", "root", "user", "users", "admin", "administrator", "build", "builder", "ubuntu", "vagrant", "docker", "jenkins", "github", "home"];

/// Base letters of U+00C0..=U+00FF then U+0100..=U+017F (`*` = not a letter, kept as a separator).
const LATIN_1: &str = "AAAAAAACEEEEIIIIDNOOOOO*OUUUUYTsaaaaaaaceeeeiiiidnooooo*ouuuuyty";
const LATIN_A: &str = "AaAaAaCcCcCcCcDdDdEeEeEeEeEeGgGgGgGgHhHhIiIiIiIiIiJjJjKkkLlLlLlLlLlNnNnNnnNnOoOoOoOoRrRrRrSsSsSsSsTtTtTtUuUuUuUuUuUuWwYyYZzZzZzs";

/// A Latin letter without its diacritic (U+00E9 = `e`); combining marks (U+0300..=U+036F) vanish.
fn base(c: char) -> Option<char> {
    let u = c as u32;
    match u {
        0x300..=0x36f => None,
        0xc0..=0xff => LATIN_1.chars().nth((u - 0xc0) as usize),
        0x100..=0x17f => LATIN_A.chars().nth((u - 0x100) as usize),
        _ => Some(c),
    }
}

/// Folded form: diacritics stripped, lower case, letters and digits kept, every other run = ONE space,
/// framed by spaces so `contains(" x ")` is a whole-word match. `Jane-Doe` = `Jane_Doe` = ` jane doe `.
pub fn fold(s: &str) -> String {
    let mut out = String::from(" ");
    for c in s.chars().filter_map(base).flat_map(char::to_lowercase) {
        if c.is_alphanumeric() {
            out.push(c);
        } else if !out.ends_with(' ') {
            out.push(' ');
        }
    }
    if !out.ends_with(' ') {
        out.push(' ');
    }
    out
}

/// The terms found in `text`, as whole folded words (terms shorter than 3 letters ignored).
pub fn words_in<'a>(text: &str, terms: &'a [String]) -> Vec<&'a str> {
    let t = fold(text);
    terms.iter().filter(|w| fold(w).trim().len() >= 3 && t.contains(&fold(w))).map(String::as_str).collect()
}

/// Identity terms of this machine: the account name and the home folder's last segment, generic
/// accounts and terms under 3 characters removed, duplicates once.
pub fn identity(account: Option<&str>, home: Option<&str>) -> Vec<String> {
    let last = home.and_then(|h| h.split(['/', '\\']).filter(|s| !s.is_empty()).last());
    let mut out: Vec<String> = Vec::new();
    for t in [account, last].into_iter().flatten() {
        let generic = GENERIC_ACCOUNTS.iter().any(|g| g.eq_ignore_ascii_case(t));
        if t.chars().count() >= 3 && !generic && !out.iter().any(|o| o == t) {
            out.push(t.to_string());
        }
    }
    out
}

/// Unit types of systemd (systemd.unit(5)): `name@instance.<type>` is a template instance, not an address.
const SYSTEMD_UNIT_TYPES: [&str; 11] = ["service", "socket", "device", "mount", "automount", "swap", "target", "path", "timer", "slice", "scope"];

fn local_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b"._%+-".contains(&b)
}

fn domain_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'.' || b == b'-'
}

/// True when the line holds a real e-mail address: `local@domain` where the domain run holds a dot
/// followed by two letters after its first character, and does not start with `example.` or `test.`.
pub fn has_email(line: &str) -> bool {
    let b = line.as_bytes();
    b.iter().enumerate().filter(|(_, c)| **c == b'@').any(|(at, _)| {
        if at == 0 || !local_char(b[at - 1]) {
            return false;
        }
        let d: Vec<u8> = b[at + 1..].iter().copied().take_while(|c| domain_char(*c)).map(|c| c.to_ascii_lowercase()).collect();
        let reserved = d.starts_with(b"example.") || d.starts_with(b"test.");
        // The last label is the TLD: letters only (`@euro.utf8` is a locale), never a systemd unit type
        // (`getty@tty1.service` is a template instance). Both were false positives of the Node scanner.
        let d = d.strip_suffix(b".").unwrap_or(&d);
        let tld = d.rsplit(|c| *c == b'.').next().unwrap_or(b"");
        let unit = SYSTEMD_UNIT_TYPES.iter().any(|u| tld == u.as_bytes());
        // RFC 2606 also reserves four whole TLDs (`billing@acme.example` is documentation, never a person).
        let reserved = reserved || [&b"example"[..], b"test", b"invalid", b"localhost"].contains(&tld);
        !reserved && !unit && d.contains(&b'.') && d[0] != b'.' && tld.len() >= 2 && tld.iter().all(u8::is_ascii_alphabetic)
    })
}

/// Lines (1-based) holding a real e-mail address.
pub fn emails(text: &str) -> Vec<usize> {
    text.lines().enumerate().filter(|(_, l)| has_email(l)).map(|(i, _)| i + 1).collect()
}

fn word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// True when the line holds an address of the CGNAT block (100.64/10) written as a whole word.
pub fn has_fleet_ip(line: &str) -> bool {
    let b = line.as_bytes();
    let digits = |i: usize| b[i..].iter().take_while(|c| c.is_ascii_digit()).count();
    line.match_indices("100.").any(|(i, _)| {
        if i > 0 && word(b[i - 1]) {
            return false;
        }
        let j = i + 4;
        let n2 = digits(j);
        let second: Option<u32> = line[j..j + n2].parse().ok();
        let well_written = matches!(second, Some(64..=127)) && !line[j..].starts_with('0');
        if !well_written || b.get(j + n2) != Some(&b'.') {
            return false;
        }
        let k = j + n2 + 1;
        let n3 = digits(k);
        if !(1..=3).contains(&n3) || b.get(k + n3) != Some(&b'.') {
            return false;
        }
        let m = k + n3 + 1;
        let n4 = digits(m);
        (1..=3).contains(&n4) && !b.get(m + n4).is_some_and(|c| word(*c))
    })
}

/// Lines (1-based) holding a machine IP of the private fleet.
pub fn fleet_ips(text: &str) -> Vec<usize> {
    text.lines().enumerate().filter(|(_, l)| has_fleet_ip(l)).map(|(i, _)| i + 1).collect()
}

/// Digits of a phone number starting at `i`: digits separated by at most ONE space, dot or dash, and at most two
/// digits in a row outside the first group never matters here (the caller judges the count and the shape).
fn phone_digits(b: &[u8], mut i: usize) -> (usize, usize) {
    let mut n = 0;
    while i < b.len() {
        if b[i].is_ascii_digit() {
            n += 1;
            i += 1;
        } else if matches!(b[i], b' ' | b'.' | b'-') && b.get(i + 1).is_some_and(u8::is_ascii_digit) && n > 0 {
            i += 1;
        } else {
            break;
        }
    }
    (n, i)
}

/// True when the line holds a phone number: international `+<digits>` (8 to 15 digits, E.164) or national French
/// `0[1-9]` + 8 digits (`06 12 34 56 78`, `0612345678`, `06.12.34.56.78`), as a whole word.
/// Never: a longer digit run (an id, a timestamp), a version or a decimal (`+0.5`, `1.2.3`).
pub fn has_phone(line: &str) -> bool {
    let b = line.as_bytes();
    (0..b.len()).any(|i| {
        if i > 0 && (word(b[i - 1]) || matches!(b[i - 1], b'+' | b'.' | b'-' | b'/')) {
            return false;
        }
        let (start, plus) = if b[i] == b'+' { (i + 1, true) } else { (i, false) };
        if !b.get(start).is_some_and(u8::is_ascii_digit) || (!plus && b[start] != b'0') {
            return false;
        }
        let (n, end) = phone_digits(b, start);
        if b.get(end).is_some_and(|c| word(*c)) {
            return false;
        }
        if plus {
            b[start] != b'0' && (8..=15).contains(&n)
        } else {
            // `0123456789` is the digit alphabet of a parser or a test, never a number someone answers.
            n == 10 && b.get(start + 1).is_some_and(|c| (b'1'..=b'9').contains(c)) && !line[start..end].starts_with("0123456789")
        }
    })
}

/// Lines (1-based) holding a phone number.
pub fn phones(text: &str) -> Vec<usize> {
    text.lines().enumerate().filter(|(_, l)| has_phone(l)).map(|(i, _)| i + 1).collect()
}

/// True when the line holds an IBAN (ISO 13616): 2 capital letters, 2 check digits, 11 to 30 letters or digits,
/// optionally in groups of 4 separated by one space, AND its mod-97 check equals 1 (the shape alone is not enough).
pub fn has_iban(line: &str) -> bool {
    let b = line.as_bytes();
    (0..b.len().saturating_sub(15)).any(|i| {
        if i > 0 && word(b[i - 1]) {
            return false;
        }
        if !(b[i].is_ascii_uppercase() && b[i + 1].is_ascii_uppercase() && b[i + 2].is_ascii_digit() && b[i + 3].is_ascii_digit()) {
            return false;
        }
        let mut s: Vec<u8> = b[i..i + 4].to_vec();
        let mut j = i + 4;
        while j < b.len() && s.len() < 34 {
            if b[j].is_ascii_uppercase() || b[j].is_ascii_digit() {
                s.push(b[j]);
                j += 1;
            } else if b[j] == b' ' && b.get(j + 1).is_some_and(|c| c.is_ascii_uppercase() || c.is_ascii_digit()) {
                j += 1;
            } else {
                break;
            }
        }
        if s.len() < 15 || b.get(j).is_some_and(|c| word(*c)) {
            return false;
        }
        let rotated = s[4..].iter().chain(&s[..4]);
        let rest = rotated.fold(0u32, |r, c| {
            if c.is_ascii_digit() { (r * 10 + u32::from(c - b'0')) % 97 } else { (r * 100 + u32::from(c - b'A') + 10) % 97 }
        });
        rest == 1
    })
}

/// Lines (1-based) holding an IBAN.
pub fn ibans(text: &str) -> Vec<usize> {
    text.lines().enumerate().filter(|(_, l)| has_iban(l)).map(|(i, _)| i + 1).collect()
}

/// Lines (1-based) holding one of the terms as a whole folded word.
pub fn term_lines(text: &str, terms: &[String]) -> Vec<usize> {
    // Terms folded ONCE, the whole text folded ONCE: a file without any term never pays the line loop
    // (folding every line for every term cost seconds on a 600-file repository).
    let folded: Vec<String> = terms.iter().map(|t| fold(t)).filter(|f| f.trim().len() >= 3).collect();
    let whole = fold(text);
    if !folded.iter().any(|f| whole.contains(f.as_str())) {
        return Vec::new();
    }
    let lines: Vec<usize> = text.lines().enumerate().filter(|(_, l)| {
        let l = fold(l);
        folded.iter().any(|f| l.contains(f.as_str()))
    }).map(|(i, _)| i + 1).collect();
    // A term split over two lines is still a leak (the Node scanner matched the whole text): line 1 then.
    if lines.is_empty() { vec![1] } else { lines }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phones_are_numbers_not_ids() {
        for l in ["call 06 12 34 56 78", "tel:0612345678", "06.12.34.56.78.", "+33 6 12 34 56 78", "+1 415 555 0132", "(+44 20 7946 0958)"] {
            assert!(has_phone(l), "{l}");
        }
        for l in ["id 06123456789", "1733651234", "v1.2.3", "+0.5", "x0612345678", "port 8080", "0612345678abc", "2026-12-08", "+12345", "06 12 34", "const D: &str = \"0123456789\";"] {
            assert!(!has_phone(l), "{l}");
        }
        assert_eq!(phones("a\nb 06 12 34 56 78\n"), vec![2]);
    }

    #[test]
    fn ibans_need_their_check_digits() {
        for l in ["FR76 3000 6000 0112 3456 7890 189", "iban: DE89370400440532013000.", "GB82 WEST 1234 5698 7654 32"] {
            assert!(has_iban(l), "{l}");
        }
        for l in ["FR77 3000 6000 0112 3456 7890 189", "AB12 CDEF GHIJ KLMN", "SHA256 abc", "XFR76300060000112345678901890"] {
            assert!(!has_iban(l), "{l}");
        }
        assert_eq!(ibans("x\nDE89370400440532013000\n"), vec![2]);
    }

    #[test]
    fn folding_strips_diacritics_case_and_separators() {
        assert_eq!(LATIN_1.chars().count(), 64);
        assert_eq!(LATIN_A.chars().count(), 128);
        assert_eq!(fold("Ren\u{e9}e  Dupr\u{e9}_Ma\u{c7}on"), " renee dupre macon ");
        assert_eq!(fold("Wa\u{142}\u{119}sa \u{17d}i\u{17e}ek"), " walesa zizek ");
        assert_eq!(fold("e\u{301}cole"), " ecole ");
    }

    #[test]
    fn whole_words_only() {
        let t = vec!["Jane Doe".to_string(), "ab".to_string(), "Andre".to_string()];
        assert_eq!(words_in("by jane-doe, 2026", &t), vec!["Jane Doe"]);
        assert_eq!(words_in("Andr\u{e9} wrote", &t), vec!["Andre"]);
        assert!(words_in("janedoe ab sandrei", &t).is_empty());
    }

    #[test]
    fn identity_skips_generic_accounts() {
        // Paths built at run time: written whole, they would redden this repository's machine-path gate.
        assert_eq!(identity(Some("runner"), Some(&format!("/{}/runner", "home"))), Vec::<String>::new());
        assert_eq!(identity(Some("jdoe"), Some(&format!("{}:\\x\\jdoe", "C"))), vec!["jdoe".to_string()]);
        assert_eq!(identity(Some("ab"), Some("/x/jane")), vec!["jane".to_string()]);
    }

    #[test]
    fn emails_follow_rfc_2606() {
        let a = format!("mail {}@{}.fr here", "jane.doe", "societe-durand");
        assert!(has_email(&a), "a hyphenated domain is still caught");
        assert!(!has_email(&format!("{}@{}.org", "x", "example")));
        assert!(!has_email(&format!("{}@{}.com", "x", "test")));
        assert!(!has_email(&format!("{}@acme.{}", "billing", "example")));
        assert!(!has_email(&format!("{}@host.{}", "x", "invalid")));
        assert!(has_email(&format!("{}@{}.examples", "x", "acme")), "only the exact reserved TLD passes");
        assert!(!has_email("a@b.c and @handle and git@host"));
        assert!(has_email(&format!("{}@{}.io", "a", "b")));
        assert!(!has_email("systemctl enable getty@tty1.service serial-getty@ttyS0.service.d"));
        assert!(!has_email("de_DE@euro.utf8 de_DE@euro.UTF-8"));
    }

    #[test]
    fn fleet_ips_are_the_cgnat_block_only() {
        assert!(has_fleet_ip(&format!("ssh {}.{}.7.8 now", 100, 64)));
        assert!(has_fleet_ip(&format!("({}.{}.255.1)", 100, 127)));
        assert!(!has_fleet_ip(&format!("{}.{}.7.8", 100, 63)));
        assert!(!has_fleet_ip(&format!("{}.{}.7.8", 100, 128)));
        assert!(!has_fleet_ip(&format!("1{}.{}.7.8", 100, 64)));
        assert!(!has_fleet_ip(&format!("{}.{}.7.8000", 100, 64)));
        assert!(!has_fleet_ip("203.0.113.5 192.0.2.1 127.0.0.1"));
    }
}
