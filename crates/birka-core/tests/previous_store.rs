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
    // A second open finds schema 2 and neither migrates nor backs up again.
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
