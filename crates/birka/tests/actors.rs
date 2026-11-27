mod common;

use birka_testkit::Sandbox;
use common::{BIRKA, TestResult, failure, success};
use serde_json::{Value, json};

#[test]
fn an_ambiguous_signature_warns_after_the_json_response_is_written() -> TestResult {
    let sandbox = Sandbox::new()?;
    let command = |program| {
        let mut command = sandbox.command(program);
        command
            .env("BIRKA_TEST_NO_ANCESTORS", "1")
            .env_remove("BIRKA_ACTOR")
            .env("CODEX_THREAD_ID", "chosen")
            .env("OPENCODE_SESSION_ID", "other");
        command
    };
    let output = sandbox.run(command(BIRKA.as_os_str()).args(["whoami", "--json"]))?;
    assert!(output.status.success());
    let report: Value = serde_json::from_slice(&output.stdout)?;
    assert_eq!(report.get("actor"), Some(&json!("codex:chosen")));
    assert!(String::from_utf8(output.stderr)?.contains("Using builtin:codex by priority"));
    let override_actor = success(
        &sandbox.run(command(BIRKA.as_os_str()).args(["--actor", "human", "whoami", "--json"]))?,
    )?;
    assert_eq!(override_actor.get("actor"), Some(&json!("human")));
    assert!(!sandbox.root().join("data/birka.db").exists());

    // Give the child a pipe with no reader before it starts. The shell copies
    // this descriptor to stdout while Sandbox keeps capturing stderr.
    let (reader, writer) = std::io::pipe()?;
    drop(reader);
    let broken = sandbox.run(
        command("/bin/sh".as_ref())
            .stdin(writer)
            .args(["-c", r#"exec "$0" whoami --json >&0"#])
            .arg(&*BIRKA),
    )?;
    assert!(broken.status.success());
    assert_eq!(String::from_utf8(broken.stderr)?, "");
    let rejected =
        sandbox.run(command(BIRKA.as_os_str()).args(["edit", "1", "--title", "Test", "--json"]))?;
    let error = failure(&rejected, 3, "project_not_found")?;
    assert!(
        error
            .pointer("/data/warning")
            .and_then(Value::as_str)
            .is_some_and(|s| s.contains("builtin:codex"))
    );
    let error = sandbox.run(command(BIRKA.as_os_str()).args(["edit", "1", "--title", "Test"]))?;
    assert_eq!(error.status.code(), Some(3));
    assert!(String::from_utf8(error.stderr)?.contains("Using builtin:codex by priority"));
    Ok(())
}
