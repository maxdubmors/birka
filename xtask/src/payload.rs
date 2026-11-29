//! The event log owns the stored payload format (ADR 0015), so only `event`
//! may name the `payload` column of `events`. Other modules read the log
//! through `event::latest` and `event::read`.
//!
//! The step looks for the word in string literals: SQL and `row.get` name the
//! column there, while a comment or a variable called `payload` does not.
//! Test files insert raw payloads on purpose and are exempt.

use std::{fs, io, path::Path};

const CORE_SRC: &str = "crates/birka-core/src";

/// The body of a `"…"` literal that starts `after` the opening quote, and the
/// source past its closing quote.
fn quoted(after: &str) -> (&str, &str) {
    let mut escaped = false;
    for (i, c) in after.char_indices() {
        match c {
            '"' if !escaped => return (&after[..i], &after[i + 1..]),
            '\\' => escaped = !escaped,
            _ => escaped = false,
        }
    }
    (after, "")
}

/// The source past a char literal that starts `after` its opening quote, or
/// `None` for a lifetime, which has no closing quote after one char.
fn past_char(after: &str) -> Option<&str> {
    let mut chars = after.chars();
    let first = chars.next()?;
    if first == '\\' {
        chars.next()?;
        let tail = chars.as_str();
        return tail.find('\'').map(|e| &tail[e + 1..]);
    }
    chars.as_str().strip_prefix('\'')
}

/// Contents of the string literals in `source`, each with the byte offset of
/// its body.
fn string_literals(source: &str) -> Vec<(usize, &str)> {
    let mut literals = Vec::new();
    let mut rest = source;
    while let Some(c) = rest.chars().next() {
        let after = &rest[c.len_utf8()..];
        rest = match c {
            '/' if after.starts_with('/') => after.find('\n').map_or("", |e| &after[e..]),
            '/' if after.starts_with('*') => after.find("*/").map_or("", |e| &after[e + 2..]),
            '\'' => past_char(after).unwrap_or(after),
            '"' => {
                let (body, tail) = quoted(after);
                literals.push((source.len() - after.len(), body));
                tail
            }
            // A whole identifier, so that its `r` or `b` opens no literal.
            c if c.is_alphanumeric() || c == '_' => {
                let end = rest
                    .find(|c: char| !c.is_alphanumeric() && c != '_')
                    .unwrap_or(rest.len());
                let (word, tail) = rest.split_at(end);
                let hashes = tail.trim_start_matches('#');
                match hashes.strip_prefix('"') {
                    Some(after) if word == "r" || word == "br" => {
                        let close = format!("\"{}", &tail[..tail.len() - hashes.len()]);
                        let (body, tail) = after
                            .find(&close)
                            .map_or((after, ""), |e| (&after[..e], &after[e + close.len()..]));
                        literals.push((source.len() - after.len(), body));
                        tail
                    }
                    _ => tail,
                }
            }
            _ => after,
        };
    }
    literals
}

/// Lines of `source` whose string literals name the `payload` column.
fn payload_lines(source: &str) -> Vec<usize> {
    string_literals(source)
        .into_iter()
        .filter(|(_, text)| {
            text.split(|c: char| !c.is_alphanumeric() && c != '_')
                .any(|word| word == "payload")
        })
        .map(|(offset, _)| source[..offset].matches('\n').count() + 1)
        .collect()
}

/// `event` owns the format; tests and the state machine model write raw rows.
fn exempt(relative: &Path) -> bool {
    let first = relative
        .components()
        .next()
        .map(std::path::Component::as_os_str);
    let name = relative
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    [
        Some("event".as_ref()),
        Some("event.rs".as_ref()),
        Some("state_machine".as_ref()),
    ]
    .contains(&first)
        || name == "tests"
        || name.ends_with("_tests")
        || relative.components().any(|c| c.as_os_str() == "tests")
}

fn scan(src: &Path, dir: &Path, found: &mut Vec<String>) -> io::Result<()> {
    let mut entries: Vec<_> = fs::read_dir(dir)?.collect::<io::Result<_>>()?;
    entries.sort_by_key(fs::DirEntry::path);
    for entry in entries {
        let path = entry.path();
        let relative = path.strip_prefix(src).unwrap_or(&path);
        if exempt(relative) {
            continue;
        }
        if path.is_dir() {
            scan(src, &path, found)?;
        } else if path.extension().is_some_and(|e| e == "rs") {
            let source = fs::read_to_string(&path)?;
            found.extend(
                payload_lines(&source)
                    .into_iter()
                    .map(|line| format!("{}:{line}", relative.display())),
            );
        }
    }
    Ok(())
}

pub(super) fn check(root: &Path) -> io::Result<()> {
    let src = root.join(CORE_SRC);
    let mut found = Vec::new();
    scan(&src, &src, &mut found)?;
    if found.is_empty() {
        return Ok(());
    }
    Err(io::Error::other(format!(
        "{CORE_SRC} reads the events payload outside event: {}. \
         Read the log through event::latest or event::read, or extend them.",
        found.join(", ")
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_column_is_found_in_sql_and_row_access_across_lines() {
        let source = "let a = 1;\nconn.prepare(\n    \"SELECT seq,\n     payload FROM events\",\n)?;\n\
                      row.get::<_, String>(\"payload\")?;\nr#\"payload\"#;\n";
        assert_eq!(payload_lines(source), [3, 6, 7]);
    }

    #[test]
    fn comments_identifiers_and_longer_words_are_not_the_column() {
        let source = "/// The stored payload.\n// payload\n/* payload\n */ let payload = 1;\n\
                      let q = \"payloads\"; let c = '\"'; fn f<'a>(x: &'a str) {}\n\
                      let e = \"\\\"payload_kind\\\"\"; br\"x\";\n";
        assert_eq!(payload_lines(source), Vec::<usize>::new());
    }

    #[test]
    fn the_scan_stays_in_step_after_chars_lifetimes_and_raw_strings() {
        let source = "let q = '\\''; let d = '\"'; let s: &'static str = r#\"a\"b\"#;\n\
                      let w = 'ё'; \"payload\";\n";
        assert_eq!(payload_lines(source), [2]);
    }

    #[test]
    fn event_and_tests_may_name_the_column() {
        for path in [
            "event.rs",
            "event/read.rs",
            "history/tests.rs",
            "event/payload_tests.rs",
            "state_machine/relations.rs",
        ] {
            assert!(exempt(Path::new(path)), "{path}");
        }
        for path in ["history.rs", "web.rs", "commands/label.rs", "eventually.rs"] {
            assert!(!exempt(Path::new(path)), "{path}");
        }
    }
}
