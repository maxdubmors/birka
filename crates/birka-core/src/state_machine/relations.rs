use std::error::Error;

use birka_testkit::Sandbox;
use rusqlite::params;
use uuid::Uuid;

use super::edit_relations;
use crate::{
    CloseReason, ErrorCode, Issue, IssueChange, IssueEdit, LabelChanges, MoveTo, ParentChange,
    RelationEdit, Store,
    event::{Event, IssueEdited},
};

type TestResult = Result<(), Box<dyn Error>>;

fn linked(parent: Option<&str>, blocked_by: &[String]) -> RelationEdit {
    RelationEdit {
        parent: parent.map_or(ParentChange::Keep, |p| ParentChange::Set(p.into())),
        add_blocked_by: blocked_by.to_vec(),
        ..RelationEdit::default()
    }
}

fn child_numbers(issue: &Issue) -> Vec<i64> {
    issue.children.iter().map(|c| c.issue.number).collect()
}

// Feed persisted events to the public rebuild operation, including timestamps
// distinct from the originals without waiting for the wall clock to advance.
fn append_event(store: &Store, project: Uuid, at: &str, event: &Event) -> TestResult {
    store.conn.execute(
        "INSERT INTO events(id, project_id, at, actor, payload, issue_id) VALUES (?1, ?2, ?3, 'actor', ?4, ?5)",
        params![Uuid::now_v7(), project, at, serde_json::to_string(event)?, event.issue_id()],
    )?;
    Ok(())
}

#[test]
fn replay_uses_the_time_of_each_blocker_change() -> TestResult {
    let sandbox = Sandbox::new()?;
    let cwd = sandbox.root().join("project");
    let mut store = Store::open(&sandbox.root().join("data"))?;
    let project = store.init(&cwd, Some("Demo"), "actor")?.id;
    let id = store
        .create(project, "actor", "Waiting".into(), String::new())?
        .id;
    let blocker = store
        .create(project, "actor", "Gate".into(), String::new())?
        .id;
    for (event, at, count) in [
        (
            Event::BlockerAdded { id, blocker },
            "2026-01-01T00:00:00.000Z",
            1,
        ),
        (
            Event::BlockerRemoved { id, blocker },
            "2026-01-02T00:00:00.000Z",
            0,
        ),
    ] {
        append_event(&store, project, at, &event)?;
        store.rebuild()?;
        let issue = store.view(&cwd, None, "1")?;
        assert_eq!(issue.updated_at, at);
        assert_eq!(issue.open_blockers, count);
    }
    Ok(())
}

#[test]
fn invalid_relation_events_roll_back_rebuild() -> TestResult {
    let cases: [fn(Uuid, Uuid, Uuid) -> Event; 6] = [
        |root, child, _| Event::ParentChanged {
            id: root,
            parent: Some(child),
        },
        |root, child, _| Event::BlockerAdded {
            id: root,
            blocker: child,
        },
        |root, _, foreign| Event::ParentChanged {
            id: root,
            parent: Some(foreign),
        },
        |root, _, foreign| Event::BlockerAdded {
            id: root,
            blocker: foreign,
        },
        |root, child, _| Event::IssueMoved {
            id: root,
            parent: child,
            position: 1,
        },
        |root, child, _| Event::IssueMoved {
            id: child,
            parent: root,
            position: 2,
        },
    ];
    for make_event in cases {
        let sandbox = Sandbox::new()?;
        let cwd = sandbox.root().join("project");
        let mut store = Store::open(&sandbox.root().join("data"))?;
        let project = store.init(&cwd, Some("Demo"), "actor")?.id;
        let other = store
            .init(&sandbox.root().join("home"), Some("Other"), "actor")?
            .id;
        let foreign = store
            .create(other, "actor", "Other".into(), String::new())?
            .id;
        let root = store
            .create(project, "actor", "Map".into(), String::new())?
            .id;
        let child = store
            .create_with(
                project,
                "actor",
                "Child".into(),
                String::new(),
                &[],
                &linked(Some("1"), &["1".into()]),
            )?
            .id;
        let event = make_event(root, child, foreign);
        let before = store.issues(project)?;
        // A partial rebuild would expose this edit, even if the invalid event wrote nothing.
        append_event(
            &store,
            project,
            "2026-01-02T00:00:00.000Z",
            &Event::IssueEdited {
                id: root,
                edit: IssueEdited {
                    title: Some("Partial rebuild".into()),
                    body: None,
                    labels: LabelChanges::default(),
                },
            },
        )?;
        append_event(&store, project, "2026-01-03T00:00:00.000Z", &event)?;
        assert_eq!(
            store.rebuild().err().map(|e| e.code),
            Some(ErrorCode::Invalid),
            "{event:?}"
        );
        assert_eq!(store.issues(project)?, before);
    }
    Ok(())
}

#[test]
fn moves_and_reparenting_preserve_sibling_order_across_replay() -> TestResult {
    let sandbox = Sandbox::new()?;
    let cwd = sandbox.root().join("project");
    let mut store = Store::open(&sandbox.root().join("data"))?;
    let project = store.init(&cwd, Some("Demo"), "actor")?.id;
    let root = store.create(project, "actor", "Map".into(), String::new())?;
    for title in ["A", "B", "C", "D"] {
        store.create_with(
            project,
            "actor",
            title.into(),
            String::new(),
            &[],
            &linked(Some("1"), &[]),
        )?;
    }
    let target = store.issue_target(&cwd, None, "2")?;
    for (to, expected, position) in [
        (MoveTo::Before("5".into()), [3, 4, 2, 5], 3),
        (MoveTo::After("5".into()), [3, 4, 5, 2], 4),
        (MoveTo::Before("4".into()), [3, 2, 4, 5], 2),
        (MoveTo::After("4".into()), [3, 4, 2, 5], 3),
        (MoveTo::First, [2, 3, 4, 5], 1),
        (MoveTo::Last, [3, 4, 5, 2], 4),
        (MoveTo::After("3".into()), [3, 2, 4, 5], 2),
    ] {
        let change = IssueChange::Move(to);
        let moved = store.change_issue(&target, "actor", change.clone())?;
        assert_eq!(moved.position, Some(position));
        assert_eq!(moved.parent.as_ref().map(|p| p.id), Some(root.id));
        assert_eq!(moved.revision, 1);
        assert_eq!(store.change_issue(&target, "actor", change)?, moved);
        assert_eq!(child_numbers(&store.view(&cwd, None, "1")?), expected);
    }
    let set_parent = |parent| {
        edit_relations(RelationEdit {
            parent,
            ..RelationEdit::default()
        })
    };
    let d = store.issue_target(&cwd, None, "5")?;
    store.change_issue(&d, "actor", set_parent(ParentChange::Set("3".into())))?;
    let reparent = set_parent(ParentChange::Set("Demo#3".into()));
    let child = store.change_issue(&target, "actor", reparent.clone())?;
    assert_eq!(child.position, Some(2));
    assert_eq!(child.parent.as_ref().map(|p| p.number), Some(3));
    assert_eq!(store.change_issue(&target, "actor", reparent)?, child);
    assert_eq!(child_numbers(&store.view(&cwd, None, "3")?), [5, 2]);
    let detached = store.change_issue(&d, "actor", set_parent(ParentChange::Clear))?;
    assert!(detached.parent.is_none() && detached.position.is_none());
    assert_eq!(store.read_issue(&target)?.position, Some(1));
    assert_eq!(store.rebuild()?, 20);
    assert_eq!(child_numbers(&store.view(&cwd, None, "1")?), [3, 4]);
    assert_eq!(child_numbers(&store.view(&cwd, None, "3")?), [2]);
    assert_eq!(store.read_issue(&d)?, detached);
    Ok(())
}

#[test]
fn failed_relations_roll_back_content_parent_blockers_and_number_allocation() -> TestResult {
    let sandbox = Sandbox::new()?;
    let cwd = sandbox.root().join("project");
    let mut store = Store::open(&sandbox.root().join("data"))?;
    let project = store.init(&cwd, Some("Demo"), "actor")?.id;
    let other = store
        .init(&sandbox.root().join("home"), Some("Other"), "actor")?
        .id;
    let foreign = store.create(other, "actor", "Other Issue".into(), String::new())?;
    store.create(project, "actor", "Map".into(), String::new())?;
    store.create_with(
        project,
        "actor",
        "Child".into(),
        String::new(),
        &[],
        &linked(Some("1"), &["1".into()]),
    )?;
    let target = store.issue_target(&cwd, None, "2")?;
    let root = store.issue_target(&cwd, None, "1")?;
    let before = store.issues(project)?;
    let foreign_id = foreign.id.to_string();
    for (reference, code) in [
        ("Other#1", ErrorCode::Invalid),
        (foreign_id.as_str(), ErrorCode::Invalid),
        ("3", ErrorCode::Invalid), // The pending create cannot block itself.
        ("10", ErrorCode::NotFound),
    ] {
        let result = store.create_with(
            project,
            "actor",
            "Rejected".into(),
            String::new(),
            &[],
            &linked(Some("1"), &[reference.into()]),
        );
        assert_eq!(result.err().map(|e| e.code), Some(code));
    }
    for (target, parent, add, remove) in [
        (&root, ParentChange::Set("2".into()), None, None),
        (&root, ParentChange::Keep, Some("2"), None),
        (&target, ParentChange::Set(foreign_id), None, None),
        (&target, ParentChange::Clear, Some("2"), Some("1")),
        (&target, ParentChange::Keep, Some("dEmO#1"), Some("1")),
    ] {
        let relations = RelationEdit {
            parent,
            add_blocked_by: add.into_iter().map(str::to_owned).collect(),
            remove_blocked_by: remove.into_iter().map(str::to_owned).collect(),
            ..RelationEdit::default()
        };
        let change = IssueChange::Edit(Box::new(IssueEdit {
            title: Some("Lost".into()),
            if_revision: Some(1),
            relations,
            ..IssueEdit::default()
        }));
        assert_eq!(
            store
                .change_issue(target, "actor", change)
                .err()
                .map(|e| e.code),
            Some(ErrorCode::Invalid)
        );
    }
    for (target, to) in [
        (&root, MoveTo::First),
        (&target, MoveTo::Before("2".into())),
        (&target, MoveTo::After("1".into())),
        (&target, MoveTo::Before("Other#1".into())),
    ] {
        assert_eq!(
            store
                .change_issue(target, "actor", IssueChange::Move(to))
                .err()
                .map(|e| e.code),
            Some(ErrorCode::Invalid)
        );
    }
    assert_eq!(store.issues(project)?, before);
    assert_eq!(store.rebuild()?, 7);
    assert_eq!(store.issues(project)?, before);
    assert_eq!(
        store
            .create(project, "actor", "Next".into(), String::new())?
            .number,
        3
    );

    Ok(())
}

#[test]
fn blocker_counts_follow_direct_blockers_through_close_reopen_and_removal() -> TestResult {
    let sandbox = Sandbox::new()?;
    let cwd = sandbox.root().join("project");
    let mut store = Store::open(&sandbox.root().join("data"))?;
    let project = store.init(&cwd, Some("Demo"), "actor")?.id;
    let map = store.create(project, "actor", "Map".into(), String::new())?;
    let gate = store.create_with(
        project,
        "actor",
        "Gate".into(),
        String::new(),
        &[],
        &linked(None, &["1".into()]),
    )?;
    let child = store.create_with(
        project,
        "actor",
        "Child".into(),
        String::new(),
        &[],
        &linked(
            Some(&map.id.to_string()),
            &["demo#1".into(), "2".into(), map.id.to_string()],
        ),
    )?;
    let target = store.issue_target(&cwd, None, "3")?;
    let root = store.issue_target(&cwd, None, "1")?;
    let edges = |i: &Issue| {
        i.blocked_by
            .iter()
            .map(|b| (b.issue.id, b.issue.number, b.state.clone()))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        edges(&child),
        [(map.id, 1, "open".into()), (gate.id, 2, "open".into())]
    );
    assert_eq!(child.open_blockers, 2);
    let close = IssueChange::Close {
        reason: CloseReason::Completed,
        comment: None,
    };
    let closed = store.change_issue(&root, "actor", close.clone())?;
    assert_eq!(
        closed.children.first().map(|c| (
            c.issue.id,
            c.title.as_str(),
            c.state.as_str(),
            c.open_blockers
        )),
        Some((child.id, "Child", "open", 1))
    );
    let blocked = store.read_issue(&target)?;
    assert_eq!(blocked.open_blockers, 1);
    assert_eq!(
        edges(&blocked),
        [(map.id, 1, "closed".into()), (gate.id, 2, "open".into())]
    );
    store.change_issue(&root, "actor", IssueChange::Reopen { comment: None })?;
    assert_eq!(store.read_issue(&target)?, child);

    let remove = edit_relations(RelationEdit {
        remove_blocked_by: vec!["1".into()],
        ..RelationEdit::default()
    });
    let removed = store.change_issue(&target, "actor", remove.clone())?;
    assert_eq!(removed.open_blockers, 1);
    assert_eq!(store.change_issue(&target, "actor", remove)?, removed);
    let cycle = edit_relations(RelationEdit {
        add_blocked_by: vec!["3".into()],
        ..RelationEdit::default()
    });
    assert_eq!(
        store
            .change_issue(&root, "actor", cycle)
            .err()
            .map(|e| e.code),
        Some(ErrorCode::Invalid)
    );
    store.change_issue(&store.issue_target(&cwd, None, "2")?, "actor", close)?;
    let unblocked = store.read_issue(&target)?;
    assert_eq!(unblocked.open_blockers, 0);
    assert_eq!(edges(&unblocked), [(gate.id, 2, "closed".into())]);
    let add = edit_relations(RelationEdit {
        add_blocked_by: vec!["1".into()],
        ..RelationEdit::default()
    });
    let restored = store.change_issue(&target, "actor", add.clone())?;
    assert_eq!(store.change_issue(&target, "actor", add)?, restored);
    assert_eq!(restored.open_blockers, 1);
    assert_eq!(store.rebuild()?, 13);
    assert_eq!(store.read_issue(&target)?, restored);
    Ok(())
}
