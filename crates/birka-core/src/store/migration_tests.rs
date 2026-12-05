use super::Store;
use rusqlite::Connection;

type TestResult = Result<(), Box<dyn std::error::Error>>;

#[test]
fn actor_lookup_reports_an_unreadable_database_format() -> TestResult {
    let dir = tempfile::tempdir()?;
    std::fs::write(dir.path().join("birka.db"), b"Not a SQLite database")?;
    // A corrupt main file with a leftover WAL must report its format error.
    std::fs::write(dir.path().join("birka.db-wal"), b"unreadable journal")?;
    let error = Store::with_actor_reader(dir.path(), rusqlite::version_number(), Store::info)
        .err()
        .ok_or("treated a corrupt Store as absent")?;
    assert_eq!(error.code, crate::ErrorCode::Internal);
    Ok(())
}

#[test]
fn a_closed_store_copy_refuses_outstanding_journals() -> TestResult {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("birka.db");
    let mut store = Store::open(dir.path())?;
    store.init(dir.path(), Some("Active"), "owner")?;
    let check = || -> TestResult {
        let error = super::filesystem::copy_closed_store(&path)
            .err()
            .ok_or("copied only the main file of an active Store")?;
        assert_eq!(error.code, crate::ErrorCode::Busy);
        assert!(error.hint.is_some_and(|hint| hint.contains("journal")));
        Ok(())
    };
    check()?;
    drop(store);
    // ADR 0002 normally uses WAL. A rollback journal also carries recovery state.
    let mut conn = Connection::open(&path)?;
    conn.pragma_update(None, "journal_mode", "DELETE")?;
    let tx = conn.transaction()?;
    tx.pragma_update(None, "user_version", 42)?;
    check()?;
    tx.rollback()?;
    Ok(())
}

#[test]
fn v4_gains_indexed_session_and_manual_assignment_history() -> TestResult {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("birka.db");
    // Produced by 97737e4: a named Codex session in Archive, assigned and removed by a manager in Manual.
    std::fs::write(&path, include_bytes!("../../tests/fixtures/store-v4.db"))?;
    let session = "codex:thread-0123456789";
    let config = crate::config::Config::read(dir.path(), crate::config::DirectorySource::Env);
    let mut actor = config.actor.resolve(Some(session))?;
    let info = Store::with_actor_reader(dir.path(), rusqlite::version_number(), |reader| {
        reader.describe_actors(&mut actor)?;
        reader.info()
    })?
    .ok_or("lost v4 names")?;
    assert_eq!(
        actor.selected.name().human(),
        "Parser review (codex:23456789)"
    );
    assert_eq!(info.user_version, 4);
    let mut store = Store::open(dir.path())?;
    assert_eq!(store.info()?.user_version, 5);
    let backup = std::fs::read_dir(dir.path().join("backups"))?
        .next()
        .ok_or("missing v4 backup")??
        .path();
    assert_eq!(
        Connection::open(&backup)?.pragma_query_one::<u32>(None, "user_version")?,
        4
    );
    let indexes: usize = store.conn.query_row("SELECT count(*) FROM sqlite_schema WHERE type='index' AND name IN ('session_signatures','event_assignments')", [], |r| r.get(0))?;
    assert_eq!(indexes, 2);
    let manual = store.project(dir.path(), Some("Manual"))?;
    let assignments = store
        .conn
        .prepare(
            "SELECT seq, assigned_actor FROM events WHERE assigned_actor IS NOT NULL ORDER BY seq",
        )?
        .query_map([], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    assert_eq!(assignments, [(6, session.to_owned())]);
    assert!(crate::event::project_has_actor(
        &store.conn,
        manual,
        session
    )?);
    let before = store.history(dir.path(), None, crate::HistoryQuery::StoreSince(0))?;
    let fresh = tempfile::tempdir()?;
    let mut replica = Store::open(fresh.path())?;
    replica.conn.execute(
        "ATTACH ?1 AS original",
        [backup.to_str().ok_or("non-UTF-8 test path")?],
    )?;
    replica.conn.execute(
        "INSERT INTO main.events(seq,id,project_id,at,actor,actor_prefix_len,payload,issue_id)
         SELECT seq,id,project_id,at,actor,actor_prefix_len,payload,issue_id FROM original.events",
        [],
    )?;
    assert_eq!(replica.rebuild()?, 7);
    assert_eq!(
        replica.history(fresh.path(), None, crate::HistoryQuery::StoreSince(0))?,
        before
    );
    for project in ["Archive", "Manual"] {
        assert_eq!(
            store.view(dir.path(), Some(project), "1")?,
            replica.view(fresh.path(), Some(project), "1")?
        );
    }
    for db in [&store, &replica] {
        let mut actor = config.actor.resolve(Some(session))?;
        db.describe_actors(&mut actor)?;
        assert_eq!(
            actor.selected.name().human(),
            "Parser review (codex:23456789)"
        );
    }
    assert_eq!(store.rebuild()?, 7);
    assert_eq!(
        store.history(dir.path(), None, crate::HistoryQuery::StoreSince(0))?,
        before
    );
    assert_eq!(store.view(dir.path(), Some("Manual"), "1")?.assignee, None);
    assert!(
        store
            .conn
            .execute(
                "UPDATE events SET assigned_actor = NULL WHERE assigned_actor IS NOT NULL",
                []
            )
            .is_err()
    );
    Ok(())
}

#[test]
fn upgrading_v3_keeps_its_issues_and_backs_up_the_original_journal() -> TestResult {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("birka.db");
    // VACUUM INTO from v3 after init Archive, create, claim and project unbind.
    assert!(
        Store::with_actor_reader(dir.path(), rusqlite::version_number(), Store::info)?.is_none()
    );
    assert!(!path.exists());
    std::fs::write(&path, include_bytes!("../../tests/fixtures/store-v3.db"))?;
    assert_eq!(
        Store::with_actor_reader(dir.path(), 3_051_002, Store::info)
            .err()
            .ok_or("old SQLite read the Store")?
            .code,
        crate::ErrorCode::SqliteUnsupported
    );
    assert_eq!(
        Store::with_actor_reader(dir.path(), rusqlite::version_number(), Store::info)?
            .ok_or("lost the original Store")?
            .user_version,
        3
    );
    assert!(!dir.path().join("backups").exists());
    let mut store = Store::open(dir.path())?;
    assert!(
        Store::with_actor_reader(dir.path(), rusqlite::version_number(), Store::info)?.is_some()
    );
    let issue = store.view(dir.path(), None, "Archive#1")?;
    assert_eq!(issue.title, "Kept across migration");
    assert_eq!(issue.assignee.as_deref(), Some("fixture-author"));
    let claimant: Option<String> =
        store
            .conn
            .query_row("SELECT assigned_actor FROM events WHERE seq=3", [], |row| {
                row.get(0)
            })?;
    assert_eq!(claimant.as_deref(), Some("fixture-author"));
    assert_eq!(store.info()?.user_version, 5);
    let mut backups = std::fs::read_dir(dir.path().join("backups"))?;
    let backup = backups.next().ok_or("missing backup")??.path();
    assert!(backups.next().is_none());
    let original = Connection::open(&backup)?;
    assert_eq!(original.pragma_query_one::<u32>(None, "user_version")?, 3);
    assert_eq!(
        original.query_row("SELECT count(*) FROM events", [], |r| r.get::<_, i64>(0))?,
        3
    );

    let fresh = tempfile::tempdir()?;
    let mut replica = Store::open(fresh.path())?;
    replica.conn.execute(
        "ATTACH ?1 AS v3",
        [backup.to_str().ok_or("non-UTF-8 test path")?],
    )?;
    replica
        .conn
        .execute("INSERT INTO main.events(seq,id,project_id,at,actor,actor_prefix_len,payload,issue_id)
                  SELECT seq,id,project_id,at,actor,actor_prefix_len,payload,issue_id FROM v3.events", [])?;
    assert_eq!(replica.rebuild()?, 3);
    assert_eq!(replica.view(fresh.path(), None, "Archive#1")?, issue);
    assert_eq!(
        store.history(dir.path(), None, crate::HistoryQuery::StoreSince(0))?,
        replica.history(fresh.path(), None, crate::HistoryQuery::StoreSince(0))?
    );
    assert_eq!(store.rebuild()?, 3);
    assert_eq!(store.view(dir.path(), None, "Archive#1")?, issue);
    Ok(())
}

#[test]
fn a_closed_read_only_wal_preserves_names_and_checks_the_schema() -> TestResult {
    use std::{fs, os::unix::fs::PermissionsExt};
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("birka.db");
    fs::write(&path, include_bytes!("../../tests/fixtures/store-v4.db"))?;
    for version in [3_u32, 4, 999] {
        let conn = Connection::open(&path)?;
        // ADR 0002: Stores use WAL. Closing the last writable connection removes its sidecars.
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "user_version", version)?;
        drop(conn);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o444))?;
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o555))?;
        let mut actor =
            crate::config::Config::read(dir.path(), crate::config::DirectorySource::Env)
                .actor
                .resolve(Some("codex:thread-0123456789"))?;
        let result = Store::with_actor_reader(dir.path(), rusqlite::version_number(), |reader| {
            reader.describe_actors(&mut actor)
        });
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700))?;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
        match version {
            3 => {
                result?.ok_or("lost signed session prefixes in v3")?;
                assert_eq!(actor.selected.name().human(), "codex:23456789");
            }
            4 => {
                result?.ok_or("lost names in a closed read-only WAL")?;
                assert_eq!(
                    actor.selected.name().human(),
                    "Parser review (codex:23456789)"
                );
            }
            _ => assert_eq!(
                result.err().ok_or("accepted future schema")?.code,
                crate::ErrorCode::Invalid
            ),
        }
    }
    assert!(!dir.path().join("backups").exists());
    Ok(())
}
