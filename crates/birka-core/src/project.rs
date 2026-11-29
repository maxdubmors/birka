use std::path::Path;

use rusqlite::{Connection, OptionalExtension, Row};
use serde::Serialize;
use uuid::Uuid;

use crate::{Binding, Error, ErrorCode, Result, binding::canonical_directory, config::RootRule};

#[derive(Debug, PartialEq, Serialize, schemars::JsonSchema)]
pub struct Project {
    pub id: Uuid,
    pub name: String,
}

impl Project {
    pub(crate) fn from_row(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get(0)?,
            name: row.get(1)?,
        })
    }
}

#[derive(Clone, Copy, Debug, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ProjectSource {
    Flag,
    Env,
    Binding,
}

/// A named override and its origin. No filesystem discovery is needed.
#[derive(Clone, Copy)]
pub struct ProjectOverride<'a> {
    pub name: &'a str,
    source: ProjectSource,
}

impl<'a> ProjectOverride<'a> {
    #[must_use]
    pub fn select(flag: Option<&'a str>, env: Option<&'a str>) -> Option<Self> {
        flag.map(|name| Self {
            name,
            source: ProjectSource::Flag,
        })
        .or_else(|| {
            env.filter(|s| !s.is_empty()).map(|name| Self {
                name,
                source: ProjectSource::Env,
            })
        })
    }
}

#[derive(Debug, Serialize, schemars::JsonSchema)]
pub struct CurrentProject {
    #[serde(flatten)]
    pub project: Project,
    pub source: ProjectSource,
    pub binding: Option<Binding>,
}

#[derive(Debug, Serialize, schemars::JsonSchema)]
pub struct ProjectWithBindings {
    #[serde(flatten)]
    pub project: Project,
    pub bindings: Vec<Binding>,
}

pub(crate) fn normalize_name(name: &str) -> String {
    name.replace(' ', "-")
}

pub(crate) fn named_project(conn: &Connection, name: &str) -> Result<Option<Project>> {
    Ok(conn
        .query_row(
            "SELECT id, name FROM projects WHERE name = ?1",
            [normalize_name(name)],
            Project::from_row,
        )
        .optional()?)
}

pub(crate) fn unknown_project(name: &str) -> Error {
    Error::new(
        ErrorCode::ProjectNotFound,
        format!("Project '{name}' not found."),
    )
    .with_hint("Check the name with birka project list or run birka init.")
}

pub(crate) fn project_by_name(conn: &Connection, name: &str) -> Result<Project> {
    named_project(conn, name)?.ok_or_else(|| unknown_project(name))
}

/// Selects the Project inside the caller's transaction, so that the lookup sees
/// the same snapshot and schema check as the operation.
pub(crate) fn resolve_project(
    conn: &Connection,
    cwd: &Path,
    explicit: Option<ProjectOverride<'_>>,
    rules: &[RootRule],
) -> Result<CurrentProject> {
    if let Some(ProjectOverride { name, source }) = explicit {
        let project = project_by_name(conn, name)?;
        return Ok(CurrentProject {
            project,
            source,
            binding: None,
        });
    }
    let here = Binding::from_directory(&canonical_directory(cwd)?, rules)?;
    let mut lookup = conn.prepare(
        "SELECT p.id, p.name FROM bindings b JOIN projects p ON p.id = b.project_id
         WHERE b.repo = ?1 AND b.path = ?2",
    )?;
    // The longest prefix wins: try the directory itself, then each parent.
    for binding in std::iter::successors(Some(here), Binding::parent) {
        if let Some(project) = lookup
            .query_row(binding.key(), Project::from_row)
            .optional()?
        {
            return Ok(CurrentProject {
                project,
                source: ProjectSource::Binding,
                binding: Some(binding),
            });
        }
    }
    Err(Error::new(
        ErrorCode::ProjectNotFound,
        "No Project is bound to this directory.",
    )
    .with_hint("Run birka init or select a Project with --project."))
}
