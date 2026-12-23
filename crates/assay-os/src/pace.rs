//! C13: is the MACHINE itself slow now? A fixed piece of work of assay's own (a computation, a program started) timed
//! against its usual time here. Paid on 2026-12-23: the whole PC ran about three times slower for six minutes with no
//! job at the memory door, and a bench ended RED for slowness on every step at once.

use super::{MachineBench, try_lock};
use std::process::{Command, Stdio};
use std::time::Instant;

/// The two pieces, in microseconds: computing, starting a program.
type Pace = [u64; 2];
const PIECES: [&str; 2] = ["computing", "starting a program"];
/// Paces kept, the oldest leaves: bounded, and their middle is the usual one whatever a few slow days wrote.
const KEPT: usize = 15;
/// Fewer kept than this = no usual pace yet: nothing is excused.
const ENOUGH: usize = 5;
/// This many times slower than usual = the machine is slow. Below, it is noise.
const TIMES: u64 = 2;

/// The best of three: one interruption never makes a machine slow.
fn best(work: impl Fn()) -> u64 {
    let timed = |_| {
        let start = Instant::now();
        work();
        (start.elapsed().as_micros() as u64).max(1)
    };
    (0..3).map(timed).min().unwrap_or(1)
}

fn measure() -> Pace {
    let compute = || {
        let mut x = 0x9E37_79B9_7F4A_7C15u64;
        for _ in 0..4_000_000 {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
        }
        std::hint::black_box(x);
    };
    let start = || {
        let mut c = Command::new(if cfg!(windows) { "cmd" } else { "true" });
        c.args(if cfg!(windows) { &["/C", "exit"][..] } else { &[][..] });
        let _ = c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
    };
    [best(compute), best(start)]
}

fn read(text: &str) -> Vec<Pace> {
    let pace = |l: &str| l.split_once(' ').and_then(|(a, b)| Some([a.parse().ok()?, b.parse().ok()?]));
    text.lines().filter_map(pace).collect()
}

/// The kept paces with `now` added, the oldest over `KEPT` gone.
fn kept_after(kept: &str, now: Pace) -> String {
    let mut all = read(kept);
    all.push(now);
    all[all.len().saturating_sub(KEPT)..].iter().map(|p| format!("{} {}\n", p[0], p[1])).collect()
}

/// The name of the load when `now` is `TIMES` times the usual (middle) pace or more, on either piece.
fn slower(kept: &str, now: Pace) -> Option<String> {
    let all = read(kept);
    if all.len() < ENOUGH {
        return None;
    }
    (0..PIECES.len()).find_map(|i| {
        let mut times: Vec<u64> = all.iter().map(|p| p[i]).collect();
        times.sort_unstable();
        let usual = times[times.len() / 2];
        (now[i] >= usual.saturating_mul(TIMES)).then(|| format!("a slow machine ({} takes {} us, usually {usual})", PIECES[i], now[i]))
    })
}

impl MachineBench {
    /// Times the machine once and keeps it (a bench's start). The file is rewritten under its own lock; held by
    /// another bench = that one's pace is enough.
    pub fn keep_pace(&self) {
        if let Ok(Some(_held)) = try_lock(&self.dir.join("pace.lock")) {
            let file = self.dir.join("pace");
            let _ = std::fs::write(&file, kept_after(&std::fs::read_to_string(&file).unwrap_or_default(), measure()));
        }
    }

    /// The machine's slowness NOW, named; None = its usual pace, or none known yet.
    pub fn slow_now(&self) -> Option<String> {
        slower(&std::fs::read_to_string(self.dir.join("pace")).ok()?, measure())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Sabotages: a usual pace called slow; a slow machine excused by nothing; an excuse without enough paces; the mean
    /// instead of the middle (one slow day would hide the next); a file that grows.
    #[test]
    fn a_machine_is_slow_only_at_twice_its_usual_pace() {
        let usual = "100 10\n".repeat(ENOUGH - 1) + "9000 900\n";
        assert_eq!(slower(&usual, [199, 19]), None);
        assert_eq!(slower(&usual, [200, 10]).unwrap(), "a slow machine (computing takes 200 us, usually 100)");
        assert_eq!(slower(&usual, [100, 20]).unwrap(), "a slow machine (starting a program takes 20 us, usually 10)");
        assert_eq!(slower(&"100 10\n".repeat(ENOUGH - 1), [9000, 900]), None, "no usual pace yet");
        let full = (0..KEPT).map(|i| format!("{i} 1\n")).collect::<String>();
        let after = kept_after(&full, [77, 1]);
        assert_eq!((after.lines().count(), after.lines().next(), after.lines().last()), (KEPT, Some("1 1"), Some("77 1")));
        assert_eq!(kept_after("noise\n", [5, 6]), "5 6\n");
    }

    /// Sabotage: `slow_now` or `keep_pace` not measuring (the planted file decides alone).
    #[test]
    fn the_machine_is_timed_against_the_paces_it_kept() {
        let _s = crate::tests::serial();
        let d = std::env::temp_dir().join(format!("assay-pace-{}", std::process::id()));
        let m = super::super::join_machine(&d, "x").unwrap();
        assert_eq!(m.slow_now(), None, "nothing kept yet");
        m.keep_pace();
        let kept = read(&std::fs::read_to_string(d.join("pace")).unwrap());
        assert!(kept.len() == 1 && kept[0].iter().all(|t| *t > 1), "{kept:?}");
        std::fs::write(d.join("pace"), "1 1\n".repeat(ENOUGH)).unwrap();
        assert!(m.slow_now().unwrap().starts_with("a slow machine (computing"));
        std::fs::write(d.join("pace"), "90000000 90000000\n".repeat(ENOUGH)).unwrap();
        assert_eq!(m.slow_now(), None, "usual");
        let _ = std::fs::remove_dir_all(&d);
    }
}
