use std::path::Path;

use rusqlite::Transaction;
use uuid::Uuid;

use super::{Issue, IssueFields, IssueKey, IssueSelector, IssueTarget, ListQuery};
use crate::{ActorName, Error, ErrorCode, Result, Store, event::Event, project::require_writable};

#[derive(Clone)]
pub enum ClaimTarget<'a> {
    Issue(&'a str),
    Next(IssueSelector),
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
        issue: &IssueFields,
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

fn claim_conflict(issue: &IssueFields) -> Error {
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
        // The write lock covers selection and assignment.
        self.write_issue(|tx| {
            let (project, id) = match target {
                ClaimTarget::Issue(reference) => {
                    let target =
                        IssueTarget::resolve(tx, cwd, project, reference, &self.root_rules)?;
                    require_writable(tx, target.project)?;
                    let issue = target.read(tx)?;
                    if issue.close_reason.is_some() || issue.assignee.is_some() {
                        return Err(claim_conflict(&issue));
                    }
                    (target.project, issue.id)
                }
                ClaimTarget::Next(map) => {
                    let project = self.selected_project(tx, cwd, project)?;
                    require_writable(tx, project)?;
                    let frontier = ListQuery::frontier(map).select(tx, project)?;
                    let issue = frontier.into_iter().next().ok_or_else(|| {
                        Error::new(ErrorCode::FrontierEmpty, "The map's Frontier is empty.")
                            .with_hint("Run birka view <map> --json to inspect its children.")
                    })?;
                    (project, issue.fields.id)
                }
            };
            Event::IssueClaimed { id }.record(tx, project, actor)?;
            Ok(IssueTarget {
                project,
                key: IssueKey::Id(id),
            })
        })
    }
}
