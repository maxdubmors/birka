//! Records the GitHub responses that the `gh` stub in the import tests replays.

use std::{fs, io, path::Path, process::Command};

use serde_json::Value;

const FIXTURES: &str = "crates/birka/tests/fixtures/github";

/// Names declared in the operation header, as in `query Q($id: ID!, $cursor: String!)`.
fn declared_variables(query: &str) -> Vec<&str> {
    let header = query.split_once('{').map_or(query, |(header, _)| header);
    header
        .split('$')
        .skip(1)
        .filter_map(|declaration| Some(declaration.split_once(':')?.0.trim()))
        .collect()
}

fn parse_vars(text: &str) -> Option<Vec<(&str, &str)>> {
    text.lines().map(|line| line.split_once('=')).collect()
}

/// GitHub omits `data` only when the document fails validation against its schema.
/// A placeholder node that does not resolve still returns `data`.
fn schema_accepts(response: &Value) -> bool {
    response.get("data").is_some()
}

fn gh(query: &str, variables: &[(&str, &str)]) -> io::Result<Value> {
    let mut command = Command::new("gh");
    command
        .args(["api", "graphql", "-f"])
        .arg(format!("query={query}"));
    for (name, value) in variables {
        command.arg("-f").arg(format!("{name}={value}"));
    }
    let output = command.output()?;
    // gh exits with 1 on any GraphQL error but still prints the response.
    serde_json::from_slice(&output.stdout).map_err(|error| {
        io::Error::other(format!(
            "gh returned no JSON ({error}): {}",
            String::from_utf8_lossy(&output.stderr).trim_end()
        ))
    })
}

/// Re-records every query that has a `.vars` file and validates the rest against GitHub.
pub fn record(root: &Path) -> io::Result<()> {
    let dir = root.join(FIXTURES);
    let mut queries: Vec<_> = fs::read_dir(&dir)?
        .map(|entry| entry.map(|e| e.path()))
        .filter(|path| {
            path.as_ref()
                .map_or(true, |p| p.extension().is_some_and(|ext| ext == "graphql"))
        })
        .collect::<io::Result<_>>()?;
    queries.sort();
    for path in queries {
        let name = path.display();
        let query = fs::read_to_string(&path)?;
        let vars_path = path.with_extension("vars");
        let recorded = vars_path.exists();
        let text = if recorded {
            fs::read_to_string(&vars_path)?
        } else {
            String::new()
        };
        let variables = if recorded {
            parse_vars(&text).ok_or_else(|| {
                io::Error::other(format!("{} needs NAME=VALUE lines", vars_path.display()))
            })?
        } else {
            declared_variables(&query)
                .into_iter()
                .map(|variable| (variable, "0"))
                .collect()
        };
        let response = gh(&query, &variables)?;
        if !schema_accepts(&response) || recorded && response.get("errors").is_some() {
            return Err(io::Error::other(format!(
                "GitHub rejected {name}: {response}"
            )));
        }
        if recorded {
            let json = serde_json::to_string_pretty(&response).map_err(io::Error::other)?;
            fs::write(path.with_extension("json"), json + "\n")?;
            eprintln!("recorded {name}");
        } else {
            eprintln!("validated {name}");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn reads_variables_from_the_operation_header_only() {
        let query =
            "query ImportPage($id: ID!, $cursor: String!) { node(id: $id) { x(after: $cursor) } }";
        assert_eq!(declared_variables(query), ["id", "cursor"]);
        assert_eq!(
            declared_variables("{ viewer { login } }"),
            Vec::<&str>::new()
        );
    }

    #[test]
    fn splits_each_variable_at_its_first_equals_sign() {
        assert_eq!(
            parse_vars("cursor=Y3Vy==\nid=R_1\n"),
            Some(vec![("cursor", "Y3Vy=="), ("id", "R_1")])
        );
        assert_eq!(parse_vars("id R_1"), None);
    }

    #[test]
    fn an_unresolved_placeholder_passes_and_an_unknown_field_fails() {
        // Responses recorded from GitHub for a valid and a misspelled selection.
        let missing_node = json!({"data":{"node":null},"errors":[{"type":"NOT_FOUND"}]});
        let unknown_field = json!({"errors":[{"extensions":{"code":"undefinedField"}}]});
        assert!(schema_accepts(&missing_node));
        assert!(!schema_accepts(&unknown_field));
    }
}
