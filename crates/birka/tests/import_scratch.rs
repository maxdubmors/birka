mod common;

use std::{error::Error, fs};

use birka_testkit::Sandbox;
use common::{BIRKA, TestResult, success, text};
use serde_json::{Value, json};

fn call(sandbox: &Sandbox, args: &[&str]) -> Result<Value, Box<dyn Error>> {
    success(&sandbox.run(sandbox.command(&*BIRKA).arg("--json").args(args))?)
}

fn array<'a>(value: &'a Value, field: &str) -> Result<&'a Vec<Value>, String> {
    value
        .get(field)
        .and_then(Value::as_array)
        .ok_or_else(|| format!("Missing array {field} in {value}"))
}

fn file(sandbox: &Sandbox, path: &str, markdown: &str) -> TestResult {
    let path = sandbox.root().join("project").join(path);
    fs::create_dir_all(path.parent().ok_or("missing fixture directory")?)?;
    fs::write(path, markdown)?;
    Ok(())
}

#[test]
fn efforts_import_in_name_order_with_new_numbers_and_source_references() -> TestResult {
    let sandbox = Sandbox::new()?;
    call(&sandbox, &["init", "Demo"])?;
    call(&sandbox, &["create", "--title", "Already here"])?;
    file(&sandbox, ".scratch/zeta/spec.md", "# Second effort")?;
    file(
        &sandbox,
        ".scratch/alpha/issues/100-last.md",
        "\u{feff}# 100: Last",
    )?;
    file(
        &sandbox,
        ".scratch/alpha/issues/09-first.md",
        "Status: open\n\n# 09 — First",
    )?;
    file(
        &sandbox,
        ".scratch/alpha/map.md",
        "# First effort\nMap body",
    )?;
    file(&sandbox, ".scratch/alpha/spec.md", "# Extra spec")?;
    file(&sandbox, ".scratch/alpha/notes/research.md", "Notes")?;
    std::os::unix::fs::symlink(
        "spec.md",
        sandbox.root().join("project/.scratch/alpha/linked.md"),
    )?;
    let preview = call(
        &sandbox,
        &["import", "--from", "scratch", ".scratch", "--dry-run"],
    )?;
    let created = json!([
        {"ref":".scratch/alpha/map.md","number":2},
        {"ref":".scratch/alpha/issues/09-first.md","number":3},
        {"ref":".scratch/alpha/issues/100-last.md","number":4},
        {"ref":".scratch/zeta/spec.md","number":5}
    ]);
    assert_eq!(preview.get("created"), Some(&created));
    assert!(preview.get("mapping").is_none());
    let warnings = array(&preview, "warnings")?;
    assert_eq!(warnings.len(), 3);
    for path in [
        "alpha/spec.md",
        "alpha/notes/research.md",
        "alpha/linked.md",
    ] {
        assert!(
            warnings
                .iter()
                .any(|w| w.as_str().is_some_and(|s| s.contains(path)))
        );
    }
    let applied = call(&sandbox, &["import", "--from", "scratch", ".scratch"])?;
    assert_eq!(applied.get("created"), Some(&created));
    assert_eq!(array(&applied, "warnings")?, warnings);
    let root = call(&sandbox, &["view", "2"])?;
    assert_eq!(text(&root, "title")?, "First effort");
    assert_eq!(text(&root, "body")?, "Map body");
    assert_eq!(root.get("labels"), Some(&json!(["wayfinder:map"])));
    assert_eq!(root.pointer("/children/0/title"), Some(&json!("First")));
    assert_eq!(root.pointer("/children/1/title"), Some(&json!("Last")));
    let spec = call(&sandbox, &["view", "5"])?;
    assert_eq!(spec.get("labels"), Some(&json!([])));
    assert_eq!(
        spec.get("external_refs"),
        Some(&json!([{"system":"scratch","key":".scratch/zeta/spec.md","url":null}]))
    );
    let again = call(&sandbox, &["import", "--from", "scratch", "./.scratch"])?;
    assert_eq!(again.get("created"), Some(&json!([])));
    assert_eq!(again.get("skipped"), Some(&created));
    Ok(())
}

#[test]
fn scratch_headers_set_state_and_labels_and_preserve_unrecognized_markdown() -> TestResult {
    let sandbox = Sandbox::new()?;
    call(&sandbox, &["init", "Demo"])?;
    file(&sandbox, ".scratch/map/map.md", "# Map")?;
    for (number, status) in [
        (1, "resolved"),
        (2, "completed"),
        (3, "done"),
        (4, "wontfix"),
        (5, "needs-triage"),
        (6, "needs-info"),
        (7, "ready-for-agent"),
        (8, "ready-for-human"),
        (9, "claimed"),
    ] {
        let status_line = if number % 2 == 0 {
            "Status:"
        } else {
            "**Status:**"
        };
        file(
            &sandbox,
            &format!(".scratch/map/issues/{number:02}-ticket.md"),
            &format!(
                "# {number}: Ticket\r\n{status_line} {status}\r\nType: task\r\nТекст без перевода строки"
            ),
        )?;
    }
    let unknown = "**Status:** someday\r\nType: ???\r\n\r\n```md\r\nStatus: done\r\n```\r\n### Example\r\nType: task";
    file(
        &sandbox,
        ".scratch/map/issues/10-future.md",
        &format!("# 10: Future\r\n**Type:** research\r\n{unknown}"),
    )?;
    let before = chrono::Utc::now().timestamp_millis();
    let plan = call(
        &sandbox,
        &[
            "--actor",
            "the importer",
            "import",
            "--from",
            "scratch",
            ".scratch",
        ],
    )?;
    let after = chrono::Utc::now().timestamp_millis();
    let warnings = array(&plan, "warnings")?;
    assert_eq!(warnings.len(), 2);
    for value in ["someday", "???"] {
        assert!(warnings.iter().any(|w| {
            w.as_str()
                .is_some_and(|s| s.contains("10-future.md") && s.contains(value))
        }));
    }
    for (number, reason, triage) in [
        (2, Some("completed"), None),
        (3, Some("completed"), None),
        (4, Some("completed"), None),
        (5, Some("not_planned"), Some("wontfix")),
        (6, None, Some("needs-triage")),
        (7, None, Some("needs-info")),
        (8, None, Some("ready-for-agent")),
        (9, None, Some("ready-for-human")),
        (10, None, None),
    ] {
        let issue = call(&sandbox, &["view", &number.to_string()])?;
        assert_eq!(text(&issue, "body")?, "Текст без перевода строки");
        assert_eq!(text(&issue, "author")?, "the importer");
        let created = chrono::DateTime::parse_from_rfc3339(text(&issue, "created_at")?)?;
        assert!((before..=after).contains(&created.timestamp_millis()));
        assert_eq!(
            text(&issue, "state")?,
            if reason.is_some() { "closed" } else { "open" }
        );
        assert_eq!(issue.get("close_reason"), Some(&json!(reason)));
        assert_eq!(issue.get("assignee"), Some(&Value::Null));
        let mut labels = vec!["wayfinder:task"];
        labels.extend(triage);
        labels.sort_unstable();
        assert_eq!(issue.get("labels"), Some(&json!(labels)));
    }
    let future = call(&sandbox, &["view", "11"])?;
    assert_eq!(text(&future, "body")?, unknown);
    assert_eq!(text(&future, "state")?, "open");
    assert_eq!(future.get("labels"), Some(&json!(["wayfinder:research"])));
    Ok(())
}

// The ticket follows `<local-ticket-template>` from mattpocock-skills 1.3.1
// `skills/engineering/to-tickets/SKILL.md`.
#[test]
fn removed_header_paragraphs_and_sections_leave_no_blank_gaps() -> TestResult {
    let sandbox = Sandbox::new()?;
    call(&sandbox, &["init", "Demo"])?;
    file(&sandbox, ".scratch/feat/spec.md", "# Feature\n")?;
    file(
        &sandbox,
        ".scratch/feat/issues/01-first.md",
        concat!(
            "# 01: First\n\n",
            "**What to build:** the thing.\n\n",
            "**Blocked by:** None (can start immediately)\n\n",
            "**Status:** ready-for-agent\n\n",
            "- [ ] Criterion\n\n",
            "## Answer\n\nDone.\n\n",
            "## Notes\n\nLast\n",
        ),
    )?;
    call(&sandbox, &["import", "--from", "scratch", ".scratch"])?;
    let issue = call(&sandbox, &["view", "2"])?;
    assert_eq!(
        text(&issue, "body")?,
        "**What to build:** the thing.\n\n- [ ] Criterion\n\n## Notes\n\nLast\n"
    );
    Ok(())
}

#[test]
fn blockers_resolve_within_an_effort_including_forward_and_previously_imported_tickets()
-> TestResult {
    let sandbox = Sandbox::new()?;
    call(&sandbox, &["init", "Demo"])?;
    file(&sandbox, ".scratch/a/spec.md", "# A")?;
    file(&sandbox, ".scratch/a/issues/01-elsewhere.md", "# Elsewhere")?;
    file(&sandbox, ".scratch/b/map.md", "# B")?;
    file(
        &sandbox,
        ".scratch/b/issues/07-existing.md",
        "# Seven\nBlocked by: None (can start immediately).\nBody",
    )?;
    call(&sandbox, &["import", "--from", "scratch", ".scratch"])?;
    file(
        &sandbox,
        ".scratch/b/issues/02-work.md",
        "# Work\n**Blocked by:** 07 — Ввод, вывод, [Later, too](11-later.md)\nBody",
    )?;
    file(
        &sandbox,
        ".scratch/b/issues/03-missing.md",
        "# Missing\nBlocked by: 07, 01\nBody",
    )?;
    file(
        &sandbox,
        ".scratch/b/issues/11-later.md",
        "# Later\nBlocked by: none\nBody",
    )?;
    let plan = call(&sandbox, &["import", "--from", "scratch", ".scratch"])?;
    let warnings = array(&plan, "warnings")?;
    assert_eq!(warnings.len(), 1);
    assert!(
        warnings
            .first()
            .and_then(Value::as_str)
            .is_some_and(|w| w.contains("03-missing.md") && w.contains("07, 01"))
    );
    let existing = call(&sandbox, &["view", "4"])?;
    assert_eq!(text(&existing, "body")?, "Body");
    assert_eq!(existing.get("position"), Some(&json!(3)));
    let work = call(&sandbox, &["view", "5"])?;
    let blockers: Vec<_> = array(&work, "blocked_by")?
        .iter()
        .filter_map(|b| b.get("number"))
        .collect();
    assert_eq!(blockers, [&json!(4), &json!(7)]);
    assert_eq!(text(&work, "body")?, "Body");
    assert_eq!(work.get("position"), Some(&json!(1)));
    let missing = call(&sandbox, &["view", "6"])?;
    assert_eq!(text(&missing, "body")?, "Blocked by: 07, 01\nBody");
    assert_eq!(missing.get("blocked_by"), Some(&json!([])));
    Ok(())
}

#[test]
fn tickets_with_the_same_number_can_only_be_referenced_by_filename() -> TestResult {
    let sandbox = Sandbox::new()?;
    call(&sandbox, &["init", "Demo"])?;
    file(&sandbox, ".scratch/a/map.md", "# Plan\nBlocked by: #1")?;
    file(&sandbox, ".scratch/a/issues/01-first.md", "# First")?;
    file(
        &sandbox,
        ".scratch/a/issues/1-second.md",
        "# Second\nBlocked by: [First](./issues/01-first.md)",
    )?;
    let plan = call(&sandbox, &["import", "--from", "scratch", ".scratch"])?;
    assert_eq!(
        plan.get("warnings"),
        Some(&json!([".scratch/a/map.md: unrecognized Blocked by: #1"]))
    );
    let map = call(&sandbox, &["view", "1"])?;
    assert_eq!(text(&map, "body")?, "Blocked by: #1");
    assert_eq!(map.get("blocked_by"), Some(&json!([])));
    let second = call(&sandbox, &["view", "3"])?;
    assert_eq!(second.pointer("/blocked_by/0/number"), Some(&json!(2)));
    Ok(())
}

#[test]
fn answers_and_comment_items_keep_markdown_and_import_once_in_source_order() -> TestResult {
    let sandbox = Sandbox::new()?;
    call(&sandbox, &["init", "Demo"])?;
    let markdown = concat!(
        "# Map\r\nNotes #99\r\n",
        "## Answer\r\n\r\nРешение **принято**.\r\n\r\n### Details\r\n",
        "```md\r\n## Comments\r\n- In the example\r\n```\r\n\r\n",
        "## Comments\r\n- First\r\n  continued\r\n  - nested\r\n- Second 😊\r\n\r\n",
        "## Notes\r\nKeep this last line"
    );
    file(&sandbox, ".scratch/one/map.md", markdown)?;
    let args = [
        "--actor", "reader", "import", "--from", "scratch", ".scratch",
    ];
    let plan = call(&sandbox, &args)?;
    assert_eq!(plan.get("warnings"), Some(&json!([])));
    let root = call(&sandbox, &["view", "1"])?;
    assert_eq!(
        text(&root, "body")?,
        "Notes #99\r\n## Notes\r\nKeep this last line"
    );
    let comments = array(&root, "comments")?;
    let bodies: Vec<_> = comments
        .iter()
        .map(|c| text(c, "body"))
        .collect::<Result<_, _>>()?;
    assert_eq!(
        bodies,
        [
            "Решение **принято**.\r\n\r\n### Details\r\n```md\r\n## Comments\r\n- In the example\r\n```",
            "First\r\n  continued\r\n  - nested",
            "Second 😊"
        ]
    );
    for comment in comments {
        assert_eq!(text(comment, "author")?, "reader");
        assert_eq!(text(comment, "at")?, text(&root, "created_at")?);
    }
    let history = call(&sandbox, &["history", "--since", "0"])?;
    file(
        &sandbox,
        ".scratch/one/map.md",
        "# Rewritten\nType: research\n## Comments\n- New",
    )?;
    let repeat = call(&sandbox, &args)?;
    assert_eq!(repeat.get("labels"), Some(&json!([])));
    assert_eq!(call(&sandbox, &["view", "1"])?, root);
    assert_eq!(call(&sandbox, &["history", "--since", "0"])?, history);
    Ok(())
}

#[test]
fn out_of_scope_concepts_import_as_closed_independent_issues() -> TestResult {
    let sandbox = Sandbox::new()?;
    call(&sandbox, &["init", "Demo"])?;
    file(&sandbox, ".scratch/effort/spec.md", "# Planned")?;
    file(
        &sandbox,
        ".out-of-scope/dark-mode.md",
        "# Dark Mode\nStatus: done\n## Prior requests\n- #42",
    )?;
    file(
        &sandbox,
        ".out-of-scope/plugins.md",
        "Why plugins are outside this project.",
    )?;
    let plan = call(&sandbox, &["import", "--from", "scratch", ".scratch"])?;
    assert_eq!(plan.get("warnings"), Some(&json!([])));
    assert_eq!(array(&plan, "created")?.len(), 3);
    for (path, title, body) in [
        (
            ".out-of-scope/dark-mode.md",
            "Dark Mode",
            "## Prior requests\n- #42",
        ),
        (
            ".out-of-scope/plugins.md",
            "plugins",
            "Why plugins are outside this project.",
        ),
    ] {
        let found = call(
            &sandbox,
            &[
                "list",
                "--state",
                "closed",
                "--ref",
                &format!("scratch:{path}"),
            ],
        )?;
        let issue = found.pointer("/0").ok_or("missing rejected concept")?;
        assert_eq!(text(issue, "title")?, title);
        assert_eq!(text(issue, "body")?, body);
        assert_eq!(issue.get("labels"), Some(&json!(["out-of-scope"])));
        assert_eq!(text(issue, "close_reason")?, "not_planned");
        assert_eq!(issue.get("parent"), Some(&Value::Null));
        assert_eq!(text(issue, "closed_at")?, text(issue, "created_at")?);
    }
    Ok(())
}

#[test]
fn source_references_start_with_the_name_of_the_imported_directory() -> TestResult {
    let sandbox = Sandbox::new()?;
    call(&sandbox, &["init", "Demo"])?;
    file(&sandbox, "plans/effort/spec.md", "# Planned")?;
    file(&sandbox, ".out-of-scope/rejected.md", "# Rejected")?;
    let plan = call(&sandbox, &["import", "--from", "scratch", "plans"])?;
    assert_eq!(
        plan.get("created"),
        Some(&json!([{"ref":"plans/effort/spec.md","number":1}]))
    );
    Ok(())
}

#[test]
fn uncertain_metadata_keeps_an_issue_open_for_review() -> TestResult {
    let sandbox = Sandbox::new()?;
    call(&sandbox, &["init", "Demo"])?;
    file(
        &sandbox,
        ".scratch/a/spec.md",
        "# Scope\nStatus: done\nBlocked by: probably next week",
    )?;
    let plan = call(&sandbox, &["import", "--from", "scratch", ".scratch"])?;
    assert_eq!(array(&plan, "warnings")?.len(), 1);
    let issue = call(&sandbox, &["view", "1"])?;
    assert_eq!(text(&issue, "state")?, "open");
    assert_eq!(issue.get("closed_at"), Some(&Value::Null));
    assert!(text(&issue, "body")?.contains("Blocked by: probably next week"));
    Ok(())
}

#[test]
fn metadata_examples_in_markdown_are_preserved_literally() -> TestResult {
    let sandbox = Sandbox::new()?;
    call(&sandbox, &["init", "Demo"])?;
    let body = "Example: `fields\nStatus: done\nType: task\nend`.\n\n> **Status:** resolved";
    file(
        &sandbox,
        ".scratch/guide/spec.md",
        &format!("# Examples\n{body}"),
    )?;
    call(&sandbox, &["import", "--from", "scratch", ".scratch"])?;
    let issue = call(&sandbox, &["view", "1"])?;
    assert_eq!(text(&issue, "body")?, body);
    assert_eq!(text(&issue, "state")?, "open");
    assert_eq!(issue.get("labels"), Some(&json!([])));
    Ok(())
}

#[test]
fn unreadable_markdown_reports_the_file_and_leaves_the_project_untouched() -> TestResult {
    let sandbox = Sandbox::new()?;
    call(&sandbox, &["init", "Demo"])?;
    file(&sandbox, ".scratch/one/map.md", "# One")?;
    let bad = ".scratch/one/issues/01-bad.md";
    file(&sandbox, bad, "")?;
    fs::write(sandbox.root().join("project").join(bad), [0xff])?;
    let output = sandbox.run(
        sandbox
            .command(&*BIRKA)
            .args(["--json", "import", "--from", "scratch", ".scratch"]),
    )?;
    let error = common::failure(&output, 7, "invalid")?;
    assert!(
        error
            .pointer("/data/detail")
            .and_then(Value::as_str)
            .is_some_and(|s| s.contains(bad))
    );
    assert!(common::text(&error, "hint")?.contains("UTF-8"));
    assert_eq!(call(&sandbox, &["list"])?, json!([]));
    assert_eq!(call(&sandbox, &["label", "list"])?, json!([]));
    Ok(())
}

#[test]
fn a_blocker_cycle_points_back_to_the_scratch_files_and_rolls_back() -> TestResult {
    let sandbox = Sandbox::new()?;
    call(&sandbox, &["init", "Demo"])?;
    file(&sandbox, ".scratch/one/map.md", "# One")?;
    file(&sandbox, ".scratch/one/issues/01-left.md", "Blocked by: 02")?;
    file(
        &sandbox,
        ".scratch/one/issues/02-right.md",
        "Blocked by: 01",
    )?;
    let output = sandbox.run(
        sandbox
            .command(&*BIRKA)
            .args(["--json", "import", "--from", "scratch", ".scratch"]),
    )?;
    let error = common::failure(&output, 7, "invalid")?;
    assert!(text(&error, "hint")?.contains("Blocked by:"));
    assert_eq!(call(&sandbox, &["list"])?, json!([]));
    Ok(())
}
