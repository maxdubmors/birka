use std::path::Path;

use birka_testkit::Sandbox;
use serde_json::json;
use uuid::Uuid;

use super::edit_assignee;
use crate::{
    ActorName, AssigneeChange, ClaimTarget, CloseReason, ErrorCode, HistoryQuery, IssueChange,
    ListQuery, ParentChange, RelationEdit, Store,
};

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn frontier(
    store: &Store,
    cwd: &Path,
    project: Option<&str>,
    map: &str,
) -> crate::Result<Vec<Uuid>> {
    let issues = store.list(cwd, project, &ListQuery::frontier(map.parse()?))?;
    Ok(issues.into_iter().map(|i| i.fields.id).collect())
}

fn next(map: &str) -> crate::Result<ClaimTarget<'static>> {
    Ok(ClaimTarget::Next(map.parse()?))
}

#[test]
fn a_map_must_be_local_but_a_named_claim_can_select_another_project() -> TestResult {
    let sandbox = Sandbox::new()?;
    let cwd = sandbox.root().join("project");
    let mut store = Store::open(&sandbox.root().join("data"))?;
    store.init(&cwd, Some("Local"), "owner")?;
    let other = store.init(&sandbox.root().join("home"), Some("Other"), "owner")?;
    let map = store.create(other.id, "owner", "Map".into(), String::new())?;
    let child = store.create_with(
        other.id,
        "owner",
        "Child".into(),
        "Body".into(),
        &[],
        &RelationEdit {
            parent: ParentChange::Set("1".into()),
            ..RelationEdit::default()
        },
    )?;
    let blocked = store.create_with(
        other.id,
        "owner",
        "Blocked".into(),
        String::new(),
        &[],
        &RelationEdit {
            parent: ParentChange::Set("1".into()),
            add_blocked_by: vec!["2".into()],
            ..RelationEdit::default()
        },
    )?;
    let actor = "worker".into();
    for reference in ["Other#1", &map.id.to_string()] {
        assert_eq!(
            frontier(&store, &cwd, None, reference)
                .err()
                .map(|e| e.code),
            Some(ErrorCode::Invalid)
        );
        assert_eq!(
            store
                .claim(&cwd, None, next(reference)?, actor)
                .err()
                .map(|e| e.code),
            Some(ErrorCode::Invalid)
        );
        assert_eq!(
            frontier(&store, &cwd, Some("Other"), reference)?,
            [child.id]
        );
    }
    let claimed = store.claim(&cwd, Some("Other"), next("1")?, actor)?;
    assert_eq!(claimed.id, child.id);
    assert_eq!(claimed.body, "Body");
    assert_eq!(
        frontier(&store, &cwd, Some("Other"), "1")?,
        Vec::<Uuid>::new()
    );
    assert_eq!(
        store
            .claim(&cwd, Some("Other"), next("1")?, actor)
            .err()
            .map(|e| e.code),
        Some(ErrorCode::FrontierEmpty)
    );
    assert_eq!(
        store
            .claim(&cwd, None, ClaimTarget::Issue("Other#3"), actor)?
            .id,
        blocked.id
    );
    assert_eq!(
        store
            .claim(&cwd, None, next("1")?, actor)
            .err()
            .map(|e| e.code),
        Some(ErrorCode::NotFound)
    );
    Ok(())
}

#[test]
fn assignments_replay_with_the_recorded_time_and_actor() -> TestResult {
    let sandbox = Sandbox::new()?;
    let cwd = sandbox.root().join("project");
    let mut store = Store::open(&sandbox.root().join("data"))?;
    let project = store.init(&cwd, Some("Demo"), "owner")?;
    let original = store.create(project.id, "owner", "Gate".into(), String::new())?;
    let target = store.issue_target(&cwd, None, "1")?;
    let actor = ActorName {
        full: "lab/session-0123456789",
        prefix_len: Some(4),
    };
    let claimed = store.claim(&cwd, None, ClaimTarget::Issue("1"), actor)?;
    let at = claimed.claimed_at.as_deref().ok_or("missing Claim time")?;
    assert_eq!(claimed.updated_at, at);
    assert_eq!(claimed.assignee.as_deref(), Some("lab/session-0123456789"));
    assert_eq!(
        claimed.assignee_name().map(ActorName::short).as_deref(),
        Some("lab/23456789")
    );
    assert_eq!(claimed.revision, 1);
    let conflict = store
        .claim(&cwd, None, ClaimTarget::Issue("1"), actor)
        .err()
        .ok_or("repeated Claim succeeded")?;
    assert_eq!(conflict.code, ErrorCode::ClaimConflict);
    assert_eq!(
        json!(conflict.data),
        json!({"state":"open", "assignee":actor.full, "claimed_at":at})
    );
    assert_eq!(store.rebuild()?, 3);
    assert_eq!(store.read_issue(&target)?, claimed);

    for invalid in ["", "bad\nname"] {
        let error = store
            .change_issue(
                &target,
                actor,
                edit_assignee(AssigneeChange::Set(invalid.into())),
            )
            .err()
            .ok_or("invalid assignee accepted")?;
        assert_eq!(error.code, ErrorCode::Invalid);
        assert!(error.hint.is_some_and(|h| h.contains("--assignee")));
    }
    let assign = || edit_assignee(AssigneeChange::Set("human:Christopher".into()));
    let assigned = store.change_issue(&target, actor, assign())?;
    assert_eq!(
        assigned.assignee_name().map(ActorName::short).as_deref(),
        Some("human:Christopher")
    );
    assert_eq!(
        assigned.claimed_at.as_deref(),
        Some(assigned.updated_at.as_str())
    );
    assert_eq!(store.change_issue(&target, actor, assign())?, assigned);
    let clear = store.change_issue(&target, actor, edit_assignee(AssigneeChange::Clear))?;
    assert!(clear.assignee.is_none() && clear.claimed_at.is_none());
    let closed = store.change_issue(
        &target,
        actor,
        IssueChange::Close {
            reason: CloseReason::Completed,
            comment: None,
        },
    )?;
    let conflict = store
        .claim(&cwd, None, ClaimTarget::Issue("1"), actor)
        .err()
        .ok_or("closed Issue claimed")?;
    assert_eq!(conflict.code, ErrorCode::ClaimConflict);
    assert_eq!(
        json!(conflict.data),
        json!({"state":"closed", "assignee":null, "claimed_at":null})
    );

    let history = store.history(&cwd, None, HistoryQuery::Issue("1"))?;
    let [_, claim, set, release, _] = history.as_slice() else {
        return Err("unexpected assignment history".into());
    };
    for event in [claim, set, release] {
        assert_eq!(event.actor_name().short(), "lab/23456789");
        assert_eq!(event.actor, "lab/session-0123456789");
    }
    let reference = json!({"number":1, "id":original.id});
    assert_eq!(
        json!(claim.kind),
        json!({"kind":"issue_claimed", "issue":reference})
    );
    assert_eq!(claim.at, at);
    assert_eq!(
        json!(set.kind),
        json!({"kind":"assignee_changed", "issue":reference, "assignee":"human:Christopher"})
    );
    assert_eq!(Some(set.at.as_str()), assigned.claimed_at.as_deref());
    assert_eq!(
        json!(release.kind),
        json!({"kind":"assignee_changed", "issue":reference, "assignee":null})
    );
    assert_eq!(store.rebuild()?, 6);
    assert_eq!(store.read_issue(&target)?, closed);
    Ok(())
}

#[test]
fn claim_next_takes_the_frontier_in_position_order() -> TestResult {
    let sandbox = Sandbox::new()?;
    let cwd = sandbox.root().join("project");
    let mut store = Store::open(&sandbox.root().join("data"))?;
    let project = store.init(&cwd, Some("Demo"), "owner")?;
    store.create(project.id, "owner", "Map".into(), String::new())?;
    let under_map = RelationEdit {
        parent: ParentChange::Set("1".into()),
        ..RelationEdit::default()
    };
    let mut child = |title: &str| {
        store.create_with(
            project.id,
            "owner",
            title.into(),
            String::new(),
            &[],
            &under_map,
        )
    };
    let first = child("First")?.id;
    let second = child("Second")?.id;
    assert_eq!(frontier(&store, &cwd, None, "1")?, [first, second]);
    for expected in [first, second] {
        let claimed = store.claim(&cwd, None, next("1")?, "worker".into())?;
        assert_eq!(claimed.id, expected);
    }
    Ok(())
}
