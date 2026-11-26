mod contract;

use std::{
    collections::BTreeSet,
    env,
    ffi::OsStr,
    fs, io,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
    process::{Command, ExitCode},
};

use serde_json::Value;

const FMT: &[&str] = &["fmt", "--all", "--check"];
const CLIPPY: &[&str] = &[
    "clippy",
    "--workspace",
    "--all-targets",
    "--locked",
    "--",
    "-D",
    "warnings",
];
const TEST: &[&str] = &["nextest", "run", "--workspace", "--locked"];
const DOCTEST: &[&str] = &["test", "--workspace", "--doc", "--locked"];
/// The Linux release target that runs natively on Apple silicon.
const LINUX_TARGET: &str = "aarch64-unknown-linux-musl";

fn cargo(dir: &Path) -> Command {
    let mut command = Command::new(env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));
    command.current_dir(dir);
    command
}

fn run(dir: &Path, steps: &[&[&str]]) -> io::Result<()> {
    for &step in steps {
        eprintln!("{}: cargo {}", dir.display(), step.join(" "));
        let status = cargo(dir).args(step).status()?;
        if !status.success() {
            return Err(io::Error::other(format!(
                "cargo {} exited with {status}",
                step.join(" ")
            )));
        }
    }
    Ok(())
}

struct Package {
    name: String,
    dir: PathBuf,
    deps: Vec<String>,
}

/// Lists workspace packages with their directories and declared dependencies.
fn packages(root: &Path) -> Option<Vec<Package>> {
    let output = cargo(root)
        .args(["metadata", "--format-version=1", "--no-deps", "--locked"])
        .output()
        .ok()?;
    let metadata: Value = serde_json::from_slice(&output.stdout).ok()?;
    metadata
        .get("packages")?
        .as_array()?
        .iter()
        .map(|package| {
            let text = |value: &Value, key| value.get(key)?.as_str().map(str::to_owned);
            Some(Package {
                name: text(package, "name")?,
                dir: Path::new(&text(package, "manifest_path")?).parent()?.into(),
                deps: package
                    .get("dependencies")?
                    .as_array()?
                    .iter()
                    .filter_map(|dep| text(dep, "name"))
                    .collect(),
            })
        })
        .collect()
}

/// Paths with staged, unstaged or untracked changes. `None` for a clean tree
/// or an unavailable Git checkout.
fn changed_paths(root: &Path) -> Option<Vec<PathBuf>> {
    let status = Command::new("git")
        .args([
            "status",
            "--porcelain=v1",
            "-z",
            "--no-renames",
            "--untracked-files=all",
        ])
        .current_dir(root)
        .output()
        .ok()?;
    if !status.status.success() || status.stdout.is_empty() {
        return None;
    }
    status
        .stdout
        .split(|b| *b == 0)
        .filter(|entry| !entry.is_empty())
        // Porcelain v1 with -z returns two status bytes, a space, then the raw path.
        .map(|entry| Some(root.join(OsStr::from_bytes(entry.get(3..)?))))
        .collect()
}

/// The packages containing the changed paths, plus every package that depends
/// on them: the CLI tests cover `birka-core`. A path outside any package calls
/// for a workspace check, so the result is `None`.
fn affected(root: &Path, packages: &[Package], changed: &[PathBuf]) -> Option<BTreeSet<String>> {
    let mut affected = BTreeSet::new();
    for path in changed {
        let package = packages
            .iter()
            .filter(|package| package.dir != root && path.starts_with(&package.dir))
            .max_by_key(|package| package.dir.as_os_str().len())?;
        affected.insert(package.name.clone());
    }
    loop {
        let dependents: Vec<_> = packages
            .iter()
            .filter(|p| !affected.contains(&p.name) && p.deps.iter().any(|d| affected.contains(d)))
            .map(|p| p.name.clone())
            .collect();
        if dependents.is_empty() {
            return Some(affected);
        }
        affected.extend(dependents);
    }
}

/// Formatting is cheap, so it always covers the workspace.
fn check(root: &Path) -> io::Result<()> {
    let mut tests = vec!["test".to_owned(), "--all-targets".into(), "--locked".into()];
    let selection = changed_paths(root)
        .zip(packages(root))
        .and_then(|(changed, packages)| affected(root, &packages, &changed));
    match selection {
        Some(names) => tests.extend(names.into_iter().flat_map(|name| ["-p".into(), name])),
        None => tests.push("--workspace".into()),
    }
    let tests: Vec<&str> = tests.iter().map(String::as_str).collect();
    run(root, &[FMT, &tests])
}

/// Fails before the slow steps start, with the command that fixes the problem.
fn require(root: &Path, tool: &str) -> io::Result<()> {
    let found = cargo(root)
        .args([tool, "--version"])
        .output()
        .is_ok_and(|output| output.status.success());
    if found {
        Ok(())
    } else {
        Err(io::Error::other(format!(
            "cargo-{tool} is not installed. Run: cargo install --locked cargo-{tool} \
             (CI pins its version in .github/workflows/ci.yml)"
        )))
    }
}

/// Runs Clippy for Linux, so code behind `cfg(target_os = "linux")` compiles
/// on a macOS machine too. Clippy only type-checks, so the bundled SQLite is
/// replaced by a link directive and no C cross-compiler is needed.
fn linux_check(root: &Path) -> io::Result<()> {
    let sysroot = Command::new(env::var_os("RUSTC").unwrap_or_else(|| "rustc".into()))
        .args(["--print", "sysroot"])
        .output()?;
    let sysroot = OsStr::from_bytes(sysroot.stdout.trim_ascii());
    if !Path::new(sysroot)
        .join("lib/rustlib")
        .join(LINUX_TARGET)
        .is_dir()
    {
        return Err(io::Error::other(format!(
            "The {LINUX_TARGET} standard library is not installed. Run: rustup target add {LINUX_TARGET}"
        )));
    }
    eprintln!(
        "{}: cargo {} for {LINUX_TARGET}",
        root.display(),
        CLIPPY.join(" ")
    );
    let status = cargo(root)
        .args(CLIPPY)
        .env("CARGO_BUILD_TARGET", LINUX_TARGET)
        .env("LIBSQLITE3_SYS_USE_PKG_CONFIG", "1")
        .env("SQLITE3_NO_PKG_CONFIG", "1")
        .status()?;
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!(
            "cargo clippy exited with {status}"
        )))
    }
}

fn git(root: &Path, args: &[&str]) -> io::Result<Vec<u8>> {
    let output = Command::new("git").args(args).current_dir(root).output()?;
    if output.status.success() {
        Ok(output.stdout)
    } else {
        Err(io::Error::other(format!(
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        )))
    }
}

/// Mutates the lines of `birka-core` changed since the merge base with `base`,
/// uncommitted edits included, and runs the core's own unit and state machine
/// tests (ADR 0014). Untracked files are not in the diff until `git add`.
fn mutants(root: &Path, base: &str) -> io::Result<()> {
    require(root, "mutants")?;
    let merge_base = git(root, &["merge-base", base, "HEAD"])?;
    let merge_base = String::from_utf8_lossy(&merge_base);
    let diff = git(
        root,
        &["diff", merge_base.trim(), "--", "crates/birka-core"],
    )?;
    if diff.is_empty() {
        eprintln!("birka-core has no changes since {base}: nothing to mutate.");
        return Ok(());
    }
    fs::create_dir_all(root.join("target"))?;
    fs::write(root.join("target/mutants.diff"), diff)?;
    run(
        root,
        &[&[
            "mutants",
            "--package",
            "birka-core",
            "--in-diff",
            "target/mutants.diff",
            "--output",
            "target",
        ]],
    )
}

fn main() -> ExitCode {
    let Ok(root) = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .canonicalize()
    else {
        eprintln!("Cannot locate the workspace root.");
        return ExitCode::FAILURE;
    };
    let args: Vec<_> = env::args_os().skip(1).collect();
    let args: Option<Vec<&str>> = args.iter().map(|arg| arg.to_str()).collect();
    let result = match args.as_deref().unwrap_or_default() {
        ["check"] => check(&root),
        ["ci"] => require(&root, "nextest")
            .and_then(|()| contract::check_ci(&root))
            .and_then(|()| run(&root, &[FMT, CLIPPY, TEST, DOCTEST])),
        ["schema"] => contract::write_snapshots(&root),
        ["check-contract", base] => contract::check(&root, base),
        ["linux-check"] => linux_check(&root),
        ["mutants"] => mutants(&root, "origin/main"),
        ["mutants", base] => mutants(&root, base),
        _ => {
            eprintln!(
                "Usage: cargo xtask <check|ci|schema|check-contract BASE|linux-check|mutants [base]>"
            );
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn package(name: &str, dir: &str, deps: &[&str]) -> Package {
        Package {
            name: name.into(),
            dir: Path::new("/ws").join(dir),
            deps: deps.iter().map(|&dep| dep.into()).collect(),
        }
    }

    fn workspace() -> Vec<Package> {
        vec![
            package(
                "birka",
                "crates/birka",
                &["birka-core", "birka-testkit", "clap"],
            ),
            package("birka-core", "crates/birka-core", &["rusqlite"]),
            package("birka-testkit", "crates/birka-testkit", &[]),
            package("xtask", "xtask", &["serde_json"]),
        ]
    }

    fn select(paths: &[&str]) -> Option<Vec<String>> {
        let changed: Vec<_> = paths
            .iter()
            .map(|path| Path::new("/ws").join(path))
            .collect();
        affected(Path::new("/ws"), &workspace(), &changed).map(|names| names.into_iter().collect())
    }

    #[test]
    fn a_library_change_also_tests_its_dependents() {
        assert_eq!(
            select(&["crates/birka-core/src/store.rs"]),
            Some(vec!["birka".into(), "birka-core".into()])
        );
        assert_eq!(
            select(&["crates/birka-testkit/src/lib.rs"]),
            Some(vec!["birka".into(), "birka-testkit".into()])
        );
    }

    #[test]
    fn a_leaf_change_tests_only_its_package() {
        assert_eq!(
            select(&["crates/birka/tests/cli.rs", "xtask/src/main.rs"]),
            Some(vec!["birka".into(), "xtask".into()])
        );
    }

    #[test]
    fn dependents_are_followed_transitively() {
        let packages = vec![
            package("a", "a", &[]),
            package("b", "b", &["a"]),
            package("c", "c", &["b"]),
        ];
        let changed = [Path::new("/ws/a/lib.rs").to_owned()];
        let selected = affected(Path::new("/ws"), &packages, &changed);
        assert_eq!(
            selected.map(|names| names.into_iter().collect::<Vec<_>>()),
            Some(vec!["a".into(), "b".into(), "c".into()])
        );
    }

    #[test]
    fn the_innermost_package_owns_a_path() {
        let packages = vec![
            package("outer", "outer", &[]),
            package("inner", "outer/inner", &[]),
        ];
        let changed = [Path::new("/ws/outer/inner/src/lib.rs").to_owned()];
        let selected = affected(Path::new("/ws"), &packages, &changed);
        assert_eq!(
            selected.map(|names| names.into_iter().collect::<Vec<_>>()),
            Some(vec!["inner".into()])
        );
    }

    #[test]
    fn a_change_outside_every_package_selects_the_workspace() {
        assert_eq!(select(&["Cargo.lock"]), None);
        assert_eq!(select(&["docs/agents/testing.md"]), None);
        assert_eq!(
            select(&["crates/birka/src/main.rs", ".github/workflows/ci.yml"]),
            None
        );
    }

    #[test]
    fn a_sibling_with_a_shared_name_prefix_is_not_a_parent() {
        assert_eq!(select(&["crates/birka-corex/lib.rs"]), None);
    }
}
