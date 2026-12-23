//! THE ONLY OS KNOWLEDGE of assay (contract: one crate, nowhere else): run a command under a time limit
//! and stop ITS OWN process tree, hold a machine-wide lock, start a detached run, read the clock.
//! Every other crate is OS-blind. `std` only: no library.
//! WARNING: a stop is NEVER a wide kill: only the tree this crate started (Unix: its own process group;
//! Windows: `taskkill /T` on its own PID).
//! WARNING: the lock is the KERNEL's (`File::try_lock`): released by the kernel when the holder dies,
//! never a "pid file" that a crash leaves behind.

mod pace;
mod tree;

use std::fs::{File, OpenOptions};
use std::io::Read;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Seconds since 1970.
pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// What a run gives back.
#[derive(Debug)]
pub struct Ran {
    /// `None` = stopped by the time limit (or killed by a signal).
    pub code: Option<i32>,
    pub timed_out: bool,
    pub millis: u64,
    /// stdout then stderr, lossy UTF-8.
    pub output: String,
}

impl Ran {
    /// The run succeeded: exit 0 and not stopped by its limit. The ONE test of success (six call sites wrote it by
    /// hand, two spellings, before 2026-12-10).
    pub fn ok(&self) -> bool {
        self.code == Some(0) && !self.timed_out
    }
}

/// `shell` = the project's interpreter words (assay.conf `shell`, e.g. `sh -c`), then the command line.
fn command(shell: &[String], line: &str) -> Result<Command, String> {
    let (prog, args) = shell.split_first().ok_or("REFUSED: assay.conf `shell` is empty")?;
    let mut c = Command::new(prog);
    c.args(args).arg(line);
    Ok(c)
}

#[cfg(unix)]
fn own_group(c: &mut Command) {
    use std::os::unix::process::CommandExt;
    c.process_group(0);
}
#[cfg(windows)]
fn own_group(c: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    c.creation_flags(CREATE_NEW_PROCESS_GROUP);
}

/// Stops the child's whole tree, and only it.
fn stop_tree(child: &mut Child) {
    #[cfg(unix)]
    let _ = Command::new("kill").arg("-KILL").arg(format!("-{}", child.id())).status();
    #[cfg(windows)]
    let _ = Command::new("taskkill").args(["/T", "/F", "/PID", &child.id().to_string()]).stdout(Stdio::null()).stderr(Stdio::null()).status();
    let _ = child.kill();
    let _ = child.wait();
}

/// The variable the memory door (admit) reads to report its waits: `wait <id> <unix ms>` then `done <id> <unix ms>`.
/// ⚠️ FROZEN format, written by admit (`admit_decide::wait_line`): parsed here by `waited_ms`, never reformed.
pub const WAIT_REPORT_VAR: &str = "ADMIT_WAIT_REPORT";

/// Milliseconds the door's requests waited, as of `now_ms`: closed waits whole, open ones up to now; any other
/// line ignored (a torn append).
pub fn waited_ms(report: &str, now_ms: u64) -> u64 {
    let mut open: Vec<(&str, u64)> = Vec::new();
    let mut total = 0u64;
    for l in report.lines() {
        let w: Vec<&str> = l.trim_end_matches('\r').split(' ').collect();
        let [kind, id, ms] = w[..] else { continue };
        let Ok(ms) = ms.parse::<u64>() else { continue };
        match kind {
            "wait" => open.push((id, ms)),
            "done" => {
                if let Some(i) = open.iter().position(|(o, _)| *o == id) {
                    total = total.saturating_add(ms.saturating_sub(open.swap_remove(i).1));
                }
            }
            _ => {}
        }
    }
    open.iter().fold(total, |t, (_, s)| t.saturating_add(now_ms.saturating_sub(*s)))
}

/// May a run past `limit` go on? Yes while `limit` plus the waits still lies ahead (`elapsed < limit + waited`).
pub fn within_limit(elapsed: Duration, limit: Duration, waited: Duration) -> bool {
    elapsed < limit.saturating_add(waited)
}

/// The wait report of ONE run: a fresh file named to the tree, removed when the run ends.
struct WaitReport {
    path: std::path::PathBuf,
    next_read: Option<Instant>,
}

impl WaitReport {
    fn name(c: &mut Command) -> WaitReport {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("assay-door-wait-{}-{n}", std::process::id()));
        let _ = std::fs::remove_file(&path);
        c.env(WAIT_REPORT_VAR, &path);
        // Across the WSL border (Windows to wsl.exe, or WSL to forge.exe) only what WSLENV lists passes; `/p` translates.
        if cfg!(windows) || Path::new("/proc/sys/fs/binfmt_misc/WSLInterop").exists() {
            let old = std::env::var("WSLENV").unwrap_or_default();
            c.env("WSLENV", if old.is_empty() { format!("{WAIT_REPORT_VAR}/p") } else { format!("{old}:{WAIT_REPORT_VAR}/p") });
        }
        WaitReport { path, next_read: None }
    }

    /// Milliseconds the run's requests waited at the door so far.
    fn waited_ms(&self) -> u64 {
        let now_ms = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
        waited_ms(&std::fs::read_to_string(&self.path).unwrap_or_default(), now_ms)
    }

    /// Past the limit: true while the waits reported so far keep the run within it.
    fn extends(&mut self, start: Instant, limit: Duration) -> bool {
        if self.next_read.is_some_and(|t| Instant::now() < t) {
            return true;
        }
        let ok = within_limit(start.elapsed(), limit, Duration::from_millis(self.waited_ms()));
        // DECLARED time: no kernel event says "the door admitted it"; an open wait grows, re-read once a second.
        self.next_read = ok.then(|| Instant::now() + Duration::from_secs(1));
        ok
    }
}

impl Drop for WaitReport {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// The last line of a run cut at its limit: how long it ran and how much of that the memory door had DECLARED as a
/// wait. 2026-12-22: a step was cut at 60 s beside a refused build, and nothing said whether its wait had counted.
/// `held` = the programs it still ran (`tree::still_running`): a quiet build cut at 60 s said only « no output ».
pub fn cut_line(limit_ms: u64, elapsed_ms: u64, waited_ms: u64, held: &[String]) -> String {
    let held = if held.is_empty() { "unknown".to_string() } else { held.join(" | ") };
    format!("\ncut at its limit: {elapsed_ms} ms elapsed, {waited_ms} ms of them waiting at the memory door (taken off), limit {limit_ms} ms, still running: {held}\n")
}

/// Runs `line` in `dir` through `shell`, stopping its tree after `limit`. Input closed (a test never
/// waits on a keyboard). Output read by threads, so a chatty test never blocks on a full pipe.
pub fn run(shell: &[String], line: &str, dir: &Path, env: &[(String, String)], limit: Duration) -> Result<Ran, String> {
    run_without(&[], shell, line, dir, env, limit)
}

/// `run`, the variables named in `without` kept from the command (then `env` applies: what it names wins).
pub fn run_without(without: &[&str], shell: &[String], line: &str, dir: &Path, env: &[(String, String)], limit: Duration) -> Result<Ran, String> {
    let mut c = command(shell, line)?;
    without.iter().for_each(|v| {
        c.env_remove(v);
    });
    c.current_dir(dir).envs(env.iter().map(|(k, v)| (k, v))).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    own_group(&mut c);
    let mut report = WaitReport::name(&mut c);
    let start = Instant::now();
    let mut child = c.spawn().map_err(|e| format!("REFUSED: cannot start `{}` ({e})", shell.join(" ")))?;
    let pipe = |p: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut b = Vec::new();
            if let Some(mut p) = p {
                let _ = p.read_to_end(&mut b);
            }
            b
        })
    };
    let out = pipe(child.stdout.take().map(|p| Box::new(p) as Box<dyn Read + Send>));
    let err = pipe(child.stderr.take().map(|p| Box::new(p) as Box<dyn Read + Send>));
    let mut timed_out = false;
    let mut held = Vec::new();
    // The child's exit is what we wait for; the poll step only bounds how late the limit is noticed.
    let status = loop {
        if let Some(s) = child.try_wait().map_err(|e| e.to_string())? {
            break Some(s);
        }
        // ⚠️ Time a memory door made the tree WAIT is not the run's: taken off the limit (2026-12-13, a build cut at
        // 60 s while it only waited for room). Read only past the limit, once a second while a wait is open.
        if start.elapsed() >= limit && !report.extends(start, limit) {
            timed_out = true;
            held = tree::still_running(child.id());
            stop_tree(&mut child);
            break None;
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    // The time the run's own work took: a wait at the door is neither its limit's nor its budget's (C13).
    let (elapsed_ms, waited) = (start.elapsed().as_millis() as u64, report.waited_ms());
    let millis = elapsed_ms.saturating_sub(waited);
    drop(report);
    let mut output = String::from_utf8_lossy(&out.join().unwrap_or_default()).into_owned();
    output.push_str(&String::from_utf8_lossy(&err.join().unwrap_or_default()));
    if timed_out {
        output.push_str(&cut_line(limit.as_millis() as u64, elapsed_ms, waited, &held));
    }
    Ok(Ran { code: status.and_then(|s| s.code()), timed_out, millis, output })
}

/// A machine-wide exclusive lock on `path`, held while the value lives. `None` = someone holds it.
pub struct Lock(#[allow(dead_code)] File);

pub fn try_lock(path: &Path) -> Result<Option<Lock>, String> {
    let f = OpenOptions::new().create(true).truncate(false).write(true).open(path).map_err(|e| format!("REFUSED: lock {} ({e})", path.display()))?;
    match f.try_lock() {
        Ok(()) => Ok(Some(Lock(f))),
        Err(std::fs::TryLockError::WouldBlock) => Ok(None),
        Err(std::fs::TryLockError::Error(e)) => Err(format!("REFUSED: lock {} ({e})", path.display())),
    }
}

/// Is the lock on `path` held by a LIVE process? Some(true) held, Some(false) free (its holder is dead or gone: the
/// kernel released it), None unreadable. The ONE reading of a holder (C11 front, C31 detached body), never a
/// `match` on `try_lock` copied at each caller. Asking takes the lock for an instant when free, and gives it back.
pub fn held(path: &Path) -> Option<bool> {
    match try_lock(path) {
        Ok(None) => Some(true),
        Ok(Some(_)) => Some(false),
        Err(_) => None,
    }
}

/// Waits at most `within` for the lock on `path` to be released (its holder ended: the kernel releases it at death),
/// then gives it back. true = released, false = still held at the limit or unreadable. The wait is the kernel's, on a
/// thread, bounded by the limit: never a polling loop, never an endless wait.
pub fn released_within(path: &Path, within: Duration) -> bool {
    let (tx, rx) = std::sync::mpsc::channel();
    let p = path.to_path_buf();
    std::thread::spawn(move || {
        // Taken then given back BEFORE answering: whoever asks next finds it free.
        let ok = lock(&p).is_ok();
        let _ = tx.send(ok);
    });
    rx.recv_timeout(within).unwrap_or(false)
}

#[cfg(test)]
mod held_tests {
    use super::*;

    #[test]
    fn a_lock_is_held_while_its_holder_lives_and_free_after() {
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

/// Same lock, WAITING for the holder to release it (or to die: the kernel releases it then).
pub fn lock(path: &Path) -> Result<Lock, String> {
    let f = OpenOptions::new().create(true).truncate(false).write(true).open(path).map_err(|e| format!("REFUSED: lock {} ({e})", path.display()))?;
    f.lock().map_err(|e| format!("REFUSED: lock {} ({e})", path.display()))?;
    Ok(Lock(f))
}

/// Asks process `pid` to end (Unix SIGTERM, Windows `taskkill /F`). WARNING: call it ONLY on a PID read
/// under proof that this process is the one meant (assay: the holder of a kernel lock it wrote it under),
/// never on a PID guessed or merely remembered.
pub fn terminate(pid: u32) -> Result<(), String> {
    #[cfg(unix)]
    let s = Command::new("kill").arg("-TERM").arg(pid.to_string()).stdout(Stdio::null()).stderr(Stdio::null()).status();
    #[cfg(windows)]
    let s = Command::new("taskkill").args(["/F", "/PID", &pid.to_string()]).stdout(Stdio::null()).stderr(Stdio::null()).status();
    match s {
        Ok(s) if s.success() => Ok(()),
        Ok(s) => Err(format!("cannot end process {pid} (code {:?})", s.code())),
        Err(e) => Err(format!("cannot end process {pid} ({e})")),
    }
}

/// Makes `c` the root of its own process tree, so `terminate_tree` can end it WITH every program it starts (cargo,
/// each test binary): Unix its own process group, Windows nothing (`taskkill /T` follows the parent links).
pub fn own_tree(c: &mut Command) {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        c.process_group(0);
    }
    let _ = c;
}

/// Ends process `pid` and every program it started (C31). `pid` MUST be a process started through `own_tree`
/// (Unix: the leader of its group) and read under the same proof as `terminate`. Ending the root alone would leave
/// its children running (a test binary holding the build lock, a shell holding the log).
pub fn terminate_tree(pid: u32) -> Result<(), String> {
    #[cfg(unix)]
    let s = Command::new("kill").args(["-TERM", "--", &format!("-{pid}")]).stdout(Stdio::null()).stderr(Stdio::null()).status();
    #[cfg(windows)]
    let s = Command::new("taskkill").args(["/F", "/T", "/PID", &pid.to_string()]).stdout(Stdio::null()).stderr(Stdio::null()).status();
    match s {
        Ok(s) if s.success() => Ok(()),
        Ok(s) => Err(format!("cannot end process tree {pid} (code {:?})", s.code())),
        Err(e) => Err(format!("cannot end process tree {pid} ({e})")),
    }
}

#[cfg(test)]
mod tree_tests {
    use super::*;

    /// A child that started a grandchild: ending the TREE ends both. The grandchild holds the output pipe, so the read
    /// ends only when it is gone too. Red with the root alone ended (`terminate`): the read waits for the grandchild.
    #[test]
    fn ending_a_tree_ends_the_programs_its_root_started() {
        #[cfg(unix)]
        let mut c = { let mut c = Command::new("sh"); c.args(["-c", "sleep 30 & echo up; wait"]); c };
        #[cfg(windows)]
        let mut c = { let mut c = Command::new("cmd"); c.args(["/c", "ping -n 30 127.0.0.1"]); c };
        c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
        own_tree(&mut c);
        let mut child = c.spawn().unwrap();
        let mut out = child.stdout.take().unwrap();
        // The grandchild exists once the first bytes arrive (Unix: `echo` after the background one; Windows: ping's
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

/// 🛑 OBLIGATOIRE before a DETACHED child on Windows: Rust creates every child with `bInheritHandles = TRUE`, so every
/// INHERITABLE handle of assay goes with it, whatever its `Stdio`. The pipe assay RECEIVED as its own output (a shell
/// or an agent's tool reading `assay start` to its end) went with the detached run: `assay start` looked finished only
/// when the whole run was (2026-12-20, a mutation pass). Assay's own standard handles are made NOT inheritable first;
/// a child that must inherit them still gets an inheritable duplicate from `Stdio::inherit`. Unix needs nothing: the
/// child's 0, 1, 2 are replaced and every other descriptor Rust opens is close-on-exec. NE PAS retirer : test
/// `a_detached_run_never_keeps_the_output_pipe_of_its_caller`.
#[cfg(windows)]
pub fn keep_own_std_handles_from_children() {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetStdHandle(which: u32) -> isize;
        fn SetHandleInformation(handle: isize, mask: u32, flags: u32) -> i32;
    }
    const HANDLE_FLAG_INHERIT: u32 = 1;
    for which in [-10i32, -11, -12] {
        // SAFETY: plain Win32 calls on this process's own standard handles; an absent handle (0 or -1) is skipped.
        unsafe {
            let h = GetStdHandle(which as u32);
            if h != 0 && h != -1 {
                SetHandleInformation(h, HANDLE_FLAG_INHERIT, 0);
            }
        }
    }
}

/// Waits for `child` to end WITHOUT collecting it: its number stays its own (Unix: a zombie, `waitid` with `WNOWAIT`;
/// Windows: the handle `Child` holds stays open until it is dropped). The caller then does what must happen while
/// the number cannot name another program (C31: `body.pid` removed), and only then collects it with `wait`.
/// WARNING: NEVER replace with `child.wait()` on Unix: it collects the run, and its number may be given to a
/// stranger that `assay stop` would end (spec/Stop.tla, StopOldOrder.cfg).
pub fn wait_keeping_number(child: &mut Child) -> Result<(), String> {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        unsafe extern "C" {
            fn waitid(idtype: i32, id: u32, infop: *mut u64, options: i32) -> i32;
        }
        const P_PID: i32 = 1;
        const WEXITED: i32 = 4;
        #[cfg(target_os = "linux")]
        const WNOWAIT: i32 = 0x0100_0000;
        #[cfg(target_os = "macos")]
        const WNOWAIT: i32 = 0x20;
        // siginfo_t is 128 bytes on Linux and 104 on macOS: 256 bytes, 8-aligned, hold either.
        let mut info = [0u64; 32];
        loop {
            // SAFETY: waitid writes at most sizeof(siginfo_t) bytes into `info`, which is larger.
            let r = unsafe { waitid(P_PID, child.id(), info.as_mut_ptr(), WEXITED | WNOWAIT) };
            if r == 0 {
                return Ok(());
            }
            let e = std::io::Error::last_os_error();
            if e.kind() != std::io::ErrorKind::Interrupted {
                return Err(format!("waitid {} ({e})", child.id()));
            }
        }
    }
    #[cfg(windows)]
    {
        child.wait().map(|_| ()).map_err(|e| e.to_string())
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    {
        let _ = child;
        Err("REFUSED: waiting without collecting is written for Linux, macOS and Windows only".into())
    }
}

/// Starts `program args` DETACHED from this terminal and this process (it outlives both), output to
/// `log`. Returns its PID.
pub fn detach(program: &Path, args: &[String], dir: &Path, log: &Path) -> Result<u32, String> {
    let out = File::create(log).map_err(|e| e.to_string())?;
    let err = out.try_clone().map_err(|e| e.to_string())?;
    let mut c = Command::new(program);
    c.args(args).current_dir(dir).stdin(Stdio::null()).stdout(out).stderr(err);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        c.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(DETACH_FLAGS_WINDOWS);
        keep_own_std_handles_from_children();
    }
    c.spawn().map(|ch| ch.id()).map_err(|e| format!("REFUSED: cannot detach {} ({e})", program.display()))
}

/// Windows creation flags of a detached run: its OWN console, never shown (`CREATE_NO_WINDOW`), in its own
/// process group. 🛑 NEVER `DETACHED_PROCESS`: a process without a console makes Windows open a NEW visible
/// console window for every console program it starts (sh, cargo, every test binary); a mutation run popped
/// a window every two seconds on the user's screen (2026-12-19). A hidden console is inherited by every child,
/// and it is not the terminal's console: closing the terminal still leaves the run alive.
pub const DETACH_FLAGS_WINDOWS: u32 = CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
#[cfg(test)]
const DETACHED_PROCESS: u32 = 0x0000_0008;
const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;

#[cfg(test)]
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
        let args = ["/d".to_string(), "/c".to_string(), "ping -n 5 127.0.0.1 >nul".to_string()];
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

/// The folder where assay keeps state that belongs to the USER, not to a repository (the agent hooks'
/// ledger and reports), by each system's own convention: Windows `%LOCALAPPDATA%\assay`, macOS
/// `~/Library/Application Support/assay`, elsewhere `$XDG_STATE_HOME/assay` or `~/.local/state/assay`.
/// `ASSAY_STATE_HOME` overrides it (tests, a shared machine). `None`: no home is known (refused by name).
pub fn user_state_dir() -> Option<std::path::PathBuf> {
    let var = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(std::path::PathBuf::from);
    if let Some(d) = var("ASSAY_STATE_HOME") {
        return Some(d);
    }
    if cfg!(windows) {
        return var("LOCALAPPDATA").map(|d| d.join("assay"));
    }
    if cfg!(target_os = "macos") {
        return home_path().map(|h| h.join("Library/Application Support/assay"));
    }
    var("XDG_STATE_HOME").map(|d| d.join("assay")).or_else(|| home_path().map(|h| h.join(".local/state/assay")))
}

/// This program's own file, to start it again. 🛑 NEVER `current_exe()` bare: on Linux, once an install has replaced
/// the running file, the kernel names the old one « <path> (deleted) » (2026-12-23: a bench rebuilt assay at its start,
/// then started its background queue by that name: no such program, 89 tests never played). The file now at that path
/// is the one to start.
pub fn own_exe() -> Result<std::path::PathBuf, String> {
    std::env::current_exe().map(|p| replaced_exe(p, |q| q.is_file())).map_err(|e| e.to_string())
}

fn replaced_exe(named: std::path::PathBuf, is_file: impl Fn(&std::path::Path) -> bool) -> std::path::PathBuf {
    let now = named.to_str().and_then(|n| n.strip_suffix(" (deleted)")).map(std::path::PathBuf::from);
    now.filter(|p| !is_file(&named) && is_file(p)).unwrap_or(named)
}

/// The user's home folder: `USERPROFILE` on Windows, `HOME` elsewhere, else what the SYSTEM says of the account.
/// 🛑 NEVER the variable alone: a systemd service has no `HOME` (2026-12-22: the model checker's jar was « absent » in
/// a bench run as a service, present by hand; the step was unknown and stopped the whole bench).
pub fn home_path() -> Option<std::path::PathBuf> {
    home_of(std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(Into::into), std::env::home_dir)
}

fn home_of(named: Option<std::path::PathBuf>, account: impl FnOnce() -> Option<std::path::PathBuf>) -> Option<std::path::PathBuf> {
    let full = |p: &std::path::PathBuf| !p.as_os_str().is_empty();
    named.filter(full).or_else(|| account().filter(full))
}

/// `home_path` as text, empty when no home is known.
pub fn home() -> String {
    home_path().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sh() -> Vec<String> {
        if cfg!(windows) { vec!["cmd".into(), "/C".into()] } else { vec!["sh".into(), "-c".into()] }
    }

    /// WARNING: the tests that START a process and the lock test NEVER run at the same time. A `flock`
    /// belongs to the open file description; a child forked by a neighbour test holds a copy of it until
    /// its `exec`, so a lock just dropped is still held for that instant (macOS CI, 2026-12-04: the lock
    /// test red once, green before and after on the same code). Not a bench defect: a bench holds its
    /// lock while it starts commands, and a refused second bench is the intended answer.
    static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn serial() -> std::sync::MutexGuard<'static, ()> {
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
        let r = |code, timed_out| Ran { code, timed_out, millis: 0, output: String::new() };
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
        let line = if cfg!(windows) { "ping -n 30 127.0.0.1 > NUL" } else { "sleep 30" };
        let r = run(&sh(), line, &d, &[], Duration::from_millis(300)).unwrap();
        assert!(r.timed_out);
        assert!(r.millis < 10_000, "stopped late: {} ms", r.millis);
        let held = r.output.split("still running: ").nth(1).unwrap_or_default();
        assert!(r.output.contains("cut at its limit: ") && held.to_lowercase().contains(line.split(' ').next().unwrap()), "{}", r.output);
    }

    #[test]
    fn a_cut_says_how_much_of_the_time_was_a_wait_at_the_door() {
        assert_eq!(cut_line(60_000, 75_000, 15_000, &["rustc a".into(), "cc b".into()]), "\ncut at its limit: 75000 ms elapsed, 15000 ms of them waiting at the memory door (taken off), limit 60000 ms, still running: rustc a | cc b\n");
        assert!(cut_line(1, 2, 0, &[]).ends_with("still running: unknown\n"));
    }

    /// 2026-12-13: a bench step was cut at its 60 s limit while its build only waited at the memory door.
    #[test]
    fn a_wait_the_door_reports_is_taken_off_the_limit() {
        let _s = serial();
        let d = std::env::temp_dir();
        // An open wait since 1970: the run is never cut while it lasts, and ends by itself.
        let line = if cfg!(windows) { "(echo wait t 0)>%ADMIT_WAIT_REPORT% & ping -n 2 127.0.0.1 > NUL" } else { "echo 'wait t 0' > \"$ADMIT_WAIT_REPORT\"; sleep 1.5" };
        let r = run(&sh(), line, &d, &[], Duration::from_millis(300)).unwrap();
        assert!(!r.timed_out && r.code == Some(0), "cut during a reported wait: {r:?}");
        assert_eq!(r.millis, 0, "the wait is not the run's own time");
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
}

/// C13: the SLOTS of the machine's live benches, under `<user state>/benches/`. A bench holds the kernel lock of the
/// first free slot `slot-<i>.lock` for its whole life and writes its name to `slot-<i>.name` under it; another bench
/// is load beside it while that lock is held. WARNING: slot files are NEVER deleted (a sweep racing a bench that
/// opens the slot would leave it holding an unlinked file, invisible): space stays bounded by `BENCH_SLOTS` instead.
/// Each slot is serialized by its own kernel lock: only its holder writes its name, readers only read.
pub const BENCH_SLOTS: usize = 64;

pub struct MachineBench {
    dir: std::path::PathBuf,
    slot: usize,
    _lock: Lock,
}

/// Takes the first free slot of `dir` for this bench. `Err` = no slot free or the folder unwritable (said by the
/// caller: the bench runs, unregistered).
pub fn join_machine(dir: &Path, name: &str) -> Result<MachineBench, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("benches folder {} ({e})", dir.display()))?;
    for slot in 0..BENCH_SLOTS {
        if let Some(lock) = try_lock(&dir.join(format!("slot-{slot}.lock")))? {
            std::fs::write(dir.join(format!("slot-{slot}.name")), name).map_err(|e| format!("bench slot {slot} ({e})"))?;
            return Ok(MachineBench { dir: dir.to_path_buf(), slot, _lock: lock });
        }
    }
    Err(format!("all {BENCH_SLOTS} bench slots of {} are held", dir.display()))
}

impl MachineBench {
    /// This bench's slot lock (a test waits for its release: a neighbour test's fork keeps a copy until exec).
    pub fn lock_path(&self) -> std::path::PathBuf {
        self.dir.join(format!("slot-{}.lock", self.slot))
    }

    /// The names of the OTHER live benches of the machine (their slot lock held), never this one.
    pub fn others(&self) -> Vec<String> {
        (0..BENCH_SLOTS)
            .filter(|&slot| slot != self.slot && held(&self.dir.join(format!("slot-{slot}.lock"))) == Some(true))
            .map(|slot| std::fs::read_to_string(self.dir.join(format!("slot-{slot}.name"))).unwrap_or_default().trim().to_string())
            .map(|n| format!("assay bench of {}", if n.is_empty() { "an unnamed project" } else { &n }))
            .collect()
    }
}

// The slots' test lives ALONE in its own test binary (`tests/bench_slots.rs`): see there why.
