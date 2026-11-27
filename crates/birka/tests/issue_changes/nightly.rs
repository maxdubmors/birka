use std::{env, os::unix::process::ExitStatusExt, path::Path};

use rusqlite::{Connection, config::DbConfig};
use rustix::process::{Signal, getpid, kill_process};
use serde_json::json;

use super::{TestResult, check_integrity, run, setup, success};

#[test]
fn interrupted_checkpoint_preserves_the_confirmed_edit() -> TestResult {
    if let Some(path) = env::var_os("BIRKA_CHECKPOINT_CHILD") {
        return checkpoint_until_reader(Path::new(&path));
    }
    let sandbox = setup()?;
    let path = sandbox.root().join("data/birka.db");
    let mut db = Connection::open(&path)?;
    // ADR 0014: closing the last reader must leave recovery to the next CLI process.
    db.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)?;
    db.query_row("SELECT count(*) FROM events", [], |_| Ok(()))?;
    success(&run(&sandbox, &["edit", "1", "--body", "Earlier"])?)?;
    let reader = db.transaction()?;
    let body: String = reader.query_row("SELECT body FROM issues", [], |r| r.get(0))?;
    assert_eq!(body, "Earlier");
    let confirmed = success(&run(&sandbox, &["edit", "1", "--body", "Confirmed"])?)?;
    let history = success(&run(&sandbox, &["history", "1"])?)?;

    let child = sandbox.run(
        sandbox
            .command(env::current_exe()?)
            .args([
                "--exact",
                "nightly::interrupted_checkpoint_preserves_the_confirmed_edit",
            ])
            .env("BIRKA_CHECKPOINT_CHILD", &path),
    )?;
    assert_eq!(child.status.signal(), Some(9), "{child:?}");
    drop(reader);
    drop(db);

    assert_eq!(success(&run(&sandbox, &["view", "1"])?)?, confirmed);
    check_integrity(&sandbox)?;
    assert_eq!(success(&run(&sandbox, &["history", "1"])?)?, history);
    assert_eq!(
        success(&run(&sandbox, &["store", "rebuild"])?)?,
        json!({"events_replayed":4})
    );
    assert_eq!(success(&run(&sandbox, &["view", "1"])?)?, confirmed);
    Ok(())
}

fn checkpoint_until_reader(path: &Path) -> TestResult {
    let mut db = Connection::open(path)?;
    let mode: String = db.pragma_query_one(None, "journal_mode")?;
    assert_eq!(mode, "wal");
    // ADR 0014: leave a partially checkpointed WAL. The reader keeps the
    // latest confirmed edit out of the main database.
    let (frames, copied): (i64, i64) =
        db.query_row("PRAGMA wal_checkpoint(PASSIVE)", [], |row| {
            Ok((row.get(1)?, row.get(2)?))
        })?;
    assert!(
        copied > 0 && copied < frames,
        "checkpoint copied {copied} of {frames} frames"
    );
    db.busy_handler(Some(|_| {
        let _ = kill_process(getpid(), Signal::KILL);
        false
    }))?;
    db.query_row("PRAGMA wal_checkpoint(FULL)", [], |_| Ok(()))?;
    Err("checkpoint returned before SIGKILL".into())
}

#[test]
fn tmpfs_enospc_rolls_back_an_edit() -> TestResult {
    use std::fs;

    use super::{Sandbox, command, failure};

    let mount = env::var_os("BIRKA_TEST_TMPFS").ok_or("run bash scripts/test-tmpfs.sh on Linux")?;
    let data = tempfile::tempdir_in(mount)?;
    let sandbox = Sandbox::new()?;
    let invoke =
        |args: &[&str]| sandbox.run(command(&sandbox, args).env("BIRKA_DATA_DIR", data.path()));
    success(&invoke(&["init", "Demo"])?)?;
    let before = success(&invoke(&[
        "create",
        "--title",
        "Original",
        "--body",
        "Confirmed",
    ])?)?;
    let history = success(&invoke(&["history", "1"])?)?;
    // Only the Store lives on the private 4 MiB tmpfs. Input and captured
    // output must still work when SQLite runs out of space.
    fs::write(
        sandbox.root().join("project/large.md"),
        vec![b'x'; 8 * 1024 * 1024],
    )?;
    let output = invoke(&["edit", "1", "--title", "Lost", "--body-file", "large.md"])?;
    let error = failure(&output, 1, "internal")?;
    assert_eq!(
        error.pointer("/data/detail"),
        Some(&json!("database or disk is full"))
    );
    assert_eq!(success(&invoke(&["view", "1"])?)?, before);
    assert_eq!(success(&invoke(&["history", "1"])?)?, history);
    assert_eq!(
        success(&invoke(&["store", "rebuild"])?)?,
        json!({"events_replayed":2})
    );
    assert_eq!(success(&invoke(&["view", "1"])?)?, before);
    success(&invoke(&["edit", "1", "--body", "Recovered"])?)?;
    let db = Connection::open(data.path().join("birka.db"))?;
    let integrity: String = db.pragma_query_one(None, "integrity_check")?;
    assert_eq!(integrity, "ok");
    Ok(())
}
