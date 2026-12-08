use std::path::Path;

use rusqlite::{OptionalExtension, Transaction, TransactionBehavior, params, types::ValueRef};
use uuid::Uuid;

use crate::{
    Binding, CurrentProject, Error, ErrorCode, Project, ProjectOverride, ProjectWithBindings,
    Result, Store,
    binding::{canonical_directory, unbind_directory},
    event::{self, Event},
    project::{named_project, normalize_name, project_by_name, resolve_project, unknown_project},
};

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

fn available_name(tx: &Transaction<'_>, cwd: &Path, name: Option<&str>) -> Result<String> {
    let name = valid_name(
        name.or_else(|| cwd.file_name()?.to_str())
            .unwrap_or_default(),
        "Pass a valid name: birka init <name>.",
    )?;
    if let Some(existing) = named_project(tx, &name)? {
        let hint = if existing.archived {
            format!(
                "Run {} or choose another name.",
                existing.unarchive_command()
            )
        } else {
            "Use birka project bind to bind an existing Project.".into()
        };
        return Err(Error::new(
            ErrorCode::Invalid,
            format!("Project '{name}' already exists."),
        )
        .with_hint(hint));
    }
    Ok(name)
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

/// Selects the name a rename left behind.
fn previous_name(event: Event) -> Option<String> {
    match event {
        Event::ProjectRenamed { old_name, .. } => Some(old_name),
        _ => None,
    }
}

fn rename_input(tx: &Transaction<'_>, old: &str, new: &str) -> Result<(Project, String)> {
    let source = named_project(tx, old)?;
    if let Some(project) = &source {
        project.ensure_writable()?;
    }
    let name = valid_name(
        new,
        "Pass a valid new name to birka project rename <old> <new>.",
    )?;
    if let Some(project) = source {
        return Ok((project, name));
    }
    // A retry succeeds only for the Project whose last rename used this source.
    let project = named_project(tx, &name)?.ok_or_else(|| unknown_project(old))?;
    if project.name != name
        || !event::latest(tx, project.id, previous_name)?
            .is_some_and(|previous| previous.eq_ignore_ascii_case(&normalize_name(old)))
    {
        return Err(unknown_project(old));
    }
    project.ensure_writable()?;
    Ok((project, name))
}

impl Store {
    /// Reads all projected Projects in name order.
    ///
    /// # Errors
    /// Returns an error if the projection cannot be read.
    pub fn projects(&self) -> Result<Vec<Project>> {
        let tx = self.transaction(TransactionBehavior::Deferred)?;
        let mut select = tx.prepare("SELECT id, name, archived FROM projects ORDER BY name")?;
        Ok(select
            .query_map([], Project::from_row)?
            .collect::<rusqlite::Result<_>>()?)
    }

    /// Lists Projects, including those without any local bindings.
    ///
    /// # Errors
    /// Returns an error if the Store cannot be read.
    pub fn projects_with_bindings(
        &self,
        include_archived: bool,
    ) -> Result<Vec<ProjectWithBindings>> {
        let tx = self.transaction(TransactionBehavior::Deferred)?;
        let mut stmt = tx.prepare(
            "SELECT p.id, p.name, p.archived, b.repo, b.path FROM projects p
             LEFT JOIN bindings b ON b.project_id = p.id
             WHERE ?1 OR NOT p.archived
             ORDER BY p.name, b.repo, b.path",
        )?;
        let mut rows = stmt.query([include_archived])?;
        let mut projects: Vec<ProjectWithBindings> = Vec::new();
        while let Some(row) = rows.next()? {
            let project = Project::from_row(row)?;
            if projects.last().is_none_or(|p| p.project.id != project.id) {
                projects.push(ProjectWithBindings {
                    project,
                    bindings: Vec::new(),
                });
            }
            if row.get_ref(4)? != ValueRef::Null
                && let Some(entry) = projects.last_mut()
            {
                entry.bindings.push(Binding::from_row(row, 3)?);
            }
        }
        Ok(projects)
    }

    /// Checks the explicitly requested or directory-derived name before signing a new Project.
    ///
    /// # Errors
    /// Returns an error when the name is invalid or occupied, or the directory is inaccessible.
    pub fn available_project_name(&self, cwd: &Path, name: Option<&str>) -> Result<String> {
        let cwd = canonical_directory(cwd)?;
        let tx = self.transaction(TransactionBehavior::Deferred)?;
        available_name(&tx, &cwd, name)
    }

    /// Creates a Project and binds it to the directory.
    ///
    /// # Errors
    /// Returns an error for an invalid or occupied name, an existing binding or a Store error.
    pub fn init<'a>(
        &mut self,
        cwd: &Path,
        name: Option<&str>,
        actor: impl Into<crate::ActorName<'a>>,
    ) -> Result<Project> {
        let cwd = canonical_directory(cwd)?;
        let binding = Binding::from_directory(&cwd, &self.root_rules)?;
        let tx = self.transaction(TransactionBehavior::Immediate)?;
        let name = available_name(&tx, &cwd, name)?;
        let id = Uuid::now_v7();
        Event::ProjectCreated { name: name.clone() }.record(&tx, id, actor)?;
        bind_to(&tx, &binding, id)?;
        tx.commit()?;
        Ok(Project {
            id,
            name,
            archived: false,
        })
    }

    /// Binds another directory or repository subtree to an existing Project.
    ///
    /// # Errors
    /// Returns an error for an unknown Project, inaccessible path or occupied binding.
    pub fn bind(&mut self, name: &str, path: &Path) -> Result<Project> {
        let id = self.writable_project(path, Some(name))?;
        let binding = Binding::from_directory(&canonical_directory(path)?, &self.root_rules)?;
        let tx = self.transaction(TransactionBehavior::Immediate)?;
        let project = crate::project::require_writable(&tx, id)?;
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
                            "Pass the repository key and subtree as shown by birka project list --all.",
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

    /// Checks that the source Project is writable, including a retry after its rename.
    ///
    /// # Errors
    /// Returns an error for an unknown or archived Project, or an invalid new name.
    pub fn check_rename(&self, old: &str, new: &str) -> Result<()> {
        let tx = self.transaction(TransactionBehavior::Deferred)?;
        rename_input(&tx, old, new).map(drop)
    }

    /// Records a new display name, preserving the Project's identity.
    ///
    /// # Errors
    /// Returns an error if the source is unknown or the new name is invalid or occupied.
    pub fn rename_project<'a>(
        &mut self,
        old: &str,
        new: &str,
        actor: impl Into<crate::ActorName<'a>>,
    ) -> Result<Project> {
        let tx = self.transaction(TransactionBehavior::Immediate)?;
        let (project, name) = rename_input(&tx, old, new)?;
        if project.name == name {
            return Ok(project);
        }
        if named_project(&tx, &name)?.is_some_and(|owner| owner.id != project.id) {
            return Err(Error::new(
                ErrorCode::Invalid,
                format!("Project '{name}' already exists."),
            )
            .with_hint("Choose an unused name with birka project list --all."));
        }
        Event::ProjectRenamed {
            old_name: project.name,
            name: name.clone(),
        }
        .record(&tx, project.id, actor)?;
        tx.commit()?;
        Ok(Project { name, ..project })
    }

    /// Archives or restores a named Project without changing its Issues or bindings.
    ///
    /// # Errors
    /// Returns an error for an unknown Project or a Store failure.
    pub fn set_project_archived<'a>(
        &self,
        name: &str,
        archived: bool,
        actor: impl Into<crate::ActorName<'a>>,
    ) -> Result<Project> {
        let tx = self.transaction(TransactionBehavior::Immediate)?;
        let project = project_by_name(&tx, name)?;
        if project.archived != archived {
            let event = if archived {
                Event::ProjectArchived
            } else {
                Event::ProjectUnarchived
            };
            event.record(&tx, project.id, actor)?;
            tx.commit()?;
        }
        Ok(Project {
            archived,
            ..project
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

    /// Selects the Project before a writer reads external input. The write
    /// transaction checks the same Project again after the input is available.
    ///
    /// # Errors
    /// Returns an error if the Project cannot be selected or is archived.
    pub fn writable_project(&self, cwd: &Path, name: Option<&str>) -> Result<Uuid> {
        let project = self
            .current_project(cwd, ProjectOverride::select(name, None))?
            .project;
        project.ensure_writable()?;
        Ok(project.id)
    }
}
