use std::path::Path;

use rusqlite::{Connection, TransactionBehavior};
use schemars::JsonSchema;
use serde::Serialize;
use uuid::Uuid;

use crate::{
    ActorName, CloseReason, ExternalRef, IssueRef, IssueTarget, Label, LabelChanges,
    ProjectOverride, Result, Store,
    actor::StoredActorName,
    event::{self, Event, EventFilter},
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
    #[serde(skip)]
    actor_name: StoredActorName,
    #[serde(skip)]
    assignee_name: StoredActorName,
    /// Lets the activity view count revisions using the stored event's rule.
    #[serde(skip)]
    pub(crate) changes_revision: bool,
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
        self.actor_name.name(&self.actor, self.actor_prefix_len)
    }

    #[must_use]
    pub fn assignee_name(&self) -> Option<ActorName<'_>> {
        self.kind
            .changed_assignee()
            .map(|full| self.assignee_name.name(full, None))
    }
}

#[derive(Debug, PartialEq, Serialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum HistoryKind {
    // Project and Label events carry `"issue": null` so every kind has the field, while
    // the schema still requires an Issue reference on Issue events.
    ActorDisplayNameSet {
        issue: (),
        display_name: Option<String>,
        source: String,
    },
    ProjectCreated {
        issue: (),
        name: String,
    },
    ProjectRenamed {
        issue: (),
        old_name: String,
        name: String,
    },
    ProjectArchived {
        issue: (),
    },
    ProjectUnarchived {
        issue: (),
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
    fn changed_assignee(&self) -> Option<&str> {
        match self {
            Self::AssigneeChanged { assignee, .. } => assignee.as_deref(),
            _ => None,
        }
    }

    /// Translates the stored payload into its public form. Retry metadata
    /// stays internal, and each Issue id gains its display number.
    #[expect(clippy::too_many_lines, reason = "One arm per stored event kind.")]
    fn new(event: Event, mut number: impl FnMut(Uuid) -> Result<i64>) -> Result<Self> {
        let mut issue = |id| -> Result<IssueRef> {
            Ok(IssueRef {
                id,
                number: number(id)?,
            })
        };
        Ok(match event {
            // The common history envelope already carries this event's Actor.
            Event::ActorDisplayNameSet {
                display_name,
                source,
                ..
            } => Self::ActorDisplayNameSet {
                issue: (),
                display_name,
                source,
            },
            Event::ProjectCreated { name } => Self::ProjectCreated { issue: (), name },
            Event::ProjectArchived => Self::ProjectArchived { issue: () },
            Event::ProjectUnarchived => Self::ProjectUnarchived { issue: () },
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
            Event::IssueEdited { id, edit } => Self::IssueEdited {
                issue: issue(id)?,
                title: edit.title,
                body: edit.body,
                labels: edit.labels,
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

/// Reads the events matching `filter` in sequence order.
fn read_events(conn: &Connection, filter: EventFilter) -> Result<Vec<HistoryEvent>> {
    let mut numbers = conn.prepare("SELECT number FROM issues WHERE id = ?1")?;
    event::read(conn, filter, |row| {
        let changes_revision =
            matches!(&row.event, Event::IssueEdited { edit, .. } if edit.changes_revision());
        let kind = HistoryKind::new(row.event, |id| Ok(numbers.query_row([id], |r| r.get(0))?))?;
        Ok(HistoryEvent {
            seq: row.seq,
            at: row.at,
            actor: row.actor,
            actor_prefix_len: row.actor_prefix_len,
            actor_name: StoredActorName::default(),
            assignee_name: StoredActorName::default(),
            changes_revision,
            project: row.project_id,
            import: row.import,
            kind,
        })
    })
}

/// Reads the events that change one Issue in sequence order.
pub(crate) fn issue_history(conn: &Connection, id: Uuid) -> Result<Vec<HistoryEvent>> {
    let mut events = read_events(conn, EventFilter::Issue(id))?;
    // A long conversation often has only two Actors. Look each one up once.
    let mut names = std::collections::HashMap::<String, StoredActorName>::new();
    let mut lookup = |full: &str| -> Result<StoredActorName> {
        if let Some(name) = names.get(full) {
            return Ok(name.clone());
        }
        let name = StoredActorName::read(conn, full)?;
        names.insert(full.to_owned(), name.clone());
        Ok(name)
    };
    for event in &mut events {
        event.actor_name = lookup(&event.actor)?;
        if let Some(full) = event.kind.changed_assignee() {
            event.assignee_name = lookup(full)?;
        }
    }
    Ok(events)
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
                issue_history(&tx, target.read(&tx)?.id)
            }
            HistoryQuery::ProjectSince(seq) => {
                let selected = ProjectOverride::select(project, None);
                let current = resolve_project(&tx, cwd, selected, &self.root_rules)?;
                read_events(
                    &tx,
                    EventFilter::ProjectSince {
                        project: current.project.id,
                        seq,
                    },
                )
            }
            HistoryQuery::StoreSince(seq) => read_events(&tx, EventFilter::StoreSince(seq)),
        }
    }
}
