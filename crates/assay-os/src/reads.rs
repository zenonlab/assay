//! C40: WHICH files of a folder a program opened, told by the kernel (Linux `fanotify`), never by its text. A check that
//! reads a file it does not declare keeps an old green (2026-12-27: 46 of 224 checks of a project, one red a day unseen).
//! Chosen against `strace`: tracing each call made the same checks 2 to 3 times slower; here the program runs untouched.
//! The folder is mounted over itself in a mount namespace of the program's OWN, and only that mount is listened to:
//! programs observed at the same time on the same folder never see each other's files.

use std::path::Path;
use std::process::{Command, ExitStatus};

/// What a program did under observation.
pub struct Observed {
    pub status: ExitStatus,
    /// The files it opened, relative to the folder, sorted, each once. `Err` = NOT observed, and why: the program ran all
    /// the same, its files are UNKNOWN, never « none ».
    pub files: Result<Vec<String>, String>,
}

/// The exit code a shell would give: the program's own, or 128 + the signal that ended it.
pub fn code_of(s: ExitStatus) -> i32 {
    #[cfg(unix)]
    if let Some(sig) = std::os::unix::process::ExitStatusExt::signal(&s) {
        return 128 + sig;
    }
    s.code().unwrap_or(1)
}

/// One batch of kernel events (`struct fanotify_event_metadata`, 24 bytes at least): the descriptors to name and close,
/// and whether the kernel says it dropped events (then nothing can be claimed about the whole).
#[cfg(any(target_os = "linux", test))]
fn events(buf: &[u8]) -> (Vec<i32>, bool) {
    const HEAD: usize = 24;
    const OVERFLOW: u64 = 0x4000;
    let (mut fds, mut lost, mut at) = (vec![], false, 0);
    while let Some(e) = buf.get(at..at + HEAD) {
        let len = u32::from_ne_bytes([e[0], e[1], e[2], e[3]]) as usize;
        let mask = u64::from_ne_bytes([e[8], e[9], e[10], e[11], e[12], e[13], e[14], e[15]]);
        let fd = i32::from_ne_bytes([e[16], e[17], e[18], e[19]]);
        lost |= mask & OVERFLOW != 0;
        if fd >= 0 {
            fds.push(fd);
        }
        if len < HEAD {
            break; // a length the kernel never writes: stop, never loop for ever
        }
        at += len;
    }
    (fds, lost)
}

/// `path` as a name inside `root`, or nothing (outside, the folder itself, a file already deleted).
#[cfg(any(target_os = "linux", test))]
fn inside(root: &str, path: &str) -> Option<String> {
    let rel = path.strip_prefix(root)?.strip_prefix('/')?;
    (!rel.is_empty() && !rel.ends_with(" (deleted)")).then(|| rel.to_string())
}

/// Runs `program` (input and output are the caller's) and names the files of `folder` it, and every program it started,
/// opened before it ended. Limits, said: a file only listed or tested for existence is not opened; a program handed to
/// a service manager opens in another namespace; one left running after the end is no longer listened to.
#[cfg(target_os = "linux")]
pub fn observe(folder: &Path, program: &mut Command) -> std::io::Result<Observed> {
    let ear = match linux::listen(folder) {
        Ok(ear) => ear,
        Err(why) => return Ok(Observed { status: program.status()?, files: Err(why) }),
    };
    let (end, over) = std::os::unix::net::UnixStream::pair()?;
    let listener = std::thread::spawn(move || linux::hear(ear, &over));
    let status = program.status();
    drop(end); // the listener empties the kernel's queue, then answers
    let files = listener.join().unwrap_or_else(|_| Err("the listener ended early".into()));
    Ok(Observed { status: status?, files })
}

#[cfg(not(target_os = "linux"))]
pub fn observe(_folder: &Path, program: &mut Command) -> std::io::Result<Observed> {
    Ok(Observed { status: program.status()?, files: Err("only Linux tells which files a program opens".into()) })
}

#[cfg(target_os = "linux")]
mod linux {
    use std::collections::BTreeSet;
    use std::ffi::{CString, c_char, c_int, c_ulong, c_void};
    use std::fs::File;
    use std::io::Read;
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    use std::os::unix::ffi::OsStrExt;
    use std::path::Path;

    #[repr(C)]
    struct PollFd {
        fd: c_int,
        events: i16,
        revents: i16,
    }

    unsafe extern "C" {
        fn unshare(flags: c_int) -> c_int;
        fn mount(src: *const c_char, target: *const c_char, kind: *const c_char, flags: c_ulong, data: *const c_void) -> c_int;
        fn fanotify_init(flags: u32, event_flags: u32) -> c_int;
        fn fanotify_mark(fd: c_int, flags: u32, mask: u64, dir: c_int, path: *const c_char) -> c_int;
        fn poll(fds: *mut PollFd, n: c_ulong, timeout: c_int) -> c_int;
        fn fork() -> c_int;
        fn dup2(old: c_int, new: c_int) -> c_int;
        fn close_range(first: u32, last: u32, flags: c_int) -> c_int;
        fn read(fd: c_int, buf: *mut c_void, n: usize) -> isize;
        fn _exit(code: c_int) -> !;
    }

    pub struct Ear {
        events: File,
        root: String,
    }

    fn done(what: &str, r: c_int) -> Result<c_int, String> {
        if r >= 0 { Ok(r) } else { Err(format!("{what} refused ({})", std::io::Error::last_os_error())) }
    }

    /// Gives this thread (and what it starts) its own mount of `folder`, and listens to that mount alone.
    pub fn listen(folder: &Path) -> Result<Ear, String> {
        const CLONE_NEWNS: c_int = 0x2_0000;
        const MS_BIND: c_ulong = 0x1000;
        const MS_REC: c_ulong = 0x4000;
        // SLAVE, never PRIVATE: what the machine mounts meanwhile is still seen here; nothing of ours goes out.
        const MS_SLAVE: c_ulong = 0x8_0000;
        const FAN_CLOEXEC: u32 = 0x1;
        const FAN_NONBLOCK: u32 = 0x2;
        const FAN_UNLIMITED_QUEUE: u32 = 0x10;
        const O_CLOEXEC: u32 = 0x8_0000;
        const FAN_MARK_ADD: u32 = 0x1;
        const FAN_MARK_MOUNT: u32 = 0x10;
        const FAN_OPEN: u64 = 0x20;
        const AT_FDCWD: c_int = -100;
        let root = folder.canonicalize().map_err(|e| format!("folder {} ({e})", folder.display()))?;
        let name = root.to_str().ok_or("folder name is not UTF-8")?.to_string();
        let here = std::env::current_dir().map_err(|e| format!("current folder ({e})"))?;
        let path = CString::new(root.as_os_str().as_bytes()).map_err(|e| e.to_string())?;
        let none = std::ptr::null();
        // SAFETY: plain system calls on NUL-terminated strings that outlive them.
        let events = unsafe {
            done("own mount namespace", unshare(CLONE_NEWNS))?;
            done("mount propagation", mount(none, c"/".as_ptr(), none, MS_REC | MS_SLAVE, std::ptr::null()))?;
            done("mount of the folder", mount(path.as_ptr(), path.as_ptr(), none, MS_BIND | MS_REC, std::ptr::null()))?;
            let fd = done("fanotify", fanotify_init(FAN_CLOEXEC | FAN_NONBLOCK | FAN_UNLIMITED_QUEUE, O_CLOEXEC))?;
            let events = File::from(OwnedFd::from_raw_fd(fd));
            done("fanotify mark", fanotify_mark(fd, FAN_MARK_ADD | FAN_MARK_MOUNT, FAN_OPEN, AT_FDCWD, path.as_ptr()))?;
            events
        };
        // 🛑 The current folder still names the mount UNDER ours: entered again, or every relative name goes unheard.
        std::env::set_current_dir(&here).map_err(|e| format!("current folder ({e})"))?;
        Ok(Ear { events, root: name })
    }

    /// Lets go of the events without paying for it: the LAST close waits for the kernel to forget the mark (38 ms measured,
    /// 27/12/2026, on programs of 3 ms). A process of its own does that last close, then ends; no fork = we wait ourselves.
    /// 🛑 It keeps NOTHING else open: an output pipe or a lock of the caller held by it would make the caller wait for it.
    pub fn leave(events: File) {
        let Ok((ours, its)) = std::os::unix::net::UnixStream::pair() else { return };
        // SAFETY: the child calls nothing but plain system calls (no allocation, no lock of the other threads), then ends.
        unsafe {
            if fork() == 0 {
                let kept = dup2(events.as_raw_fd(), 0) == 0 && dup2(its.as_raw_fd(), 1) == 1 && close_range(2, u32::MAX, 0) == 0;
                if kept {
                    read(1, [0u8; 1].as_mut_ptr().cast(), 1); // returns once our copies are closed
                }
                _exit(0);
            }
        }
        drop(events);
        drop(ours);
    }

    /// Names every file opened until `over` closes AND the kernel's queue is empty.
    pub fn hear(mut ear: Ear, over: &std::os::unix::net::UnixStream) -> Result<Vec<String>, String> {
        const POLLIN: i16 = 1;
        let mut files = BTreeSet::new();
        let mut buf = vec![0u8; 64 * 1024];
        let mut ended = false;
        loop {
            match ear.events.read(&mut buf) {
                Ok(n) => {
                    let (fds, lost) = super::events(&buf[..n]);
                    for fd in fds {
                        // SAFETY: the kernel opened this descriptor for us, in this event; nobody else owns it.
                        let f = unsafe { OwnedFd::from_raw_fd(fd) };
                        let path = std::fs::read_link(format!("/proc/self/fd/{}", f.as_raw_fd()));
                        files.extend(path.ok().and_then(|p| super::inside(&ear.root, p.to_str()?)));
                    }
                    if lost {
                        return Err("the kernel dropped events".into());
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(e) if e.kind() != std::io::ErrorKind::WouldBlock => return Err(format!("fanotify read ({e})")),
                Err(_) if ended => {
                    leave(ear.events);
                    return Ok(files.into_iter().collect());
                }
                Err(_) => {
                    let ask = |fd| PollFd { fd, events: POLLIN, revents: 0 };
                    let mut fds = [ask(ear.events.as_raw_fd()), ask(over.as_raw_fd())];
                    // SAFETY: two valid entries, both descriptors open for the call.
                    unsafe { poll(fds.as_mut_ptr(), 2, -1) };
                    ended = fds[1].revents != 0; // closed: one more pass empties the queue
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(len: u32, mask: u64, fd: i32) -> Vec<u8> {
        let mut e = len.to_ne_bytes().to_vec();
        e.extend([3, 0, 24, 0]);
        e.extend(mask.to_ne_bytes());
        e.extend(fd.to_ne_bytes());
        e.extend(7i32.to_ne_bytes());
        e.resize(len.max(24) as usize, 0);
        e
    }

    #[test]
    fn the_kernels_events_are_read_whole_and_a_dropped_one_is_said() {
        let two = [event(24, 0x20, 5), event(32, 0x20, 0)].concat();
        assert_eq!(events(&two), (vec![5, 0], false), "each event at its own length");
        assert_eq!(events(&event(24, 0x4000, -1)), (vec![], true), "the queue overflowed: no descriptor, and it is said");
        assert_eq!(events(&event(0, 0x20, 4)), (vec![4], false), "an impossible length ends the batch");
        assert_eq!(events(&two[..30]), (vec![5], false), "a torn event is not an event");
    }

    #[test]
    fn a_file_is_named_from_the_folder_and_nothing_outside_is() {
        assert_eq!(inside("/r", "/r/a/b.sh"), Some("a/b.sh".into()));
        for outside in ["/r", "/r/", "/rest/a", "/x/r/a", "/r/tmp1 (deleted)"] {
            assert_eq!(inside("/r", outside), None, "{outside}");
        }
    }

    /// The process that pays the last close ends by itself: nothing of the caller stays open behind it.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_events_are_let_go_by_a_process_that_ends() {
        let _s = crate::tests::serial();
        let (events, mut far) = std::os::unix::net::UnixStream::pair().unwrap();
        far.set_read_timeout(Some(std::time::Duration::from_secs(5))).unwrap();
        linux::leave(std::fs::File::from(std::os::fd::OwnedFd::from(events)));
        assert_eq!(std::io::Read::read(&mut far, &mut [0u8; 1]).expect("still held 5 s later"), 0);
    }

    /// The real kernel, where it lets us (root on Linux); anywhere else the program runs and the reason is said.
    #[cfg(unix)]
    #[test]
    fn a_program_is_seen_opening_its_files_by_any_name_and_its_code_is_kept() {
        let _s = crate::tests::serial();
        let d = std::env::temp_dir().join(format!("assay-reads-{}", std::process::id()));
        std::fs::create_dir_all(d.join("sub")).unwrap();
        for f in ["direct", "sub/child", "never", "listed"] {
            std::fs::write(d.join(f), "x").unwrap();
        }
        // Its own thread: the mount namespace is that thread's, never the other tests'.
        let dir = d.clone();
        let o = std::thread::spawn(move || {
            let line = "read a < \"$0/direct\"; cd \"$0/sub\" && (sh -c 'cat child' > /dev/null); [ -e ../listed ]; exit 7";
            observe(&dir, Command::new("sh").args(["-c", line]).arg(&dir)).unwrap()
        })
        .join()
        .unwrap();
        std::fs::remove_dir_all(&d).unwrap();
        assert_eq!(code_of(o.status), 7);
        match o.files {
            Ok(f) => assert_eq!(f, ["direct", "sub/child"], "opened directly, and by a child under a relative name"),
            Err(why) => assert!(why.contains("refused") || why.contains("only Linux"), "a reason is named: {why}"),
        }
    }
}
