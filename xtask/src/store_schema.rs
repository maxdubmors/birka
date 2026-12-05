//! Keeps a branch to one Store migration (ADR 0016). The base schema is the
//! last one a Store can have, so a branch amends its own migration instead of
//! stacking a second one on top of it.

use std::{fs, io, path::Path};

const STORE: &str = "crates/birka-core/src/store.rs";
const FIXTURES: &str = "crates/birka-core/tests/fixtures";
const RULE: &str = "See the Store schema row in docs/agents/testing.md.";

/// Fails if the working tree raises `SCHEMA_VERSION` more than once past `base`
/// or keeps a Store fixture of a version that `base` never had.
pub(super) fn check(root: &Path, base: &str) -> io::Result<()> {
    let shipped = schema_version(&super::git(root, &["show", &format!("{base}:{STORE}")])?)?;
    let current = schema_version(&fs::read(root.join(STORE))?)?;
    if current > shipped + 1 {
        return Err(io::Error::other(format!(
            "SCHEMA_VERSION is {current}, but {base} has {shipped}. Amend this branch's migration to version {}. {RULE}",
            shipped + 1
        )));
    }
    let fixtures = match fs::read_dir(root.join(FIXTURES)) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        entries => entries?,
    };
    for entry in fixtures {
        let name = entry?.file_name();
        let version = name.to_str().and_then(|name| {
            name.strip_prefix("store-v")?
                .strip_suffix(".db")?
                .parse::<u32>()
                .ok()
        });
        if let Some(version) = version
            && version > shipped
        {
            return Err(io::Error::other(format!(
                "{FIXTURES}/{} records schema version {version}, which no Store at {base} has. Keep fixtures up to version {shipped}. {RULE}",
                name.to_string_lossy()
            )));
        }
    }
    Ok(())
}

fn schema_version(source: &[u8]) -> io::Result<u32> {
    String::from_utf8_lossy(source)
        .lines()
        .find_map(|line| {
            line.trim()
                .strip_prefix("pub(crate) const SCHEMA_VERSION: u32 = ")?
                .strip_suffix(';')?
                .parse::<u32>()
                .ok()
        })
        .ok_or_else(|| io::Error::other(format!("Cannot find SCHEMA_VERSION in {STORE}.")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_branch_raises_the_schema_once_and_keeps_fixtures_of_shipped_versions() -> io::Result<()> {
        let sandbox = birka_testkit::Sandbox::new()?;
        let root = sandbox.root().join("project");
        let git = |args: &[&str]| -> io::Result<String> {
            let result = sandbox.run(sandbox.command("git").args(args))?;
            if !result.status.success() {
                return Err(io::Error::other(String::from_utf8_lossy(&result.stderr)));
            }
            String::from_utf8(result.stdout).map_err(io::Error::other)
        };
        let store = root.join(STORE);
        let fixtures = root.join(FIXTURES);
        let version = |n: u32| {
            fs::write(
                &store,
                format!("pub(crate) const SCHEMA_VERSION: u32 = {n};\n"),
            )
        };
        git(&["init", "-q"])?;
        fs::create_dir_all(
            store
                .parent()
                .ok_or_else(|| io::Error::other("no parent"))?,
        )?;
        version(3)?;
        git(&["add", "--", STORE])?;
        let base = git(&["write-tree"])?;
        let base = base.trim();

        version(4)?;
        check(&root, base)?;
        fs::create_dir_all(&fixtures)?;
        fs::write(fixtures.join("store-v3.db"), b"")?;
        check(&root, base)?;
        fs::write(fixtures.join("store-v4.db"), b"")?;
        assert!(check(&root, base).is_err_and(|e| e.to_string().contains("store-v4.db")));
        fs::remove_file(fixtures.join("store-v4.db"))?;
        version(5)?;
        assert!(check(&root, base).is_err_and(|e| e.to_string().contains("version 4")));
        Ok(())
    }
}
