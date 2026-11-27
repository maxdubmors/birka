use birka_testkit::Sandbox;
use serde_json::json;

use crate::{HistoryQuery, IssueChange, Store};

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
