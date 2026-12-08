use std::{error::Error, path::PathBuf};

use birka_testkit::Sandbox;
use serde_json::{Value, json};

use crate::{HistoryQuery, Store};

type TestResult = Result<(), Box<dyn Error>>;

struct Fixture {
    sandbox: Sandbox,
    store: Store,
    cwd: PathBuf,
}

impl Fixture {
    fn new() -> Result<Self, Box<dyn Error>> {
        let sandbox = Sandbox::new()?;
        let cwd = sandbox.root().join("project");
        let mut store = Store::open(&sandbox.root().join("data"))?;
        store.init(&cwd, Some("Demo"), "owner")?;
        Ok(Self {
            sandbox,
            store,
            cwd,
        })
    }

    fn import(&self, document: &Value, dry_run: bool) -> crate::Result<Value> {
        let json = serde_json::to_vec(document)?;
        let plan = self.store.import(
            self.store.project(&self.cwd, None)?,
            "operator".into(),
            json.as_slice(),
            dry_run,
        )?;
        Ok(serde_json::to_value(plan)?)
    }

    fn history(&self) -> crate::Result<Vec<crate::HistoryEvent>> {
        self.store
            .history(&self.cwd, None, HistoryQuery::ProjectSince(0))
    }
}

const CREATED: &str = "2017-01-02T00:01:02.000Z";

fn issue(reference: &str, fields: Value) -> Value {
    let mut issue = json!({
        "ref": reference, "title": reference, "body": "First\r\nСтрока 🦊",
        "state": "open", "created_at": CREATED, "author": "tracker:alice",
        "labels": [], "blocked_by": [], "comments": [],
        "refs": [{"system": "tracker", "key": reference}]
    });
    if let (Some(object), Value::Object(fields)) = (issue.as_object_mut(), fields) {
        object.extend(fields);
    }
    issue
}

fn snapshot(labels: &[Value], issues: &[Value]) -> Value {
    json!({"version": 1, "source": "tracker", "labels": labels, "issues": issues})
}

#[test]
fn import_rechecks_the_selected_project_after_a_binding_changes() -> TestResult {
    let mut f = Fixture::new()?;
    let target = f.store.writable_project(&f.cwd, None)?;
    f.store.unbind(&f.cwd)?;
    f.store.init(&f.cwd, Some("Other"), "owner")?;
    f.store.set_project_archived("Demo", true, "owner")?;
    let input = serde_json::to_vec(&snapshot(&[], &[issue("original", json!({}))]))?;
    for (bytes, dry_run) in [
        (input.as_slice(), true),
        (b"invalid JSON".as_slice(), false),
    ] {
        let error = f
            .store
            .import(target, "operator".into(), bytes, dry_run)
            .err()
            .ok_or("import into archived Project succeeded")?;
        assert_eq!(error.code, crate::ErrorCode::ProjectArchived);
    }
    f.store.set_project_archived("Demo", false, "owner")?;
    f.store
        .import(target, "operator".into(), input.as_slice(), false)?;
    assert_eq!(f.store.view(&f.cwd, None, "Demo#1")?.title, "original");
    assert_eq!(f.history()?.len(), 1);
    Ok(())
}

#[test]
fn new_children_keep_source_order_dates_and_comments_when_the_parent_is_skipped() -> TestResult {
    let mut f = Fixture::new()?;
    let project = f.store.project(&f.cwd, None)?;
    let initial = snapshot(
        &[json!({"name":"Bug","color":"red","description":"local"})],
        &[issue("root", json!({}))],
    );
    f.import(&initial, false)?;
    let comment =
        json!({"author":"tracker:bob","at":"2019-03-01T10:00:00+03:00","body":"\r\nёж 🦊"});
    let document = snapshot(
        &[
            json!({"name":" bug ","color":"blue"}),
            json!({"name":"New","description":"incoming"}),
        ],
        &[
            issue(
                "second",
                json!({
                    "parent":"root","position":2,"blocked_by":["first","root"],"labels":["BUG","new"],
                    "state":"closed","reason":"not_planned","closed_at":"2018-07-01T00:00:00Z","comments":[comment,comment]
                }),
            ),
            // #2 is reserved by a new child, but the parent already exists at #1.
            issue(
                "root",
                json!({"number":2,"title":"Changed upstream","comments":[comment]}),
            ),
            issue("first", json!({"number":2,"parent":"root","position":1})),
        ],
    );
    let plan = f.import(&document, false)?;
    assert_eq!(
        plan.get("skipped"),
        Some(&json!([{"ref":"root","number":1}]))
    );
    assert_eq!(
        plan.get("mapping"),
        Some(&json!({"root":1,"first":2,"second":3}))
    );
    assert_eq!(plan.get("labels"), Some(&json!(["New"])));
    assert_eq!(
        serde_json::to_value(f.store.labels(project)?)?,
        json!([
            {"name":"Bug","color":"red","description":"local"}, {"name":"New","color":null,"description":"incoming"}
        ])
    );
    let root = f.store.view(&f.cwd, None, "1")?;
    assert_eq!(root.title, "root");
    assert_eq!(root.comments, []);
    assert!(root.children.iter().map(|c| c.issue.number).eq([2, 3]));
    let child = f.store.view(&f.cwd, None, "3")?;
    assert_eq!(child.position, Some(2));
    assert!(child.blocked_by.iter().map(|b| b.issue.number).eq([1, 2]));
    assert_eq!(child.labels, ["Bug", "New"]);
    assert_eq!(child.close_reason.as_deref(), Some("not_planned"));
    assert_eq!(child.closed_at.as_deref(), Some("2018-07-01T00:00:00.000Z"));
    assert_eq!(child.updated_at, "2019-03-01T07:00:00.000Z");
    assert_eq!(child.comments.len(), 2);
    for c in &child.comments {
        assert_eq!(c.author, "tracker:bob");
        assert_eq!(c.at, "2019-03-01T07:00:00.000Z");
        assert_eq!(c.body.as_bytes(), "\r\nёж 🦊".as_bytes());
    }
    let history = f.history()?;
    let summary = history.last().ok_or("missing run")?;
    assert_eq!(
        serde_json::to_value(&summary.kind)?,
        json!({
            "kind":"imported","issue":null,"source":"tracker","created":2,"skipped":1
        })
    );
    assert_eq!(f.import(&document, false)?.get("created"), Some(&json!([])));
    assert_eq!(f.history()?, history);
    f.store.rebuild()?;
    assert_eq!(f.store.view(&f.cwd, None, "3")?, child);
    Ok(())
}

#[test]
fn preview_and_commit_reserve_explicit_numbers_then_allocate_in_snapshot_order() -> TestResult {
    let mut f = Fixture::new()?;
    let document = snapshot(
        &[],
        &[
            issue("first", json!({})),
            issue("fixed", json!({"number":42})),
            issue("last", json!({})),
        ],
    );
    let created =
        json!([{"ref":"first","number":1},{"ref":"fixed","number":42},{"ref":"last","number":43}]);
    let expected = json!({"created": created, "skipped": [], "warnings": [], "labels": []});
    assert_eq!(f.import(&document, true)?, expected);
    assert_eq!(f.history()?.len(), 1);

    let mapping = json!({"first":1, "fixed":42, "last":43});
    let before = chrono::Utc::now().timestamp_millis();
    assert_eq!(
        f.import(&document, false)?,
        json!({"created":created,"skipped":[],"warnings":[],"labels":[],"mapping":mapping})
    );
    let first = f.store.view(&f.cwd, None, "1")?;
    assert_eq!(
        (
            first.title.as_str(),
            first.author.as_str(),
            first.created_at.as_str()
        ),
        ("first", "tracker:alice", CREATED)
    );
    assert_eq!(first.body.as_bytes(), "First\r\nСтрока 🦊".as_bytes());
    let history = f.history()?;
    assert_eq!(history.len(), 8); // Project, three creations and references, and the run.
    let summary = history.last().ok_or("missing run")?;
    assert_eq!(
        serde_json::to_value(&summary.kind)?,
        json!({
            "kind":"imported","issue":null,"source":"tracker","created":3,"skipped":0
        })
    );
    assert_eq!(summary.actor, "operator");
    let at = chrono::DateTime::parse_from_rfc3339(&summary.at)?.timestamp_millis();
    assert!((before..=chrono::Utc::now().timestamp_millis()).contains(&at));
    let id = summary.import.ok_or("missing import id")?;
    assert_eq!(id.get_version_num(), 7);
    for event in history.iter().skip(1).take(6) {
        assert_eq!(event.at, CREATED);
        assert_eq!(event.actor, "tracker:alice");
        assert_eq!(serde_json::to_value(event)?.get("import"), Some(&json!(id)));
    }
    assert_eq!(
        f.import(&document, false)?,
        json!({
            "created": [], "skipped": created, "warnings": [], "labels": [], "mapping": mapping
        })
    );
    assert_eq!(f.history()?, history);
    assert_eq!(f.store.rebuild()?, 8);
    assert_eq!(f.store.view(&f.cwd, None, "1")?, first);
    Ok(())
}

#[test]
fn snapshot_objects_reject_unknown_fields_and_positional_arrays() -> TestResult {
    let f = Fixture::new()?;
    for doc in [
        json!([1, "tracker", [], []]),
        snapshot(&[json!(["wrong", null, null])], &[]),
        snapshot(&[json!({"name": "Bug", "colour": "red"})], &[]),
        snapshot(&[], &[issue("a", json!({"assignee":"someone"}))]),
        snapshot(&[], &[issue("a", json!({"refs":[["tracker","a",null]]}))]),
        snapshot(
            &[],
            &[issue(
                "a",
                json!({"refs":[{"system":"tracker","key":"a","extra":0}]}),
            )],
        ),
        snapshot(
            &[],
            &[issue("a", json!({"comments":[["author",CREATED,"body"]]}))],
        ),
        snapshot(
            &[],
            &[issue(
                "a",
                json!({"comments":[{"author":"a","at":CREATED,"body":"b","extra":0}]}),
            )],
        ),
    ] {
        assert!(
            f.import(&doc, false)
                .is_err_and(|e| e.code == crate::ErrorCode::Invalid),
            "{doc}"
        );
    }
    let wrong_shape = f
        .import(&json!([1, "tracker", [], []]), false)
        .err()
        .ok_or("accepted positional snapshot")?;
    assert!(
        wrong_shape
            .data
            .get("detail")
            .and_then(Value::as_str)
            .is_some_and(|s| s.contains("a JSON object"))
    );
    assert_eq!(f.history()?.len(), 1);
    Ok(())
}

#[test]
fn invalid_source_values_never_reach_the_event_log() -> TestResult {
    let f = Fixture::new()?;
    let invalid = |document: &Value| -> TestResult {
        let err = f
            .import(document, false)
            .err()
            .ok_or("invalid snapshot accepted")?;
        assert_eq!(err.code, crate::ErrorCode::Invalid, "{document}");
        assert!(err.hint.is_some());
        Ok(())
    };
    invalid(&json!({"version":2,"source":"tracker","issues":[],"labels":[]}))?;
    invalid(&json!({"version":1,"source":"  ","issues":[],"labels":[]}))?;
    for fields in [
        json!({"ref":" "}),
        json!({"title":"one\ntwo"}),
        json!({"author":""}),
        json!({"refs":[]}),
        json!({"refs":[{"system":"Tracker","key":"bad"}]}),
        json!({"number":0}),
        json!({"number":-1}),
        json!({"state":"unknown"}),
        json!({"state":{"open":null}}),
        json!({"state":"closed","closed_at":CREATED,"reason":{"completed":null}}),
        json!({"reason":"completed"}),
        json!({"closed_at":CREATED}),
        json!({"state":"closed","reason":"completed"}),
        json!({"state":"closed","closed_at":CREATED}),
        json!({"created_at":"2001-99-99"}),
        json!({"position":1}),
        json!({"comments":[{"author":"actor\tname","at":CREATED,"body":""}]}),
    ] {
        invalid(&snapshot(&[], &[issue("a", fields)]))?;
    }
    let valid = issue("a", json!({}));
    for fields in [
        json!({"ref":"a"}),
        json!({"refs":[{"system":"tracker","key":"a","url":"other"}]}),
    ] {
        invalid(&snapshot(&[], &[valid.clone(), issue("b", fields)]))?;
    }
    assert_eq!(f.history()?.len(), 1);
    Ok(())
}

#[test]
fn dry_run_and_commit_report_every_occupied_number_or_roll_back_a_late_graph_error() -> TestResult {
    let f = Fixture::new()?;
    let project = f.store.project(&f.cwd, None)?;
    f.import(
        &snapshot(
            &[],
            &[issue("one", json!({})), issue("three", json!({"number":3}))],
        ),
        false,
    )?;
    let conflict = snapshot(
        &[],
        &[
            issue("free", json!({"number":2})),
            issue("taken-one", json!({"number":1})),
            issue("again", json!({"number":2})),
            issue("taken", json!({"number":3})),
        ],
    );
    let history = f.history()?;
    let original = f.store.issues(project)?;
    for dry_run in [true, false] {
        let error = f
            .import(&conflict, dry_run)
            .err()
            .ok_or("conflicted import succeeded")?;
        assert_eq!(error.code, crate::ErrorCode::ImportConflict);
        assert_eq!(error.data.get("numbers"), Some(&json!([1, 2, 3])));
        for (a, b) in [
            (json!({"parent":"missing"}), json!({})),
            (json!({"blocked_by":["b"]}), json!({"blocked_by":["a"]})),
            (json!({"parent":"b"}), json!({"parent":"a"})),
            (
                json!({"parent":"root","position":2}),
                json!({"parent":"root","position":2}),
            ),
            (
                json!({"parent":"root","position":3}),
                json!({"parent":"root"}),
            ),
            (json!({"parent":"root","position":0}), json!({})),
            (json!({"labels":["unknown"]}), json!({})),
        ] {
            let doc = snapshot(
                &[json!({"name":"provisional"})],
                &[issue("root", json!({})), issue("a", a), issue("b", b)],
            );
            assert!(
                f.import(&doc, dry_run)
                    .is_err_and(|e| e.code == crate::ErrorCode::Invalid),
                "{doc}"
            );
        }
        assert_eq!(f.store.issues(project)?, original);
        assert_eq!(f.store.labels(project)?, []);
        assert_eq!(f.history()?, history);
    }
    Ok(())
}

#[test]
fn insertion_among_existing_children_keeps_unspecified_siblings_in_order() -> TestResult {
    let f = Fixture::new()?;
    let root = || issue("root", json!({}));
    f.import(
        &snapshot(&[], &[root(), issue("old", json!({"parent":"root"}))]),
        false,
    )?;
    let document = snapshot(
        &[],
        &[
            issue("late", json!({"parent":"root","position":4})),
            issue(
                "append",
                json!({"parent":"root","blocked_by":["root","root"]}),
            ),
            root(),
            issue("early", json!({"parent":"root","position":1})),
            issue("last", json!({"parent":"root"})),
        ],
    );
    f.import(&document, false)?;
    let parent = f.store.view(&f.cwd, None, "1")?;
    assert!(
        parent
            .children
            .iter()
            .map(|c| c.title.as_str())
            .eq(["early", "old", "append", "late", "last"])
    );
    Ok(())
}

#[test]
fn identity_is_scoped_to_the_project_and_ambiguous_matches_are_invalid() -> TestResult {
    let mut f = Fixture::new()?;
    let project = f.store.project(&f.cwd, None)?;
    let other = f
        .store
        .init(&f.sandbox.root().join("home"), Some("Other"), "owner")?
        .id;
    let reference = |key: &str| json!({"system":"pr","key":key});
    let create = |name: &str, keys: &[&str]| {
        issue(
            name,
            json!({"refs": keys.iter().map(|k| reference(k)).collect::<Vec<_>>()}),
        )
    };
    let doc = snapshot(
        &[],
        &[
            create("one", &["1", "shared"]),
            create("two", &["3", "shared"]),
        ],
    );
    f.store.import(
        other,
        "operator".into(),
        serde_json::to_vec(&doc)?.as_slice(),
        false,
    )?;
    f.import(&snapshot(&[], &[create("one", &["1", "shared"])]), false)?;
    f.import(&snapshot(&[], &[create("two", &["3", "shared"])]), false)?;
    assert_eq!(f.store.issues(other)?.len(), 2);
    assert_eq!(f.store.issues(project)?.len(), 2);
    for number in ["1", "2"] {
        let issue = f.store.view(&f.cwd, None, number)?;
        let keys = &issue.external_refs;
        assert!(keys.iter().any(|r| r.key == "shared"), "{number}: {keys:?}");
    }
    let aliases = snapshot(&[], &[create("different-handle", &["1", "absent"])]);
    assert_eq!(
        f.import(&aliases, false)?.get("mapping"),
        Some(&json!({"different-handle":1}))
    );
    // The shared link can itself become an imported Issue's source.
    f.store.rebuild()?;
    let linked = snapshot(&[], &[create("blocker", &["shared"])]);
    assert_eq!(
        f.import(&linked, false)?.get("created"),
        Some(&json!([{"ref":"blocker","number":3}]))
    );
    assert_eq!(
        f.import(&linked, false)?.get("skipped"),
        Some(&json!([{"ref":"blocker","number":3}]))
    );
    let refs = crate::RelationEdit {
        add_refs: vec!["pr:another-manual".parse()?, "pr:manual".parse()?],
        ..Default::default()
    };
    for title in ["First manual Issue", "Second manual Issue"] {
        f.store
            .create_with(project, "owner", title.into(), String::new(), &[], &refs)?;
    }
    let history = f.history()?;
    let ambiguous = snapshot(&[], &[create("ambiguous", &["manual"])]);
    assert!(
        f.import(&ambiguous, false)
            .is_err_and(|e| e.code == crate::ErrorCode::Invalid)
    );
    assert_eq!(f.history()?, history);
    Ok(())
}

#[test]
fn issue_derived_labels_follow_only_new_issues_in_the_transaction() -> TestResult {
    let f = Fixture::new()?;
    f.import(&snapshot(&[], &[issue("old", json!({}))]), false)?;
    let doc = snapshot(
        &[json!({"name":"Skipped"}), json!({"name":"Fresh"})],
        &[
            issue("old", json!({"labels":["skipped"]})),
            issue("new", json!({"labels":["fresh"]})),
        ],
    );
    let bytes = serde_json::to_vec(&doc)?;
    let import = || {
        f.store.import(
            f.store.project(&f.cwd, None)?,
            "operator".into(),
            crate::ImportInput::IssueLabels(bytes.as_slice()),
            false,
        )
    };
    assert_eq!(import()?.labels, ["Fresh"]);
    let history = f.history()?;
    assert_eq!(import()?.labels, Vec::<String>::new());
    assert_eq!(f.history()?, history);
    Ok(())
}

#[test]
fn label_only_import_has_one_summary_and_number_exhaustion_is_atomic() -> TestResult {
    let mut f = Fixture::new()?;
    let project = f.store.project(&f.cwd, None)?;
    let labels = snapshot(&[json!({"name":"  New  "})], &[]);
    assert_eq!(
        f.import(&labels, false)?.get("labels"),
        Some(&json!(["New"]))
    );
    let history = f.history()?;
    let [_, label, summary] = history.as_slice() else {
        return Err("expected Label and import events".into());
    };
    assert_eq!(label.actor, "operator");
    assert_eq!(label.import, summary.import);
    assert!(summary.import.is_some());
    assert_eq!(
        serde_json::to_value(&summary.kind)?,
        json!({"kind":"imported","source":"tracker","created":0,"skipped":0,"issue":null})
    );
    assert_eq!(f.import(&labels, false)?.get("labels"), Some(&json!([])));
    assert_eq!(f.history()?, history);
    let full = snapshot(&[], &[issue("end", json!({"number": i64::MAX}))]);
    f.import(&full, false)?;
    assert!(
        f.import(&snapshot(&[], &[issue("auto", json!({}))]), false)
            .is_err_and(|e| e.code == crate::ErrorCode::Invalid)
    );
    assert!(
        f.store
            .create(project, "actor", "new".into(), String::new())
            .is_err_and(|e| e.code == crate::ErrorCode::Invalid)
    );
    Ok(())
}

#[test]
fn invalid_snapshot_hints_identify_the_input_to_correct() -> TestResult {
    let f = Fixture::new()?;
    for (doc, field) in [
        (
            snapshot(&[], &[issue("a", json!({"labels":["unknown"]}))]),
            "labels",
        ),
        (
            snapshot(&[], &[issue("a", json!({"parent":"missing"}))]),
            "parent",
        ),
        (
            snapshot(&[json!({"name":"bad","color":"a\nb"})], &[]),
            "color",
        ),
        (snapshot(&[], &[issue("a", json!({"title":""}))]), "title"),
        (
            snapshot(
                &[],
                &[issue("a", json!({"refs":[{"system":"INVALID","key":"a"}]}))],
            ),
            "refs",
        ),
        (
            snapshot(&[], &[issue("a", json!({"parent":"a"}))]),
            "parent",
        ),
        (
            snapshot(&[], &[issue("a", json!({"blocked_by":["a"]}))]),
            "blocked_by",
        ),
        (
            snapshot(
                &[],
                &[
                    issue("a", json!({})),
                    issue("b", json!({"parent":"a","position":2})),
                ],
            ),
            "position",
        ),
    ] {
        let error = f
            .import(&doc, false)
            .err()
            .ok_or("invalid snapshot accepted")?;
        let hint = error.hint.ok_or("missing snapshot hint")?;
        assert!(hint.contains(field) && hint.contains("snapshot"), "{hint}");
    }
    Ok(())
}

#[test]
fn a_store_failure_while_recording_relations_rolls_back_created_issues() -> TestResult {
    let f = Fixture::new()?;
    f.store.conn.execute_batch("CREATE TRIGGER reject_ref BEFORE INSERT ON external_refs BEGIN SELECT RAISE(ABORT, 'write failed'); END;")?;
    let doc = snapshot(
        &[],
        &[issue("first", json!({})), issue("second", json!({}))],
    );
    let error = f.import(&doc, false).err().ok_or("Store failure hidden")?;
    assert_eq!(error.code, crate::ErrorCode::Internal);
    assert_eq!(error.hint, None);
    assert_eq!(f.history()?.len(), 1);
    Ok(())
}

#[test]
fn source_timestamps_are_stored_in_utc_and_ordered_by_instant() -> TestResult {
    let f = Fixture::new()?;
    let comment = |at: &str, body: &str| json!({"at":at,"author":"reviewer","body":body});
    let doc = snapshot(
        &[],
        &[issue(
            "dates",
            json!({"comments":[
                // Text order differs from time order across offsets and below a millisecond.
                comment("2020-01-01T02:00:00.0005+02:00", "last"),
                comment("2020-01-01t00:00:00.0004z", "first"),
                comment("2020-01-01T01:00:00.0004+01:00", "same instant"),
            ]}),
        )],
    );
    f.import(&doc, false)?;
    let imported = f.store.view(&f.cwd, None, "1")?;
    assert_eq!(imported.updated_at, "2020-01-01T00:00:00.000Z");
    assert!(imported.comments.iter().map(|c| c.body.as_str()).eq([
        "first",
        "same instant",
        "last"
    ]));
    assert!(
        imported
            .comments
            .iter()
            .all(|c| c.at == "2020-01-01T00:00:00.000Z")
    );
    Ok(())
}

#[test]
fn the_event_log_accepts_only_store_times() -> TestResult {
    let f = Fixture::new()?;
    let insert = |at: &str| {
        f.store.conn.execute(
            "INSERT INTO events (id, project_id, at, actor, payload) VALUES (?1, ?2, ?3, 'a', '{}')",
            rusqlite::params![uuid::Uuid::now_v7(), uuid::Uuid::nil(), at],
        )
    };
    for at in [
        "2020-01-01T03:00:00+03:00",
        "2020-01-01T00:00:00Z",
        "2020-01-01T00:00:00.0004Z",
        "2020-01-01t00:00:00.000z",
    ] {
        assert!(insert(at).is_err(), "{at}");
    }
    insert(crate::event::StoreTime::now().as_str())?;
    Ok(())
}
