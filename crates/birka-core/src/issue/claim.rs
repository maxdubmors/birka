use std::path::Path;

use rusqlite::{OptionalExtension, Transaction, TransactionBehavior, params};
use uuid::Uuid;

use super::{Issue, IssueKey, IssueTarget, PROJECT_ISSUES, relations::related_id};
use crate::{
    ActorName, Error, ErrorCode, ProjectOverride, Result, Store, event::Event,
    project::resolve_project,
};

const FRONTIER: &str = "i.parent_id = ?2 AND i.close_reason IS NULL AND i.assignee IS NULL
    AND NOT EXISTS (SELECT 1 FROM blocker_states b WHERE b.issue_id = i.id AND b.is_open)
    ORDER BY i.position";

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
            Self::Set(name) => Some(name),
            Self::Clear => None,
        };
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
        let mut select = tx.prepare_cached(&format!("{PROJECT_ISSUES} AND {FRONTIER}"))?;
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
        let tx = self.transaction(TransactionBehavior::Immediate)?;
        let (project, id) = match target {
            ClaimTarget::Issue(reference) => {
                let target = IssueTarget::resolve(&tx, cwd, project, reference, &self.root_rules)?;
                (target.project, target.id(&tx)?)
            }
            ClaimTarget::Next(map) => {
                let (project, map) = self.resolve_map(&tx, cwd, project, map)?;
                let sql = format!(
                    "SELECT i.id FROM issues i WHERE i.project_id = ?1 AND {FRONTIER} LIMIT 1"
                );
                let id = tx
                    .query_row(&sql, params![project, map], |r| r.get(0))
                    .optional()?
                    .ok_or_else(|| {
                        Error::new(ErrorCode::FrontierEmpty, "The map's Frontier is empty.")
                            .with_hint("Run birka view <map> --json to inspect its children.")
                    })?;
                (project, id)
            }
        };
        Event::IssueClaimed { id }.record(&tx, project, actor)?;
        let issue = IssueKey::Id(id).lookup(&tx, project)?.with_details(&tx)?;
        tx.commit()?;
        Ok(issue)
    }
}

pub(crate) enum Assignment<'a> {
    Claim(ActorName<'a>),
    Edit(Option<&'a str>),
}

impl Assignment<'_> {
    pub(crate) fn apply(
        self,
        tx: &Transaction<'_>,
        project: Uuid,
        id: Uuid,
        at: &str,
    ) -> Result<()> {
        let is_claim = matches!(self, Self::Claim(_));
        let assignee = match self {
            Self::Claim(actor) => Some(actor),
            Self::Edit(name) => name.map(ActorName::from),
        };
        if let Some(name) = assignee {
            name.validate(
                "Pass a single-line Actor with --assignee or clear it with --no-assignee.",
            )?;
        }
        let changed = tx.execute(
            "UPDATE issues SET assignee = ?3, assignee_prefix_len = ?4,
             claimed_at = CASE WHEN ?3 IS NOT NULL THEN ?5 END, updated_at = ?5
             WHERE project_id = ?1 AND id = ?2
               AND (NOT ?6 OR (close_reason IS NULL AND assignee IS NULL))",
            params![
                project,
                id,
                assignee.map(|n| n.full),
                assignee.and_then(|n| n.prefix_len),
                at,
                is_claim,
            ],
        )?;
        if changed == 0 {
            let issue = IssueKey::Id(id).lookup(tx, project)?;
            let mut error = Error::new(
                ErrorCode::ClaimConflict,
                "The Issue is closed or already assigned.",
            )
            .with_hint("Read its current assignment with birka view <number>.");
            error.data.insert("state".into(), issue.state.into());
            error.data.insert("assignee".into(), issue.assignee.into());
            error
                .data
                .insert("claimed_at".into(), issue.claimed_at.into());
            return Err(error);
        }
        Ok(())
    }
}
