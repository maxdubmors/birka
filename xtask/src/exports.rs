//! Rust reports no `dead_code` for a `pub use` of the core, and a core test can
//! keep a dead export alive, so this step requires that every function the
//! core exports is imported in the source of a crate that depends on it.
//!
//! Types are exempt: a consumer reaches the type of a public field or return
//! value without naming it, and the type must stay public all the same.

use std::{collections::BTreeSet, fs, io, path::Path};

use crate::{Package, packages};

const CORE: &str = "birka-core";

/// Names that the `pub use` items of `lib` export, aliases included.
fn exported_names(lib: &str) -> Vec<&str> {
    let mut names = Vec::new();
    let mut rest = lib;
    while let Some(start) = rest.find("pub use ") {
        let item = &rest[start + "pub use ".len()..];
        let end = item.find(';').unwrap_or(item.len());
        names.extend(
            item[..end]
                .split(['{', '}', ','])
                .map(str::trim)
                .filter(|path| !path.is_empty() && !path.ends_with("::"))
                .map(|path| match path.split_once(" as ") {
                    Some((_, alias)) => alias.trim(),
                    None => path.rsplit("::").next().unwrap_or(path),
                })
                .filter(|name| *name != "self" && *name != "*"),
        );
        rest = &item[end..];
    }
    names
}

/// The identifier that starts `text` after any whitespace.
fn ident(text: &str) -> &str {
    let text = text.trim_start();
    let end = text
        .find(|c: char| !c.is_alphanumeric() && c != '_')
        .unwrap_or(text.len());
    &text[..end]
}

/// Names that `source` takes from the core: `birka_core::name` paths and the
/// first segment of each entry in `use birka_core::{…}`.
fn imported_names(source: &str) -> Vec<&str> {
    let mut names = Vec::new();
    for (start, _) in source.match_indices("birka_core::") {
        let after = &source[start + "birka_core::".len()..];
        let Some(group) = after.strip_prefix('{') else {
            names.push(ident(after));
            continue;
        };
        let (mut depth, mut entry) = (0, 0);
        for (i, c) in group.char_indices() {
            match c {
                '{' => depth += 1,
                '}' if depth == 0 => {
                    names.push(ident(&group[entry..i]));
                    break;
                }
                '}' => depth -= 1,
                ',' if depth == 0 => {
                    names.push(ident(&group[entry..i]));
                    entry = i + 1;
                }
                _ => {}
            }
        }
    }
    names.retain(|name| !name.is_empty());
    names
}

/// What the `.rs` files below `dir` import from the core.
fn imports(dir: &Path, found: &mut BTreeSet<String>) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            imports(&path, found)?;
        } else if path.extension().is_some_and(|e| e == "rs") {
            let source = fs::read_to_string(&path)?;
            found.extend(imported_names(&source).into_iter().map(str::to_owned));
        }
    }
    Ok(())
}

/// Exported functions of `lib` that no consumer imports, in declaration order.
/// Rust naming tells a function (`snake_case`) from a type or a constant.
fn unused<'a>(lib: &'a str, consumers: &BTreeSet<String>) -> Vec<&'a str> {
    exported_names(lib)
        .into_iter()
        .filter(|name| name.starts_with(|c: char| c.is_lowercase()))
        .filter(|name| !consumers.contains(*name))
        .collect()
}

/// Reads only `src` of the dependents: a test that names an export does not
/// make it part of the product.
pub(super) fn check(root: &Path) -> io::Result<()> {
    let packages = packages(root).ok_or_else(|| io::Error::other("cargo metadata failed"))?;
    let core = packages
        .iter()
        .find(|p| p.name == CORE)
        .ok_or_else(|| io::Error::other(format!("{CORE} is not a workspace member")))?;
    let lib = fs::read_to_string(core.dir.join("src/lib.rs"))?;
    let mut consumers = BTreeSet::new();
    for package in packages.iter().filter(|p| depends_on_core(p)) {
        imports(&package.dir.join("src"), &mut consumers)?;
    }
    let unused = unused(&lib, &consumers);
    if unused.is_empty() {
        return Ok(());
    }
    Err(io::Error::other(format!(
        "{CORE} exports functions that no dependent crate calls in src/: {}. \
         Remove them or make them pub(crate).",
        unused.join(", ")
    )))
}

fn depends_on_core(package: &Package) -> bool {
    package.name != CORE && package.deps.iter().any(|dep| dep == CORE)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exports_are_read_across_lines_nested_groups_and_aliases() {
        let lib = "mod store;\npub mod config;\npub use store::Store;\n\
                   pub use issue::{\n    Comment, Issue,\n    nested::{Deep, self},\n};\n\
                   pub use rusqlite::version as sqlite_version;\npub(crate) use x::Hidden;\n";
        assert_eq!(
            exported_names(lib),
            ["Store", "Comment", "Issue", "Deep", "sqlite_version"]
        );
    }

    #[test]
    fn imports_are_read_from_paths_and_nested_use_groups() {
        let source = "use birka_core::{\n    ActorName, Error,\n    config::{Config, Setting},\n    \
                      Store as Db,\n};\nlet v = birka_core::sqlite_version();\n\
                      let actor = resolve_actor()?;\n";
        assert_eq!(
            imported_names(source),
            ["ActorName", "Error", "config", "Store", "sqlite_version"]
        );
    }

    #[test]
    fn a_function_whose_name_is_only_a_local_variable_is_unused() {
        let consumers: BTreeSet<String> = imported_names(
            "use birka_core::Store;\nlet actor = 1;\nbirka_core::sqlite_version();\n",
        )
        .into_iter()
        .map(str::to_owned)
        .collect();
        let lib = "pub use context::{actor, data_dir};\n\
                   pub use rusqlite::version as sqlite_version;\n";
        assert_eq!(unused(lib, &consumers), ["actor", "data_dir"]);
    }

    #[test]
    fn a_type_reached_through_a_field_needs_no_named_use() {
        let lib = "pub use issue::{Blocker, Issue};\npub use store::MAX_DEPTH;\n";
        assert_eq!(unused(lib, &BTreeSet::new()), Vec::<&str>::new());
    }
}
