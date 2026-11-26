use std::{error::Error, fs, os::unix::ffi::OsStrExt, path::Path};

use birka_core::{ErrorCode, Store};
use birka_testkit::Sandbox;
use rusqlite::{Connection, params};
use uuid::Uuid;

#[test]
fn an_existing_absolute_checkout_binding_is_shared_with_other_worktrees()
-> Result<(), Box<dyn Error>> {
    let sandbox = Sandbox::new()?;
    let data = sandbox.root().join("data");
    let main = sandbox.root().join("project").canonicalize()?;
    let linked = sandbox.root().join("home");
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
        old.execute_batch(include_str!("../src/schema.sql"))?;
        old.execute(
            "INSERT INTO projects (id, name) VALUES (?1, 'Existing')",
            [project],
        )?;
        old.execute(
            "INSERT INTO bindings (path, project_id) VALUES (?1, ?2)",
            params![main.as_os_str().as_bytes(), project],
        )?;
    }
    let offline = sandbox.root().join("disconnected");
    fs::rename(&main, &offline)?;
    assert_eq!(Store::open(&data)?.projects_with_bindings()?.len(), 1);
    fs::rename(&offline, &main)?;
    let mut store = Store::open(&data)?;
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
    old.execute_batch(include_str!("../src/schema.sql"))?;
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
