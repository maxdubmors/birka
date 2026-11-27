use std::path::Path;

use rusqlite::{OptionalExtension, Transaction, TransactionBehavior, params};
use uuid::Uuid;

use super::{Issue, IssueKey, IssueTarget, PROJECT_ISSUES, relations::related_id};
use crate::{
    ActorName, Error, ErrorCode, ProjectOverride, Result, Store, event::Event,
    project::resolve_project,
};

/// Selects open, unassigned children of `?2` without open blockers, in position order.
fn frontier_sql(limit: &str) -> String {
    format!(
        "{PROJECT_ISSUES} AND i.parent_id = ?2 AND i.close_reason IS NULL AND i.assignee IS NULL
         AND NOT EXISTS (SELECT 1 FROM blocker_states b WHERE b.issue_id = i.id AND b.is_open)
         ORDER BY i.position{limit}"
    )
}

#[derive(Clone, Copy)]
pub enum ClaimTarget<'a> {
    Issue(&'a str),
    Next(&'a str),
}

#[derive(Debug, Clone, Default)]
pub enum AssigneeChange {
    #[default]
    Keep,
    Set(String),
    Clear,
}

impl AssigneeChange {
    pub(super) fn record(
        self,
        tx: &Transaction<'_>,
        project: Uuid,
        actor: ActorName<'_>,
        issue: &Issue,
    ) -> Result<()> {
        let assignee = match self {
            Self::Keep => return Ok(()),
            Self::Set(name) => {
                ActorName::from(&name).validate(
                    "Pass a single-line Actor with --assignee or clear it with --no-assignee.",
                )?;
                Some(name)
            }
            Self::Clear => None,
        };
        // Reassigning the current assignee keeps its original claimed_at.
        if assignee != issue.assignee {
            Event::AssigneeChanged {
                id: issue.id,
                assignee,
            }
            .record(tx, project, actor)?;
        }
        Ok(())
    }
}

fn claim_conflict(issue: &Issue) -> Error {
    let mut error = Error::new(
        ErrorCode::ClaimConflict,
        "The Issue is closed or already assigned.",
    )
    .with_hint("Read its current assignment with birka view <number>.");
    error.data.insert("state".into(), issue.state.into());
    error
        .data
        .insert("assignee".into(), issue.assignee.clone().into());
    error
        .data
        .insert("claimed_at".into(), issue.claimed_at.clone().into());
    error
}

impl Store {
    fn resolve_map(
        &self,
        tx: &Transaction<'_>,
        cwd: &Path,
        project: Option<&str>,
        map: &str,
    ) -> Result<(Uuid, Uuid)> {
        let selected = ProjectOverride::select(project, None);
        let project = resolve_project(tx, cwd, selected, &self.root_rules)?
            .project
            .id;
        Ok((project, related_id(tx, project, map)?))
    }

    /// Lists the immediately claimable children of a map in position order.
    ///
    /// # Errors
    /// Returns an error if the map is missing, belongs to another Project or cannot be read.
    pub fn frontier(&self, cwd: &Path, project: Option<&str>, map: &str) -> Result<Vec<Issue>> {
        let tx = self.transaction(TransactionBehavior::Deferred)?;
        let (project, map) = self.resolve_map(&tx, cwd, project, map)?;
        let mut select = tx.prepare_cached(&frontier_sql(""))?;
        Ok(select
            .query_map(params![project, map], |row| {
                Issue::from_row(row)?.with_details(&tx)
            })?
            .collect::<rusqlite::Result<_>>()?)
    }

    /// Claims a named Issue or the first Issue in a map's Frontier for the current Actor.
    ///
    /// # Errors
    /// Returns an error for an invalid reference, missing Issue, empty Frontier, Claim conflict or Store failure.
    pub fn claim(
        &mut self,
        cwd: &Path,
        project: Option<&str>,
        target: ClaimTarget<'_>,
        actor: ActorName<'_>,
    ) -> Result<Issue> {
        // IMMEDIATE holds the write lock from selection to assignment.
        let tx = self.transaction(TransactionBehavior::Immediate)?;
        let (project, issue) = match target {
            ClaimTarget::Issue(reference) => {
                let target = IssueTarget::resolve(&tx, cwd, project, reference, &self.root_rules)?;
                let issue = target.key.lookup(&tx, target.project)?;
                if issue.close_reason.is_some() || issue.assignee.is_some() {
                    return Err(claim_conflict(&issue));
                }
                (target.project, issue)
            }
            ClaimTarget::Next(map) => {
                let (project, map) = self.resolve_map(&tx, cwd, project, map)?;
                let issue = tx
                    .query_row(
                        &frontier_sql(" LIMIT 1"),
                        params![project, map],
                        Issue::from_row,
                    )
                    .optional()?
                    .ok_or_else(|| {
                        Error::new(ErrorCode::FrontierEmpty, "The map's Frontier is empty.")
                            .with_hint("Run birka view <map> --json to inspect its children.")
                    })?;
                (project, issue)
            }
        };
        Event::IssueClaimed { id: issue.id }.record(&tx, project, actor)?;
        let issue = IssueKey::Id(issue.id)
            .lookup(&tx, project)?
            .with_details(&tx)?;
        tx.commit()?;
        Ok(issue)
    }
}
