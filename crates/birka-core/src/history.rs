use std::path::Path;

use rusqlite::{Connection, Params, Row, TransactionBehavior, params};
use schemars::JsonSchema;
use serde::Serialize;
use uuid::Uuid;

use crate::{
    CloseReason, IssueRef, IssueTarget, ProjectOverride, Result, Store, event::Event,
    project::resolve_project,
};

#[cfg(test)]
mod tests;

#[derive(Clone, Copy)]
pub enum HistoryQuery<'a> {
    Issue(&'a str),
    ProjectSince(i64),
    StoreSince(i64),
}

/// An entry in the public history, ordered by its Store-local cursor.
#[derive(Debug, PartialEq, Serialize, JsonSchema)]
pub struct HistoryEvent {
    pub seq: i64,
    pub at: String,
    pub actor: String,
    /// The Project UUID stays the same across renames.
    pub project: Uuid,
    #[serde(flatten)]
    pub kind: HistoryKind,
}

#[derive(Debug, PartialEq, Serialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum HistoryKind {
    ProjectCreated {
        issue: (),
        name: String,
    },
    ProjectRenamed {
        issue: (),
        old_name: String,
        name: String,
    },
    IssueCreated {
        issue: IssueRef,
        title: String,
        body: String,
    },
    IssueEdited {
        issue: IssueRef,
        title: Option<String>,
        body: Option<String>,
    },
    IssueClosed {
        issue: IssueRef,
        reason: CloseReason,
    },
    IssueReopened {
        issue: IssueRef,
    },
    CommentAdded {
        issue: IssueRef,
        comment_id: Uuid,
        body: String,
    },
}

impl HistoryEvent {
    fn from_row(row: &Row<'_>) -> Result<Self> {
        let event: Event = serde_json::from_str(&row.get::<_, String>("payload")?)?;
        let issue = |id| -> rusqlite::Result<IssueRef> {
            Ok(IssueRef {
                id,
                number: row.get("number")?,
            })
        };
        let kind = match event {
            Event::ProjectCreated { name } => HistoryKind::ProjectCreated { issue: (), name },
            Event::ProjectRenamed { old_name, name } => HistoryKind::ProjectRenamed {
                issue: (),
                old_name,
                name,
            },
            Event::IssueCreated {
                id, title, body, ..
            } => HistoryKind::IssueCreated {
                issue: issue(id)?,
                title,
                body,
            },
            Event::IssueEdited { id, title, body } => HistoryKind::IssueEdited {
                issue: issue(id)?,
                title,
                body,
            },
            Event::IssueClosed { id, reason } => HistoryKind::IssueClosed {
                issue: issue(id)?,
                reason,
            },
            Event::IssueReopened { id } => HistoryKind::IssueReopened { issue: issue(id)? },
            Event::CommentAdded {
                issue_id, id, body, ..
            } => HistoryKind::CommentAdded {
                issue: issue(issue_id)?,
                comment_id: id,
                body,
            },
        };
        Ok(Self {
            seq: row.get("seq")?,
            at: row.get("at")?,
            actor: row.get("actor")?,
            project: row.get("project_id")?,
            kind,
        })
    }
}

fn read_events(
    conn: &Connection,
    predicate: &str,
    params: impl Params,
) -> Result<Vec<HistoryEvent>> {
    // In the stored payload, a comment has its own id and a separate issue_id.
    // Project events have neither. Join the subject UUID to its display number.
    let sql = format!(
        "WITH history AS (
             SELECT seq, at, actor, project_id, payload,
                    unhex(coalesce(payload ->> 'issue_id', payload ->> 'id'), '-') AS issue_id
             FROM events
         )
         SELECT h.*, i.number FROM history h
         LEFT JOIN issues i ON i.id = h.issue_id AND i.project_id = h.project_id
         WHERE {predicate} ORDER BY h.seq"
    );
    conn.prepare(&sql)?
        .query_and_then(params, HistoryEvent::from_row)?
        .collect()
}

impl Store {
    /// Reads one snapshot of the event log in ascending sequence order.
    /// A feed starts strictly after its cursor. Zero reads from the beginning.
    ///
    /// # Errors
    /// Returns an error for a malformed reference, missing Project or Issue, or Store failure.
    pub fn history(
        &self,
        cwd: &Path,
        project: Option<&str>,
        query: HistoryQuery<'_>,
    ) -> Result<Vec<HistoryEvent>> {
        let tx = self.transaction(TransactionBehavior::Deferred)?;
        match query {
            HistoryQuery::Issue(reference) => {
                let target = IssueTarget::resolve(&tx, cwd, project, reference, &self.root_rules)?;
                read_events(
                    &tx,
                    "h.project_id = ?1 AND h.issue_id = ?2",
                    params![target.project, target.id(&tx)?],
                )
            }
            HistoryQuery::ProjectSince(seq) => {
                let selected = ProjectOverride::select(project, None);
                let current = resolve_project(&tx, cwd, selected, &self.root_rules)?;
                read_events(
                    &tx,
                    "h.project_id = ?1 AND h.seq > ?2",
                    params![current.project.id, seq],
                )
            }
            HistoryQuery::StoreSince(seq) => read_events(&tx, "h.seq > ?1", [seq]),
        }
    }
}
