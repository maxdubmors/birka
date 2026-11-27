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

fn markdown_files(dir: &Path, prefix: &str, warnings: &mut Vec<String>) -> Result<Vec<SourceFile>> {
    if !dir.is_dir() {
        return Err(source_error(format!(
            "Expected a directory at {}.",
            dir.display()
        )));
    }
    let mut files = Vec::new();
    for entry in WalkDir::new(dir).min_depth(1).sort_by_file_name() {
        let entry = entry.map_err(source_error)?;
        let path = entry.path();
        if path.extension().is_none_or(|ext| ext != "md") || entry.file_type().is_dir() {
            continue;
        }
        let relative = path
            .strip_prefix(dir)
            .map_err(source_error)?
            .to_str()
            .ok_or_else(|| source_error(format!("Non-UTF-8 filename at {}.", path.display())))?;
        let file = SourceFile {
            path: path.into(),
            key: format!("{prefix}/{relative}"),
        };
        if entry.file_type().is_file() {
            files.push(file);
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
                for file in markdown_files(&rejected, ".out-of-scope", warnings)? {
                    if file.path.parent() == Some(&rejected) {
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
    for file in markdown_files(&dir, ".scratch", warnings)? {
        let relative = file.key.strip_prefix(".scratch/").unwrap_or(&file.key);
        let Some((effort, rest)) = relative.split_once('/') else {
            skip_file(warnings, &file);
            continue;
        };
        let effort = layout.efforts.entry(effort.to_owned()).or_default();
        match rest {
            "map.md" => effort.map = Some(file),
            "spec.md" => effort.spec = Some(file),
            _ => match rest
                .strip_prefix("issues/")
                .filter(|s| !s.contains('/'))
                .and_then(ticket_number)
            {
                Some(n) => effort.tickets.by_number.entry(n).or_default().push(file),
                None => skip_file(warnings, &file),
            },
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
