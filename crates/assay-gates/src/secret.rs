//! SECRET: an access token or a private key written in a tracked file. Whoever reads the repository holds the account,
//! and removing the line later changes nothing: history keeps it, the secret must be revoked.
//! Judged on SHAPES their issuers publish (a fixed prefix, then a long random body), never on a word such as
//! `password`: a pattern, a placeholder (`ghp_xxxx`) or a header quoted alone in code is no secret, so no exception is owed.
//! WARNING: a finding names the line, NEVER the value. Prefixes stand here without a body: this file passes itself.

/// (prefix, shortest body) of the tokens whose issuer gives them a fixed prefix.
const TOKENS: [(&str, usize); 21] = [
    ("ghp_", 36), ("gho_", 36), ("ghu_", 36), ("ghs_", 36), ("ghr_", 36), ("github_pat_", 40), ("glpat-", 20), ("npm_", 36),
    ("sk-ant-", 40), ("sk-proj-", 40), ("xai-", 40), ("hf_", 30), ("AIza", 35), ("AKIA", 16), ("sk_live_", 20), ("rk_live_", 20),
    ("whsec_", 24), ("xoxb-", 20), ("xoxp-", 20), ("tskey-", 20), ("dop_v1_", 40),
];

/// A body with fewer different characters is a placeholder, never a random value.
const MIN_DISTINCT: usize = 10;

/// Lines after a private key's header where its body starts (an armoured key carries a few headers and a blank line first).
const KEY_BODY_WITHIN: usize = 4;

fn body_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'-'
}

/// Random enough to be a value: a digit, a letter, and many different characters.
fn random(body: &[u8]) -> bool {
    let distinct = body.iter().collect::<std::collections::HashSet<_>>().len();
    distinct >= MIN_DISTINCT && body.iter().any(u8::is_ascii_digit) && body.iter().any(u8::is_ascii_alphabetic)
}

/// Does the line hold a token: a known prefix starting a word, then a body long and random enough?
pub fn has_token(line: &str) -> bool {
    let b = line.as_bytes();
    TOKENS.iter().any(|(prefix, least)| {
        line.match_indices(prefix).any(|(i, _)| {
            let starts = i == 0 || !b[i - 1].is_ascii_alphanumeric();
            let rest = &b[i + prefix.len()..];
            let body = &rest[..rest.iter().take_while(|c| body_char(**c)).count()];
            starts && body.len() >= *least && random(body)
        })
    })
}

/// Does the text hold a run of base 64 as long as a key's line?
fn key_body(text: &str) -> bool {
    text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '+' || c == '/')).any(|run| run.len() >= 40 && random(run.as_bytes()))
}

/// Lines (1-based) holding a token, or the header of a private key whose body follows (on the next lines, or on the
/// same one when the key is kept as a quoted string).
pub fn findings(text: &str) -> Vec<usize> {
    let lines: Vec<&str> = text.lines().collect();
    let key = |i: usize| {
        let Some((_, after)) = lines[i].split_once("-----BEGIN ") else { return false };
        after.contains("PRIVATE KEY") && (key_body(after) || lines[i + 1..].iter().take(KEY_BODY_WITHIN).any(|l| key_body(l)))
    };
    (0..lines.len()).filter(|i| has_token(lines[*i]) || key(*i)).map(|i| i + 1).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A made-up body of `n` characters, built here so that no secret shape is ever written in this file.
    fn body(n: usize) -> String {
        "a1B2c3D4e5F6g7H8i9J0".chars().cycle().take(n).collect()
    }

    #[test]
    fn every_known_token_is_red_at_its_length_and_not_below() {
        for (prefix, least) in TOKENS {
            assert!(has_token(&format!("KEY=\"{prefix}{}\"", body(least))), "{prefix}");
            assert!(!has_token(&format!("KEY=\"{prefix}{}\"", body(least - 1))), "{prefix} too short");
        }
        assert!(has_token(&format!("{}{}", "ghp_", body(36))), "at the start of a line");
    }

    #[test]
    fn a_pattern_a_placeholder_or_a_word_is_no_secret() {
        for innocent in [
            format!("ghp_{}", "x".repeat(40)),
            "grep -E 'ghp_[A-Za-z0-9]{36}|sk-ant-[A-Za-z0-9_-]+'".to_string(),
            format!("task_{}{}", "hf_", "onlylettersinthisverylongidentifiername"),
            format!("{}{}", "ghp_", "1234567890".repeat(4)),
            format!("aghp_{}", body(36)),
            "password = os.environ[\"TOKEN\"]".to_string(),
        ] {
            assert!(!has_token(&innocent), "{innocent}");
        }
    }

    #[test]
    fn a_private_key_is_red_with_its_body_and_its_header_alone_is_not() {
        let head = format!("{}BEGIN OPENSSH PRIVATE KEY{}", "-----", "-----");
        assert_eq!(findings(&format!("x\n{head}\n{}\n", body(64))), [2]);
        assert_eq!(findings(&format!("k = \"{head}\\n{}\"", body(64))), [1], "kept as one quoted string");
        assert_eq!(findings(&format!("{head}\nVersion: 1\nComment: c\n\n{}\n", body(64))), [1], "after the armour's own headers");
        assert!(findings(&format!("{head}\na\nb\nc\nd\n{}\n", body(64))).is_empty(), "a long word far below is no body");
        assert!(findings(&format!("if text.contains(\"{head}\") {{\n    refuse();\n}}\n")).is_empty(), "a detector quotes the header");
        assert!(findings(&format!("{}\n{}\n", head.replace("PRIVATE", "PUBLIC"), body(64))).is_empty());
        assert_eq!(findings(&format!("a\nb {}{}\n", "github_pat_", body(60))), [2]);
    }
}
