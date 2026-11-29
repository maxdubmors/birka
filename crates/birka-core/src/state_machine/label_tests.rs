use birka_testkit::Sandbox;
use serde_json::json;

use crate::{
    ErrorCode, IssueChange, IssueEdit, Label, LabelChanges, LabelEdit, RelationEdit, Store,
};

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn assert_code<T>(result: crate::Result<T>, code: ErrorCode) {
    assert_eq!(result.err().map(|error| error.code), Some(code));
}

fn label(name: &str) -> Label {
    Label {
        name: name.into(),
        color: None,
        description: None,
    }
}

fn rename(name: &str) -> LabelEdit {
    LabelEdit {
        name: Some(name.into()),
        ..LabelEdit::default()
    }
}

#[test]
fn invalid_vocabulary_edits_leave_both_labels_intact() -> TestResult {
    let sandbox = Sandbox::new()?;
    let mut store = Store::open(&sandbox.root().join("data"))?;
    let project = store
        .init(&sandbox.root().join("project"), Some("Demo"), "owner")?
        .id;
    for name in ["Straße", " Blocker "] {
        store.create_label(project, "owner", label(name))?;
    }
    for invalid in [
        label("STRASSE"),
        label(" strasse "),
        label("   "),
        label("a\nb"),
        Label {
            color: Some("red\x1b".into()),
            ..label("bad")
        },
    ] {
        assert_code(
            store.create_label(project, "owner", invalid),
            ErrorCode::Invalid,
        );
    }
    assert_code(
        store.edit_label(project, "owner", "STRASSE", rename("blocker")),
        ErrorCode::Invalid,
    );
    assert_eq!(store.rebuild()?, 3);
    assert_eq!(store.labels(project)?, [label("Blocker"), label("Straße")]);
    Ok(())
}

#[test]
fn vocabulary_changes_preserve_the_other_project_and_only_retry_the_same_rename() -> TestResult {
    let sandbox = Sandbox::new()?;
    let cwd = sandbox.root().join("project");
    let mut store = Store::open(&sandbox.root().join("data"))?;
    let here = store.init(&cwd, Some("Here"), "owner")?.id;
    let there = store
        .init(&sandbox.root().join("home"), Some("There"), "owner")?
        .id;
    let street = Label {
        name: "Straße".into(),
        color: Some("red".into()),
        description: Some("Road".into()),
    };
    for project in [here, there] {
        store.create_label(project, "owner", street.clone())?;
        let issue = store.create_with(
            project,
            "writer",
            "Repair".into(),
            String::new(),
            &["STRASSE".into()],
            &RelationEdit::default(),
        )?;
        assert_eq!(issue.labels, ["Straße"]);
    }
    let other = store.view(&cwd, None, "There#1")?;
    store.create_label(here, "owner", label("Blocker"))?;
    let change_case = store.edit_label(here, "owner", "strasse", rename("STRASSE"))?;
    assert_eq!(
        change_case,
        Label {
            name: "STRASSE".into(),
            ..street.clone()
        }
    );
    assert_eq!(store.view(&cwd, None, "1")?.labels, ["STRASSE"]);
    let edit = || LabelEdit {
        name: Some("Weg".into()),
        color: Some(String::new()),
        description: None,
    };
    let expected = Label {
        description: Some("Road".into()),
        ..label("Weg")
    };
    assert_eq!(store.edit_label(here, "owner", "Straße", edit())?, expected);
    assert_eq!(store.edit_label(here, "owner", "Straße", edit())?, expected);
    let renamed = store.view(&cwd, None, "1")?;
    assert_eq!(renamed.labels, ["Weg"]);
    assert_eq!(renamed.revision, 1);
    assert!(renamed.updated_at >= other.created_at);
    let recategorized = store.edit_label(
        here,
        "other",
        "Weg",
        LabelEdit {
            description: Some("Footpath".into()),
            ..LabelEdit::default()
        },
    )?;
    assert_eq!(recategorized.description.as_deref(), Some("Footpath"));
    assert_eq!(
        store.edit_label(here, "owner", "Straße", edit())?,
        recategorized
    );
    let wrong_patch = LabelEdit {
        description: Some("Different".into()),
        ..edit()
    };
    assert_code(
        store.edit_label(here, "owner", "Straße", wrong_patch),
        ErrorCode::Invalid,
    );
    assert_code(
        store.edit_label(here, "owner", "Straße", rename("Blocker")),
        ErrorCode::Invalid,
    );
    assert_code(
        store.delete_label(here, "owner", "Straße"),
        ErrorCode::Invalid,
    );
    assert_eq!(store.view(&cwd, None, "1")?, renamed);
    store.delete_label(here, "owner", "weg")?;
    store.delete_label(here, "owner", "WEG")?;
    store.create_label(here, "owner", label("Weg"))?;
    assert_code(
        store.edit_label(here, "owner", "Straße", rename("Weg")),
        ErrorCode::Invalid,
    );
    assert_eq!(store.rebuild()?, 12);
    assert_eq!(store.view(&cwd, None, "1")?.labels, Vec::<String>::new());
    assert_eq!(store.labels(here)?, [label("Blocker"), label("Weg")]);
    assert_eq!(store.labels(there)?, [street]);
    assert_eq!(store.view(&cwd, None, "There#1")?, other);
    Ok(())
}

#[test]
fn issue_label_edits_are_atomic_and_content_revision_only_tracks_text() -> TestResult {
    let sandbox = Sandbox::new()?;
    let cwd = sandbox.root().join("project");
    let mut store = Store::open(&sandbox.root().join("data"))?;
    let project = store.init(&cwd, Some("Demo"), "owner")?.id;
    for name in ["Bug", "Urgent"] {
        store.create_label(project, "owner", label(name))?;
    }
    let create = |store: &mut Store, labels: &[String]| {
        store.create_with(
            project,
            "writer",
            "Original".into(),
            String::new(),
            labels,
            &RelationEdit::default(),
        )
    };
    let typo = create(&mut store, &["Bug".into(), "Ug Rent".into()])
        .err()
        .ok_or("unknown Label was accepted")?;
    assert_eq!(typo.code, ErrorCode::Invalid);
    let original = create(&mut store, &["bug".into(), " BUG ".into()])?;
    assert_eq!(original.number, 1);
    assert_eq!(original.labels, ["Bug"]);
    let target = store.issue_target(&cwd, None, "1")?;
    let edit = |add: &str, remove: &str, revision| {
        IssueChange::Edit(Box::new(IssueEdit {
            title: Some("Revised".into()),
            body: Some("Published".into()),
            if_revision: Some(revision),
            labels: LabelChanges {
                add: vec![add.into()],
                remove: vec![remove.into()],
            },
            ..IssueEdit::default()
        }))
    };
    for rejected in [edit("urgent", "Bgu", 1), edit("BUG", "bug", 1)] {
        assert_code(
            store.change_issue(&target, "writer", rejected),
            ErrorCode::Invalid,
        );
        assert_eq!(store.read_issue(&target)?, original);
    }
    let revised = store.change_issue(&target, "writer", edit("urgent", "BUG", 1))?;
    assert_eq!(
        (&*revised.title, &*revised.body, revised.revision),
        ("Revised", "Published", 2)
    );
    assert_eq!(revised.labels, ["Urgent"]);
    assert_eq!(
        store.change_issue(&target, "writer", edit("Urgent", "Bug", 2))?,
        revised
    );
    assert_code(
        store.change_issue(&target, "writer", edit("Bug", "Urgent", 1)),
        ErrorCode::RevisionConflict,
    );
    let switched = store.change_issue(&target, "writer", edit("Bug", "Urgent", 2))?;
    assert_eq!(switched.labels, ["Bug"]);
    assert_eq!(switched.revision, 2);
    let change = |add, remove| {
        IssueChange::Edit(Box::new(IssueEdit {
            labels: LabelChanges { add, remove },
            ..IssueEdit::default()
        }))
    };
    let remove = change(vec![], vec!["BUG".into()]);
    let cleared = store.change_issue(&target, "writer", remove.clone())?;
    assert_eq!(cleared.labels, Vec::<String>::new());
    assert_eq!(store.change_issue(&target, "writer", remove)?, cleared);
    let add = change(vec!["Urgent".into()], vec![]);
    let urgent = store.change_issue(&target, "writer", add.clone())?;
    assert_eq!(urgent.labels, ["Urgent"]);
    assert_eq!(urgent.revision, 2);
    assert_eq!(store.change_issue(&target, "writer", add)?, urgent);
    assert_eq!(store.rebuild()?, 8);
    assert_eq!(store.issues(project)?, [urgent]);
    Ok(())
}

#[test]
fn unknown_labels_suggest_nearby_project_names_in_order() -> TestResult {
    let sandbox = Sandbox::new()?;
    let cwd = sandbox.root().join("project");
    let mut store = Store::open(&sandbox.root().join("data"))?;
    let here = store.init(&cwd, Some("Here"), "owner")?.id;
    let there = store
        .init(&sandbox.root().join("home"), Some("There"), "owner")?
        .id;
    store.create_label(there, "owner", label("At"))?;
    for name in ["Pat", "Baz", "Bar", "Bag", "riag", "Triages"] {
        store.create_label(here, "owner", label(name))?;
    }
    for (typo, suggestions) in [
        ("BAT", json!(["Bag", "Bar", "Baz"])),
        ("TRIAGE", json!(["Triages", "riag"])),
        ("Pox", json!([])),
        ("unrelated", json!([])),
    ] {
        let error = store
            .delete_label(here, "owner", typo)
            .err()
            .ok_or("unknown Label was accepted")?;
        assert_eq!(error.code, ErrorCode::Invalid);
        assert_eq!(error.data.get("suggestions"), Some(&suggestions));
        let hint = error.hint.ok_or("missing recovery hint")?;
        assert!(hint.contains("birka label list"));
        assert_eq!(hint.contains("Similar Labels"), suggestions != json!([]));
    }
    Ok(())
}

#[test]
fn a_rename_retry_ignores_a_case_edit_of_an_unrelated_label() -> TestResult {
    let sandbox = Sandbox::new()?;
    let mut store = Store::open(&sandbox.root().join("data"))?;
    let project = store
        .init(&sandbox.root().join("project"), Some("Demo"), "owner")?
        .id;
    store.create_label(project, "owner", label("Old"))?;
    store.delete_label(project, "owner", "Old")?;
    store.create_label(project, "owner", label("New"))?;
    store.edit_label(project, "owner", "new", rename("NEW"))?;
    assert_code(
        store.edit_label(project, "owner", "Old", rename("NEW")),
        ErrorCode::Invalid,
    );
    assert_eq!(store.labels(project)?, [label("NEW")]);
    Ok(())
}
