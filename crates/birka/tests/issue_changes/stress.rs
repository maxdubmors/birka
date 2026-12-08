use std::{
    env::{self, VarError},
    error::Error,
    fs, io,
    os::unix::process::{CommandExt, ExitStatusExt},
    time::{Duration, Instant},
};

use birka_testkit::Sandbox;
use fastrand::Rng;
use serde_json::{Value, json};

use super::{
    TestResult, check_integrity, command, failure, race, race_claims, race_commands, run, setup,
    success, text,
};

const SIGKILL: i32 = 9;

fn race_archive_transitions(sandbox: &Sandbox, rng: &mut Rng) -> TestResult {
    // Both orderings of the competing create are legal. Its reply must agree
    // with its position relative to the single transition in the journal.
    for (archived, verb, kind) in [
        (true, "archive", "project_archived"),
        (false, "unarchive", "project_unarchived"),
    ] {
        let before = success(&run(sandbox, &["history", "--since", "0"])?)?;
        let cursor = before
            .as_array()
            .and_then(|rows| rows.last())
            .and_then(|row| row.get("seq"))
            .and_then(Value::as_i64)
            .ok_or("missing cursor")?
            .to_string();
        let toggle = &["project", verb, "Demo"][..];
        let create = &["create", "--title", "Concurrent"][..];
        let mut commands = [toggle, toggle, create];
        rng.shuffle(&mut commands);
        let mut expected = vec![kind];
        for (command, result) in commands.iter().zip(race(sandbox, &commands)?) {
            if *command == toggle {
                assert_eq!(success(&result)?.get("archived"), Some(&json!(archived)));
            } else if result.status.success() {
                assert_eq!(text(&success(&result)?, "title")?, "Concurrent");
                if archived {
                    expected.insert(0, "issue_created");
                } else {
                    expected.push("issue_created");
                }
            } else {
                failure(&result, 15, "project_archived")?;
            }
        }
        let history = success(&run(sandbox, &["history", "--since", &cursor])?)?;
        let kinds = history
            .as_array()
            .ok_or("missing history")?
            .iter()
            .map(|row| text(row, "kind"))
            .collect::<Result<Vec<_>, _>>()?;
        assert_eq!(kinds, expected);
    }
    check_integrity(sandbox)
}

#[test]
fn seeded_writers_preserve_every_confirmed_claim_and_edit() -> TestResult {
    let seeds = match env::var("BIRKA_STRESS_SEED") {
        Ok(value) => vec![value.parse()?],
        Err(VarError::NotPresent) => vec![37, 138, 2027],
        Err(e) => return Err(e.into()),
    };
    let start = Instant::now();
    for seed in seeds {
        eprintln!(
            "Replay: BIRKA_STRESS_SEED={seed} cargo test -p birka --test issue_changes stress::seeded_writers"
        );
        check_writer_history(&setup()?, seed, 3)?;
    }
    assert!(
        start.elapsed() <= Duration::from_secs(30),
        "PR stress exceeded 30 s"
    );
    Ok(())
}

#[cfg(feature = "nightly-tests")]
#[test]
fn long_writer_history() -> TestResult {
    let seed: u64 = env::var("BIRKA_STRESS_SEED")?.parse()?;
    eprintln!(
        "Replay: BIRKA_STRESS_SEED={seed} cargo test -p birka --features nightly-tests --test issue_changes stress::long_writer_history -- --exact"
    );
    let sandbox = super::setup_in(Sandbox::with_timeout(Duration::from_secs(90))?)?;
    check_writer_history(&sandbox, seed, 24)
}

fn check_writer_history(sandbox: &Sandbox, seed: u64, revisions: u64) -> TestResult {
    let mut rng = Rng::with_seed(seed);
    let mut actors = ["alice", "bob", "carol", "dan"];
    rng.shuffle(&mut actors);
    let mut observed = race_claims(sandbox, &actors)?;
    let assignee = text(&observed, "assignee")?.to_owned();
    let mut confirmed_body = String::from("Draft");
    for revision in 1..=revisions {
        confirmed_body = race_edits(sandbox, &mut rng, &confirmed_body, revision)?;
        observed = success(&run(sandbox, &["view", "1"])?)?;
        assert_eq!(text(&observed, "body")?, confirmed_body);
        assert_eq!(text(&observed, "assignee")?, assignee);
        assert_eq!(observed.get("revision"), Some(&json!(revision + 1)));
    }
    let mut recorded = 3 + revisions; // Project, Issue, one Claim and every confirmed edit.
    for interruption in [
        Interruption::AfterRead,
        Interruption::MidReply(rng.usize(1..=256)),
    ] {
        let after = interrupt_edit(sandbox, &observed, interruption)?;
        recorded += u64::from(after != observed);
        observed = after;
    }
    check_integrity(sandbox)?;
    assert_eq!(
        success(&run(sandbox, &["store", "rebuild"])?)?,
        json!({"events_replayed": recorded})
    );
    assert!(
        success(&run(sandbox, &["view", "1"])?)? == observed,
        "replay changed the Issue"
    );
    race_archive_transitions(sandbox, &mut rng)
}

/// When the parent sends `SIGKILL` to a writer whose reply nobody drains.
#[derive(Clone, Copy, Debug)]
enum Interruption {
    /// After a concurrent `view`: the edit may or may not have committed.
    AfterRead,
    /// After this many reply bytes: the edit must already be durable.
    MidReply(usize),
}

fn interrupt_edit(
    sandbox: &Sandbox,
    before: &Value,
    interruption: Interruption,
) -> Result<Value, Box<dyn Error>> {
    // A reply larger than the pipe keeps even a committed writer alive until SIGKILL,
    // as long as the parent holds the read end open.
    let body = format!("{interruption:?}\n{}", "x".repeat(2 * 1024 * 1024));
    fs::write(sandbox.root().join("project/pending.md"), &body)?;
    let revision = before
        .get("revision")
        .and_then(Value::as_u64)
        .ok_or("no revision")?;
    let (reader, writer) = io::pipe()?;
    let mut witness = match interruption {
        Interruption::AfterRead => command(sandbox, &["view", "1"]),
        Interruption::MidReply(n) => {
            let mut dd = sandbox.command("dd");
            dd.args(["bs=1", &format!("count={n}")])
                .stdin(reader.try_clone()?);
            dd
        }
    };
    let revision_arg = revision.to_string();
    let mut child = command(
        sandbox,
        &[
            "edit",
            "1",
            "--if-revision",
            &revision_arg,
            "--body-file",
            "pending.md",
        ],
    )
    .process_group(0)
    .stdout(writer)
    .spawn()?;
    let witnessed = sandbox.run(&mut witness);
    // Reap the writer even if the kill or the witness failed.
    let signal = child.kill();
    let status = sandbox.wait(&mut child)?;
    signal?;
    assert_eq!(status.signal(), Some(SIGKILL), "{interruption:?}");
    let output = witnessed?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    drop(reader);

    let after = success(&run(sandbox, &["view", "1"])?)?;
    if let Interruption::MidReply(n) = interruption {
        assert_eq!(output.stdout.len(), n, "writer did not start its response");
        assert!(
            &after != before,
            "the writer started replying before its edit was durable"
        );
    }
    if &after != before {
        assert!(text(&after, "body")? == body, "partially committed edit");
        assert_eq!(after.get("revision"), Some(&json!(revision + 1)));
        assert_eq!(after.get("assignee"), before.get("assignee"));
    }
    Ok(after)
}

fn race_edits(
    sandbox: &Sandbox,
    rng: &mut Rng,
    confirmed_body: &str,
    revision: u64,
) -> Result<String, Box<dyn Error>> {
    let mut kill_at = [
        None,
        None,
        None,
        None,
        Some("after-event"),
        Some("before-commit"),
    ];
    rng.shuffle(&mut kill_at);
    let edits: Vec<_> = kill_at
        .into_iter()
        .enumerate()
        .map(|(writer, point)| {
            (
                format!("{confirmed_body}\nrevision {revision}, writer {writer}"),
                point,
            )
        })
        .collect();
    let commands = edits.iter().map(|(body, point)| {
        let mut cmd = command(sandbox, &["edit", "1", "--body", body]);
        if let Some(point) = point {
            // These writes must reach the failpoint even if a CAS writer wins first.
            cmd.env("BIRKA_TEST_KILL_AT", point);
        } else {
            cmd.arg("--if-revision").arg(revision.to_string());
        }
        cmd
    });
    let outputs = race_commands(sandbox, commands)?;
    let mut confirmed = None;
    for ((body, point), output) in edits.into_iter().zip(outputs) {
        if let Some(point) = point {
            assert_eq!(output.status.signal(), Some(SIGKILL), "{point}");
            assert!(output.stdout.is_empty(), "{point} acknowledged the write");
        } else if output.status.success() {
            let issue = success(&output)?;
            assert_eq!(text(&issue, "body")?, body);
            assert_eq!(issue.get("revision"), Some(&json!(revision + 1)));
            assert!(
                confirmed.replace(body).is_none(),
                "two edits confirmed at revision {revision}"
            );
        } else {
            let error = failure(&output, 6, "revision_conflict")?;
            assert_eq!(error.pointer("/data/revision"), Some(&json!(revision + 1)));
        }
    }
    confirmed.ok_or_else(|| format!("no edit confirmed at revision {revision}").into())
}

#[test]
fn a_locked_store_waits_out_the_busy_timeout_for_claim_and_edit() -> TestResult {
    let sandbox = setup()?;
    let before = success(&run(&sandbox, &["view", "1"])?)?;
    let history = success(&run(&sandbox, &["history", "1"])?)?;
    let mut db = rusqlite::Connection::open(sandbox.root().join("data/birka.db"))?;
    let lock = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let timeout = Duration::from_millis(500);
    for args in [
        &["claim", "1"][..],
        &["edit", "1", "--body", "Blocked", "--if-revision", "1"],
    ] {
        let mut cmd = command(&sandbox, args);
        cmd.env(
            "BIRKA_TEST_BUSY_TIMEOUT_MS",
            timeout.as_millis().to_string(),
        );
        let start = Instant::now();
        let output = sandbox.run(&mut cmd)?;
        let elapsed = start.elapsed();
        failure(&output, 8, "busy")?;
        assert!(
            elapsed >= timeout,
            "{args:?} returned busy after {elapsed:?}, before {timeout:?}"
        );
    }
    lock.rollback()?;
    assert_eq!(success(&run(&sandbox, &["view", "1"])?)?, before);
    assert_eq!(success(&run(&sandbox, &["history", "1"])?)?, history);
    check_integrity(&sandbox)
}

#[test]
fn full_disk_rolls_back_both_the_close_and_its_comment() -> TestResult {
    let sandbox = setup()?;
    let confirmed = success(&run(&sandbox, &["edit", "1", "--body", "Confirmed"])?)?;
    let history = success(&run(&sandbox, &["history", "1"])?)?;
    let output = sandbox.run(
        command(
            &sandbox,
            &["close", "1", "--comment", &"x".repeat(64 * 1024)],
        )
        .env("BIRKA_TEST_FULL_DISK", "1"),
    )?;
    let error = failure(&output, 1, "internal")?;
    assert_eq!(
        error.pointer("/data/detail").and_then(Value::as_str),
        Some("database or disk is full")
    );
    assert_eq!(success(&run(&sandbox, &["view", "1"])?)?, confirmed);
    assert_eq!(success(&run(&sandbox, &["history", "1"])?)?, history);
    success(&run(&sandbox, &["close", "1", "--comment", "Recovered"])?)?;
    check_integrity(&sandbox)
}

#[test]
fn concurrent_snapshots_and_explicit_names_preserve_the_pin_and_the_claim() -> TestResult {
    let sandbox = setup()?;
    let index = sandbox.root().join("home/.codex");
    fs::create_dir(&index)?;
    fs::write(
        index.join("session_index.jsonl"),
        r#"{"id":"race","thread_name":"From harness"}"#,
    )?;
    let mut claim = command(&sandbox, &["claim", "1"]);
    claim
        .env_remove("BIRKA_ACTOR")
        .env("CODEX_THREAD_ID", "race");
    let explicit = || {
        command(
            &sandbox,
            &[
                "--actor",
                "codex:race",
                "whoami",
                "--display-name",
                "Pinned",
            ],
        )
    };
    for output in race_commands(&sandbox, [claim, explicit(), explicit()])? {
        success(&output)?;
    }
    let history = success(&run(&sandbox, &["history", "--since", "2"])?)?;
    let names: Vec<_> = history
        .as_array()
        .ok_or("missing history")?
        .iter()
        .filter(|e| e.get("kind") == Some(&json!("actor_display_name_set")))
        .map(|e| text(e, "display_name"))
        .collect::<Result<_, _>>()?;
    assert!(
        names == ["Pinned"] || names == ["From harness", "Pinned"],
        "{names:?}"
    );
    success(&run(&sandbox, &["store", "rebuild"])?)?;
    let current = success(&run(&sandbox, &["--actor", "codex:race", "whoami"])?)?;
    assert_eq!(text(&current, "display_name")?, "Pinned");
    assert_eq!(
        text(&success(&run(&sandbox, &["view", "1"])?)?, "assignee")?,
        "codex:race"
    );
    Ok(())
}
