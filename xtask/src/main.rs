use std::{
    collections::BTreeSet,
    env,
    ffi::OsStr,
    io,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
    process::{Command, ExitCode},
};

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

fn run(dir: &Path, steps: &[&[&str]]) -> io::Result<()> {
    let cargo = env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    for &step in steps {
        eprintln!("{}: cargo {}", dir.display(), step.join(" "));
        let status = Command::new(&cargo).args(step).current_dir(dir).status()?;
        if !status.success() {
            return Err(io::Error::other(format!(
                "cargo {} exited with {status}",
                step.join(" ")
            )));
        }
    }
    Ok(())
}

/// Staged, unstaged and untracked files all count. A workspace-level change,
/// a clean tree or an unavailable Git checkout calls for a workspace check.
fn changed_crates(root: &Path) -> Option<BTreeSet<PathBuf>> {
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
    let mut dirs = BTreeSet::new();
    for entry in status.stdout.split(|b| *b == 0).filter(|s| !s.is_empty()) {
        // Porcelain v1 with -z returns two status bytes, a space, then the raw path.
        let path = Path::new(OsStr::from_bytes(entry.get(3..)?));
        let dir = path
            .parent()?
            .ancestors()
            .find(|dir| root.join(dir).join("Cargo.toml").is_file())?;
        if dir.as_os_str().is_empty() {
            return None;
        }
        dirs.insert(root.join(dir));
    }
    Some(dirs)
}

fn check(root: &Path) -> io::Result<()> {
    let tests: &[&str] = &["test", "--all-targets", "--locked"];
    if let Some(dirs) = changed_crates(root) {
        for dir in dirs {
            run(&dir, &[&["fmt", "--check"], tests])?;
        }
        Ok(())
    } else {
        run(root, &[FMT, tests])
    }
}

fn main() -> ExitCode {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut args = env::args_os().skip(1);
    let result = match (args.next().as_deref().and_then(|s| s.to_str()), args.next()) {
        (Some("check"), None) => check(&root),
        (Some("ci"), None) => run(&root, &[FMT, CLIPPY, TEST, DOCTEST]),
        _ => {
            eprintln!("Usage: cargo xtask <check|ci>");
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
