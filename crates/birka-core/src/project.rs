use std::path::Path;

use rusqlite::{
    Connection, OptionalExtension, Row, Transaction, TransactionBehavior, params, types::ValueRef,
};
use serde::Serialize;
use uuid::Uuid;

use crate::{
    Binding, Error, ErrorCode, Project, Result, Store,
    binding::{canonical_directory, unbind_directory},
    config::RootRule,
    event::Event,
};

impl Project {
    fn from_row(row: &Row<'_>) -> rusqlite::Result<Self> {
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

fn normalize_name(name: &str) -> String {
    name.replace(' ', "-")
}

fn valid_name(name: &str, hint: &str) -> Result<String> {
    let name = normalize_name(name);
    if !(1..=64).contains(&name.len())
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    {
        return Err(Error::new(
            ErrorCode::Invalid,
            "Project names must be 1–64 characters from A–Z, a–z, 0–9, dot, underscore or hyphen.",
        )
        .with_hint(hint));
    }
    Ok(name)
}

fn named_project(conn: &Connection, name: &str) -> Result<Option<Project>> {
    Ok(conn
        .query_row(
            "SELECT id, name FROM projects WHERE name = ?1",
            [normalize_name(name)],
            Project::from_row,
        )
        .optional()?)
}

fn unknown_project(name: &str) -> Error {
    Error::new(
        ErrorCode::ProjectNotFound,
        format!("Project '{name}' not found."),
    )
    .with_hint("Check the name with birka project list or run birka init.")
}

pub(crate) fn project_by_name(conn: &Connection, name: &str) -> Result<Project> {
    named_project(conn, name)?.ok_or_else(|| unknown_project(name))
}

fn bind_to(tx: &Transaction<'_>, binding: &Binding, project: Uuid) -> Result<()> {
    let [repo, path] = binding.key();
    let owner: Option<Uuid> = tx
        .query_row(
            "SELECT project_id FROM bindings WHERE repo = ?1 AND path = ?2",
            [repo, path],
            |row| row.get(0),
        )
        .optional()?;
    match owner {
        Some(id) if id == project => Ok(()),
        Some(_) => Err(Error::new(
            ErrorCode::Invalid,
            "This directory is already bound to a Project.",
        )
        .with_hint("Run birka project unbind at this path to remove the existing binding.")),
        None => {
            tx.execute(
                "INSERT INTO bindings (repo, path, project_id) VALUES (?1, ?2, ?3)",
                params![repo, path, project],
            )?;
            Ok(())
        }
    }
}

impl Store {
    /// Lists all Projects, including those without any local bindings.
    ///
    /// # Errors
    /// Returns an error if the Store cannot be read.
    pub fn projects_with_bindings(&self) -> Result<Vec<ProjectWithBindings>> {
        let tx = self.transaction(TransactionBehavior::Deferred)?;
        let mut stmt = tx.prepare(
            "SELECT p.id, p.name, b.repo, b.path FROM projects p
             LEFT JOIN bindings b ON b.project_id = p.id
             ORDER BY p.name, b.repo, b.path",
        )?;
        let mut rows = stmt.query([])?;
        let mut projects: Vec<ProjectWithBindings> = Vec::new();
        while let Some(row) = rows.next()? {
            let project = Project::from_row(row)?;
            if projects.last().is_none_or(|p| p.project.id != project.id) {
                projects.push(ProjectWithBindings {
                    project,
                    bindings: Vec::new(),
                });
            }
            if row.get_ref(3)? != ValueRef::Null
                && let Some(entry) = projects.last_mut()
            {
                entry.bindings.push(Binding::from_row(row, 2)?);
            }
        }
        Ok(projects)
    }

    /// Creates a Project and binds it to the directory.
    ///
    /// # Errors
    /// Returns an error for an invalid or occupied name, an existing binding or a Store error.
    pub fn init(&mut self, cwd: &Path, name: Option<&str>, actor: &str) -> Result<Project> {
        let cwd = canonical_directory(cwd)?;
        let binding = Binding::from_directory(&cwd, &self.root_rules)?;
        let name = valid_name(
            name.or_else(|| cwd.file_name()?.to_str())
                .unwrap_or_default(),
            "Pass a valid name: birka init <name>.",
        )?;
        let tx = self.transaction(TransactionBehavior::Immediate)?;
        if named_project(&tx, &name)?.is_some() {
            return Err(Error::new(
                ErrorCode::Invalid,
                format!("Project '{name}' already exists."),
            )
            .with_hint("Use birka project bind to bind an existing Project."));
        }
        let id = Uuid::now_v7();
        Event::ProjectCreated { name: name.clone() }.record(&tx, id, actor)?;
        bind_to(&tx, &binding, id)?;
        tx.commit()?;
        Ok(Project { id, name })
    }

    /// Binds another directory or repository subtree to an existing Project.
    ///
    /// # Errors
    /// Returns an error for an unknown Project, inaccessible path or occupied binding.
    pub fn bind(&mut self, name: &str, path: &Path) -> Result<Project> {
        let binding = Binding::from_directory(&canonical_directory(path)?, &self.root_rules)?;
        let tx = self.transaction(TransactionBehavior::Immediate)?;
        let project = project_by_name(&tx, name)?;
        bind_to(&tx, &binding, project.id)?;
        tx.commit()?;
        Ok(project)
    }

    /// Removes only the exact local binding, leaving ancestor bindings in place.
    ///
    /// # Errors
    /// Returns an error if the path cannot be resolved or the Store cannot commit.
    pub fn unbind(&mut self, path: &Path) -> Result<Binding> {
        let (directory, missing) = unbind_directory(path)?;
        let mut binding = Binding::from_directory(&directory, &self.root_rules)?;
        let tx = self.transaction(TransactionBehavior::Immediate)?;
        if missing {
            let mut stmt = tx.prepare("SELECT repo, path FROM bindings")?;
            let stored = stmt.query_map([], |row| Binding::from_row(row, 0))?;
            let mut matched = None;
            for candidate in stored {
                let candidate = candidate?;
                if candidate.matches_missing(&directory, path) {
                    if matched.is_some() {
                        return Err(Error::new(
                            ErrorCode::Invalid,
                            "Several bindings match this former checkout path.",
                        )
                        .with_hint(
                            "Pass the repository key and subtree as shown by birka project list.",
                        ));
                    }
                    matched = Some(candidate);
                }
            }
            binding = matched.unwrap_or(binding);
        }
        tx.execute(
            "DELETE FROM bindings WHERE repo = ?1 AND path = ?2",
            binding.key(),
        )?;
        tx.commit()?;
        Ok(binding)
    }

    /// Records a new display name, preserving the Project's identity.
    ///
    /// # Errors
    /// Returns an error if the source is unknown or the new name is invalid or occupied.
    pub fn rename_project(&mut self, old: &str, new: &str, actor: &str) -> Result<Project> {
        let name = valid_name(
            new,
            "Pass a valid new name to birka project rename <old> <new>.",
        )?;
        let tx = self.transaction(TransactionBehavior::Immediate)?;
        let Some(project) = named_project(&tx, old)? else {
            // A retry after a committed rename must not accidentally succeed for
            // an unrelated Project which happens to have the requested new name.
            return tx
                .query_row(
                    "SELECT p.id, p.name FROM projects p WHERE p.name = ?1 COLLATE BINARY AND (
                    SELECT payload ->> 'old_name' FROM events
                    WHERE project_id = p.id AND payload ->> 'kind' = 'project_renamed'
                    ORDER BY seq DESC LIMIT 1
                 ) = ?2 COLLATE NOCASE",
                    params![name, normalize_name(old)],
                    Project::from_row,
                )
                .optional()?
                .ok_or_else(|| unknown_project(old));
        };
        if project.name == name {
            return Ok(project);
        }
        if named_project(&tx, &name)?.is_some_and(|owner| owner.id != project.id) {
            return Err(Error::new(
                ErrorCode::Invalid,
                format!("Project '{name}' already exists."),
            )
            .with_hint("Choose an unused name with birka project list."));
        }
        Event::ProjectRenamed {
            old_name: project.name,
            name: name.clone(),
        }
        .record(&tx, project.id, actor)?;
        tx.commit()?;
        Ok(Project {
            id: project.id,
            name,
        })
    }

    /// Explains which Project the flag, `BIRKA_PROJECT` or closest binding selects.
    ///
    /// # Errors
    /// Returns `project_not_found` for an unknown Project name or unbound directory.
    pub fn current_project(
        &self,
        cwd: &Path,
        explicit: Option<ProjectOverride<'_>>,
    ) -> Result<CurrentProject> {
        let tx = self.transaction(TransactionBehavior::Deferred)?;
        resolve_project(&tx, cwd, explicit, &self.root_rules)
    }

    /// Resolves the Project for an Issue operation.
    ///
    /// # Errors
    /// Returns the same selection errors as [`Self::current_project`].
    pub fn project(&self, cwd: &Path, name: Option<&str>) -> Result<Uuid> {
        Ok(self
            .current_project(cwd, ProjectOverride::select(name, None))?
            .project
            .id)
    }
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
