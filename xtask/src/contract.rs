//! Guards the published `--json` contract in `docs/contract/`. The `contract`
//! test in `birka` keeps these files equal to the Rust types. This module checks
//! that they only grow relative to a Git base.

use std::{fs, io, path::Path, process::Command};

use serde_json::Value;

const DIRECTORY: &str = "docs/contract";
const UPDATE: &str = "BIRKA_UPDATE_CONTRACT";

/// Regenerates the committed schemas from the Rust types.
pub(super) fn write_schemas(root: &Path) -> io::Result<()> {
    let step = ["test", "--locked", "-p", "birka", "--test", "contract"];
    super::run_with(root, &step, &[(UPDATE, "1")])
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
    Ok(String::from_utf8(output.stdout)
        .map_err(io::Error::other)?
        .trim_end()
        .to_owned())
}

fn parse(path: &str, text: &str) -> io::Result<Value> {
    serde_json::from_str(text).map_err(|e| io::Error::other(format!("{path}: {e}")))
}

/// GitHub passes the PR base or the previous `main` tip in `BIRKA_CI_BASE`.
/// Locally a branch is compared with the commit it forked from, so fields that
/// `main` gained later do not look removed. Without `origin/main` the working
/// tree is compared with `HEAD`; a source archive has no history to compare.
pub(super) fn check_ci(root: &Path) -> io::Result<()> {
    let base = match std::env::var("BIRKA_CI_BASE") {
        Ok(base) => base,
        Err(std::env::VarError::NotUnicode(_)) => {
            return Err(io::Error::other("Invalid BIRKA_CI_BASE."));
        }
        Err(std::env::VarError::NotPresent) => {
            match git(root, &["merge-base", "HEAD", "refs/remotes/origin/main"])
                .or_else(|_| git(root, &["rev-parse", "--verify", "HEAD"]))
            {
                Ok(base) => base,
                Err(_) => return Ok(()),
            }
        }
    };
    check(root, &base)
}

/// Fails if a schema published at `base` lost or changed anything in the working tree.
pub(super) fn check(root: &Path, base: &str) -> io::Result<()> {
    // The first contract commit has no schemas in its base. A missing Git revision is an error.
    let published = git(
        root,
        &["ls-tree", "-r", "--name-only", base, "--", DIRECTORY],
    )?;
    for path in published.lines().filter(|p| p.ends_with(".schema.json")) {
        let new = match fs::read_to_string(root.join(path)) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                return Err(io::Error::other(format!("Removed CLI schema {path}")));
            }
            new => new?,
        };
        let old = git(root, &["show", &format!("{base}:{path}")])?;
        preserve_schema(&parse(path, &old)?, &parse(path, &new)?, path)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_field_published_at_the_git_base_cannot_disappear() -> io::Result<()> {
        let sandbox = birka_testkit::Sandbox::new()?;
        let root = sandbox.root().join("project");
        let git = |args: &[&str]| -> io::Result<String> {
            let result = sandbox.run(sandbox.command("git").args(args))?;
            if !result.status.success() {
                return Err(io::Error::other(String::from_utf8_lossy(&result.stderr)));
            }
            String::from_utf8(result.stdout).map_err(io::Error::other)
        };
        let schema = root.join(DIRECTORY).join("error.schema.json");
        git(&["init", "-q"])?;
        fs::create_dir_all(root.join(DIRECTORY))?;
        fs::write(&schema, r#"{"properties":{"kept":true,"published":true}}"#)?;
        git(&["add", "--", DIRECTORY])?;
        let base = git(&["write-tree"])?;

        fs::write(&schema, r#"{"properties":{"kept":true,"added":true}}"#)?;
        assert!(
            check(&root, base.trim())
                .is_err_and(|e| e.to_string().contains("properties/published"))
        );
        fs::remove_file(&schema)?;
        assert!(
            check(&root, base.trim()).is_err_and(|e| e.to_string().contains("Removed CLI schema"))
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
