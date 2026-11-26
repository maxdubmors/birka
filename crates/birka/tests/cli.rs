use std::{error::Error, fs, process::Output};

use birka_testkit::Sandbox;
use serde_json::Value;

const BIRKA: &str = env!("CARGO_BIN_EXE_birka");
type TestResult = Result<(), Box<dyn Error>>;

fn success(output: &Output) -> Result<Value, Box<dyn Error>> {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&output.stderr), "");
    Ok(serde_json::from_slice(&output.stdout)?)
}

fn failure(output: &Output, status: i32, code: &str) -> Result<Value, Box<dyn Error>> {
    assert_eq!(output.status.code(), Some(status));
    assert_eq!(String::from_utf8_lossy(&output.stdout), "");
    let envelope: Value = serde_json::from_slice(&output.stderr)?;
    let error = envelope.get("error").ok_or("missing error")?;
    assert_eq!(text(error, "code")?, code);
    // The message is one sentence for the caller. Usage text belongs in the hint.
    let message = text(error, "message")?;
    assert!(
        !message.is_empty() && !message.contains('\n') && !message.starts_with("error:"),
        "message must be a single line without a prefix: {message:?}"
    );
    assert!(error.get("hint").is_some());
    assert!(error.get("data").is_some_and(Value::is_object));
    Ok(error.clone())
}

fn text<'a>(object: &'a Value, field: &str) -> Result<&'a str, String> {
    object
        .get(field)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("Missing text field {field} in {object}"))
}

#[test]
fn init_binds_the_directory_outside_the_working_copy() -> TestResult {
    let sandbox = Sandbox::new()?;
    let project = success(&sandbox.run(sandbox.command(BIRKA).args(["init", "--json"]))?)?;
    assert_eq!(text(&project, "name")?, "project");
    assert_eq!(
        uuid::Uuid::parse_str(text(&project, "id")?)?.get_version_num(),
        7
    );
    assert_eq!(sandbox.root().join("project").read_dir()?.count(), 0);
    Ok(())
}

#[test]
fn data_directory_uses_the_override_then_xdg_then_home() -> TestResult {
    let sandbox = Sandbox::new()?;
    let relative = sandbox.run(
        sandbox
            .command(BIRKA)
            .env("BIRKA_DATA_DIR", "relative-store")
            .args(["init", "--json"]),
    )?;
    failure(&relative, 2, "usage")?;
    assert!(!sandbox.root().join("project/relative-store").exists());
    let xdg = sandbox.root().join("xdg");
    let locations = [
        (Some(&xdg), true, sandbox.root().join("data")),
        (Some(&xdg), false, xdg.join("birka")),
        (None, false, sandbox.root().join("home/.local/share/birka")),
    ];
    for (xdg, use_override, expected) in locations {
        let mut init = sandbox.command(BIRKA);
        if let Some(xdg) = xdg {
            init.env("XDG_DATA_HOME", xdg);
        }
        if !use_override {
            init.env_remove("BIRKA_DATA_DIR");
        }
        success(&sandbox.run(init.args(["--json", "init"]))?)?;
        let created = success(
            &sandbox.run(
                sandbox
                    .command(BIRKA)
                    .env("BIRKA_DATA_DIR", expected)
                    .args(["--json", "create", "--title", "Same Store"]),
            )?,
        )?;
        assert_eq!(created.get("number"), Some(&Value::from(1)));
    }
    Ok(())
}

#[test]
fn an_unusable_store_path_explains_how_to_select_a_directory() -> TestResult {
    let sandbox = Sandbox::new()?;
    let file = sandbox.root().join("file");
    fs::write(&file, [])?;
    let output = sandbox.run(
        sandbox
            .command(BIRKA)
            .env("BIRKA_DATA_DIR", file)
            .args(["init", "--json"]),
    )?;
    let error = failure(&output, 1, "internal")?;
    assert!(text(&error, "hint")?.contains("BIRKA_DATA_DIR"));
    assert_eq!(
        text(&error, "message")?,
        "Cannot access the Store filesystem."
    );
    Ok(())
}

#[test]
fn version_reports_the_loaded_sqlite_even_without_a_usable_store() -> TestResult {
    let sandbox = Sandbox::new()?;
    let output = sandbox.run(
        sandbox
            .command(BIRKA)
            .env("BIRKA_DATA_DIR", "relative")
            .args(["version", "--json"]),
    )?;
    let version = success(&output)?;
    assert_eq!(text(&version, "birka_version")?, env!("CARGO_PKG_VERSION"));
    assert_eq!(text(&version, "sqlite_version")?, rusqlite::version());
    assert!(text(&version, "update_hint")?.contains("brew upgrade birka"));
    Ok(())
}

#[test]
fn store_commands_enforce_the_packaged_sqlite_version() -> TestResult {
    let sandbox = Sandbox::new()?;
    let output = sandbox.run(sandbox.command(BIRKA).args(["init", "--json"]))?;
    // Also run this contract against packager builds linked to a system SQLite.
    if rusqlite::version_number() < 3_051_003 {
        let error = failure(&output, 11, "sqlite_unsupported")?;
        assert!(text(&error, "hint")?.contains("birka version"));
        assert_eq!(sandbox.root().join("data").read_dir()?.count(), 0);
    } else {
        success(&output)?;
    }
    Ok(())
}

#[test]
fn a_newer_store_schema_is_refused_without_changing_the_database() -> TestResult {
    let sandbox = Sandbox::new()?;
    success(&sandbox.run(sandbox.command(BIRKA).args(["init", "--json"]))?)?;
    let path = sandbox.root().join("data/birka.db");
    for mode in ["delete", "wal"] {
        let future = rusqlite::Connection::open(&path)?;
        future.pragma_update(None, "journal_mode", mode)?;
        future.pragma_update(None, "user_version", 2)?;
        drop(future);
        let original = fs::read(&path)?;

        let output = sandbox.run(
            sandbox
                .command(BIRKA)
                .args(["create", "--title", "Too new", "--json"]),
        )?;
        let error = failure(&output, 7, "invalid")?;
        assert!(text(&error, "message")?.contains("schema version 2"));
        assert!(text(&error, "hint")?.contains("birka version"));
        assert!(fs::read(&path)? == original, "the database changed");
        assert_eq!(sandbox.root().join("data").read_dir()?.count(), 1, "{mode}");
    }
    Ok(())
}

#[test]
fn refusing_a_newer_schema_leaves_pending_wal_frames_for_the_newer_binary() -> TestResult {
    let sandbox = Sandbox::new()?;
    let data = sandbox.root().join("data");
    let db = data.join("birka.db");
    let wal = data.join("birka.db-wal");
    let future = rusqlite::Connection::open(&db)?;
    future.pragma_update(None, "journal_mode", "wal")?;
    future.set_db_config(
        rusqlite::config::DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE,
        true,
    )?;
    future.pragma_update(None, "user_version", 2)?;
    drop(future);
    let original_db = fs::read(&db)?;
    let original_wal = fs::read(&wal)?;

    let output = sandbox.run(sandbox.command(BIRKA).args(["view", "1", "--json"]))?;
    failure(&output, 7, "invalid")?;
    assert!(fs::read(db)? == original_db, "the database changed");
    assert!(fs::read(wal)? == original_wal, "the WAL changed");
    Ok(())
}

#[test]
fn simultaneous_commands_can_open_a_new_store() -> TestResult {
    let sandbox = Sandbox::new()?;
    std::thread::scope(|scope| {
        let commands: Vec<_> = (0..12)
            .map(|_| {
                scope.spawn(|| sandbox.run(sandbox.command(BIRKA).args(["view", "1", "--json"])))
            })
            .collect();
        for command in commands {
            let output = command.join().map_err(|_| "command worker panicked")??;
            failure(&output, 3, "project_not_found")?;
        }
        Ok(())
    })
}

#[test]
fn create_returns_the_complete_new_issue() -> TestResult {
    let sandbox = Sandbox::new()?;
    success(&sandbox.run(sandbox.command(BIRKA).args(["--json", "init", "demo"]))?)?;
    let issue = success(&sandbox.run(sandbox.command(BIRKA).args([
        "create",
        "--title",
        "First Issue",
        "--body",
        "Line one\nLine two",
        "--json",
    ]))?)?;
    let id = text(&issue, "id")?;
    assert_eq!(uuid::Uuid::parse_str(id)?.get_version_num(), 7);
    let at = text(&issue, "created_at")?;
    let timestamp = chrono::DateTime::parse_from_rfc3339(at)?;
    assert_eq!(
        at,
        timestamp
            .to_utc()
            .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
    );
    let expected = serde_json::json!({
        "id": id, "number": 1, "title": "First Issue", "body": "Line one\nLine two",
        "state": "open", "close_reason": null, "assignee": null, "claimed_at": null,
        "labels": [], "parent": null, "position": null, "blocked_by": [], "open_blockers": 0,
        "revision": 1, "author": "test-actor", "created_at": at, "updated_at": at,
        "closed_at": null, "external_refs": []
    });
    for (field, value) in expected.as_object().ok_or("expected object")? {
        assert_eq!(issue.get(field), Some(value), "Issue field {field}");
    }
    Ok(())
}

#[test]
fn view_resolves_each_spelling_to_the_persisted_issue() -> TestResult {
    let sandbox = Sandbox::new()?;
    let run = |args: &[&str]| sandbox.run(sandbox.command(BIRKA).args(args));
    success(&run(&["--json", "init", "Demo"])?)?;
    let created = success(&run(&["--json", "create", "--title", "Stored"])?)?;
    let id = text(&created, "id")?;
    for reference in ["1", "#1", "demo#1", id] {
        let view = success(&run(&["view", reference, "--json"])?)?;
        assert_eq!(text(&view, "id")?, id);
        assert_eq!(text(&view, "title")?, "Stored");
        assert_eq!(view.get("children"), Some(&serde_json::json!([])));
        assert_eq!(view.get("comments"), Some(&serde_json::json!([])));
    }
    let prefix = id.get(..18).ok_or("short id")?;
    let rejected = run(&["view", prefix, "--json"])?;
    failure(&rejected, 2, "usage")?;
    Ok(())
}

#[test]
fn missing_project_and_parse_errors_use_stderr_and_the_documented_status() -> TestResult {
    let sandbox = Sandbox::new()?;
    let run = |args: &[&str]| sandbox.run(sandbox.command(BIRKA).args(args));
    let error = failure(&run(&["--json", "view", "1"])?, 3, "project_not_found")?;
    assert!(text(&error, "hint")?.contains("birka init"));
    for args in [
        vec!["init", "--actor", "", "--json"],
        vec!["create", "--json"],
        vec![
            "--json",
            "create",
            "--title",
            "T",
            "--body",
            "B",
            "--body-file",
            "-",
        ],
        vec!["unknown", "--json"],
    ] {
        failure(&run(&args)?, 2, "usage")?;
    }
    let parse = failure(&run(&["unknown", "--json"])?, 2, "usage")?;
    assert_eq!(
        text(&parse, "message")?,
        "unrecognized subcommand 'unknown'"
    );
    assert!(text(&parse, "hint")?.contains("--help"));
    success(&run(&["--json", "init", "demo"])?)?;
    failure(&run(&["--json", "view", "1"])?, 4, "not_found")?;
    for title in ["two\nlines", "\u{1b}[2Jcleared", "tab\tseparated"] {
        failure(&run(&["create", "--json", "--title", title])?, 7, "invalid")?;
    }
    Ok(())
}

#[test]
fn init_without_a_usable_directory_name_asks_for_one() -> TestResult {
    let sandbox = Sandbox::new()?;
    let unnamed = sandbox.root().join("project/a+b");
    fs::create_dir(&unnamed)?;
    let output = sandbox.run(
        sandbox
            .command(BIRKA)
            .current_dir(&unnamed)
            .args(["init", "--json"]),
    )?;
    let error = failure(&output, 7, "invalid")?;
    assert!(text(&error, "hint")?.contains("birka init <name>"));
    Ok(())
}

#[test]
fn a_reader_that_closes_early_is_not_an_error() -> TestResult {
    let sandbox = Sandbox::new()?;
    success(&sandbox.run(sandbox.command(BIRKA).args(["init", "--json"]))?)?;
    let body = "line\n".repeat(100_000);
    let file = sandbox.root().join("body.md");
    fs::write(&file, &body)?;
    let mut create = sandbox.command(BIRKA);
    create.args(["--json", "create", "--title", "Long", "--body-file"]);
    success(&sandbox.run(create.arg(&file))?)?;
    // The shell closes the pipe after one byte while birka is still writing.
    let output = sandbox.run(
        sandbox
            .command("/bin/sh")
            .arg("-c")
            .arg(concat!(
                "status=$({ { \"$0\" view 1; echo $? >&3; } | head -c 1 >/dev/null; } 3>&1);",
                "exit \"$status\"",
            ))
            .arg(BIRKA),
    )?;
    assert_eq!(String::from_utf8_lossy(&output.stderr), "");
    assert!(output.status.success());
    Ok(())
}

#[test]
fn body_files_and_stdin_preserve_markdown_and_actor_precedence() -> TestResult {
    let sandbox = Sandbox::new()?;
    success(&sandbox.run(sandbox.command(BIRKA).args(["init", "--json"]))?)?;
    let markdown = "Привет\r\n\r\n**без перевода строки**";
    let file = sandbox.root().join("body.md");
    fs::write(&file, markdown)?;
    let issue = success(
        &sandbox.run(
            sandbox
                .command(BIRKA)
                .args([
                    "--actor",
                    "writer",
                    "create",
                    "--json",
                    "--title",
                    "File",
                    "--body-file",
                ])
                .arg(&file),
        )?,
    )?;
    assert_eq!(text(&issue, "author")?, "writer");
    assert_eq!(text(&issue, "body")?, markdown);
    let issue = success(
        &sandbox.run(
            sandbox
                .command(BIRKA)
                .env("BIRKA_ACTOR", "")
                .args(["--json", "create", "--title", "Stdin", "--body-file", "-"])
                .stdin(fs::File::open(file)?),
        )?,
    )?;
    assert_eq!(text(&issue, "author")?, "test-user");
    assert_eq!(text(&issue, "body")?, markdown);
    assert_eq!(issue.get("number"), Some(&Value::from(2)));
    Ok(())
}

#[test]
fn invalid_markdown_encoding_is_reported_for_both_body_sources() -> TestResult {
    let sandbox = Sandbox::new()?;
    success(&sandbox.run(sandbox.command(BIRKA).args(["init", "--json"]))?)?;
    let file = sandbox.root().join("body.md");
    fs::write(&file, [0xff])?;
    for source in [file.as_path(), std::path::Path::new("-")] {
        let output = sandbox.run(
            sandbox
                .command(BIRKA)
                .args(["create", "--json", "--title", "Body", "--body-file"])
                .arg(source)
                .stdin(fs::File::open(&file)?),
        )?;
        failure(&output, 7, "invalid")?;
    }
    Ok(())
}

#[test]
fn project_selection_and_numbers_are_scoped_to_each_project() -> TestResult {
    let sandbox = Sandbox::new()?;
    let nested = sandbox.root().join("project/nested");
    fs::create_dir(&nested)?;
    let unbound = sandbox.root().join("home");
    let run = |cwd: &std::path::Path, args: &[&str]| {
        sandbox.run(
            sandbox
                .command(BIRKA)
                .current_dir(cwd)
                .arg("--json")
                .args(args),
        )
    };
    let root = sandbox.root().join("project");
    success(&run(&root, &["init", "Project A"])?)?;
    success(&run(&nested, &["create", "--title", "Outer"])?)?;
    success(&run(&nested, &["init", "Inner"])?)?;
    let inner = success(&run(&nested, &["create", "--title", "Nested"])?)?;
    assert_eq!(inner.get("number"), Some(&Value::from(1)));
    assert_eq!(
        text(&success(&run(&nested, &["view", "1"])?)?, "title")?,
        "Nested"
    );
    assert_eq!(
        text(
            &success(&run(&unbound, &["view", "project-a#1"])?)?,
            "title"
        )?,
        "Outer"
    );
    let selected = |args: &[&str]| {
        sandbox.run(
            sandbox
                .command(BIRKA)
                .current_dir(&unbound)
                .env("BIRKA_PROJECT", "Inner")
                .arg("--json")
                .args(args),
        )
    };
    assert_eq!(
        text(&success(&selected(&["view", "1"])?)?, "title")?,
        "Nested"
    );
    assert_eq!(
        text(
            &success(&selected(&["--project", "project-a", "view", "1"])?)?,
            "title"
        )?,
        "Outer"
    );
    failure(&run(&unbound, &["init", "PROJECT-A"])?, 7, "invalid")?;
    failure(&run(&nested, &["init", "unused"])?, 7, "invalid")?;
    success(&run(&unbound, &["init", "unused"])?)?;
    Ok(())
}
