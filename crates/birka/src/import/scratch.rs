use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Cursor,
    path::{Path, PathBuf},
};

use birka_core::{CloseReason, Error, ErrorCode, ImportInput, Result};
use chrono::Utc;
use serde_json::{Value, json};
use walkdir::WalkDir;

use super::Input;

mod markdown;

struct SourceFile {
    path: PathBuf,
    key: String,
}

impl SourceFile {
    fn stem(&self) -> &str {
        self.path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(&self.key)
    }

    fn parse(
        &self,
        fallback: &str,
        tickets: &Tickets,
        warnings: &mut Vec<String>,
    ) -> Result<markdown::Document> {
        let source = fs::read_to_string(&self.path)
            .map_err(|e| source_error(format!("{}: {e}", self.path.display())))?;
        Ok(markdown::parse(
            &source, fallback, &self.key, tickets, warnings,
        ))
    }
}

#[derive(Default)]
struct Tickets {
    by_number: BTreeMap<u64, Vec<SourceFile>>,
}

impl Tickets {
    fn named(&self, filename: &str) -> Option<&str> {
        let matches = self.by_number.get(&ticket_number(filename)?)?;
        let file = matches
            .iter()
            .find(|f| f.path.file_name().is_some_and(|name| name == filename))?;
        Some(&file.key)
    }

    fn numbered(&self, number: u64) -> Option<&str> {
        // Number references are ambiguous if two files claim the same NN.
        let [file] = self.by_number.get(&number)?.as_slice() else {
            return None;
        };
        Some(&file.key)
    }
}

#[derive(Default)]
struct Effort {
    map: Option<SourceFile>,
    spec: Option<SourceFile>,
    tickets: Tickets,
}

#[derive(Default)]
struct Layout {
    efforts: BTreeMap<String, Effort>,
    out_of_scope: Vec<SourceFile>,
}

fn source_error(detail: impl std::fmt::Display) -> Error {
    Error::library(ErrorCode::Invalid, "Cannot read the scratch source.", detail)
        .with_hint("Pass a readable .scratch directory with UTF-8 Markdown files to birka import --from scratch.")
}

fn ticket_number(filename: &str) -> Option<u64> {
    let (digits, slug) = filename.strip_suffix(".md")?.split_once('-')?;
    if slug.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

fn skip_file(warnings: &mut Vec<String>, file: &SourceFile) {
    warnings.push(format!("Skipped Markdown file: {}", file.key));
}

/// Lists Markdown files under `dir` with paths relative to it. A file's key
/// starts with the directory's own name, so it does not depend on where the
/// checkout lives or how the path was spelled.
fn markdown_files(
    dir: &Path,
    warnings: &mut Vec<String>,
) -> Result<Vec<(Vec<String>, SourceFile)>> {
    if !dir.is_dir() {
        return Err(source_error(format!(
            "Expected a directory at {}.",
            dir.display()
        )));
    }
    let non_utf8 = |path: &Path| source_error(format!("Non-UTF-8 path at {}.", path.display()));
    let name = dir
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| non_utf8(dir))?;
    let mut files = Vec::new();
    for entry in WalkDir::new(dir).min_depth(1).sort_by_file_name() {
        let entry = entry.map_err(source_error)?;
        let path = entry.path();
        if path.extension().is_none_or(|ext| ext != "md") || entry.file_type().is_dir() {
            continue;
        }
        let parts = path
            .strip_prefix(dir)
            .map_err(source_error)?
            .iter()
            .map(|part| part.to_str().map(str::to_owned))
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| non_utf8(path))?;
        let file = SourceFile {
            path: path.into(),
            key: format!("{name}/{}", parts.join("/")),
        };
        if entry.file_type().is_file() {
            files.push((parts, file));
        } else {
            skip_file(warnings, &file);
        }
    }
    Ok(files)
}

fn discover(dir: &Path, warnings: &mut Vec<String>) -> Result<Layout> {
    let dir = dir
        .canonicalize()
        .map_err(|e| source_error(format!("{}: {e}", dir.display())))?;
    let mut layout = Layout::default();
    if dir.file_name().is_some_and(|n| n == ".scratch") {
        let rejected = dir.with_file_name(".out-of-scope");
        match fs::symlink_metadata(&rejected) {
            Ok(_) => {
                for (parts, file) in markdown_files(&rejected, warnings)? {
                    if parts.len() == 1 {
                        layout.out_of_scope.push(file);
                    } else {
                        skip_file(warnings, &file);
                    }
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(source_error(format!("{}: {error}", rejected.display()))),
        }
    }
    for (parts, file) in markdown_files(&dir, warnings)? {
        let (effort, rest) = match parts.as_slice() {
            [effort, rest @ ..] if !rest.is_empty() => (effort, rest),
            _ => {
                skip_file(warnings, &file);
                continue;
            }
        };
        let effort = layout.efforts.entry(effort.clone()).or_default();
        match rest {
            [name] if name == "map.md" => effort.map = Some(file),
            [name] if name == "spec.md" => effort.spec = Some(file),
            [dir, name]
                if dir == "issues"
                    && let Some(n) = ticket_number(name) =>
            {
                effort.tickets.by_number.entry(n).or_default().push(file);
            }
            _ => skip_file(warnings, &file),
        }
    }
    Ok(layout)
}

struct Converter<'a> {
    actor: &'a str,
    at: String,
    issues: Vec<Value>,
    labels: BTreeSet<String>,
    warnings: Vec<String>,
}

impl Converter<'_> {
    fn effort(&mut self, name: &str, effort: &Effort) -> Result<()> {
        let Some(root) = effort.map.as_ref().or(effort.spec.as_ref()) else {
            for file in effort.tickets.by_number.values().flatten() {
                skip_file(&mut self.warnings, file);
            }
            return Ok(());
        };
        let mut doc = root.parse(name, &effort.tickets, &mut self.warnings)?;
        if effort.map.is_some() {
            doc.labels.insert("wayfinder:map".into());
            if let Some(spec) = &effort.spec {
                skip_file(&mut self.warnings, spec);
            }
        }
        self.push(&root.key, doc, None);
        for (index, file) in effort.tickets.by_number.values().flatten().enumerate() {
            let stem = file.stem();
            let title = stem.split_once('-').map_or(stem, |(_, slug)| slug);
            let doc = file.parse(title, &effort.tickets, &mut self.warnings)?;
            self.push(&file.key, doc, Some((&root.key, index + 1)));
        }
        Ok(())
    }

    fn push(&mut self, key: &str, doc: markdown::Document, parent: Option<(&str, usize)>) {
        self.labels.extend(doc.labels.iter().cloned());
        let comments: Vec<_> = doc
            .comments
            .into_iter()
            .map(|body| json!({"author": self.actor, "at": self.at, "body": body}))
            .collect();
        self.issues.push(json!({
            "ref": key, "title": doc.title, "body": doc.body,
            "state": if doc.reason.is_some() { "closed" } else { "open" },
            "reason": doc.reason, "closed_at": doc.reason.map(|_| &self.at),
            "author": self.actor, "created_at": self.at, "labels": doc.labels,
            "parent": parent.map(|(key, _)| key), "position": parent.map(|(_, pos)| pos),
            "blocked_by": doc.blocked_by, "comments": comments, "refs": [{"system": "scratch", "key": key}]
        }));
    }
}

pub(super) fn read(dir: &Path, actor: &str) -> Result<Input> {
    let mut converter = Converter {
        actor,
        at: Utc::now().to_rfc3339(),
        issues: Vec::new(),
        labels: BTreeSet::new(),
        warnings: Vec::new(),
    };
    let layout = discover(dir, &mut converter.warnings)?;
    for (name, effort) in &layout.efforts {
        converter.effort(name, effort)?;
    }
    for file in &layout.out_of_scope {
        let mut doc = file.parse(file.stem(), &Tickets::default(), &mut converter.warnings)?;
        doc.labels.insert("out-of-scope".into());
        doc.reason = Some(CloseReason::NotPlanned);
        converter.push(&file.key, doc, None);
    }
    let labels: Vec<_> = converter
        .labels
        .iter()
        .map(|name| json!({"name": name}))
        .collect();
    let snapshot =
        json!({"version": 1, "source": "scratch", "issues": converter.issues, "labels": labels});
    Ok(Input {
        snapshot: ImportInput::IssueLabels(Box::new(Cursor::new(serde_json::to_vec(&snapshot)?))),
        warnings: converter.warnings,
    })
}
