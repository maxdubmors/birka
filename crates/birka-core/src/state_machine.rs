use std::{
    collections::{BTreeMap, BTreeSet, btree_map::Entry},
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
    AssigneeChange, CloseReason, ErrorCode, ExternalRef, Issue, IssueChange, IssueEdit, Label,
    LabelChanges, LabelEdit, ListQuery, MoveTo, ParentChange, Project, RelationEdit, Store,
    event::{Event, IssueEdited},
};

mod claims;
mod external_refs;
mod label_tests;
mod relations;

/// Domain rules in memory, without SQL or core code. Issue ids are random by
/// design, so the model leaves them out and replay checks that they survive.
#[derive(Clone, Debug, Default)]
struct Model {
    project: Option<String>,
    archived: bool,
    display_names: BTreeMap<String, String>,
    labels: BTreeMap<String, Label>,
    issues: BTreeMap<i64, ModelIssue>,
    recorded: u64,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct ModelIssue {
    title: String,
    body: String,
    author: String,
    revision: u64,
    reason: Option<String>,
    assignee: Option<String>,
    labels: BTreeSet<String>,
    comments: Vec<(String, String)>,
    children: Vec<i64>,
    blockers: BTreeSet<i64>,
    external_refs: BTreeMap<(String, String), Option<String>>,
}

impl ModelIssue {
    /// Attaches a new pair; an attached pair keeps its first URL.
    fn add_external_ref(&mut self, reference: &ExternalRef) -> bool {
        match self.external_refs.entry(ref_pair(reference)) {
            Entry::Vacant(entry) => {
                entry.insert(reference.url.clone());
                true
            }
            Entry::Occupied(_) => false,
        }
    }

    fn reopen(&mut self) -> bool {
        if self.reason.take().is_none() {
            return false;
        }
        self.assignee = None;
        true
    }
}

fn ref_pair(reference: &ExternalRef) -> (String, String) {
    (reference.system.clone(), reference.key.clone())
}

impl Model {
    /// Renames (`Some`) or deletes (`None`) a Label on every Issue and reports
    /// whether the vocabulary changed.
    fn replace_label(&mut self, old_name: &str, new: Option<&Label>) -> bool {
        for issue in self.issues.values_mut() {
            if issue.labels.remove(old_name)
                && let Some(label) = new
            {
                issue.labels.insert(label.name.clone());
            }
        }
        let prior = self.labels.remove(old_name);
        if let Some(label) = new {
            self.labels.insert(label.name.clone(), label.clone());
        }
        prior.as_ref() != new
    }

    fn next_number(&self) -> i64 {
        self.issues.last_key_value().map_or(1, |(n, _)| n + 1)
    }

    fn location(&self, number: i64) -> Option<(i64, i64)> {
        self.issues.iter().find_map(|(&parent, issue)| {
            (1..)
                .zip(&issue.children)
                .find_map(|(pos, &n)| (n == number).then_some((parent, pos)))
        })
    }

    fn would_cycle(&self, step: &Step) -> bool {
        let (start, target, tree) = match step.event {
            Event::ParentChanged {
                parent: Some(_), ..
            } => (step.number, step.related, true),
            Event::BlockerAdded { .. } => (step.related, step.number, false),
            _ => return false,
        };
        let mut pending = vec![start];
        let mut seen = BTreeSet::new();
        while let Some(n) = pending.pop() {
            if n == target {
                return true;
            }
            if seen.insert(n)
                && let Some(issue) = self.issues.get(&n)
            {
                if tree {
                    pending.extend(&issue.children);
                } else {
                    pending.extend(&issue.blockers);
                }
            }
        }
        false
    }

    fn frontier(&self, map: i64) -> Vec<i64> {
        let Some(parent) = self.issues.get(&map) else {
            return vec![];
        };
        parent
            .children
            .iter()
            .copied()
            .filter(|child| {
                self.issues.get(child).is_some_and(|i| {
                    i.reason.is_none()
                        && i.assignee.is_none()
                        && i.blockers.iter().all(|b| {
                            self.issues
                                .get(b)
                                .is_some_and(|blocker| blocker.reason.is_some())
                        })
                })
            })
            .collect()
    }

    fn target_number(&self, step: &Step) -> Result<i64, ErrorCode> {
        if self.archived
            && !matches!(
                step.event,
                Event::ProjectArchived | Event::ProjectUnarchived
            )
        {
            return Err(ErrorCode::ProjectArchived);
        }
        if self.would_cycle(step) {
            return Err(ErrorCode::Invalid);
        }
        if step.claim_next {
            return self
                .frontier(step.number)
                .first()
                .copied()
                .ok_or(ErrorCode::FrontierEmpty);
        }
        if matches!(step.event, Event::IssueClaimed { .. })
            && self
                .issues
                .get(&step.number)
                .is_some_and(|i| i.reason.is_some() || i.assignee.is_some())
        {
            return Err(ErrorCode::ClaimConflict);
        }
        Ok(step.number)
    }

    fn set_parent(&mut self, n: i64, parent: Option<i64>) -> bool {
        let old = self.location(n).map(|(p, _)| p);
        if old == parent {
            return false;
        }
        if let Some(i) = old.and_then(|p| self.issues.get_mut(&p)) {
            i.children.retain(|&child| child != n);
        }
        if let Some(i) = parent.and_then(|p| self.issues.get_mut(&p)) {
            i.children.push(n);
        }
        true
    }

    fn move_child(&mut self, n: i64, to: i64) -> bool {
        let Some((parent, from)) = self.location(n) else {
            return false;
        };
        if from == to {
            return false;
        }
        let Some(issue) = self.issues.get_mut(&parent) else {
            return false;
        };
        issue.children.retain(|&child| child != n);
        let slot = (1..)
            .zip(&issue.children)
            .take_while(|&(pos, _)| pos < to)
            .count();
        issue.children.insert(slot, n);
        true
    }

    fn move_target(&self, number: i64, position: i64) -> MoveTo {
        if position == 1 {
            return MoveTo::First;
        }
        let next = self
            .location(number)
            .and_then(|(p, _)| self.issues.get(&p))
            .and_then(|p| {
                (1..)
                    .zip(p.children.iter().filter(|&&n| n != number))
                    .find_map(|(pos, n)| (pos == position).then_some(n))
            });
        next.map_or(MoveTo::Last, |n| MoveTo::Before(n.to_string()))
    }
}

// Numbers select the target and related Issue. The Store assigns all real UUIDs.
#[derive(Clone, Debug)]
struct Step {
    actor: String,
    number: i64,
    related: i64,
    claim_next: bool,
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
    let reference = ("[ab]", "[xy]", prop::option::of("[12]"))
        .prop_map(|(system, key, url)| ExternalRef { system, key, url });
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
                edit: IssueEdited {
                    title,
                    body,
                    labels
                }
            }
        ),
        prop_oneof![Just(CloseReason::Completed), Just(CloseReason::NotPlanned)]
            .prop_map(move |reason| Event::IssueClosed { id, reason }),
        Just(Event::IssueReopened { id }),
        Just(Event::IssueClaimed { id }),
        prop::option::of("worker-[ab]")
            .prop_map(move |assignee| Event::AssigneeChanged { id, assignee }),
        Just(Event::ParentChanged {
            id,
            parent: Some(id)
        }),
        Just(Event::ParentChanged { id, parent: None }),
        Just(Event::BlockerAdded { id, blocker: id }),
        Just(Event::BlockerRemoved { id, blocker: id }),
        reference
            .clone()
            .prop_map(move |reference| Event::ExternalRefAdded {
                id,
                reference,
                related_only: false
            }),
        reference.prop_map(move |reference| Event::ExternalRefRemoved { id, reference }),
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
        existing
            .clone()
            .prop_map(|name| Event::LabelDeleted { name }),
        (existing, "[abc]", "[xy]").prop_map(|(old_name, name, description)| Event::LabelEdited {
            old_name,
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
                1 => Just((0, Event::ProjectArchived)),
                1 => Just((0, Event::ProjectUnarchived)),
                2 => ("actor-[12]", prop::option::of("[AB]")).prop_map(|(actor, display_name)| (0,
                    Event::ActorDisplayNameSet { actor, display_name, source: "explicit".into() })),
                2 => vocabulary_changes(model).prop_map(|event| (0, event)),
                1 => "[ab]".prop_map(|source| (0, Event::Imported { source, created: 1, skipped: 0 })),
            ];
            if number > 1 {
                let basic =
                    prop_oneof![2 => create_or_rename, 5 => (1..number, issue_changes(model))]
                        .boxed();
                let mut moves = Vec::new();
                for parent in model.issues.values() {
                    for &child in &parent.children {
                        for (position, _) in (1..).zip(&parent.children) {
                            moves.push((
                                child,
                                Event::IssueMoved {
                                    id: Uuid::nil(),
                                    parent: Uuid::nil(),
                                    position,
                                },
                            ));
                        }
                    }
                }
                if moves.is_empty() {
                    basic
                } else {
                    prop_oneof![4 => basic, 1 => prop::sample::select(moves)].boxed()
                }
            } else {
                create_or_rename.boxed()
            }
        } else {
            "[A-Za-z]{1,12}"
                .prop_map(|name| (0, Event::ProjectCreated { name }))
                .boxed()
        };
        (
            "actor-[12]",
            operation,
            1..model.next_number().max(2),
            any::<bool>(),
        )
            .prop_map(|(actor, (number, event), related, next)| Step {
                actor,
                number,
                related,
                claim_next: next && matches!(event, Event::IssueClaimed { .. }),
                event,
            })
            .boxed()
    }

    fn preconditions(model: &Self, step: &Step) -> bool {
        match &step.event {
            Event::ProjectCreated { .. } => model.project.is_none(),
            Event::ActorDisplayNameSet { .. }
            | Event::Imported { .. }
            | Event::ProjectArchived
            | Event::ProjectUnarchived => model.project.is_some(),
            Event::LabelCreated { label } => {
                model.project.is_some()
                    && model
                        .labels
                        .get(&label.name)
                        .is_none_or(|existing| existing == label)
            }
            Event::LabelEdited { old_name, label } => {
                model.labels.contains_key(old_name)
                    && (old_name == &label.name || !model.labels.contains_key(&label.name))
            }
            Event::LabelDeleted { name } => model.labels.contains_key(name),
            Event::IssueCreated { number, labels, .. } => {
                model.project.is_some()
                    && *number == model.next_number()
                    && labels.iter().all(|name| model.labels.contains_key(name))
            }
            Event::ProjectRenamed { old_name, name } => {
                model.project.as_ref() == Some(old_name) && name != old_name
            }
            Event::IssueEdited { edit, .. } => {
                model.issues.contains_key(&step.number)
                    && edit
                        .labels
                        .add
                        .iter()
                        .chain(&edit.labels.remove)
                        .all(|name| model.labels.contains_key(name))
            }
            Event::IssueClaimed { .. }
            | Event::AssigneeChanged { .. }
            | Event::IssueClosed { .. }
            | Event::IssueReopened { .. }
            | Event::ExternalRefAdded { .. }
            | Event::ExternalRefRemoved { .. }
            | Event::CommentAdded { .. } => model.issues.contains_key(&step.number),
            Event::ParentChanged { .. }
            | Event::BlockerAdded { .. }
            | Event::BlockerRemoved { .. } => {
                model.issues.contains_key(&step.number) && model.issues.contains_key(&step.related)
            }
            Event::IssueMoved { position, .. } => model
                .location(step.number)
                .and_then(|(p, _)| model.issues.get(&p))
                .is_some_and(|p| (1..).zip(&p.children).any(|(pos, _)| pos == *position)),
        }
    }

    #[expect(clippy::too_many_lines, reason = "One arm per Event variant.")]
    fn apply(mut model: Self, step: &Step) -> Self {
        let Ok(number) = model.target_number(step) else {
            return model;
        };
        let recorded = match (&step.event, model.issues.get_mut(&number)) {
            (
                Event::ActorDisplayNameSet {
                    actor,
                    display_name,
                    ..
                },
                _,
            ) => match display_name {
                Some(name) => {
                    model
                        .display_names
                        .insert(actor.clone(), name.clone())
                        .as_ref()
                        != Some(name)
                }
                None => model.display_names.remove(actor).is_some(),
            },
            (Event::Imported { source, .. }, _) => {
                let key = ("tracker".to_owned(), source.clone());
                if model
                    .issues
                    .values()
                    .any(|i| i.external_refs.contains_key(&key))
                {
                    return model;
                }
                model.issues.insert(
                    model.next_number(),
                    ModelIssue {
                        title: source.clone(),
                        author: "source-author".into(),
                        revision: 1,
                        external_refs: BTreeMap::from([(key, None)]),
                        ..ModelIssue::default()
                    },
                );
                model.recorded += 2; // Issue creation and its external reference precede the run.
                true
            }
            (Event::LabelCreated { label }, _) => model
                .labels
                .insert(label.name.clone(), label.clone())
                .is_none(),
            (Event::LabelEdited { old_name, label }, _) => {
                model.replace_label(old_name, Some(label))
            }
            (Event::LabelDeleted { name }, _) => model.replace_label(name, None),
            (Event::ProjectCreated { name } | Event::ProjectRenamed { name, .. }, _) => {
                model.project = Some(name.clone());
                true
            }
            (Event::ProjectArchived, _) => !std::mem::replace(&mut model.archived, true),
            (Event::ProjectUnarchived, _) => std::mem::replace(&mut model.archived, false),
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
                        labels: labels.iter().cloned().collect(),
                        ..ModelIssue::default()
                    },
                );
                true
            }
            (
                Event::IssueEdited {
                    edit:
                        IssueEdited {
                            title,
                            body,
                            labels,
                        },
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
            (Event::IssueClaimed { .. }, Some(issue)) => {
                issue.assignee = Some(step.actor.clone());
                true
            }
            (Event::AssigneeChanged { assignee, .. }, Some(issue)) => {
                let changed = issue.assignee != *assignee;
                issue.assignee.clone_from(assignee);
                changed
            }
            (Event::IssueReopened { .. }, Some(issue)) => issue.reopen(),
            (Event::ParentChanged { parent, .. }, _) => {
                model.set_parent(step.number, parent.map(|_| step.related))
            }
            (Event::IssueMoved { position, .. }, _) => model.move_child(step.number, *position),
            (Event::BlockerAdded { .. }, Some(issue)) => issue.blockers.insert(step.related),
            (Event::BlockerRemoved { .. }, Some(issue)) => issue.blockers.remove(&step.related),
            (Event::ExternalRefAdded { reference, .. }, Some(issue)) => {
                issue.add_external_ref(reference)
            }
            (Event::ExternalRefRemoved { reference, .. }, Some(issue)) => {
                issue.external_refs.remove(&ref_pair(reference)).is_some()
            }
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

fn check_display_names(store: &Store, model: &Model) -> TestCaseResult {
    let names = store
        .conn
        .prepare("SELECT actor, display_name FROM actor_display_names")?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<BTreeMap<String, String>>>()?;
    prop_assert_eq!(&names, &model.display_names);
    Ok(())
}

fn check_model(projection: &[ProjectProjection], model: &Model) -> TestCaseResult {
    let projects: Vec<_> = projection
        .iter()
        .map(|p| (&p.project.name, p.project.archived))
        .collect();
    prop_assert_eq!(
        projects,
        Vec::from_iter(model.project.iter().map(|name| (name, model.archived)))
    );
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
        prop_assert_eq!(issue.claimed_at.is_some(), expected.assignee.is_some());
        let location = model.location(issue.number);
        prop_assert_eq!(
            issue.parent.as_ref().map(|p| p.number),
            location.map(|(p, _)| p)
        );
        prop_assert_eq!(issue.position, location.map(|(_, pos)| pos));
        let mut expected_edges = Vec::new();
        let mut open = 0;
        for &number in &expected.blockers {
            let state = model
                .issues
                .get(&number)
                .ok_or_else(|| TestCaseError::fail("unknown blocker"))?;
            let is_open = state.reason.is_none();
            open += u64::from(is_open);
            expected_edges.push((number, if is_open { "open" } else { "closed" }));
        }
        let actual_edges: Vec<_> = issue
            .blocked_by
            .iter()
            .map(|b| (b.issue.number, b.state.as_str()))
            .collect();
        prop_assert_eq!(actual_edges, expected_edges);
        prop_assert_eq!(issue.open_blockers, open);
        issues.insert(
            issue.number,
            ModelIssue {
                title: issue.title.clone(),
                body: issue.body.clone(),
                author: issue.author.clone(),
                revision: issue.revision,
                reason: issue.close_reason.clone(),
                assignee: issue.assignee.clone(),
                labels: issue.labels.iter().cloned().collect(),
                comments: issue
                    .comments
                    .iter()
                    .map(|c| (c.author.clone(), c.body.clone()))
                    .collect(),
                children: issue.children.iter().map(|c| c.issue.number).collect(),
                blockers: issue.blocked_by.iter().map(|b| b.issue.number).collect(),
                external_refs: issue
                    .external_refs
                    .iter()
                    .map(|r| (ref_pair(r), r.url.clone()))
                    .collect(),
            },
        );
    }
    prop_assert_eq!(&issues, &model.issues);
    Ok(())
}

#[expect(clippy::too_many_lines, reason = "One arm per Event variant.")]
fn run_step(store: &mut Store, cwd: &Path, step: &Step, model: &Model) -> crate::Result<()> {
    let actor = &step.actor;
    let change = match &step.event {
        Event::ActorDisplayNameSet {
            actor,
            display_name,
            ..
        } => {
            return store.set_display_name(
                store.project(cwd, None)?,
                actor.into(),
                display_name.as_deref().unwrap_or_default(),
            );
        }
        Event::Imported { source, .. } => {
            let json = serde_json::json!({
                "version":1, "source":"tracker", "labels":[], "issues":[{
                    "ref":source, "title":source, "body":"", "state":"open",
                    "created_at":"2020-01-01T00:00:00Z", "author":"source-author",
                    "labels":[], "blocked_by":[], "comments":[], "refs":[{"system":"tracker","key":source}]
                }]
            });
            let input = serde_json::to_vec(&json)?;
            return store
                .import(
                    store.project(cwd, None)?,
                    actor.into(),
                    input.as_slice(),
                    false,
                )
                .map(drop);
        }
        Event::ProjectCreated { name } => return store.init(cwd, Some(name), actor).map(drop),
        Event::ProjectArchived | Event::ProjectUnarchived => {
            let project = store.current_project(cwd, None)?.project;
            return store
                .set_project_archived(
                    &project.name,
                    matches!(step.event, Event::ProjectArchived),
                    actor,
                )
                .map(drop);
        }
        Event::LabelCreated { label } => {
            return store
                .create_label(store.project(cwd, None)?, actor, label.clone())
                .map(drop);
        }
        Event::LabelEdited { old_name, label } => {
            let edit = LabelEdit {
                name: Some(label.name.clone()),
                color: label.color.clone(),
                description: label.description.clone(),
            };
            return store
                .edit_label(store.project(cwd, None)?, actor, old_name, edit)
                .map(drop);
        }
        Event::LabelDeleted { name } => {
            return store.delete_label(store.project(cwd, None)?, actor, name);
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
                .create_with(
                    store.project(cwd, None)?,
                    actor,
                    title.clone(),
                    body.clone(),
                    labels,
                    &RelationEdit::default(),
                )
                .map(drop);
        }
        Event::IssueEdited { edit, .. } => IssueChange::Edit(Box::new(IssueEdit {
            title: edit.title.clone(),
            body: edit.body.clone(),
            if_revision: model.issues.get(&step.number).map(|i| i.revision),
            labels: edit.labels.clone(),
            ..IssueEdit::default()
        })),
        Event::IssueClaimed { .. } => {
            if step.claim_next {
                let map = step.number.to_string().parse()?;
                return store
                    .claim_next(store.project(cwd, None)?, map, actor.into())
                    .map(drop);
            }
            IssueChange::Claim
        }
        Event::AssigneeChanged { assignee, .. } => edit_assignee(
            assignee
                .clone()
                .map_or(AssigneeChange::Clear, AssigneeChange::Set),
        ),
        Event::IssueClosed { reason, .. } => IssueChange::Close {
            reason: *reason,
            comment: None,
        },
        Event::IssueReopened { .. } => IssueChange::Reopen { comment: None },
        Event::CommentAdded { body, .. } => IssueChange::Comment { body: body.clone() },
        Event::ParentChanged { parent, .. } => edit_relations(RelationEdit {
            parent: parent.map_or(ParentChange::Clear, |_| {
                ParentChange::Set(step.related.to_string())
            }),
            ..RelationEdit::default()
        }),
        Event::BlockerAdded { .. } => edit_relations(RelationEdit {
            add_blocked_by: vec![step.related.to_string()],
            ..RelationEdit::default()
        }),
        Event::BlockerRemoved { .. } => edit_relations(RelationEdit {
            remove_blocked_by: vec![step.related.to_string()],
            ..RelationEdit::default()
        }),
        Event::ExternalRefAdded { reference, .. } => edit_relations(RelationEdit {
            add_refs: vec![reference.clone()],
            ..RelationEdit::default()
        }),
        Event::ExternalRefRemoved { reference, .. } => edit_relations(RelationEdit {
            remove_refs: vec![reference.clone()],
            ..RelationEdit::default()
        }),
        Event::IssueMoved { position, .. } => {
            IssueChange::Move(model.move_target(step.number, *position))
        }
    };
    let target = store.issue_target(cwd, None, &step.number.to_string())?;
    store.change_issue(&target, actor, change).map(drop)
}

fn edit_relations(relations: RelationEdit) -> IssueChange {
    IssueChange::Edit(Box::new(IssueEdit {
        relations,
        ..IssueEdit::default()
    }))
}

fn edit_assignee(assignee: AssigneeChange) -> IssueChange {
    IssueChange::Edit(Box::new(IssueEdit {
        assignee,
        ..IssueEdit::default()
    }))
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
        let outcome = run_step(&mut store, &cwd, &step, &model);
        if let Err(code) = model.target_number(&step) {
            prop_assert_eq!(outcome.err().map(|e| e.code), Some(code));
        } else {
            outcome?;
        }
        model = Model::apply(model, &step);
        let live = projection(&store)?;
        check_model(&live, &model)?;
        check_display_names(&store, &model)?;
        for map in model.issues.keys() {
            let frontier = ListQuery::frontier(map.to_string().parse()?);
            prop_assert_eq!(
                store
                    .list(&cwd, None, &frontier)?
                    .iter()
                    .map(|i| i.fields.number)
                    .collect::<Vec<_>>(),
                model.frontier(*map)
            );
        }
        if !model.archived
            && matches!(
                step.event,
                Event::ActorDisplayNameSet { .. }
                    | Event::LabelCreated { .. }
                    | Event::LabelEdited { .. }
                    | Event::LabelDeleted { .. }
                    | Event::Imported { .. }
            )
        {
            // A retried rename or delete still uses the now-vacant original name.
            run_step(&mut store, &cwd, &step, &model)?;
            prop_assert_eq!(projection(&store)?, live.as_slice());
        }
        prop_assert_eq!(store.rebuild()?, model.recorded);
        prop_assert_eq!(projection(&store)?, live);
        check_display_names(&store, &model)?;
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
    let edit = |title: &str, body: &str, if_revision| {
        IssueChange::Edit(Box::new(IssueEdit {
            title: Some(title.into()),
            body: Some(body.into()),
            if_revision,
            ..IssueEdit::default()
        }))
    };
    for title in [" ", "one\ntwo"] {
        let rejected = store.change_issue(&target, "writer", edit(title, "Late", None));
        assert_eq!(
            rejected.err().map(|e| e.code),
            Some(crate::ErrorCode::Invalid)
        );
    }
    assert_eq!(store.read_issue(&target)?, original);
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
    assert_eq!(store.read_issue(&target)?, edited);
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
    assert_eq!(store.read_issue(&target)?, both);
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
