mod common;
#[cfg(feature = "nightly-tests")]
#[path = "issue_changes/nightly.rs"]
mod nightly;
#[path = "issue_changes/performance.rs"]
mod performance;
#[path = "issue_changes/stress.rs"]
mod stress;

use std::{
    error::Error,
    fs,
    process::{Command, Output},
    thread,
};

use birka_testkit::Sandbox;
use common::{BIRKA, TestResult, failure, success, text};
use serde_json::{Value, json};

fn command(sandbox: &Sandbox, args: &[&str]) -> Command {
    let mut cmd = sandbox.command(&*BIRKA);
    cmd.arg("--json").args(args);
    cmd
}

fn run(sandbox: &Sandbox, args: &[&str]) -> std::io::Result<Output> {
    sandbox.run(&mut command(sandbox, args))
}

fn setup() -> Result<Sandbox, Box<dyn Error>> {
    setup_in(Sandbox::new()?)
}

fn setup_in(sandbox: Sandbox) -> Result<Sandbox, Box<dyn Error>> {
    success(&run(&sandbox, &["init", "Demo"])?)?;
    success(&run(
        &sandbox,
        &["create", "--title", "Original", "--body", "Draft"],
    )?)?;
    Ok(sandbox)
}

fn race(sandbox: &Sandbox, commands: &[&[&str]]) -> Result<Vec<Output>, Box<dyn Error>> {
    race_commands(sandbox, commands.iter().map(|args| command(sandbox, args)))
}

fn race_commands(
    sandbox: &Sandbox,
    commands: impl IntoIterator<Item = Command>,
) -> Result<Vec<Output>, Box<dyn Error>> {
    thread::scope(|scope| {
        let writers: Vec<_> = commands
            .into_iter()
            .map(|mut cmd| scope.spawn(move || sandbox.run(&mut cmd)))
            .collect();
        writers
            .into_iter()
            .map(|writer| Ok(writer.join().map_err(|_| "writer panicked")??))
            .collect()
    })
}

fn check_integrity(sandbox: &Sandbox) -> TestResult {
    let db = rusqlite::Connection::open(sandbox.root().join("data/birka.db"))?;
    let result: String = db.query_row("PRAGMA integrity_check", [], |row| row.get(0))?;
    assert_eq!(result, "ok");
    Ok(())
}

fn winning_label<'a>(names: &[&'a str], results: &[Output]) -> Result<&'a str, Box<dyn Error>> {
    let mut winner = None;
    for (&name, result) in names.iter().zip(results) {
        if result.status.success() {
            assert_eq!(text(&success(result)?, "name")?, name);
            assert!(winner.replace(name).is_none());
        } else {
            failure(result, 7, "invalid")?;
        }
    }
    winner.ok_or_else(|| "no successful Label writer".into())
}

#[test]
fn external_path_keys_round_trip_through_json_and_are_escaped_in_the_terminal() -> TestResult {
    let sandbox = setup()?;
    let key = "dir\tname\nchild";
    let url = "local:\u{1b}[2J";
    let pair = format!("scratch:{key}");
    let reference = format!("{pair}={url}");
    let call = |args: &[&str]| success(&run(&sandbox, args)?);
    let added = call(&["edit", "1", "--add-ref", &reference])?;
    let expected = json!([{"system": "scratch", "key": key, "url": url}]);
    assert_eq!(added.get("external_refs"), Some(&expected));
    assert_eq!(
        call(&["list", "--ref", &pair])?.pointer("/0/external_refs"),
        Some(&expected)
    );
    let human = |args: &[&str]| -> Result<String, Box<dyn Error>> {
        let out = sandbox.run(sandbox.command(&*BIRKA).args(args))?;
        assert!(out.status.success());
        Ok(String::from_utf8(out.stdout)?)
    };
    let escaped = r"scratch:dir\tname\nchild=local:\u{1b}[2J";
    assert!(
        human(&["view", "1"])?
            .lines()
            .any(|line| line == format!("Ref: {escaped}"))
    );
    call(&["edit", "1", "--remove-ref", &pair])?;
    let history = human(&["history", "1"])?;
    assert_eq!(history.matches(escaped).count(), 2);
    assert!(!history.contains('\u{1b}'));
    Ok(())
}

#[test]
fn concurrent_external_refs_are_recorded_once_per_issue_and_pair() -> TestResult {
    let sandbox = setup()?;
    let add = ["edit", "1", "--add-ref", "pr:9=first"];
    let other_url = ["edit", "1", "--add-ref", "pr:9=second"];
    let outputs = race(
        &sandbox,
        &[
            &add,
            &other_url,
            &["edit", "1", "--add-ref", "branch:9"],
            &["create", "--title", "Second", "--ref", "pr:9"],
        ],
    )?;
    let mut urls = std::collections::BTreeSet::new();
    for output in outputs.iter().take(2) {
        let result = success(output)?;
        let reference = result
            .get("external_refs")
            .and_then(Value::as_array)
            .and_then(|refs| refs.iter().find(|r| r.get("system") == Some(&json!("pr"))))
            .ok_or("confirmed PR reference missing")?;
        urls.insert(text(reference, "url")?.to_owned());
    }
    assert_eq!(urls.len(), 1);
    let url = urls.first().ok_or("missing URL")?;
    assert!(matches!(url.as_str(), "first" | "second"));
    for output in outputs.iter().skip(2) {
        success(output)?;
    }
    let call = |args: &[&str]| success(&run(&sandbox, args)?);
    let branch = json!({"system":"branch", "key":"9", "url":null});
    assert_eq!(
        call(&["view", "1"])?.get("external_refs"),
        Some(&json!([
            branch, {"system":"pr", "key":"9", "url":url}
        ]))
    );
    let remove = ["edit", "1", "--remove-ref", "pr:9"];
    for output in race(&sandbox, &[&remove, &remove])? {
        assert_eq!(
            success(&output)?.get("external_refs"),
            Some(&json!([branch]))
        );
    }
    assert_eq!(call(&["store", "rebuild"])?, json!({"events_replayed": 7}));
    assert_eq!(
        call(&["view", "1"])?.get("external_refs"),
        Some(&json!([branch]))
    );
    assert_eq!(
        call(&["view", "2"])?.get("external_refs"),
        Some(&json!([
            {"system":"pr", "key":"9", "url":null}
        ]))
    );
    check_integrity(&sandbox)
}

#[test]
fn concurrent_label_writes_preserve_the_confirmed_vocabulary_and_memberships() -> TestResult {
    let sandbox = setup()?;
    let names = ["Bug", "BUG", "bug"];
    let creates = names.map(|name| ["label", "create", name]);
    let bug = winning_label(
        &names,
        &race(&sandbox, &creates.each_ref().map(AsRef::as_ref))?,
    )?;
    success(&run(&sandbox, &["label", "create", "Urgent"])?)?;
    let commands: &[&[&str]] = &[
        &["edit", "1", "--add-label", "bug"],
        &["edit", "1", "--add-label", "URGENT"],
        &[
            "create", "--title", "Second", "--label", "Bug", "--label", "Urgent",
        ],
    ];
    for output in race(&sandbox, commands)? {
        success(&output)?;
    }
    for number in ["1", "2"] {
        let issue = success(&run(&sandbox, &["view", number])?)?;
        assert_eq!(issue.get("labels"), Some(&json!([bug, "Urgent"])));
        assert_eq!(issue.get("revision"), Some(&json!(1)));
    }

    let names = ["Defect", "Fix"];
    let rename = names.map(|new| ["label", "edit", "bug", "--name", new]);
    let name = winning_label(
        &names,
        &race(&sandbox, &rename.each_ref().map(AsRef::as_ref))?,
    )?;
    let remove = ["edit", "1", "--remove-label", name];
    for output in race(
        &sandbox,
        &[&remove, &remove, &["label", "delete", "urgent", "--yes"]],
    )? {
        success(&output)?;
    }
    assert_eq!(
        success(&run(&sandbox, &["store", "rebuild"])?)?,
        json!({"events_replayed": 10})
    );
    assert_eq!(
        success(&run(&sandbox, &["view", "1"])?)?.get("labels"),
        Some(&json!([]))
    );
    assert_eq!(
        success(&run(&sandbox, &["view", "2"])?)?.get("labels"),
        Some(&json!([name]))
    );
    assert_eq!(
        success(&run(&sandbox, &["label", "list"])?)?,
        json!([{"name": name, "color": null, "description": null}])
    );
    check_integrity(&sandbox)
}

#[test]
fn concurrent_children_keep_their_positions_and_live_blocker_summaries() -> TestResult {
    let sandbox = setup()?;
    let call = |args: &[&str]| success(&run(&sandbox, args)?);
    let parent = call(&["view", "1"])?;
    let blocker = call(&["create", "--title", "Review"])?;
    let commands = ["A", "B", "C"].map(|title| {
        [
            "create",
            "--title",
            title,
            "--parent",
            "1",
            "--blocked-by",
            "2",
        ]
    });
    let mut expected = std::collections::BTreeMap::new();
    for (command, output) in commands
        .iter()
        .zip(race(&sandbox, &commands.each_ref().map(AsRef::as_ref))?)
    {
        let child = success(&output)?;
        let number = child
            .get("number")
            .and_then(Value::as_i64)
            .ok_or("missing child number")?;
        assert_eq!(
            child.get("parent"),
            Some(&json!({"id": text(&parent,"id")?, "number": 1}))
        );
        assert_eq!(child.get("position"), Some(&json!(number - 2)));
        assert_eq!(
            child.get("blocked_by"),
            Some(&json!([{"id": text(&blocker,"id")?, "number": 2, "state": "open"}]))
        );
        assert_eq!(child.get("open_blockers"), Some(&json!(1)));
        expected.insert(
            number,
            json!({"id": text(&child,"id")?, "number": number,
            "title": command.get(2), "state": "open", "assignee": null, "open_blockers": 1}),
        );
    }
    assert!(expected.keys().copied().eq(3..=5));
    let summaries: Vec<_> = expected.values().collect();
    assert_eq!(
        call(&["view", "1"])?.get("children"),
        Some(&json!(summaries))
    );

    for output in race(
        &sandbox,
        &[
            &["move", "5", "--first"],
            &["edit", "4", "--parent", "2", "--remove-blocked-by", "2"],
        ],
    )? {
        success(&output)?;
    }
    let map = call(&["view", "1"])?;
    assert_eq!(
        map.get("children"),
        Some(&json!([expected.get(&5), expected.get(&3)]))
    );
    let reparented = call(&["view", "4"])?;
    assert_eq!(reparented.get("position"), Some(&json!(1)));
    assert_eq!(reparented.get("open_blockers"), Some(&json!(0)));
    assert_eq!(reparented.get("revision"), Some(&json!(1)));
    assert_eq!(
        call(&["view", "2"])?.pointer("/children/0/open_blockers"),
        Some(&json!(0))
    );
    call(&["store", "rebuild"])?;
    assert_eq!(call(&["view", "1"])?, map);
    assert_eq!(call(&["view", "4"])?, reparented);
    check_integrity(&sandbox)
}

#[test]
fn opposite_edges_cannot_both_be_confirmed() -> TestResult {
    for flag in ["--parent", "--add-blocked-by"] {
        let sandbox = setup()?;
        success(&run(&sandbox, &["create", "--title", "Second"])?)?;
        let commands = [
            ["edit", "1", "--title", "First won", flag, "2"],
            ["edit", "2", "--title", "Second won", flag, "1"],
        ];
        let outputs = race(&sandbox, &commands.each_ref().map(AsRef::as_ref))?;
        assert_eq!(outputs.iter().filter(|o| o.status.success()).count(), 1);
        for (output, (n, original, submitted, other)) in outputs.iter().zip([
            ("1", "Original", "First won", 2),
            ("2", "Second", "Second won", 1),
        ]) {
            let issue = success(&run(&sandbox, &["view", n])?)?;
            if output.status.success() {
                assert_eq!(success(output)?, issue);
                assert_eq!(text(&issue, "title")?, submitted);
                assert_eq!(issue.get("revision"), Some(&json!(2)));
                if flag == "--parent" {
                    assert_eq!(issue.pointer("/parent/number"), Some(&json!(other)));
                } else {
                    assert_eq!(issue.pointer("/blocked_by/0/number"), Some(&json!(other)));
                    assert_eq!(issue.get("open_blockers"), Some(&json!(1)));
                }
            } else {
                failure(output, 7, "invalid")?;
                assert_eq!(text(&issue, "title")?, original);
                assert_eq!(issue.get("revision"), Some(&json!(1)));
                assert_eq!(issue.get("parent"), Some(&Value::Null));
                assert_eq!(issue.get("blocked_by"), Some(&json!([])));
            }
        }
        assert_eq!(
            success(&run(&sandbox, &["store", "rebuild"])?)?,
            json!({"events_replayed": 5})
        );
        check_integrity(&sandbox)?;
    }
    Ok(())
}

#[test]
fn only_the_confirmed_cas_writer_changes_the_title_and_body() -> TestResult {
    let sandbox = setup()?;
    let candidates = ["one", "two", "three", "four"];
    let commands = candidates.map(|text| {
        [
            "edit",
            "1",
            "--title",
            text,
            "--body",
            text,
            "--if-revision",
            "1",
        ]
    });
    let results = race(&sandbox, &commands.each_ref().map(AsRef::as_ref))?;
    let mut winner = None;
    for (submitted, output) in candidates.into_iter().zip(&results) {
        if output.status.success() {
            let response = success(output)?;
            assert_eq!(text(&response, "title")?, submitted);
            assert_eq!(text(&response, "body")?, submitted);
            assert!(
                winner.replace(submitted).is_none(),
                "two successful writers"
            );
        } else {
            let error = failure(output, 6, "revision_conflict")?;
            assert_eq!(error.get("data"), Some(&json!({"revision": 2})));
        }
    }
    let confirmed = winner.ok_or("no successful writer")?;
    let issue = success(&run(&sandbox, &["view", "1"])?)?;
    assert_eq!(
        (text(&issue, "title")?, text(&issue, "body")?),
        (confirmed, confirmed)
    );
    assert_eq!(issue.get("revision"), Some(&json!(2)));
    assert_eq!(
        success(&run(&sandbox, &["store", "rebuild"])?)?,
        json!({"events_replayed": 3})
    );
    assert_eq!(success(&run(&sandbox, &["view", "1"])?)?, issue);
    check_integrity(&sandbox)
}

#[test]
fn concurrent_state_changes_publish_only_the_winning_explanation() -> TestResult {
    let sandbox = setup()?;
    let posted = race(
        &sandbox,
        &[
            &["--actor", "alice", "comment", "1", "--body", "Reviewed"],
            &["--actor", "bob", "comment", "1", "--body", "Reviewed"],
        ],
    )?;
    for output in &posted {
        success(output)?;
    }
    let close = race(
        &sandbox,
        &[
            &["--actor", "alice", "close", "1", "--comment", "Shipped"],
            &[
                "--actor",
                "bob",
                "close",
                "1",
                "--reason",
                "not_planned",
                "--comment",
                "Cancelled",
            ],
        ],
    )?;
    let closed = success(&run(&sandbox, &["view", "1"])?)?;
    for output in &close {
        assert_eq!(success(output)?, closed);
    }
    let comments = closed
        .get("comments")
        .and_then(Value::as_array)
        .ok_or("missing comments")?;
    let [first, second, explanation] = comments.as_slice() else {
        return Err("expected three comments".into());
    };
    let mut authors = [text(first, "author")?, text(second, "author")?];
    authors.sort_unstable();
    assert_eq!(authors, ["alice", "bob"]);
    assert_eq!(
        (text(first, "body")?, text(second, "body")?),
        ("Reviewed", "Reviewed")
    );
    assert!(matches!(
        (
            text(explanation, "author")?,
            text(explanation, "body")?,
            text(&closed, "close_reason")?
        ),
        ("alice", "Shipped", "completed") | ("bob", "Cancelled", "not_planned")
    ));
    assert_eq!(closed.get("state"), Some(&json!("closed")));
    let reopen = race(
        &sandbox,
        &[
            &[
                "--actor",
                "alice",
                "reopen",
                "1",
                "--comment",
                "A regression",
            ],
            &[
                "--actor",
                "bob",
                "reopen",
                "1",
                "--comment",
                "A new request",
            ],
        ],
    )?;
    let opened = success(&run(&sandbox, &["view", "1"])?)?;
    for output in &reopen {
        assert_eq!(success(output)?, opened);
    }
    let after = opened
        .get("comments")
        .and_then(Value::as_array)
        .ok_or("missing comments")?;
    assert_eq!(after.get(..3), Some(comments.as_slice()));
    assert_eq!(after.len(), 4);
    let last = after.last().ok_or("missing explanation")?;
    assert!(matches!(
        (text(last, "author")?, text(last, "body")?),
        ("alice", "A regression") | ("bob", "A new request")
    ));
    assert_eq!(opened.get("state"), Some(&json!("open")));
    assert_eq!(opened.get("revision"), Some(&json!(1)));
    assert_eq!(opened.get("close_reason"), Some(&Value::Null));
    assert_eq!(opened.get("closed_at"), Some(&Value::Null));
    assert_eq!(
        success(&run(&sandbox, &["store", "rebuild"])?)?,
        json!({"events_replayed": 8})
    );
    assert_eq!(success(&run(&sandbox, &["view", "1"])?)?, opened);
    check_integrity(&sandbox)
}

#[test]
fn parallel_claim_next_takes_each_child_once_in_position_order() -> TestResult {
    let sandbox = setup()?;
    let call = |args: &[&str]| success(&run(&sandbox, args)?);
    for title in ["First", "Second"] {
        call(&["create", "--title", title, "--parent", "1"])?;
    }
    call(&["move", "3", "--first"])?;
    let actors = ["alice", "bob", "carol", "dan"];
    let commands = actors.map(|actor| ["--actor", actor, "claim", "--next", "1"]);
    let mut winners = std::collections::BTreeMap::new();
    for (actor, output) in actors
        .into_iter()
        .zip(race(&sandbox, &commands.each_ref().map(AsRef::as_ref))?)
    {
        if output.status.success() {
            let issue = success(&output)?;
            let n = issue
                .get("number")
                .and_then(Value::as_i64)
                .ok_or("missing Issue number")?;
            assert_eq!(text(&issue, "assignee")?, actor);
            assert!(
                winners.insert(n, issue).is_none(),
                "two processes claimed #{n}"
            );
        } else {
            failure(&output, 9, "frontier_empty")?;
        }
    }
    assert!(winners.keys().copied().eq([2, 3]));
    let feed = call(&["history", "--since", "0"])?;
    let claims: Vec<_> = feed
        .as_array()
        .ok_or("expected event feed")?
        .iter()
        .filter(|e| e.get("kind") == Some(&json!("issue_claimed")))
        .filter_map(|e| e.pointer("/issue/number").and_then(Value::as_i64))
        .collect();
    assert_eq!(claims, [3, 2]);
    call(&["store", "rebuild"])?;
    for (number, claimed) in winners {
        assert_eq!(call(&["view", &number.to_string()])?, claimed);
    }
    assert_eq!(call(&["frontier", "1"])?, json!([]));
    check_integrity(&sandbox)
}

#[test]
fn releasing_a_reassigned_issue_allows_exactly_one_new_claim() -> TestResult {
    let sandbox = setup()?;
    let call = |args: &[&str]| success(&run(&sandbox, args)?);
    call(&["claim", "1"])?;
    let edit = ["edit", "1", "--assignee", "reviewer", "--title", "Ready"];
    let assigned = call(&edit)?;
    assert_eq!(text(&assigned, "assignee")?, "reviewer");
    assert_eq!(text(&assigned, "title")?, "Ready");
    assert_eq!(assigned.get("revision"), Some(&json!(2)));
    assert_eq!(assigned.get("claimed_at"), assigned.get("updated_at"));
    assert_eq!(call(&edit)?, assigned);
    failure(
        &run(
            &sandbox,
            &[
                "edit",
                "1",
                "--no-assignee",
                "--title",
                "Lost",
                "--parent",
                "1",
            ],
        )?,
        7,
        "invalid",
    )?;
    assert_eq!(call(&["view", "1"])?, assigned);

    let release = ["edit", "1", "--no-assignee"];
    for result in race(&sandbox, &[&release, &release])? {
        let free = success(&result)?;
        assert_eq!(free.get("assignee"), Some(&Value::Null));
        assert_eq!(free.get("claimed_at"), Some(&Value::Null));
        assert_eq!(free.get("revision"), Some(&json!(2)));
    }
    let winner = race_claims(&sandbox, &["alice", "bob", "carol"])?;
    assert_eq!(call(&["store", "rebuild"])?, json!({"events_replayed": 7}));
    assert_eq!(call(&["view", "1"])?, winner);
    check_integrity(&sandbox)
}

fn race_claims(sandbox: &Sandbox, actors: &[&str]) -> Result<Value, Box<dyn Error>> {
    let commands = actors
        .iter()
        .map(|actor| command(sandbox, &["--actor", actor, "claim", "1"]));
    let mut winner = None;
    let mut conflicts = Vec::new();
    for (&actor, output) in actors.iter().zip(race_commands(sandbox, commands)?) {
        if output.status.success() {
            let issue = success(&output)?;
            assert_eq!(text(&issue, "assignee")?, actor);
            assert!(winner.replace(issue).is_none(), "two successful Claims");
        } else {
            conflicts.push(failure(&output, 5, "claim_conflict")?);
        }
    }
    let winner = winner.ok_or("no successful Claim")?;
    for conflict in conflicts {
        assert_eq!(conflict.pointer("/data/assignee"), winner.get("assignee"));
        assert_eq!(
            conflict.pointer("/data/claimed_at"),
            winner.get("claimed_at")
        );
    }
    Ok(winner)
}

#[test]
fn closing_preserves_assignment_and_only_a_real_reopen_releases_it() -> TestResult {
    let sandbox = setup()?;
    let claim = ["--actor", "worker", "claim", "1"];
    let claimed = success(&run(&sandbox, &claim)?)?;
    let claimed_at = text(&claimed, "claimed_at")?;
    assert_eq!(text(&claimed, "updated_at")?, claimed_at);
    assert_eq!(claimed.get("revision"), Some(&json!(1)));
    let conflict = failure(&run(&sandbox, &claim)?, 5, "claim_conflict")?;
    assert_eq!(conflict.pointer("/data/state"), Some(&json!("open")));
    assert_eq!(conflict.pointer("/data/assignee"), Some(&json!("worker")));
    assert_eq!(
        conflict.pointer("/data/claimed_at"),
        Some(&json!(claimed_at))
    );
    let assigned = success(&run(&sandbox, &["list", "--assignee", "worker"])?)?;
    assert_eq!(assigned.pointer("/0/number"), Some(&json!(1)));
    assert_eq!(
        success(&run(&sandbox, &["list", "--assignee", "other"])?)?,
        json!([])
    );
    assert_eq!(
        success(&run(&sandbox, &["list", "--no-assignee"])?)?,
        json!([])
    );
    let noop = success(&run(&sandbox, &["reopen", "1", "--comment", "Unneeded"])?)?;
    let closed = success(&run(&sandbox, &["close", "1"])?)?;
    let conflict = failure(&run(&sandbox, &claim)?, 5, "claim_conflict")?;
    assert_eq!(conflict.pointer("/data/state"), Some(&json!("closed")));
    for issue in [noop, closed] {
        assert_eq!(text(&issue, "assignee")?, "worker");
        assert_eq!(text(&issue, "claimed_at")?, claimed_at);
        assert_eq!(issue.get("comments"), Some(&json!([])));
    }
    let opened = success(&run(&sandbox, &["reopen", "1"])?)?;
    assert_eq!(opened.get("assignee"), Some(&Value::Null));
    assert_eq!(opened.get("claimed_at"), Some(&Value::Null));
    assert_eq!(
        success(&run(&sandbox, &["store", "rebuild"])?)?,
        json!({"events_replayed": 5})
    );
    assert_eq!(success(&run(&sandbox, &["view", "1"])?)?, opened);
    Ok(())
}

#[test]
fn projection_failures_roll_back_the_whole_command_and_its_events() -> TestResult {
    let sandbox = setup()?;
    let db = rusqlite::Connection::open(sandbox.root().join("data/birka.db"))?;
    db.execute_batch(
        "CREATE TRIGGER reject_edit BEFORE UPDATE OF title ON issues
                      WHEN NEW.title = 'Rejected' BEGIN SELECT RAISE(ABORT, 'write failure'); END;
                      CREATE TRIGGER reject_comment BEFORE INSERT ON comments
                      BEGIN SELECT RAISE(ABORT, 'write failure'); END;",
    )?;
    let original = success(&run(&sandbox, &["view", "1"])?)?;
    for args in [
        &["edit", "1", "--title", "Rejected", "--body", "Late"][..],
        &["close", "1", "--comment", "Lost"],
        &["comment", "1", "--body", "Lost"],
    ] {
        failure(&run(&sandbox, args)?, 1, "internal")?;
        assert_eq!(success(&run(&sandbox, &["view", "1"])?)?, original);
    }
    let closed = success(&run(&sandbox, &["close", "1"])?)?;
    failure(
        &run(&sandbox, &["reopen", "1", "--comment", "Lost"])?,
        1,
        "internal",
    )?;
    assert_eq!(success(&run(&sandbox, &["view", "1"])?)?, closed);
    assert_eq!(
        success(&run(&sandbox, &["store", "rebuild"])?)?,
        json!({"events_replayed": 3})
    );
    assert_eq!(success(&run(&sandbox, &["view", "1"])?)?, closed);
    Ok(())
}

#[test]
fn the_explicit_editor_works_on_markdown_and_preserves_the_json_streams() -> TestResult {
    let sandbox = Sandbox::new()?;
    let script = sandbox.root().join("editor with spaces");
    fs::write(
        &script,
        "echo 'editor output'\nprintf '%s' \"$1\" >> \"$2\"\n",
    )?;
    let editor = format!("/bin/sh '{}' 'edited text'", script.display());
    let run = |args: &[&str]| {
        sandbox.run(
            sandbox
                .command(&*BIRKA)
                .env("EDITOR", &editor)
                .arg("--json")
                .args(args),
        )
    };
    success(&run(&["init"])?)?;
    let created = success(&run(&["create", "--title", "Draft"])?)?;
    assert_eq!(text(&created, "body")?, "");
    let edited = success(&run(&["edit", "1", "--body", "original: "])?)?;
    assert_eq!(text(&edited, "body")?, "original: ");
    let edited = success(&run(&["edit", "1", "-e", "--if-revision", "2"])?)?;
    assert_eq!(text(&edited, "body")?, "original: edited text");
    let commented = success(&run(&["comment", "1", "--editor"])?)?;
    assert_eq!(
        commented
            .pointer("/comments/0/body")
            .and_then(|v| v.as_str()),
        Some("edited text")
    );
    let created = success(&run(&["create", "--title", "From editor", "-e"])?)?;
    assert_eq!(text(&created, "body")?, "edited text");
    for args in [
        vec!["comment", "1"],
        vec!["edit", "1", "--if-revision", "3"],
        vec!["create", "--title", "Both", "--body", "text", "-e"],
        vec!["edit", "1", "--body-file", "-", "--editor"],
    ] {
        failure(&run(&args)?, 2, "usage")?;
    }
    let error = failure(&run(&["edit", "bogus", "--title", "Lost"])?, 2, "usage")?;
    assert!(text(&error, "hint")?.contains("1 or 'Demo#1'"));
    Ok(())
}

#[test]
fn saving_an_unchanged_buffer_is_no_edit_and_an_empty_one_posts_no_comment() -> TestResult {
    let sandbox = setup()?;
    // Like most editors, this one terminates the last line when it saves.
    let script = sandbox.root().join("eol-editor");
    fs::write(&script, "printf '%s\\n' \"$(cat \"$1\")\" > \"$1\"\n")?;
    let editor = format!("/bin/sh '{}'", script.display());
    let run = |args: &[&str]| {
        sandbox.run(
            sandbox
                .command(&*BIRKA)
                .env("EDITOR", &editor)
                .arg("--json")
                .args(args),
        )
    };
    let original = success(&run(&["view", "1"])?)?;
    assert_eq!(success(&run(&["edit", "1", "-e"])?)?, original);
    let error = failure(&run(&["comment", "1", "-e"])?, 7, "invalid")?;
    assert_eq!(text(&error, "message")?, "A comment must contain text.");
    for args in [
        &["comment", "1", "--body", " "][..],
        &["close", "1", "--comment", ""],
    ] {
        failure(&run(args)?, 7, "invalid")?;
    }
    assert_eq!(success(&run(&["view", "1"])?)?, original);
    // A body that already ends a line keeps the editor's terminator.
    let ended = success(&run(&["edit", "1", "--body", "Line\n"])?)?;
    assert_eq!(success(&run(&["edit", "1", "-e"])?)?, ended);
    Ok(())
}

#[test]
fn an_interactive_editor_uses_the_terminal_while_json_is_redirected() -> TestResult {
    let sandbox = setup()?;
    let editor = sandbox.root().join("tty-editor");
    fs::write(
        &editor,
        r#"
test -t 0 && test -t 1 && test -t 2 || exit 1
echo 'Composing on the terminal'
printf 'Edited on a terminal' > "$1"
"#,
    )?;
    // Agent sandboxes can run script(1) without a usable controlling terminal.
    let invoke = r#"
test -t 0 && { : <>/dev/tty; } 2>/dev/null || { : > no-terminal; exit 1; }
"$BIRKA_EXE" edit 1 -e --json > result.json 2> error || exit 1
"$BIRKA_EXE" edit 1 -e --json </dev/null > redirected.json 2>> error || exit 1
"$BIRKA_EXE" comment 1 --body-file - --json > stdin-result 2> stdin-error
test "$?" = 2
"#;
    let mut session = sandbox.command("/usr/bin/script");
    session
        .env("BIRKA_EXE", &*BIRKA)
        .env("EDITOR", format!("/bin/sh '{}'", editor.display()));
    // BSD script takes an argument vector; util-linux takes a shell command.
    #[cfg(target_os = "macos")]
    session.args(["-q", "/dev/null", "/bin/sh", "-c", invoke]);
    #[cfg(target_os = "linux")]
    session.args(["-q", "-e", "-c", invoke, "/dev/null"]);
    let terminal = sandbox.run(&mut session)?;
    let cwd = sandbox.root().join("project");
    assert!(
        !cwd.join("no-terminal").exists(),
        "script(1) gave no usable terminal: run this test outside the agent sandbox"
    );
    assert_eq!(fs::read_to_string(cwd.join("error"))?, "");
    assert!(
        terminal.status.success(),
        "{}",
        String::from_utf8_lossy(&terminal.stderr)
    );
    assert!(String::from_utf8_lossy(&terminal.stdout).contains("Composing on the terminal"));
    let issue: Value = serde_json::from_slice(&fs::read(cwd.join("result.json"))?)?;
    assert_eq!(text(&issue, "body")?, "Edited on a terminal");
    let redirected: Value = serde_json::from_slice(&fs::read(cwd.join("redirected.json"))?)?;
    assert_eq!(redirected, issue);
    assert_eq!(fs::read_to_string(cwd.join("stdin-result"))?, "");
    let refused: Value = serde_json::from_slice(&fs::read(cwd.join("stdin-error"))?)?;
    assert_eq!(refused.pointer("/error/code"), Some(&json!("usage")));
    assert!(
        refused
            .pointer("/error/hint")
            .and_then(Value::as_str)
            .is_some_and(|h| h.contains("--editor"))
    );
    Ok(())
}

#[test]
fn the_editor_holds_no_write_lock_and_checks_the_revision_when_saving() -> TestResult {
    let sandbox = setup()?;
    let script = sandbox.root().join("concurrent-editor");
    fs::write(
        &script,
        r#"
"$BIRKA_EXE" edit 1 --body Concurrent --if-revision 1 || exit 1
echo Stale > "$1"
"#,
    )?;
    let args = [
        "--json",
        "edit",
        "1",
        "--title",
        "Stale",
        "--if-revision",
        "1",
        "-e",
    ];
    let output = sandbox.run(
        sandbox
            .command(&*BIRKA)
            .args(args)
            .env("BIRKA_EXE", &*BIRKA)
            .env("EDITOR", format!("/bin/sh '{}'", script.display())),
    )?;
    let error = failure(&output, 6, "revision_conflict")?;
    assert_eq!(error.get("data"), Some(&json!({"revision":2})));
    let saved = success(&run(&sandbox, &["view", "1"])?)?;
    assert_eq!(
        (text(&saved, "title")?, text(&saved, "body")?),
        ("Original", "Concurrent")
    );
    for editor in ["", "/bin/false", "/missing/birka-editor"] {
        let output = sandbox.run(
            sandbox
                .command(&*BIRKA)
                .env("EDITOR", editor)
                .args(["--json", "edit", "1", "--title", "Lost", "--editor"]),
        )?;
        assert!(text(&failure(&output, 7, "invalid")?, "hint")?.contains("EDITOR"));
    }
    assert_eq!(success(&run(&sandbox, &["view", "1"])?)?, saved);
    Ok(())
}

#[test]
fn the_editor_saves_to_the_project_resolved_before_it_rebinds_the_directory() -> TestResult {
    let sandbox = setup()?;
    let other = sandbox.root().join("other");
    fs::create_dir(&other)?;
    for args in [
        &["init", "Other"][..],
        &["create", "--title", "Elsewhere", "--body", "Untouched"],
    ] {
        success(&sandbox.run(command(&sandbox, args).current_dir(&other))?)?;
    }
    let script = sandbox.root().join("rebinding-editor");
    fs::write(
        &script,
        r#"
test "$(cat "$1")" = Draft || exit 1
"$BIRKA_EXE" project unbind >/dev/null || exit 1
"$BIRKA_EXE" project bind Other . >/dev/null || exit 1
printf Edited > "$1"
"#,
    )?;
    let edited = success(
        &sandbox.run(
            command(&sandbox, &["edit", "1", "-e"])
                .env("BIRKA_EXE", &*BIRKA)
                .env("EDITOR", format!("/bin/sh '{}'", script.display())),
        )?,
    )?;
    assert_eq!(
        (text(&edited, "title")?, text(&edited, "body")?),
        ("Original", "Edited")
    );
    assert_eq!(success(&run(&sandbox, &["view", "Demo#1"])?)?, edited);
    let rebound = success(&run(&sandbox, &["view", "1"])?)?;
    assert_eq!(text(&rebound, "body")?, "Untouched");
    Ok(())
}

#[test]
fn stdin_and_file_bodies_keep_exact_markdown_and_comments_escape_terminal_controls() -> TestResult {
    let sandbox = setup()?;
    let markdown = "Проверено\r\n\t\u{1b}[2J";
    let file = sandbox.root().join("body.md");
    fs::write(&file, markdown)?;
    let from_stdin = |command| {
        let mut cmd = sandbox.command(&*BIRKA);
        cmd.args(["--json", command, "Demo#1", "--body-file", "-"])
            .stdin(fs::File::open(&file)?);
        sandbox.run(&mut cmd)
    };
    let edited = success(&from_stdin("edit")?)?;
    assert_eq!(text(&edited, "body")?, markdown);
    let commented = success(&from_stdin("comment")?)?;
    let comment = commented.pointer("/comments/0").ok_or("missing comment")?;
    assert_eq!(text(comment, "body")?, markdown);
    assert_eq!(text(comment, "author")?, "test-actor");
    assert_eq!(
        uuid::Uuid::parse_str(text(comment, "id")?)?.get_version_num(),
        7
    );
    let timestamp = chrono::DateTime::parse_from_rfc3339(text(comment, "at")?)?;
    assert_eq!(
        text(comment, "at")?,
        timestamp
            .to_utc()
            .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
    );
    // A retry may use a different input source for the same text.
    let retry = success(
        &sandbox.run(
            sandbox
                .command(&*BIRKA)
                .args(["--json", "comment", "1", "--body-file"])
                .arg(&file),
        )?,
    )?;
    assert_eq!(retry, commented);
    for command in ["view", "history"] {
        let human = sandbox.run(sandbox.command(&*BIRKA).args([command, "1"]))?;
        assert!(human.status.success());
        let output = String::from_utf8(human.stdout)?;
        assert_eq!(output.matches(r"\u{1b}[2J").count(), 2);
        assert!(!output.contains('\u{1b}'));
    }
    let cleared = success(&run(&sandbox, &["edit", "1", "--body", ""])?)?;
    assert_eq!(text(&cleared, "body")?, "");
    assert_eq!(cleared.get("revision"), Some(&json!(3)));
    Ok(())
}

#[test]
fn parallel_imports_of_the_documented_snapshot_commit_one_run() -> TestResult {
    let sandbox = setup()?;
    let snapshot = include_str!("../../../docs/import.md")
        .split_once("```json\n")
        .and_then(|(_, rest)| rest.split_once("\n```"))
        .map(|(example, _)| example)
        .ok_or("missing version 1 snapshot in docs/import.md")?;
    fs::write(sandbox.root().join("project/issues.json"), snapshot)?;
    let import = ["import", "issues.json"];
    let mut created_counts = Vec::new();
    for output in race(&sandbox, &[&import, &import])? {
        let result = success(&output)?;
        assert_eq!(result.get("mapping"), Some(&json!({"guide":17,"intro":18})));
        let created = result
            .get("created")
            .and_then(Value::as_array)
            .ok_or("missing created")?;
        let skipped = result
            .get("skipped")
            .and_then(Value::as_array)
            .ok_or("missing skipped")?;
        assert_eq!(created.len() + skipped.len(), 2);
        created_counts.push(created.len());
    }
    created_counts.sort_unstable();
    assert_eq!(created_counts, [0, 2]);
    let call = |args: &[&str]| success(&run(&sandbox, args)?);
    let history = call(&["history", "--since", "0"])?;
    let events = history.as_array().ok_or("missing events")?;
    assert_eq!(
        events
            .iter()
            .filter(|e| e.get("kind") == Some(&json!("imported")))
            .count(),
        1
    );
    let summary = events.last().ok_or("missing imported event")?;
    let run_id = text(summary, "import")?;
    for event in events.iter().skip(2) {
        // Local Project and Issue were created before the import.
        assert_eq!(text(event, "import")?, run_id);
    }
    assert_eq!(
        call(&["store", "rebuild"])?,
        json!({"events_replayed":events.len()})
    );
    let root = call(&["view", "17"])?;
    assert_eq!(
        text(&root, "body")?.as_bytes(),
        "# План\r\nРаздел о café".as_bytes()
    );
    let child = call(&["view", "18"])?;
    assert_eq!(child.pointer("/parent/number"), Some(&json!(17)));
    assert_eq!(child.get("close_reason"), Some(&json!("completed")));
    let [comment] = child
        .get("comments")
        .and_then(Value::as_array)
        .ok_or("missing comments")?
        .as_slice()
    else {
        return Err("expected exactly one imported comment".into());
    };
    assert_eq!(text(comment, "body")?.as_bytes(), "Готово\r\n👍".as_bytes());
    assert_eq!(text(comment, "author")?, "tracker:alice");
    check_integrity(&sandbox)
}
