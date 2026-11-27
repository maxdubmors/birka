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
            _ if in_example => {
                check_conventions(line)?;
                writeln!(script, "{line}")?;
            }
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

/// ADR 0009 fixes how every adapter command talks to birka.
fn check_conventions(line: &str) -> Result<()> {
    for command in line.split('|').map(str::trim) {
        let Some(args) = command.strip_prefix("birka ") else {
            continue;
        };
        let args: Vec<_> = args.split_whitespace().collect();
        let broken = if !args.contains(&"--json") {
            "pass --json"
        } else if args.contains(&"--body") {
            "pipe the body to --body-file -"
        } else if args.first() == Some(&"edit")
            && args.contains(&"--body-file")
            && !args.contains(&"--if-revision")
        {
            "edit the body with --if-revision"
        } else {
            continue;
        };
        return Err(format!("{broken}: {command}").into());
    }
    Ok(())
}

pub(super) fn check_coverage() -> Result<()> {
    let first = "```sh\nbirka view 1 --json\n```";
    let second = "```sh\nprintf x | birka comment 1 --body-file - --json\n```";
    assert_eq!(
        shell_examples(&format!("{first}\n\n{second}"))?,
        "birka view 1 --json\nprintf x | birka comment 1 --body-file - --json\n"
    );
    for missed in [
        "```bash\nbirka close 1 --json\n```",
        "Use `birka close 1 --json`.",
        "```sh\nbirka close 1 --json",
        "```sh\nbirka close 1\n```",
        "```sh\nbirka comment 1 --body x --json\n```",
        "```sh\nprintf x | birka edit 1 --body-file - --json\n```",
    ] {
        assert!(
            shell_examples(&format!("{first}\n\n{missed}")).is_err(),
            "unverified example: {missed}"
        );
    }
    Ok(())
}
