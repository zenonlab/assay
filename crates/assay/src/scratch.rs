//! A throwaway git repository for the tests that play a real chain: one place, never copied test by test.

use std::path::{Path, PathBuf};

/// An empty folder with a repository in it, removed with the value.
pub(crate) struct Scratch(pub PathBuf);

impl Scratch {
    pub(crate) fn new(name: &str) -> Scratch {
        let s = Scratch(std::env::temp_dir().join(format!("assay-{name}-{}", std::process::id())));
        let _ = std::fs::remove_dir_all(&s.0);
        std::fs::create_dir_all(&s.0).unwrap();
        s.git(&["init", "-q"]);
        s.git(&["config", "core.autocrlf", "false"]);
        s
    }

    pub(crate) fn git(&self, args: &[&str]) -> String {
        git(&self.0, args)
    }

    pub(crate) fn write(&self, file: &str, text: &str) {
        std::fs::write(self.0.join(file), text).unwrap();
    }

    /// Everything committed; gives the tree.
    pub(crate) fn commit(&self) -> String {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "--allow-empty", "-m", "next"]);
        self.git(&["rev-parse", "HEAD^{tree}"])
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// One git command that must succeed; gives what it said.
pub(crate) fn git(dir: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git").arg("-C").arg(dir).args(["-c", "user.name=t", "-c", "user.email=t"]).args(args).output().unwrap();
    assert!(out.status.success(), "{args:?} {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout).unwrap().trim().to_string()
}
