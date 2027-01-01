//! The ONE door that signals a process or a process group (Unix): the kernel's own call, never the `kill` program.
//!
//! WARNING: NEVER `Command::new("kill")` for a group. The program of Ubuntu 24.04 (procps 4.0.4) reads
//! `kill -KILL -1398999` as `-1`, EVERY process of the machine (2026-12-23: a server ended twice, as root). The same
//! rule lives in admit (`admit::end_group`): two copies on purpose, assay has no dependency. Shared gate `group-kill`.
#[cfg(unix)]
pub const KILL: i32 = 9;
#[cfg(unix)]
pub const TERM: i32 = 15;
/// Holds a program where it is, and lets it go on: numbers Linux and macOS do not share.
#[cfg(unix)]
pub const STOP: i32 = if cfg!(target_os = "linux") { 19 } else { 17 };
#[cfg(unix)]
pub const CONT: i32 = if cfg!(target_os = "linux") { 18 } else { 19 };

/// What a signal is sent to: `pid`, or the group it leads (a negative number, kill(2)). `None` = refused: 0 is the
/// caller's OWN group, -1 every process, and a number too big for a pid would turn negative.
#[cfg(any(unix, test))]
fn target(pid: u32, group: bool) -> Option<i32> {
    let pid = i32::try_from(pid).ok().filter(|p| *p > 1)?;
    Some(if group { -pid } else { pid })
}

/// Signals the whole group led by `leader`, and only it. `false`: nothing was signalled.
#[cfg(unix)]
pub fn group(leader: u32, sig: i32) -> bool {
    target(leader, true).is_some_and(|t| send(t, sig))
}

/// Signals one process. `false`: nothing was signalled.
#[cfg(unix)]
pub fn one(pid: u32, sig: i32) -> bool {
    target(pid, false).is_some_and(|t| send(t, sig))
}

#[cfg(unix)]
fn send(target: i32, sig: i32) -> bool {
    unsafe extern "C" {
        fn kill(pid: i32, sig: i32) -> i32;
    }
    // SAFETY: a plain system call; `target` never yields 0 nor -1.
    unsafe { kill(target, sig) == 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_signal_never_targets_everyone_nor_the_caller_itself() {
        for pid in [0, 1, u32::MAX, 1 << 31, (1 << 31) + 1] {
            assert_eq!((target(pid, true), target(pid, false)), (None, None), "{pid}");
        }
        assert_eq!(target(1_398_999, true), Some(-1_398_999), "the whole number, never its first digit");
        assert_eq!(target(2, false), Some(2));
    }
}
