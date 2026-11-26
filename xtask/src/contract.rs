use std::{collections::BTreeMap, env, fs, io, path::Path, process::Command};

use birka::{ErrorResponse, Response};
use schemars::{JsonSchema, generate::SchemaSettings};
use serde_json::Value;

const DIRECTORY: &str = "docs/contract";
type Snapshots = BTreeMap<&'static str, String>;

fn schema<T: JsonSchema>() -> io::Result<String> {
    let mut settings = SchemaSettings::draft2020_12().for_serialize();
    // Private Rust type names should not become part of the published wire contract.
    settings.inline_subschemas = true;
    let schema = settings.into_generator().into_root_schema_for::<T>();
    Ok(serde_json::to_string_pretty(&schema)? + "\n")
}

fn snapshots() -> io::Result<Snapshots> {
    Ok(BTreeMap::from([
        ("docs/contract/response.schema.json", schema::<Response>()?),
        (
            "docs/contract/error.schema.json",
            schema::<ErrorResponse>()?,
        ),
    ]))
}

pub(super) fn write_snapshots(root: &Path) -> io::Result<()> {
    fs::create_dir_all(root.join(DIRECTORY))?;
    for (path, contents) in snapshots()? {
        fs::write(root.join(path), contents)?;
    }
    Ok(())
}

fn check_snapshots(root: &Path) -> io::Result<Snapshots> {
    let current = snapshots()?;
    for (path, contents) in &current {
        if fs::read_to_string(root.join(path))? != *contents {
            return Err(io::Error::other(format!(
                "{path} differs from the CLI types. Run cargo xtask schema."
            )));
        }
    }
    Ok(current)
}

/// Compare the published output shape, including fields inside definitions and array items.
/// A newly required output field is additive. The old required fields must still be emitted.
fn preserve_schema(old: &Value, new: &Value, path: &str) -> io::Result<()> {
    if old == new || old == &Value::Bool(true) {
        return Ok(());
    }
    let changed =
        |path: &str| io::Error::other(format!("Removed or changed CLI contract at {path}"));
    let old = old.as_object().ok_or_else(|| changed(path))?;
    for (key, value) in old {
        if matches!(
            key.as_str(),
            "title" | "description" | "$comment" | "examples"
        ) {
            continue;
        }
        let path = format!("{path}/{key}");
        let next = new.get(key).ok_or_else(|| changed(&path))?;
        match key.as_str() {
            "properties" | "$defs" | "patternProperties" => {
                for (name, field) in value.as_object().ok_or_else(|| changed(&path))? {
                    let path = format!("{path}/{name}");
                    preserve_schema(field, next.get(name).ok_or_else(|| changed(&path))?, &path)?;
                }
            }
            "items" | "additionalProperties" => preserve_schema(value, next, &path)?,
            "required" | "enum" => {
                let candidates = next.as_array().ok_or_else(|| changed(&path))?;
                for member in value.as_array().ok_or_else(|| changed(&path))? {
                    if !candidates.contains(member) {
                        return Err(changed(&format!("{path}: {member}")));
                    }
                }
            }
            "anyOf" | "oneOf" | "allOf" => {
                let candidates = next.as_array().ok_or_else(|| changed(&path))?;
                for (index, prior) in value
                    .as_array()
                    .ok_or_else(|| changed(&path))?
                    .iter()
                    .enumerate()
                {
                    if !candidates
                        .iter()
                        .any(|item| preserve_schema(prior, item, &path).is_ok())
                    {
                        // Report the field in the former branch instead of dumping its schema.
                        let path = format!("{path}/{index}");
                        preserve_schema(
                            prior,
                            candidates.get(index).ok_or_else(|| changed(&path))?,
                            &path,
                        )?;
                    }
                }
            }
            _ if value != next => return Err(changed(&path)),
            _ => {}
        }
    }
    Ok(())
}

fn git(root: &Path, args: &[&str]) -> io::Result<String> {
    let output = Command::new("git").current_dir(root).args(args).output()?;
    if !output.status.success() {
        return Err(io::Error::other(String::from_utf8_lossy(&output.stderr)));
    }
    String::from_utf8(output.stdout).map_err(io::Error::other)
}

pub(super) fn check_ci(root: &Path) -> io::Result<()> {
    match env::var("BIRKA_CI_BASE") {
        Ok(base) => check(root, &base),
        Err(env::VarError::NotUnicode(_)) => Err(io::Error::other("Invalid BIRKA_CI_BASE.")),
        Err(env::VarError::NotPresent) => {
            let local_base = git(root, &["rev-parse", "--verify", "refs/remotes/origin/main"])
                .or_else(|_| git(root, &["rev-parse", "--verify", "HEAD"]));
            match local_base {
                Ok(base) => check(root, base.trim()),
                // A source archive has no Git history to compare.
                Err(_) => check_snapshots(root).map(drop),
            }
        }
    }
}

pub(super) fn check(root: &Path, base: &str) -> io::Result<()> {
    let current = check_snapshots(root)?;
    // The first contract commit has no schemas in its base. A missing Git revision is an error.
    let published = git(
        root,
        &["ls-tree", "-r", "--name-only", base, "--", DIRECTORY],
    )?;
    for path in published.lines().filter(|p| p.ends_with(".schema.json")) {
        let new = current
            .get(path)
            .ok_or_else(|| io::Error::other(format!("Removed CLI schema {path}")))?;
        let old = git(root, &["show", &format!("{base}:{path}")])?;
        preserve_schema(
            &serde_json::from_str(&old)?,
            &serde_json::from_str(new)?,
            path,
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn committed_schemas_match_the_cli_output_types() -> io::Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        check_snapshots(&root)?;
        Ok(())
    }

    #[test]
    fn regenerating_snapshots_cannot_hide_a_removed_field_from_the_git_base() -> io::Result<()> {
        let sandbox = birka_testkit::Sandbox::new()?;
        let root = sandbox.root().join("project");
        let git = |args: &[&str]| -> io::Result<String> {
            let result = sandbox.run(sandbox.command("git").args(args))?;
            if !result.status.success() {
                return Err(io::Error::other(String::from_utf8_lossy(&result.stderr)));
            }
            String::from_utf8(result.stdout).map_err(io::Error::other)
        };
        git(&["init", "-q"])?;
        fs::create_dir_all(root.join(DIRECTORY))?;
        fs::write(
            root.join("docs/contract/error.schema.json"),
            r#"{"properties":{"published_field":true}}"#,
        )?;
        git(&["add", "--", DIRECTORY])?;
        let published = git(&["write-tree"])?;

        write_snapshots(&root)?;
        assert!(
            check(&root, published.trim())
                .is_err_and(|e| e.to_string().contains("properties/published_field"))
        );
        Ok(())
    }

    #[test]
    fn a_required_field_can_be_added_but_even_an_optional_field_cannot_be_renamed() {
        let before = json!({"type":"array", "items": {
            "properties": {"title": {"type":"string"}}, "type":"object"
        }});
        let added = json!({"type":"array", "items": {
            "type":"object", "properties": {"title":{"type":"string"}, "id":{"type":"integer"}},
            "required":["id"]
        }});
        let renamed = json!({"type":"array", "items": {
            "type":"object", "properties": {"name":{"type":"string"}}
        }});
        assert!(preserve_schema(&before, &added, "Issue").is_ok());
        let result = preserve_schema(&before, &renamed, "Issue");
        assert!(result.is_err_and(|e| e.to_string().contains("title")));
    }

    #[test]
    fn a_reference_does_not_hide_a_removed_nested_field() {
        let old = json!({
            "anyOf": [{"$ref": "#/$defs/Issue"}],
            "$defs": {"Issue": {"properties": {"id": true, "title": true}, "required": ["id"]}}
        });
        let new = json!({
            "anyOf": [{"$ref": "#/$defs/Issue"}],
            "$defs": {"Issue": {"properties": {"id": true}, "required": ["id"]}}
        });
        assert!(
            preserve_schema(&old, &new, "response")
                .is_err_and(|e| e.to_string().contains("$defs/Issue/properties/title"))
        );
    }
}
