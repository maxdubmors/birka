use std::path::Path;

use crate::{Result, Store};

type TestResult = std::result::Result<(), Box<dyn std::error::Error>>;

#[test]
fn panel_renders_gfm_and_only_links_existing_mentions_outside_code_and_links() -> TestResult {
    use crate::{CloseReason, IssueChange};
    let dir = tempfile::tempdir()?;
    let other = tempfile::tempdir()?;
    let cwd = dir.path();
    let mut store = Store::open(cwd)?;
    let local = store.init(cwd, Some("Here"), "owner")?;
    let remote = store.init(other.path(), Some(".."), "owner")?;
    let domain = tempfile::tempdir()?;
    let dotted = store.init(domain.path(), Some("www.example.com"), "owner")?;
    store.create(dotted.id, "owner", "Site".into(), String::new())?;
    store.create(remote.id, "owner", "Elsewhere".into(), String::new())?;
    store.create(
        local.id,
        "owner",
        r#"Notes & "review""#.into(),
        String::new(),
    )?;
    store.change_issue(
        &store.issue_target(cwd, None, "1")?,
        "owner",
        IssueChange::Close {
            reason: CloseReason::Completed,
            comment: None,
        },
    )?;
    let body = "See **#1** and Here#1, ..#1. #999 and Missing#1. Also www.example.com#1 and www.example.com#42.\n\n`#1`\n\n```\nHere#1\n```\n\n[#1](https://example.org/) [www.example.com#73](http://www.example.com#73) www.example.com/path#1\n\n~~old~~\n\n- [x] done\n\n| A |\n|---|\n| B |\n\n<script>bad()</script>\n\n[unsafe](javascript:bad)";
    store.create(local.id, "owner", "Map".into(), body.into())?;
    let view = serde_json::to_value(store.web_issue_panel(cwd, None, 2)?)?;
    let html = view
        .pointer("/issue/body_html")
        .and_then(|v| v.as_str())
        .ok_or("missing body HTML")?;
    assert_eq!(html.matches("href=\"?issue=1\"").count(), 2, "{html}");
    assert!(
        html.contains("title=\"Notes &amp; &quot;review&quot;\""),
        "{html}"
    );
    assert!(
        html.contains("<del>") && html.contains("href=\"/p/~../1\""),
        "{html}"
    );
    assert!(html.contains("#999 and Missing#1."), "{html}");
    assert!(html.contains("href=\"/p/www.example.com/1\""), "{html}");
    assert!(
        !html.contains("href=\"http://www.example.com#42\""),
        "{html}"
    );
    assert!(
        html.contains("href=\"http://www.example.com#73\"")
            && html.contains("href=\"http://www.example.com/path#1\""),
        "{html}"
    );
    assert!(
        html.contains("<del>#1</del>") && !html.contains("<del>..#1</del>"),
        "{html}"
    );
    assert!(
        html.contains("<code>#1</code>") && html.contains("<code>Here#1\n</code>"),
        "{html}"
    );
    assert!(
        html.contains("<del>old</del>")
            && html.contains("<table>")
            && html.contains("type=\"checkbox\""),
        "{html}"
    );
    assert!(
        !html.contains("<script") && !html.contains("javascript:"),
        "{html}"
    );
    Ok(())
}

#[test]
fn safe_gfm_html_survives_and_its_code_and_anchors_retain_their_boundaries() -> TestResult {
    let dir = tempfile::tempdir()?;
    let cwd = dir.path();
    let mut store = Store::open(cwd)?;
    let project = store.init(cwd, Some("Demo"), "owner")?.id;
    let body = r#"<details><summary>Build log</summary><code>#1</code> #1 <a href="https://example.org/">#1</a></details>

<p onclick="unused()">Result</p><script>unused()</script>"#;
    store.create(project, "owner", "Build".into(), body.into())?;
    let view = serde_json::to_value(store.web_issue_panel(cwd, None, 1)?)?;
    let html = view
        .pointer("/issue/body_html")
        .and_then(serde_json::Value::as_str)
        .ok_or("missing HTML")?;
    assert!(
        html.contains("<details><summary>Build log</summary><code>#1</code>"),
        "{html}"
    );
    assert_eq!(html.matches("href=\"?issue=1\"").count(), 1, "{html}");
    assert!(
        html.contains("href=\"https://example.org/\"") && html.contains("<p>Result</p>"),
        "{html}"
    );
    assert!(
        !html.contains("unused") && !html.contains("onclick"),
        "{html}"
    );
    Ok(())
}

#[test]
fn markdown_opens_matching_external_urls_and_scratch_paths_in_the_owning_project() -> TestResult {
    use crate::RelationEdit;
    let dir = tempfile::tempdir()?;
    let elsewhere = tempfile::tempdir()?;
    let cwd = dir.path();
    let mut store = Store::open(cwd)?;
    let local = store.init(cwd, Some("Local"), "owner")?.id;
    let other = store.init(elsewhere.path(), Some("Other"), "owner")?.id;
    let create =
        |store: &mut Store, project, title: &str, body: &str, refs: &[&str]| -> Result<_> {
            store.create_with(
                project,
                "owner",
                title.into(),
                body.into(),
                &[],
                &RelationEdit {
                    add_refs: refs.iter().map(|r| r.parse()).collect::<Result<_>>()?,
                    ..RelationEdit::default()
                },
            )
        };
    create(
        &mut store,
        other,
        "Other Issue",
        "",
        &[
            "github:other=https://example.org/other",
            "scratch:.scratch/other/map.md",
        ],
    )?;
    create(
        &mut store,
        local,
        "Map",
        "https://example.org/42 [notes](.scratch/release/notes.md) [**relative**](../notes.md) [nearby](./../notes.md) [external](https://example.org/other) [other](.scratch/other/map.md)",
        &["scratch:.scratch/release/drafts/map.md"],
    )?;
    create(
        &mut store,
        local,
        "Notes",
        "",
        &[
            "github:42=https://example.org/42",
            "scratch:.scratch/release/notes.md",
        ],
    )?;
    // Imported references after the source identify related objects. Their
    // alphabetic order must not change the base directory of this document.
    let target = store.issue_target(cwd, None, "1")?;
    store.change_issue(
        &target,
        "owner",
        crate::IssueChange::Edit(Box::new(crate::IssueEdit {
            relations: RelationEdit {
                add_related_refs: vec!["scratch:.scratch/elsewhere/earlier.md".parse()?],
                ..RelationEdit::default()
            },
            ..crate::IssueEdit::default()
        })),
    )?;
    let view = serde_json::to_value(store.web_issue_panel(cwd, None, 1)?)?;
    let html = view
        .pointer("/issue/body_html")
        .and_then(|v| v.as_str())
        .ok_or("missing HTML")?;
    assert_eq!(html.matches("href=\"?issue=2\"").count(), 4, "{html}");
    assert!(html.contains("<strong>relative</strong>"), "{html}");
    assert!(
        html.contains("href=\"https://example.org/other\"")
            && html.contains("href=\".scratch/other/map.md\""),
        "{html}"
    );
    Ok(())
}

#[test]
fn panel_resolves_the_issue_number_within_the_selected_project() -> TestResult {
    use serde_json::{json, to_value};

    let dir = tempfile::tempdir()?;
    let other = tempfile::tempdir()?;
    let cwd = dir.path();
    let mut store = Store::open(cwd)?;
    let first = store.init(cwd, Some("First"), "owner")?;
    let second = store.init(other.path(), Some("Second"), "guest")?;
    store.create(first.id, "owner", "Report".into(), String::new())?;
    store.create(second.id, "guest", "Other report".into(), String::new())?;

    let panel = |project, number| -> Result<_> {
        Ok(to_value(store.web_issue_panel(cwd, project, number)?)?)
    };
    let view = panel(None, 1)?;
    assert_eq!(view.get("seq"), Some(&json!(4)));
    assert_eq!(view.pointer("/issue/number"), Some(&json!("1")));
    assert_eq!(view.pointer("/issue/title"), Some(&json!("Report")));
    assert_eq!(
        view.pointer("/issue/author"),
        Some(&json!({"full":"owner", "short":"owner"}))
    );
    assert_eq!(view.pointer("/issue/state"), Some(&json!("open")));
    assert_eq!(view.pointer("/issue/revision"), Some(&json!(1)));
    assert_eq!(
        panel(Some("second"), 1)?.pointer("/issue/title"),
        Some(&json!("Other report"))
    );
    assert_eq!(panel(None, 9)?.get("issue"), Some(&json!(null)));
    assert_eq!(panel(Some("absent"), 1)?.get("issue"), Some(&json!(null)));
    Ok(())
}

#[test]
fn references_without_a_source_file_and_opaque_non_web_urls() -> TestResult {
    use crate::RelationEdit;
    use serde_json::{json, to_value};
    let dir = tempfile::tempdir()?;
    let cwd = dir.path();
    let mut store = Store::open(cwd)?;
    let project = store.init(cwd, Some("Demo"), "owner")?.id;
    store.create(
        project,
        "owner",
        "Report".into(),
        "[Notes](./.scratch/notes%20v1.md) [design](https://example.org/design)".into(),
    )?;
    let refs = [
        "github:notes=https://example.org/notes",
        "scratch:.scratch/notes v1.md",
        "local:notes=file:///notes",
    ];
    store.create_with(
        project,
        "owner",
        "Notes".into(),
        String::new(),
        &[],
        &RelationEdit {
            add_refs: refs.iter().map(|r| r.parse()).collect::<Result<_>>()?,
            add_related_refs: vec!["wiki:design=https://example.org/design".parse()?],
            ..RelationEdit::default()
        },
    )?;
    let view = to_value(store.web_issue_panel(cwd, None, 1)?)?;
    assert!(
        view.pointer("/issue/body_html")
            .and_then(|v| v.as_str())
            .is_some_and(|s| s.matches("href=\"?issue=2\"").count() == 2)
    );
    let notes = to_value(store.web_issue_panel(cwd, None, 2)?)?;
    assert_eq!(
        notes.pointer("/issue/external_refs"),
        Some(&json!([
            {"label":"github:notes", "href":"https://example.org/notes"},
            {"label":"local:notes=file:///notes", "href":null},
            {"label":"scratch:.scratch/notes v1.md", "href":null},
            {"label":"wiki:design", "href":"https://example.org/design"}
        ]))
    );
    Ok(())
}

#[test]
fn scratch_links_resolve_from_the_document_or_project_and_stay_inside_the_checkout() -> TestResult {
    use crate::RelationEdit;
    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path())?;
    let project = store.init(dir.path(), Some("Demo"), "owner")?.id;
    let body = "[parent](../notes.md?view=1#build) [root](./.scratch/v1:notes.md)
[space](./note%20one.md) [fragment](#section) [site](https://example.org/note)
[absolute](/notes.md) [outside](../../../.scratch/notes.md)";
    for (title, body, refs) in [
        ("Plan", body, vec![".scratch/release/plan.md"]),
        (
            "Notes",
            "",
            vec![
                ".scratch/notes.md",
                ".scratch/v1:notes.md",
                ".scratch/release/note one.md",
            ],
        ),
        ("Release directory", "", vec![".scratch/release"]),
    ] {
        store.create_with(
            project,
            "owner",
            title.into(),
            body.into(),
            &[],
            &RelationEdit {
                add_refs: refs
                    .into_iter()
                    .map(|r| format!("scratch:{r}").parse())
                    .collect::<Result<_>>()?,
                ..RelationEdit::default()
            },
        )?;
    }
    let view = serde_json::to_value(store.web_issue_panel(dir.path(), None, 1)?)?;
    let html = view
        .pointer("/issue/body_html")
        .and_then(|v| v.as_str())
        .ok_or("missing HTML")?;
    assert_eq!(html.matches("href=\"?issue=2\"").count(), 3, "{html}");
    for url in [
        "#section",
        "https://example.org/note",
        "/notes.md",
        "../../../.scratch/notes.md",
    ] {
        assert!(html.contains(&format!("href=\"{url}\"")), "{html}");
    }
    Ok(())
}

#[test]
fn panel_shows_positioned_children_progress_frontier_and_both_blocker_directions() -> TestResult {
    use crate::{CloseReason, IssueChange, ParentChange, RelationEdit};
    use serde_json::{json, to_value};

    let dir = tempfile::tempdir()?;
    let cwd = dir.path();
    let mut store = Store::open(cwd)?;
    let project = store.init(cwd, Some("Demo"), "owner")?.id;
    store.create(project, "owner", "Release".into(), String::new())?;
    for (title, parent, blockers) in [
        ("Build", "1", vec![]),
        ("Test", "1", vec!["2".into()]),
        ("Package", "2", vec!["1".into()]),
        ("Ship", "1", vec![]),
    ] {
        store.create_with(
            project,
            "owner",
            title.into(),
            String::new(),
            &[],
            &RelationEdit {
                parent: ParentChange::Set(parent.into()),
                add_blocked_by: blockers,
                ..RelationEdit::default()
            },
        )?;
    }
    for number in ["4", "5"] {
        let target = store.issue_target(cwd, None, number)?;
        store.change_issue(
            &target,
            "owner",
            IssueChange::Close {
                reason: CloseReason::NotPlanned,
                comment: None,
            },
        )?;
    }
    let panel = |n| -> Result<_> { Ok(to_value(store.web_issue_panel(cwd, None, n)?)?) };
    let root = panel(1)?;
    assert_eq!(
        root.pointer("/issue/progress"),
        Some(&json!({"closed": 1, "total": 3}))
    );
    assert_eq!(
        root.pointer("/issue/children"),
        Some(&json!([
            {"number":"2","title":"Build","state":"open","progress":{"closed":1,"total":1},"frontier":true},
            {"number":"3","title":"Test","state":"open","progress":{"closed":0,"total":0},"frontier":false},
            {"number":"5","title":"Ship","state":"closed","progress":{"closed":0,"total":0},"frontier":false}
        ]))
    );
    assert_eq!(
        root.pointer("/issue/blocks"),
        Some(&json!([{"number":"4","title":"Package","state":"closed"}]))
    );
    let child = panel(4)?;
    assert_eq!(
        child.pointer("/issue/activity/1/kind"),
        Some(&json!("parent_changed"))
    );
    assert_eq!(child.pointer("/issue/activity/1/parent"), Some(&json!("2")));
    assert_eq!(
        child.pointer("/issue/activity/2/kind"),
        Some(&json!("blocker_added"))
    );
    assert_eq!(
        child.pointer("/issue/activity/2/blocker"),
        Some(&json!("1"))
    );
    assert_eq!(
        child.pointer("/issue/blocked_by"),
        Some(&json!([{"number":"1","title":"Release","state":"open"}]))
    );
    assert_eq!(
        child.pointer("/issue/close_reason"),
        Some(&json!("not_planned"))
    );
    Ok(())
}

#[test]
fn panel_activity_interleaves_comments_and_records_the_revision_of_each_content_edit() -> TestResult
{
    use serde_json::{Value, json};
    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path())?;
    edit_and_discuss_release(&mut store, dir.path())?;
    let view = serde_json::to_value(store.web_issue_panel(dir.path(), None, 1)?)?;
    let activity = view
        .pointer("/issue/activity")
        .and_then(Value::as_array)
        .ok_or("missing activity")?;
    let events: Vec<_> = activity
        .iter()
        .map(|e| (e.get("kind"), e.get("revision")))
        .collect();
    assert_eq!(
        serde_json::to_value(events)?,
        json!([
            ["created", null],
            ["edited", 2],
            ["edited", null],
            ["comment", null],
            ["edited", 3],
            ["claimed", null],
            ["closed", null]
        ])
    );
    assert_eq!(
        view.pointer("/issue/activity/2/labels/add"),
        Some(&json!(["Docs"]))
    );
    assert_eq!(
        view.pointer("/issue/activity/3/actor/full"),
        Some(&json!("reader"))
    );
    let html = view
        .pointer("/issue/activity/3/html")
        .and_then(Value::as_str)
        .ok_or("missing comment HTML")?;
    assert!(
        html.contains("<strong>Check</strong>") && html.contains("href=\"?issue=1\""),
        "{html}"
    );
    assert_eq!(
        view.pointer("/issue/activity/4/body_changed"),
        Some(&json!(true))
    );
    assert_eq!(
        view.pointer("/issue/activity/6/reason"),
        Some(&json!("completed"))
    );
    assert_eq!(
        view.pointer("/issue/assignee/short"),
        Some(&json!("builder"))
    );
    Ok(())
}

fn edit_and_discuss_release(store: &mut Store, cwd: &Path) -> Result<()> {
    use crate::{ClaimTarget, CloseReason, IssueChange, IssueEdit, Label, LabelChanges};
    let project = store.init(cwd, Some("Demo"), "owner")?.id;
    store.create_label(
        project,
        "owner",
        Label {
            name: "Docs".into(),
            description: None,
            color: None,
        },
    )?;
    store.create(project, "owner", "Release".into(), String::new())?;
    let target = store.issue_target(cwd, None, "1")?;
    store.change_issue(
        &target,
        "owner",
        IssueChange::Edit(Box::new(IssueEdit {
            title: Some("Notes".into()),
            ..IssueEdit::default()
        })),
    )?;
    store.change_issue(
        &target,
        "owner",
        IssueChange::Edit(Box::new(IssueEdit {
            labels: LabelChanges {
                add: vec!["Docs".into()],
                remove: vec![],
            },
            ..IssueEdit::default()
        })),
    )?;
    store.change_issue(
        &target,
        "reader",
        IssueChange::Comment {
            body: "**Check** #1".into(),
        },
    )?;
    store.change_issue(
        &target,
        "owner",
        IssueChange::Edit(Box::new(IssueEdit {
            title: Some("Final".into()),
            body: Some("Published".into()),
            ..IssueEdit::default()
        })),
    )?;
    store.claim(cwd, None, ClaimTarget::Issue("1"), "builder".into())?;
    store.change_issue(
        &target,
        "owner",
        IssueChange::Close {
            reason: CloseReason::Completed,
            comment: None,
        },
    )?;
    Ok(())
}

#[test]
fn old_issue_activity_uses_the_current_name_for_each_actor() -> TestResult {
    use serde_json::json;
    let cwd = tempfile::tempdir()?;
    let mut store = Store::open(cwd.path())?;
    let project = store.init(cwd.path(), Some("Local"), "owner")?.id;
    store.create(project, "author", "Review".into(), String::new())?;
    let reviewer = "codex:thread-0123456789";
    let target = store.issue_target(cwd.path(), None, "1")?;
    store.change_issue(
        &target,
        "author",
        crate::IssueChange::Edit(Box::new(crate::IssueEdit {
            assignee: crate::AssigneeChange::Set(reviewer.into()),
            ..Default::default()
        })),
    )?;
    store.set_display_name(
        project,
        crate::ActorName::stored(reviewer, Some(6)),
        "Review code",
    )?;
    store.set_display_name(project, "author".into(), "Write code")?;
    let panel = serde_json::to_value(store.web_issue_panel(cwd.path(), None, 1)?)?;
    let author =
        json!({"short":"author","full":"author","display":"Write code","source":"explicit"});
    let assignee = json!({"short":"codex:23456789","full":reviewer,"display":"Review code","source":"explicit"});
    assert_eq!(panel.pointer("/issue/author"), Some(&author));
    assert_eq!(panel.pointer("/issue/activity/0/actor"), Some(&author));
    assert_eq!(panel.pointer("/issue/assignee"), Some(&assignee));
    assert_eq!(panel.pointer("/issue/activity/1/assignee"), Some(&assignee));
    store.set_display_name(project, reviewer.into(), "")?;
    let panel = serde_json::to_value(store.web_issue_panel(cwd.path(), None, 1)?)?;
    let short = json!({"short":"codex:23456789","full":reviewer});
    assert_eq!(panel.pointer("/issue/assignee"), Some(&short));
    assert_eq!(panel.pointer("/issue/activity/1/assignee"), Some(&short));
    Ok(())
}
