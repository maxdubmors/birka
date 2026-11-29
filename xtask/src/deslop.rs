//! Architectural lints by deslop-please. `.deslop-please.allow` lists every
//! diagnostic that the workspace has today, so a new one fails the step and so
//! does a line whose diagnostic is gone.

use std::{collections::BTreeSet, ffi::OsStr, fs, io, path::Path, process::Command};

use crate::{LINUX_TARGET, tool};

/// CI installs the same version: another version may word its entries differently.
const VERSION: &str = "0.2.0";
const ALLOW: &str = ".deslop-please.allow";
/// A run sees one `cfg`. Fixed targets give both CI runners the same list.
const TARGETS: [&str; 2] = ["aarch64-apple-darwin", LINUX_TARGET];

/// Fails when the diagnostics differ from the committed allow file.
pub fn check(root: &Path) -> io::Result<()> {
    let current = diagnostics(root)?;
    match verdict(&committed(root)?, &current) {
        Ok(()) => Ok(()),
        Err(report) => {
            eprintln!(
                "{report}\n\
                 `deslop-please --target <triple>` in the root and `deslop-please` in web/ show each \
                 diagnostic. Fix its cause, or record it with \
                 `cargo xtask deslop --update` (see CODING_STANDARDS.md)."
            );
            Err(io::Error::other(format!(
                "{ALLOW} differs from the diagnostics"
            )))
        }
    }
}

/// Rewrites the allow file to the diagnostics of the workspace.
pub fn update(root: &Path) -> io::Result<()> {
    let current = diagnostics(root)?;
    fs::write(root.join(ALLOW), updated(&committed(root)?, &current))
}

/// A missing file lists nothing, so every diagnostic reads as new.
fn committed(root: &Path) -> io::Result<String> {
    match fs::read_to_string(root.join(ALLOW)) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        result => result,
    }
}

/// The entries that deslop-please writes for every Rust target and for `web/`,
/// merged.
fn diagnostics(root: &Path) -> io::Result<BTreeSet<String>> {
    require_pinned()?;
    let dir = root.join("target/deslop");
    fs::create_dir_all(&dir)?;
    let mut current = BTreeSet::new();
    for target in TARGETS {
        let file = dir.join(format!("{target}.allow"));
        current.extend(run(root, &["--target", target], &file)?);
    }
    // deslop-please looks for a TypeScript manifest only in the directory it
    // runs in, and the workspace root has none. Its entries name the package
    // `birka-web`, so they share the allow file with the Rust ones.
    current.extend(run(&root.join("web"), &[], &dir.join("web.allow"))?);
    Ok(current)
}

/// The entries of one deslop-please run in `dir`, written through `file`.
fn run(dir: &Path, args: &[&str], file: &Path) -> io::Result<Vec<String>> {
    // `--update-allow` replaces the file, so a past run leaves nothing in it.
    let command = [&["deslop-please"], args].concat().join(" ");
    eprintln!("{}: {command}", dir.display());
    let args = args.iter().map(OsStr::new);
    let output = [OsStr::new("--update-allow"), file.as_os_str()];
    tool(dir, "deslop-please", args.chain(output))?;
    Ok(entries(&fs::read_to_string(file)?)
        .map(str::to_owned)
        .collect())
}

/// Fails before the first run, with the command that installs the pinned version.
fn require_pinned() -> io::Result<()> {
    let found = Command::new("deslop-please")
        .arg("--version")
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_owned());
    let wanted = format!("deslop-please {VERSION}");
    if found.as_deref() != Some(wanted.as_str()) {
        return Err(io::Error::other(format!(
            "{wanted} is required, found {}. Run: bash scripts/install-tools.sh",
            found.as_deref().unwrap_or("none")
        )));
    }
    Ok(())
}

/// Fails with the entries that the diagnostics added and those they dropped.
fn verdict(committed: &str, current: &BTreeSet<String>) -> Result<(), String> {
    let listed: BTreeSet<String> = entries(committed).map(str::to_owned).collect();
    let mut report = Vec::new();
    for (title, differ) in [
        ("new diagnostics:", current.difference(&listed)),
        (
            "lines whose diagnostic is gone:",
            listed.difference(current),
        ),
    ] {
        let lines: Vec<String> = differ.map(|entry| format!("  {entry}")).collect();
        if !lines.is_empty() {
            report.push(title.to_owned());
            report.extend(lines);
        }
    }
    if report.is_empty() {
        Ok(())
    } else {
        Err(report.join("\n"))
    }
}

/// The allow file for `current`: kept entries stay under their comments, gone
/// ones are dropped, and new ones are appended for a reviewer to place.
fn updated(committed: &str, current: &BTreeSet<String>) -> String {
    let listed: BTreeSet<&str> = entries(committed).collect();
    let mut text = String::new();
    for line in committed.lines() {
        let entry = line.trim();
        if entry.is_empty() || entry.starts_with('#') || current.contains(entry) {
            text.push_str(line);
            text.push('\n');
        }
    }
    for entry in current
        .iter()
        .filter(|entry| !listed.contains(entry.as_str()))
    {
        text.push_str(entry);
        text.push('\n');
    }
    text
}

/// The lines of an allow file that name a diagnostic, without comments and blanks.
fn entries(text: &str) -> impl Iterator<Item = &str> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(entries: &[&str]) -> BTreeSet<String> {
        entries.iter().map(|&entry| entry.to_owned()).collect()
    }

    const COMMITTED: &str = "# data types: their fields are the interface\n\
                             field-leak a::Dto::name\n\
                             \n\
                             tangle a::A,a::B\n";

    #[test]
    fn the_same_entries_pass_whatever_the_comments() {
        assert_eq!(
            verdict(
                COMMITTED,
                &set(&["tangle a::A,a::B", "field-leak a::Dto::name"])
            ),
            Ok(())
        );
    }

    #[test]
    fn a_new_diagnostic_and_a_line_without_one_both_fail() {
        assert_eq!(
            verdict(
                COMMITTED,
                &set(&["field-leak a::Dto::name", "module-cycle a,b"]),
            ),
            Err("new diagnostics:\n  module-cycle a,b\n\
                 lines whose diagnostic is gone:\n  tangle a::A,a::B"
                .to_owned())
        );
    }

    #[test]
    fn an_update_keeps_the_comments_and_appends_new_entries() {
        let text = updated(
            COMMITTED,
            &set(&[
                "field-leak a::Dto::name",
                "wide-directory src/",
                "module-cycle a,b",
            ]),
        );
        assert_eq!(
            text,
            "# data types: their fields are the interface\n\
             field-leak a::Dto::name\n\
             \n\
             module-cycle a,b\n\
             wide-directory src/\n"
        );
        assert_eq!(
            updated(
                &text,
                &set(&[
                    "field-leak a::Dto::name",
                    "module-cycle a,b",
                    "wide-directory src/"
                ])
            ),
            text
        );
    }

    /// Clearing a block leaves its comment for a reviewer to delete with the
    /// decision it records: the update cannot tell the comment is spent.
    #[test]
    fn an_update_keeps_the_order_of_blocks_and_a_cleared_comment() {
        let committed = "# debt: #85\n\
                         tangle a::A,a::B\n\
                         \n\
                         # data types\n\
                         field-leak a::Dto::name\n";
        assert_eq!(
            updated(committed, &set(&["field-leak a::Dto::name"])),
            "# debt: #85\n\
             \n\
             # data types\n\
             field-leak a::Dto::name\n"
        );
    }
}
