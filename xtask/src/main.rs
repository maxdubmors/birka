mod contract;
mod deslop;
mod exports;
mod github;
mod payload;
mod store_schema;
mod visibility;

use std::{
    collections::BTreeSet,
    env,
    ffi::OsStr,
    fs,
    io::{self, Write},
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
    "--features",
    "birka/nightly-tests",
    "--locked",
    "--",
    "-D",
    "warnings",
];
const TEST: &[&str] = &["nextest", "run", "--workspace", "--locked"];
const DOCTEST: &[&str] = &["test", "--workspace", "--doc", "--locked"];
/// xtask is running while this builds, so it stays out of the rebuild check.
const BUILD: &[&str] = &["build", "--workspace", "--exclude", "xtask", "--locked"];
/// The Linux release target that runs natively on Apple silicon.
const LINUX_TARGET: &str = "aarch64-unknown-linux-musl";

fn cargo(dir: &Path) -> Command {
    let mut command = Command::new(env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));
    command.current_dir(dir);
    command
}

fn run(dir: &Path, steps: &[&[&str]]) -> io::Result<()> {
    steps.iter().try_for_each(|step| run_with(dir, step, &[]))
}

fn run_with(dir: &Path, step: &[&str], envs: &[(&str, &str)]) -> io::Result<()> {
    eprintln!("{}: cargo {}", dir.display(), step.join(" "));
    let status = cargo(dir).args(step).envs(envs.iter().copied()).status()?;
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!(
            "cargo {} exited with {status}",
            step.join(" ")
        )))
    }
}

struct Package {
    name: String,
    dir: PathBuf,
    deps: Vec<String>,
    targets: Vec<CargoTarget>,
}

struct CargoTarget {
    name: String,
    kind: String,
    source: PathBuf,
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
                targets: package
                    .get("targets")?
                    .as_array()?
                    .iter()
                    .map(|target| {
                        Some(CargoTarget {
                            name: text(target, "name")?,
                            kind: target
                                .get("kind")?
                                .as_array()?
                                .first()?
                                .as_str()?
                                .to_owned(),
                            source: text(target, "src_path")?.into(),
                        })
                    })
                    .collect::<Option<_>>()?,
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

/// Formatting and the source checks are cheap, so they always cover the workspace.
fn check(root: &Path) -> io::Result<()> {
    let selection = changed_paths(root)
        .zip(packages(root))
        .and_then(|(changed, packages)| affected(root, &packages, &changed));
    test_hygiene(root)?;
    against_ci_base(root, store_schema::check)?;
    exports::check(root)?;
    payload::check(root)?;
    run(root, &[FMT])?;
    check_steps(selection).iter().try_for_each(|step| {
        let step: Vec<&str> = step.iter().map(String::as_str).collect();
        run_with(root, &step, &[])
    })
}

fn test_hygiene(root: &Path) -> io::Result<()> {
    tool(root, "python3", ["scripts/test_hygiene.py"])
}

/// Runs a program other than cargo. A missing program names the CI step that
/// pins it, so a local run fails with the fix instead of a bare `NotFound`.
fn tool<I, S>(dir: &Path, program: &str, args: I) -> io::Result<()>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let status = Command::new(program)
        .args(args)
        .current_dir(dir)
        .status()
        .map_err(|error| match error.kind() {
            io::ErrorKind::NotFound => io::Error::other(format!(
                "{program} is not installed. Run: bash scripts/install-tools.sh"
            )),
            _ => error,
        })?;
    if !status.success() {
        return Err(io::Error::other(format!("{program} exited with {status}")));
    }
    Ok(())
}

/// Lints the workflows and the scripts outside them, then tests the release
/// scripts. actionlint passes `run:` blocks to shellcheck only when it is
/// installed, so shellcheck runs first and fails a machine without it.
fn lint_ci(root: &Path) -> io::Result<()> {
    let mut scripts = fs::read_dir(root.join("scripts"))?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<io::Result<Vec<_>>>()?;
    scripts.retain(|path| path.extension() == Some(OsStr::new("sh")));
    scripts.sort();
    tool(root, "shellcheck", &scripts)?;
    tool(root, "actionlint", [] as [&str; 0])?;
    tool(root, "python3", ["scripts/tests/test_release.py"])
}

/// Clippy and tests for the selected packages, or the workspace for `None`.
/// The workspace denies pedantic lints, so a passing check must lint too.
fn check_steps(selection: Option<BTreeSet<String>>) -> [Vec<String>; 2] {
    let scope: Vec<String> = match selection {
        Some(names) => names
            .into_iter()
            .flat_map(|name| ["-p".into(), name])
            .collect(),
        None => vec!["--workspace".into()],
    };
    let step = |head: &[&str], tail: &[&str]| -> Vec<String> {
        head.iter()
            .map(|&arg| arg.to_owned())
            .chain(scope.iter().cloned())
            .chain(tail.iter().map(|&arg| arg.to_owned()))
            .collect()
    };
    [
        step(
            &["clippy", "--all-targets", "--locked"],
            &["--", "-D", "warnings"],
        ),
        step(&["test", "--all-targets", "--locked"], &[]),
    ]
}

/// Points every worktree of this clone at the tracked hooks in `.githooks`.
fn install_hooks(root: &Path) -> io::Result<()> {
    let status = Command::new("git")
        .current_dir(root)
        .args(["config", "core.hooksPath", ".githooks"])
        .status()?;
    if !status.success() {
        return Err(io::Error::other(format!("git config exited with {status}")));
    }
    eprintln!("Git hooks now run from .githooks in every worktree of this clone.");
    Ok(())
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
            "cargo-{tool} is not installed. Run: bash scripts/install-tools.sh"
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

/// The prefix of every environment variable that changes `birka` for a test.
const KNOB_PREFIX: &[u8] = b"BIRKA_TEST_";

/// Names of test knobs whose text a binary still holds.
fn knob_names(binary: &[u8]) -> BTreeSet<String> {
    binary
        .split(|&b| !(b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_'))
        .filter_map(|word| {
            let start = word
                .windows(KNOB_PREFIX.len())
                .position(|window| window == KNOB_PREFIX)?;
            word.get(start..)
        })
        .map(|name| String::from_utf8_lossy(name).into_owned())
        .collect()
}

/// Builds `birka` as a packager might, with every workspace feature, and fails
/// if the binary still names a test knob. A knob read through `test_knob!` in
/// the core is compiled out unless a test build arms `fail`.
fn release_knobs(root: &Path) -> io::Result<()> {
    run(
        root,
        &[&[
            "build",
            "--release",
            "--locked",
            "--workspace",
            "--all-features",
            "--bin",
            "birka",
        ]],
    )?;
    let knobs = knob_names(&fs::read(root.join("target/release/birka"))?);
    if knobs.is_empty() {
        Ok(())
    } else {
        Err(io::Error::other(format!(
            "the --all-features release binary reads test knobs: {}. Read them through test_knob! in birka-core",
            knobs.into_iter().collect::<Vec<_>>().join(", ")
        )))
    }
}

fn git(root: &Path, args: &[&str]) -> io::Result<Vec<u8>> {
    git_with_index(root, args, None)
}

fn git_with_index(root: &Path, args: &[&str], index: Option<&Path>) -> io::Result<Vec<u8>> {
    let mut command = Command::new("git");
    if let Some(index) = index {
        command.env("GIT_INDEX_FILE", index);
    }
    let output = command.args(args).current_dir(root).output()?;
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

/// Escapes control characters, so a ref or a filename cannot break a line of output.
fn one_line(text: &str) -> String {
    let mut line = String::with_capacity(text.len());
    for ch in text.chars() {
        if ch.is_control() {
            line.extend(ch.escape_default());
        } else {
            line.push(ch);
        }
    }
    line
}

/// GitHub passes the PR base or the previous `main` tip in `BIRKA_CI_BASE`.
/// Locally a branch is compared with the commit it forked from, so changes that
/// `main` gained later do not look like the branch's own. Without `origin/main`
/// the working tree is compared with `HEAD`. A source archive has no history,
/// so the check is skipped.
fn against_ci_base(root: &Path, check: fn(&Path, &str) -> io::Result<()>) -> io::Result<()> {
    let base = match env::var("BIRKA_CI_BASE") {
        Ok(base) => base,
        Err(env::VarError::NotUnicode(_)) => {
            return Err(io::Error::other("Invalid BIRKA_CI_BASE."));
        }
        Err(env::VarError::NotPresent) => {
            match git(root, &["merge-base", "HEAD", "refs/remotes/origin/main"])
                .or_else(|_| git(root, &["rev-parse", "--verify", "HEAD"]))
            {
                Ok(base) => String::from_utf8_lossy(&base).trim().to_owned(),
                Err(_) => return Ok(()),
            }
        }
    };
    check(root, &base)
}

fn merge_base(root: &Path, base: &str) -> io::Result<String> {
    let commit = git(root, &["merge-base", base, "HEAD"])?;
    Ok(String::from_utf8_lossy(&commit).trim().to_owned())
}

/// Builds `birka` at the merge base with `base` and prints its path, so a test
/// for a fix can run against the binary without it (docs/agents/testing.md).
/// The checkout is reused, and its own target directory keeps builds incremental.
fn base_bin(root: &Path, base: &str) -> io::Result<()> {
    let commit = merge_base(root, base)?;
    let dir = root.join("target/base");
    let src = dir.join("src");
    let utf8 = |path: &Path| {
        path.to_str()
            .map(str::to_owned)
            .ok_or_else(|| io::Error::other(format!("non-UTF-8 path {}", path.display())))
    };
    git(root, &["worktree", "prune"])?;
    if src.is_dir() {
        git(
            &src,
            &["checkout", "--quiet", "--detach", "--force", &commit],
        )?;
    } else {
        git(
            root,
            &[
                "worktree",
                "add",
                "--quiet",
                "--detach",
                &utf8(&src)?,
                &commit,
            ],
        )?;
    }
    // Build as integration tests do: only their dev-dependencies arm the core's test knobs.
    run_with(
        &src,
        &["build", "--locked", "--package", "birka", "--tests"],
        &[("CARGO_TARGET_DIR", &utf8(&dir.join("target"))?)],
    )?;
    writeln!(io::stdout(), "{}", dir.join("target/debug/birka").display())
}

/// The diff of `birka-core` since `commit` with uncommitted edits and
/// untracked files, so a new module is mutated before anyone runs `git add`.
fn core_diff(root: &Path, commit: &str) -> io::Result<Vec<u8>> {
    const CORE: &str = "crates/birka-core";
    let mut diff = git(root, &["diff", commit, "--", CORE])?;
    let untracked = git(
        root,
        &[
            "ls-files",
            "--others",
            "--exclude-standard",
            "-z",
            "--",
            CORE,
        ],
    )?;
    for path in untracked
        .split(|&byte| byte == 0)
        .filter(|path| !path.is_empty())
    {
        let output = Command::new("git")
            .args(["diff", "--no-index", "--", "/dev/null"])
            .arg(OsStr::from_bytes(path))
            .current_dir(root)
            .output()?;
        // `--no-index` exits with 1 when the files differ, as they always do here.
        if output.status.code() != Some(1) {
            return Err(io::Error::other(format!(
                "git diff --no-index failed for {}: {}",
                String::from_utf8_lossy(path),
                String::from_utf8_lossy(&output.stderr).trim()
            )));
        }
        diff.extend(output.stdout);
    }
    Ok(diff)
}

/// Mutates the lines of `birka-core` changed since the merge base with `base`,
/// uncommitted edits and new files included, and runs the core's own unit and
/// state machine tests (ADR 0014).
fn mutants(root: &Path, base: &str) -> io::Result<()> {
    require(root, "mutants")?;
    let diff = core_diff(root, &merge_base(root, base)?)?;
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
            "--cargo-arg=--lib",
            "--in-diff",
            "target/mutants.diff",
            "--output",
            "target",
            // Skip mutants that the previous local run caught. CI starts clean.
            "--iterate",
        ]],
    )?;
    // The cargo-mutants summary counts only this iteration, so agents used to
    // reconcile `target/mutants.out` by hand to see whether the whole diff passed.
    eprintln!(
        "Every mutant in the birka-core diff since {base} is caught or unviable, \
         including those skipped as caught by an earlier run."
    );
    Ok(())
}

/// Names the artifacts that a build reported as compiled rather than fresh.
fn stale_artifacts(messages: &str) -> BTreeSet<String> {
    messages
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|m| {
            m.get("reason").and_then(Value::as_str) == Some("compiler-artifact")
                && m.get("fresh").and_then(Value::as_bool) == Some(false)
        })
        .map(|m| {
            m.pointer("/target/name")
                .and_then(Value::as_str)
                .unwrap_or("?")
                .to_owned()
        })
        .collect()
}

/// A build script that watches a missing path reruns on every build and
/// recompiles its crate. Tests still pass, so only a second build shows it.
fn fresh_rebuild(root: &Path) -> io::Result<()> {
    run(root, &[BUILD])?;
    eprintln!(
        "{}: cargo {} (must be fresh)",
        root.display(),
        BUILD.join(" ")
    );
    let output = cargo(root)
        .args(BUILD)
        .arg("--message-format=json")
        .output()?;
    if !output.status.success() {
        return Err(io::Error::other(format!(
            "cargo build exited with {}",
            output.status
        )));
    }
    let stale: Vec<_> = stale_artifacts(&String::from_utf8_lossy(&output.stdout))
        .into_iter()
        .collect();
    if stale.is_empty() {
        Ok(())
    } else {
        Err(io::Error::other(format!(
            "a repeated build compiled {} again. Check rerun-if-changed paths in build scripts: \
             a missing path reruns the script on every build",
            stale.join(", ")
        )))
    }
}

fn web_ci(root: &Path) -> io::Result<()> {
    if cfg!(target_os = "linux") {
        tool(&root.join("web"), "bun", ["run", "ci"])?;
    }
    Ok(())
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
            .and_then(|()| test_hygiene(&root))
            .and_then(|()| lint_ci(&root))
            .and_then(|()| against_ci_base(&root, contract::check))
            .and_then(|()| against_ci_base(&root, store_schema::check))
            .and_then(|()| exports::check(&root))
            .and_then(|()| payload::check(&root))
            .and_then(|()| deslop::check(&root))
            .and_then(|()| run(&root, &[FMT, CLIPPY, TEST, DOCTEST]))
            .and_then(|()| fresh_rebuild(&root))
            .and_then(|()| release_knobs(&root))
            .and_then(|()| web_ci(&root)),
        ["deslop"] => deslop::check(&root),
        ["deslop", "--update"] => deslop::update(&root),
        ["visibility"] => visibility::run("origin/main"),
        ["visibility", base] => visibility::run(base),
        ["install-hooks"] => install_hooks(&root),
        ["schema"] => contract::write_schemas(&root),
        ["check-contract", base] => contract::check(&root, base),
        ["linux-check"] => linux_check(&root),
        ["release-knobs"] => release_knobs(&root),
        ["mutants"] => mutants(&root, "origin/main"),
        ["mutants", base] => mutants(&root, base),
        ["base-bin"] => base_bin(&root, "origin/main"),
        ["base-bin", base] => base_bin(&root, base),
        ["record-github"] => github::record(&root),
        _ => {
            eprintln!(
                "Usage: cargo xtask <check|ci|deslop [--update]|visibility [base]|install-hooks|schema|check-contract BASE|linux-check|release-knobs|mutants [base]|base-bin [base]|record-github>"
            );
            return ExitCode::from(2);
        }
    };
    // A last line with the verdict survives `| tail` and needs no `echo $?`.
    let command = one_line(&args.unwrap_or_default().join(" "));
    match result {
        Ok(()) => {
            eprintln!("xtask {command}: ok");
            ExitCode::SUCCESS
        }
        // The reader of stdout (`| head`) has everything it asked for.
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("xtask {command}: failed: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    /// Dependency lines that do not inherit from `[workspace.dependencies]`.
    fn local_dependencies(manifest: &str) -> Vec<&str> {
        let mut in_dependencies = false;
        let mut local = Vec::new();
        for line in manifest.lines().map(str::trim) {
            if line.starts_with('[') {
                in_dependencies = line.trim_end_matches(']').ends_with("dependencies");
            } else if in_dependencies
                && !line.is_empty()
                && !line.starts_with('#')
                && !line.contains("workspace = true")
            {
                local.push(line);
            }
        }
        local
    }

    #[test]
    fn only_compiled_artifacts_count_as_stale() {
        let messages = [
            r#"{"reason":"compiler-artifact","fresh":true,"target":{"name":"birka_core"}}"#,
            r#"{"reason":"build-script-executed","package_id":"birka"}"#,
            r#"{"reason":"compiler-artifact","fresh":false,"target":{"name":"birka"}}"#,
            "warning: not JSON",
            r#"{"reason":"build-finished","success":true}"#,
        ]
        .join("\n");
        assert_eq!(
            stale_artifacts(&messages),
            BTreeSet::from(["birka".to_owned()])
        );
        assert_eq!(
            stale_artifacts(&messages.replace("false", "true")),
            BTreeSet::new()
        );
    }

    #[test]
    fn a_version_in_a_member_manifest_is_reported() {
        let manifest = "[dependencies]\nclap.workspace = true\n\n\
                        [target.'cfg(unix)'.dev-dependencies]\nlibtest-mimic = \"0.8\"\n\n\
                        [[test]]\nname = \"transcript\"\n";
        assert_eq!(local_dependencies(manifest), ["libtest-mimic = \"0.8\""]);
    }

    #[test]
    fn members_inherit_dependencies_and_xtask_does_not_build_the_product() -> io::Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let packages = packages(&root).ok_or_else(|| io::Error::other("cargo metadata failed"))?;
        for package in &packages {
            let manifest = fs::read_to_string(package.dir.join("Cargo.toml"))?;
            let local = local_dependencies(&manifest);
            assert!(
                local.is_empty(),
                "{}: move {local:?} to [workspace.dependencies]",
                package.name
            );
        }
        // A product crate here makes every cargo xtask call build SQLite first.
        let xtask = packages.iter().find(|p| p.name == "xtask");
        let deps: BTreeSet<_> = xtask.into_iter().flat_map(|p| &p.deps).collect();
        assert_eq!(
            deps,
            BTreeSet::from([
                &"birka-testkit".into(),
                &"proc-macro2".into(),
                &"serde_json".into(),
                &"syn".into(),
                &"tempfile".into(),
            ])
        );
        Ok(())
    }

    fn package(name: &str, dir: &str, deps: &[&str]) -> Package {
        Package {
            name: name.into(),
            dir: Path::new("/ws").join(dir),
            deps: deps.iter().map(|&dep| dep.into()).collect(),
            targets: Vec::new(),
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

    #[test]
    fn check_lints_and_tests_the_same_packages() {
        let [clippy, test] = check_steps(Some(BTreeSet::from(["birka".into()])));
        assert_eq!(
            clippy,
            [
                "clippy",
                "--all-targets",
                "--locked",
                "-p",
                "birka",
                "--",
                "-D",
                "warnings"
            ]
        );
        assert_eq!(test, ["test", "--all-targets", "--locked", "-p", "birka"]);
        let [clippy, test] = check_steps(None);
        assert!(clippy.contains(&"--workspace".into()) && test.contains(&"--workspace".into()));
    }

    #[test]
    fn the_mutants_diff_covers_edits_and_files_not_yet_added() -> io::Result<()> {
        let sandbox = birka_testkit::Sandbox::new()?;
        let repo = sandbox.root().join("project");
        let src = repo.join("crates/birka-core/src");
        fs::create_dir_all(&src)?;
        fs::write(src.join("lib.rs"), "fn old() {}\n")?;
        fs::write(repo.join(".gitignore"), "/target\n")?;
        for args in [
            &["init", "--quiet"][..],
            &["add", "."],
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "commit",
                "--quiet",
                "-m",
                "base",
            ],
        ] {
            sandbox.git(&repo, args)?;
        }
        fs::write(src.join("lib.rs"), "fn edited() {}\n")?;
        fs::write(src.join("new.rs"), "fn added() {}\n")?;
        fs::create_dir_all(repo.join("target"))?;
        fs::write(repo.join("target/ignored.rs"), "fn ignored() {}\n")?;
        fs::write(repo.join("outside.rs"), "fn outside() {}\n")?;
        let diff = String::from_utf8(core_diff(&repo, "HEAD")?).map_err(io::Error::other)?;
        assert!(diff.contains("+fn edited() {}"), "{diff}");
        assert!(
            diff.contains("+++ b/crates/birka-core/src/new.rs\n@@ -0,0 +1 @@\n+fn added() {}"),
            "{diff}"
        );
        assert!(
            !diff.contains("ignored") && !diff.contains("outside"),
            "{diff}"
        );
        Ok(())
    }

    #[test]
    fn knob_names_are_read_up_to_the_first_other_byte() {
        let binary = b"\0BIRKA_TEST_KILL_AT\0x BIRKA_TEST_FULL_DISKBIRKA_TEST_KILL_AT2 BIRKA_TES";
        let names: Vec<_> = knob_names(binary).into_iter().collect();
        assert_eq!(
            names,
            [
                "BIRKA_TEST_FULL_DISKBIRKA_TEST_KILL_AT2",
                "BIRKA_TEST_KILL_AT"
            ]
        );
        assert!(knob_names(b"BIRKA_ACTOR BIRKA_TES").is_empty());
    }
}
