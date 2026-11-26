use std::sync::atomic::{AtomicUsize, Ordering};

use birka_testkit::Sandbox;
use proptest::{
    prelude::*,
    test_runner::{Config, RngSeed, TestCaseResult, TestRunner},
};
use proptest_state_machine::ReferenceStateMachine;
use uuid::Uuid;

use crate::{Issue, Project, Store, event::Event};

/// Domain rules in memory, without SQL or core code. Issue ids are random by
/// design, so the model leaves them out and replay checks that they survive.
#[derive(Clone, Debug, Default)]
struct Model {
    project: Option<String>,
    issues: Vec<ModelIssue>,
}

/// An Issue as the model sees it: number, title, body and author.
type ModelIssue = (i64, String, String, String);

impl Model {
    fn next_number(&self) -> i64 {
        self.issues.last().map_or(1, |issue| issue.0 + 1)
    }
}

impl ReferenceStateMachine for Model {
    type State = Self;
    /// The Actor and the Event the step should record.
    type Transition = (String, Event);

    fn init_state() -> BoxedStrategy<Self> {
        Just(Self::default()).boxed()
    }

    fn transitions(model: &Self) -> BoxedStrategy<Self::Transition> {
        let event = if let Some(old_name) = model.project.clone() {
            let number = model.next_number();
            prop_oneof![
                ("[a-zA-Z0-9]{1,24}", "(?s).{0,32}").prop_map(move |(title, body)| {
                    Event::IssueCreated {
                        // The Store allocates the id, and the model ignores it.
                        id: Uuid::nil(),
                        number,
                        title,
                        body,
                    }
                }),
                "[A-Za-z]{1,12}".prop_map(move |name| Event::ProjectRenamed {
                    old_name: old_name.clone(),
                    name,
                }),
            ]
            .boxed()
        } else {
            "[A-Za-z]{1,12}"
                .prop_map(|name| Event::ProjectCreated { name })
                .boxed()
        };
        ("actor-[0-9]{1,3}", event).boxed()
    }

    fn preconditions(model: &Self, (_, event): &Self::Transition) -> bool {
        match event {
            Event::ProjectCreated { .. } => model.project.is_none(),
            Event::IssueCreated { number, .. } => {
                model.project.is_some() && *number == model.next_number()
            }
            // Renaming to the same name records nothing, so it is not a step.
            Event::ProjectRenamed { old_name, name } => {
                model.project.as_ref() == Some(old_name) && name != old_name
            }
        }
    }

    fn apply(mut model: Self, (actor, event): &Self::Transition) -> Self {
        match event {
            Event::ProjectCreated { name } | Event::ProjectRenamed { name, .. } => {
                model.project = Some(name.clone());
            }
            Event::IssueCreated {
                id: _,
                number,
                title,
                body,
            } => model
                .issues
                .push((*number, title.clone(), body.clone(), actor.clone())),
        }
        model
    }
}

type Projection = Vec<(Project, Vec<Issue>)>;

fn projection(store: &Store) -> crate::Result<Projection> {
    store
        .projects()?
        .into_iter()
        .map(|project| {
            let issues = store.issues(project.id)?;
            Ok((project, issues))
        })
        .collect()
}

fn check_model(projection: &Projection, model: &Model) -> TestCaseResult {
    let projects: Vec<_> = projection.iter().map(|(p, _)| p.name.clone()).collect();
    prop_assert_eq!(projects, Vec::from_iter(model.project.clone()));
    let issues: Vec<ModelIssue> = projection
        .iter()
        .flat_map(|(_, issues)| issues)
        .map(|i| (i.number, i.title.clone(), i.body.clone(), i.author.clone()))
        .collect();
    prop_assert_eq!(&issues, &model.issues);
    Ok(())
}

/// Runs one generated sequence against a fresh Store. After every step the
/// projection must match the model and survive a replay of all events.
fn check_sequence(
    mut model: Model,
    steps: Vec<(String, Event)>,
    seen: Option<&AtomicUsize>,
) -> TestCaseResult {
    let sandbox = Sandbox::new()?;
    let cwd = sandbox.root().join("project");
    let mut store = Store::open(&sandbox.root().join("data"))?;
    for (recorded, step) in (1..).zip(steps) {
        // Tells the shrinker which prefix ran, including a failing step.
        if let Some(seen) = seen {
            seen.fetch_add(1, Ordering::SeqCst);
        }
        let (actor, event) = &step;
        match event {
            Event::ProjectCreated { name } => {
                store.init(&cwd, Some(name), actor)?;
            }
            Event::IssueCreated { title, body, .. } => {
                let project = store.project(&cwd, None)?;
                store.create(project, actor, title.clone(), body.clone())?;
            }
            Event::ProjectRenamed { old_name, name } => {
                store.rename_project(old_name, name, actor)?;
            }
        }
        model = Model::apply(model, &step);
        let live = projection(&store)?;
        check_model(&live, &model)?;
        prop_assert_eq!(store.rebuild()?, recorded);
        prop_assert_eq!(projection(&store)?, live);
    }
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
