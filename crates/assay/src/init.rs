//! `assay init` (C29): the `assay.conf` of a Rust repository, written from the ONE template of assay.
//! WARNING: a project never copies a sibling's `assay.conf` (2026-12-11: a copied `quota on` refused two benches
//! the operator had turned off). What every project shares lives in `template.conf`; what differs (where the
//! crates are) is READ from the project's own Cargo workspace, never written by hand.

/// The template, compiled in: the binary carries it, so every machine writes the same text.
pub const TEMPLATE: &str = include_str!("../template.conf");

/// The members of a Cargo workspace manifest, in order: the `members = [...]` strings (one line or several),
/// plus `.` when the root manifest is also a package. A plain package (no `[workspace]`) is `.` alone.
pub fn members(cargo_toml: &str) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    let mut section = "";
    let mut in_members = false;
    let mut package = false;
    for line in cargo_toml.lines() {
        let l = line.split('#').next().unwrap_or("").trim();
        if l.starts_with('[') && !in_members {
            section = if l == "[workspace]" { "workspace" } else if l == "[package]" { "package" } else { "other" };
            package |= section == "package";
            continue;
        }
        if section == "workspace" && !in_members && l.starts_with("members") && l.contains('=') {
            in_members = true;
        }
        if in_members {
            out.extend(quoted(l));
            if l.contains(']') {
                in_members = false;
            }
        }
    }
    if package && !out.iter().any(|m| m == ".") {
        out.insert(0, ".".into());
    }
    out
}

/// The `"..."` strings of a line.
fn quoted(line: &str) -> Vec<String> {
    line.split('"').skip(1).step_by(2).map(str::to_string).collect()
}

/// The text of `assay.conf`: the template with the crates of `members` (under `prefix`, the folder of the
/// workspace manifest relative to the repository root, `""` at the root) and the project's build `name` (the
/// mutants' own build folder, C14). `None` = no member: nothing to test.
pub fn render(prefix: &str, members: &[String], name: &str) -> Option<String> {
    if members.is_empty() {
        return None;
    }
    let at = |m: &str, tail: &str| {
        let m = m.trim_end_matches('/');
        let dir = if m == "." { String::new() } else { format!("{m}/") };
        format!("{prefix}{dir}{tail}")
    };
    let manifests: Vec<String> = members.iter().map(|m| at(m, "Cargo.toml")).collect();
    let sources: Vec<String> = members.iter().map(|m| at(m, "src/*.rs")).collect();
    Some(TEMPLATE.replace("{manifests}", &manifests.join(" ")).replace("{sources}", &sources.join(" ")).replace("{name}", name))
}

/// The project's build name: `name X` of `forge.conf`, else the repository folder's name.
pub fn build_name(forge_conf: Option<&str>, folder: &str) -> String {
    forge_conf.and_then(|t| t.lines().find_map(|l| l.trim().strip_prefix("name ").map(str::trim))).filter(|n| !n.is_empty()).unwrap_or(folder).to_string()
}

/// The folder of the workspace manifest, from `forge.conf` (`workdir X`): `X/`, or `""` at the root.
pub fn prefix(forge_conf: Option<&str>) -> String {
    let w = forge_conf.and_then(|t| t.lines().find_map(|l| l.trim().strip_prefix("workdir ").map(str::trim))).unwrap_or(".");
    if w.is_empty() || w == "." { String::new() } else { format!("{}/", w.trim_end_matches('/')) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn members_are_read_on_one_line_or_several_with_the_root_package() {
        assert_eq!(members("[workspace]\nresolver = \"3\"\nmembers = [\"crates/*\"]\n"), vec!["crates/*"]);
        let t = "[package]\nname = \"x\"\n[workspace]\nmembers = [\n  \"crates/a\", # one\n  \"crates/b\",\n]\nexclude = [\"bancs\"]\n";
        assert_eq!(members(t), vec![".", "crates/a", "crates/b"], "the root package, never `exclude`");
        assert_eq!(members("[workspace]\nmembers = [\".\", \"crates/a\"]\n[package]\nname = \"x\"\n"), vec![".", "crates/a"]);
        assert_eq!(members("[package]\nname = \"x\"\n[dependencies]\nmembers = \"no\"\n"), vec!["."]);
        assert!(members("[dependencies]\nx = \"1\"\n").is_empty());
    }

    /// Sabotage (seen red 2026-12-11): the template copied with `quota on`, or a placeholder left unfilled.
    #[test]
    fn the_rendered_conf_reads_whole_with_the_fleet_settings() {
        let t = render("rs/", &["crates/*".into(), ".".into()], "proj").unwrap();
        assert!(t.contains("mutate-env FORGE_NAME=proj-mutants FORGE_PRIORITY=0\n"), "the mutants build in their own folder, behind every build someone waits for");
        assert!(t.contains("\nmanifests rs/crates/*/Cargo.toml rs/Cargo.toml\n"), "{t}");
        assert!(t.contains("\nmutate-paths rs/crates/*/src/*.rs rs/src/*.rs\n"));
        assert!(t.contains("\nquota off\n"), "the fleet choice (operator, 2026-12-10)");
        assert!(!t.contains("{manifests}") && !t.contains("{sources}"));
        let s = crate::settings::read(&assay_config::parse(&t).unwrap()).unwrap();
        assert!(!s.mutate_paths.is_empty());
        assert_eq!(render("", &[], "x"), None);
    }

    /// assay's own bench IS the template (no hand-kept copy beside it): a drift between them is red.
    #[test]
    fn assay_benches_itself_with_the_template() {
        let own = include_str!("../../../assay.conf");
        assert_eq!(render("", &members(include_str!("../../../Cargo.toml")), "assay").as_deref(), Some(own));
    }

    #[test]
    fn the_workspace_folder_comes_from_forge_conf() {
        assert_eq!(prefix(Some("name x\nworkdir rs\n")), "rs/");
        assert_eq!(prefix(Some("name x\nworkdir .\n")), "");
        assert_eq!(prefix(None), "");
        assert_eq!(build_name(Some("name x\nworkdir rs\n"), "folder"), "x");
        assert_eq!(build_name(None, "folder"), "folder");
    }
}
