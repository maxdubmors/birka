use rusqlite::Transaction;
use uuid::Uuid;

use super::{Issue, IssueFields, IssueKey, IssueSelector, IssueTarget, ListQuery};
use crate::{ActorName, Error, ErrorCode, Result, Store, event::Event};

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

impl Store {
    /// Selects and claims the first Issue in a map's Frontier under the same write lock.
    ///
    /// # Errors
    /// Returns an error for an invalid reference, missing Issue, empty Frontier, Claim conflict or Store failure.
    pub fn claim_next(
        &mut self,
        project: Uuid,
        map: IssueSelector,
        actor: ActorName<'_>,
    ) -> Result<Issue> {
        let tx = self.project_write_transaction(project)?;
        let issue = ListQuery::frontier(map)
            .select(&tx, project)?
            .into_iter()
            .next()
            .ok_or_else(|| {
                Error::new(ErrorCode::FrontierEmpty, "The map's Frontier is empty.")
                    .with_hint("Run birka view <map> --json to inspect its children.")
            })?;
        issue.fields.record_claim(&tx, project, actor)?;
        IssueTarget {
            project,
            key: IssueKey::Id(issue.fields.id),
        }
        .commit(tx)
    }
}
