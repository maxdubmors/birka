use birka_testkit::Sandbox;
use serde_json::json;

use crate::{ErrorCode, HistoryQuery, IssueChange, Store};

#[test]
fn a_malformed_event_only_fails_reads_that_reach_it() -> Result<(), Box<dyn std::error::Error>> {
    let sandbox = Sandbox::new()?;
    let here = sandbox.root().join("project");
    let there = sandbox.root().join("home");
    let mut store = Store::open(&sandbox.root().join("data"))?;
    store.init(&here, Some("Here"), "owner")?;
    let project = store.init(&there, Some("There"), "owner")?;
    let first = store.create(project.id, "writer", "First".into(), String::new())?;
    store.conn.execute(
        "INSERT INTO events (id, project_id, at, actor, payload)
         VALUES (?1, ?2, ?3, 'writer', 'malformed')",
        rusqlite::params![uuid::Uuid::now_v7(), project.id, first.created_at],
    )?;
    let cursor = store.conn.last_insert_rowid();
    let renamed = store.rename_project("There", "Renamed", "owner")?;
    store.create(project.id, "writer", "Second".into(), String::new())?;

    // The reverse scan finds the rename before reaching the damaged row.
    assert_eq!(store.rename_project("There", "Renamed", "owner")?, renamed);
    let sequences = |cwd, query| -> crate::Result<Vec<i64>> {
        Ok(store
            .history(cwd, None, query)?
            .iter()
            .map(|e| e.seq)
            .collect())
    };
    assert_eq!(sequences(&here, HistoryQuery::ProjectSince(0))?, [1]);
    assert_eq!(sequences(&there, HistoryQuery::Issue("1"))?, [3]);
    for query in [
        HistoryQuery::StoreSince(cursor),
        HistoryQuery::ProjectSince(cursor),
    ] {
        assert_eq!(sequences(&there, query)?, [cursor + 1, cursor + 2]);
    }
    assert!(
        store
            .history(&there, None, HistoryQuery::ProjectSince(cursor - 1))
            .is_err_and(|e| e.code == ErrorCode::Internal)
    );
    Ok(())
}

#[test]
fn resuming_a_feed_preserves_identity_across_projects_and_renames()
-> Result<(), Box<dyn std::error::Error>> {
    let sandbox = Sandbox::new()?;
    let first_dir = sandbox.root().join("project");
    let second_dir = sandbox.root().join("home");
    let mut store = Store::open(&sandbox.root().join("data"))?;
    let first = store.init(&first_dir, Some("First"), "owner")?;
    let issue = store.create(first.id, "writer", "First Issue".into(), "Draft".into())?;
    let initial = store.history(&first_dir, None, HistoryQuery::StoreSince(0))?;
    let [created, opened] = initial.as_slice() else {
        return Err("expected Project and Issue creation events".into());
    };
    assert_eq!(created.seq, 1);
    assert_eq!(
        serde_json::to_value(opened)?,
        json!({
            "seq": 2, "at": issue.created_at, "actor": "writer", "project": first.id,
            "issue": {"id": issue.id, "number": 1}, "kind": "issue_created",
            "title": "First Issue", "body": "Draft", "labels": []
        })
    );
    let cursor = opened.seq;

    let second = store.init(&second_dir, Some("Second"), "owner")?;
    let other = store.create(second.id, "writer", "Also number one".into(), String::new())?;
    store.rename_project("First", "Renamed", "owner")?;
    let target = store.issue_target(&second_dir, None, "Renamed#1")?;
    let body = "Done\r\n\t\u{1b}";
    let changed = store.change_issue(
        &target,
        "reviewer",
        IssueChange::Comment { body: body.into() },
    )?;
    let comment = changed.comments.first().ok_or("missing comment")?;
    store.unbind(&first_dir)?;
    store.bind("Second", &first_dir)?;

    let poll = |query| store.history(&first_dir, None, query);
    let tail = poll(HistoryQuery::StoreSince(cursor))?;
    let [new_project, other_issue, renamed, commented] = tail.as_slice() else {
        return Err("expected four events after the cursor".into());
    };
    assert_eq!(tail.iter().map(|e| e.seq).collect::<Vec<_>>(), [3, 4, 5, 6]);
    assert_eq!(new_project.project, second.id);
    assert_eq!(
        serde_json::to_value(&new_project.kind)?,
        json!({
            "kind": "project_created", "issue": null, "name": "Second"
        })
    );
    assert_eq!(
        serde_json::to_value(other_issue)?.get("issue"),
        Some(&json!({"id": other.id, "number": 1}))
    );
    assert_eq!(renamed.project, first.id);
    assert_eq!(
        serde_json::to_value(&renamed.kind)?,
        json!({
            "kind": "project_renamed", "issue": null, "old_name": "First", "name": "Renamed"
        })
    );
    assert_eq!(
        serde_json::to_value(commented)?,
        json!({
            "seq": 6, "at": comment.at, "actor": "reviewer", "project": first.id,
            "issue": {"id": issue.id, "number": 1}, "kind": "comment_added",
            "comment_id": comment.id, "body": body
        })
    );
    assert!(
        poll(HistoryQuery::ProjectSince(cursor))?
            .iter()
            .eq([new_project, other_issue])
    );
    let history = poll(HistoryQuery::Issue("Renamed#1"))?;
    assert!(history.iter().eq([opened, commented]));
    assert_eq!(
        store.history(
            &first_dir,
            Some("Renamed"),
            HistoryQuery::Issue(&issue.id.to_string())
        )?,
        history
    );
    assert_eq!(poll(HistoryQuery::StoreSince(cursor))?, tail);
    assert_eq!(poll(HistoryQuery::StoreSince(commented.seq))?, []);
    let replay = poll(HistoryQuery::StoreSince(0))?;
    assert!(replay.iter().eq(initial.iter().chain(&tail)));
    Ok(())
}
