use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    sync::atomic::{AtomicUsize, Ordering},
};

use birka_testkit::Sandbox;
use proptest::{
    prelude::*,
    test_runner::{Config, RngSeed, TestCaseResult, TestRunner},
};
use proptest_state_machine::ReferenceStateMachine;
use uuid::Uuid;

use crate::{
    CloseReason, Issue, IssueChange, Label, LabelChanges, LabelEdit, Project, Store, event::Event,
};

mod label_tests;

/// Domain rules in memory, without SQL or core code. Issue ids are random by
/// design, so the model leaves them out and replay checks that they survive.
#[derive(Clone, Debug, Default)]
struct Model {
    project: Option<String>,
    labels: BTreeMap<String, Label>,
    issues: BTreeMap<i64, ModelIssue>,
    recorded: u64,
}

#[derive(Clone, Debug, PartialEq)]
struct ModelIssue {
    title: String,
    body: String,
    author: String,
    revision: u64,
    reason: Option<String>,
    labels: BTreeSet<String>,
    comments: Vec<(String, String)>,
}

impl Model {
    fn next_number(&self) -> i64 {
        self.issues.last_key_value().map_or(1, |(n, _)| n + 1)
    }
}

// The number selects the target of an Issue change. The Store assigns all real UUIDs.
#[derive(Clone, Debug)]
struct Step {
    actor: String,
    number: i64,
    event: Event,
}

fn some_labels(model: &Model) -> impl Strategy<Value = Vec<String>> + use<> {
    prop::sample::subsequence(
        Vec::from_iter(model.labels.keys().cloned()),
        0..=model.labels.len(),
    )
}

fn issue_changes(model: &Model) -> BoxedStrategy<Event> {
    let id = Uuid::nil();
    let labels = (some_labels(model), any::<bool>()).prop_map(|(names, adding)| {
        if adding {
            LabelChanges {
                add: names,
                remove: vec![],
            }
        } else {
            LabelChanges {
                add: vec![],
                remove: names,
            }
        }
    });
    prop_oneof![
        (prop::option::of("[AB]"), prop::option::of("[xy]?"), labels).prop_map(
            move |(title, body, labels)| Event::IssueEdited {
                id,
                title,
                body,
                labels
            }
        ),
        prop_oneof![Just(CloseReason::Completed), Just(CloseReason::NotPlanned)]
            .prop_map(move |reason| Event::IssueClosed { id, reason }),
        Just(Event::IssueReopened { id }),
        "[xy]".prop_map(move |body| Event::CommentAdded {
            issue_id: id,
            id,
            body,
            standalone: true,
        }),
    ]
    .boxed()
}

fn vocabulary_changes(model: &Model) -> BoxedStrategy<Event> {
    let create = "[abc]".prop_map(|name| Event::LabelCreated {
        label: Label {
            name,
            color: None,
            description: None,
        },
    });
    if model.labels.is_empty() {
        return create.boxed();
    }
    let existing = prop::sample::select(Vec::from_iter(model.labels.keys().cloned()));
    prop_oneof![
        create,
        existing.clone().prop_map(|key| Event::LabelDeleted { key }),
        (existing, "[abc]", "[xy]").prop_map(|(key, name, description)| Event::LabelEdited {
            key,
            label: Label {
                name,
                color: Some("red".into()),
                description: Some(description)
            }
        }),
    ]
    .boxed()
}

impl ReferenceStateMachine for Model {
    type State = Self;
    type Transition = Step;

    fn init_state() -> BoxedStrategy<Self> {
        Just(Self::default()).boxed()
    }

    fn transitions(model: &Self) -> BoxedStrategy<Step> {
        let operation = if let Some(old_name) = model.project.clone() {
            let number = model.next_number();
            let create_or_rename = prop_oneof![
                3 => ("[a-zA-Z0-9]{1,24}", "(?s).{0,32}", some_labels(model)).prop_map(move |(title, body, labels)| {
                    (number, Event::IssueCreated { id: Uuid::nil(), number, title, body, labels })
                }),
                1 => "[A-Za-z]{1,12}".prop_map(move |name| (0, Event::ProjectRenamed {
                    old_name: old_name.clone(), name,
                })),
                2 => vocabulary_changes(model).prop_map(|event| (0, event)),
            ];
            if number > 1 {
                prop_oneof![1 => create_or_rename, 3 => (1..number, issue_changes(model))].boxed()
            } else {
                create_or_rename.boxed()
            }
        } else {
            "[A-Za-z]{1,12}"
                .prop_map(|name| (0, Event::ProjectCreated { name }))
                .boxed()
        };
        ("actor-[12]", operation)
            .prop_map(|(actor, (number, event))| Step {
                actor,
                number,
                event,
            })
            .boxed()
    }

    fn preconditions(model: &Self, step: &Step) -> bool {
        match &step.event {
            Event::ProjectCreated { .. } => model.project.is_none(),
            Event::LabelCreated { label } => {
                model.project.is_some()
                    && model
                        .labels
                        .get(&label.name)
                        .is_none_or(|existing| existing == label)
            }
            Event::LabelEdited { key, label } => {
                model.labels.contains_key(key)
                    && (key == &label.name || !model.labels.contains_key(&label.name))
            }
            Event::LabelDeleted { key } => model.labels.contains_key(key),
            Event::IssueCreated { number, labels, .. } => {
                model.project.is_some()
                    && *number == model.next_number()
                    && labels.iter().all(|name| model.labels.contains_key(name))
            }
            Event::ProjectRenamed { old_name, name } => {
                model.project.as_ref() == Some(old_name) && name != old_name
            }
            Event::IssueEdited { labels, .. } => {
                model.issues.contains_key(&step.number)
                    && labels
                        .add
                        .iter()
                        .chain(&labels.remove)
                        .all(|name| model.labels.contains_key(name))
            }
            Event::IssueClosed { .. }
            | Event::IssueReopened { .. }
            | Event::CommentAdded { .. } => model.issues.contains_key(&step.number),
        }
    }

    fn apply(mut model: Self, step: &Step) -> Self {
        let recorded = match (&step.event, model.issues.get_mut(&step.number)) {
            (Event::LabelCreated { label }, _) => model
                .labels
                .insert(label.name.clone(), label.clone())
                .is_none(),
            (Event::LabelEdited { key, label }, _) => {
                for issue in model.issues.values_mut() {
                    if issue.labels.remove(key) {
                        issue.labels.insert(label.name.clone());
                    }
                }
                let prior = model.labels.remove(key);
                model.labels.insert(label.name.clone(), label.clone());
                prior.as_ref() != Some(label)
            }
            (Event::LabelDeleted { key }, _) => {
                for issue in model.issues.values_mut() {
                    issue.labels.remove(key);
                }
                model.labels.remove(key).is_some()
            }
            (Event::ProjectCreated { name } | Event::ProjectRenamed { name, .. }, _) => {
                model.project = Some(name.clone());
                true
            }
            (
                Event::IssueCreated {
                    number,
                    title,
                    body,
                    labels,
                    ..
                },
                _,
            ) => {
                model.issues.insert(
                    *number,
                    ModelIssue {
                        title: title.clone(),
                        body: body.clone(),
                        author: step.actor.clone(),
                        revision: 1,
                        reason: None,
                        labels: labels.iter().cloned().collect(),
                        comments: vec![],
                    },
                );
                true
            }
            (
                Event::IssueEdited {
                    title,
                    body,
                    labels,
                    ..
                },
                Some(issue),
            ) => {
                let new_title = title.as_ref().unwrap_or(&issue.title);
                let new_body = body.as_ref().unwrap_or(&issue.body);
                let changed = (&issue.title, &issue.body) != (new_title, new_body);
                issue.title = new_title.clone();
                issue.body = new_body.clone();
                issue.revision += u64::from(changed);
                let old_labels = issue.labels.clone();
                issue.labels.extend(labels.add.iter().cloned());
                for name in &labels.remove {
                    issue.labels.remove(name);
                }
                changed || old_labels != issue.labels
            }
            (Event::IssueClosed { reason, .. }, Some(issue)) => {
                let changed = issue.reason.is_none();
                issue.reason.get_or_insert_with(|| match reason {
                    CloseReason::Completed => "completed".into(),
                    CloseReason::NotPlanned => "not_planned".into(),
                });
                changed
            }
            (Event::IssueReopened { .. }, Some(issue)) => issue.reason.take().is_some(),
            (Event::CommentAdded { body, .. }, Some(issue)) => {
                let comment = (step.actor.clone(), body.clone());
                let changed = !issue.comments.contains(&comment);
                if changed {
                    issue.comments.push(comment);
                }
                changed
            }
            (_, None) => false,
        };
        model.recorded += u64::from(recorded);
        model
    }
}

#[derive(Debug, PartialEq)]
struct ProjectProjection {
    project: Project,
    labels: Vec<Label>,
    issues: Vec<Issue>,
}

fn projection(store: &Store) -> crate::Result<Vec<ProjectProjection>> {
    store
        .projects()?
        .into_iter()
        .map(|project| {
            let issues = store.issues(project.id)?;
            Ok(ProjectProjection {
                labels: store.labels(project.id)?,
                project,
                issues,
            })
        })
        .collect()
}

fn check_model(projection: &[ProjectProjection], model: &Model) -> TestCaseResult {
    let projects: Vec<_> = projection.iter().map(|p| p.project.name.clone()).collect();
    prop_assert_eq!(projects, Vec::from_iter(model.project.clone()));
    let labels: Vec<_> = projection.iter().flat_map(|p| &p.labels).collect();
    prop_assert_eq!(labels, Vec::from_iter(model.labels.values()));
    let mut issues = BTreeMap::new();
    for issue in projection.iter().flat_map(|p| &p.issues) {
        let expected = model
            .issues
            .get(&issue.number)
            .ok_or_else(|| TestCaseError::fail("unexpected Issue number"))?;
        prop_assert_eq!(
            issue.state,
            if expected.reason.is_some() {
                "closed"
            } else {
                "open"
            }
        );
        prop_assert_eq!(issue.closed_at.is_some(), expected.reason.is_some());
        issues.insert(
            issue.number,
            ModelIssue {
                title: issue.title.clone(),
                body: issue.body.clone(),
                author: issue.author.clone(),
                revision: issue.revision,
                reason: issue.close_reason.clone(),
                labels: issue.labels.iter().cloned().collect(),
                comments: issue
                    .comments
                    .iter()
                    .map(|c| (c.author.clone(), c.body.clone()))
                    .collect(),
            },
        );
    }
    prop_assert_eq!(&issues, &model.issues);
    Ok(())
}

fn run_step(store: &mut Store, cwd: &Path, step: &Step, model: &Model) -> crate::Result<()> {
    let actor = &step.actor;
    let change = match &step.event {
        Event::ProjectCreated { name } => return store.init(cwd, Some(name), actor).map(drop),
        Event::LabelCreated { label } => {
            return store
                .create_label(store.project(cwd, None)?, actor, label.clone())
                .map(drop);
        }
        Event::LabelEdited { key, label } => {
            let edit = LabelEdit {
                name: Some(label.name.clone()),
                color: label.color.clone(),
                description: label.description.clone(),
            };
            return store
                .edit_label(store.project(cwd, None)?, actor, key, edit)
                .map(drop);
        }
        Event::LabelDeleted { key } => {
            return store.delete_label(store.project(cwd, None)?, actor, key);
        }
        Event::ProjectRenamed { old_name, name } => {
            return store.rename_project(old_name, name, actor).map(drop);
        }
        Event::IssueCreated {
            title,
            body,
            labels,
            ..
        } => {
            return store
                .create_with_labels(
                    store.project(cwd, None)?,
                    actor,
                    title.clone(),
                    body.clone(),
                    labels,
                )
                .map(drop);
        }
        Event::IssueEdited {
            title,
            body,
            labels,
            ..
        } => IssueChange::Edit {
            title: title.clone(),
            body: body.clone(),
            if_revision: model.issues.get(&step.number).map(|i| i.revision),
            labels: labels.clone(),
        },
        Event::IssueClosed { reason, .. } => IssueChange::Close {
            reason: *reason,
            comment: None,
        },
        Event::IssueReopened { .. } => IssueChange::Reopen { comment: None },
        Event::CommentAdded { body, .. } => IssueChange::Comment { body: body.clone() },
    };
    let target = store.issue_target(cwd, None, &step.number.to_string())?;
    store.change_issue(&target, actor, change).map(drop)
}

/// Runs one generated sequence against a fresh Store. After every step the
/// projection must match the model and survive a replay of all events.
fn check_sequence(
    mut model: Model,
    steps: Vec<Step>,
    seen: Option<&AtomicUsize>,
) -> TestCaseResult {
    let sandbox = Sandbox::new()?;
    let cwd = sandbox.root().join("project");
    let mut store = Store::open(&sandbox.root().join("data"))?;
    for step in steps {
        // Tells the shrinker which prefix ran, including a failing step.
        if let Some(seen) = seen {
            seen.fetch_add(1, Ordering::SeqCst);
        }
        run_step(&mut store, &cwd, &step, &model)?;
        model = Model::apply(model, &step);
        let live = projection(&store)?;
        check_model(&live, &model)?;
        if matches!(
            step.event,
            Event::LabelCreated { .. } | Event::LabelEdited { .. } | Event::LabelDeleted { .. }
        ) {
            // A retried rename or delete still uses the now-vacant original name.
            run_step(&mut store, &cwd, &step, &model)?;
            prop_assert_eq!(projection(&store)?, live.as_slice());
        }
        prop_assert_eq!(store.rebuild()?, model.recorded);
        prop_assert_eq!(projection(&store)?, live);
    }
    Ok(())
}

#[test]
fn rejected_edits_and_retries_preserve_the_last_committed_issue()
-> Result<(), Box<dyn std::error::Error>> {
    let sandbox = Sandbox::new()?;
    let cwd = sandbox.root().join("project");
    let mut store = Store::open(&sandbox.root().join("data"))?;
    let project = store.init(&cwd, Some("Demo"), "owner")?;
    let original = store.create(project.id, "owner", "Original".into(), "Draft".into())?;
    let target = store.issue_target(&cwd, None, "Demo#1")?;
    let edit = |title: &str, body: &str, if_revision| IssueChange::Edit {
        title: Some(title.into()),
        body: Some(body.into()),
        if_revision,
        labels: LabelChanges::default(),
    };
    for title in [" ", "one\ntwo"] {
        let rejected = store.change_issue(&target, "writer", edit(title, "Late", None));
        assert_eq!(
            rejected.err().map(|e| e.code),
            Some(crate::ErrorCode::Invalid)
        );
    }
    assert_eq!(target.read(&store)?, original);
    let edited = store.change_issue(&target, "writer", edit("Revised", "Final", None))?;
    assert_eq!(edited.revision, 2);
    // Compare the revision even when this caller sends the current text.
    let conflict = store
        .change_issue(&target, "other", edit("Revised", "Final", Some(1)))
        .err()
        .ok_or("stale edit succeeded")?;
    assert_eq!(conflict.code, crate::ErrorCode::RevisionConflict);
    assert_eq!(conflict.data.get("revision"), Some(&serde_json::json!(2)));
    assert_eq!(
        store.change_issue(&target, "other", edit("Revised", "Final", Some(2)))?,
        edited
    );
    assert_eq!(store.rebuild()?, 3);
    assert_eq!(target.read(&store)?, edited);
    Ok(())
}

#[test]
fn a_state_change_records_its_comment_only_when_it_takes_effect()
-> Result<(), Box<dyn std::error::Error>> {
    let sandbox = Sandbox::new()?;
    let cwd = sandbox.root().join("project");
    let mut store = Store::open(&sandbox.root().join("data"))?;
    let project = store.init(&cwd, Some("Demo"), "owner")?;
    store.create(project.id, "owner", "Original".into(), String::new())?;
    let target = store.issue_target(&cwd, None, "1")?;
    let close = |reason| IssueChange::Close {
        reason,
        comment: Some("Done".into()),
    };
    for actor in ["", "alice\nforged"] {
        let rejected = store.change_issue(&target, actor, close(CloseReason::Completed));
        assert_eq!(
            rejected.err().map(|e| e.code),
            Some(crate::ErrorCode::Invalid)
        );
    }
    let blank = || Some(" \n".to_owned());
    for change in [
        IssueChange::Close {
            reason: CloseReason::Completed,
            comment: blank(),
        },
        IssueChange::Reopen { comment: blank() },
        IssueChange::Comment { body: " \n".into() },
    ] {
        let rejected = store.change_issue(&target, "alice", change);
        assert_eq!(
            rejected.err().map(|e| e.code),
            Some(crate::ErrorCode::Invalid)
        );
    }
    let closed = store.change_issue(&target, "alice", close("not_planned".parse()?))?;
    assert_eq!(closed.close_reason.as_deref(), Some("not_planned"));
    assert_eq!(closed.comments.len(), 1);
    let first = closed.comments.first().ok_or("missing close comment")?;
    assert_eq!(
        (first.author.as_str(), first.body.as_str()),
        ("alice", "Done")
    );
    assert_eq!(first.id.get_version_num(), 7);
    assert_eq!(closed.updated_at, first.at);
    assert_eq!(
        store.change_issue(&target, "bob", close("completed".parse()?))?,
        closed
    );
    let reopen = IssueChange::Reopen {
        comment: Some("More work".into()),
    };
    let opened = store.change_issue(&target, "bob", reopen.clone())?;
    assert_eq!(store.change_issue(&target, "alice", reopen)?, opened);
    assert_eq!(opened.revision, 1);
    assert!(opened.close_reason.is_none() && opened.closed_at.is_none());
    assert_eq!(opened.comments.len(), 2);
    let comment = |body: &str| IssueChange::Comment { body: body.into() };
    // A standalone comment can have the same text as a previous close explanation.
    store.change_issue(&target, "alice", comment("Done"))?;
    let both = store.change_issue(&target, "bob", comment("Done"))?;
    assert_eq!(both.comments.len(), 4);
    assert_eq!(store.change_issue(&target, "alice", comment("Done"))?, both);
    assert_eq!(store.rebuild()?, 8);
    assert_eq!(target.read(&store)?, both);
    Ok(())
}

#[test]
fn create_and_replay() -> Result<(), String> {
    let mut config = Config {
        failure_persistence: None,
        ..Config::default()
    };
    // Fix a random seed up front so that a failure can name it.
    if config.rng_seed == RngSeed::Random {
        config.rng_seed = RngSeed::Fixed(TestRunner::default().rng().next_u64());
    }
    TestRunner::new(config.clone())
        .run(
            &Model::sequential_strategy(2..12),
            |(model, steps, seen)| check_sequence(model, steps, seen.as_deref()),
        )
        .map_err(|error| {
            // On its own line: the harness prints the returned error with Debug escapes.
            eprintln!(
                "Repeat with: PROPTEST_RNG_SEED={} PROPTEST_CASES={} PROPTEST_RNG_ALGORITHM={} \
                 cargo test -p birka-core --lib state_machine::create_and_replay -- --exact",
                config.rng_seed, config.cases, config.rng_algorithm
            );
            error.to_string()
        })
}
