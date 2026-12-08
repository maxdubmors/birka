mod common;

use std::fs;

use birka_testkit::Sandbox;
use common::{BIRKA, TestResult, failure, success, text};
use serde_json::Value;

// Validate the promised response of this command even when another command
// still emits the full type and both would fit the combined response schema.
fn required_fields<T: schemars::JsonSchema>(response: &Value) -> TestResult {
    let schema = schemars::generate::SchemaSettings::draft2020_12()
        .for_serialize()
        .into_generator()
        .into_root_schema_for::<T>();
    let required = schema
        .get("required")
        .and_then(Value::as_array)
        .ok_or("expected required object fields")?;
    for field in required {
        let name = field.as_str().ok_or("expected field name")?;
        assert!(response.get(name).is_some(), "missing {name} in {response}");
    }
    Ok(())
}

#[test]
fn init_binds_the_directory_outside_the_working_copy() -> TestResult {
    let sandbox = Sandbox::new()?;
    let project = success(&sandbox.run(sandbox.command(&*BIRKA).args(["init", "--json"]))?)?;
    required_fields::<birka_core::Project>(&project)?;
    assert_eq!(text(&project, "name")?, "project");
    assert_eq!(
        uuid::Uuid::parse_str(text(&project, "id")?)?.get_version_num(),
        7
    );
    assert_eq!(sandbox.root().join("project").read_dir()?.count(), 0);
    Ok(())
}

#[test]
fn list_returns_the_issue_fields_and_includes_comments_only_on_request() -> TestResult {
    let sandbox = Sandbox::new()?;
    let call =
        |args: &[&str]| success(&sandbox.run(sandbox.command(&*BIRKA).arg("--json").args(args))?);
    call(&["init", "Demo"])?;
    call(&["create", "--title", "Parent"])?;
    call(&[
        "create",
        "--title",
        "Child",
        "--parent",
        "1",
        "--blocked-by",
        "1",
    ])?;
    call(&["comment", "1", "--body", "First comment"])?;
    call(&["comment", "1", "--body", "Second comment"])?;

    let mut expected = [call(&["view", "1"])?, call(&["view", "2"])?];
    for item in &mut expected {
        item.as_object_mut()
            .ok_or("expected an Issue")?
            .remove("children");
    }
    assert_eq!(call(&["list", "--comments"])?, serde_json::json!(expected));
    for item in &mut expected {
        item.as_object_mut()
            .ok_or("expected an Issue")?
            .remove("comments");
    }
    assert_eq!(call(&["list"])?, serde_json::json!(expected));
    Ok(())
}

#[test]
fn upgrade_errors_name_the_backup_directory_and_whoami_upgrades_after_the_fix() -> TestResult {
    let sandbox = Sandbox::new()?;
    let data = sandbox.root().join("data");
    let path = data.join("birka.db");
    let backups = data.join("backups");
    fs::write(
        &path,
        include_bytes!("../../birka-core/tests/fixtures/store-v3.db"),
    )?;
    fs::write(&backups, b"reserved")?;
    let error = failure(
        &sandbox.run(sandbox.command(&*BIRKA).args(["store", "info", "--json"]))?,
        1,
        "internal",
    )?;
    assert!(text(&error, "hint")?.contains(backups.to_str().ok_or("non-UTF-8 test path")?));
    let db = rusqlite::Connection::open(path)?;
    assert_eq!(db.pragma_query_one::<u32>(None, "user_version")?, 3);
    fs::remove_file(&backups)?;
    let actor = success(&sandbox.run(sandbox.command(&*BIRKA).args(["whoami", "--json"]))?)?;
    assert_eq!(text(&actor, "actor")?, "test-actor");
    assert_eq!(db.pragma_query_one::<u32>(None, "user_version")?, 5);
    assert_eq!(backups.read_dir()?.count(), 1);
    Ok(())
}

#[test]
fn store_info_reports_the_database_file_version_and_size_without_a_project() -> TestResult {
    let sandbox = Sandbox::new()?;
    let info = success(&sandbox.run(sandbox.command(&*BIRKA).args(["store", "info", "--json"]))?)?;
    let path = sandbox.root().join("data/birka.db").canonicalize()?;
    assert_eq!(std::path::Path::new(text(&info, "path")?), path);
    assert_eq!(info.get("user_version"), Some(&Value::from(5)));
    let bytes = fs::metadata(path)?.len();
    assert!(bytes > 0);
    assert_eq!(info.get("size_bytes"), Some(&Value::from(bytes)));
    Ok(())
}

#[test]
fn store_info_prints_the_path_as_written_except_control_characters() -> TestResult {
    let sandbox = Sandbox::new()?;
    let dir = sandbox.root().join("o'brien \"путь\"\t\u{1b}[2J");
    let output = sandbox.run(
        sandbox
            .command(&*BIRKA)
            .env("BIRKA_DATA_DIR", &dir)
            .args(["store", "info"]),
    )?;
    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout)?;
    assert!(
        stdout.contains(r#"/o'brien "путь"\t\u{1b}[2J/birka.db"#),
        "{stdout}"
    );
    Ok(())
}

#[test]
#[cfg(target_os = "linux")] // APFS rejects non-UTF-8 names.
fn store_info_preserves_a_non_utf8_path() -> TestResult {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
    let sandbox = Sandbox::new()?;
    let dir = sandbox.root().join(OsStr::from_bytes(b"store-\xff"));
    let run = |args: &[&str]| {
        sandbox.run(
            sandbox
                .command(&*BIRKA)
                .env("BIRKA_DATA_DIR", &dir)
                .args(args),
        )
    };
    let info = success(&run(&["store", "info", "--json"])?)?;
    let path = dir.join("birka.db").canonicalize()?;
    assert_eq!(
        info.get("path"),
        Some(&serde_json::to_value(path.as_os_str().as_bytes())?)
    );
    let output = run(&["store", "info"])?;
    assert!(output.status.success());
    assert!(String::from_utf8(output.stdout)?.contains(r"store-\xff/birka.db"));
    Ok(())
}

#[test]
fn rebuild_restores_the_projection_and_keeps_directory_bindings() -> TestResult {
    let sandbox = Sandbox::new()?;
    let run = |args: &[&str]| sandbox.run(sandbox.command(&*BIRKA).arg("--json").args(args));
    let other_dir = sandbox.root().join("home");
    let other = |args: &[&str]| {
        sandbox.run(
            sandbox
                .command(&*BIRKA)
                .current_dir(&other_dir)
                .arg("--json")
                .args(args),
        )
    };
    success(&run(&["init", "Demo"])?)?;
    success(&other(&["init", "Other"])?)?;
    let created = success(&run(&[
        "create", "--title", "Original", "--body", "line\r\n",
    ])?)?;
    let other_issue = success(&other(&["create", "--title", "Other Issue number one"])?)?;

    // Inject drift that cannot be introduced through the CLI.
    let info = success(&run(&["store", "info"])?)?;
    rusqlite::Connection::open(text(&info, "path")?)?.execute_batch(
        "UPDATE projects SET name = 'old-' || name;
         DELETE FROM issues;",
    )?;
    failure(&run(&["view", "1"])?, 4, "not_found")?;
    for _ in 0..2 {
        let rebuilt = success(
            &sandbox.run(
                sandbox
                    .command(&*BIRKA)
                    .current_dir(sandbox.root())
                    .env_remove("USER")
                    .env_remove("BIRKA_ACTOR")
                    .args(["store", "rebuild", "--json"]),
            )?,
        )?;
        assert_eq!(rebuilt.get("events_replayed"), Some(&Value::from(4)));
        assert_eq!(success(&run(&["view", "1"])?)?, created);
        assert_eq!(success(&run(&["view", "Demo#1"])?)?, created);
        assert_eq!(success(&other(&["view", "1"])?)?, other_issue);
        assert_eq!(success(&run(&["view", "Other#1"])?)?, other_issue);
    }
    let next = success(&run(&["create", "--title", "Next"])?)?;
    assert_eq!(next.get("number"), Some(&Value::from(2)));
    Ok(())
}

#[test]
fn failed_rebuild_preserves_the_original_projection() -> TestResult {
    for (payload, message) in [
        ("bad payload", "Cannot replay Store event 3."),
        // Valid event for a missing Project. Its deferred reference fails at commit.
        (
            r#"{"kind":"issue_created","id":"00000000-0000-7000-8000-000000000001","number":1,"title":"Orphan","body":""}"#,
            "Cannot commit the rebuilt Store.",
        ),
    ] {
        let sandbox = Sandbox::new()?;
        let run = |args: &[&str]| sandbox.run(sandbox.command(&*BIRKA).arg("--json").args(args));
        success(&run(&["init"])?)?;
        success(&run(&["create", "--title", "From the log"])?)?;
        let info = success(&run(&["store", "info"])?)?;
        let conn = rusqlite::Connection::open(text(&info, "path")?)?;
        conn.execute("UPDATE issues SET title = 'Before rebuild'", [])?;
        conn.execute(
            "INSERT INTO events (id, project_id, at, actor, payload)
             SELECT randomblob(16), randomblob(16), at, actor, ?1 FROM events WHERE seq = 2",
            [payload],
        )?;
        let before = success(&run(&["view", "1"])?)?;
        let error = failure(&run(&["store", "rebuild"])?, 1, "internal")?;
        assert_eq!(text(&error, "message")?, message);
        assert!(error.pointer("/data/detail").is_some_and(Value::is_string));
        assert_eq!(success(&run(&["view", "1"])?)?, before);
    }
    Ok(())
}

#[test]
fn rebuild_reports_a_busy_store_and_can_be_retried() -> TestResult {
    let sandbox = Sandbox::new()?;
    let run = |args: &[&str]| sandbox.run(sandbox.command(&*BIRKA).arg("--json").args(args));
    let info = success(&run(&["store", "info"])?)?;
    let mut conn = rusqlite::Connection::open(text(&info, "path")?)?;
    let writer = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let error = failure(
        &sandbox.run(
            sandbox
                .command(&*BIRKA)
                .env("BIRKA_TEST_BUSY_TIMEOUT_MS", "0")
                .args(["--json", "store", "rebuild"]),
        )?,
        8,
        "busy",
    )?;
    assert_eq!(text(&error, "message")?, "The Store is busy.");
    assert_eq!(text(&error, "hint")?, "Retry the command.");
    writer.rollback()?;
    success(&run(&["store", "rebuild"])?)?;
    Ok(())
}

#[test]
fn concurrent_rebuilds_preserve_every_confirmed_create() -> TestResult {
    let sandbox = Sandbox::new()?;
    let run = |args: &[&str]| sandbox.run(sandbox.command(&*BIRKA).arg("--json").args(args));
    success(&run(&["init"])?)?;
    std::thread::scope(|scope| -> TestResult {
        let workers: Vec<_> = (0..8)
            .map(|i| {
                let run = &run;
                scope.spawn(move || {
                    if i % 2 == 0 {
                        run(&["create", "--title", &format!("Issue from process {i}")])
                    } else {
                        run(&["store", "rebuild"])
                    }
                })
            })
            .collect();
        let mut confirmed = Vec::new();
        for (i, worker) in workers.into_iter().enumerate() {
            let response = success(&worker.join().map_err(|_| "command worker panicked")??)?;
            if i % 2 == 0 {
                confirmed.push(response);
            }
        }
        for issue in confirmed {
            assert_eq!(success(&run(&["view", text(&issue, "id")?])?)?, issue);
        }
        Ok(())
    })?;
    let info = success(&run(&["store", "info"])?)?;
    let conn = rusqlite::Connection::open(text(&info, "path")?)?;
    let integrity: String = conn.query_row("PRAGMA integrity_check", [], |row| row.get(0))?;
    assert_eq!(integrity, "ok");
    Ok(())
}

#[test]
fn data_directory_uses_the_override_then_xdg_then_home() -> TestResult {
    let sandbox = Sandbox::new()?;
    let relative = sandbox.run(
        sandbox
            .command(&*BIRKA)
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
        let mut init = sandbox.command(&*BIRKA);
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
                    .command(&*BIRKA)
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
            .command(&*BIRKA)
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
            .command(&*BIRKA)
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
    let output = sandbox.run(sandbox.command(&*BIRKA).args(["init", "--json"]))?;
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
fn a_store_schema_of_another_version_is_refused_without_changing_the_database() -> TestResult {
    let sandbox = Sandbox::new()?;
    success(&sandbox.run(sandbox.command(&*BIRKA).args(["init", "--json"]))?)?;
    let path = sandbox.root().join("data/birka.db");
    // ADR 0016: a Store older than schema version 3 is recreated, not migrated.
    for (version, hint) in [(999, "birka version"), (1, "birka init")] {
        for mode in ["delete", "wal"] {
            let other = rusqlite::Connection::open(&path)?;
            other.pragma_update(None, "journal_mode", mode)?;
            other.pragma_update(None, "user_version", version)?;
            drop(other);
            let original = fs::read(&path)?;

            let output = sandbox.run(sandbox.command(&*BIRKA).args([
                "create",
                "--title",
                "Other schema",
                "--json",
            ]))?;
            let error = failure(&output, 7, "invalid")?;
            assert!(text(&error, "message")?.contains(&format!("schema version {version}")));
            assert!(text(&error, "hint")?.contains(hint));
            assert!(fs::read(&path)? == original, "the database changed");
            let entries = sandbox.root().join("data").read_dir()?.count();
            assert_eq!(entries, 1, "{version} {mode}");
        }
    }
    Ok(())
}

#[test]
fn an_interrupted_migration_rolls_back_and_can_be_retried() -> TestResult {
    check_interrupted_migration(
        3,
        include_bytes!("../../birka-core/tests/fixtures/store-v3.db"),
    )?;
    check_interrupted_migration(
        4,
        include_bytes!("../../birka-core/tests/fixtures/store-v4.db"),
    )
}

fn check_interrupted_migration(version: u32, fixture: &[u8]) -> TestResult {
    use std::os::unix::process::ExitStatusExt;
    let sandbox = Sandbox::new()?;
    let path = sandbox.root().join("data/birka.db");
    fs::write(&path, fixture)?;
    let killed = sandbox.run(
        sandbox
            .command(&*BIRKA)
            .env("BIRKA_TEST_KILL_AT", "during-migration")
            .args(["store", "info"]),
    )?;
    assert_eq!(killed.status.signal(), Some(9));
    let db = rusqlite::Connection::open(&path)?;
    assert_eq!(db.pragma_query_one::<u32>(None, "user_version")?, version);
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM sqlite_schema WHERE name='actor_display_names'",
            [],
            |r| r.get::<_, i64>(0)
        )?,
        i64::from(version >= 4)
    );
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM pragma_table_info('projects') WHERE name = 'archived'",
            [],
            |r| r.get::<_, i64>(0)
        )?,
        0
    );
    drop(db);
    let issue = success(
        &sandbox.run(
            sandbox
                .command(&*BIRKA)
                .args(["view", "Archive#1", "--json"]),
        )?,
    )?;
    assert_eq!(text(&issue, "title")?, "Kept across migration");
    Ok(())
}

#[test]
fn simultaneous_commands_can_open_a_new_store() -> TestResult {
    let sandbox = Sandbox::new()?;
    std::thread::scope(|scope| {
        let commands: Vec<_> = (0..12)
            .map(|_| {
                scope.spawn(|| sandbox.run(sandbox.command(&*BIRKA).args(["view", "1", "--json"])))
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
    success(&sandbox.run(sandbox.command(&*BIRKA).args(["--json", "init", "demo"]))?)?;
    let issue = success(&sandbox.run(sandbox.command(&*BIRKA).args([
        "create",
        "--title",
        "First Issue",
        "--body",
        "Line one\nLine two",
        "--json",
    ]))?)?;
    let id = text(&issue, "id")?;
    required_fields::<birka_core::Issue>(&issue)?;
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
    let run = |args: &[&str]| sandbox.run(sandbox.command(&*BIRKA).args(args));
    success(&run(&["--json", "init", "Demo"])?)?;
    let created = success(&run(&["--json", "create", "--title", "Stored"])?)?;
    let id = text(&created, "id")?;
    for reference in ["1", "#1", "demo#1", id] {
        let view = success(&run(&["view", reference, "--json"])?)?;
        required_fields::<birka_core::Issue>(&view)?;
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
fn a_library_failure_keeps_its_text_out_of_the_message() -> TestResult {
    let sandbox = Sandbox::new()?;
    let file = sandbox.root().join("not-a-directory");
    fs::write(&file, "")?;
    let run = |json: &[&str]| {
        sandbox.run(
            sandbox
                .command(&*BIRKA)
                .env("BIRKA_DATA_DIR", &file)
                .args(json)
                .args(["store", "info"]),
        )
    };
    let error = failure(&run(&["--json"])?, 1, "internal")?;
    let message = text(&error, "message")?;
    let detail = error
        .pointer("/data/detail")
        .and_then(Value::as_str)
        .ok_or("missing detail")?;
    assert!(!message.contains(detail), "{message}");
    let human = String::from_utf8(run(&[])?.stderr)?;
    assert!(
        human.starts_with(&format!("{message}\n{detail}\n")),
        "{human}"
    );
    Ok(())
}

#[test]
fn view_keeps_the_body_layout_but_escapes_terminal_control() -> TestResult {
    let sandbox = Sandbox::new()?;
    let run = |args: &[&str]| sandbox.run(sandbox.command(&*BIRKA).args(args));
    let body = "Line one\r\n\tindented\n\u{1b}[2Jcleared\rover\u{9b}31m";
    success(&run(&["--json", "init"])?)?;
    success(&run(&[
        "--json", "create", "--title", "Raw", "--body", body,
    ])?)?;
    let human = run(&["view", "1"])?;
    assert!(human.status.success());
    assert_eq!(
        String::from_utf8(human.stdout)?,
        "#1 Raw [open]\nLine one\r\n\tindented\n\\u{1b}[2Jcleared\\rover\\u{9b}31m\n"
    );
    let json = success(&run(&["view", "1", "--json"])?)?;
    assert_eq!(text(&json, "body")?, body);
    Ok(())
}

#[test]
fn missing_project_and_parse_errors_use_stderr_and_the_documented_status() -> TestResult {
    let sandbox = Sandbox::new()?;
    let run = |args: &[&str]| sandbox.run(sandbox.command(&*BIRKA).args(args));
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
            .command(&*BIRKA)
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
    success(&sandbox.run(sandbox.command(&*BIRKA).args(["init", "--json"]))?)?;
    let body = "line\n".repeat(100_000);
    let file = sandbox.root().join("body.md");
    fs::write(&file, &body)?;
    let mut create = sandbox.command(&*BIRKA);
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
            .arg(&*BIRKA),
    )?;
    assert_eq!(String::from_utf8_lossy(&output.stderr), "");
    assert!(output.status.success());
    Ok(())
}

#[test]
fn body_files_and_stdin_preserve_markdown_and_actor_precedence() -> TestResult {
    let sandbox = Sandbox::new()?;
    success(&sandbox.run(sandbox.command(&*BIRKA).args(["init", "--json"]))?)?;
    let markdown = "Привет\r\n\r\n**без перевода строки**";
    let file = sandbox.root().join("body.md");
    fs::write(&file, markdown)?;
    let issue = success(
        &sandbox.run(
            sandbox
                .command(&*BIRKA)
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
                .command(&*BIRKA)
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
    success(&sandbox.run(sandbox.command(&*BIRKA).args(["init", "--json"]))?)?;
    let file = sandbox.root().join("body.md");
    fs::write(&file, [0xff])?;
    for source in [file.as_path(), std::path::Path::new("-")] {
        let output = sandbox.run(
            sandbox
                .command(&*BIRKA)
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
                .command(&*BIRKA)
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
                .command(&*BIRKA)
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

#[test]
fn a_plugin_replaces_birka_so_the_caller_sees_its_signal() -> TestResult {
    use std::os::unix::{fs::symlink, process::ExitStatusExt};

    let sandbox = Sandbox::new()?;
    let bin = sandbox.root().join("bin");
    fs::create_dir(&bin)?;
    symlink("/bin/sh", bin.join("birka-probe"))?;
    let birka = || {
        let mut command = sandbox.command(&*BIRKA);
        command.env("PATH", &bin);
        command
    };
    success(&sandbox.run(birka().args(["--json", "init", "Demo"]))?)?;
    let output = sandbox.run(birka().args(["probe", "-c", "kill -TERM $$"]))?;
    // A parent that waited for the Plugin would itself exit normally.
    assert_eq!(output.status.signal(), Some(15));
    Ok(())
}
