use std::{
    fs::File,
    io::{BufWriter, Write},
    time::{Duration, Instant},
};

use birka_testkit::Sandbox;
use serde_json::{Value, json};

use super::{TestResult, run, success};

#[test]
fn claim_next_and_list_on_ten_thousand_issues() -> TestResult {
    let sandbox = Sandbox::with_timeout(Duration::from_secs(90))?;
    success(&run(&sandbox, &["init", "Demo"])?)?;
    let issues: Vec<_> = (1..=10_000)
        .map(|number| {
            let key = number.to_string();
            json!({
                "ref": key, "title": format!("Issue {number}"), "body": "", "state": "open",
                "parent": (number != 1).then_some("1"),
                "author": "tester", "created_at": "2025-01-01T00:00:00Z", "labels": [],
                "blocked_by": [], "comments": [], "refs": [{"system": "source", "key": key}]
            })
        })
        .collect();
    let mut file = BufWriter::new(File::create(sandbox.root().join("project/issues.json"))?);
    serde_json::to_writer(
        &mut file,
        &json!({"version": 1, "source": "source", "labels": [], "issues": issues}),
    )?;
    file.flush()?;
    success(&run(&sandbox, &["import", "issues.json"])?)?;

    let timed = |args: &[&str], budget: Duration| -> Result<Value, Box<dyn std::error::Error>> {
        let start = Instant::now();
        let output = run(&sandbox, args)?;
        let elapsed = start.elapsed();
        eprintln!("{args:?} on 10,000 Issues: {elapsed:?} (budget {budget:?})");
        assert!(
            elapsed <= budget,
            "{args:?} took {elapsed:?}, budget {budget:?}"
        );
        success(&output)
    };
    let claimed = timed(&["claim", "--next", "1"], Duration::from_secs(4))?;
    assert_eq!(claimed.get("number"), Some(&json!(2)));
    assert_eq!(claimed.get("assignee"), Some(&json!("test-actor")));
    let list = timed(&["list"], Duration::from_secs(5))?;
    assert_eq!(list.as_array().map(Vec::len), Some(10_000));
    Ok(())
}
