use super::*;

type TestResult = std::result::Result<(), Box<dyn std::error::Error>>;

#[test]
fn external_commits_invalidate_the_connection_but_only_events_advance_seq() -> TestResult {
    let dir = tempfile::tempdir()?;
    let store = Store::open(dir.path())?;
    let mut writer = Store::open(dir.path())?;
    let before = store.data_version()?;
    assert_eq!(store.web_revision()?, StoreRevision::Seq(0));
    writer.init(dir.path(), Some("One"), "agent")?;
    let after = store.data_version()?;
    assert_ne!(before, after);
    assert_eq!(store.web_revision()?, StoreRevision::Seq(1));
    let other = tempfile::tempdir()?;
    writer.bind("One", other.path())?;
    assert_ne!(after, store.data_version()?);
    assert_eq!(store.web_revision()?, StoreRevision::Seq(1));
    writer
        .conn
        .pragma_update(None, "user_version", SCHEMA_VERSION + 1)?;
    assert_eq!(store.web_revision()?, StoreRevision::SchemaChanged);
    Ok(())
}

#[test]
fn sidebar_uses_the_selected_project_and_falls_back_only_for_an_unbound_directory() -> TestResult {
    let dir = tempfile::tempdir()?;
    let first = tempfile::tempdir()?;
    let second = tempfile::tempdir()?;
    let mut store = Store::open(dir.path())?;
    let view = |store: &Store, cwd: &Path, project| -> Result<_> {
        Ok(serde_json::to_value(store.web_sidebar(cwd, project)?)?)
    };
    assert_eq!(
        view(&store, dir.path(), None)?,
        serde_json::json!({"project": null, "projects": [], "trees": [], "working": [], "seq": 0})
    );
    let one = store.init(first.path(), Some("One"), "agent")?;
    store.init(second.path(), Some("Two"), "agent")?;
    store.create(one.id, "agent", "One Issue".into(), String::new())?;
    let expected = serde_json::json!({"seq": 3, "project": "One", "projects": ["One", "Two"], "trees": [], "working": []});
    assert_eq!(view(&store, dir.path(), None)?, expected);
    assert_eq!(view(&store, second.path(), Some("one"))?, expected);
    assert_eq!(
        view(&store, second.path(), None)?,
        serde_json::json!({"seq": 3, "project": "Two", "projects": ["One", "Two"], "trees": [], "working": []})
    );
    assert_eq!(
        view(&store, first.path(), Some("absent"))?,
        serde_json::json!({"seq": 3, "project": null, "projects": ["One", "Two"], "trees": [], "working": []})
    );
    assert_eq!(store.web_launch_project(dir.path(), None)?, Some(one));
    assert_eq!(
        store
            .web_launch_project(first.path(), Some("absent"))
            .err()
            .ok_or("opened an unknown Project")?
            .code,
        ErrorCode::ProjectNotFound
    );
    assert_eq!(
        view(&store, &dir.path().join("gone"), None)
            .err()
            .ok_or("masked an inaccessible directory")?
            .code,
        ErrorCode::Invalid
    );
    Ok(())
}

#[test]
fn filter_options_list_every_project_label_and_current_assignee() -> TestResult {
    let dir = tempfile::tempdir()?;
    let first = tempfile::tempdir()?;
    let second = tempfile::tempdir()?;
    let mut store = Store::open(dir.path())?;
    let options = |store: &Store, cwd: &Path| -> Result<_> {
        let view = store.web_issue_list(cwd, None, ListScope::All, &ListFilters::default())?;
        Ok(serde_json::to_value(view)?)
    };
    let one = store.init(first.path(), Some("One"), "agent")?;
    store.init(second.path(), Some("Two"), "agent")?;
    store.create(one.id, "agent", "One Issue".into(), String::new())?;
    assert_eq!(
        options(&store, dir.path())?.get("filter_options"),
        Some(&serde_json::json!({"labels": [], "assignees": []}))
    );
    store.create_label(
        one.id,
        "owner",
        crate::Label {
            name: "Unused".into(),
            color: None,
            description: None,
        },
    )?;
    store.claim(
        first.path(),
        None,
        crate::ClaimTarget::Issue("1"),
        ActorName::stored("session:abcdefghijkl", Some(8)),
    )?;
    let target = store.issue_target(first.path(), None, "1")?;
    store.change_issue(
        &target,
        "owner",
        crate::IssueChange::Close {
            reason: crate::CloseReason::Completed,
            comment: None,
        },
    )?;
    assert_eq!(
        options(&store, first.path())?.get("filter_options"),
        Some(
            &serde_json::json!({"labels": ["Unused"], "assignees": [{"full": "session:abcdefghijkl", "short": "session:efghijkl"}]})
        )
    );
    assert_eq!(
        options(&store, second.path())?.get("filter_options"),
        Some(&serde_json::json!({"labels": [], "assignees": []}))
    );
    Ok(())
}

#[test]
fn list_contexts_use_live_parents_blockers_and_session_names() -> TestResult {
    use crate::{ClaimTarget, CloseReason, IssueChange, ParentChange, RelationEdit};
    use serde_json::{json, to_value};

    let dir = tempfile::tempdir()?;
    let cwd = dir.path();
    let mut store = Store::open(cwd)?;
    let project = store.init(cwd, Some("Demo"), "owner")?.id;
    store.create(project, "owner", "Map".into(), String::new())?;
    store.create_with(
        project,
        "owner",
        "Child".into(),
        String::new(),
        &[],
        &RelationEdit {
            parent: ParentChange::Set("1".into()),
            add_blocked_by: vec!["1".into()],
            ..RelationEdit::default()
        },
    )?;
    let list = |store: &Store, scope| -> Result<_> {
        let all = ListFilters {
            state: crate::ListState::All,
            ..ListFilters::default()
        };
        Ok(to_value(store.web_issue_list(
            cwd,
            Some("Demo"),
            scope,
            &all,
        )?)?)
    };
    let tree = list(&store, ListScope::Tree(1))?;
    assert_eq!(tree.pointer("/groups/0/kind"), Some(&json!("blocked")));
    assert_eq!(
        tree.pointer("/groups/0/issues/0/open_blockers"),
        Some(&json!(["1"]))
    );
    assert_eq!(
        tree.get("breadcrumbs"),
        Some(&json!([{"title": "Map", "state": "open", "number": "1"}]))
    );
    assert_eq!(tree.get("kind"), Some(&json!("groups")));
    let link = list(&store, ListScope::Around(2))?;
    assert_eq!(link.get("parent"), Some(&json!("1")));
    assert!(link.get("groups").is_none());
    assert_eq!(
        list(&store, ListScope::Loose)?.get("groups"),
        Some(&json!([]))
    );

    let actor = ActorName::stored("session:abcdefghijkl", Some(8));
    store.claim(cwd, None, ClaimTarget::Issue("2"), actor)?;
    let assignee = json!({"short": "session:efghijkl", "full": "session:abcdefghijkl"});
    let tree = list(&store, ListScope::Tree(1))?;
    assert_eq!(tree.pointer("/groups/0/kind"), Some(&json!("in_progress")));
    assert_eq!(tree.pointer("/groups/0/issues/0/assignee"), Some(&assignee));
    let sidebar = to_value(store.web_sidebar(cwd, None)?)?;
    assert_eq!(
        sidebar.get("working"),
        Some(&json!([{"title": "Child", "state": "open", "number": "2", "assignee": assignee}]))
    );
    assert_eq!(
        sidebar.get("trees"),
        Some(&json!([{"title": "Map", "state": "open", "number": "1"}]))
    );

    let target = store.issue_target(cwd, None, "2")?;
    store.change_issue(
        &target,
        "owner",
        IssueChange::Close {
            reason: CloseReason::Completed,
            comment: None,
        },
    )?;
    let all = list(&store, ListScope::All)?;
    assert_eq!(
        all.pointer("/groups/0/issues/0/children"),
        Some(&json!({"total": 1, "closed": 1}))
    );
    assert_eq!(all.pointer("/groups/1/kind"), Some(&json!("closed")));
    assert_eq!(
        list(&store, ListScope::Around(1))?.get("parent"),
        Some(&json!(null))
    );
    let leaf = list(&store, ListScope::Tree(2))?;
    assert_eq!(
        leaf.get("breadcrumbs"),
        Some(
            &json!([{"state": "open", "number": "1", "title": "Map"}, {"state": "closed", "number": "2", "title": "Child"}])
        )
    );
    assert_eq!(leaf.get("groups"), Some(&json!([])));
    assert_eq!(leaf.get("kind"), Some(&json!("groups")));
    assert_eq!(
        list(&store, ListScope::Tree(9))?.get("kind"),
        Some(&json!("missing_issue"))
    );
    Ok(())
}

#[test]
fn the_sidebar_lists_a_tree_until_its_root_closes() -> TestResult {
    use crate::{CloseReason, IssueChange, ParentChange, RelationEdit};
    use serde_json::{json, to_value};

    let dir = tempfile::tempdir()?;
    let cwd = dir.path();
    let mut store = Store::open(cwd)?;
    let project = store.init(cwd, Some("Demo"), "owner")?.id;
    store.create(project, "owner", "Map".into(), String::new())?;
    store.create_with(
        project,
        "owner",
        "Child".into(),
        String::new(),
        &[],
        &RelationEdit {
            parent: ParentChange::Set("1".into()),
            ..RelationEdit::default()
        },
    )?;
    let close = |store: &mut Store, number: &str| -> Result<()> {
        let target = store.issue_target(cwd, None, number)?;
        store.change_issue(
            &target,
            "owner",
            IssueChange::Close {
                reason: CloseReason::Completed,
                comment: None,
            },
        )?;
        Ok(())
    };
    let trees = |store: &Store| -> Result<_> {
        Ok(to_value(store.web_sidebar(cwd, None)?)?
            .get("trees")
            .cloned())
    };

    close(&mut store, "2")?;
    assert_eq!(
        trees(&store)?,
        Some(json!([{"title": "Map", "state": "open", "number": "1"}]))
    );
    close(&mut store, "1")?;
    assert_eq!(trees(&store)?, Some(json!([])));
    store.create_with(
        project,
        "owner",
        "Late child".into(),
        String::new(),
        &[],
        &RelationEdit {
            parent: ParentChange::Set("1".into()),
            ..RelationEdit::default()
        },
    )?;
    assert_eq!(trees(&store)?, Some(json!([])));
    Ok(())
}

#[test]
fn a_bookmarked_label_can_be_missing_or_spelled_differently_in_the_project() -> TestResult {
    let dir = tempfile::tempdir()?;
    let cwd = dir.path();
    let mut store = Store::open(cwd)?;
    let project = store.init(cwd, Some("Demo"), "owner")?.id;
    store.create(project, "owner", "Release notes".into(), String::new())?;
    let filters = ListFilters {
        labels: crate::LabelFilter::AllOf(vec![" STRASSE ".into(), "Straße".into()]),
        ..ListFilters::default()
    };
    let view = serde_json::to_value(store.web_issue_list(cwd, None, ListScope::All, &filters)?)?;
    assert_eq!(view.get("groups"), Some(&serde_json::json!([])));
    assert!(view.get("label_aliases").is_none());
    store.create_label(
        project,
        "owner",
        crate::Label {
            name: "Straße".into(),
            color: None,
            description: None,
        },
    )?;
    store.create_with(
        project,
        "owner",
        "Matched".into(),
        String::new(),
        &["Straße".into()],
        &crate::RelationEdit::default(),
    )?;
    let view = serde_json::to_value(store.web_issue_list(cwd, None, ListScope::All, &filters)?)?;
    assert_eq!(
        view.get("label_aliases"),
        Some(&serde_json::json!({" STRASSE ": "Straße"}))
    );
    assert_eq!(
        view.pointer("/groups/0/issues/0/title"),
        Some(&serde_json::json!("Matched"))
    );
    Ok(())
}

#[test]
fn a_bookmark_preserves_the_short_name_of_a_former_session_assignee() -> TestResult {
    use serde_json::{json, to_value};

    let cwd = tempfile::tempdir()?;
    let other = tempfile::tempdir()?;
    let mut store = Store::open(cwd.path())?;
    let project = store.init(cwd.path(), Some("Demo"), "owner")?.id;
    store.init(other.path(), Some("Other"), "owner")?;
    store.create(project, "owner", "Task".into(), String::new())?;
    let actor = ActorName::stored("session:abcdefghijkl", Some(8));
    store.claim(cwd.path(), None, crate::ClaimTarget::Issue("1"), actor)?;
    let filters = ListFilters {
        assignee: crate::AssigneeFilter::Actor(actor.full.into()),
        ..ListFilters::default()
    };
    let list = |store: &Store, cwd: &Path| -> Result<_> {
        Ok(to_value(store.web_issue_list(
            cwd,
            None,
            ListScope::All,
            &filters,
        )?)?)
    };
    assert!(list(&store, cwd.path())?.get("former_assignee").is_none());
    let target = store.issue_target(cwd.path(), None, "1")?;
    store.change_issue(
        &target,
        "owner",
        crate::IssueChange::Edit(Box::new(crate::IssueEdit {
            assignee: crate::AssigneeChange::Clear,
            ..crate::IssueEdit::default()
        })),
    )?;
    let view = list(&store, cwd.path())?;
    assert_eq!(view.get("groups"), Some(&json!([])));
    let former = json!({"full": actor.full, "short": "session:efghijkl"});
    assert_eq!(view.get("former_assignee"), Some(&former));
    assert!(list(&store, other.path())?.get("former_assignee").is_none());
    let other_project = store.project(other.path(), None)?;
    store.create(other_project, "manager", "Manual".into(), String::new())?;
    let manual = store.issue_target(other.path(), None, "1")?;
    for assignee in [
        crate::AssigneeChange::Set(actor.full.into()),
        crate::AssigneeChange::Clear,
    ] {
        store.change_issue(
            &manual,
            "manager",
            crate::IssueChange::Edit(Box::new(crate::IssueEdit {
                assignee,
                ..Default::default()
            })),
        )?;
    }
    assert_eq!(
        list(&store, other.path())?.get("former_assignee"),
        Some(&former)
    );

    let claims = tempfile::tempdir()?;
    let project = store.init(claims.path(), Some("Claims"), "manager")?.id;
    store.create(project, "manager", "Raw id Claim".into(), String::new())?;
    store.claim(
        claims.path(),
        None,
        crate::ClaimTarget::Issue("1"),
        actor.full.into(),
    )?;
    let target = store.issue_target(claims.path(), None, "1")?;
    store.change_issue(
        &target,
        "manager",
        crate::IssueChange::Edit(Box::new(crate::IssueEdit {
            assignee: crate::AssigneeChange::Clear,
            ..Default::default()
        })),
    )?;
    assert_eq!(
        list(&store, claims.path())?.get("former_assignee"),
        Some(&former)
    );
    Ok(())
}

#[test]
fn project_paths_escape_only_the_dot_segment_names() -> TestResult {
    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path())?;
    for (name, path) in [
        ("Demo", "/p/Demo"),
        (".", "/p/~."),
        ("..", "/p/~.."),
        ("...", "/p/..."),
    ] {
        let cwd = tempfile::tempdir()?;
        assert_eq!(
            store.init(cwd.path(), Some(name), "owner")?.web_path(),
            path
        );
    }
    Ok(())
}
