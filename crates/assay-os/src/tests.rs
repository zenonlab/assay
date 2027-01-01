//! The tests of what this crate knows of the operating system.

use super::*;

/// The limit of a run whose program must first START and write its wait report. DECLARED: a new process has no deadline;
/// at 300 ms a loaded machine cut the run before its first line, and the test accused the door (2026-12-23).
const REPORT_WRITTEN_MS: u64 = 2_000;

/// A command that only lasts `s` seconds and succeeds, by the system's own timer. WARNING: never `ping` (gate
/// `network-rest`): the machine's IPv4 loopback lost every packet for a day, 3 s became more than 9 (2026-12-23).
fn rest(s: u32) -> String {
    static NAMES: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = NAMES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    if cfg!(windows) { format!("waitfor /t {s} assayrest{}x{n} & exit 0", std::process::id()) } else { format!("sleep {s}") }
}

fn sh() -> Vec<String> {
    if cfg!(windows) { vec!["cmd".into(), "/C".into()] } else { vec!["sh".into(), "-c".into()] }
}

/// WARNING: EVERY test of this crate that starts a process or reads a lock takes this first (`tree`, `pace` too): such
/// tests NEVER run at the same time. A program started meanwhile also inherits a neighbour's inheritable pipe
/// (Windows, 2026-12-23: the detached run accused of holding its caller's pipe for 2.4 s). A `flock`
/// belongs to the open file description; a child forked by a neighbour test holds a copy of it until
/// its `exec`, so a lock just dropped is still held for that instant (macOS CI, 2026-12-04: the lock
/// test red once, green before and after on the same code). Not a bench defect: a bench holds its
/// lock while it starts commands, and a refused second bench is the intended answer.
static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub(crate) fn serial() -> std::sync::MutexGuard<'static, ()> {
    SERIAL.lock().unwrap_or_else(|e| e.into_inner())
}

/// C31 (spec/Stop.tla): an ended run keeps its number until it is collected. Sabotage: collecting in place.
/// 2026-12-23: a bench whose own binary was replaced while it ran started its queue under a dead name.
#[test]
fn a_program_replaced_while_it_runs_starts_again_from_its_path() {
    let p = |s: &str| std::path::PathBuf::from(s);
    let only = |there: &'static str| move |q: &std::path::Path| q == std::path::Path::new(there);
    assert_eq!(replaced_exe(p("/bin/assay (deleted)"), only("/bin/assay")), p("/bin/assay"), "the file put in its place");
    assert_eq!(replaced_exe(p("/bin/assay"), only("/bin/assay")), p("/bin/assay"));
    assert_eq!(replaced_exe(p("/bin/x (deleted)"), only("/bin/x (deleted)")), p("/bin/x (deleted)"), "a file really named so");
    assert_eq!(replaced_exe(p("/bin/gone (deleted)"), |_| false), p("/bin/gone (deleted)"), "nothing in its place: the refusal names it");
}

#[test]
fn a_service_without_home_finds_the_home_of_its_account() {
    let p = |s: &str| Some(std::path::PathBuf::from(s));
    assert_eq!(home_of(p("/named"), || p("/account")), p("/named"));
    assert_eq!(home_of(None, || p("/account")), p("/account"), "no variable: the system's answer");
    assert_eq!(home_of(p(""), || p("/account")), p("/account"), "an empty variable names no folder");
    assert_eq!(home_of(None, || p("")), None);
}

#[test]
fn an_ended_run_keeps_its_number_until_it_is_collected() {
    let _s = serial();
    #[cfg(unix)]
    let mut c = Command::new("sh").args(["-c", "exit 3"]).spawn().unwrap();
    #[cfg(windows)]
    let mut c = Command::new("cmd").args(["/C", "exit 3"]).spawn().unwrap();
    wait_keeping_number(&mut c).unwrap();
    #[cfg(unix)]
    assert!(Command::new("kill").args(["-0", &c.id().to_string()]).status().unwrap().success(), "a zombie: the number is still the run's");
    assert_eq!(c.wait().unwrap().code(), Some(3), "collected afterwards, with its own code");
}

/// Sabotage: a timed-out run, or one without a code, counted green.
#[test]
fn only_exit_zero_within_the_limit_is_success() {
    let r = |code, timed_out| Ran { code, timed_out, millis: 0, short_of_cores: None, called_off: false, output: String::new() };
    assert!(r(Some(0), false).ok());
    assert!(!r(Some(1), false).ok());
    assert!(!r(Some(0), true).ok(), "stopped by its limit: never a success");
    assert!(!r(None, false).ok(), "killed by a signal: never a success");
}

#[test]
fn a_run_reports_code_output_and_time() {
    let _s = serial();
    let d = std::env::temp_dir();
    // CARGO_MANIFEST_DIR: given by cargo to every test it runs, so this test's caller always has it.
    let var = "CARGO_MANIFEST_DIR";
    assert!(std::env::var(var).is_ok(), "this test needs {var} from its caller");
    let seen = |without: &[&str], env: &[(String, String)]| {
        let line = if cfg!(windows) { format!("if defined {var} (echo seen %{var}%) else (echo hidden)") } else { format!("if test -n \"${var}\"; then echo seen ${var}; else echo hidden; fi") };
        run_without(without, &sh(), &line, &d, env, Duration::from_secs(20)).unwrap().output
    };
    assert!(seen(&[], &[]).starts_with("seen"), "a caller's variable reaches the command");
    assert!(seen(&[var], &[]).starts_with("hidden"), "a variable kept from the command never reaches it");
    assert!(seen(&[var], &[(var.into(), "given".into())]).starts_with("seen given"), "what the run names wins");
    let r = run(&sh(), "echo hello && exit 3", &d, &[("ASSAY_X".into(), "1".into())], Duration::from_secs(20)).unwrap();
    assert_eq!(r.code, Some(3));
    assert!(!r.timed_out);
    assert!(r.output.contains("hello"), "{}", r.output);
}

#[test]
fn the_limit_stops_the_tree() {
    let _s = serial();
    let d = std::env::temp_dir();
    let line = rest(30);
    let r = run(&sh(), &line, &d, &[], Duration::from_millis(300)).unwrap();
    assert!(r.timed_out, "{r:?}");
    assert!(r.millis < 10_000, "stopped late: {} ms", r.millis);
    let held = r.output.split("still running: ").nth(1).unwrap_or_default();
    assert!(r.output.contains("cut at its limit: ") && held.to_lowercase().contains(line.split(' ').next().unwrap()), "{}", r.output);
}

/// Sabotages: a wanted run ended, an unwanted one left to its end, what it holds elsewhere never given back (killed
/// before it could), the question asked at every turn of the wait instead of every `CALL_OFF_LOOK` (it reads files).
#[test]
fn a_run_no_longer_wanted_is_asked_to_end_and_says_so() {
    let _s = serial();
    let d = std::env::temp_dir();
    let limit = Duration::from_secs(25);
    let (asked, start) = (std::cell::Cell::new(0u128), Instant::now());
    let still = || {
        asked.set(asked.get() + 1);
        true
    };
    let kept = run_while(&still, &[], &sh(), &rest(2), &d, &[], limit).unwrap();
    let most = start.elapsed().as_millis() / CALL_OFF_LOOK.as_millis();
    assert_eq!((kept.code, kept.called_off), (Some(0), false), "{kept:?}");
    assert!((1..=most).contains(&asked.get()), "asked {} times, {most} at most", asked.get());
    let ended = run_while(&|| false, &[], &sh(), &rest(20), &d, &[], limit).unwrap();
    assert!(ended.called_off && !ended.timed_out && !ended.ok() && ended.code.is_none(), "{ended:?}");
    assert!(ended.millis < 10_000, "ended late: {} ms", ended.millis);
    #[cfg(unix)]
    {
        // The shell that carries the line ends at once; the program it started gives its own back a little later.
        // It says itself that it listens, and only then is it asked to end (2027-01-01, a slow Mac: asked after one second,
        // before its `trap` was read, it died without a word).
        let listens = d.join(format!("assay-listens-{}", std::process::id()));
        let _ = std::fs::remove_file(&listens);
        let line = format!("sh -c 'trap \"{}; echo given back; exit\" TERM; : > \"{}\"; {}'; true", rest(1), listens.display(), rest(20));
        let polite = run_while(&|| !listens.exists(), &[], &sh(), &line, &d, &[], limit).unwrap();
        let _ = std::fs::remove_file(&listens);
        assert!(polite.called_off && polite.output.contains("given back"), "{polite:?}");
        assert!(polite.millis < 10_000, "waited past the end of the whole group: {} ms", polite.millis);
        // Asked at 1 s, its own end takes 1 s more: back at once = the shell's end taken for everyone's.
        assert!(polite.millis >= 1_900, "did not wait for the program the shell started: {} ms", polite.millis);
    }
}

#[test]
fn a_cut_says_how_much_of_the_time_was_a_wait_at_the_door() {
    assert_eq!(cut_line(60_000, 75_000, 15_000, &["rustc a".into(), "cc b".into()], None), "\ncut at its limit: 75000 ms elapsed, 15000 ms of them waiting at the memory door (taken off), limit 60000 ms, still running: rustc a | cc b\n");
    assert!(cut_line(1, 2, 0, &[], Some((1, 7))).ends_with("limit 1 ms, LOAD: 1 core(s) granted of the 7 it asked, still running: unknown\n"));
}

/// 2026-12-13: a bench step was cut at its 60 s limit while its build only waited at the memory door.
#[test]
fn a_wait_the_door_reports_is_taken_off_the_limit() {
    let _s = serial();
    let d = std::env::temp_dir();
    // An open wait since 1970: the run is never cut while it lasts, and ends by itself.
    let line = if cfg!(windows) { format!("(echo wait t 0)>%ADMIT_WAIT_REPORT% & {}", rest(3)) } else { format!("echo 'wait t 0' > \"$ADMIT_WAIT_REPORT\"; {}", rest(3)) };
    let r = run(&sh(), &line, &d, &[], Duration::from_millis(REPORT_WRITTEN_MS)).unwrap();
    assert!(!r.timed_out && r.code == Some(0), "cut during a reported wait: {r:?}");
    assert_eq!(r.millis, 0, "the wait is not the run's own time");
}

/// Sabotages: a full grant read as short, a finished run called short, the grant never said.
#[test]
fn a_run_cut_short_of_cores_says_the_grant_and_a_finished_one_never_does() {
    let _s = serial();
    assert_eq!(short_of_cores("wait t 0\ncores 7 7\ncores 1 7\r\ndone t 5\n"), Some((1, 7)));
    assert_eq!(short_of_cores("cores 4 7\ncores 3 6\n"), Some((3, 6)), "half is short, more than half is not");
    for none in ["", "cores 7 7\n", "cores 4 7\n", "cores 11 12\n", "cores 0 0\n", "cores 9 7\n", "cores 1\n", "cores a 7\n", "cores 1 7 9\n", "wait 1 7\n"] {
        assert_eq!(short_of_cores(none), None, "{none:?}");
    }
    assert_eq!(waited_ms("wait t 0\ncores 1 7\ndone t 5\n", 9), 5, "the wait is read beside it");
    let d = std::env::temp_dir();
    let given = if cfg!(windows) { "(echo cores 1 7)>%ADMIT_WAIT_REPORT%" } else { "echo 'cores 1 7' > \"$ADMIT_WAIT_REPORT\"" };
    let slow = if cfg!(windows) { format!("{given}& {}", rest(30)) } else { format!("{given}; {}", rest(30)) };
    let r = run(&sh(), &slow, &d, &[], Duration::from_millis(REPORT_WRITTEN_MS)).unwrap();
    assert!(r.timed_out && r.short_of_cores == Some((1, 7)) && r.output.contains("LOAD: 1 core(s) granted of the 7"), "{r:?}");
    let r = run(&sh(), given, &d, &[], Duration::from_secs(20)).unwrap();
    assert!(r.ok() && r.short_of_cores.is_none(), "{r:?}");
}

#[test]
fn a_wait_report_counts_closed_and_open_waits_and_the_limit_grows_by_them() {
    let r = "wait 7-1 1000\nwait 8-2 1500\ndone 7-1 4000\n";
    assert_eq!(waited_ms(r, 5000), 3000 + 3500, "one closed, one open up to now");
    assert_eq!(waited_ms(&format!("{r}done 8-2 2500\r\n"), 9000), 3000 + 1000, "both closed (a CR tolerated)");
    assert_eq!(waited_ms("done 9-9 100\nwait x\nnoise 1 2\nwait 1-1 10 extra\n", 50), 0, "unmatched and malformed lines count nothing");
    assert_eq!(waited_ms("wait 1-1 100\n", 50), 0, "a clock that went back never underflows");
    assert_eq!(waited_ms("wait a 1000\ndone b 5000\n", 6000), 5000, "a done closes its own request's wait only");
    let s = Duration::from_secs;
    assert!(within_limit(s(70), s(60), s(15)));
    assert!(!within_limit(s(75), s(60), s(15)), "exactly the limit plus the waits: over");
    assert!(!within_limit(s(61), s(60), s(0)));
}

#[test]
fn the_lock_is_exclusive_and_released_on_drop() {
    let _s = serial();
    let p =std::env::temp_dir().join(format!("assay-lock-{}", std::process::id()));
    let a = try_lock(&p).unwrap();
    assert!(a.is_some());
    assert!(try_lock(&p).unwrap().is_none(), "second holder refused");
    drop(a);
    assert!(try_lock(&p).unwrap().is_some());
    let _ = std::fs::remove_file(&p);
}

#[test]
fn terminate_ends_a_process_and_its_lock_comes_back() {
    let _s = serial();
    let mut c = if cfg!(windows) { Command::new("ping") } else { Command::new("sleep") };
    if cfg!(windows) { c.args(["-n", "30", "127.0.0.1"]) } else { c.arg("30") };
    let mut child = c.stdout(Stdio::null()).spawn().unwrap();
    let start = Instant::now();
    terminate(child.id()).unwrap();
    child.wait().unwrap();
    assert!(start.elapsed() < Duration::from_secs(10), "not ended: {:?}", start.elapsed());
    let p = std::env::temp_dir().join(format!("assay-wait-{}", std::process::id()));
    drop(lock(&p).unwrap());
    assert!(try_lock(&p).unwrap().is_some(), "a waited lock is released on drop");
    let _ = std::fs::remove_file(&p);
}

#[test]
fn an_empty_shell_is_refused() {
    assert!(run(&[], "x", Path::new("."), &[], Duration::from_secs(1)).unwrap_err().contains("shell"));
    assert!(now() > 1_700_000_000);
}

mod held_tests {
    use super::*;

    #[test]
    fn a_lock_is_held_while_its_holder_lives_and_free_after() {
        let _s = serial();
        let p = std::env::temp_dir().join(format!("assay-held-{}.lock", std::process::id()));
        assert_eq!(held(&p), Some(false), "nobody holds it");
        let holder = lock(&p).unwrap();
        assert_eq!(held(&p), Some(true));
        assert!(!released_within(&p, Duration::from_millis(200)), "still held at the limit: never « released »");
        drop(holder);
        assert!(released_within(&p, Duration::from_secs(5)), "released once its holder is gone");
        assert_eq!(held(&p.join("no-such-dir").join("x.lock")), None, "unreadable is never « free »");
        let _ = std::fs::remove_file(&p);
    }
}

mod tree_tests {
    use super::*;

    /// A child that started a grandchild: ending the TREE ends both. The grandchild holds the output pipe, so the read
    /// ends only when it is gone too. Red with the root alone ended (`terminate`): the read waits for the grandchild.
    /// Unix: the grandchild leads its OWN group (`set -m`), as each command of an `assay` under the run does: red with
    /// the root's group alone ended.
    #[test]
    fn ending_a_tree_ends_the_programs_its_root_started() {
        let _s = serial();
        #[cfg(unix)]
        let mut c = { let mut c = Command::new("sh"); c.args(["-c", "set -m; sleep 30 & echo up; wait"]); c };
        #[cfg(windows)]
        let mut c = { let mut c = Command::new("cmd"); c.args(["/c", "powershell", "-NoProfile", "-Command", "'up';[Threading.Thread]::Sleep(30000)"]); c };
        c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
        own_tree(&mut c);
        let mut child = c.spawn().unwrap();
        let mut out = child.stdout.take().unwrap();
        // The grandchild exists once the first bytes arrive (Unix: `echo` after the background one; Windows: its
        // own first line): no delay guessed.
        let mut first = [0u8; 1];
        assert_eq!(std::io::Read::read(&mut out, &mut first).unwrap(), 1);
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut v = Vec::new();
            let _ = std::io::Read::read_to_end(&mut out, &mut v);
            let _ = tx.send(());
        });
        terminate_tree(child.id()).unwrap();
        let _ = child.wait();
        // Bounded: 10 s declared, the grandchild would hold the pipe for about 30 s.
        assert!(rx.recv_timeout(Duration::from_secs(10)).is_ok(), "a program the root started is still running");
    }
}

mod detach_tests {
    use super::*;

    #[test]
    fn a_detached_run_has_a_hidden_console_never_none() {
        assert_eq!(DETACH_FLAGS_WINDOWS & CREATE_NO_WINDOW, CREATE_NO_WINDOW, "hidden console, inherited by children");
        assert_eq!(DETACH_FLAGS_WINDOWS & DETACHED_PROCESS, 0, "no console = one visible window per child");
        assert_eq!(DETACH_FLAGS_WINDOWS & CREATE_NEW_PROCESS_GROUP, CREATE_NEW_PROCESS_GROUP, "no Ctrl+C from the terminal");
    }

    /// `assay start` read by a shell: assay's output is an INHERITABLE pipe its reader reads to the end; the detached
    /// run must not keep it open. Red with `keep_own_std_handles_from_children` removed: the read ends with the run (4 s).
    #[cfg(windows)]
    #[test]
    fn a_detached_run_never_keeps_the_output_pipe_of_its_caller() {
        let _s = serial();
        use std::io::Read;
        use std::os::windows::io::FromRawHandle;
        #[repr(C)]
        struct Security { len: u32, descriptor: *mut u8, inherit: i32 }
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn CreatePipe(read: *mut isize, write: *mut isize, attributes: *const Security, size: u32) -> i32;
            fn GetStdHandle(which: u32) -> isize;
            fn SetStdHandle(which: u32, handle: isize) -> i32;
        }
        const STD_ERROR: u32 = -12i32 as u32;
        let dir = std::env::temp_dir().join(format!("assay-detach-pipe-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let attributes = Security { len: std::mem::size_of::<Security>() as u32, descriptor: std::ptr::null_mut(), inherit: 1 };
        let (mut read, mut write) = (0isize, 0isize);
        // SAFETY: the pipe's two ends are ours; standard error is swapped for the call only, then put back.
        let before = unsafe {
            assert_ne!(CreatePipe(&mut read, &mut write, &attributes, 0), 0);
            let before = GetStdHandle(STD_ERROR);
            SetStdHandle(STD_ERROR, write);
            before
        };
        let args = ["/d".to_string(), "/c".to_string(), format!("waitfor /t 5 assaydetached{} >nul 2>nul", std::process::id())];
        let pid = detach(Path::new("cmd"), &args, &dir, &dir.join("log"));
        unsafe {
            SetStdHandle(STD_ERROR, before);
            drop(File::from_raw_handle(write as _)); // closes our write end
        }
        pid.expect("the run starts");
        let started = std::time::Instant::now();
        let mut rest = Vec::new();
        // SAFETY: `read` is ours and handed over once.
        let _ = unsafe { File::from_raw_handle(read as _) }.read_to_end(&mut rest);
        let waited = started.elapsed();
        assert!(waited < std::time::Duration::from_secs(2), "the detached run kept its caller's pipe open {waited:?}");
    }
}
