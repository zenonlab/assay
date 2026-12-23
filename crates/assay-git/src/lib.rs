//! What the bench asks git (contract C1, C2): the tree of the CURRENT state of the folder (uncommitted
//! and untracked work included), the paths changed between two trees, the code key, the added lines.
//! WARNING: the tree is computed in a THROWAWAY INDEX (`GIT_INDEX_FILE`): the user's index is never
//! touched (a bench `git add` would mix into their work in progress). `safe.directory=*`: the bench also
//! reads a repository mounted from another system (a Windows drive seen from WSL), whose owner differs.

use std::path::Path;
use std::process::Command;

fn git(root: &Path) -> Command {
    let mut c = Command::new("git");
    c.arg("-c").arg("safe.directory=*").arg("-C").arg(root);
    c
}

fn output(mut c: Command, what: &str) -> Result<String, String> {
    let o = c.output().map_err(|e| format!("REFUSED: git not found for {what} ({e})"))?;
    if !o.status.success() {
        return Err(format!("REFUSED: git {what}: {}", String::from_utf8_lossy(&o.stderr).trim()));
    }
    Ok(String::from_utf8_lossy(&o.stdout).trim_end().to_string())
}

/// Git tree of the folder as it is now, uncommitted and untracked files (outside .gitignore) included.
/// The throwaway index of THIS process in `dir`. WARNING: never one shared name: the detached queue and a
/// foreground bench measure the same folder at the same time, and git refuses the second one
/// (`index.tmp.lock: File exists`, seen 2026-12-05). `tree` removes the file at both ends.
pub fn throwaway_index(dir: &Path) -> std::path::PathBuf {
    dir.join(format!("index.tmp.{}", std::process::id()))
}

/// `tmp`: a throwaway index file, owned by this call (`throwaway_index`).
/// WARNING (speed, measured 2026-12-04 on a repository on a Windows drive seen from WSL: 7.6 s ⇒ ~1 s, same tree):
/// the throwaway index starts as a COPY of the user's index, whose stat cache spares re-reading every
/// file; never `read-tree HEAD` into an empty index (every file hashed again). The copy KEEPS the
/// original's mtime: git's racy-file rule (an entry not older than its index is re-read) stays exact.
/// `core.checkStat=minimal` + `core.trustCtime=false` (git-config, documented for an index written by
/// another system): a Windows-written cache is trusted on whole-second mtime and size, never on inode or
/// owner, which differ across the two systems and would make every entry look dirty again.
pub fn tree(root: &Path, tmp: &Path) -> Result<String, String> {
    let _ = std::fs::remove_file(tmp);
    let with_index = |args: &[&str]| {
        let mut c = git(root);
        c.env("GIT_INDEX_FILE", tmp).args(["-c", "core.checkStat=minimal", "-c", "core.trustCtime=false"]).args(args);
        c
    };
    if !seed_index(root, tmp) {
        // No usable index (a repository without commits has no HEAD either: then the empty index is enough).
        let _ = with_index(&["read-tree", "HEAD"]).output();
    }
    output(with_index(&["add", "-A"]), "add (throwaway index)")?;
    let t = output(with_index(&["write-tree"]), "write-tree")?;
    let _ = std::fs::remove_file(tmp);
    Ok(t)
}

/// Copies the user's index to `tmp` with its mtime (see `tree`); false when there is none to copy.
fn seed_index(root: &Path, tmp: &Path) -> bool {
    let mut c = git(root);
    c.args(["rev-parse", "--git-path", "index"]);
    let Ok(p) = output(c, "rev-parse --git-path") else { return false };
    let real = root.join(p);
    let Ok(when) = std::fs::metadata(&real).and_then(|m| m.modified()) else { return false };
    if std::fs::copy(&real, tmp).is_err() {
        return false;
    }
    if std::fs::File::options().write(true).open(tmp).and_then(|f| f.set_modified(when)).is_ok() {
        return true;
    }
    let _ = std::fs::remove_file(tmp); // a copy without the original's mtime would break the racy rule
    false
}

/// Paths changed from `base` to `tree`; `None` if `base` is not a known tree (⇒ rerun everything).
pub fn changed(root: &Path, base: &str, tree: &str) -> Option<Vec<String>> {
    let mut c = git(root);
    c.args(["diff", "--name-only", "--no-renames", base, tree]);
    let t = output(c, "diff").ok()?;
    Some(t.lines().map(str::to_string).filter(|l| !l.is_empty()).collect())
}

/// `(path, object)` of every file in the tree.
pub fn files(root: &Path, tree: &str) -> Result<Vec<(String, String)>, String> {
    let mut c = git(root);
    c.args(["ls-tree", "-r", tree]);
    Ok(output(c, "ls-tree")?
        .lines()
        .filter_map(|l| {
            let (meta, path) = l.split_once('\t')?;
            Some((path.to_string(), meta.split_whitespace().nth(2)?.to_string()))
        })
        .collect())
}

/// Content of a file in a tree.
pub fn show(root: &Path, tree: &str, path: &str) -> Result<String, String> {
    let mut c = git(root);
    c.arg("show").arg(format!("{tree}:{path}"));
    output(c, "show")
}

/// The changed line ranges of `path` from tree `base` to tree `tree`: `(start, count)` on the new side, as git's
/// `-U0` hunks say them (`count` 0 = a deletion at `start`).
pub fn hunks(root: &Path, base: &str, tree: &str, path: &str) -> Result<Vec<(usize, usize)>, String> {
    let mut c = git(root);
    c.args(["diff", "-U0", "--no-color", "--no-ext-diff", base, tree, "--", path]);
    Ok(parse_hunks(&output(c, "diff")?))
}

/// `@@ -a,b +c,d @@` ⇒ `(c, d)`, `d` absent = 1.
fn parse_hunks(text: &str) -> Vec<(usize, usize)> {
    text.lines()
        .filter_map(|l| {
            let new = l.strip_prefix("@@ -")?.split_once(" +")?.1.split_once(" @@")?.0;
            let (s, n) = new.split_once(',').unwrap_or((new, "1"));
            Some((s.parse().ok()?, n.parse().ok()?))
        })
        .collect()
}

/// Content of each of `paths` in a tree, in order, read by ONE `git cat-file --batch`; a path absent from the tree
/// reads empty. WARNING: never one `show` per file in a loop: one process costs ~20 ms on Windows, 186 test headers
/// made `assay select` take 4.3 s and a pre-commit pass its 10 s (2026-12-21). Text trimmed at the end like `show`.
pub fn show_all(root: &Path, tree: &str, paths: &[String]) -> Result<Vec<String>, String> {
    cat_batch(root, paths.iter().map(|p| format!("{tree}:{p}\n")).collect(), paths.len())
}

/// Content of each object of `ids` (as `files` gives them), in order, by ONE `git cat-file --batch`. WARNING: when
/// the ids are known, ask by id, never `show_all`: a `<tree>:<path>` name walks the tree again for each file, 1.8 s
/// for 186 headers through a mirrored Windows drive against 0.2 s by id (2026-12-21, a pre-commit past its 10 s).
pub fn show_objects(root: &Path, ids: &[String]) -> Result<Vec<String>, String> {
    cat_batch(root, ids.iter().map(|o| format!("{o}\n")).collect(), ids.len())
}

fn cat_batch(root: &Path, asked: String, n: usize) -> Result<Vec<String>, String> {
    use std::io::{Read, Write};
    if n == 0 {
        return Ok(vec![]);
    }
    let mut c = git(root);
    c.args(["cat-file", "--batch"]).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped());
    let mut child = c.spawn().map_err(|e| format!("REFUSED: git not found for cat-file ({e})"))?;
    let mut input = child.stdin.take().ok_or("REFUSED: git cat-file: no input")?;
    // Written from its own thread: git answers while it reads, a full output pipe would block a single writer.
    let writer = std::thread::spawn(move || input.write_all(asked.as_bytes()));
    let mut out = Vec::new();
    child.stdout.take().ok_or("REFUSED: git cat-file: no output")?.read_to_end(&mut out).map_err(|e| format!("REFUSED: git cat-file read ({e})"))?;
    let _ = writer.join();
    if !child.wait().map_err(|e| format!("REFUSED: git cat-file ({e})"))?.success() {
        return Err("REFUSED: git cat-file failed".into());
    }
    parse_batch(&out, n)
}

/// The answers of `git cat-file --batch`: `<oid> <type> <size>` then the bytes and a newline, or `<name> missing`.
fn parse_batch(out: &[u8], n: usize) -> Result<Vec<String>, String> {
    let (mut at, mut texts) = (0, Vec::with_capacity(n));
    while texts.len() < n {
        let end = out[at..].iter().position(|&b| b == b'\n').map(|k| at + k).ok_or("REFUSED: git cat-file: answer cut short")?;
        let head = String::from_utf8_lossy(&out[at..end]).to_string();
        at = end + 1;
        if head.ends_with(" missing") || head.ends_with(" ambiguous") {
            texts.push(String::new());
            continue;
        }
        let size: usize = head.rsplit(' ').next().and_then(|s| s.parse().ok()).ok_or_else(|| format!("REFUSED: git cat-file: unread answer {head}"))?;
        let body = out.get(at..at + size).ok_or("REFUSED: git cat-file: content cut short")?;
        texts.push(String::from_utf8_lossy(body).trim_end().to_string());
        at += size + 1;
    }
    Ok(texts)
}

/// Current commit (`HEAD`).
pub fn head(root: &Path) -> Result<String, String> {
    let mut c = git(root);
    c.args(["rev-parse", "HEAD"]);
    output(c, "rev-parse")
}

/// Messages of the commits after `base` up to `HEAD` (empty when HEAD is `base`).
pub fn messages_since(root: &Path, base: &str) -> Result<String, String> {
    let mut c = git(root);
    c.args(["log", "--format=%B"]).arg(format!("{base}..HEAD"));
    output(c, "log")
}

/// Root of the work tree holding `dir` (measured by git, never guessed from `..`).
pub fn toplevel(dir: &Path) -> Result<String, String> {
    let mut c = git(dir);
    c.args(["rev-parse", "--show-toplevel"]);
    output(c, "rev-parse --show-toplevel")
}

/// The git directory shared by every work tree of the repository (the bench state lives there).
pub fn common_dir(root: &Path) -> Result<String, String> {
    let mut c = git(root);
    c.args(["rev-parse", "--path-format=absolute", "--git-common-dir"]);
    output(c, "rev-parse --git-common-dir")
}

/// Tree of a commit.
pub fn tree_of(root: &Path, commit: &str) -> Option<String> {
    let mut c = git(root);
    c.args(["rev-parse", &format!("{commit}^{{tree}}")]);
    output(c, "rev-parse tree").ok()
}

/// The empty tree in this repository's hash (sha1 or sha256): diffed from it, every line of a tree is added.
pub fn empty_tree(root: &Path) -> Option<String> {
    let mut c = git(root);
    c.args(["hash-object", "-t", "tree", "--stdin"]).stdin(std::process::Stdio::null());
    output(c, "hash-object empty tree").ok()
}

/// The last `n` commits touching these paths, newest first.
pub fn commits_touching(root: &Path, n: u64, paths: &[String]) -> Vec<String> {
    let mut c = git(root);
    c.args(["log", &format!("-{n}"), "--format=%H", "--"]).args(paths);
    output(c, "log").map(|t| t.lines().map(str::to_string).collect()).unwrap_or_default()
}

/// Code key (C2): fingerprint of the tree WITHOUT the neutral paths (bench lists, docs). Editing a list
/// or a doc never changes the key: it is never a "fix".
pub fn code_key(entries: &[(String, String)], neutral: &dyn Fn(&str) -> bool) -> String {
    // FNV-1a 64-bit: a comparison fingerprint, not a protection (no library).
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for (path, object) in entries.iter().filter(|(p, _)| !neutral(p)) {
        for b in path.bytes().chain([0]).chain(object.bytes()).chain([b'\n']) {
            h ^= b as u64;
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
    }
    format!("{h:016x}")
}

/// Lines ADDED from `base` to `tree` in these paths: `(file, line number, text)`. Renames ARE followed
/// (`--find-renames`, stated: never the reader's `diff.renames`): moved code is not new code to break.
pub fn added(root: &Path, base: &str, tree: &str, paths: &[String]) -> Result<Vec<(String, usize, String)>, String> {
    let mut c = git(root);
    c.args(["diff", "-U0", "--find-renames", base, tree, "--"]).args(paths);
    Ok(parse_added(&output(c, "diff -U0")?))
}

/// Reads a `-U0` unified diff: every `+` line with its file and its number in the new tree.
pub fn parse_added(diff: &str) -> Vec<(String, usize, String)> {
    let (mut file, mut n) = (String::new(), 0usize);
    let mut out = Vec::new();
    for l in diff.lines() {
        if let Some(f) = l.strip_prefix("+++ b/") {
            file = f.to_string();
        } else if l.starts_with("+++ ") {
            file.clear();
        } else if let Some(h) = l.strip_prefix("@@ ") {
            n = h.split_whitespace().nth(1).and_then(|p| p.trim_start_matches('+').split(',').next()?.parse().ok()).unwrap_or(0);
        } else if let Some(t) = l.strip_prefix('+') {
            if !file.is_empty() {
                out.push((file.clone(), n, t.to_string()));
            }
            n += 1;
        }
    }
    out
}

/// A key of the exact state of the files of `dir` (tracked and untracked outside .gitignore): each
/// path with its size and write time, hashed. WARNING: never `git add` on a throwaway index for this: it
/// HASHES every file (11 s measured on a large home repository) where a stat costs nothing (100 ms for
/// 3,500 files). Outside a repository: `None` (no key, so no claim about the state).
pub fn state_key(dir: &Path) -> Option<String> {
    let mut c = git(dir);
    c.args(["ls-files", "-z", "-c", "-o", "--exclude-standard", "--full-name", "--", "."]);
    let o = c.output().ok().filter(|o| o.status.success())?;
    let top = toplevel(dir).ok()?;
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut eat = |b: &[u8]| {
        for x in b {
            h ^= u64::from(*x);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
    };
    for p in o.stdout.split(|b| *b == 0).filter(|p| !p.is_empty()) {
        eat(p);
        let path = Path::new(&top).join(String::from_utf8_lossy(p).as_ref());
        match std::fs::metadata(&path) {
            Ok(m) => {
                eat(&m.len().to_le_bytes());
                let t = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_nanos()).unwrap_or(0);
                eat(&t.to_le_bytes());
            }
            Err(_) => eat(b"\0gone"),
        }
    }
    Some(format!("{h:016x}"))
}

/// The variables that tie git to ONE repository, as a git hook hands them to whatever it starts. A command played in
/// the bench's copy never sees them (`assay_os::run_without`): the copy has its own git folder.
pub const TIED_VARS: [&str; 5] = ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE", "GIT_COMMON_DIR", "GIT_PREFIX"];

/// C14: brings `dest` to EXACTLY `tree` of the repository at `root`, the way a CI checks out a commit: the bench
/// plays its mutants there, never in the working folder (2026-12-17: mutating in place forbade every edit during a
/// run). Incremental: its persistent index remembers what was written, so only files that differ are rewritten (an
/// unchanged file keeps its write time: the build stays warm), files gone from the tree are removed, a file left
/// modified (a killed mutant) is written back. Ignored files (build output) are left alone.
/// ⚠️ The copy is a linked worktree in git's own layout: `dest/.git` names `<dest>.git`, which holds ITS index, its
/// detached HEAD, and `commondir`, the real repository (same objects, same history). NEVER an environment variable
/// (`GIT_INDEX_FILE`) handed to the commands instead: every repository a project's tests create inherits it and writes
/// into that one index (2026-12-23: tests green alone, red together on `idx.lock: File exists`, a proof refused).
/// The links are relative where they can be: Windows and WSL read the same copy.
pub fn sync_copy(root: &Path, tree: &str, dest: &Path) -> Result<(), String> {
    let own = std::path::PathBuf::from(format!("{}.git", dest.display()));
    for d in [dest, own.as_path()] {
        std::fs::create_dir_all(d).map_err(|e| format!("REFUSED: copy folder {} not created ({e})", d.display()))?;
    }
    let name = own.file_name().ok_or_else(|| format!("REFUSED: copy folder {} has no name", dest.display()))?.to_string_lossy().into_owned();
    let ask = |args: &[&str]| {
        let mut c = git(root);
        c.args(args);
        output(c, "rev-parse (copy)")
    };
    // Detached, as a CI checks out: a commit made in the copy never moves the user's branch. No commit yet: its name.
    let head = ask(&["rev-parse", "--verify", "-q", "HEAD"]).or_else(|_| ask(&["symbolic-ref", "HEAD"]).map(|r| format!("ref: {r}")))?;
    let common = link_from(&own, &common_dir(root)?);
    for (file, text) in [(own.join("HEAD"), head), (own.join("commondir"), common), (dest.join(".git"), format!("gitdir: ../{name}"))] {
        let text = format!("{text}\n");
        if std::fs::read_to_string(&file).ok().as_deref() != Some(text.as_str()) {
            std::fs::write(&file, text).map_err(|e| format!("REFUSED: {} not written ({e})", file.display()))?;
        }
    }
    let at = |args: &[&str]| {
        let mut c = git(dest);
        TIED_VARS.iter().for_each(|v| {
            c.env_remove(v);
        });
        c.args(args);
        c
    };
    // ⚠️ Refresh FIRST: `read-tree --reset -u` rewrites every entry whose stat moved, even with the same content
    // (seen: a file only touched was rewritten, its build gone cold). Refreshed, only a real difference stays dirty,
    // and `--reset -u` writes it back (a leftover mutant included) with every file the tree changed or removed.
    let _ = at(&["update-index", "-q", "--refresh"]).output();
    output(at(&["read-tree", "--reset", "-u", tree]), "read-tree (copy)").map(|_| ())
}

/// `to` as seen from the folder `from`: relative when both hang from one root, so a system that names that root
/// otherwise (a Windows drive under WSL) reads the same link; `to` unchanged when they share none.
fn link_from(from: &Path, to: &str) -> String {
    let (Ok(f), Ok(t)) = (std::fs::canonicalize(from), std::fs::canonicalize(to)) else { return to.to_string() };
    relative(&f, &t).unwrap_or_else(|| to.to_string())
}

/// The path from the folder `from` to `to`, `/` separated; `None` when they do not start at the same root.
fn relative(from: &Path, to: &Path) -> Option<String> {
    let (f, t): (Vec<_>, Vec<_>) = (from.components().collect(), to.components().collect());
    let same = f.iter().zip(&t).take_while(|(a, b)| a == b).count();
    let root = f.iter().take_while(|c| !matches!(c, std::path::Component::Normal(_))).count();
    if same < root || root == 0 {
        return None;
    }
    let up = f[same..].iter().map(|_| "..".to_string());
    let down = t[same..].iter().map(|c| c.as_os_str().to_string_lossy().into_owned());
    let parts: Vec<String> = up.chain(down).collect();
    Some(if parts.is_empty() { ".".to_string() } else { parts.join("/") })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The copy is the tree, byte for byte, after edits, a deletion and a leftover mutant; an unchanged file is never
    /// rewritten (its build stays warm); the working folder is never touched.
    #[test]
    fn the_copy_becomes_exactly_the_tree_and_rewrites_only_what_differs() {
        let d = std::env::temp_dir().join(format!("assay-copy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let (live, copy) = (d.join("live"), d.join("copy"));
        std::fs::create_dir_all(live.join("src")).unwrap();
        let g = |args: &[&str]| assert!(git(&live).args(args).output().unwrap().status.success(), "git {args:?}");
        g(&["init", "-q"]);
        std::fs::write(live.join("src/a.rs"), "a1").unwrap();
        std::fs::write(live.join("b.txt"), "b1").unwrap();
        let tmp = throwaway_index(&d);
        let t1 = tree(&live, &tmp).unwrap();
        sync_copy(&live, &t1, &copy).unwrap();
        assert_eq!(std::fs::read_to_string(copy.join("src/a.rs")).unwrap(), "a1");
        let old = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000);
        std::fs::File::options().write(true).open(copy.join("b.txt")).unwrap().set_modified(old).unwrap();
        std::fs::write(copy.join("src/a.rs"), "mutant left behind").unwrap();
        std::fs::write(live.join("c.txt"), "c1").unwrap();
        std::fs::remove_file(live.join("b.txt")).unwrap();
        let t2 = tree(&live, &tmp).unwrap();
        sync_copy(&live, &t1, &copy).unwrap();
        assert_eq!(std::fs::read_to_string(copy.join("src/a.rs")).unwrap(), "a1", "a leftover mutant is written back");
        assert_eq!(std::fs::metadata(copy.join("b.txt")).unwrap().modified().unwrap(), old, "an unchanged file is never rewritten");
        sync_copy(&live, &t2, &copy).unwrap();
        assert!(!copy.join("b.txt").exists(), "a file gone from the tree is removed");
        assert_eq!(std::fs::read_to_string(copy.join("c.txt")).unwrap(), "c1");
        assert_eq!(tree(&copy, &tmp).unwrap(), t2, "the copy measures as the very tree");
        assert!(live.join("c.txt").exists() && !live.join("b.txt").exists(), "the working folder is untouched");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// 2026-12-23: two tests of a project, each `git add` in its OWN new repository, met in the copy's index. The copy
    /// answers from its git folder alone: a repository born inside or beside it keeps its own index, an `add` or a
    /// commit in the copy reaches neither the user's index nor their branch, and the history is the same.
    #[test]
    fn a_command_in_the_copy_touches_only_the_copys_own_index_and_head() {
        let d = std::env::temp_dir().join(format!("assay-copy-own-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let (live, born) = (d.join("live"), d.join("born"));
        std::fs::create_dir_all(&live).unwrap();
        std::fs::create_dir_all(&born).unwrap();
        let g = |dir: &Path, args: &[&str]| {
            let o = git(dir).args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"]).args(args).output().unwrap();
            assert!(o.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&o.stderr));
            String::from_utf8_lossy(&o.stdout).trim().to_string()
        };
        g(&live, &["init", "-q"]);
        std::fs::write(live.join("a"), "a1").unwrap();
        g(&live, &["add", "-A"]);
        g(&live, &["commit", "-qm", "one"]);
        let (head, index) = (g(&live, &["rev-parse", "HEAD"]), std::fs::read(live.join(".git/index")).unwrap());
        for copy in [live.join(".git/assay/mutants"), d.join("beside")] {
            sync_copy(&live, &g(&live, &["rev-parse", "HEAD^{tree}"]), &copy).unwrap();
            assert_eq!(g(&copy, &["rev-parse", "HEAD"]), head, "the same history");
            assert_eq!(g(&copy, &["status", "--porcelain"]), "", "the copy is clean against its own index");
            let own = std::fs::canonicalize(format!("{}.git", copy.display())).unwrap();
            assert_eq!(std::fs::canonicalize(g(&copy, &["rev-parse", "--absolute-git-dir"])).unwrap(), own);
            assert!(!std::fs::read_to_string(own.join("commondir")).unwrap().contains(':'), "a link both systems read");
            let before = std::fs::read(own.join("index")).unwrap();
            g(&born, &["init", "-q"]);
            std::fs::write(born.join("b"), "b").unwrap();
            g(&born, &["add", "-A"]);
            assert_eq!(std::fs::read(own.join("index")).unwrap(), before, "a repository of a test keeps its own index");
            std::fs::write(copy.join("new"), "n").unwrap();
            g(&copy, &["add", "-A"]);
            g(&copy, &["commit", "-qm", "in the copy"]);
            assert_eq!(g(&live, &["rev-parse", "HEAD"]), head, "the user's branch never moves");
            assert_eq!(std::fs::read(live.join(".git/index")).unwrap(), index, "the user's index is never written");
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_link_is_relative_only_under_one_root() {
        let r = |a: &str, b: &str| relative(Path::new(a), Path::new(b));
        assert_eq!(r("/p/.git/assay/m.git", "/p/.git").as_deref(), Some("../.."));
        assert_eq!(r("/w/p-mutants.git", "/w/p/.git").as_deref(), Some("../p/.git"));
        assert_eq!(r("/p", "/p").as_deref(), Some("."));
        assert_eq!(r("p", "q"), None, "no root: nothing to hang from");
        #[cfg(windows)]
        {
            let on = |drive: char| format!("{drive}:/a");
            assert_eq!(r(&on('x'), &on('y')), None, "another drive");
        }
    }

    /// One batch reads what one `show` per file read, in order, an absent path empty. Sabotage: the size or the
    /// newline after a content miscounted shifts every later answer.
    #[test]
    fn one_batch_reads_what_one_show_per_file_read() {
        let d = std::env::temp_dir().join(format!("assay-batch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("t")).unwrap();
        assert!(git(&d).args(["init", "-q"]).output().unwrap().status.success());
        std::fs::write(d.join("t/a.sh"), "# covers: x\nline two\n\n").unwrap();
        std::fs::write(d.join("b.toml"), "[package]\nname = \"b\"").unwrap();
        let t = tree(&d, &throwaway_index(&d.join(".git"))).unwrap();
        let p = |x: &[&str]| x.iter().map(|s| s.to_string()).collect::<Vec<String>>();
        let got = show_all(&d, &t, &p(&["t/a.sh", "gone.txt", "b.toml"])).unwrap();
        assert_eq!(got, vec![show(&d, &t, "t/a.sh").unwrap(), String::new(), show(&d, &t, "b.toml").unwrap()]);
        assert_eq!(got[0], "# covers: x\nline two");
        assert!(show_all(&d, &t, &[]).unwrap().is_empty());
        assert!(parse_batch(b"abc blob 5\nab", 1).is_err(), "a content cut short is refused, never read as empty");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_diff_gives_the_changed_ranges_of_the_new_side() {
        assert_eq!(parse_hunks("diff --git a/x b/x\n@@ -1,2 +1,3 @@ f\n+a\n@@ -9 +10 @@\n@@ -20,4 +21,0 @@\n"), vec![(1, 3), (10, 1), (21, 0)]);
        assert!(parse_hunks("no hunk\n@@ broken @@\n").is_empty());
        let d = std::env::temp_dir().join(format!("assay-hunks-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        assert!(git(&d).args(["init", "-q"]).output().unwrap().status.success());
        std::fs::write(d.join("f.sh"), "a\nb\nc\n").unwrap();
        let t1 = tree(&d, &throwaway_index(&d.join(".git"))).unwrap();
        std::fs::write(d.join("f.sh"), "a\nB\nc\nd\n").unwrap();
        let t2 = tree(&d, &throwaway_index(&d.join(".git"))).unwrap();
        assert_eq!(hunks(&d, &t1, &t2, "f.sh").unwrap(), vec![(2, 1), (4, 1)]);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Sabotage (2026-12-21): a `<tree>:<path>` name walks the tree again per file, 1.8 s against 0.2 s by id.
    #[test]
    fn asking_by_object_id_reads_what_asking_by_path_reads() {
        let d = std::env::temp_dir().join(format!("assay-byid-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("t")).unwrap();
        assert!(git(&d).args(["init", "-q"]).output().unwrap().status.success());
        std::fs::write(d.join("t/a.sh"), "# covers: x\nline two\n\n").unwrap();
        std::fs::write(d.join("b.toml"), "[package]\nname = \"b\"").unwrap();
        let t = tree(&d, &throwaway_index(&d.join(".git"))).unwrap();
        let (paths, ids): (Vec<String>, Vec<String>) = files(&d, &t).unwrap().into_iter().unzip();
        let by_id = show_objects(&d, &ids).unwrap();
        assert_eq!(by_id, show_all(&d, &t, &paths).unwrap(), "asked by id, the same texts in the same order");
        assert_eq!(by_id.len(), 2);
        assert!(by_id.iter().all(|x| !x.is_empty()));
        assert!(show_objects(&d, &[]).unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }

    fn e(p: &str, o: &str) -> (String, String) {
        (p.into(), o.into())
    }

    /// Sabotage (seen blind by assay's own mutation, 2026-12-11): a failed `rev-parse` answered true.
    #[test]
    fn no_repository_means_no_index_to_seed() {
        let tmp = std::env::temp_dir().join(format!("assay-seed-{}", std::process::id()));
        assert!(!seed_index(Path::new("no/such/folder/for/assay"), &tmp));
        assert!(!tmp.exists());
    }

    #[test]
    fn the_key_ignores_neutral_paths() {
        let neutral = |p: &str| p.ends_with(".md");
        let a = [e("src/a.rs", "111"), e("NOTES.md", "222")];
        assert_eq!(code_key(&a, &neutral), code_key(&[e("src/a.rs", "111"), e("NOTES.md", "333")], &neutral));
        assert_ne!(code_key(&a, &neutral), code_key(&[e("src/a.rs", "999"), e("NOTES.md", "222")], &neutral));
    }

    #[test]
    fn added_lines_carry_their_number_in_the_new_tree() {
        let d = "diff --git a/s.rs b/s.rs\n--- a/s.rs\n+++ b/s.rs\n@@ -3,0 +4,2 @@ fn x\n+    if a == b {\n+    }\n@@ -10 +12 @@\n-old\n+new\n--- a/gone.rs\n+++ /dev/null\n@@ -1 +0,0 @@\n-x\n";
        let want = [("s.rs", 4, "    if a == b {"), ("s.rs", 5, "    }"), ("s.rs", 12, "new")];
        let want: Vec<_> = want.iter().map(|(f, n, t)| (f.to_string(), *n, t.to_string())).collect();
        assert_eq!(parse_added(d), want);
    }

    #[test]
    fn the_tree_sees_uncommitted_work_without_touching_the_index() {
        let d = std::env::temp_dir().join(format!("assay-git-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let g = |args: &[&str]| assert!(git(&d).args(args).output().unwrap().status.success(), "git {args:?}");
        g(&["init", "-q"]);
        std::fs::write(d.join("a.txt"), "1\n").unwrap();
        let tmp = d.join(".git").join("assay-index");
        let t1 = tree(&d, &tmp).unwrap();
        std::fs::write(d.join("a.txt"), "2\n").unwrap();
        let t2 = tree(&d, &tmp).unwrap();
        assert_ne!(t1, t2, "uncommitted work changes the tree");
        assert_eq!(changed(&d, &t1, &t2), Some(vec!["a.txt".to_string()]));
        assert_eq!(changed(&d, "not-a-tree", &t2), None, "unknown base: rerun everything");
        let status = git(&d).args(["status", "--porcelain"]).output().unwrap().stdout;
        assert_eq!(String::from_utf8_lossy(&status).trim(), "?? a.txt", "the user's index is intact");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Two processes measure the same folder at once: another process's throwaway index being in use (its `.lock`
    /// held) never stops this one, while a SHARED name would be refused by git.
    #[test]
    fn a_measure_never_waits_for_another_process() {
        let d = std::env::temp_dir().join(format!("assay-git-two-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        assert!(git(&d).args(["init", "-q"]).output().unwrap().status.success());
        std::fs::write(d.join("a.txt"), "1\n").unwrap();
        let dir = d.join(".git");
        let other = dir.join("index.tmp.4294967295");
        std::fs::write(other.with_extension("4294967295.lock"), "").unwrap();
        assert!(tree(&d, &throwaway_index(&dir)).is_ok(), "the other process's lock does not touch ours");
        assert!(tree(&d, &other).is_err(), "a shared name is refused while in use: the defect this naming closes");
        assert_ne!(throwaway_index(&dir), dir.join("index.tmp"), "never the old shared name");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// The tree from the copied index equals the tree from scratch (`read-tree HEAD` + `add -A`), in every
    /// state the user's index can be in, the racy one included (same size, same second, after staging).
    #[test]
    fn the_seeded_tree_equals_the_tree_from_scratch() {
        let d = std::env::temp_dir().join(format!("assay-git-seed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let g = |args: &[&str]| assert!(git(&d).args(args).output().unwrap().status.success(), "git {args:?}");
        let scratch = || {
            let ix = d.join(".git").join("scratch-index");
            let _ = std::fs::remove_file(&ix);
            let run = |a: &[&str]| git(&d).env("GIT_INDEX_FILE", &ix).args(a).output().unwrap();
            run(&["read-tree", "HEAD"]);
            run(&["add", "-A"]);
            String::from_utf8_lossy(&run(&["write-tree"]).stdout).trim().to_string()
        };
        let tmp = d.join(".git").join("assay-index");
        g(&["init", "-q"]);
        g(&["config", "user.email", "t@t"]);
        g(&["config", "user.name", "t"]);
        for f in ["a.txt", "b.txt", "c.txt"] {
            std::fs::write(d.join(f), "1\n").unwrap();
        }
        g(&["add", "-A"]);
        g(&["commit", "-qm", "a"]);
        assert_eq!(tree(&d, &tmp).unwrap(), scratch(), "clean");
        std::fs::write(d.join("a.txt"), "2\n").unwrap(); // modified, unstaged
        std::fs::remove_file(d.join("b.txt")).unwrap(); // deleted
        std::fs::write(d.join("new.txt"), "n\n").unwrap(); // untracked
        assert_eq!(tree(&d, &tmp).unwrap(), scratch(), "modified, deleted, untracked");
        g(&["add", "c.txt"]);
        std::fs::write(d.join("c.txt"), "3\n").unwrap(); // racy: staged then rewritten, same size, same second
        assert_eq!(tree(&d, &tmp).unwrap(), scratch(), "racy entry re-read");
        let status = git(&d).args(["status", "--porcelain"]).output().unwrap().stdout;
        assert!(String::from_utf8_lossy(&status).contains(" M a.txt"), "the user's index is intact");
        let _ = std::fs::remove_dir_all(&d);
    }
}
