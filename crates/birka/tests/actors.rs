mod common;

use birka_testkit::Sandbox;
use common::{BIRKA, TestResult, failure, success, text};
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
    let file = sandbox.root().join("unusable-store");
    std::fs::write(&file, [])?;
    for args in [
        &["init", "Demo"][..],
        &["create", "--title", "Test"],
        &["edit", "1", "--title", "Test"],
        &["import", "-"],
    ] {
        let output = sandbox.run(
            command(BIRKA.as_os_str())
                .env("BIRKA_DATA_DIR", &file)
                .arg("--json")
                .args(args),
        )?;
        let error = failure(&output, 1, "internal")?;
        assert!(
            error
                .pointer("/data/warning")
                .and_then(Value::as_str)
                .is_some_and(|s| s.contains("builtin:codex"))
        );
    }
    let unknown = sandbox
        .run(command(BIRKA.as_os_str()).args(["--json", "project", "rename", "Missing", "New"]))?;
    assert!(
        failure(&unknown, 3, "project_not_found")?
            .pointer("/data/warning")
            .is_some()
    );
    Ok(())
}

#[test]
fn explicit_display_names_follow_the_actor_across_projects_and_rebuild() -> TestResult {
    let sandbox = Sandbox::new()?;
    let run =
        |args: &[&str]| success(&sandbox.run(sandbox.command(&*BIRKA).args(args).arg("--json"))?);
    let first = run(&["init", "First"])?;
    run(&["project", "unbind"])?;
    let second = run(&["init", "Second"])?;
    let name = run(&[
        "--project",
        "First",
        "whoami",
        "--display-name",
        "  Code\n  reviewer  ",
    ])?;
    assert_eq!(text(&name, "display_name")?, "Code reviewer");
    assert_eq!(text(&name, "display_name_source")?, "explicit");
    assert_eq!(run(&["whoami"])?, name);
    run(&["whoami", "--display-name", "Code reviewer"])?;
    run(&["store", "rebuild"])?;
    assert_eq!(run(&["whoami"])?, name);
    let history = run(&["history", "--all-projects", "--since", "2"])?;
    let events = history.as_array().ok_or("missing events")?;
    let [event] = events.as_slice() else {
        return Err("expected one name change".into());
    };
    assert_eq!(text(event, "kind")?, "actor_display_name_set");
    assert_eq!(text(event, "actor")?, "test-actor");
    assert_eq!(event.get("issue"), Some(&Value::Null));
    assert_eq!(event.get("project"), first.get("id"));
    assert_eq!(text(event, "source")?, "explicit");
    assert_eq!(text(event, "display_name")?, "Code reviewer");
    run(&["whoami", "--clear-display-name"])?;
    let cleared = run(&["history", "--since", "3"])?;
    assert_eq!(cleared.pointer("/0/project"), second.get("id"));
    assert_eq!(cleared.pointer("/0/display_name"), Some(&Value::Null));
    assert_eq!(run(&["whoami"])?.get("display_name"), None);
    let too_long = "ё".repeat(81);
    failure(
        &sandbox.run(sandbox.command(&*BIRKA).args([
            "whoami",
            "--display-name",
            &too_long,
            "--json",
        ]))?,
        7,
        "invalid",
    )?;
    Ok(())
}

#[test]
fn only_the_selected_builtin_writer_snapshots_its_title_until_explicitly_pinned() -> TestResult {
    use std::fs;
    let sandbox = Sandbox::new()?;
    let codex = sandbox.root().join("home/.codex");
    fs::create_dir_all(&codex)?;
    let index = codex.join("session_index.jsonl");
    // Record from Codex CLI's session index, with identifying values replaced.
    fs::write(
        &index,
        include_str!("../../birka-core/src/actor/fixtures/codex-index.jsonl"),
    )?;
    let run = |args: &[&str]| {
        success(
            &sandbox.run(
                sandbox
                    .command(&*BIRKA)
                    .env_remove("BIRKA_ACTOR")
                    .env("CODEX_THREAD_ID", "thread-0123456789")
                    .args(args)
                    .arg("--json"),
            )?,
        )
    };
    assert_eq!(run(&["whoami"])?.get("display_name"), None);
    run(&["init", "First"])?;
    let captured = run(&["whoami"])?;
    assert_eq!(text(&captured, "display_name")?, "Review parser");
    assert_eq!(text(&captured, "display_name_source")?, "harness:codex");
    run(&["whoami", "--display-name", "Review parser"])?;
    fs::write(
        &index,
        "{\"id\":\"thread-0123456789\",\"thread_name\":\"Changed\"}\n",
    )?;
    run(&["create", "--title", "One"])?;
    assert_eq!(text(&run(&["whoami"])?, "display_name_source")?, "explicit");
    run(&["whoami", "--clear-display-name"])?;
    run(&[
        "--actor",
        "codex:thread-0123456789",
        "comment",
        "1",
        "--body",
        "Override",
    ])?;
    assert_eq!(run(&["whoami"])?.get("display_name"), None);
    run(&["claim", "1"])?;
    assert_eq!(text(&run(&["whoami"])?, "display_name")?, "Changed");
    fs::remove_file(index)?;
    run(&["comment", "1", "--body", "Missing index"])?;
    assert_eq!(text(&run(&["whoami"])?, "display_name")?, "Changed");
    let session = "codex:thread-0123456789";
    run(&["edit", "1", "--no-assignee"])?;
    run(&["--actor", "human", "edit", "1", "--assignee", session])?;
    for named in [true, false] {
        if !named {
            run(&["--actor", session, "whoami", "--clear-display-name"])?;
        }
        for args in [
            &["view", "1"][..],
            &["history", "1"],
            &["--actor", session, "whoami"],
        ] {
            let output = sandbox.run(sandbox.command(&*BIRKA).args(args))?;
            assert!(output.status.success());
            let shown = String::from_utf8(output.stdout)?;
            assert!(shown.contains("codex:23456789"), "{args:?}: {shown}");
            assert_eq!(
                shown.contains("Changed (codex:23456789)"),
                named,
                "{args:?}: {shown}"
            );
            assert!(!shown.contains(session), "{args:?}: {shown}");
        }
    }
    Ok(())
}

#[test]
fn whoami_resolves_an_actor_without_a_data_directory() -> TestResult {
    let sandbox = Sandbox::new()?;
    let output = sandbox.run(
        sandbox
            .command(&*BIRKA)
            .env_remove("BIRKA_DATA_DIR")
            .env_remove("HOME")
            .args(["whoami", "--json"]),
    )?;
    let actor = success(&output)?;
    assert_eq!(text(&actor, "actor")?, "test-actor");
    assert_eq!(text(&actor, "source")?, "env");
    assert!(actor.get("display_name").is_none());
    Ok(())
}

#[test]
fn non_builtin_sources_never_capture_a_matching_harness_title() -> TestResult {
    use std::fs;
    let sandbox = Sandbox::new()?;
    let id = "thread-0123456789";
    let full = "codex:thread-0123456789";
    let index = sandbox.root().join("home/.codex");
    fs::create_dir_all(&index)?;
    fs::write(
        index.join("session_index.jsonl"),
        include_str!("../../birka-core/src/actor/fixtures/codex-index.jsonl"),
    )?;
    success(&sandbox.run(sandbox.command(&*BIRKA).args(["init", "Demo", "--json"]))?)?;
    let config = sandbox.root().join("config/config.toml");
    let fallback = format!("[actor]\nfallback='{full}'\n");
    let rule = "[[actor.session]]\nenv='CODEX_THREAD_ID'\nprefix='codex:'\n";
    for (source, flags, env, setting) in [
        (
            "flag",
            &["--actor", full][..],
            &[("CODEX_THREAD_ID", id)][..],
            "",
        ),
        (
            "env",
            &[],
            &[("BIRKA_ACTOR", full), ("CODEX_THREAD_ID", id)],
            "",
        ),
        ("config", &[], &[("CODEX_THREAD_ID", id)], rule),
        ("fallback", &[], &[], fallback.as_str()),
        ("user", &[], &[], ""),
    ] {
        let mut cmd = sandbox.command(&*BIRKA);
        cmd.env_remove("BIRKA_ACTOR")
            .env("USER", full)
            .args(flags)
            .envs(env.iter().copied());
        fs::write(&config, setting)?;
        let issue = success(&sandbox.run(cmd.args(["create", "--title", source, "--json"]))?)?;
        assert_eq!(text(&issue, "author")?, full);
        let actor = success(
            &sandbox.run(
                sandbox
                    .command(&*BIRKA)
                    .args(["--actor", full, "whoami", "--json"]),
            )?,
        )?;
        assert!(actor.get("display_name").is_none(), "{source}: {actor}");
    }
    Ok(())
}

#[test]
fn each_event_writing_command_captures_in_its_own_project_and_reads_keep_the_cursor() -> TestResult
{
    use std::fs;
    let sandbox = Sandbox::new()?;
    let dir = sandbox.root().join("custom/projects/project");
    fs::create_dir_all(&dir)?;
    let title_file = dir.join("session.jsonl");
    let run = |args: &[&str]| {
        success(
            &sandbox.run(
                sandbox
                    .command(&*BIRKA)
                    .env_remove("BIRKA_ACTOR")
                    .env("CLAUDE_CODE_SESSION_ID", "session")
                    .env("CLAUDE_CONFIG_DIR", sandbox.root().join("custom"))
                    .args(args)
                    .arg("--json"),
            )?,
        )
    };
    fs::write(
        sandbox.root().join("project/import.json"),
        r#"{"version":1,"source":"example","labels":[{"name":"Imported"}],"issues":[]}"#,
    )?;
    let steps: &[&[&str]] = &[
        &["init", "First"],
        &["project", "rename", "First", "Renamed"],
        &["label", "create", "Bug"],
        &["label", "edit", "Bug", "--name", "Fixed"],
        &["label", "delete", "Fixed", "--yes"],
        &["create", "--title", "Map"],
        &["create", "--title", "Child", "--parent", "1"],
        &["create", "--title", "Other", "--parent", "1"],
        &["move", "3", "--first"],
        &["claim", "--next", "1"],
        &["edit", "2", "--title", "Revised"],
        &["comment", "2", "--body", "Ready"],
        &["close", "2"],
        &["reopen", "2"],
        &["import", "import.json"],
    ];
    for (i, args) in steps.iter().enumerate() {
        let title = format!("Step {i}");
        fs::write(
            &title_file,
            json!({"type":"custom-title","customTitle":title}).to_string(),
        )?;
        run(args)?;
        assert_eq!(text(&run(&["whoami"])?, "display_name")?, title);
    }
    let history = || run(&["history", "--all-projects", "--since", "0"]);
    let before = history()?;
    let events = before.as_array().ok_or("missing history")?;
    let imported = events
        .iter()
        .find(|e| e["kind"] == "imported")
        .ok_or("missing import")?;
    let name = events
        .iter()
        .find(|e| {
            e["kind"] == "actor_display_name_set"
                && e["display_name"] == format!("Step {}", steps.len() - 1)
        })
        .ok_or("missing import name")?;
    assert_eq!(text(name, "import")?, text(imported, "import")?);
    fs::write(
        &title_file,
        r#"{"type":"custom-title","customTitle":"After reads"}"#,
    )?;
    for args in [
        &["view", "1"][..],
        &["list"],
        &["frontier", "1"],
        &["history", "1"],
        &["project", "current"],
        &["project", "list"],
        &["label", "list"],
        &["whoami"],
        &["store", "info"],
        &["store", "rebuild"],
        &["import", "--dry-run", "import.json"],
    ] {
        run(args)?;
    }
    assert_eq!(history()?, before);
    run(&["project", "unbind"])?;
    run(&["init", "Second"])?;
    fs::write(
        &title_file,
        r#"{"type":"custom-title","customTitle":"Qualified"}"#,
    )?;
    run(&["comment", "Renamed#1", "--body", "Elsewhere"])?;
    let qualified = run(&["--project", "Renamed", "history", "--since", "0"])?;
    let last = qualified
        .as_array()
        .and_then(|all| all.last())
        .ok_or("missing change")?;
    assert_eq!(text(last, "display_name")?, "Qualified");
    Ok(())
}
