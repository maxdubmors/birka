use std::{
    error::Error,
    path::Path,
    sync::atomic::{AtomicUsize, Ordering},
};

use birka_testkit::Sandbox;
use proptest::{
    prelude::*,
    test_runner::{Config, RngSeed, TestRunner},
};
use proptest_state_machine::ReferenceStateMachine;
use serde_json::json;
use uuid::Uuid;

use super::Event;
use crate::{ErrorCode, Store};

// Exercise the event applier against the actual persisted log; leave local
// bindings in place while their Project foreign keys are being reconstructed.
fn replay(store: &mut Store, model: &Model) -> Result<(), Box<dyn Error>> {
    let tx = store.conn.transaction()?;
    tx.execute_batch("PRAGMA defer_foreign_keys = ON; DELETE FROM issues; DELETE FROM projects;")?;
    let mut kinds = Vec::new();
    let mut renames = Vec::new();
    {
        let mut stmt =
            tx.prepare("SELECT project_id, actor, at, payload FROM events ORDER BY seq")?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let event: Event = serde_json::from_str(row.get_ref(3)?.as_str()?)?;
            event.apply(
                &tx,
                row.get(0)?,
                row.get_ref(1)?.as_str()?.into(),
                row.get_ref(2)?.as_str()?,
            )?;
            match event {
                Event::ProjectCreated { .. } => kinds.push("init"),
                Event::IssueCreated { .. } => kinds.push("create"),
                Event::ProjectRenamed { old_name, name } => {
                    assert_eq!(row.get_ref(1)?.as_str()?, "renamer");
                    renames.push((old_name, name));
                }
                _ => return Err("Project operation changed an Issue".into()),
            }
        }
    }
    tx.commit()?;
    assert_eq!(kinds, ["init", "create"]);
    assert!(
        renames
            .iter()
            .map(|(old, new)| (old.as_str(), new.as_str()))
            .eq(model.renames.iter().copied()),
        "unexpected renames: {renames:?}, model: {model:?}"
    );
    Ok(())
}

#[derive(Clone, Copy, Debug)]
enum Step {
    Bind,
    Unbind,
    Rename(&'static str),
    /// Repeats the latest rename, as a client does after a lost response.
    Retry(&'static str),
}

#[derive(Clone, Debug)]
struct Model {
    name: &'static str,
    extra_bound: bool,
    renames: Vec<(&'static str, &'static str)>,
}

impl ReferenceStateMachine for Model {
    type State = Self;
    type Transition = Step;

    fn init_state() -> BoxedStrategy<Self> {
        Just(Self {
            name: "First",
            extra_bound: false,
            renames: vec![],
        })
        .boxed()
    }

    fn transitions(_: &Self) -> BoxedStrategy<Step> {
        prop_oneof![
            Just(Step::Bind),
            Just(Step::Unbind),
            Just(Step::Rename("First")),
            Just(Step::Rename("Second")),
            Just(Step::Rename("SECOND")),
            Just(Step::Retry("Second")),
            Just(Step::Retry("SECOND"))
        ]
        .boxed()
    }

    fn apply(mut model: Self, step: &Step) -> Self {
        let renamed = match *step {
            Step::Bind => {
                model.extra_bound = true;
                None
            }
            Step::Unbind => {
                model.extra_bound = false;
                None
            }
            Step::Rename(new) => Some(new),
            // A source that still names the Project is an ordinary rename.
            Step::Retry(new) => model
                .retried_source()
                .eq_ignore_ascii_case(model.name)
                .then_some(new),
        };
        if let Some(new) = renamed.filter(|&new| new != model.name) {
            model.renames.push((model.name, new));
            model.name = new;
        }
        model
    }
}

impl Model {
    /// The source name of the latest rename, or a name no Project ever had.
    fn retried_source(&self) -> &'static str {
        self.renames.last().map_or("Ghost", |&(old, _)| old)
    }

    /// A retry succeeds as an ordinary rename, or when the Project carries
    /// exactly the requested name after a rename from the given source.
    fn accepts_retry(&self, new: &str) -> bool {
        self.retried_source().eq_ignore_ascii_case(self.name)
            || !self.renames.is_empty() && self.name == new
    }

    fn check(
        &self,
        store: &Store,
        main: &Path,
        extra: &Path,
        project: Uuid,
    ) -> Result<(), Box<dyn Error>> {
        let projects = store.projects_with_bindings()?;
        assert_eq!(projects.len(), 1);
        let entry = projects.first().ok_or("missing Project")?;
        assert_eq!(entry.project.id, project);
        assert_eq!(entry.project.name, self.name);
        let mut bindings = entry
            .bindings
            .iter()
            .map(serde_json::to_value)
            .collect::<Result<Vec<_>, _>>()?;
        let expected_root = json!({"path": ".", "repo_key": main.join(".git")});
        assert!(bindings.contains(&expected_root));
        bindings.retain(|b| b != &expected_root);
        let extra_binding = json!({"path": extra, "repo_key": null});
        assert_eq!(
            bindings,
            if self.extra_bound {
                vec![extra_binding]
            } else {
                vec![]
            }
        );
        assert_eq!(store.view(main, None, "1")?.title, "Kept through rename");
        if self.extra_bound {
            assert_eq!(store.project(extra, None)?, project);
        } else {
            assert_eq!(
                store.project(extra, None).err().map(|e| e.code),
                Some(ErrorCode::ProjectNotFound)
            );
        }
        Ok(())
    }
}

fn run_sequence(
    mut model: Model,
    steps: &[Step],
    seen: Option<&AtomicUsize>,
) -> Result<(), Box<dyn Error>> {
    let sandbox = Sandbox::new()?;
    let main = sandbox.root().join("project").canonicalize()?;
    let extra = sandbox.root().join("home").canonicalize()?;
    sandbox.git(&main, &["init", "-q"])?;
    let mut store = Store::open(&sandbox.root().join("data"))?;
    let project = store.init(&main, Some(model.name), "actor")?.id;
    store.create(
        project,
        "actor",
        "Kept through rename".into(),
        String::new(),
    )?;
    for step in steps {
        if let Some(seen) = seen {
            seen.fetch_add(1, Ordering::SeqCst);
        }
        match *step {
            Step::Bind => {
                store.bind(model.name, &extra)?;
            }
            Step::Unbind => {
                store.unbind(&extra)?;
            }
            Step::Rename(new) => {
                store.rename_project(model.name, new, "renamer")?;
            }
            Step::Retry(new) => {
                let result = store.rename_project(model.retried_source(), new, "renamer");
                if model.accepts_retry(new) {
                    result?;
                } else {
                    assert_eq!(
                        result.err().map(|e| e.code),
                        Some(ErrorCode::ProjectNotFound),
                        "retry {step:?} after {:?}",
                        model.renames
                    );
                }
            }
        }
        model = Model::apply(model, step);
        model.check(&store, &main, &extra, project)?;
        replay(&mut store, &model)?;
        model.check(&store, &main, &extra, project)?;
    }
    Ok(())
}

#[test]
fn project_transitions_match_the_model_before_and_after_each_replay() -> Result<(), String> {
    let mut config = Config {
        failure_persistence: None,
        ..Config::default()
    };
    if config.rng_seed == RngSeed::Random {
        config.rng_seed = RngSeed::Fixed(TestRunner::default().rng().next_u64());
    }
    eprintln!(
        "Repeat with PROPTEST_RNG_SEED={} PROPTEST_CASES={} PROPTEST_RNG_ALGORITHM={} cargo test -p birka-core --lib project_transitions",
        config.rng_seed, config.cases, config.rng_algorithm
    );
    TestRunner::new(config)
        .run(
            &Model::sequential_strategy(1..14),
            |(model, steps, seen)| {
                run_sequence(model, &steps, seen.as_deref())
                    .map_err(|e| TestCaseError::fail(e.to_string()))
            },
        )
        .map_err(|e| e.to_string())
}
