mod common;

use std::{fs, os::unix::fs::symlink, path::Path};

use birka_testkit::Sandbox;
use common::{BIRKA, TestResult, failure, success};
use serde_json::{Value, json};

fn run(sandbox: &Sandbox, cwd: &Path, args: &[&str]) -> std::io::Result<std::process::Output> {
    sandbox.run(
        sandbox
            .command(&*BIRKA)
            .current_dir(cwd)
            .arg("--json")
            .args(args),
    )
}

#[test]
fn current_explains_the_winning_override_or_subtree() -> TestResult {
    let sandbox = Sandbox::new()?;
    let root = sandbox.root().join("project").canonicalize()?;
    let service = root.join("service");
    let child = service.join("src");
    let sibling = root.join("service-tools");
    sandbox.git(&root, &["init", "-q"])?;
    fs::create_dir_all(&child)?;
    fs::create_dir(&sibling)?;
    let alias = sandbox.root().join("alias");
    symlink(&child, &alias)?;
    let outer = success(&run(&sandbox, &root, &["init", "Mono"])?)?;
    let inner = success(&run(&sandbox, &service, &["init", "API"])?)?;
    for (dir, project, path) in [(&alias, &inner, "service"), (&sibling, &outer, ".")] {
        let current = success(&run(&sandbox, dir, &["project", "current"])?)?;
        assert_eq!(current.get("id"), project.get("id"));
        assert_eq!(current.get("source"), Some(&json!("binding")));
        assert_eq!(
            current.get("binding"),
            Some(&json!({"repo_key": root.join(".git"), "path": path}))
        );
    }
    // An inner repository is a new namespace. Explicit choices bypass discovery.
    sandbox.git(&child, &["init", "-q"])?;
    failure(
        &run(&sandbox, &alias, &["project", "current"])?,
        3,
        "project_not_found",
    )?;
    fs::write(child.join(".git/commondir"), "bad-path\n")?;
    for (flag, source, project) in [(None, "env", &outer), (Some("api"), "flag", &inner)] {
        let mut command = sandbox.command(&*BIRKA);
        command
            .current_dir(&alias)
            .env("BIRKA_PROJECT", "mono")
            .args(["project", "current", "--json"]);
        if let Some(name) = flag {
            command.args(["--project", name]);
        }
        let current = success(&sandbox.run(&mut command)?)?;
        assert_eq!(current.get("id"), project.get("id"));
        assert_eq!(current.get("source"), Some(&json!(source)));
        assert_eq!(current.get("binding"), Some(&Value::Null));
    }
    Ok(())
}

#[test]
fn an_existing_project_can_bind_another_directory_without_taking_an_occupied_binding() -> TestResult
{
    let sandbox = Sandbox::new()?;
    let root = sandbox.root().join("project");
    let extra = sandbox.root().join("home");
    let child = extra.join("child");
    fs::create_dir(&child)?;
    let project = success(&run(&sandbox, &root, &["init", "Alpha One"])?)?;
    let other = success(&run(&sandbox, &child, &["init", "Other"])?)?;
    for dir in [&root, &extra] {
        let args = if dir == &root {
            vec!["project", "bind", "ALPHA-ONE", "../home"]
        } else {
            vec!["project", "bind", "alpha one"]
        };
        success(&run(&sandbox, dir, &args)?)?;
    }
    let conflict = failure(
        &run(&sandbox, &extra, &["project", "bind", "Other"])?,
        7,
        "invalid",
    )?;
    assert!(common::text(&conflict, "hint")?.contains("unbind"));
    for (dir, expected) in [(&extra, &project), (&child, &other)] {
        let current = success(&run(&sandbox, dir, &["project", "current"])?)?;
        assert_eq!(current.get("id"), expected.get("id"));
    }
    let missing = run(&sandbox, &root, &["project", "bind", "absent"])?;
    failure(&missing, 3, "project_not_found")?;
    Ok(())
}

#[test]
fn project_list_includes_every_binding_and_projects_without_bindings() -> TestResult {
    let sandbox = Sandbox::new()?;
    let root = sandbox.root().join("project").canonicalize()?;
    let extra = sandbox.root().join("home").canonicalize()?;
    let empty = sandbox.root().join("config");
    sandbox.git(&root, &["init", "-q"])?;
    let listed = || run(&sandbox, &empty, &["project", "list"]);
    assert_eq!(success(&listed()?)?, json!([]));
    let zoo = success(&run(&sandbox, &root, &["init", "Zoo"])?)?;
    let api = success(&run(&sandbox, &empty, &["init", "api"])?)?;
    success(&run(&sandbox, &extra, &["project", "bind", "Zoo"])?)?;
    success(&run(&sandbox, &empty, &["project", "unbind"])?)?;
    let projects = success(&listed()?)?;
    let rows = projects.as_array().ok_or("expected a list")?;
    assert_eq!(rows.len(), 2);
    assert_eq!(
        rows.first(),
        Some(&json!({"id": api.get("id"), "name": "api", "archived": false, "bindings": []}))
    );
    let row = rows.last().ok_or("missing bound Project")?;
    assert_eq!(row.get("id"), zoo.get("id"));
    assert_eq!(row.get("name"), Some(&json!("Zoo")));
    let bindings = row
        .get("bindings")
        .and_then(Value::as_array)
        .ok_or("missing bindings")?;
    assert_eq!(bindings.len(), 2);
    assert!(bindings.contains(&json!({"repo_key": root.join(".git"), "path": "."})));
    assert!(bindings.contains(&json!({"repo_key": null, "path": extra})));
    Ok(())
}

#[test]
fn archived_projects_reject_external_input_before_opening_an_editor_or_import_source() -> TestResult
{
    let sandbox = Sandbox::new()?;
    let cwd = sandbox.root().join("project");
    for args in [
        &["init", "Demo"][..],
        &["create", "--title", "One"],
        &["project", "archive", "Demo"],
    ] {
        success(&run(&sandbox, &cwd, args)?)?;
    }
    for args in [
        &["create", "--title", "Blocked", "--editor"][..],
        &["edit", "Demo#1", "--editor"],
        &["comment", "1", "--editor"],
        &["import", "--from", "github", "owner/repo"],
        &["import", "missing.json"],
        &["project", "bind", "Demo", "absent"],
        &["project", "rename", "Demo", "bad#name"],
    ] {
        let output = sandbox.run(
            sandbox
                .command(&*BIRKA)
                .current_dir(&cwd)
                .env("EDITOR", "/usr/bin/false")
                .env("PATH", sandbox.root())
                .arg("--json")
                .args(args),
        )?;
        failure(&output, 15, "project_archived")?;
    }
    Ok(())
}

#[test]
fn an_archived_name_is_occupied_even_without_an_actor() -> TestResult {
    let sandbox = Sandbox::new()?;
    let cwd = sandbox.root().join("project");
    success(&run(&sandbox, &cwd, &["init"])?)?;
    success(&run(&sandbox, &cwd, &["project", "archive", "project"])?)?;
    for args in [&["init"][..], &["init", "Project"]] {
        let output = sandbox.run(
            sandbox
                .command(&*BIRKA)
                .current_dir(&cwd)
                .env_remove("BIRKA_ACTOR")
                .env_remove("USER")
                .arg("--json")
                .args(args),
        )?;
        let error = failure(&output, 7, "invalid")?;
        assert!(common::text(&error, "hint")?.contains("birka project unarchive project"));
    }
    Ok(())
}

#[test]
fn archive_commands_only_need_an_actor_for_an_actual_transition() -> TestResult {
    let sandbox = Sandbox::new()?;
    let cwd = sandbox.root().join("project");
    let anonymous = |verb: &str, name: &str| {
        sandbox.run(
            sandbox
                .command(&*BIRKA)
                .current_dir(&cwd)
                .env_remove("BIRKA_ACTOR")
                .env_remove("USER")
                .args(["--json", "project", verb, name]),
        )
    };
    success(&run(&sandbox, &cwd, &["init", "Demo"])?)?;
    for (noop, transition, archived) in [
        ("unarchive", "archive", false),
        ("archive", "unarchive", true),
    ] {
        assert_eq!(
            success(&anonymous(noop, "Demo")?)?.get("archived"),
            Some(&json!(archived))
        );
        failure(&anonymous(transition, "Missing")?, 3, "project_not_found")?;
        failure(&anonymous(transition, "Demo")?, 2, "usage")?;
        success(&run(&sandbox, &cwd, &["project", transition, "Demo"])?)?;
    }
    assert_eq!(
        success(&run(&sandbox, &cwd, &["store", "rebuild"])?)?,
        json!({"events_replayed": 3})
    );
    Ok(())
}

#[test]
fn an_archived_project_keeps_its_claim_and_rejects_writes_even_when_they_would_be_noops()
-> TestResult {
    let sandbox = Sandbox::new()?;
    let cwd = sandbox.root().join("project");
    let elsewhere = sandbox.root().join("home");
    let command = |args: &[&str]| run(&sandbox, &cwd, args);
    success(&command(&["init", "Demo"])?)?;
    success(&run(&sandbox, &elsewhere, &["init", "Active"])?)?;
    success(&command(&["label", "create", "work"])?)?;
    success(&command(&["create", "--title", "Keep"])?)?;
    let issue = success(&command(&["claim", "1"])?)?;
    success(&command(&["project", "archive", "Demo"])?)?;
    let history = || command(&["history", "--since", "0"]);
    let before = success(&history()?)?;
    fs::write(
        cwd.join("empty.json"),
        r#"{"version":1,"source":"tracker","labels":[],"issues":[]}"#,
    )?;

    for args in [
        &["--project", "Demo", "create", "--title", "Blocked"][..],
        &["--project", "Active", "edit", "Demo#1", "--title", "Keep"],
        &["comment", "1", "--body", "Blocked"],
        &["claim", "1"],
        &["claim", "--next", "1"],
        &["move", "1", "--first"],
        &["close", "1"],
        &["reopen", "1"],
        &["label", "create", "work"],
        &["label", "edit", "work", "--name", "work"],
        &["label", "delete", "work", "--yes"],
        &["project", "rename", "Demo", "Demo"],
        &["project", "bind", "Demo"],
        &["import", "empty.json"],
        &["whoami", "--display-name", "Blocked"],
        &["whoami", "--clear-display-name"],
    ] {
        let error = failure(&command(args)?, 15, "project_archived")?;
        let anonymous = sandbox.run(
            sandbox
                .command(&*BIRKA)
                .current_dir(&cwd)
                .env_remove("BIRKA_ACTOR")
                .env_remove("USER")
                .arg("--json")
                .args(args),
        )?;
        failure(&anonymous, 15, "project_archived")?;
        assert!(
            common::text(&error, "hint")?.contains("birka project unarchive Demo"),
            "{args:?}"
        );
    }
    let by_env = sandbox.run(
        sandbox
            .command(&*BIRKA)
            .current_dir(&elsewhere)
            .env("BIRKA_PROJECT", "Demo")
            .args(["--json", "create", "--title", "Blocked"]),
    )?;
    failure(&by_env, 15, "project_archived")?;
    assert_eq!(success(&command(&["view", "1"])?)?, issue);
    assert_eq!(success(&command(&["frontier", "1"])?)?, json!([]));
    assert_eq!(
        success(&command(&["list"])?)?.pointer("/0/title"),
        Some(&json!("Keep"))
    );
    assert_eq!(
        success(&command(&["label", "list"])?)?.pointer("/0/name"),
        Some(&json!("work"))
    );
    assert_eq!(success(&history()?)?, before);

    success(&command(&["project", "unbind"])?)?;
    failure(&command(&["project", "current"])?, 3, "project_not_found")?;
    success(&command(&["project", "unarchive", "Demo"])?)?;
    assert_eq!(success(&command(&["view", "Demo#1"])?)?, issue);
    success(&command(&["comment", "Demo#1", "--body", "Restored"])?)?;
    Ok(())
}

#[test]
fn rename_preserves_issues_and_bindings_and_is_safe_to_retry() -> TestResult {
    let sandbox = Sandbox::new()?;
    let root = sandbox.root().join("project");
    let other = sandbox.root().join("home");
    let cmd = |args: &[&str]| run(&sandbox, &root, args);
    let project = success(&cmd(&["init", "Original"])?)?;
    let issue = success(&cmd(&["create", "--title", "Keep me"])?)?;
    success(&run(&sandbox, &other, &["init", "Other"])?)?;
    for name in ["otHER", "Bad#Name", "bad\nname", "", &"x".repeat(65)] {
        let error = failure(
            &cmd(&["project", "rename", "original", name])?,
            7,
            "invalid",
        )?;
        assert!(common::text(&error, "hint")?.contains("birka project"));
    }
    for (old, new) in [
        ("ORIGINAL", "New Name"),
        ("Original", "New Name"),
        ("new-name", "NEW-NAME"),
    ] {
        let renamed = success(&cmd(&["project", "rename", old, new])?)?;
        assert_eq!(renamed.get("id"), project.get("id"));
        assert_eq!(renamed.get("name"), Some(&json!(new.replace(' ', "-"))));
    }
    let current = success(&cmd(&["project", "current"])?)?;
    assert_eq!(current.get("name"), Some(&json!("NEW-NAME")));
    assert_eq!(success(&cmd(&["view", "1"])?)?, issue);
    assert_eq!(
        success(&run(&sandbox, &other, &["view", "new-name#1"])?)?,
        issue
    );
    failure(&cmd(&["view", "Original#1"])?, 3, "project_not_found")?;
    failure(
        &cmd(&["project", "rename", "unknown", "NEW-NAME"])?,
        3,
        "project_not_found",
    )?;
    Ok(())
}

#[test]
fn competing_processes_agree_on_the_binding_owner_and_renamed_project() -> TestResult {
    use std::{error::Error, process::Output, sync::Barrier, thread};
    let sandbox = Sandbox::new()?;
    let root = sandbox.root().join("project");
    let shared = sandbox.root().join("config");
    let alpha = success(&run(&sandbox, &root, &["init", "Alpha"])?)?;
    let beta = success(&run(
        &sandbox,
        &sandbox.root().join("home"),
        &["init", "Beta"],
    )?)?;
    let race = |commands: &[&[&str]]| -> Result<Vec<Output>, Box<dyn Error>> {
        let start = Barrier::new(commands.len());
        thread::scope(|scope| {
            let workers: Vec<_> = commands
                .iter()
                .map(|args| {
                    scope.spawn(|| {
                        start.wait();
                        run(&sandbox, &shared, args)
                    })
                })
                .collect();
            workers
                .into_iter()
                .map(|worker| Ok(worker.join().map_err(|_| "CLI worker panicked")??))
                .collect()
        })
    };
    for (a, b, lookup) in [
        (
            &["project", "bind", "Alpha"][..],
            &["project", "bind", "Beta"][..],
            &["project", "current"][..],
        ),
        (
            &["project", "rename", "Alpha", "Chosen"],
            &["project", "rename", "Beta", "Chosen"],
            &["--project", "Chosen", "project", "current"],
        ),
    ] {
        let mut wins = Vec::new();
        for (result, owner) in race(&[a, b])?.iter().zip([&alpha, &beta]) {
            if result.status.success() {
                assert_eq!(success(result)?.get("id"), owner.get("id"));
                wins.push(owner);
            } else {
                failure(result, 7, "invalid")?;
            }
        }
        assert_eq!(wins.len(), 1);
        let selected = run(&sandbox, &shared, lookup)?;
        assert_eq!(
            success(&selected)?.get("id"),
            wins.first().and_then(|p| p.get("id"))
        );
    }
    for result in race(&[&["project", "unbind"][..]; 4])? {
        success(&result)?;
    }
    failure(
        &run(&sandbox, &shared, &["project", "current"])?,
        3,
        "project_not_found",
    )?;
    let db = rusqlite::Connection::open(sandbox.root().join("data/birka.db"))?;
    assert_eq!(
        db.query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0))?,
        "ok"
    );
    Ok(())
}

#[test]
fn an_unusable_git_marker_never_selects_a_binding_in_the_parent_directory() -> TestResult {
    let sandbox = Sandbox::new()?;
    let root = sandbox.root().join("project");
    let nested = root.join("nested");
    fs::create_dir(&nested)?;
    success(&run(&sandbox, &root, &["init", "Outside"])?)?;
    symlink("missing-git-dir", nested.join(".git"))?;
    let error = failure(
        &run(&sandbox, &nested, &["project", "current"])?,
        7,
        "invalid",
    )?;
    assert!(common::text(&error, "hint")?.contains(".git"));
    fs::remove_file(nested.join(".git"))?;
    fs::create_dir(nested.join(".git"))?;
    let inherited = success(&run(&sandbox, &nested, &["project", "current"])?)?;
    assert_eq!(inherited.get("name"), Some(&json!("Outside")));
    sandbox.git(&nested, &["init", "-q"])?;
    failure(
        &run(&sandbox, &nested, &["project", "current"])?,
        3,
        "project_not_found",
    )?;
    fs::write(nested.join("file"), "")?;
    for path in ["file", "missing"] {
        failure(
            &run(&sandbox, &nested, &["project", "bind", "Outside", path])?,
            7,
            "invalid",
        )?;
    }
    Ok(())
}

#[test]
fn unbind_removes_only_the_selected_namespace_even_on_retry() -> TestResult {
    let sandbox = Sandbox::new()?;
    let root = sandbox.root().join("project");
    success(&run(&sandbox, &root, &["init", "Directory"])?)?;
    failure(
        &run(&sandbox, &root, &["project", "unbind", "missing/.."])?,
        7,
        "invalid",
    )?;
    sandbox.git(&root, &["init", "-q"])?;
    success(&run(&sandbox, &root, &["init", "Repository"])?)?;
    for _ in 0..2 {
        success(&run(&sandbox, &root, &["project", "unbind"])?)?;
    }
    fs::rename(root.join(".git"), sandbox.root().join("moved-git"))?;
    let current = success(&run(&sandbox, &root, &["project", "current"])?)?;
    assert_eq!(current.get("name"), Some(&json!("Directory")));
    Ok(())
}

#[test]
fn moved_repository_bindings_can_be_removed_without_recreating_the_old_checkout() -> TestResult {
    let sandbox = Sandbox::new()?;
    let old = sandbox.root().join("project").canonicalize()?;
    let moved = sandbox.root().join("moved");
    sandbox.git(&old, &["init", "-q"])?;
    let service = old.join("service");
    fs::create_dir(&service)?;
    success(&run(&sandbox, &old, &["init", "Root"])?)?;
    success(&run(&sandbox, &service, &["init", "Service"])?)?;
    fs::rename(&old, &moved)?;
    success(&run(&sandbox, &moved, &["project", "bind", "Root"])?)?;
    for path in [old.clone(), old.join(".git:service")] {
        let result = sandbox.run(
            sandbox
                .command(&*BIRKA)
                .current_dir(&moved)
                .args(["--json", "project", "unbind"])
                .arg(path),
        )?;
        let removed = success(&result)?;
        assert_eq!(removed.get("repo_key"), Some(&json!(old.join(".git"))));
    }
    let projects = success(&run(&sandbox, &moved, &["project", "list"])?)?;
    let rows = projects.as_array().ok_or("missing Projects")?;
    assert_eq!(
        rows.first().and_then(|p| p.get("bindings")),
        Some(&json!([{"repo_key": moved.canonicalize()?.join(".git"), "path": "."}]))
    );
    assert_eq!(
        rows.last().and_then(|p| p.get("bindings")),
        Some(&json!([]))
    );
    Ok(())
}

#[test]
fn listing_a_newer_store_cannot_rewrite_its_bindings() -> TestResult {
    use std::os::unix::ffi::OsStrExt;
    let sandbox = Sandbox::new()?;
    let dir = sandbox.root().join("project").canonicalize()?;
    success(&run(&sandbox, &dir, &["init", "Future"])?)?;
    let db = rusqlite::Connection::open(sandbox.root().join("data/birka.db"))?;
    let original = dir.as_os_str().as_bytes();
    db.execute("UPDATE bindings SET path = ?1", [original])?;
    db.pragma_update(None, "user_version", 999)?;
    let error = failure(&run(&sandbox, &dir, &["project", "list"])?, 7, "invalid")?;
    assert!(common::text(&error, "hint")?.contains("Update birka"));
    assert_eq!(
        db.query_row("SELECT path FROM bindings", [], |row| row
            .get::<_, Vec<u8>>(0))?,
        original
    );
    Ok(())
}

#[test]
fn an_ambiguous_former_checkout_requires_its_listed_binding() -> TestResult {
    let sandbox = Sandbox::new()?;
    let root = sandbox.root().join("project");
    let moved = sandbox.root().join("moved");
    success(&run(&sandbox, &root, &["init", "Dir"])?)?;
    sandbox.git(&root, &["init", "-q"])?;
    success(&run(&sandbox, &root, &["init", "Git"])?)?;
    for name in ["Dir", "Git"] {
        success(&run(&sandbox, &root, &["project", "archive", name])?)?;
    }
    fs::rename(&root, &moved)?;
    let unbind = |path| run(&sandbox, &moved, &["project", "unbind", path]);
    let error = failure(&unbind("../project")?, 7, "invalid")?;
    assert!(common::text(&error, "hint")?.contains("birka project list --all"));
    assert_eq!(
        success(&run(&sandbox, &moved, &["project", "list"])?)?,
        json!([])
    );
    let listing = success(&run(&sandbox, &moved, &["project", "list", "--all"])?)?;
    assert_eq!(listing.pointer("/1/bindings/0/path"), Some(&json!(".")));
    let git = success(&unbind("../project/.git:.")?)?;
    assert_eq!(git.get("path"), Some(&json!(".")));
    let dir = success(&unbind("../project")?)?;
    assert_eq!(dir.get("repo_key"), Some(&Value::Null));
    Ok(())
}

#[test]
fn an_unknown_project_name_is_escaped_only_for_a_human() -> TestResult {
    let sandbox = Sandbox::new()?;
    let name = "\x1b[31mRed";
    let human =
        sandbox.run(
            sandbox
                .command(&*BIRKA)
                .args(["--project", name, "project", "current"]),
        )?;
    assert_eq!(human.status.code(), Some(3));
    let stderr = String::from_utf8(human.stderr)?;
    assert!(!stderr.contains('\x1b'), "{stderr:?}");
    assert!(stderr.contains(r"\u{1b}[31mRed"), "{stderr:?}");
    let json = failure(
        &run(
            &sandbox,
            sandbox.root(),
            &["--project", name, "project", "current"],
        )?,
        3,
        "project_not_found",
    )?;
    assert!(common::text(&json, "message")?.contains(name));
    Ok(())
}
