use std::{env, error::Error, fs, path::Path};

use birka_testkit::Sandbox;

#[test]
fn cli_transcript() -> Result<(), Box<dyn Error>> {
    run_transcript("cli_transcript", "issues.md", false)
}

#[test]
fn git_worktrees_transcript() -> Result<(), Box<dyn Error>> {
    run_transcript("git_worktrees_transcript", "worktrees.md", true)
}

fn run_transcript(test: &str, file: &str, worktrees: bool) -> Result<(), Box<dyn Error>> {
    // Markdown steps inherit trycmd's environment. Run the driver itself inside
    // the sandbox so every step gets the same clean environment and directory.
    const CHILD: &str = "isolated-trycmd-driver";
    if env::args_os().any(|arg| arg == CHILD) {
        let birka = Path::new(env!("CARGO_BIN_EXE_birka"));
        trycmd::TestCases::new()
            .register_bin("birka", birka)
            .register_bin("sh", Path::new("/bin/sh"))
            .env(
                "PATH",
                birka
                    .parent()
                    .and_then(Path::to_str)
                    .ok_or("no binary directory")?,
            )
            .case(
                Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("tests/cmd")
                    .join(file),
            )
            .run();
    } else {
        let sandbox = Sandbox::new()?;
        if worktrees {
            for args in [
                &["init", "-q"][..],
                &[
                    "-c",
                    "user.name=Test",
                    "-c",
                    "user.email=test@example.org",
                    "commit",
                    "-qm",
                    "Initial",
                    "--allow-empty",
                ],
                &["worktree", "add", "-q", "--detach", "../left"],
                &["worktree", "add", "-q", "--detach", "../right"],
            ] {
                sandbox.git(&sandbox.root().join("project"), args)?;
            }
            for dir in ["project", "left", "right"] {
                fs::create_dir(sandbox.root().join(dir).join("service"))?;
            }
        }
        let output = sandbox.run(sandbox.command(env::current_exe()?).args([
            "--exact",
            test,
            CHILD,
            "--nocapture",
        ]))?;
        assert!(
            output.status.success(),
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
    Ok(())
}
