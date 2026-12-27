//! `assay reads <folder> <list> -- <program> [args...]` (C40): runs the program and writes the files of the folder it
//! opened, one per line, to `<list>`. The exit code is the program's own.

use super::*;

/// The first line of a list that could not be made: the files are unknown, never « none ».
pub(crate) const UNOBSERVED: &str = "UNOBSERVED ";

/// The folder, the list and the program's words, or nothing (the form is refused).
pub(crate) fn words(args: &[String]) -> Option<(&str, &str, &[String])> {
    match args {
        [folder, list, sep, program @ ..] if sep == "--" && !program.is_empty() => Some((folder, list, program)),
        _ => None,
    }
}

/// What `<list>` holds: each file on its line, or why nobody knows.
pub(crate) fn list_text(files: &Result<Vec<String>, String>) -> String {
    match files {
        Ok(f) => f.iter().map(|f| format!("{f}\n")).collect(),
        Err(why) => format!("{UNOBSERVED}{why}\n"),
    }
}

pub(crate) fn reads(args: &[String]) -> i32 {
    let Some((folder, list, program)) = words(args) else {
        say("usage: assay reads <folder> <list> -- <program> [args...]   (the files of the folder the program opened; its own exit code)");
        return REFUSED;
    };
    let mut c = std::process::Command::new(&program[0]);
    c.args(&program[1..]);
    // Absolute before the run: the list is the caller's file, whatever folder the program works in.
    let written = std::path::absolute(list).map_err(|e| e.to_string()).and_then(|list| {
        let o = assay_os::reads::observe(Path::new(folder), &mut c).map_err(|e| format!("cannot start `{}` ({e})", program[0]))?;
        std::fs::write(&list, list_text(&o.files)).map_err(|e| format!("list {} ({e})", list.display()))?;
        Ok(assay_os::reads::code_of(o.status))
    });
    written.unwrap_or_else(|e| {
        eprintln!("REFUSED: assay reads: {e}");
        REFUSED
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_nobody_could_make_is_never_an_empty_list() {
        assert_eq!(list_text(&Ok(vec!["a".into(), "b c".into()])), "a\nb c\n");
        assert_eq!(list_text(&Ok(vec![])), "");
        assert_eq!(list_text(&Err("no right".into())), "UNOBSERVED no right\n");
    }

    #[test]
    fn the_program_is_what_follows_the_separator_or_the_form_is_refused() {
        let w = |s: &str| s.split(' ').map(String::from).collect::<Vec<_>>();
        assert_eq!(words(&w("dir out -- sh x --")), Some(("dir", "out", &w("sh x --")[..])));
        for bad in ["dir out --", "dir out sh x", "dir -- sh x", "dir"] {
            assert_eq!(words(&w(bad)), None, "{bad}");
        }
    }
}
