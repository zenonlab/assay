//! `network-rest`: a script or a test that only wants TIME to pass never pings the machine itself for it. Paid
//! 2026-12-23: Windows lost its IPv4 loopback for a day; a 3 s rest by `ping` lasted more than 9 s and accused the
//! code under test. The system's own timer: `sleep N` (Unix), `waitfor /t N <unused name>` (Windows; `timeout`
//! refuses a redirected input).
//! WARNING: a ping with a COUNT towards the machine itself only; a ping to another host asks a real question.
//! Known, declared: judged per line, so a count and an address written on two lines pass.

/// The machine itself, as a ping names it.
const SELF: [&str; 3] = ["127.0.0.1", "localhost", "::1"];

/// Lines (1-based) of a code file that rest by pinging the machine itself; comments never count.
pub fn findings(path: &str, text: &str) -> Vec<usize> {
    if !crate::size::is_code(path) {
        return Vec::new();
    }
    let comment = |l: &str| ["//", "#", "*", "--"].iter().any(|c| l.trim_start().starts_with(c));
    text.lines().enumerate().filter(|(_, l)| !comment(l) && rests(l)).map(|(i, _)| i + 1).collect()
}

/// The words after `ping` hold a count and the machine itself.
fn rests(line: &str) -> bool {
    let words: Vec<&str> = line.split(|c: char| c.is_whitespace() || "\"'`(),;&|".contains(c)).filter(|w| !w.is_empty()).collect();
    let Some(i) = words.iter().position(|w| ["ping", "ping.exe"].contains(&w.to_ascii_lowercase().as_str())) else { return false };
    let after = &words[i + 1..];
    let counted = after.windows(2).any(|w| ["-n", "/n", "-c"].contains(&w[0]) && w[1].parse::<u32>().is_ok());
    counted && after.iter().any(|w| SELF.contains(w))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resting_by_a_ping_to_oneself_is_red_and_a_real_question_is_not() {
        // Written in pieces: the gate judges this file too.
        let (p, me, name) = ("ping", SELF[0], SELF[1]);
        for red in [format!("x\nlet l = \"{p} -n 4 {me} > NUL\";"), format!("x\n{p}.exe /n 2 {me}"), format!("x\nPING -c 3 {name};"), format!("x\n(\"{p} -n 60\".into(), \"{me}\".into())")] {
            assert_eq!(findings("src/a.rs", &red), [2], "{red}");
        }
        for green in [format!("{p} {me}"), format!("{p} -n 1 example.org"), format!("// {p} -n 4 {me}"), format!("ship{p} -n 4 {me}"), format!("curl -n 4 {me}"), format!("{p} -n x {name}")] {
            assert!(findings("tools/a.sh", &green).is_empty(), "{green}");
        }
        assert!(findings("README.md", &format!("{p} -n 4 {me}")).is_empty(), "prose rests nobody");
    }
}
