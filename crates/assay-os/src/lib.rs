//! THE ONLY OS KNOWLEDGE of assay (contract: one crate, nowhere else): run a command under a time limit
//! and stop ITS OWN process tree, hold a machine-wide lock, start a detached run, read the clock.
//! Every other crate is OS-blind. `std` only: no library.
//! WARNING: a stop is NEVER a wide kill: only the tree this crate started (Unix: its own process group;
//! Windows: `taskkill /T` on its own PID).
//! WARNING: the lock is the KERNEL's (`File::try_lock`): released by the kernel when the holder dies,
//! never a "pid file" that a crash leaves behind.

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

/// Runs `line` in `dir` through `shell`, stopping its tree after `limit`. Input closed (a test never
/// waits on a keyboard). Output read by threads, so a chatty test never blocks on a full pipe.
pub fn run(shell: &[String], line: &str, dir: &Path, env: &[(String, String)], limit: Duration) -> Result<Ran, String> {
    let mut c = command(shell, line)?;
    c.current_dir(dir).envs(env.iter().map(|(k, v)| (k, v))).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    own_group(&mut c);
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
    // The child's exit is what we wait for; the poll step only bounds how late the limit is noticed.
    let status = loop {
        if let Some(s) = child.try_wait().map_err(|e| e.to_string())? {
            break Some(s);
        }
        if start.elapsed() >= limit {
            timed_out = true;
            stop_tree(&mut child);
            break None;
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    let millis = start.elapsed().as_millis() as u64;
    let mut output = String::from_utf8_lossy(&out.join().unwrap_or_default()).into_owned();
    output.push_str(&String::from_utf8_lossy(&err.join().unwrap_or_default()));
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
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        c.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
    }
    c.spawn().map(|ch| ch.id()).map_err(|e| format!("REFUSED: cannot detach {} ({e})", program.display()))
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
        return var("HOME").map(|h| h.join("Library/Application Support/assay"));
    }
    var("XDG_STATE_HOME").map(|d| d.join("assay")).or_else(|| var("HOME").map(|h| h.join(".local/state/assay")))
}

/// The user's home folder (`USERPROFILE` on Windows, `HOME` elsewhere), as text.
pub fn home() -> String {
    std::env::var(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).unwrap_or_default()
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
