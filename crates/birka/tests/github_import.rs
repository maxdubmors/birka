mod common;

use std::{error::Error, fs, io, os::unix::fs::PermissionsExt, process::Output};

use birka_testkit::Sandbox;
use common::{BIRKA, TestResult, failure, success, text};
use serde_json::{Value, json};

fn run(sandbox: &Sandbox, args: &[&str]) -> io::Result<Output> {
    sandbox.run(
        sandbox
            .command(&*BIRKA)
            .env("PATH", sandbox.root())
            .arg("--json")
            .args(args),
    )
}

fn project() -> Result<Sandbox, Box<dyn Error>> {
    let sandbox = Sandbox::new()?;
    success(&run(&sandbox, &["init", "Demo"])?)?;
    Ok(sandbox)
}

fn install_gh(sandbox: &Sandbox, script: &str) -> io::Result<()> {
    let gh = sandbox.root().join("gh");
    fs::write(&gh, script)?;
    fs::set_permissions(gh, fs::Permissions::from_mode(0o755))
}

/// The replaying stub next to the queries it accepts and the recorded responses.
fn install_gh_stub(sandbox: &Sandbox) -> io::Result<()> {
    for entry in fs::read_dir(FIXTURES)? {
        let path = entry?.path();
        if let Some(name) = path.file_name() {
            fs::copy(&path, sandbox.root().join(name))?;
        }
    }
    install_gh(sandbox, include_str!("fixtures/github/gh.sh"))
}

fn page(nodes: &Value, next: Option<&str>) -> Value {
    json!({"nodes": nodes, "pageInfo": {"hasNextPage": next.is_some(), "endCursor": next}})
}

fn open_issue(number: u32) -> Value {
    let empty = page(&json!([]), None);
    json!({
        "id": format!("I_{number}"), "number": number, "url": format!("https://github.com/Example/Work/issues/{number}"),
        "createdAt": "2025-01-01T00:00:00Z", "closedAt": null, "state": "OPEN", "stateReason": null,
        "title": format!("Issue {number}"), "author": null, "body": "#5\r\nПривет",
        "labels": empty, "comments": empty, "subIssues": empty, "blockedBy": empty,
        "duplicateOf": null, "timelineItems": {"nodes": []},
    })
}

fn reply(sandbox: &Sandbox, request: &str, response: &Value) -> TestResult {
    fs::write(
        sandbox.root().join(format!("{request}.json")),
        serde_json::to_vec(response)?,
    )?;
    Ok(())
}

fn repository(sandbox: &Sandbox, issues: &Value, labels: &Value) -> TestResult {
    install_gh_stub(sandbox)?;
    reply(
        sandbox,
        "example-work",
        &json!({"data":{"repository":{
            "id":"R", "nameWithOwner":"Example/Work", "labels":labels, "issues":issues
        }}}),
    )
}

const IMPORT: &[&str] = &["import", "--from", "github", "example/work"];
const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/github");

#[test]
fn reports_gh_stderr_in_the_hint() -> TestResult {
    let sandbox = project()?;
    install_gh(
        &sandbox,
        "#!/bin/sh\nprintf 'gh: Please run gh auth login\\n\\033[2J' >&2\nexit 4\n",
    )?;
    let output = run(&sandbox, IMPORT)?;
    let error = failure(&output, 12, "source_unavailable")?;
    assert!(text(&error, "hint")?.contains("gh: Please run gh auth login\n\x1b[2J"));
    let human = sandbox.run(
        sandbox
            .command(&*BIRKA)
            .env("PATH", sandbox.root())
            .args(IMPORT),
    )?;
    assert_eq!(human.status.code(), Some(12));
    let stderr = String::from_utf8(human.stderr)?;
    assert!(stderr.contains(r"\u{1b}[2J"));
    assert!(!stderr.contains('\x1b'));
    Ok(())
}

#[test]
fn imports_a_recorded_repository_with_paginated_sub_issues() -> TestResult {
    let sandbox = project()?;
    // Recorded from https://github.com/kato-takeshi1/sub-issues-test with small
    // page sizes, so the import follows real continuation cursors.
    install_gh_stub(&sandbox)?;
    let call = |args: &[&str]| success(&run(&sandbox, args)?);
    let import = [
        "import",
        "--from",
        "github",
        "kato-takeshi1/sub-issues-test",
    ];
    let imported = call(&import)?;
    assert_eq!(
        imported
            .get("created")
            .and_then(|v| v.as_array())
            .map(Vec::len),
        Some(3)
    );
    let parent = call(&["view", "1"])?;
    assert_eq!(text(&parent, "body")?, "はい\n\n");
    assert_eq!(text(&parent, "title")?, "ほげ");
    assert_eq!(text(&parent, "author")?, "github:kato-takeshi1");
    assert_eq!(text(&parent, "created_at")?, "2025-04-21T01:54:41.000Z");
    assert_eq!(text(&parent, "closed_at")?, "2025-04-21T01:55:34.000Z");
    assert_eq!(text(&parent, "close_reason")?, "completed");
    assert_eq!(parent.pointer("/children/0/number"), Some(&json!(2)));
    assert_eq!(parent.pointer("/children/1/number"), Some(&json!(3)));
    assert_eq!(
        parent.get("external_refs"),
        Some(&json!([{
            "system":"github", "key":"kato-takeshi1/sub-issues-test#1",
            "url":"https://github.com/kato-takeshi1/sub-issues-test/issues/1"
        }]))
    );
    let labels = call(&["label", "list"])?;
    assert!(labels.as_array().ok_or("missing labels")?.contains(&json!({
        "name":"bug", "color":"d73a4a", "description":"Something isn't working"
    })));
    assert_eq!(call(&import)?.get("created"), Some(&json!([])));
    Ok(())
}

fn closed_issue(number: u32, reason: &str) -> Result<Value, Box<dyn Error>> {
    let mut issue = open_issue(number);
    let fields = issue.as_object_mut().ok_or("expected Issue")?;
    fields.insert("state".into(), json!("CLOSED"));
    fields.insert("stateReason".into(), json!(reason));
    fields.insert("closedAt".into(), json!("2025-02-02T10:12:00Z"));
    Ok(issue)
}

/// A duplicate with its original as GitHub links it on the Issue and on the closing event.
fn duplicate_issue(
    number: u32,
    original: Value,
    closed_event: Option<Value>,
) -> Result<Value, Box<dyn Error>> {
    let mut issue = closed_issue(number, "DUPLICATE")?;
    let fields = issue.as_object_mut().ok_or("expected Issue")?;
    fields.insert("duplicateOf".into(), original);
    fields.insert(
        "timelineItems".into(),
        json!({"nodes": closed_event.into_iter().collect::<Vec<_>>()}),
    );
    Ok(issue)
}

#[test]
fn imports_a_duplicate_with_the_original_link_at_the_time_of_closure() -> TestResult {
    let sandbox = project()?;
    let mut duplicate = duplicate_issue(
        7,
        json!({"url":"https://github.com/Elsewhere/Original/issues/12"}),
        Some(json!({"actor":{"login":"maintainer"},"duplicateOf":null})),
    )?;
    let fields = duplicate.as_object_mut().ok_or("expected Issue")?;
    fields.insert(
        "comments".into(),
        page(
            &json!([{
                "author":null, "createdAt":"2025-02-01T09:30:00Z", "body":"Первый\r\n🦀"
            }]),
            None,
        ),
    );
    repository(
        &sandbox,
        &page(&json!([duplicate]), None),
        &page(&json!([]), None),
    )?;
    success(&run(&sandbox, IMPORT)?)?;
    let issue = success(&run(&sandbox, &["view", "7"])?)?;
    assert_eq!(text(&issue, "author")?, "github:ghost");
    assert_eq!(text(&issue, "state")?, "closed");
    assert_eq!(text(&issue, "close_reason")?, "not_planned");
    assert_eq!(
        issue.pointer("/comments/0/body"),
        Some(&json!("Первый\r\n🦀"))
    );
    assert_eq!(
        issue.pointer("/comments/0/author"),
        Some(&json!("github:ghost"))
    );
    let note = issue
        .pointer("/comments/1")
        .ok_or("missing duplicate comment")?;
    assert_eq!(text(note, "at")?, "2025-02-02T10:12:00.000Z");
    assert_eq!(text(note, "author")?, "github:maintainer");
    assert!(text(note, "body")?.contains("https://github.com/Elsewhere/Original/issues/12"));
    Ok(())
}

#[test]
fn ordinary_not_planned_closures_and_pr_duplicates_keep_their_distinction() -> TestResult {
    let sandbox = project()?;
    let pr_duplicate = duplicate_issue(
        3,
        Value::Null,
        Some(json!({"actor":null, "duplicateOf":{"url":"https://github.com/Example/Work/pull/1"}})),
    )?;
    let issues = json!([closed_issue(2, "NOT_PLANNED")?, pr_duplicate]);
    repository(&sandbox, &page(&issues, None), &page(&json!([]), None))?;
    success(&run(&sandbox, IMPORT)?)?;
    let wontfix = success(&run(&sandbox, &["view", "2"])?)?;
    assert_eq!(text(&wontfix, "close_reason")?, "not_planned");
    assert_eq!(wontfix.get("comments"), Some(&json!([])));
    let duplicate = success(&run(&sandbox, &["view", "3"])?)?;
    let note = duplicate
        .pointer("/comments/0")
        .ok_or("missing duplicate comment")?;
    assert!(text(note, "body")?.contains("https://github.com/Example/Work/pull/1"));
    assert_eq!(text(note, "author")?, "github:ghost");
    Ok(())
}

#[test]
fn retries_the_whole_import_when_a_duplicate_target_becomes_visible() -> TestResult {
    let sandbox = project()?;
    let mut older = closed_issue(2, "COMPLETED")?;
    older
        .as_object_mut()
        .ok_or("expected Issue")?
        .insert("stateReason".into(), Value::Null);
    let issues = |original: Value| -> Result<Value, Box<dyn Error>> {
        Ok(page(
            &json!([older, duplicate_issue(7, original, None)?]),
            None,
        ))
    };
    repository(&sandbox, &issues(Value::Null)?, &page(&json!([]), None))?;
    let error = failure(&run(&sandbox, IMPORT)?, 12, "source_unavailable")?;
    assert!(text(&error, "hint")?.contains("original for duplicate #7"));
    assert_eq!(
        success(&run(&sandbox, &["list", "--state", "all"])?)?,
        json!([])
    );

    repository(
        &sandbox,
        &issues(json!({"url":"https://github.com/Example/Work/issues/2"}))?,
        &page(&json!([]), None),
    )?;
    let plan = success(&run(&sandbox, IMPORT)?)?;
    assert_eq!(plan.get("skipped"), Some(&json!([])));
    let older = success(&run(&sandbox, &["view", "2"])?)?;
    assert_eq!(text(&older, "close_reason")?, "completed");
    Ok(())
}

#[test]
fn a_duplicate_with_an_original_requires_a_closure_time() -> TestResult {
    let sandbox = project()?;
    let mut duplicate = duplicate_issue(
        7,
        json!({"url":"https://github.com/Example/Work/issues/2"}),
        None,
    )?;
    *duplicate.get_mut("closedAt").ok_or("missing closedAt")? = Value::Null;
    repository(
        &sandbox,
        &page(&json!([duplicate]), None),
        &page(&json!([]), None),
    )?;
    let error = failure(&run(&sandbox, IMPORT)?, 12, "source_unavailable")?;
    assert!(text(&error, "hint")?.contains("Missing closure time for duplicate #7."));
    Ok(())
}

// Each connection reuses the same cursor names. Paging another Issue or field
// with one of them must still yield that connection's own nodes.
fn paginate(
    sandbox: &Sandbox,
    id: &str,
    field: &str,
    nodes: &[Value],
    size: usize,
) -> Result<Value, Box<dyn Error>> {
    let mut next = None;
    for (i, chunk) in nodes.chunks(size).enumerate().rev() {
        let current = page(&json!(chunk), next.as_deref());
        if i == 0 {
            return Ok(current);
        }
        let cursor = format!("p{i}");
        reply(
            sandbox,
            &format!("{id}-{field}-{cursor}"),
            &json!({"data":{"node":{"page":current}}}),
        )?;
        next = Some(cursor);
    }
    Ok(page(&json!([]), None))
}

fn related(repo: &str, number: u32) -> Value {
    json!({"number":number, "url":format!("https://github.com/{repo}/issues/{number}"), "repository":{"nameWithOwner":repo}})
}

fn large_repository(sandbox: &Sandbox) -> TestResult {
    let labels = [
        json!({"name":"Bug","color":"abcdef","description":"First"}),
        json!({"name":"Docs","color":"ffffff","description":null}),
    ];
    let mut root = open_issue(1);
    let fields = root.as_object_mut().ok_or("expected Issue")?;
    fields.insert("stateReason".into(), json!("REOPENED"));
    fields.insert(
        "labels".into(),
        paginate(sandbox, "I_1", "labels", &labels, 1)?,
    );
    let mut children = vec![related("Elsewhere/Tree", 10)];
    children.extend((10..=110).rev().map(|n| related("Example/Work", n)));
    fields.insert(
        "subIssues".into(),
        paginate(sandbox, "I_1", "subIssues", &children, 100)?,
    );
    fields.insert(
        "blockedBy".into(),
        paginate(
            sandbox,
            "I_1",
            "blockedBy",
            &[
                related("Elsewhere/Blockers", 10),
                related("Example/Work", 10),
            ],
            1,
        )?,
    );
    let comments: Vec<_> = (1..=101).map(|i| json!({
        "body":format!("Note {i}"), "createdAt":"2025-01-02T12:34:56Z", "author":{"login":"commenter"}
    })).collect();
    fields.insert(
        "comments".into(),
        paginate(sandbox, "I_1", "comments", &comments, 100)?,
    );

    let mut issues = vec![root];
    issues.extend((10..=110).map(open_issue));
    repository(
        sandbox,
        &paginate(sandbox, "R", "issues", &issues, 25)?,
        &paginate(sandbox, "R", "labels", &labels, 1)?,
    )
}

#[test]
fn imports_all_pages_and_preserves_local_and_external_relations() -> TestResult {
    let sandbox = project()?;
    large_repository(&sandbox)?;
    let call = |args: &[&str]| success(&run(&sandbox, args)?);
    let mut dry_run = IMPORT.to_vec();
    dry_run.push("--dry-run");
    let plan = call(&dry_run)?;
    assert_eq!(
        plan.get("created").and_then(Value::as_array).map(Vec::len),
        Some(102)
    );
    assert_eq!(call(&["list"])?, json!([]));
    let applied = call(IMPORT)?;
    assert_eq!(
        applied.pointer("/mapping/Example~1Work#110"),
        Some(&json!(110))
    );
    let root = call(&["view", "1"])?;
    assert_eq!(text(&root, "body")?, "#5\r\nПривет");
    assert_eq!(text(&root, "state")?, "open");
    assert_eq!(root.get("assignee"), Some(&Value::Null));
    assert_eq!(root.get("close_reason"), Some(&Value::Null));
    assert_eq!(root.get("labels"), Some(&json!(["Bug", "Docs"])));
    let children = root
        .get("children")
        .and_then(Value::as_array)
        .ok_or("missing children")?;
    let numbers: Vec<_> = children
        .iter()
        .filter_map(|c| c.get("number")?.as_u64())
        .collect();
    assert_eq!(numbers, (10..=110).rev().collect::<Vec<_>>());
    assert_eq!(root.pointer("/blocked_by/0/number"), Some(&json!(10)));
    assert_eq!(root.get("open_blockers"), Some(&json!(1)));
    let refs = root
        .get("external_refs")
        .and_then(Value::as_array)
        .ok_or("missing refs")?;
    assert_eq!(refs.len(), 3);
    for repo in ["Elsewhere/Tree", "Elsewhere/Blockers"] {
        assert!(refs.contains(&json!({"system":"github", "key":format!("{repo}#10"), "url":format!("https://github.com/{repo}/issues/10")})));
    }
    let comments = root
        .get("comments")
        .and_then(Value::as_array)
        .ok_or("missing comments")?;
    assert_eq!(comments.len(), 101);
    for (i, comment) in comments.iter().enumerate() {
        assert_eq!(text(comment, "body")?, format!("Note {}", i + 1));
        assert_eq!(text(comment, "author")?, "github:commenter");
        assert_eq!(text(comment, "at")?, "2025-01-02T12:34:56.000Z");
    }
    Ok(())
}

#[test]
fn a_failed_continuation_leaves_the_project_untouched() -> TestResult {
    let sandbox = project()?;
    let label = json!({"name":"Bug", "color":"abcdef", "description":null});
    repository(
        &sandbox,
        &page(&json!([open_issue(1)]), Some("next")),
        &page(&json!([label]), None),
    )?;
    reply(
        &sandbox,
        "R-issues-next",
        &json!({
            "data":{"node":{"page":page(&json!([]), None)}}, "errors":[{"message":"repository access revoked"}]
        }),
    )?;
    let error = failure(&run(&sandbox, IMPORT)?, 12, "source_unavailable")?;
    assert!(text(&error, "hint")?.contains("repository access revoked"));
    assert_eq!(success(&run(&sandbox, &["list"])?)?, json!([]));
    assert_eq!(success(&run(&sandbox, &["label", "list"])?)?, json!([]));
    Ok(())
}
