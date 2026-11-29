use birka_testkit::Sandbox;
use serde_json::json;

use super::edit_relations;
use crate::{ErrorCode, ExternalRef, HistoryQuery, ListQuery, RelationEdit, Store};

type TestResult = Result<(), Box<dyn std::error::Error>>;

#[test]
fn external_ref_syntax_preserves_opaque_keys_and_urls() -> TestResult {
    for (value, system, key, url) in [
        ("git-2:Proto:ветка A", "git-2", "Proto:ветка A", None),
        (
            "scratch:dir/line\tbreak",
            "scratch",
            "dir/line\tbreak",
            None,
        ),
        (
            "pr:org/repo#9=https://pr/9?a=b",
            "pr",
            "org/repo#9",
            Some("https://pr/9?a=b"),
        ),
    ] {
        let reference: ExternalRef = value.parse()?;
        assert_eq!(
            (
                reference.system.as_str(),
                reference.key.as_str(),
                reference.url.as_deref()
            ),
            (system, key, url)
        );
        assert_eq!(reference.to_string(), value);
    }
    for invalid in [
        "missing", ":key", "ABC:key", "a.b:key", "т:key", "a:", "a:=url", "a:k=",
    ] {
        assert!(
            invalid
                .parse::<ExternalRef>()
                .is_err_and(|e| e.code == ErrorCode::Invalid),
            "{invalid:?}"
        );
    }
    Ok(())
}

#[test]
fn external_ref_edits_and_lookup_use_the_pair_within_each_issue() -> TestResult {
    let sandbox = Sandbox::new()?;
    let cwd = sandbox.root().join("project");
    let mut store = Store::open(&sandbox.root().join("data"))?;
    let demo = store.init(&cwd, Some("Demo"), "owner")?.id;
    let other = store
        .init(&sandbox.root().join("home"), Some("Other"), "owner")?
        .id;
    for (project, title, refs) in [
        (demo, "First", vec!["pr:9=original", "pr:9=retry"]),
        (demo, "Second", vec!["pr:9"]),
        (demo, "Different pairs", vec!["branch:9", "pr:90"]),
        (other, "Other Project", vec!["pr:9"]),
    ] {
        let add_refs = refs
            .into_iter()
            .map(str::parse)
            .collect::<crate::Result<_>>()?;
        store.create_with(
            project,
            "owner",
            title.into(),
            String::new(),
            &[],
            &RelationEdit {
                add_refs,
                ..RelationEdit::default()
            },
        )?;
    }
    let query = ListQuery {
        external_ref: Some("pr:9".parse()?),
        ..ListQuery::default()
    };
    let listed = store.list(&cwd, None, &query)?;
    assert!(
        listed
            .iter()
            .map(|i| i.fields.title.as_str())
            .eq(["First", "Second"])
    );
    let target = store.issue_target(&cwd, None, "1")?;
    let original = store.read_issue(&target)?;
    assert_eq!(
        serde_json::to_value(&original.external_refs)?,
        json!([{"system":"pr","key":"9","url":"original"}])
    );
    let edit = |add_refs, remove_refs| {
        edit_relations(RelationEdit {
            add_refs,
            remove_refs,
            ..RelationEdit::default()
        })
    };
    let retry = edit(vec!["pr:9=new".parse()?], vec!["pr:90".parse()?]);
    assert_eq!(store.change_issue(&target, "actor", retry)?, original);
    let conflict = edit(
        vec!["pr:8".parse()?, "pr:9".parse()?],
        vec!["pr:9=other".parse()?],
    );
    assert_eq!(
        store
            .change_issue(&target, "actor", conflict)
            .err()
            .map(|e| e.code),
        Some(ErrorCode::Invalid)
    );

    let remove = edit(vec![], vec!["pr:9=other".parse()?]);
    let detached = store.change_issue(&target, "actor", remove.clone())?;
    assert_eq!(detached.external_refs, []);
    assert_eq!(detached.revision, 1);
    assert_eq!(store.change_issue(&target, "actor", remove)?, detached);
    let history = store.history(&cwd, None, HistoryQuery::Issue("1"))?;
    let [_, added, removed] = history.as_slice() else {
        return Err("expected creation, add and removal".into());
    };
    for (event, kind) in [
        (added, "external_ref_added"),
        (removed, "external_ref_removed"),
    ] {
        assert_eq!(
            serde_json::to_value(&event.kind)?,
            json!({
                "kind":kind,"issue":{"id":original.id,"number":1},"reference":{"system":"pr","key":"9","url":"original"}
            })
        );
    }
    assert_eq!(detached.updated_at, removed.at);
    store.rebuild()?;
    assert_eq!(store.read_issue(&target)?, detached);
    assert!(
        store
            .list(&cwd, None, &query)?
            .iter()
            .map(|i| i.fields.number)
            .eq([2])
    );
    Ok(())
}

#[test]
fn invalid_structured_keys_are_rejected_even_on_removal() -> TestResult {
    let sandbox = Sandbox::new()?;
    let cwd = sandbox.root().join("project");
    let mut store = Store::open(&sandbox.root().join("data"))?;
    let project = store.init(&cwd, Some("Demo"), "owner")?;
    let original = store.create(project.id, "owner", "First".into(), String::new())?;
    let target = store.issue_target(&cwd, None, "1")?;
    // Structured callers can put '=' in the key without going through the CLI grammar.
    let invalid = ExternalRef {
        system: "pr".into(),
        key: "9=10".into(),
        url: None,
    };
    for (add_refs, remove_refs) in [(vec![invalid.clone()], vec![]), (vec![], vec![invalid])] {
        let change = edit_relations(RelationEdit {
            add_refs,
            remove_refs,
            ..RelationEdit::default()
        });
        assert_eq!(
            store
                .change_issue(&target, "actor", change)
                .err()
                .map(|e| e.code),
            Some(ErrorCode::Invalid)
        );
    }
    assert_eq!(store.read_issue(&target)?, original);
    Ok(())
}
