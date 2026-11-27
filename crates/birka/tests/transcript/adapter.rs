use std::{fmt::Write, fs};

use birka_testkit::Sandbox;

use super::Result;

pub(super) fn prepare(sandbox: &Sandbox) -> Result<()> {
    let birka = birka_testkit::binary(env!("CARGO_BIN_EXE_birka"));
    let output = sandbox.run(sandbox.command(birka).arg("adapter"))?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let script = shell_examples(std::str::from_utf8(&output.stdout)?)?;
    fs::write(sandbox.root().join("project/adapter-examples.sh"), script)?;
    Ok(())
}

fn shell_examples(guide: &str) -> Result<String> {
    let mut script = String::new();
    let mut in_example = false;
    for line in guide.lines() {
        match line.trim() {
            "```sh" if !in_example => in_example = true,
            "```" if in_example => in_example = false,
            fence if fence.starts_with("```") || fence.starts_with("~~~") => {
                return Err(format!("unsupported adapter example fence: {fence}").into());
            }
            _ if in_example => writeln!(script, "{line}")?,
            _ if line
                .split('`')
                .skip(1)
                .step_by(2)
                .any(|span| span.contains("birka ")) =>
            {
                return Err(format!("put the adapter command in a sh block: {line}").into());
            }
            _ => {}
        }
    }
    if in_example {
        return Err("unclosed adapter example".into());
    }
    if script.trim().is_empty() {
        return Err("birka adapter printed no shell examples".into());
    }
    Ok(script)
}

pub(super) fn check_coverage() -> Result<()> {
    let first = "```sh\nbirka view 1 --json\n```";
    let second = "```sh\nbirka close 1 --json\n```";
    assert_eq!(
        shell_examples(&format!("{first}\n\n{second}"))?,
        "birka view 1 --json\nbirka close 1 --json\n"
    );
    for missed in [
        "```bash\nbirka close 1 --json\n```",
        "Use `birka close 1 --json`.",
        "```sh\nbirka close 1 --json",
    ] {
        assert!(
            shell_examples(&format!("{first}\n\n{missed}")).is_err(),
            "unverified example: {missed}"
        );
    }
    Ok(())
}
