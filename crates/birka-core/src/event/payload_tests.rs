use std::{fs, io, path::Path};

/// SQL that reads JSON from `events.payload` hard-codes the stored field
/// names, so renaming a field or adding an event kind silently changes its
/// results. Typed `Event` matches fail to compile instead.
#[test]
fn the_event_payload_is_read_only_through_event() -> io::Result<()> {
    const JSON_SQL: [&str; 5] = ["->>", "-> '", "json_extract(", "json_each(", "json_tree("];
    fn scan(dir: &Path, found: &mut Vec<String>) -> io::Result<()> {
        for entry in fs::read_dir(dir)? {
            let path = entry?.path();
            if path.is_dir() {
                scan(&path, found)?;
            } else if path.ends_with("event/payload_tests.rs") {
                // This file names the patterns it bans.
            } else if path
                .extension()
                .is_some_and(|ext| ext == "rs" || ext == "sql")
            {
                let text = fs::read_to_string(&path)?;
                for (number, line) in text.lines().enumerate() {
                    if JSON_SQL.iter().any(|pattern| line.contains(pattern)) {
                        found.push(format!(
                            "{}:{}: {}",
                            path.display(),
                            number + 1,
                            line.trim()
                        ));
                    }
                }
            }
        }
        Ok(())
    }
    let mut found = Vec::new();
    scan(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut found,
    )?;
    assert!(
        found.is_empty(),
        "Deserialize the payload into Event in crates/birka-core/src/event.rs \
         and match on its variants instead of reading JSON in SQL. To filter or \
         index by an event field, store it in its own events column in \
         EventWriter::record, like issue_id:\n{}",
        found.join("\n")
    );
    Ok(())
}
