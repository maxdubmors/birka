use super::Store;
use rusqlite::Connection;

type TestResult = Result<(), Box<dyn std::error::Error>>;

#[test]
fn upgrading_v3_keeps_its_issues_and_backs_up_the_original_journal() -> TestResult {
    let dir = tempfile::tempdir()?;
    // VACUUM INTO from v3 after init Archive, create, claim and project unbind.
    std::fs::write(
        dir.path().join("birka.db"),
        include_bytes!("../../tests/fixtures/store-v3.db"),
    )?;
    let mut store = Store::open(dir.path())?;
    assert_eq!(store.info()?.user_version, 4);
    let index: i64 = store.conn.query_row(
        "SELECT count(*) FROM sqlite_schema WHERE type = 'index' AND name = 'session_signatures'",
        [],
        |r| r.get(0),
    )?;
    assert_eq!(index, 1);
    let issue = store.view(dir.path(), None, "Archive#1")?;
    assert_eq!(issue.title, "Kept across migration");
    assert_eq!(issue.assignee.as_deref(), Some("fixture-author"));

    let mut backups = std::fs::read_dir(dir.path().join("backups"))?;
    let backup = backups.next().ok_or("missing backup")??.path();
    assert!(backups.next().is_none());
    let original = Connection::open(&backup)?;
    assert_eq!(original.pragma_query_one::<u32>(None, "user_version")?, 3);
    assert_eq!(
        original.query_row("SELECT count(*) FROM events", [], |r| r.get::<_, i64>(0))?,
        3
    );

    // The v3 journal replays into a fresh Store unchanged.
    let fresh = tempfile::tempdir()?;
    let mut replica = Store::open(fresh.path())?;
    replica.conn.execute(
        "ATTACH ?1 AS v3",
        [backup.to_str().ok_or("non-UTF-8 test path")?],
    )?;
    replica.conn.execute(
        "INSERT INTO main.events(seq,id,project_id,at,actor,actor_prefix_len,payload,issue_id)
         SELECT seq,id,project_id,at,actor,actor_prefix_len,payload,issue_id FROM v3.events",
        [],
    )?;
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
