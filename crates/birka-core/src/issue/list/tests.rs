use birka_testkit::Sandbox;

use crate::{
    AssigneeFilter, CloseReason, ErrorCode, IssueChange, Label, LabelFilter, ListFilters,
    ListQuery, ParentChange, RelationEdit, Store,
};

type TestResult = Result<(), Box<dyn std::error::Error>>;

#[test]
fn default_list_returns_every_open_issue_in_this_project() -> TestResult {
    let sandbox = Sandbox::new()?;
    let cwd = sandbox.root().join("project");
    let mut store = Store::open(&sandbox.root().join("data"))?;
    let project = store.init(&cwd, Some("Demo"), "owner")?.id;
    let other = store
        .init(&sandbox.root().join("home"), Some("Other"), "owner")?
        .id;
    store.create(other, "owner", "Foreign".into(), String::new())?;
    for n in 1..=128 {
        store.create(project, "owner", format!("Issue {n}"), String::new())?;
    }
    let target = store.issue_target(&cwd, None, "1")?;
    store.change_issue(
        &target,
        "owner",
        IssueChange::Close {
            reason: CloseReason::Completed,
            comment: None,
        },
    )?;
    let issues = store.list(&cwd, None, &ListQuery::default())?;
    assert!(issues.iter().map(|i| i.fields.number).eq(2..=128));
    assert!(issues.iter().all(|i| i.comments.is_none()));
    let issues = store.list(&cwd, Some("Other"), &ListQuery::default())?;
    assert!(
        issues
            .iter()
            .map(|i| i.fields.title.as_str())
            .eq(["Foreign"])
    );
    let foreign_parent = ListQuery {
        parent: Some("Other#1".parse()?),
        ..ListQuery::default()
    };
    assert_eq!(
        store
            .list(&cwd, None, &foreign_parent)
            .err()
            .map(|e| e.code),
        Some(ErrorCode::Invalid)
    );
    Ok(())
}

#[test]
fn list_matches_labeled_children_against_live_blockers_and_literal_text() -> TestResult {
    let sandbox = Sandbox::new()?;
    let cwd = sandbox.root().join("project");
    let mut store = Store::open(&sandbox.root().join("data"))?;
    let project = store.init(&cwd, Some("Demo"), "owner")?.id;
    let root = store.create(project, "owner", "Map".into(), String::new())?;
    store.create_label(
        project,
        "owner",
        Label {
            name: "Straße".into(),
            color: None,
            description: None,
        },
    )?;
    store.create_with(
        project,
        "owner",
        "Child".into(),
        "До 50%_".into(),
        &["Straße".into()],
        &RelationEdit {
            parent: ParentChange::Set("1".into()),
            add_blocked_by: vec!["1".into()],
            ..RelationEdit::default()
        },
    )?;
    let mut query = ListQuery {
        filters: ListFilters {
            labels: LabelFilter::AllOf(vec![" STRASSE".into(), "Straße".into()]),
            assignee: AssigneeFilter::Unassigned,
            search: Some("дО 50%_".into()),
            ..ListFilters::default()
        },
        parent: Some(root.id.to_string().parse()?),
        blocked: Some(true),
        limit: Some(1),
        comments: true,
        ..ListQuery::default()
    };
    let child = store.issue_target(&cwd, None, "2")?;
    store.change_issue(
        &child,
        "owner",
        IssueChange::Comment {
            body: "Discuss".into(),
        },
    )?;
    let listed = store.list(&cwd, None, &query)?;
    let [item] = listed.as_slice() else {
        return Err("expected the matching child".into());
    };
    assert_eq!(item.fields.number, 2);
    assert_eq!(item.fields.open_blockers, 1);
    assert_eq!(
        item.comments
            .as_ref()
            .and_then(|c| c.first())
            .map(|c| c.body.as_str()),
        Some("Discuss")
    );

    let parent = store.issue_target(&cwd, None, "1")?;
    store.change_issue(
        &parent,
        "owner",
        IssueChange::Close {
            reason: CloseReason::Completed,
            comment: None,
        },
    )?;
    assert_eq!(store.list(&cwd, None, &query)?, []);
    query.blocked = Some(false);
    let listed = store.list(&cwd, None, &query)?;
    assert!(listed.iter().map(|i| i.fields.number).eq([2]));

    let unlabeled = ListQuery {
        filters: ListFilters {
            labels: LabelFilter::Unlabeled,
            state: "all".parse()?,
            ..ListFilters::default()
        },
        ..ListQuery::default()
    };
    assert!(
        store
            .list(&cwd, None, &unlabeled)?
            .iter()
            .map(|i| i.fields.number)
            .eq([1])
    );
    query.filters.labels = LabelFilter::AllOf(vec!["unknown".into()]);
    assert_eq!(
        store.list(&cwd, None, &query).err().map(|e| e.code),
        Some(ErrorCode::Invalid)
    );
    Ok(())
}
