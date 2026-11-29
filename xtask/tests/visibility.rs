use std::{fs, io, os::unix::fs::symlink, path::Path};

use birka_testkit::Sandbox;

fn commit(sandbox: &Sandbox, root: &Path) -> io::Result<()> {
    sandbox.git(root, &["add", "."])?;
    sandbox.git(
        root,
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "commit",
            "-qm",
            "snapshot",
        ],
    )
}

fn visibility(sandbox: &Sandbox, root: &Path, args: &[&str]) -> io::Result<String> {
    let mut command = sandbox.command(env!("CARGO_BIN_EXE_xtask"));
    command
        .current_dir(root)
        .env("CARGO", env!("CARGO"))
        .arg("visibility")
        .args(args);
    let output = sandbox.run(&mut command)?;
    let command = [&["visibility"], args].concat().join(" ");
    assert_eq!(
        String::from_utf8_lossy(&output.stderr),
        format!("xtask {command}: ok\n")
    );
    assert!(output.status.success());
    String::from_utf8(output.stdout).map_err(io::Error::other)
}

fn workspace(sandbox: &Sandbox) -> io::Result<std::path::PathBuf> {
    let root = sandbox.root().join("project");
    fs::create_dir_all(root.join("tool/src"))?;
    fs::write(
        root.join("Cargo.toml"),
        "[workspace]\nmembers = ['tool']\nresolver = '3'\n",
    )?;
    fs::write(
        root.join("tool/Cargo.toml"),
        "[package]\nname = 'tool'\nversion = '0.1.0'\nedition = '2024'\n",
    )?;
    sandbox.git(&root, &["init", "-q", "-b", "work"])?;
    Ok(root)
}

#[test]
fn default_base_and_head_include_their_own_changes_and_files_on_disk() -> io::Result<()> {
    let sandbox = Sandbox::new()?;
    let root = workspace(&sandbox)?;
    let tracked = "tool/src/модуль.rs";
    fs::write(root.join("tool/src/lib.rs"), "mod модуль;")?;
    fs::write(root.join(tracked), "fn old() {}")?;
    fs::write(root.join(".gitignore"), "/tool/generated/\n")?;
    commit(&sandbox, &root)?;
    sandbox.git(&root, &["switch", "-qc", "upstream"])?;
    fs::write(root.join(tracked), "pub fn old() {}")?;
    commit(&sandbox, &root)?;
    sandbox.git(&root, &["update-ref", "refs/remotes/origin/main", "HEAD"])?;
    sandbox.git(&root, &["switch", "-q", "work"])?;
    fs::write(root.join(tracked), "pub(crate) fn old() {}")?;
    commit(&sandbox, &root)?;
    assert_eq!(
        visibility(&sandbox, &root, &["HEAD"])?,
        "No visibility expansions.\n"
    );
    fs::write(root.join(tracked), "fn old() {}")?;
    sandbox.git(&root, &["add", tracked])?;
    fs::write(root.join(tracked), "pub fn old() {}")?;
    fs::write(root.join("tool/src/new.rs"), "pub fn fresh() {}")?;
    for dir in ["tool/generated", "tool/tests", "outside"] {
        fs::create_dir(root.join(dir))?;
        fs::write(root.join(dir).join("bad.rs"), "broken (")?;
    }
    assert_eq!(
        visibility(&sandbox, &root, &[])?
            .lines()
            .collect::<Vec<_>>(),
        [
            "New items:",
            "  tool/src/new.rs:1 tool::new::fresh  — → pub",
            "Widened items:",
            "  tool/src/модуль.rs:1 tool::модуль::old  private → pub",
        ]
    );
    assert_eq!(
        visibility(&sandbox, &root, &["HEAD"])?.lines().last(),
        Some("  tool/src/модуль.rs:1 tool::модуль::old  pub(crate) → pub")
    );
    let index = sandbox.run(
        sandbox
            .command("git")
            .current_dir(&root)
            .args(["show", &format!(":{tracked}")]),
    )?;
    assert!(index.status.success());
    assert_eq!(index.stdout, b"fn old() {}");
    assert_eq!(fs::read_to_string(root.join(tracked))?, "pub fn old() {}");
    Ok(())
}

#[test]
fn each_revision_uses_its_own_crate_name_and_reads_linked_source() -> io::Result<()> {
    let sandbox = Sandbox::new()?;
    let root = workspace(&sandbox)?;
    let manifest = root.join("tool/Cargo.toml");
    fs::write(root.join("tool/src/source.inc"), "pub fn read() {}")?;
    symlink("source.inc", root.join("tool/src/lib.rs"))?;
    commit(&sandbox, &root)?;
    assert_eq!(
        visibility(&sandbox, &root, &["HEAD"])?,
        "No visibility expansions.\n"
    );
    fs::write(
        &manifest,
        fs::read_to_string(&manifest)?.replace("'tool'", "'renamed'"),
    )?;
    assert_eq!(
        visibility(&sandbox, &root, &["HEAD"])?,
        "New items:\n  tool/src/lib.rs:1 renamed::read  — → pub\n"
    );
    fs::write(root.join("tool/custom.rs"), "pub fn extra() {}")?;
    let content = fs::read_to_string(&manifest)?;
    fs::write(
        &manifest,
        format!("{content}\n[[bin]]\nname = 'app'\npath = 'custom.rs'\n"),
    )?;
    assert!(
        visibility(&sandbox, &root, &["HEAD"])?
            .lines()
            .any(|line| line == "  tool/custom.rs:1 renamed[bin=app]::extra  — → pub")
    );
    Ok(())
}

#[test]
fn an_invalid_base_reports_a_single_line_error() -> io::Result<()> {
    let sandbox = Sandbox::new()?;
    let root = workspace(&sandbox)?;
    let output = sandbox.run(
        sandbox
            .command(env!("CARGO_BIN_EXE_xtask"))
            .current_dir(&root)
            .args(["visibility", "bad\tref\nname"]),
    )?;
    assert!(!output.status.success());
    let error = String::from_utf8(output.stderr).map_err(io::Error::other)?;
    assert!(error.contains("bad\\tref\\nname"), "{error:?}");
    assert_eq!(error.lines().count(), 1);
    Ok(())
}

#[test]
fn a_closed_output_pipe_exits_quietly() -> io::Result<()> {
    use std::os::unix::process::CommandExt;
    let sandbox = Sandbox::new()?;
    let root = workspace(&sandbox)?;
    fs::write(root.join("tool/src/lib.rs"), "pub fn run() {}")?;
    commit(&sandbox, &root)?;
    let (reader, writer) = io::pipe()?;
    drop(reader);
    let errors = sandbox.root().join("stderr");
    let mut child = sandbox
        .command(env!("CARGO_BIN_EXE_xtask"))
        .current_dir(&root)
        .env("CARGO", env!("CARGO"))
        .args(["visibility", "HEAD"])
        .process_group(0)
        .stdout(writer)
        .stderr(fs::File::create(&errors)?)
        .spawn()?;
    assert!(sandbox.wait(&mut child)?.success());
    assert_eq!(fs::read_to_string(errors)?, "");
    Ok(())
}
