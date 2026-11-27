use std::path::Path;

use rusqlite::{Connection, Params, TransactionBehavior, params};
use schemars::JsonSchema;
use serde::Serialize;
use uuid::Uuid;

use crate::{
    ActorName, CloseReason, ExternalRef, IssueRef, IssueTarget, Label, LabelChanges,
    ProjectOverride, Result, Store,
    event::{Event, StoredEvent},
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
    #[serde(skip)]
    actor_prefix_len: Option<usize>,
    /// The Project UUID stays the same across renames.
    pub project: Uuid,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub import: Option<Uuid>,
    #[serde(flatten)]
    pub kind: HistoryKind,
}

impl HistoryEvent {
    #[must_use]
    pub fn actor_name(&self) -> ActorName<'_> {
        ActorName {
            full: &self.actor,
            prefix_len: self.actor_prefix_len,
        }
    }
}

#[derive(Debug, PartialEq, Serialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum HistoryKind {
    // Project and Label events carry `"issue": null` so every kind has the field, while
    // the schema still requires an Issue reference on Issue events.
    ProjectCreated {
        issue: (),
        name: String,
    },
    ProjectRenamed {
        issue: (),
        old_name: String,
        name: String,
    },
    Imported {
        issue: (),
        source: String,
        created: usize,
        skipped: usize,
    },
    LabelCreated {
        issue: (),
        label: Label,
    },
    LabelEdited {
        issue: (),
        old_name: String,
        label: Label,
    },
    LabelDeleted {
        issue: (),
        name: String,
    },
    IssueCreated {
        issue: IssueRef,
        title: String,
        body: String,
        labels: Vec<String>,
    },
    IssueEdited {
        issue: IssueRef,
        title: Option<String>,
        body: Option<String>,
        labels: LabelChanges,
    },
    ParentChanged {
        issue: IssueRef,
        parent: Option<IssueRef>,
    },
    IssueMoved {
        issue: IssueRef,
        parent: IssueRef,
        position: i64,
    },
    BlockerAdded {
        issue: IssueRef,
        blocker: IssueRef,
    },
    BlockerRemoved {
        issue: IssueRef,
        blocker: IssueRef,
    },
    IssueClaimed {
        issue: IssueRef,
    },
    AssigneeChanged {
        issue: IssueRef,
        assignee: Option<String>,
    },
    ExternalRefAdded {
        issue: IssueRef,
        reference: ExternalRef,
    },
    ExternalRefRemoved {
        issue: IssueRef,
        reference: ExternalRef,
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

impl HistoryKind {
    /// Translates the stored payload into its public form. Retry metadata
    /// stays internal, and each Issue id gains its display number.
    fn new(event: Event, mut number: impl FnMut(Uuid) -> Result<i64>) -> Result<Self> {
        let mut issue = |id| -> Result<IssueRef> {
            Ok(IssueRef {
                id,
                number: number(id)?,
            })
        };
        Ok(match event {
            Event::ProjectCreated { name } => Self::ProjectCreated { issue: (), name },
            Event::Imported {
                source,
                created,
                skipped,
            } => Self::Imported {
                issue: (),
                source,
                created,
                skipped,
            },
            Event::ProjectRenamed { old_name, name } => Self::ProjectRenamed {
                issue: (),
                old_name,
                name,
            },
            Event::LabelCreated { label } => Self::LabelCreated { issue: (), label },
            Event::LabelEdited { old_name, label } => Self::LabelEdited {
                issue: (),
                old_name,
                label,
            },
            Event::LabelDeleted { name } => Self::LabelDeleted { issue: (), name },
            Event::IssueCreated {
                id,
                title,
                body,
                labels,
                ..
            } => Self::IssueCreated {
                issue: issue(id)?,
                title,
                body,
                labels,
            },
            Event::IssueEdited {
                id,
                title,
                body,
                labels,
            } => Self::IssueEdited {
                issue: issue(id)?,
                title,
                body,
                labels,
            },
            Event::ParentChanged { id, parent } => Self::ParentChanged {
                issue: issue(id)?,
                parent: parent.map(issue).transpose()?,
            },
            Event::IssueMoved {
                id,
                parent,
                position,
            } => Self::IssueMoved {
                issue: issue(id)?,
                parent: issue(parent)?,
                position,
            },
            Event::BlockerAdded { id, blocker } => Self::BlockerAdded {
                issue: issue(id)?,
                blocker: issue(blocker)?,
            },
            Event::BlockerRemoved { id, blocker } => Self::BlockerRemoved {
                issue: issue(id)?,
                blocker: issue(blocker)?,
            },
            Event::IssueClaimed { id } => Self::IssueClaimed { issue: issue(id)? },
            Event::AssigneeChanged { id, assignee } => Self::AssigneeChanged {
                issue: issue(id)?,
                assignee,
            },
            Event::ExternalRefAdded { id, reference, .. } => Self::ExternalRefAdded {
                issue: issue(id)?,
                reference,
            },
            Event::ExternalRefRemoved { id, reference } => Self::ExternalRefRemoved {
                issue: issue(id)?,
                reference,
            },
            Event::IssueClosed { id, reason } => Self::IssueClosed {
                issue: issue(id)?,
                reason,
            },
            Event::IssueReopened { id } => Self::IssueReopened { issue: issue(id)? },
            Event::CommentAdded {
                issue_id, id, body, ..
            } => Self::CommentAdded {
                issue: issue(issue_id)?,
                comment_id: id,
                body,
            },
        })
    }
}

/// Reads the events matching `predicate` in sequence order. With `issue`,
/// keeps only the events that change that Issue.
fn read_events(
    conn: &Connection,
    predicate: &str,
    params: impl Params,
    issue: Option<Uuid>,
) -> Result<Vec<HistoryEvent>> {
    let mut numbers = conn.prepare("SELECT number FROM issues WHERE id = ?1")?;
    let mut select = conn.prepare(&format!(
        "SELECT seq, at, actor, actor_prefix_len, project_id, payload FROM events WHERE {predicate} ORDER BY seq"
    ))?;
    let mut rows = select.query(params)?;
    let mut events = Vec::new();
    while let Some(row) = rows.next()? {
        let StoredEvent { import, event } =
            serde_json::from_str(&row.get::<_, String>("payload")?)?;
        if issue.is_some_and(|id| event.issue_id() != Some(id)) {
            continue;
        }
        let kind = HistoryKind::new(event, |id| Ok(numbers.query_row([id], |r| r.get(0))?))?;
        events.push(HistoryEvent {
            seq: row.get("seq")?,
            at: row.get("at")?,
            actor: row.get("actor")?,
            actor_prefix_len: row.get("actor_prefix_len")?,
            project: row.get("project_id")?,
            import,
            kind,
        });
    }
    Ok(events)
}

/// Index typed event subjects on the web reader's connection. The journal is
/// append-only, so refreshing a panel only needs to decode the new tail and
/// the requested Issue's events. Each Project is indexed on first use.
pub(crate) fn web_issue_history(
    conn: &Connection,
    project: Uuid,
    id: Uuid,
) -> Result<Vec<HistoryEvent>> {
    conn.execute_batch(
        "CREATE TEMP TABLE IF NOT EXISTS web_event_subjects (
             project_id BLOB NOT NULL, seq INTEGER NOT NULL, issue_id BLOB,
             PRIMARY KEY (project_id, seq)
         ) WITHOUT ROWID;
         CREATE INDEX IF NOT EXISTS temp.web_events_by_issue
             ON web_event_subjects(project_id, issue_id, seq);",
    )?;
    let mut tail = conn.prepare_cached(
        "SELECT seq, payload FROM events WHERE project_id = ?1 AND seq > (
             SELECT coalesce(max(seq), 0) FROM temp.web_event_subjects WHERE project_id = ?1
         ) ORDER BY seq",
    )?;
    let mut insert = conn.prepare_cached(
        "INSERT INTO temp.web_event_subjects (project_id, seq, issue_id) VALUES (?1, ?2, ?3)",
    )?;
    let mut rows = tail.query([project])?;
    while let Some(row) = rows.next()? {
        let stored: StoredEvent = serde_json::from_str(&row.get::<_, String>("payload")?)?;
        insert.execute(params![
            project,
            row.get::<_, i64>("seq")?,
            stored.event.issue_id()
        ])?;
    }
    read_events(
        conn,
        "seq IN (SELECT seq FROM temp.web_event_subjects WHERE project_id = ?1 AND issue_id = ?2)",
        params![project, id],
        None,
    )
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
                let id = target.id(&tx)?;
                read_events(&tx, "project_id = ?1", [target.project], Some(id))
            }
            HistoryQuery::ProjectSince(seq) => {
                let selected = ProjectOverride::select(project, None);
                let current = resolve_project(&tx, cwd, selected, &self.root_rules)?;
                read_events(
                    &tx,
                    "project_id = ?1 AND seq > ?2",
                    params![current.project.id, seq],
                    None,
                )
            }
            HistoryQuery::StoreSince(seq) => read_events(&tx, "seq > ?1", [seq], None),
        }
    }
}
