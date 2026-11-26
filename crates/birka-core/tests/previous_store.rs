use std::{error::Error, fs, os::unix::ffi::OsStrExt, path::Path};

use birka_core::{ErrorCode, Store};
use birka_testkit::Sandbox;
use rusqlite::{Connection, params};
use uuid::Uuid;

#[test]
fn migrating_an_old_directory_binding_uses_the_configured_repository_key()
-> Result<(), Box<dyn Error>> {
    use birka_core::config::{Config, DirectorySource};
    let sandbox = Sandbox::new()?;
    let data = sandbox.root().join("data");
    let checkout = sandbox.root().join("project").canonicalize()?;
    let other = sandbox.root().join("home");
    let config_dir = sandbox.root().join("config");
    fs::write(
        config_dir.join("config.toml"),
        "[[root]]\nmarker='.root'\nrepo='shared'\n",
    )?;
    for dir in [&checkout, &other] {
        fs::write(dir.join(".root"), "")?;
        fs::create_dir(dir.join("service"))?;
    }
    let id = Uuid::now_v7();
    let old = Connection::open(data.join("birka.db"))?;
    old.execute_batch(include_str!("fixtures/schema_v1.sql"))?;
    old.execute(
        "INSERT INTO projects (id, name) VALUES (?1, 'Existing')",
        [id],
    )?;
    old.execute(
        "INSERT INTO bindings (path, project_id) VALUES (?1, ?2)",
        params![checkout.join("service").as_os_str().as_bytes(), id],
    )?;
    drop(old);
    let config = Config::read(&config_dir, DirectorySource::Env);
    let store = Store::open_with_roots(&data, config.root)?;
    assert_eq!(store.project(&other.join("service"), None)?, id);
    Ok(())
}

#[test]
fn existing_issues_keep_their_content_and_start_at_revision_one() -> Result<(), Box<dyn Error>> {
    let sandbox = Sandbox::new()?;
    let dir = sandbox.root().join("data");
    let project = Uuid::now_v7();
    let id = Uuid::now_v7();
    let at = "2025-04-01T12:00:00.123Z";
    let db = Connection::open(dir.join("birka.db"))?;
    db.execute_batch(include_str!("fixtures/schema_v2.sql"))?;
    db.pragma_update(None, "user_version", 2)?;
    db.execute("INSERT INTO projects VALUES (?1, 'Demo')", [project])?;
    db.execute(
        "INSERT INTO issues VALUES (?1, ?2, 7, 'First', 'Draft', 'alice', ?3)",
        params![id, project, at],
    )?;
    for event in [
        serde_json::json!({"kind":"project_created", "name":"Demo"}),
        serde_json::json!({"kind":"issue_created", "id":id, "number":7, "title":"First", "body":"Draft"}),
    ] {
        db.execute(
            "INSERT INTO events (id, project_id, at, actor, payload) VALUES (?1, ?2, ?3, 'alice', ?4)",
            params![Uuid::now_v7(), project, at, event.to_string()],
        )?;
    }
    drop(db);
    let mut store = Store::open(&dir)?;
    let cwd = sandbox.root();
    let issue = store.view(cwd, None, "Demo#7")?;
    assert_eq!((issue.id, issue.number, issue.revision), (id, 7, 1));
    assert_eq!(
        (&*issue.title, &*issue.body, &*issue.author),
        ("First", "Draft", "alice")
    );
    assert_eq!((&*issue.updated_at, &*issue.created_at), (at, at));
    assert_eq!(issue.state, "open");
    assert!(issue.close_reason.is_none() && issue.closed_at.is_none() && issue.comments.is_empty());
    assert_eq!(store.rebuild()?, 2);
    assert_eq!(store.view(cwd, None, "Demo#7")?, issue);
    Ok(())
}

#[test]
fn an_existing_absolute_checkout_binding_is_shared_with_other_worktrees()
-> Result<(), Box<dyn Error>> {
    let sandbox = Sandbox::new()?;
    let data = sandbox.root().join("data");
    let main = sandbox.root().join("project").canonicalize()?;
    let linked = sandbox.root().join("home");
    let gone = sandbox.root().join("gone");
    sandbox.git(&main, &["init", "-q"])?;
    fs::create_dir_all(main.join(".git/worktrees/home"))?;
    fs::copy(
        main.join(".git/HEAD"),
        main.join(".git/worktrees/home/HEAD"),
    )?;
    fs::write(
        linked.join(".git"),
        b"gitdir: ../project/.git/worktrees/home\n",
    )?;
    fs::write(main.join(".git/worktrees/home/commondir"), b"../..\n")?;

    // The walking skeleton only stored realpath(cwd), even for a Git checkout.
    let project = Uuid::now_v7();
    {
        let old = Connection::open(data.join("birka.db"))?;
        old.execute_batch(include_str!("fixtures/schema_v1.sql"))?;
        old.execute(
            "INSERT INTO projects (id, name) VALUES (?1, 'Existing')",
            [project],
        )?;
        old.execute(
            "INSERT INTO bindings (path, project_id) VALUES (?1, ?2)",
            params![main.as_os_str().as_bytes(), project],
        )?;
        // An unreadable checkout cannot be re-keyed and keeps its directory.
        old.execute(
            "INSERT INTO projects (id, name) VALUES (?1, 'Gone')",
            [Uuid::now_v7()],
        )?;
        old.execute(
            "INSERT INTO bindings (path, project_id) SELECT ?1, id FROM projects WHERE name = 'Gone'",
            [gone.as_os_str().as_bytes()],
        )?;
    }
    let mut store = Store::open(&data)?;
    let listed = serde_json::to_value(store.projects_with_bindings()?)?;
    assert_eq!(
        listed.pointer("/1/bindings"),
        Some(&serde_json::json!([{"repo_key": null, "path": gone}]))
    );
    let backups = fs::read_dir(data.join("backups"))?.collect::<Result<Vec<_>, _>>()?;
    assert_eq!(backups.len(), 1);
    // A second open finds the current schema and does not back up again.
    Store::open(&data)?;
    assert_eq!(fs::read_dir(data.join("backups"))?.count(), 1);
    assert_eq!(store.project(&linked, None)?, project);
    assert!(store.init(&linked, Some("Duplicate"), "actor").is_err());
    store.unbind(&linked)?;
    assert!(store.project(&main, None).is_err());
    assert_eq!(store.project(Path::new("."), Some("Existing"))?, project);
    Ok(())
}

#[test]
fn conflicting_legacy_worktrees_keep_both_projects_for_an_explicit_bind()
-> Result<(), Box<dyn Error>> {
    let sandbox = Sandbox::new()?;
    let data = sandbox.root().join("data");
    let main = sandbox.root().join("project").canonicalize()?;
    let linked = sandbox.root().join("home").canonicalize()?;
    sandbox.git(&main, &["init", "-q"])?;
    fs::write(linked.join(".git"), "gitdir: ../project/.git\n")?;
    let old = Connection::open(data.join("birka.db"))?;
    old.execute_batch(include_str!("fixtures/schema_v1.sql"))?;
    for (path, name) in [(&main, "A"), (&linked, "B")] {
        let id = Uuid::now_v7();
        old.execute(
            "INSERT INTO projects (id, name) VALUES (?1, ?2)",
            params![id, name],
        )?;
        old.execute(
            "INSERT INTO bindings (path, project_id) VALUES (?1, ?2)",
            params![path.as_os_str().as_bytes(), id],
        )?;
    }
    drop(old);
    let mut store = Store::open(&data)?;
    assert_eq!(
        store.project(&main, None).err().map(|e| e.code),
        Some(ErrorCode::ProjectNotFound)
    );
    let before = store.projects_with_bindings()?;
    assert_eq!(before.len(), 2);
    assert!(before.iter().all(|p| p.bindings.len() == 1));
    let chosen = store.bind("B", &linked)?;
    assert_eq!(store.project(&main, None)?, chosen.id);
    Ok(())
}
