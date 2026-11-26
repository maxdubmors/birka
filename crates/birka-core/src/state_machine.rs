use std::sync::atomic::{AtomicUsize, Ordering};

use birka_testkit::Sandbox;
use proptest::{
    prelude::*,
    test_runner::{Config, RngSeed, TestCaseResult, TestRunner},
};
use proptest_state_machine::ReferenceStateMachine;
use uuid::Uuid;

use crate::{Issue, Project, Store, event::Event};

#[derive(Clone, Debug, Default)]
struct Model {
    project: Option<String>,
    issues: Vec<ExpectedIssue>,
}

#[derive(Clone, Debug)]
struct ExpectedIssue {
    id: Uuid,
    number: i64,
    title: String,
    body: String,
    author: String,
}

impl Model {
    fn next_number(&self) -> i64 {
        self.issues.last().map_or(1, |issue| issue.number + 1)
    }
}

impl ReferenceStateMachine for Model {
    type State = Self;
    type Transition = (String, Event);

    fn init_state() -> BoxedStrategy<Self> {
        Just(Self::default()).boxed()
    }

    fn transitions(model: &Self) -> BoxedStrategy<Self::Transition> {
        let event = if model.project.is_some() {
            let number = model.next_number();
            ("[a-zA-Z0-9]{1,24}", "(?s).{0,32}")
                .prop_map(move |(title, body)| Event::IssueCreated {
                    // Filled with the UUID allocated by create when the step runs.
                    id: Uuid::nil(),
                    number,
                    title,
                    body,
                })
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
        }
    }

    fn apply(mut model: Self, (actor, event): &Self::Transition) -> Self {
        match event {
            Event::ProjectCreated { name } => model.project = Some(name.clone()),
            Event::IssueCreated {
                id,
                number,
                title,
                body,
            } => model.issues.push(ExpectedIssue {
                id: *id,
                number: *number,
                title: title.clone(),
                body: body.clone(),
                author: actor.clone(),
            }),
        }
        model
    }
}

fn projection(store: &Store) -> crate::Result<Vec<(Project, Vec<Issue>)>> {
    store
        .projects()?
        .into_iter()
        .map(|project| {
            let issues = store.issues(project.id)?;
            Ok((project, issues))
        })
        .collect()
}

fn check_model(projection: &[(Project, Vec<Issue>)], model: &Model) -> TestCaseResult {
    let [(project, issues)] = projection else {
        return Err(TestCaseError::fail(format!(
            "Expected one Project, got {}",
            projection.len()
        )));
    };
    prop_assert_eq!(Some(&project.name), model.project.as_ref());
    prop_assert_eq!(issues.len(), model.issues.len());
    for (issue, expected) in issues.iter().zip(&model.issues) {
        prop_assert_eq!(issue.id, expected.id);
        prop_assert_eq!(issue.number, expected.number);
        prop_assert_eq!(&issue.title, &expected.title);
        prop_assert_eq!(&issue.body, &expected.body);
        prop_assert_eq!(&issue.author, &expected.author);
        prop_assert_eq!(issue.state, "open");
        prop_assert_eq!(issue.revision, 1);
    }
    Ok(())
}

fn check_sequence(
    mut model: Model,
    steps: Vec<(String, Event)>,
    seen: Option<&AtomicUsize>,
) -> TestCaseResult {
    let sandbox = Sandbox::new()?;
    let cwd = sandbox.root().join("project");
    let mut store = Store::open(&sandbox.root().join("data"))?;
    for (index, mut step) in steps.into_iter().enumerate() {
        // Tell the shrinker which prefix ran, including a failing step.
        if let Some(seen) = seen {
            seen.fetch_add(1, Ordering::SeqCst);
        }
        let (actor, event) = &mut step;
        match event {
            Event::ProjectCreated { name } => {
                store.init(&cwd, Some(name), actor)?;
            }
            Event::IssueCreated {
                id,
                number,
                title,
                body,
            } => {
                let project = store.project(&cwd, None)?;
                let issue = store.create(project, actor, title.clone(), body.clone())?;
                prop_assert_eq!(issue.number, *number);
                *id = issue.id;
            }
        }
        model = Model::apply(model, &step);
        let live = projection(&store)?;
        check_model(&live, &model)?;
        prop_assert_eq!(store.rebuild()?, u64::try_from(index)? + 1);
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
    let seed = match config.rng_seed {
        RngSeed::Random => TestRunner::default().rng().next_u64(),
        RngSeed::Fixed(seed) => seed,
    };
    config.rng_seed = RngSeed::Fixed(seed);
    eprintln!(
        "Repeat with: PROPTEST_RNG_SEED={seed} PROPTEST_CASES={} PROPTEST_RNG_ALGORITHM={} cargo test -p birka-core --lib state_machine::create_and_replay -- --exact",
        config.cases, config.rng_algorithm
    );
    TestRunner::new(config)
        .run(
            &Model::sequential_strategy(2..12),
            |(model, steps, seen)| check_sequence(model, steps, seen.as_deref()),
        )
        .map_err(|error| error.to_string())
}
