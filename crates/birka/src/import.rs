use std::{
    fs::File,
    io::{self, BufRead, BufReader, Write},
    path::Path,
};

use birka::{ImportSource, terminal_text};
use birka_core::{Error, ErrorCode, ImportInput, ImportPlan, Result};

mod github;
mod scratch;

pub(super) struct Input {
    pub snapshot: ImportInput<Box<dyn BufRead>>,
    pub warnings: Vec<String>,
}

pub(super) fn read(input: &Path, from: Option<ImportSource>, actor: &str) -> Result<Input> {
    match from {
        // A repository declares its Label vocabulary like a snapshot file.
        Some(ImportSource::Github) => Ok(Input {
            snapshot: ImportInput::ProjectLabels(Box::new(io::Cursor::new(github::snapshot(
                input,
            )?))),
            warnings: Vec::new(),
        }),
        Some(ImportSource::Scratch) => scratch::read(input, actor),
        None => Ok(Input {
            snapshot: open(input)?.into(),
            warnings: Vec::new(),
        }),
    }
}

fn open(path: &Path) -> Result<Box<dyn BufRead>> {
    if path == Path::new("-") {
        return Ok(Box::new(io::stdin().lock()));
    }
    let file = File::open(path).map_err(|error| {
        Error::library(
            ErrorCode::Invalid,
            "Cannot open the import snapshot.",
            format!("{}: {error}", path.display()),
        )
        .with_hint("Pass a readable JSON file or pipe the snapshot to birka import -.")
    })?;
    Ok(Box::new(BufReader::new(file)))
}

pub(super) fn write_plan(out: &mut impl Write, plan: &ImportPlan) -> io::Result<()> {
    let (create, skip) = if plan.mapping.is_some() {
        ("Created", "Skipped")
    } else {
        ("Would create", "Would skip")
    };
    if plan.labels.is_empty() && plan.created.is_empty() && plan.skipped.is_empty() {
        writeln!(out, "No changes.")?;
    }
    for name in &plan.labels {
        writeln!(out, "{create} Label {name}")?;
    }
    for (verb, issues) in [(create, &plan.created), (skip, &plan.skipped)] {
        for issue in issues {
            writeln!(
                out,
                "{verb} #{}  {}",
                issue.number,
                terminal_text(issue.reference.as_bytes(), false)
            )?;
        }
    }
    for warning in &plan.warnings {
        writeln!(out, "Warning: {}", terminal_text(warning.as_bytes(), false))?;
    }
    Ok(())
}
